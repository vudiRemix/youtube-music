//! Звук: декодирует трек в отдельном потоке и отдаёт устройству ровно столько, сколько оно просит.

use crate::error::{Error, Result};
use crate::media::{Reader, TrackFile};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rubato::{FftFixedIn, Resampler};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType, probe::Hint};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

/// Запас звука. Больше незачем: при перемотке он выбрасывается.
const BUFFER: Duration = Duration::from_millis(600);
/// После паузы устройство отпускаем не сразу, чтобы короткая пауза не щёлкала.
const IDLE: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum Event {
    Ended(u64),
    Failed(u64, Error),
    /// Звук пошёл: ожидание кончилось.
    Started(u64),
}

/// Общее между декодером и устройством. Звук всегда стерео.
struct Shared {
    samples: Mutex<VecDeque<f32>>,
    playing: AtomicBool,
    volume: AtomicU32,
    /// Сколько кадров текущего трека уже прозвучало.
    played: AtomicU64,
    /// Место в треке, с которого начали, в миллисекундах.
    start: AtomicU64,
    rate: AtomicU32,
    broken: AtomicBool,
}

struct Load {
    generation: u64,
    file: Arc<TrackFile>,
    start: f64,
}

pub struct Audio {
    commands: Sender<Load>,
    shared: Arc<Shared>,
    /// Номер того, что слушаем. Чтение для старых номеров прекращается само.
    generation: Arc<AtomicU64>,
}

impl Audio {
    pub fn new(volume: f32, events: impl Fn(Event) + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            samples: Mutex::default(),
            playing: AtomicBool::new(false),
            volume: AtomicU32::new(volume.to_bits()),
            played: AtomicU64::new(0),
            start: AtomicU64::new(0),
            rate: AtomicU32::new(48_000),
            broken: AtomicBool::new(false),
        });
        let (commands, inbox) = channel();
        let generation = Arc::new(AtomicU64::new(0));
        let worker = Worker { inbox, shared: shared.clone(), generation: generation.clone(), events: Box::new(events), output: None, paused_at: None };
        std::thread::Builder::new().name("звук".into()).spawn(move || worker.run()).expect("поток запускается");
        Self { commands, shared, generation }
    }

    /// Начинает трек с места `start` в секундах. Перемотка устроена так же.
    pub fn load(&self, file: Arc<TrackFile>, start: f64) -> u64 {
        let generation = self.generation.fetch_add(1, Relaxed) + 1;
        self.reset(start);
        let _ = self.commands.send(Load { generation, file, start });
        generation
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, Relaxed);
        self.reset(0.0);
    }

    fn reset(&self, start: f64) {
        let mut samples = self.shared.samples.lock().unwrap();
        samples.clear();
        self.shared.start.store((start * 1000.0) as u64, Relaxed);
        self.shared.played.store(0, Relaxed);
    }

    pub fn set_playing(&self, playing: bool) {
        self.shared.playing.store(playing, Relaxed);
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared.volume.store(volume.clamp(0.0, 1.0).to_bits(), Relaxed);
    }

    pub fn position(&self) -> f64 {
        let played = self.shared.played.load(Relaxed) as f64 / self.shared.rate.load(Relaxed) as f64;
        self.shared.start.load(Relaxed) as f64 / 1000.0 + played
    }
}

struct Worker {
    inbox: Receiver<Load>,
    shared: Arc<Shared>,
    generation: Arc<AtomicU64>,
    events: Box<dyn Fn(Event) + Send>,
    output: Option<Output>,
    paused_at: Option<Instant>,
}

