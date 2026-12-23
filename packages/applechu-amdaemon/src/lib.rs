#![allow(dead_code, non_snake_case)]

#[cfg(not(target_arch = "x86_64"))]
compile_error!(
    "applechu-amdaemon 必须使用 x86_64-pc-windows-msvc 编译；游戏侧 winhttp.dll 才使用 i686 目标"
);

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

extern crate winhttp as applechu;

// 转发公共基础设施模块，不包含 AM Daemon 专用实现
pub use applechu::{config, iohook, module_registry, platform, util};

mod amdaemon_patch;
mod amvideo_loader;
mod command_line;
mod console;
mod crash;
mod dns;
mod epay;
mod ewf;
mod exit_trace;
mod hwmon;
mod hwreset;
mod netenv;
mod nusec;
mod openssl;
mod startup;
mod stdio_capture;

use windows_sys::Win32::Foundation::{BOOL, HMODULE, TRUE};
use windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls;

const DLL_PROCESS_ATTACH: u32 = 1;
static MODULE: AtomicUsize = AtomicUsize::new(0);

#[used]
#[no_mangle]
pub static APPLECHU_AMDAEMON_BUILD_MARKER: [u8; applechu::config::BUILD_MARKER_LEN] =
    applechu::config::BUILD_MARKER_ARRAY;

// 导出引用该常量的函数，确保 MSVC LTO + /OPT:REF 下仍保留指纹字节供配置器校验
#[no_mangle]
pub extern "C" fn applechu_build_id() -> *const u8 {
    APPLECHU_AMDAEMON_BUILD_MARKER.as_ptr()
}

core::arch::global_asm!(
    ".globl DllMain",
    "DllMain:",
    "jmp {entry}",
    entry = sym dll_main,
);

pub(crate) fn module_handle() -> usize {
    MODULE.load(Ordering::Acquire)
}

unsafe extern "system" fn dll_main(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        MODULE.store(module as usize, Ordering::Release);
        DisableThreadLibraryCalls(module);
        amdaemon_patch::apply_pre_tls();
        startup::install();
    }

    TRUE
}
