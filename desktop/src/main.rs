//! Оҳанг для компьютера: музыка с YouTube без браузера.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod audio;
mod core;
mod covers;
mod error;
mod jam;
mod login;
mod media;
mod model;
mod music;
mod queue;
mod store;
mod sync;
mod system;
mod window;
mod youtube;
mod ytdlp;

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    // Программа открывает окно входа отдельным процессом: закрылся процесс, и память браузера свободна.
    let mut args = std::env::args_os().skip(1);
    if let (Some(flag), Some(dir), Some(owner)) = (args.next(), args.next(), args.next()) && flag == login::FLAG {
        login::window(dir.as_ref(), owner.to_string_lossy().parse().unwrap_or_default());
        return Ok(());
    }

    // Меню рисует само окно. Системное в Windows белое и выбивается из тёмного вида.
    // Других потоков ещё нет, поэтому менять переменные безопасно.
    unsafe { std::env::set_var("SLINT_NO_MUDA", "1") };

    let paths = core::Paths::new();
    // Вторая копия испортила бы библиотеку первой: они пишут в один файл.
    let lock = paths.lock();
    if lock.as_ref().is_some_and(|file| file.try_lock().is_err()) {
        return AlreadyRunning::new()?.run();
    }
    window::run(paths)
}
