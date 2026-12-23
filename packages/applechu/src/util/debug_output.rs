use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use once_cell::sync::Lazy;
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

// 用固定槽位表为每个外部模块分配独立 detour，避免依赖易受 FPO 影响的 x86 栈回溯或 RWX 跳板
const MAX_SLOTS: usize = 16;

struct SlotMeta {
    module: usize,
    tag: String,
}

static SLOTS: Lazy<Mutex<[Option<SlotMeta>; MAX_SLOTS]>> =
    Lazy::new(|| Mutex::new(std::array::from_fn(|_| None)));
static ORIG_A: [AtomicUsize; MAX_SLOTS] = [const { AtomicUsize::new(0) }; MAX_SLOTS];
static ORIG_W: [AtomicUsize; MAX_SLOTS] = [const { AtomicUsize::new(0) }; MAX_SLOTS];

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

macro_rules! define_slot_detours {
    ($($idx:literal => ($fn_a:ident, $fn_w:ident)),+ $(,)?) => {
        $(
            unsafe extern "system" fn $fn_a(message: *const c_char) {
                emit_ansi_slot($idx, message);
            }
            unsafe extern "system" fn $fn_w(message: *const u16) {
                emit_wide_slot($idx, message);
            }
        )+
        const DETOURS_A: [OutputDebugStringAFn; MAX_SLOTS] = [$($fn_a),+];
        const DETOURS_W: [OutputDebugStringWFn; MAX_SLOTS] = [$($fn_w),+];
    };
}

define_slot_detours!(
    0 => (debug_a_0, debug_w_0),
    1 => (debug_a_1, debug_w_1),
    2 => (debug_a_2, debug_w_2),
    3 => (debug_a_3, debug_w_3),
    4 => (debug_a_4, debug_w_4),
    5 => (debug_a_5, debug_w_5),
    6 => (debug_a_6, debug_w_6),
    7 => (debug_a_7, debug_w_7),
    8 => (debug_a_8, debug_w_8),
    9 => (debug_a_9, debug_w_9),
    10 => (debug_a_10, debug_w_10),
    11 => (debug_a_11, debug_w_11),
    12 => (debug_a_12, debug_w_12),
    13 => (debug_a_13, debug_w_13),
    14 => (debug_a_14, debug_w_14),
    15 => (debug_a_15, debug_w_15),
);

/// 为外部 IO DLL 安装 OutputDebugStringA/W IAT 钩子。
///
/// # Safety
/// `module` 必须指向已加载且与当前进程同架构的 PE 模块。
pub unsafe fn install(module: HMODULE, target: IoDebugTarget) -> bool {
    install_for_module(module, target.tag())
}

