mod hotkeys;
mod restart_song;
mod skip_outro;
mod skip_warning;

use crate::config::Config;
use crate::util::api::Api;

pub fn init(api: &Api, config: &Config) -> Result<(), String> {
    if let Some(hotkey) = config.gameplay.restart_song_key {
        restart_song::init(api, hotkey.code())?;
    }
    if config.gameplay.skip_outro {
        if let Err(error) = skip_outro::init(api) {
            api.log_warn(&format!("SkipOutro init failed: {error}"));
        }
    }
    skip_warning::register_skip_warning(api, config.gameplay.skip_warning)
}

pub fn shutdown_all() {
    skip_warning::shutdown();
    skip_outro::shutdown();
    restart_song::shutdown();
}
