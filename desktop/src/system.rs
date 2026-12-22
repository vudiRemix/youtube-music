//! То, что умеет только Windows: медиаклавиши, карточка трека и шифрование данных входа.

#[cfg(windows)]
mod imp {
    use crate::core::{Msg, PlayerView};
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
    use std::sync::mpsc::Sender;
    use std::time::Duration;

    pub struct MediaKeys {
        controls: MediaControls,
        shown: Option<String>,
    }

    impl MediaKeys {
        pub fn new(window: &slint::Window, core: Sender<Msg>) -> Option<Self> {
            let handle = window.with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
                _ => None,
            })??;
            let mut controls = MediaControls::new(PlatformConfig { display_name: "Оҳанг", dbus_name: "ohang", hwnd: Some(handle) }).ok()?;
            controls
                .attach(move |event| {
                    let msg = match event {
                        MediaControlEvent::Play => Msg::SetPlaying(true),
                        MediaControlEvent::Pause | MediaControlEvent::Stop => Msg::SetPlaying(false),
                        MediaControlEvent::Toggle => Msg::Toggle,
                        MediaControlEvent::Next => Msg::Next,
                        MediaControlEvent::Previous => Msg::Previous,
                        MediaControlEvent::SetPosition(MediaPosition(to)) => Msg::Seek(to.as_secs_f64()),
                        MediaControlEvent::Seek(SeekDirection::Forward) => Msg::SeekBy(10.0),
                        MediaControlEvent::Seek(SeekDirection::Backward) => Msg::SeekBy(-10.0),
                        _ => return,
                    };
                    let _ = core.send(msg);
                })
                .ok()?;
            Some(Self { controls, shown: None })
        }

        pub fn show(&mut self, view: &PlayerView, position: f64) {
            let Some(track) = &view.track else { return };
            if self.shown.as_ref() != Some(&track.id) {
                self.shown = Some(track.id.clone());
                let cover = crate::covers::track_url(track);
                let _ = self.controls.set_metadata(MediaMetadata {
                    title: Some(&track.title),
                    artist: Some(&track.artist),
                    album: None,
                    cover_url: Some(&cover),
                    duration: (track.seconds > 0).then(|| Duration::from_secs(track.seconds as u64)),
                });
            }
            let progress = Some(MediaPosition(Duration::from_secs_f64(position.max(0.0))));
            let _ = self.controls.set_playback(if view.playing { MediaPlayback::Playing { progress } } else { MediaPlayback::Paused { progress } });
        }
    }
}

/// Расшифровать сможет только этот же пользователь на этом же компьютере.
#[cfg(windows)]
mod secret {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

    fn call(data: &[u8], action: impl FnOnce(&CRYPT_INTEGER_BLOB, &mut CRYPT_INTEGER_BLOB) -> windows::core::Result<()>) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
        let mut output = CRYPT_INTEGER_BLOB::default();
        action(&input, &mut output).ok()?;
        // Windows отдаёт свою память: копируем и возвращаем ей.
        unsafe {
            let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(output.pbData.cast())));
            Some(bytes)
        }
    }

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        call(data, |input, output| unsafe { CryptProtectData(input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, output) })
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        call(data, |input, output| unsafe { CryptUnprotectData(input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, output) })
    }
}

/// Вход пока есть только в Windows, на других системах шифровать нечего.
#[cfg(not(windows))]
mod secret {
    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        Some(data.to_vec())
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        Some(data.to_vec())
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::core::{Msg, PlayerView};
    use std::sync::mpsc::Sender;

    pub struct MediaKeys;

    impl MediaKeys {
        pub fn new(_: &slint::Window, _: Sender<Msg>) -> Option<Self> {
            None
        }
        pub fn show(&mut self, _: &PlayerView, _: f64) {}
    }
}

pub use imp::MediaKeys;
pub use secret::{protect, unprotect};