/// 为任意外部模块安装 OutputDebugStringA/W IAT 钩子，将其调试输出按 `tag` 转发到日志。
///
/// # Safety
/// `module` 必须指向已加载且与当前进程同架构的 PE 模块。
pub unsafe fn install_for_module(module: HMODULE, tag: &str) -> bool {
    if module.is_null() {
        return false;
    }
    let module_addr = module as usize;
    let Some(idx) = acquire_slot(module_addr, tag) else {
        return false;
    };

    let detour_a = DETOURS_A[idx] as *const ();
    let detour_w = DETOURS_W[idx] as *const ();
    let mut installed = false;
    for dll in DEBUG_IMPORT_DLLS {
        if let Some(original) = hook_iat(module_addr, dll, "OutputDebugStringA", detour_a) {
            let _ = ORIG_A[idx].compare_exchange(
                0,
                original as usize,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            installed = true;
        }
        if let Some(original) = hook_iat(module_addr, dll, "OutputDebugStringW", detour_w) {
            let _ = ORIG_W[idx].compare_exchange(
                0,
                original as usize,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            installed = true;
        }
    }

    if !installed {
        release_slot(module_addr);
    }
    installed
}

/// 在模块卸载或热重载前还原 IAT 并释放调试输出钩子槽位。
pub fn uninstall(module: HMODULE) {
    if module.is_null() {
        return;
    }
    let module_addr = module as usize;
    let originals = {
        let slots = SLOTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slots
            .iter()
            .enumerate()
            .find(|(_, slot)| slot.as_ref().is_some_and(|meta| meta.module == module_addr))
            .map(|(idx, _)| {
                (
                    ORIG_A[idx].load(Ordering::SeqCst),
                    ORIG_W[idx].load(Ordering::SeqCst),
                )
            })
    };

    // FreeLibrary 可能因其他引用计数未真正卸载模块，释放槽位前先还原 IAT
    if let Some((orig_a, orig_w)) = originals {
        for dll in DEBUG_IMPORT_DLLS {
            if orig_a != 0 {
                unsafe {
                    let _ = hook_iat(module_addr, dll, "OutputDebugStringA", orig_a as *const ());
                }
            }
            if orig_w != 0 {
                unsafe {
                    let _ = hook_iat(module_addr, dll, "OutputDebugStringW", orig_w as *const ());
                }
            }
        }
    }

    release_slot(module_addr);
}

fn acquire_slot(module_addr: usize, tag: &str) -> Option<usize> {
    let mut slots = SLOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((idx, slot)) = slots
        .iter_mut()
        .enumerate()
        .find(|(_, slot)| slot.as_ref().is_some_and(|meta| meta.module == module_addr))
    {
        if let Some(meta) = slot.as_mut() {
            meta.tag = tag.to_owned();
        }
        return Some(idx);
    }
    if let Some((idx, slot)) = slots
        .iter_mut()
        .enumerate()
        .find(|(_, slot)| slot.is_none())
    {
        *slot = Some(SlotMeta {
            module: module_addr,
            tag: tag.to_owned(),
        });
        ORIG_A[idx].store(0, Ordering::SeqCst);
        ORIG_W[idx].store(0, Ordering::SeqCst);
        return Some(idx);
    }
    None
}

fn release_slot(module_addr: usize) {
    let mut slots = SLOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (idx, slot) in slots.iter_mut().enumerate() {
        if slot.as_ref().is_some_and(|meta| meta.module == module_addr) {
            *slot = None;
            ORIG_A[idx].store(0, Ordering::SeqCst);
            ORIG_W[idx].store(0, Ordering::SeqCst);
        }
    }
}

fn slot_tag(idx: usize) -> Option<String> {
    let slots = SLOTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    slots[idx].as_ref().map(|meta| meta.tag.clone())
}

unsafe fn emit_ansi_slot(idx: usize, message: *const c_char) {
    if !message.is_null() {
        if let Some(tag) = slot_tag(idx) {
            let bytes = CStr::from_ptr(message).to_bytes();
            let text = decode_pipe_line(bytes);
            log_lines(&tag, &text);
        }
    }

    let original = ORIG_A[idx].load(Ordering::SeqCst);
    if original != 0 {
        let original: OutputDebugStringAFn = std::mem::transmute(original);
        original(message);
    }
}

unsafe fn emit_wide_slot(idx: usize, message: *const u16) {
    if !message.is_null() {
        if let Some(tag) = slot_tag(idx) {
            let mut len = 0usize;
            while *message.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(message, len);
            let text = String::from_utf16_lossy(slice);
            log_lines(&tag, &text);
        }
    }

    let original = ORIG_W[idx].load(Ordering::SeqCst);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_allocation_reuses_same_module_and_releases_cleanly() {
        let mod_a = 0x1000_0001usize;
        let mod_b = 0x1000_0002usize;

        let idx_a = acquire_slot(mod_a, "duolinguo").expect("应能分配槽位 A");
        let idx_b = acquire_slot(mod_b, "ChuniIO").expect("应能分配槽位 B");
        assert_ne!(idx_a, idx_b);
        assert_eq!(slot_tag(idx_a).as_deref(), Some("duolinguo"));
        assert_eq!(slot_tag(idx_b).as_deref(), Some("ChuniIO"));

        let idx_a_again = acquire_slot(mod_a, "DuolinguoRenamed").expect("应复用原槽位");
        assert_eq!(idx_a_again, idx_a);
        assert_eq!(slot_tag(idx_a).as_deref(), Some("DuolinguoRenamed"));

        ORIG_A[idx_a].store(0xDEAD_BEEF, Ordering::SeqCst);
        release_slot(mod_a);
        assert_eq!(slot_tag(idx_a), None);
        assert_eq!(ORIG_A[idx_a].load(Ordering::SeqCst), 0);

        release_slot(mod_b);
        assert_eq!(slot_tag(idx_b), None);
    }
}
