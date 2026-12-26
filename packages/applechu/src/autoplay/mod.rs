#[cfg(target_arch = "x86")]
mod autoplay;

#[cfg(target_arch = "x86")]
pub use autoplay::{is_enabled, is_track_tainted, on_before_result_settle, was_used};

#[cfg(not(target_arch = "x86"))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(not(target_arch = "x86"))]
pub fn was_used() -> bool {
    false
}

#[cfg(not(target_arch = "x86"))]
pub fn is_track_tainted() -> bool {
    false
}

use crate::config::{Config, VirtualKey};
use crate::util::api::Api;

pub fn init_all(api: &Api, hotkey: VirtualKey) {
    #[cfg(target_arch = "x86")]
    {
        autoplay::init(api, hotkey.code());
        autoplay::init_upload_guard(api);
    }
    #[cfg(not(target_arch = "x86"))]
    let _ = (api, hotkey);
}

pub fn is_config_enabled(config: &Config) -> bool {
    config.gameplay.autoplay_key.is_some()
}

pub fn shutdown_all() {
    #[cfg(target_arch = "x86")]
    {
        autoplay::shutdown_upload_guard();
        autoplay::shutdown();
    }
}
