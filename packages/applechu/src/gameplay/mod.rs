mod end_play;
mod hotkeys;
pub(crate) mod immediate_save;
mod play_music_hook;
mod restart_song;
mod result_retry;
mod skip_outro;
mod skip_song;
mod skip_version_check;
mod skip_warning;
pub(crate) mod state_machine;
pub(crate) mod upsert_symbols;

use crate::config::Config;
use crate::util::api::Api;

pub fn init(api: &Api, config: &Config) -> Result<(), String> {
    if let Some(hotkey) = config.gameplay.restart_song_key {
        restart_song::init(api, hotkey.code())?;
    }
    if let Some(hotkey) = config.gameplay.skip_song_key {
        if let Err(error) = skip_song::init(api, hotkey.code()) {
            api.log_warn(&format!("SkipSong init failed: {error}"));
        }
    }
    if let Some(hotkey) = config.gameplay.end_play_key {
        if let Err(error) = end_play::init(api, hotkey.code()) {
            api.log_warn(&format!("EndPlay init failed: {error}"));
        }
    }
    if config.gameplay.skip_outro {
        if let Err(error) = skip_outro::init(api) {
            api.log_warn(&format!("SkipOutro init failed: {error}"));
        }
    }
    skip_warning::register_skip_warning(api, config.gameplay.skip_warning)?;
    if config.advanced.skip_version_check {
        if let Err(error) = skip_version_check::init(api) {
            api.log_warn(&format!("SkipVersionCheck init failed: {error}"));
        }
    }
    if config.gameplay.immediate_save {
        if let Err(err) = immediate_save::init(api) {
            api.log_warn(&format!("ImmediateSave init skipped: {err}"));
        }
    }
    if config.gameplay.result_retry {
        if let Err(err) = result_retry::init(api) {
            api.log_warn(&format!("ResultRetry init skipped: {err}"));
        }
    }
    Ok(())
}

pub fn shutdown_all() {
    result_retry::shutdown();
    immediate_save::shutdown();
    skip_version_check::shutdown();
    skip_warning::shutdown();
    skip_outro::shutdown();
    end_play::shutdown();
    skip_song::shutdown();
    restart_song::shutdown();
}
