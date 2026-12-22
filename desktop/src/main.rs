//! Оҳанг для компьютера: музыка с YouTube без браузера.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod core;
mod covers;
mod error;
mod jam;
mod media;
mod model;
mod music;
mod queue;
mod store;
mod system;
mod window;
mod youtube;
mod ytdlp;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let paths = core::Paths::new();
    // Вторая копия испортила бы библиотеку первой: они пишут в один файл.
    let lock = paths.lock();
    if lock.as_ref().is_some_and(|file| file.try_lock().is_err()) {
        return AlreadyRunning::new()?.run();
    }
    window::run(paths)
}
