use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use applechu::util::logging::{
    decode_pipe_line, is_external_io_tag, LogLevel, StdioDeduper, MAX_PIPE_LINE_BYTES,
    TAG_AMDAEMON,
};
use applechu::util::win32::handle_from_value;
use once_cell::sync::Lazy;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Pipes::CreatePipe;

const _O_TEXT: i32 = 0x4000;
const _IONBF: i32 = 4;
// x64 MSVCR110 的 FILE 结构大小为 0x30，stdout/stderr 分别位于槽位 1 和 2，_file 偏移为 0x1c
const MSVCR110_FILE_SIZE: usize = 0x30;
const MSVCR110_IOB_STDOUT_OFFSET: usize = MSVCR110_FILE_SIZE;
const MSVCR110_IOB_STDERR_OFFSET: usize = MSVCR110_FILE_SIZE * 2;
const MSVCR110_FILE_FD_OFFSET: usize = 0x1c;

type IobFuncFn = unsafe extern "C" fn() -> *mut c_void;
type SetvbufFn = unsafe extern "C" fn(*mut c_void, *mut c_char, i32, usize) -> i32;
type OpenOsfhandleFn = unsafe extern "C" fn(isize, i32) -> i32;
type Dup2Fn = unsafe extern "C" fn(i32, i32) -> i32;
type CloseFn = unsafe extern "C" fn(i32) -> i32;
type GetOsfhandleFn = unsafe extern "C" fn(i32) -> isize;
type FilenoFn = unsafe extern "C" fn(*mut c_void) -> i32;

static INSTALLED: AtomicBool = AtomicBool::new(false);
static IO_DEDUPER: Lazy<StdioDeduper> = Lazy::new(StdioDeduper::new);

pub(crate) fn record_io_line(tag: &str, message: &str) {
    if is_external_io_tag(tag) {
        IO_DEDUPER.record_io(message);
    }
}

fn msvcr110_module() -> *mut c_void {
    const RELEASE: [u16; 13] = [
        b'm' as u16,
        b's' as u16,
        b'v' as u16,
        b'c' as u16,
        b'r' as u16,
        b'1' as u16,
        b'1' as u16,
        b'0' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];
    const DEBUG: [u16; 14] = [
        b'm' as u16,
        b's' as u16,
        b'v' as u16,
        b'c' as u16,
        b'r' as u16,
        b'1' as u16,
        b'1' as u16,
        b'0' as u16,
        b'd' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];
    unsafe {
        let module = GetModuleHandleW(RELEASE.as_ptr());
        if !module.is_null() {
            module
        } else {
            GetModuleHandleW(DEBUG.as_ptr())
        }
    }
}

unsafe fn resolve<T>(module: *mut c_void, name: &[u8]) -> Option<T> {
    let proc = GetProcAddress(module, name.as_ptr())?;
    Some(std::mem::transmute_copy(&proc))
}

/// 管道非 TTY 时 MSVCR110 默认对 stdout 启用全缓冲，改为无缓冲以确保原生日志实时输出。
pub(crate) fn disable_stdout_buffering() {
    let module = msvcr110_module();
    if module.is_null() {
        return;
    }
    unsafe {
        let (Some(iob_func), Some(setvbuf)) = (
            resolve::<IobFuncFn>(module, b"__iob_func\0"),
            resolve::<SetvbufFn>(module, b"setvbuf\0"),
        ) else {
            return;
        };
        let stdout = (iob_func() as *mut u8).add(MSVCR110_IOB_STDOUT_OFFSET);
        let _ = setvbuf(stdout.cast(), null_mut(), _IONBF, 0);
    }
}

/// 手动启动时创建本地匿名管道接管 AM Daemon 原生 stdout/stderr，并按 [AMDaemon] 标签输出。
pub(crate) fn install_local_capture() {
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }

    let Some((out_r, out_w)) = create_local_pipe() else {
        INSTALLED.store(false, Ordering::Release);
        return;
    };
    let Some((err_r, err_w)) = create_local_pipe() else {
        unsafe {
            let _ = CloseHandle(out_r);
            let _ = CloseHandle(out_w);
        }
        INSTALLED.store(false, Ordering::Release);
        return;
    };

    let (stdout_ok, stderr_ok) = unsafe {
        (
            rebind_crt_stream(out_w, 1, STD_OUTPUT_HANDLE, MSVCR110_IOB_STDOUT_OFFSET),
            rebind_crt_stream(err_w, 2, STD_ERROR_HANDLE, MSVCR110_IOB_STDERR_OFFSET),
        )
    };
    if !stdout_ok {
        crate::console::warn("Failed to rebind AM Daemon CRT stdout stream");
    }
    if !stderr_ok {
        crate::console::warn("Failed to rebind AM Daemon CRT stderr stream");
    }

    spawn_reader(out_r as usize, LogLevel::Info);
    spawn_reader(err_r as usize, LogLevel::Error);
}

