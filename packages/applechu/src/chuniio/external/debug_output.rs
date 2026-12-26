use windows_sys::Win32::Foundation::HMODULE;

use crate::util::api::API;
use crate::util::debug_output::{self, IoDebugTarget};

pub fn install(module: HMODULE) {
    if unsafe { debug_output::install(module, IoDebugTarget::ChuniIo) } {
        log_info("External ChuniIO debug output capture enabled");
    } else {
        log_info("External ChuniIO debug output capture unavailable");
    }
}

pub fn uninstall(module: HMODULE) {
    debug_output::uninstall(module);
}

pub fn log_init_status(component: &str, status: i32) {
    let code = u32::from_ne_bytes(status.to_ne_bytes());
    let message = format!("External ChuniIO {component} initialization returned 0x{code:08X}");
    if status < 0 {
        if let Some(api) = API.get() {
            api.log_warn(&message);
        }
    } else {
        log_info(&message);
    }
}

fn log_info(message: &str) {
    if let Some(api) = API.get() {
        api.log_info(message);
    }
}
