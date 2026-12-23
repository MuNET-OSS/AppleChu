use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::HMODULE;

use crate::util::api::API;
use crate::util::iat_hook::hook_iat;
use crate::util::logging::{decode_pipe_line, TAG_AIMEIO, TAG_CHUNIIO};

type OutputDebugStringAFn = unsafe extern "system" fn(*const c_char);
type OutputDebugStringWFn = unsafe extern "system" fn(*const u16);

const DEBUG_IMPORT_DLLS: [&str; 3] = [
    "KERNEL32.dll",
    "api-ms-win-core-debug-l1-1-0.dll",
    "api-ms-win-core-debug-l1-1-1.dll",
];

// 同一进程（如 64 位 AM Daemon）可能同时加载 ChuniIO 与 AimeIO，各自独立槽位避免相互覆盖
static CHUNIIO_ORIG_A: AtomicUsize = AtomicUsize::new(0);
static CHUNIIO_ORIG_W: AtomicUsize = AtomicUsize::new(0);
static AIMEIO_ORIG_A: AtomicUsize = AtomicUsize::new(0);
static AIMEIO_ORIG_W: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
pub enum IoDebugTarget {
    ChuniIo,
    AimeIo,
}

impl IoDebugTarget {
    const fn tag(self) -> &'static str {
        match self {
            Self::ChuniIo => TAG_CHUNIIO,
            Self::AimeIo => TAG_AIMEIO,
        }
    }
}

/// 为外部 IO DLL 安装 OutputDebugStringA/W IAT 钩子，将其调试输出按模块标签转发到日志。
///
/// # Safety
/// `module` 必须指向已加载且与当前进程同架构的 PE 模块。
pub unsafe fn install(module: HMODULE, target: IoDebugTarget) -> bool {
    let (orig_a, orig_w, detour_a, detour_w) = match target {
        IoDebugTarget::ChuniIo => (
            &CHUNIIO_ORIG_A,
            &CHUNIIO_ORIG_W,
            chuniio_debug_a as *const (),
            chuniio_debug_w as *const (),
        ),
        IoDebugTarget::AimeIo => (
            &AIMEIO_ORIG_A,
            &AIMEIO_ORIG_W,
            aimeio_debug_a as *const (),
            aimeio_debug_w as *const (),
        ),
    };

    let mut installed = false;
    for dll in DEBUG_IMPORT_DLLS {
        if let Some(original) = hook_iat(module as usize, dll, "OutputDebugStringA", detour_a) {
            let _ = orig_a.compare_exchange(0, original as usize, Ordering::SeqCst, Ordering::SeqCst);
            installed = true;
        }
        if let Some(original) = hook_iat(module as usize, dll, "OutputDebugStringW", detour_w) {
            let _ = orig_w.compare_exchange(0, original as usize, Ordering::SeqCst, Ordering::SeqCst);
            installed = true;
        }
    }
    installed
}

unsafe fn emit_ansi(tag: &str, message: *const c_char, orig: &AtomicUsize) {
    if !message.is_null() {
        let bytes = CStr::from_ptr(message).to_bytes();
        let text = decode_pipe_line(bytes);
        log_lines(tag, &text);
    }

    let original = orig.load(Ordering::SeqCst);
    if original != 0 {
        let original: OutputDebugStringAFn = std::mem::transmute(original);
        original(message);
    }
}

unsafe fn emit_wide(tag: &str, message: *const u16, orig: &AtomicUsize) {
    if !message.is_null() {
        let mut len = 0usize;
        while *message.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(message, len);
        let text = String::from_utf16_lossy(slice);
        log_lines(tag, &text);
    }

    let original = orig.load(Ordering::SeqCst);
    if original != 0 {
        let original: OutputDebugStringWFn = std::mem::transmute(original);
        original(message);
    }
}

fn log_lines(tag: &str, text: &str) {
    let Some(api) = API.get() else {
        return;
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            api.log_info_tagged(tag, trimmed);
        }
    }
}

unsafe extern "system" fn chuniio_debug_a(message: *const c_char) {
    emit_ansi(IoDebugTarget::ChuniIo.tag(), message, &CHUNIIO_ORIG_A);
}

unsafe extern "system" fn chuniio_debug_w(message: *const u16) {
    emit_wide(IoDebugTarget::ChuniIo.tag(), message, &CHUNIIO_ORIG_W);
}

unsafe extern "system" fn aimeio_debug_a(message: *const c_char) {
    emit_ansi(IoDebugTarget::AimeIo.tag(), message, &AIMEIO_ORIG_A);
}

unsafe extern "system" fn aimeio_debug_w(message: *const u16) {
    emit_wide(IoDebugTarget::AimeIo.tag(), message, &AIMEIO_ORIG_W);
}
