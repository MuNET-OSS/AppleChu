use std::cell::RefCell;
use std::ffi::{c_char, c_void};
use std::io::Write;
use std::marker::PhantomData;

use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Console::WriteConsoleW;
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

use crate::util::logging::{
    format_ansi_lines_with_tag, format_ansi_lines_with_tag_and_body, format_lines_with_tag,
    LogLevel, TAG_APPLECHU,
};

pub use crate::util::logging::ANSI_CYAN;

use super::state::{LoaderState, OutputSink, STATE};

thread_local! {
    static ACTIVE_MOD_NAME: RefCell<Option<(*const u8, usize)>> = const { RefCell::new(None) };
}

/// 在调用外部 ChuMod 回调期间借用其名称切片，避免 16ms on_frame 热路径分配堆内存。
pub(crate) struct ActiveModGuard<'a> {
    previous: Option<(*const u8, usize)>,
    _marker: PhantomData<&'a str>,
}

impl<'a> ActiveModGuard<'a> {
    pub(crate) fn enter(name: &'a str) -> Self {
        let previous = ACTIVE_MOD_NAME.with(|slot| slot.replace(Some((name.as_ptr(), name.len()))));
        Self {
            previous,
            _marker: PhantomData,
        }
    }
}

impl Drop for ActiveModGuard<'_> {
    fn drop(&mut self) {
        let previous = self.previous.take();
        ACTIVE_MOD_NAME.with(|slot| {
            slot.replace(previous);
        });
    }
}

