mod hotkeys;
mod restart_song;
mod skip_warning;

use crate::config::Config;
use crate::util::api::Api;

pub fn init(api: &Api, config: &Config) -> Result<(), String> {
    if let Some(hotkey) = config.gameplay.restart_song_key {
        restart_song::init(api, hotkey.code())?;
    }
    skip_warning::register_skip_warning(api, config.gameplay.skip_warning)
}

pub fn shutdown_all() {
    skip_warning::shutdown();
    restart_song::shutdown();
}