fn create_local_pipe() -> Option<(HANDLE, HANDLE)> {
    let mut read: HANDLE = null_mut();
    let mut write: HANDLE = null_mut();
    if unsafe { CreatePipe(&mut read, &mut write, null(), 0) } == 0 {
        return None;
    }
    Some((read, write))
}

unsafe fn rebind_crt_stream(
    pipe_write: HANDLE,
    target_fd: i32,
    std_handle_id: u32,
    iob_offset: usize,
) -> bool {
    let module = msvcr110_module();
    if module.is_null() {
        let _ = SetStdHandle(std_handle_id, pipe_write);
        return false;
    }

    let (
        Some(open_osfhandle),
        Some(dup2),
        Some(close_fd),
        Some(get_osfhandle),
        Some(iob_func),
        Some(fileno),
        Some(setvbuf),
    ) = (
        resolve::<OpenOsfhandleFn>(module, b"_open_osfhandle\0"),
        resolve::<Dup2Fn>(module, b"_dup2\0"),
        resolve::<CloseFn>(module, b"_close\0"),
        resolve::<GetOsfhandleFn>(module, b"_get_osfhandle\0"),
        resolve::<IobFuncFn>(module, b"__iob_func\0"),
        resolve::<FilenoFn>(module, b"_fileno\0"),
        resolve::<SetvbufFn>(module, b"setvbuf\0"),
    )
    else {
        let _ = SetStdHandle(std_handle_id, pipe_write);
        return false;
    };

    let new_fd = open_osfhandle(pipe_write as isize, _O_TEXT);
    if new_fd < 0 {
        let _ = SetStdHandle(std_handle_id, pipe_write);
        return false;
    }

    if new_fd != target_fd {
        if dup2(new_fd, target_fd) != 0 {
            let _ = close_fd(new_fd);
            return false;
        }
        let _ = close_fd(new_fd);
    }

    // _close(new_fd) 会关闭原始 pipe_write，必须从目标 fd 取回仍有效的 OS 句柄再设置 StdHandle
    let active = get_osfhandle(target_fd);
    if active != -1 && active != 0 {
        let _ = SetStdHandle(std_handle_id, active as HANDLE);
    }

    let stream = (iob_func() as *mut u8).add(iob_offset);
    let cur = fileno(stream.cast());
    if cur != target_fd {
        let fd_slot = stream.add(MSVCR110_FILE_FD_OFFSET) as *mut i32;
        if *fd_slot == cur {
            *fd_slot = target_fd;
        }
    }
    let _ = setvbuf(stream.cast(), null_mut(), _IONBF, 0);
    true
}

fn spawn_reader(read_handle: usize, level: LogLevel) {
    std::thread::spawn(move || {
        let handle = handle_from_value(read_handle);
        let mut chunk = [0u8; 4096];
        let mut pending = Vec::new();
        loop {
            let mut bytes_read = 0u32;
            let ok = unsafe {
                ReadFile(
                    handle,
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    &mut bytes_read,
                    null_mut(),
                )
            };
            if ok == 0 || bytes_read == 0 {
                break;
            }
            pending.extend_from_slice(&chunk[..bytes_read as usize]);
            while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                emit_line(level, &pending[..pos]);
                pending.drain(..=pos);
            }
            // 限制无换行长流的内存累积，超限后按块刷出
            if pending.len() >= MAX_PIPE_LINE_BYTES {
                emit_line(level, &pending);
                pending.clear();
            }
        }
        if !pending.is_empty() {
            emit_line(level, &pending);
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
    });
}

fn emit_line(level: LogLevel, raw: &[u8]) {
    let line = decode_pipe_line(raw);
    if !line.is_empty() && !IO_DEDUPER.should_suppress_amdaemon(&line) {
        crate::console::write_tagged(level, TAG_AMDAEMON, &line, None);
    }
}
