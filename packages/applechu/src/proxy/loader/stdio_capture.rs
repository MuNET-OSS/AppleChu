//! 游戏侧（x86）原生 stdout/stderr 匿名管道捕获与多 CRT 流重绑。
//!
//! 游戏本体链接 `msvcr110.dll`，而第三方 ChuniIO / ChuMod DLL 可能链接 `msvcrt.dll`、
//! `msvcr120.dll`、`msvcr100.dll` 或 `ucrtbase.dll`；通过永久持有 master 写句柄并为每个
//! 已加载 CRT 复制独立句柄副本，避免跨 CRT 关闭共享句柄导致后续输出失效或崩溃。

use std::collections::HashSet;
use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use once_cell::sync::Lazy;
use windows_sys::Win32::Foundation::{CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::util::logging::{
    decode_pipe_line, is_external_io_tag, LogLevel, StdioDeduper, MAX_PIPE_LINE_BYTES, TAG_CHUSAN,
};
use crate::util::win32::handle_from_value;

const _O_TEXT: i32 = 0x4000;
const _IONBF: i32 = 4;

// 经典 x86 CRT（msvcrt / msvcr100 / msvcr110 / msvcr120）的 FILE 大小为 0x20，_file 偏移为 0x10
const CLASSIC_X86_FILE_SIZE: usize = 0x20;
const CLASSIC_X86_IOB_STDOUT_OFFSET: usize = CLASSIC_X86_FILE_SIZE;
const CLASSIC_X86_IOB_STDERR_OFFSET: usize = CLASSIC_X86_FILE_SIZE * 2;
const CLASSIC_X86_FILE_FD_OFFSET: usize = 0x10;

const CLASSIC_CRTS: &[&str] = &[
    "msvcr110.dll",
    "msvcr110d.dll",
    "msvcrt.dll",
    "msvcr120.dll",
    "msvcr100.dll",
];
const UCRT_MODULES: &[&str] = &["ucrtbase.dll", "ucrtbased.dll"];

type IobFuncFn = unsafe extern "C" fn() -> *mut c_void;
type AcrtIobFuncFn = unsafe extern "C" fn(u32) -> *mut c_void;
type SetvbufFn = unsafe extern "C" fn(*mut c_void, *mut c_char, i32, usize) -> i32;
type OpenOsfhandleFn = unsafe extern "C" fn(isize, i32) -> i32;
type Dup2Fn = unsafe extern "C" fn(i32, i32) -> i32;
type CloseFn = unsafe extern "C" fn(i32) -> i32;
type FilenoFn = unsafe extern "C" fn(*mut c_void) -> i32;

static INSTALLED: AtomicBool = AtomicBool::new(false);
static MASTER_STDOUT_WRITE: AtomicUsize = AtomicUsize::new(0);
static MASTER_STDERR_WRITE: AtomicUsize = AtomicUsize::new(0);
static BOUND_MODULES: Lazy<Mutex<HashSet<usize>>> = Lazy::new(|| Mutex::new(HashSet::new()));
static IO_DEDUPER: Lazy<StdioDeduper> = Lazy::new(StdioDeduper::new);

pub(crate) fn record_io_line(tag: &str, message: &str) {
    if is_external_io_tag(tag) {
        IO_DEDUPER.record_io(message);
    }
}

/// 在释放 `STATE` 锁后调用，创建匿名管道并接管当前进程已加载 CRT 的 stdout/stderr。
pub(crate) fn install() {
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

    MASTER_STDOUT_WRITE.store(out_w as usize, Ordering::Release);
    MASTER_STDERR_WRITE.store(err_w as usize, Ordering::Release);

    unsafe {
        let _ = SetStdHandle(STD_OUTPUT_HANDLE, out_w);
        let _ = SetStdHandle(STD_ERROR_HANDLE, err_w);
    }

    rebind_loaded_crts();

    spawn_reader(out_r as usize, LogLevel::Info);
    spawn_reader(err_r as usize, LogLevel::Error);
}

/// 扫描并重绑新加载的 CRT 模块，供外部 ChuniIO / ChuMod DLL 加载后调用。
pub(crate) fn rebind_loaded_crts() {
    if !INSTALLED.load(Ordering::Acquire) {
        return;
    }
    let master_out = MASTER_STDOUT_WRITE.load(Ordering::Acquire);
    let master_err = MASTER_STDERR_WRITE.load(Ordering::Acquire);
    if master_out == 0 || master_err == 0 {
        return;
    }
    let master_out = handle_from_value(master_out);
    let master_err = handle_from_value(master_err);

    for name in CLASSIC_CRTS {
        let module = find_loaded_module(name);
        if module.is_null() || !mark_module_bound(module as usize) {
            continue;
        }
        unsafe {
            rebind_classic_crt(module, master_out, master_err);
        }
    }

    for name in UCRT_MODULES {
        let module = find_loaded_module(name);
        if module.is_null() || !mark_module_bound(module as usize) {
            continue;
        }
        unsafe {
            rebind_ucrt(module, master_out, master_err);
        }
    }

    // 始终让标准句柄指向永久持有的 master 句柄，避免被任一 CRT _close 影响
    unsafe {
        let _ = SetStdHandle(STD_OUTPUT_HANDLE, master_out);
        let _ = SetStdHandle(STD_ERROR_HANDLE, master_err);
    }
}

fn create_local_pipe() -> Option<(HANDLE, HANDLE)> {
    let mut read: HANDLE = null_mut();
    let mut write: HANDLE = null_mut();
    if unsafe { CreatePipe(&mut read, &mut write, null(), 0) } == 0 {
        return None;
    }
    Some((read, write))
}

fn find_loaded_module(name: &str) -> *mut c_void {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { GetModuleHandleW(wide.as_ptr()) }
}

fn mark_module_bound(addr: usize) -> bool {
    let Ok(mut set) = BOUND_MODULES.lock() else {
        return false;
    };
    set.insert(addr)
}

unsafe fn resolve<T>(module: *mut c_void, name: &[u8]) -> Option<T> {
    let proc = GetProcAddress(module, name.as_ptr())?;
    Some(std::mem::transmute_copy(&proc))
}

fn duplicate_master_write(master: HANDLE) -> Option<HANDLE> {
    let mut dup: HANDLE = null_mut();
    let process = unsafe { GetCurrentProcess() };
    let ok = unsafe {
        DuplicateHandle(
            process,
            master,
            process,
            &mut dup,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if ok != 0 && !dup.is_null() {
        Some(dup)
    } else {
        None
    }
}

unsafe fn rebind_fd(
    open_osfhandle: OpenOsfhandleFn,
    dup2: Dup2Fn,
    close_fd: CloseFn,
    master: HANDLE,
    target_fd: i32,
) -> bool {
    let Some(dup) = duplicate_master_write(master) else {
        return false;
    };
    let new_fd = open_osfhandle(dup as isize, _O_TEXT);
    if new_fd < 0 {
        let _ = CloseHandle(dup);
        return false;
    }
    if new_fd != target_fd {
        let rc = dup2(new_fd, target_fd);
        let _ = close_fd(new_fd);
        if rc != 0 {
            return false;
        }
    }
    true
}

unsafe fn rebind_classic_crt(module: *mut c_void, master_out: HANDLE, master_err: HANDLE) {
    let (
        Some(open_osfhandle),
        Some(dup2),
        Some(close_fd),
        Some(iob_func),
        Some(fileno),
        Some(setvbuf),
    ) = (
        resolve::<OpenOsfhandleFn>(module, b"_open_osfhandle\0"),
        resolve::<Dup2Fn>(module, b"_dup2\0"),
        resolve::<CloseFn>(module, b"_close\0"),
        resolve::<IobFuncFn>(module, b"__iob_func\0"),
        resolve::<FilenoFn>(module, b"_fileno\0"),
        resolve::<SetvbufFn>(module, b"setvbuf\0"),
    )
    else {
        return;
    };

    let base = iob_func() as *mut u8;
    if base.is_null() {
        return;
    }

    for (master, target_fd, offset) in [
        (master_out, 1, CLASSIC_X86_IOB_STDOUT_OFFSET),
        (master_err, 2, CLASSIC_X86_IOB_STDERR_OFFSET),
    ] {
        if !rebind_fd(open_osfhandle, dup2, close_fd, master, target_fd) {
            continue;
        }
        let stream = base.add(offset);
        let cur = fileno(stream.cast());
        if cur != target_fd {
            // 仅当偏移处的值与 _fileno 返回一致时才覆写，防止 ABI 差异破坏内存
            let fd_slot = stream.add(CLASSIC_X86_FILE_FD_OFFSET) as *mut i32;
            if *fd_slot == cur {
                *fd_slot = target_fd;
            }
        }
        let _ = setvbuf(stream.cast(), null_mut(), _IONBF, 0);
    }
}

unsafe fn rebind_ucrt(module: *mut c_void, master_out: HANDLE, master_err: HANDLE) {
    let (
        Some(open_osfhandle),
        Some(dup2),
        Some(close_fd),
        Some(acrt_iob_func),
        Some(fileno),
        Some(setvbuf),
    ) = (
        resolve::<OpenOsfhandleFn>(module, b"_open_osfhandle\0"),
        resolve::<Dup2Fn>(module, b"_dup2\0"),
        resolve::<CloseFn>(module, b"_close\0"),
        resolve::<AcrtIobFuncFn>(module, b"__acrt_iob_func\0"),
        resolve::<FilenoFn>(module, b"_fileno\0"),
        resolve::<SetvbufFn>(module, b"setvbuf\0"),
    )
    else {
        return;
    };

    for (master, target_fd) in [(master_out, 1), (master_err, 2)] {
        if !rebind_fd(open_osfhandle, dup2, close_fd, master, target_fd) {
            continue;
        }
        let stream = acrt_iob_func(target_fd as u32);
        if !stream.is_null() && fileno(stream) == target_fd {
            let _ = setvbuf(stream, null_mut(), _IONBF, 0);
        }
    }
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
    if !line.is_empty() && !IO_DEDUPER.should_suppress_stdio(&line) {
        super::log::log_tagged(level, TAG_CHUSAN, &line);
    }
}
