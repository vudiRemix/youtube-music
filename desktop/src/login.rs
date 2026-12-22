//! Вход в аккаунт. Страницу Google показывает WebView2: движок Edge, который уже есть в Windows.
//! Пароль программа не видит, ей достаются только cookies youtube.com после входа.

use crate::error::{Error, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const FLAG: &str = "--login";

fn profile(root: &Path) -> PathBuf {
    root.join("login")
}

/// Открывает окно и ждёт. Человек закрыл его сам: `Cancelled`.
pub fn ask(root: &Path) -> Result<String> {
    // Остатки истёкшего входа выглядят как действующий вход, поэтому начинаем с чистого листа.
    clean(root);
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe).arg(FLAG).arg(root).arg(std::process::id().to_string()).stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let mut answer = String::new();
    child.stdout.take().expect("вывод перехвачен").read_to_string(&mut answer)?;
    child.wait()?;
    clean(root);
    match answer.strip_prefix('!') {
        Some(error) => Err(Error::Unavailable(error.to_owned())),
        None if answer.is_empty() => Err(Error::Cancelled),
        None => Ok(answer),
    }
}

/// Edge отпускает свои файлы не сразу.
pub fn clean(root: &Path) {
    let dir = profile(root);
    for _ in 0..20 {
        if !dir.exists() || std::fs::remove_dir_all(&dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Само окно. Ответ уходит в стандартный вывод: cookies, `!ошибка` или ничего.
/// `owner`: номер процесса программы. Закрылась она, закрывается и окно.
pub fn window(root: &Path, owner: u32) {
    use std::io::Write;
    std::thread::spawn(move || {
        imp::wait(owner);
        std::process::exit(0);
    });
    imp::keep_output();
    let answer = imp::show(root).unwrap_or_else(|e| format!("!{e}"));
    let _ = std::io::stdout().write_all(answer.as_bytes());
}

#[cfg(not(windows))]
mod imp {
    pub fn show(_: &std::path::Path) -> Result<String, &'static str> {
        Err("Вход пока есть только в версии для Windows")
    }

    pub fn keep_output() {}

    pub fn wait(_: u32) {
        std::thread::park();
    }
}

#[cfg(windows)]
mod imp {
    use super::profile;
    use crate::account::{Cookies, SITE};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::path::Path;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, GetCookiesCompletedHandler, NavigationCompletedEventHandler, ProcessFailedEventHandler, SourceChangedEventHandler, take_pwstr};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HANDLE_FLAG_INHERIT, HWND, LPARAM, LRESULT, RECT, SetHandleInformation, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    use windows::Win32::Graphics::Gdi::HBRUSH;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, HRESULT, HSTRING, Interface, PCWSTR, PWSTR, Result, s, w};

    /// Загрузчик WebView2 от Microsoft. Сам движок стоит в Windows, загрузчик только находит его.
    const LOADER: &[u8] = include_bytes!("../webview2/WebView2Loader.dll");
    const LOGIN: &str = "https://accounts.google.com/ServiceLogin?service=youtube&hl=ru&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26app%3Ddesktop%26next%3D%252F";
    const NO_ENGINE: &str = "В этой Windows нет WebView2, без него страницу Google не показать. Установите его с сайта Microsoft: go.microsoft.com/fwlink/p/?LinkId=2124703";

    type Create = unsafe extern "system" fn(PCWSTR, PCWSTR, *mut c_void, *mut c_void) -> HRESULT;

    thread_local! {
        static VIEW: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
        static ANSWER: RefCell<String> = const { RefCell::new(String::new()) };
    }

    pub fn show(root: &Path) -> std::result::Result<String, String> {
        unsafe { open(root) }.map_err(|e| if e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) { NO_ENGINE.into() } else { broken(&e) })?;
        let mut message = MSG::default();
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(ANSWER.take())
    }

    /// Без этого процессы Edge держат канал ответа открытым, и программа ждёт, пока закроются они все.
    pub fn keep_output() {
        unsafe {
            if let Ok(output) = GetStdHandle(STD_OUTPUT_HANDLE) {
                let _ = SetHandleInformation(output, HANDLE_FLAG_INHERIT.0, Default::default());
            }
        }
    }

    /// Ждёт, пока процесс не закончится.
    pub fn wait(process: u32) {
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) {
                WaitForSingleObject(process, INFINITE);
            }
        }
    }

    fn broken(error: &windows::core::Error) -> String {
        format!("Окно входа не открылось: {error}")
    }

    unsafe fn open(root: &Path) -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let create = loader(root)?;
            let window = create_window()?;
            let profile = HSTRING::from(profile(root).as_path());
            let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
                or_finish(window, result.and_then(|_| add_view(window, &environment.expect("создано"))));
                Ok(())
            }));
            create(PCWSTR::null(), PCWSTR(profile.as_ptr()), std::ptr::null_mut(), done.as_raw()).ok()?;
            let _ = ShowWindow(window, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(window);
            Ok(())
        }
    }

    unsafe fn loader(root: &Path) -> Result<Create> {
        let path = root.join("bin").join("WebView2Loader.dll");
        if !std::fs::read(&path).is_ok_and(|bytes| bytes == LOADER) {
            std::fs::create_dir_all(root.join("bin"))?;
            std::fs::write(&path, LOADER)?;
        }
        unsafe {
            let library = LoadLibraryW(&HSTRING::from(path.as_path()))?;
            let create = GetProcAddress(library, s!("CreateCoreWebView2EnvironmentWithOptions")).ok_or_else(windows::core::Error::from_thread)?;
            Ok(std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(create))
        }
    }

    unsafe fn create_window() -> Result<HWND> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: w!("OhangLogin"),
                hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH(6 as _), // COLOR_WINDOW + 1: белый, как страница, которая сейчас загрузится.
                ..Default::default()
            };
            RegisterClassW(&class);
            let mut area = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&raw mut area as _), Default::default())?;
            let scale = GetDpiForSystem() as i32;
            let (width, height) = ((540 * scale / 96).min(area.right - area.left), (740 * scale / 96).min(area.bottom - area.top));
            let (x, y) = ((area.left + area.right - width) / 2, (area.top + area.bottom - height) / 2);
            let window = CreateWindowExW(Default::default(), class.lpszClassName, w!("Вход в Google · Оҳанг"), WS_OVERLAPPEDWINDOW, x, y, width, height, None, None, Some(instance), None)?;
            let dark = BOOL(1);
            let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &raw const dark as _, size_of::<BOOL>() as u32);
            Ok(window)
        }
    }

    unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match message {
            WM_SIZE => fit(window),
            WM_SETFOCUS => VIEW.with_borrow(|view| {
                if let Some(view) = view {
                    let _ = unsafe { view.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
                }
            }),
            WM_DESTROY => unsafe {
                if let Some(view) = VIEW.take() {
                    let _ = view.Close();
                }
                PostQuitMessage(0);
            },
            _ => return unsafe { DefWindowProcW(window, message, w, l) },
        }
        LRESULT(0)
    }

    fn fit(window: HWND) {
        VIEW.with_borrow(|view| {
            let mut area = RECT::default();
            if let Some(view) = view {
                let _ = unsafe { GetClientRect(window, &mut area).and_then(|_| view.SetBounds(area)) };
            }
        });
    }

    /// Закрываем сообщением: изнутри обработчика движок убирать нельзя.
    fn finish(window: HWND, answer: String) {
        ANSWER.set(answer);
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    fn or_finish(window: HWND, result: Result<()>) {
        if let Err(e) = result {
            finish(window, format!("!{}", broken(&e)));
        }
    }

    unsafe fn add_view(window: HWND, environment: &ICoreWebView2Environment) -> Result<()> {
        let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, view| {
            or_finish(window, result.and_then(|_| unsafe { start(window, view.expect("создано")) }));
            Ok(())
        }));
        unsafe { environment.CreateCoreWebView2Controller(window, &done) }
    }

    unsafe fn start(window: HWND, view: ICoreWebView2Controller) -> Result<()> {
        unsafe {
            let page = view.CoreWebView2()?;
            page.Settings()?.SetAreDevToolsEnabled(false)?;
            let mut token = 0;
            // Адрес в заголовке: видно, что пароль спрашивает настоящий Google.
            let title = SourceChangedEventHandler::create(Box::new(move |page, _| {
                if let Some(host) = page.and_then(|p| host(&p)) {
                    let _ = SetWindowTextW(window, &HSTRING::from(format!("{host} · Оҳанг")));
                }
                Ok(())
            }));
            page.add_SourceChanged(&title, &mut token)?;
            let loaded = NavigationCompletedEventHandler::create(Box::new(move |page, _| {
                if let Some(page) = page.filter(|p| host(p).is_some_and(|h| SITE.split_once("://").is_some_and(|(_, own)| own == h))) {
                    or_finish(window, take_cookies(window, &page));
                }
                Ok(())
            }));
            page.add_NavigationCompleted(&loaded, &mut token)?;
            let failed = ProcessFailedEventHandler::create(Box::new(move |_, event| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(event) = event {
                    event.ProcessFailedKind(&mut kind)?;
                }
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                    finish(window, "!Окно входа закрылось из-за ошибки в Edge. Попробуйте ещё раз".into());
                }
                Ok(())
            }));
            page.add_ProcessFailed(&failed, &mut token)?;
            VIEW.set(Some(view.clone()));
            fit(window);
            view.SetIsVisible(true)?;
            let own = format!("{SITE}/login");
            page.Navigate(&HSTRING::from(if SITE.contains("youtube.com") { LOGIN } else { &own }))?;
            view.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        }
    }

    fn host(page: &ICoreWebView2) -> Option<String> {
        let mut source = PWSTR::null();
        unsafe { page.Source(&mut source) }.ok()?;
        let source = take_pwstr(source);
        Some(source.split_once("://")?.1.split(['/', '?', '#']).next()?.to_owned())
    }

    /// Страница YouTube открывается и до входа, поэтому смотрим, есть ли среди cookies ключ аккаунта.
    unsafe fn take_cookies(window: HWND, page: &ICoreWebView2) -> Result<()> {
        let done = GetCookiesCompletedHandler::create(Box::new(move |result, list| {
            let list = result.and_then(|_| unsafe { read(&list.expect("создано")) });
            match list {
                Ok(cookies) if Cookies::parse(&cookies).signed_in() => finish(window, cookies),
                Ok(_) => {}
                Err(e) => or_finish(window, Err(e)),
            }
            Ok(())
        }));
        unsafe { page.cast::<ICoreWebView2_2>()?.CookieManager()?.GetCookies(&HSTRING::from(SITE), &done) }
    }

    unsafe fn read(list: &ICoreWebView2CookieList) -> Result<String> {
        let mut count = 0;
        let mut cookies = vec![];
        unsafe {
            list.Count(&mut count)?;
            for i in 0..count {
                let cookie = list.GetValueAtIndex(i)?;
                let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
                cookie.Name(&mut name)?;
                cookie.Value(&mut value)?;
                cookies.push(format!("{}={}", take_pwstr(name), take_pwstr(value)));
            }
        }
        Ok(cookies.join("; "))
    }
}