impl Worker {
    fn run(mut self) {
        let mut next = None;
        loop {
            let load = match next.take() {
                Some(load) => load,
                None => match self.inbox.recv_timeout(Duration::from_millis(200)) {
                    Ok(load) => load,
                    Err(RecvTimeoutError::Timeout) => {
                        self.rest();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            let generation = load.generation;
            match self.play(load) {
                Ok(()) if self.is_current(generation) => (self.events)(Event::Ended(generation)),
                Err(e) if self.is_current(generation) => (self.events)(Event::Failed(generation, e)),
                _ => {}
            }
            // Пока играли, могли попросить несколько раз: нужен только последний.
            while let Ok(load) = self.inbox.try_recv() {
                next = Some(load);
            }
        }
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation.load(Relaxed) == generation
    }

    /// На паузе устройство не нужно: останавливаем, чтобы не тратить батарею.
    fn rest(&mut self) {
        if self.shared.playing.load(Relaxed) && !self.shared.samples.lock().unwrap().is_empty() {
            self.paused_at = None;
        } else if self.paused_at.get_or_insert_with(Instant::now).elapsed() > IDLE {
            self.output = None;
        }
    }

    fn play(&mut self, load: Load) -> Result<()> {
        let mut decoder = match Decoder::open(&load, &self.generation) {
            Ok(decoder) => decoder,
            Err(e) => return Err(load.file.error().unwrap_or(e)),
        };
        let mut started = false;
        let mut resampler: Option<(u32, Resample)> = None;
        let mut pcm = vec![];
        loop {
            let more = match decoder.next(&mut pcm) {
                Ok(more) => more,
                Err(e) => return Err(load.file.error().unwrap_or(e)),
            };
            if !self.is_current(load.generation) {
                return Ok(());
            }
            let rate = self.device_rate()?;
            if decoder.rate != rate {
                if resampler.as_ref().is_none_or(|(to, _)| *to != rate) {
                    resampler = Some((rate, Resample::new(decoder.rate, rate)?));
                }
                pcm = resampler.as_mut().unwrap().1.push(&pcm, !more);
            }
            let limit = (rate as f64 * BUFFER.as_secs_f64()) as usize * 2;
            while self.shared.samples.lock().unwrap().len() >= limit {
                if !self.is_current(load.generation) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(30));
                self.rest();
                self.device_rate()?;
            }
            {
                let mut samples = self.shared.samples.lock().unwrap();
                if !self.is_current(load.generation) {
                    return Ok(()); // Проверка под замком: иначе старый звук попал бы в новый трек.
                }
                samples.extend(pcm.drain(..));
            }
            if !started {
                started = true;
                (self.events)(Event::Started(load.generation));
            }
            if !more {
                break;
            }
        }
        while !self.shared.samples.lock().unwrap().is_empty() && self.is_current(load.generation) {
            std::thread::sleep(Duration::from_millis(20));
            self.rest();
            self.device_rate()?;
        }
        Ok(())
    }

    /// Частота устройства. Заодно открывает его, если оно нужно, и заменяет, если его отключили.
    fn device_rate(&mut self) -> Result<u32> {
        if self.shared.broken.swap(false, Relaxed) {
            self.output = None;
        }
        let playing = self.shared.playing.load(Relaxed);
        if self.output.is_none() && playing {
            self.paused_at = None;
            let mut attempt = 0;
            self.output = loop {
                match Output::open(&self.shared) {
                    Ok(output) => break Some(output),
                    // Наушники отключили: новое устройство по умолчанию появляется не мгновенно.
                    Err(e) if attempt >= 10 => return Err(e),
                    Err(_) => attempt += 1,
                }
                std::thread::sleep(Duration::from_millis(200));
            };
        }
        Ok(self.shared.rate.load(Relaxed))
    }
}

struct Output {
    _stream: cpal::Stream,
}

impl Output {
    fn open(shared: &Arc<Shared>) -> Result<Self> {
        let fail = |e: String| Error::Unavailable(format!("Не удалось включить звук: {e}"));
        let device = cpal::default_host().default_output_device().ok_or_else(|| fail("устройство не найдено".into()))?;
        let config = device.default_output_config().map_err(|e| fail(e.to_string()))?;
        let rate = config.sample_rate();
        {
            // Накопленное считалось для прежней частоты. Проще выбросить полсекунды, чем пересчитывать.
            let mut samples = shared.samples.lock().unwrap();
            let old = shared.rate.swap(rate, Relaxed);
            if old != rate {
                samples.clear();
                let played = shared.played.load(Relaxed);
                shared.played.store(played * rate as u64 / old as u64, Relaxed);
            }
        }
        let stream = match config.sample_format() {
            SampleFormat::F32 => Self::stream::<f32>(&device, config.into(), shared),
            SampleFormat::I16 => Self::stream::<i16>(&device, config.into(), shared),
            SampleFormat::I32 => Self::stream::<i32>(&device, config.into(), shared),
            SampleFormat::U16 => Self::stream::<u16>(&device, config.into(), shared),
            SampleFormat::U8 => Self::stream::<u8>(&device, config.into(), shared),
            other => return Err(fail(format!("незнакомый формат {other}"))),
        }
        .map_err(|e| fail(e.to_string()))?;
        stream.play().map_err(|e| fail(e.to_string()))?;
        Ok(Self { _stream: stream })
    }

    fn stream<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: cpal::StreamConfig, shared: &Arc<Shared>) -> std::result::Result<cpal::Stream, cpal::Error> {
        let channels = config.channels as usize;
        // Плавное включение и выключение за несколько миллисекунд вместо щелчка.
        let step = 1.0 / (config.sample_rate as f32 * 0.008);
        let mut gain = 0f32;
        let (data, errors) = (shared.clone(), shared.clone());
        device.build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                let volume = f32::from_bits(data.volume.load(Relaxed)).powi(2); // На слух ровнее, чем напрямую.
                let target = if data.playing.load(Relaxed) { volume } else { 0.0 };
                let mut samples = data.samples.lock().unwrap();
                let mut frames = 0;
                for frame in out.chunks_mut(channels) {
                    gain += (target - gain).clamp(-step, step);
                    let silent = gain <= 0.0 && target <= 0.0 && !data.playing.load(Relaxed);
                    let (left, right) = if silent || samples.len() < 2 {
                        (0.0, 0.0)
                    } else {
                        frames += 1;
                        (samples.pop_front().unwrap() * gain, samples.pop_front().unwrap() * gain)
                    };
                    match frame {
                        [mono] => *mono = T::from_sample((left + right) / 2.0),
                        [l, r, rest @ ..] => {
                            *l = T::from_sample(left);
                            *r = T::from_sample(right);
                            rest.fill(T::from_sample(0.0));
                        }
                        [] => {}
                    }
                }
                data.played.fetch_add(frames, Relaxed);
            },
            move |e| {
                use cpal::ErrorKind::{RealtimeDenied, Xrun};
                if !matches!(e.kind(), Xrun | RealtimeDenied) {
                    errors.broken.store(true, Relaxed);
                }
            },
            None,
        )
    }
}

struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: u32,
    time_base: Option<TimeBase>,
    /// До этого места звук пропускаем: перемотка в контейнере точна только до куска.
    skip_until: f64,
    ended: bool,
    scratch: Vec<f32>,
}

impl Decoder {
    fn open(load: &Load, current: &Arc<AtomicU64>) -> Result<Self> {
        let broken = |e: DecodeError| Error::Unavailable(format!("Файл трека не читается: {e}"));
        let reader = Reader::new(load.file.clone(), current.clone(), load.generation);
        let source = MediaSourceStream::new(Box::new(reader), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("m4a");
        let mut format = symphonia::default::get_probe().probe(&hint, source, FormatOptions::default(), MetadataOptions::default()).map_err(broken)?;
        let track = format.first_track_known_codec(TrackType::Audio).ok_or_else(|| Error::Unavailable("В файле нет звука".into()))?;
        let (id, time_base) = (track.id, track.time_base);
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| Error::Unavailable("В файле нет звука".into()))?;
        let rate = params.sample_rate.unwrap_or(44_100);
        let decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(broken)?;
        let mut ended = false;
        if load.start > 0.0 {
            let time = Time::try_from_secs_f64(load.start).unwrap_or_default();
            match format.seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(id) }) {
                Ok(_) => {}
                Err(DecodeError::SeekError(_)) => ended = true, // За концом трека играть нечего, это не ошибка.
                Err(e) => return Err(broken(e)),
            }
        }
        Ok(Self { format, decoder, track: id, rate, time_base, skip_until: load.start, ended, scratch: vec![] })
    }

    /// Следующий кусок в `pcm`, стерео. `false`: трек кончился.
    fn next(&mut self, pcm: &mut Vec<f32>) -> Result<bool> {
        pcm.clear();
        if self.ended {
            return Ok(false);
        }
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(false),
                Err(DecodeError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(e) => return Err(Error::Unavailable(format!("Файл трека не читается: {e}"))),
            };
            if packet.track_id != self.track {
                continue;
            }
            let audio = match self.decoder.decode(&packet) {
                Ok(audio) => audio,
                Err(DecodeError::DecodeError(_)) => continue, // Испорченный кусочек слышен меньше, чем остановка.
                Err(e) => return Err(Error::Unavailable(format!("Файл трека не читается: {e}"))),
            };
            let channels = audio.spec().channels().count().max(1);
            self.rate = audio.spec().rate();
            self.scratch.resize(audio.samples_interleaved(), 0.0);
            audio.copy_to_slice_interleaved(&mut self.scratch);
            let frames = self.scratch.len() / channels;
            let mut skip = 0;
            if self.skip_until > 0.0 {
                let at = self.time_base.and_then(|t| t.calc_time(packet.pts)).map_or(f64::MAX, |t| t.as_secs_f64());
                skip = (((self.skip_until - at) * self.rate as f64).max(0.0) as usize).min(frames);
                if skip == frames {
                    continue;
                }
                self.skip_until = 0.0;
            }
            for frame in self.scratch.chunks_exact(channels).skip(skip) {
                pcm.push(frame[0]);
                pcm.push(if channels > 1 { frame[1] } else { frame[0] });
            }
            return Ok(true);
        }
    }
}

/// Перевод частоты трека в частоту устройства: обычно 44,1 кГц в 48.
struct Resample {
    inner: FftFixedIn<f32>,
    input: Vec<Vec<f32>>,
}

impl Resample {
    const CHUNK: usize = 1024;

    fn new(from: u32, to: u32) -> Result<Self> {
        let inner = FftFixedIn::new(from as usize, to as usize, Self::CHUNK, 2, 2).map_err(|e| Error::Unavailable(format!("Не удалось включить звук: {e}")))?;
        Ok(Self { inner, input: vec![vec![], vec![]] })
    }

