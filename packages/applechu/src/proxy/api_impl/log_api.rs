use std::ffi::{c_char, CStr};

use crate::proxy::loader::log::{current_external_mod_tag, log_tagged};
use crate::util::logging::LogLevel;

unsafe fn message_from_ptr(msg: *const c_char) -> Option<String> {
    if msg.is_null() {
        return None;
    }
    Some(CStr::from_ptr(msg).to_string_lossy().into_owned())
}

pub unsafe extern "C" fn api_log_info(msg: *const c_char) {
    if let Some(text) = message_from_ptr(msg) {
        let tag = current_external_mod_tag();
        log_tagged(LogLevel::Info, &tag, &text);
    }
}

pub unsafe extern "C" fn api_log_warn(msg: *const c_char) {
    if let Some(text) = message_from_ptr(msg) {
        let tag = current_external_mod_tag();
        log_tagged(LogLevel::Warn, &tag, &text);
    }
}

pub unsafe extern "C" fn api_log_error(msg: *const c_char) {
    if let Some(text) = message_from_ptr(msg) {
        let tag = current_external_mod_tag();
        log_tagged(LogLevel::Error, &tag, &text);
    }
}
