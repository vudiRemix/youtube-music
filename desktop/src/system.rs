//! То, что бывает только в Windows: медиаклавиши с карточкой трека и тёмные меню.

#[cfg(windows)]
mod imp {
    use crate::core::{Msg, PlayerView};
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
    use std::ffi::c_void;
    use std::sync::mpsc::Sender;
    use std::time::Duration;

    unsafe extern "system" {
        fn LoadLibraryA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(library: *mut c_void, name: *const u8) -> *mut c_void;
    }

    /// Системные меню по умолчанию белые. Тёмными их делает функция без имени, под номером 135
    /// (`SetPreferredAppMode`): ею же пользуется Проводник. Если её нет, меню останутся белыми.
    pub fn dark_menus() {
        const SET_APP_MODE: usize = 135;
        const FORCE_DARK: i32 = 2;
        unsafe {
            let library = LoadLibraryA(c"uxtheme.dll".as_ptr().cast());
            if library.is_null() {
                return;
            }
            let function = GetProcAddress(library, SET_APP_MODE as *const u8);
            if !function.is_null() {
                let set_app_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(function);
                set_app_mode(FORCE_DARK);
            }
        }
    }

    pub struct MediaKeys {
        controls: MediaControls,
        shown: Option<String>,
    }

    impl MediaKeys {
        pub fn new(window: &slint::Window, core: Sender<Msg>) -> Option<Self> {
            let handle = window.with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut c_void),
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

#[cfg(not(windows))]
mod imp {
    use crate::core::{Msg, PlayerView};
    use std::sync::mpsc::Sender;

    pub fn dark_menus() {}

    pub struct MediaKeys;

    impl MediaKeys {
        pub fn new(_: &slint::Window, _: Sender<Msg>) -> Option<Self> {
            None
        }
        pub fn show(&mut self, _: &PlayerView, _: f64) {}
    }
}

pub use imp::{MediaKeys, dark_menus};