    fn push(&mut self, pcm: &[f32], last: bool) -> Vec<f32> {
        for frame in pcm.chunks_exact(2) {
            self.input[0].push(frame[0]);
            self.input[1].push(frame[1]);
        }
        let mut out = vec![];
        while self.input[0].len() >= Self::CHUNK || last && !self.input[0].is_empty() {
            let n = self.input[0].len().min(Self::CHUNK);
            let mut chunk: Vec<Vec<f32>> = self.input.iter_mut().map(|c| c.drain(..n).collect()).collect();
            chunk.iter_mut().for_each(|c| c.resize(Self::CHUNK, 0.0));
            if let Ok(done) = self.inner.process(&chunk, None) {
                out.extend(done[0].iter().zip(&done[1]).flat_map(|(l, r)| [*l, *r]));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(name: &str, start: f64) -> Decoder {
        let file = Arc::new(TrackFile::complete(format!("{}/tests/{name}", env!("CARGO_MANIFEST_DIR")).into()).unwrap());
        Decoder::open(&Load { generation: 1, file, start }, &Arc::new(AtomicU64::new(1))).unwrap()
    }

    /// Высота тона по переходам через ноль. В файлах она растёт на 100 Гц каждые 10 секунд, начиная с 300.
    fn pitch(pcm: &[f32], rate: u32) -> f64 {
        let left: Vec<f32> = pcm.iter().step_by(2).copied().collect();
        // Порог нужен, чтобы шум кодека около нуля не считался за колебания.
        let (mut crossings, mut below) = (0, false);
        for s in &left {
            if *s < -0.1 {
                below = true;
            } else if *s > 0.1 && below {
                (crossings, below) = (crossings + 1, false);
            }
        }
        crossings as f64 * rate as f64 / left.len() as f64
    }

    fn read(decoder: &mut Decoder, seconds: f64) -> Vec<f32> {
        let (mut all, mut pcm) = (vec![], vec![]);
        while (all.len() as f64) < seconds * decoder.rate as f64 * 2.0 && decoder.next(&mut pcm).unwrap() {
            all.append(&mut pcm);
        }
        all
    }

    #[test]
    fn plays_what_youtube_sends_and_seeks_precisely() {
        for name in ["fragmented.m4a", "video.mp4"] {
            let whole = read(&mut open(name, 0.0), f64::MAX);
            let seconds = whole.len() as f64 / 2.0 / 44_100.0;
            assert!((seconds - 40.0).abs() < 0.1, "{name}: {seconds}");
            for (start, expected) in [(0.0, 300.0), (11.0, 400.0), (15.0, 400.0), (38.0, 600.0), (3.3, 300.0)] {
                let mut decoder = open(name, start);
                let hz = pitch(&read(&mut decoder, 1.5), decoder.rate);
                assert!((hz - expected).abs() < 8.0, "{name} с {start} с: {hz} Гц вместо {expected}");
            }
            // За полсекунды до смены тона перемотка обязана попасть в прежний.
            let mut decoder = open(name, 19.5);
            let half = read(&mut decoder, 0.4);
            assert!((pitch(&half, 44_100) - 400.0).abs() < 8.0, "{name}: перемотка неточная, {}", pitch(&half, 44_100));
        }
    }

    #[test]
    fn a_jump_past_the_end_just_ends() {
        for name in ["fragmented.m4a", "video.mp4"] {
            assert!(read(&mut open(name, 400.0), 1.0).len() < 44_100, "{name}");
        }
    }

    #[test]
    fn resampling_keeps_the_pitch_and_the_length() {
        let mut decoder = open("fragmented.m4a", 0.0);
        let mut resample = Resample::new(44_100, 48_000).unwrap();
        let (mut out, mut pcm) = (vec![], vec![]);
        loop {
            let more = decoder.next(&mut pcm).unwrap();
            out.extend(resample.push(&pcm, !more));
            if !more {
                break;
            }
        }
        assert!((out.len() as f64 / 2.0 / 48_000.0 - 40.0).abs() < 0.1);
        assert!((pitch(&out[48_000 * 2 * 15..48_000 * 2 * 16], 48_000) - 400.0).abs() < 8.0);
    }

    #[test]
    fn garbage_is_an_error_not_a_crash() {
        let dir = crate::media::tests::dir("garbage");
        std::fs::write(dir.join("x.m4a"), vec![7u8; 100_000]).unwrap();
        let file = Arc::new(TrackFile::complete(dir.join("x.m4a")).unwrap());
        assert!(Decoder::open(&Load { generation: 1, file, start: 0.0 }, &Arc::new(AtomicU64::new(1))).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