/// 解析当前调用来自哪个外部 ChuMod；先读线程上下文，未命中时再按调用栈反查模块句柄。
pub(crate) fn current_external_mod_tag() -> String {
    if let Some((ptr, len)) = ACTIVE_MOD_NAME.with(|slot| *slot.borrow()) {
        // SAFETY: ActiveModGuard 生命周期严格限定在同步回调内，且仅由有效 &str 写入
        let name = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(ptr, len)) };
        return name.to_owned();
    }

    let modules: Vec<(usize, String)> = STATE
        .lock()
        .map(|state| {
            state
                .mods
                .iter()
                .map(|m| (m.handle as usize, m.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    if modules.is_empty() {
        return TAG_APPLECHU.to_owned();
    }

    let mut frames = [std::ptr::null_mut::<c_void>(); 8];
    // SAFETY: frames 数组位于当前栈帧且长度固定，RtlCaptureStackBackTrace 仅写入返回地址指针。
    let count = unsafe {
        RtlCaptureStackBackTrace(
            1,
            frames.len() as u32,
            frames.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    } as usize;
    for frame in &frames[..count] {
        let Some(base) = crate::util::win32::module_base((*frame).cast()) else {
            continue;
        };
        if let Some((_, name)) = modules.iter().find(|(handle, _)| *handle == base) {
            return name.clone();
        }
    }

    TAG_APPLECHU.to_owned()
}

extern "system" {
    fn GetLocalTime(st: *mut SYSTEMTIME);
}

#[repr(C)]
struct SYSTEMTIME {
    w_year: u16,
    w_month: u16,
    w_day_of_week: u16,
    w_day: u16,
    w_hour: u16,
    w_minute: u16,
    w_second: u16,
    w_milliseconds: u16,
}

/// 打印一行 banner（无 [级别] 标签，正文用指定 ANSI 色；文件输出去色）
pub fn write_banner_line(state: &mut LoaderState, ansi: &str, msg: &str) {
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        let plain = format_lines_with_tag(
            st.w_hour,
            st.w_minute,
            st.w_second,
            LogLevel::Info,
            TAG_APPLECHU,
            msg,
        );
        if let Some(ref mut f) = state.log_file {
            let _ = f.write_all(plain.as_bytes());
            let _ = f.flush();
        }
        if let Some(ref mut f) = state.current_mod_log_file {
            let _ = f.write_all(plain.as_bytes());
            let _ = f.flush();
        }

        let colored = format_ansi_lines_with_tag_and_body(
            st.w_hour,
            st.w_minute,
            st.w_second,
            LogLevel::Info,
            TAG_APPLECHU,
            msg,
            ansi,
        );
        write_output(state.output, &plain, &colored);
    }
}

pub fn write_log_inner(state: &mut LoaderState, msg: &str) {
    write_log_inner_tagged(state, LogLevel::Info, TAG_APPLECHU, msg);
}

pub fn write_log_inner_level(state: &mut LoaderState, level: LogLevel, msg: &str) {
    write_log_inner_tagged(state, level, TAG_APPLECHU, msg);
}

pub fn write_log_inner_tagged(state: &mut LoaderState, level: LogLevel, tag: &str, msg: &str) {
    super::stdio_capture::record_io_line(tag, msg);
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);

        let plain = format_lines_with_tag(st.w_hour, st.w_minute, st.w_second, level, tag, msg);

        if let Some(ref mut f) = state.log_file {
            let _ = f.write_all(plain.as_bytes());
            let _ = f.flush();
        }
        if let Some(ref mut f) = state.current_mod_log_file {
            let _ = f.write_all(plain.as_bytes());
            let _ = f.flush();
        }

        let colored =
            format_ansi_lines_with_tag(st.w_hour, st.w_minute, st.w_second, level, tag, msg);
        write_output(state.output, &plain, &colored);
    }
}

fn write_output(output: OutputSink, plain: &str, colored: &str) {
    match output {
        OutputSink::None => {}
        OutputSink::Console {
            handle,
            ansi_enabled,
        } => {
            let text = if ansi_enabled { colored } else { plain };
            let utf16: Vec<u16> = text.encode_utf16().collect();
            let length = u32::try_from(utf16.len()).unwrap_or(u32::MAX);
            let mut written = 0u32;
            // SAFETY: 初始化输出时已排除无效句柄，UTF-16 缓冲区在同步调用期间保持有效。
            unsafe {
                WriteConsoleW(
                    handle,
                    utf16.as_ptr(),
                    length,
                    &mut written,
                    std::ptr::null(),
                );
            }
        }
        OutputSink::Stream(handle) => {
            let length = u32::try_from(plain.len()).unwrap_or(u32::MAX);
            let mut written = 0u32;
            // SAFETY: 初始化输出时已排除无效句柄，字符串缓冲区在同步调用期间保持有效。
            unsafe {
                WriteFile(
                    handle,
                    plain.as_ptr(),
                    length,
                    &mut written,
                    std::ptr::null_mut(),
                );
            }
        }
    }
}

pub fn log_tagged(level: LogLevel, tag: &str, msg: &str) {
    if let Ok(mut state) = STATE.lock() {
        write_log_inner_tagged(&mut state, level, tag, msg);
    }
}

/// 仅向游戏控制台输出（不写入 applechu.log），供 AM Daemon 管道合流显示使用。
pub fn log_console_only(level: LogLevel, tag: &str, body_ansi: Option<&str>, msg: &str) {
    if let Ok(state) = STATE.lock() {
        unsafe {
            let mut st: SYSTEMTIME = std::mem::zeroed();
            GetLocalTime(&mut st);
            let plain = format_lines_with_tag(st.w_hour, st.w_minute, st.w_second, level, tag, msg);
            let body = body_ansi.unwrap_or_else(|| level.ansi());
            let colored = format_ansi_lines_with_tag_and_body(
                st.w_hour,
                st.w_minute,
                st.w_second,
                level,
                tag,
                msg,
                body,
            );
            write_output(state.output, &plain, &colored);
        }
    }
}

pub fn log_info(msg: &str) {
    log_tagged(LogLevel::Info, TAG_APPLECHU, msg);
}

pub fn log_warn(msg: &str) {
    log_tagged(LogLevel::Warn, TAG_APPLECHU, msg);
}

pub fn log_error(msg: &str) {
    log_tagged(LogLevel::Error, TAG_APPLECHU, msg);
}

#[no_mangle]
pub unsafe extern "C" fn write_log_variadic(fmt: *const c_char, args: ...) {
    extern "C" {
        fn vsnprintf(buf: *mut u8, size: usize, fmt: *const c_char, args: *const c_void) -> i32;
    }
    let mut buf = [0u8; 480];
    let len = vsnprintf(
        buf.as_mut_ptr(),
        buf.len(),
        fmt,
        &args as *const _ as *const c_void,
    );
    let len = if len < 0 {
        0
    } else {
        len.min(buf.len() as i32 - 1)
    } as usize;
    let text = String::from_utf8_lossy(&buf[..len]);
    let tag = current_external_mod_tag();
    log_tagged(LogLevel::Info, &tag, &text);
}
