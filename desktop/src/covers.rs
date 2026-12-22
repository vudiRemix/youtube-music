//! Обложки: загрузка, кэш на диске и уменьшение ровно до нужного размера.
//! В памяти лежат только маленькие картинки, поэтому длинные списки её не съедают.

use crate::error::Result;
use crate::model::Track;
use image::imageops::{FilterType, crop_imm, resize};
use sha2::{Digest, Sha256};
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const WORKERS: usize = 3;
const MAX_BYTES: u64 = 4 << 20;

/// Что показать: адрес и сторона в точках экрана.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cover {
    pub url: String,
    pub side: u32,
}

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Заявки разбирают несколько потоков, готовое приходит в `ready`. `None`: обложки нет.
pub fn start(http: ureq::Agent, dir: PathBuf, ready: impl Fn(Cover, Option<Pixels>) + Send + Sync + 'static) -> Sender<Cover> {
    let (sender, inbox) = channel::<Cover>();
    let inbox: Arc<Mutex<Receiver<Cover>>> = Arc::new(Mutex::new(inbox));
    let ready = Arc::new(ready);
    for _ in 0..WORKERS {
        let (http, dir, inbox, ready) = (http.clone(), dir.clone(), inbox.clone(), ready.clone());
        std::thread::spawn(move || {
            loop {
                let Ok(cover) = inbox.lock().unwrap().recv() else { return };
                let pixels = load(&http, &dir, &cover.url).ok().and_then(|bytes| prepare(&bytes, cover.side));
                ready(cover, pixels);
            }
        });
    }
    sender
}

pub fn track_url(track: &Track) -> String {
    match &track.thumb {
        Some(url) => bigger(url),
        None => format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", track.id),
    }
}

/// Квадратные обложки сервер отдаёт в любом размере: он записан в конце адреса. `rj` значит JPEG.
pub fn bigger(url: &str) -> String {
    match url.rsplit_once('=') {
        Some((base, size)) if url.contains("googleusercontent.com/") && size.starts_with('w') => format!("{base}=w226-h226-l90-rj"),
        _ => url.to_owned(),
    }
}

fn load(http: &ureq::Agent, dir: &Path, url: &str) -> Result<Vec<u8>> {
    let name: String = Sha256::digest(url).iter().take(12).map(|b| format!("{b:02x}")).collect();
    let path = dir.join(name + ".jpg");
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok(bytes);
    }
    let mut response = http.get(url).call()?;
    let bytes = response.body_mut().with_config().limit(MAX_BYTES).read_to_vec()?;
    std::fs::write(path, &bytes)?;
    Ok(bytes)
}

/// Квадрат из середины, уменьшенный и со скруглёнными углами.
fn prepare(bytes: &[u8], side: u32) -> Option<Pixels> {
    let picture = image::load_from_memory(bytes).ok()?.into_rgb8();
    let (width, height) = picture.dimensions();
    let square = width.min(height);
    let cut = crop_imm(&picture, (width - square) / 2, (height - square) / 2, square, square).to_image();
    let small = resize(&cut, side, side, FilterType::Triangle);
    let mut pixels = Pixels::new(side, side);
    let radius = side as f32 * 0.16;
    for (at, (out, rgb)) in pixels.make_mut_slice().iter_mut().zip(small.pixels()).enumerate() {
        let alpha = corner(at as u32 % side, at as u32 / side, side, radius);
        *out = Rgba8Pixel { r: rgb[0], g: rgb[1], b: rgb[2], a: (alpha * 255.0) as u8 };
    }
    Some(pixels)
}

/// Насколько точка внутри скруглённого квадрата: на границе плавно от 1 до 0.
fn corner(x: u32, y: u32, side: u32, radius: f32) -> f32 {
    let beyond = |v: u32| {
        let v = v as f32 + 0.5;
        (radius - v).max(v - (side as f32 - radius)).max(0.0)
    };
    (radius + 0.5 - beyond(x).hypot(beyond(y))).clamp(0.0, 1.0)
}

/// Три волны на карточке джема, как в телефоне. К левому краю затухают.
pub fn waves(color: (u8, u8, u8), count: f32, height: f32, size: (u32, u32)) -> Pixels {
    let (width, rows) = size;
    let mut layer = vec![0f32; (width * rows) as usize];
    let scale = rows as f32 / 84.0;
    for line in 0..3 {
        let amplitude = rows as f32 * 0.42 * height * (1.0 - line as f32 * 0.28);
        let half = (3.0 - line as f32 * 0.6) * scale / 2.0;
        let curve = |t: f32| rows as f32 / 2.0 + amplitude * t * (t * count * std::f32::consts::TAU + line as f32 * 0.7).sin();
        for x in 0..width {
            let t = x as f32 / width as f32;
            let (y, next) = (curve(t), curve((x + 1) as f32 / width as f32));
            // Расстояние до наклонной линии меньше, чем по вертикали.
            let slant = (1.0 + (next - y).powi(2)).sqrt();
            let strength = t * (0.75 - line as f32 * 0.22);
            for row in 0..rows {
                let distance = (row as f32 + 0.5 - y).abs() / slant;
                let shade = strength * (half + 0.5 - distance).clamp(0.0, 1.0);
                let point = &mut layer[(row * width + x) as usize];
                *point = point.max(shade);
            }
        }
    }
    let mut pixels = Pixels::new(width, rows);
    for (out, alpha) in pixels.make_mut_slice().iter_mut().zip(layer) {
        *out = Rgba8Pixel { r: color.0, g: color.1, b: color.2, a: (alpha * 255.0) as u8 };
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_a_small_square_with_round_corners() {
        // Широкая картинка: середина красная, края синие.
        let wide = image::RgbImage::from_fn(320, 180, |x, _| image::Rgb(if (70..250).contains(&x) { [220, 20, 20] } else { [20, 20, 220] }));
        let mut jpg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpg).encode_image(&wide).unwrap();
        let pixels = prepare(&jpg, 44).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (44, 44));
        let at = |x: usize, y: usize| pixels.as_slice()[y * 44 + x];
        assert_eq!((at(0, 0).a, at(43, 43).a, at(22, 0).a, at(22, 22).a), (0, 0, 255, 255));
        assert!([at(1, 22), at(42, 22), at(22, 22)].iter().all(|p| p.r > 180 && p.b < 60), "по краям видно лишнее");
        assert!(prepare(b"<html>", 44).is_none());
    }

    #[test]
    fn asks_for_a_reasonable_size() {
        assert_eq!(bigger("https://yt3.googleusercontent.com/a-b=w120-h120-l90-rj"), "https://yt3.googleusercontent.com/a-b=w226-h226-l90-rj");
        let video = "https://i.ytimg.com/vi/x/hqdefault.jpg?sqp=-oa&rs=w1";
        assert_eq!(bigger(video), video);
        assert_eq!(track_url(&Track { id: "abc".into(), ..Default::default() }), "https://i.ytimg.com/vi/abc/mqdefault.jpg");
    }
}
