use std::ffi::{c_char, CStr};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use once_cell::sync::OnceCell;
use windows_sys::Win32::Foundation::{
    DuplicateHandle, DUPLICATE_SAME_ACCESS, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, WriteFile, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Console::{
    AllocConsole, FreeConsole, GetConsoleMode, GetStdHandle, SetConsoleMode, SetConsoleOutputCP,
    SetConsoleTitleW, WriteConsoleW, ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
    STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use applechu::util::hash;
use applechu::util::logging::{
    encode_pipe_records, format_ansi_lines_with_tag_and_body, format_lines_with_tag, os_version,
    BodyColor, LogLevel, ANSI_CYAN, ANSI_GRAY, TAG_APPLECHU_AMDAEMON,
};
use applechu::util::win32;

const CP_UTF8: u32 = 65001;
const TITLE: &[u16] = &[
    b'A' as u16,
    b'p' as u16,
    b'p' as u16,
    b'l' as u16,
    b'e' as u16,
    b'C' as u16,
    b'h' as u16,
    b'u' as u16,
    b' ' as u16,
    b'A' as u16,
    b'M' as u16,
    b' ' as u16,
    b'D' as u16,
    b'a' as u16,
    b'e' as u16,
    b'm' as u16,
    b'o' as u16,
    b'n' as u16,
    0,
];

static OUTPUT: AtomicUsize = AtomicUsize::new(0);
static MANAGED_PIPE: AtomicUsize = AtomicUsize::new(0);
static ANSI_ENABLED: AtomicBool = AtomicBool::new(false);
static LOG_PATH: OnceCell<PathBuf> = OnceCell::new();
static WRITE_LOCK: Mutex<()> = Mutex::new(());

extern "system" {
    fn GetLocalTime(system_time: *mut SystemTime);
}

#[repr(C)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

pub(crate) fn initialize(base_dir: &str) -> bool {
    let crash_handler_enabled = winhttp::amdaemon::crash_handler_enabled(base_dir);

    if let Some(pipe_handle) = managed_log_pipe_handle() {
        // 托管模式下 applechu-amdaemon.log 由父进程独占写入，子进程只通过管道上报
        MANAGED_PIPE.store(pipe_handle, Ordering::Release);
        crate::stdio_capture::disable_stdout_buffering();
        print_banner();
        if crash_handler_enabled {
            crate::crash::install();
        }
        info("AM Daemon proxy started on the game console");
        return true;
    }

    let log_path = std::path::Path::new(base_dir).join("applechu-amdaemon.log");
    let _ = std::fs::write(&log_path, []);
    let _ = std::fs::write(std::path::Path::new(base_dir).join("amdaemon.exe.log"), []);
    let _ = std::fs::remove_file(std::path::Path::new(base_dir).join("hijack_diag.log"));
    let _ = std::fs::remove_file(std::path::Path::new(base_dir).join("bootstrap_diag.log"));
    let _ = LOG_PATH.set(log_path);

    let inherited = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    let inherited =
        (!inherited.is_null() && inherited != INVALID_HANDLE_VALUE).then_some(inherited);

    // 继承来的控制台/管道属于父进程（cmd 窗口、wine 终端），不是自己开的窗口，
    // 既不需要隐藏也没法隐藏：HideWindow 只该拦住「新建控制台窗口」这一步。
    // Wine 下 AttachConsole(父进程) 不可用，父进程是 Linux shell，没有 Windows 控制台可挂
    if inherited.is_some() || winhttp::amdaemon::hide_window(base_dir) {
        return start_on(inherited, crash_handler_enabled, "AM Daemon proxy started");
    }

    unsafe {
        // AM Daemon 可能继承启动器的隐藏控制台，先脱离再创建可见诊断窗口
        let _ = FreeConsole();
        let allocated = AllocConsole() != 0;
        let _ = SetConsoleOutputCP(CP_UTF8);
        let _ = SetConsoleTitleW(TITLE.as_ptr());
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        if !allocated || !set_output(handle, true, true) {
            return false;
        }
    }
    crate::stdio_capture::install_local_capture();
    print_banner();
    if crash_handler_enabled {
        crate::crash::install();
    }
    info("AM Daemon proxy started");
    true
}

fn managed_log_pipe_handle() -> Option<usize> {
    let raw = std::env::var(winhttp::amdaemon::LOG_PIPE_HANDLE_ENV).ok()?;
    let value = raw.trim().parse::<usize>().ok()?;
    (value != 0 && value != INVALID_HANDLE_VALUE as usize).then_some(value)
}

fn start_on(handle: Option<HANDLE>, crash_handler_enabled: bool, message: &str) -> bool {
    // None 表示有意不往控制台写（只落文件日志），不算失败
    let ready = handle
        .map(|handle| set_output(handle, false, false))
        .unwrap_or(true);
    // 即使没有控制台（如 HideWindow 模式），仍接管原生 stdout/stderr 以便写入日志文件
    crate::stdio_capture::install_local_capture();
    print_banner();
    if crash_handler_enabled {
        crate::crash::install();
    }
    info(message);
    ready
}

fn set_output(handle: HANDLE, configure: bool, is_allocated_console: bool) -> bool {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return false;
    }
    // 在 _dup2 重绑 fd 1 之前复制输出句柄，避免旧 fd 1 被关闭时顺带关掉真实控制台/终端句柄
    let output_handle = duplicate_output_handle(handle, is_allocated_console);
    OUTPUT.store(output_handle as usize, Ordering::Release);
    ANSI_ENABLED.store(
        console_ansi_enabled(output_handle, configure),
        Ordering::Release,
    );
    true
}

fn duplicate_output_handle(handle: HANDLE, is_allocated_console: bool) -> HANDLE {
    let mut dup: HANDLE = std::ptr::null_mut();
    let process = unsafe { GetCurrentProcess() };
    if unsafe {
        DuplicateHandle(
            process,
            handle,
            process,
            &mut dup,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    } != 0
        && !dup.is_null()
        && dup != INVALID_HANDLE_VALUE
    {
        return dup;
    }
    if is_allocated_console {
        const CONOUT: [u16; 8] = [
            b'C' as u16,
            b'O' as u16,
            b'N' as u16,
            b'O' as u16,
            b'U' as u16,
            b'T' as u16,
            b'$' as u16,
            0,
        ];
        let conout = unsafe {
            CreateFileW(
                CONOUT.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if !conout.is_null() && conout != INVALID_HANDLE_VALUE {
            return conout;
        }
    }
    handle
}

fn console_ansi_enabled(handle: HANDLE, configure: bool) -> bool {
    let mut mode = 0;
    if unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
        return false;
    }
    if !configure {
        return mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0;
    }
    unsafe {
        SetConsoleMode(
            handle,
            mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        ) != 0
    }
}

fn print_banner() {
    let version = applechu::config::VERSION;
    let separator = "------------------------------------------------------------";
    let hash_code = win32::module_path(print_banner as *const ())
        .and_then(hash::sha256_file)
        .unwrap_or_else(|| "unknown".to_owned());

    write_with_body(LogLevel::Info, separator, Some(ANSI_CYAN));
    write_with_body(
        LogLevel::Info,
        &format!("AppleChu {version} Nya~ "),
        Some(ANSI_CYAN),
    );
    write_with_body(
        LogLevel::Info,
        &format!("OS: {}", os_version()),
        Some(ANSI_GRAY),
    );
    write_with_body(
        LogLevel::Info,
        &format!("Hash Code: {hash_code}"),
        Some(ANSI_GRAY),
    );
    write_with_body(LogLevel::Info, separator, Some(ANSI_CYAN));
    write_with_body(LogLevel::Info, "Service: AM Daemon", Some(ANSI_GRAY));
    write_with_body(LogLevel::Info, "Service Arch: x64", Some(ANSI_GRAY));
    write_with_body(LogLevel::Info, separator, Some(ANSI_CYAN));
}

pub(crate) fn log(message: &str) {
    info(message);
}

pub(crate) fn info(message: &str) {
    write(LogLevel::Info, message);
}

pub(crate) fn warn(message: &str) {
    write(LogLevel::Warn, message);
}

pub(crate) fn error(message: &str) {
    write(LogLevel::Error, message);
}

fn write(level: LogLevel, message: &str) {
    write_tagged(level, TAG_APPLECHU_AMDAEMON, message, None);
}

fn write_with_body(level: LogLevel, message: &str, body: Option<&str>) {
    write_tagged(level, TAG_APPLECHU_AMDAEMON, message, body);
}

pub(crate) fn write_tagged(level: LogLevel, tag: &str, message: &str, body: Option<&str>) {
    let mut time: SystemTime = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut time) };
    let text = format_lines_with_tag(time.hour, time.minute, time.second, level, tag, message);

    let debug_text = text.replace('\n', "\r\n");
    let mut debug_line = debug_text.encode_utf16().collect::<Vec<_>>();
    debug_line.push(0);

    unsafe {
        OutputDebugStringW(debug_line.as_ptr());
    }

    let managed_pipe = MANAGED_PIPE.load(Ordering::Acquire);
    if managed_pipe != 0 {
        let payload = encode_pipe_records(level, BodyColor::from_ansi(body), tag, message);
        let mut written = 0u32;
        // 托管管道同样加锁串行化，防止多行崩溃报告并发写入时记录交错
        let _guard = if crate::crash::is_reporting() {
            WRITE_LOCK.try_lock().ok()
        } else {
            WRITE_LOCK.lock().ok()
        };
        unsafe {
            let _ = WriteFile(
                managed_pipe as HANDLE,
                payload.as_ptr(),
                u32::try_from(payload.len()).unwrap_or(u32::MAX),
                &mut written,
                std::ptr::null_mut(),
            );
        }
        return;
    }

    crate::stdio_capture::record_io_line(tag, message);

    // 崩溃上报期间可能与持锁线程重入，改用 try_lock 避免异常处理器死锁
    let _guard = if crate::crash::is_reporting() {
        WRITE_LOCK.try_lock().ok()
    } else {
        WRITE_LOCK.lock().ok()
    };

    if let Some(path) = LOG_PATH.get() {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = file.write_all(text.as_bytes());
            let _ = file.flush();
        }
    }

    unsafe {
        let handle = OUTPUT.load(Ordering::Acquire) as HANDLE;
        if handle.is_null() {
            return;
        }
        let colored;
        let console_text = if ANSI_ENABLED.load(Ordering::Acquire) {
            let body_ansi = body.unwrap_or_else(|| level.ansi());
            colored = format_ansi_lines_with_tag_and_body(
                time.hour,
                time.minute,
                time.second,
                level,
                tag,
                message,
                body_ansi,
            );
            colored.as_str()
        } else {
            text.as_str()
        };
        let console_text = console_text.replace('\n', "\r\n");
        let line = console_text.encode_utf16().collect::<Vec<_>>();
        let mut written = 0;
        if WriteConsoleW(
            handle,
            line.as_ptr(),
            line.len() as u32,
            &mut written,
            std::ptr::null(),
        ) == 0
        {
            // 句柄被重定向到文件或管道时不是控制台，WriteConsoleW 必然失败，按字节写回退
            let plain = text.replace('\n', "\r\n");
            let _ = WriteFile(
                handle,
                plain.as_ptr(),
                plain.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            );
        }
    }
}

/// 供 AppleChu 独立 Api 使用的日志 ABI
pub(crate) unsafe extern "C" fn standalone_logger(
    level: LogLevel,
    tag: *const c_char,
    message: *const c_char,
) {
    if message.is_null() {
        return;
    }
    let tag_owned;
    let tag = if tag.is_null() {
        TAG_APPLECHU_AMDAEMON
    } else {
        tag_owned = CStr::from_ptr(tag).to_string_lossy();
        tag_owned.as_ref()
    };
    let message = CStr::from_ptr(message).to_string_lossy();
    write_tagged(level, tag, &message, None);
}
