use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use crate::gameplay::hotkeys::EdgeHotkey;
use crate::gameplay::play_music_hook;
use crate::util::api::Api;

const STATE_FRAME_OFFSET: usize = 0x0C;
const PENDING_STATE_OFFSET: usize = 0x14;

static API: OnceLock<Api> = OnceLock::new();
static REGISTERED: AtomicBool = AtomicBool::new(false);
static HOTKEY: EdgeHotkey = EdgeHotkey::new();

pub fn init(api: &Api, key: i32) -> Result<(), String> {
    let _ = API.set(*api);
    play_music_hook::register_before(api, on_play_update_before)?;
    let (gauge_off, flag_off) = match play_music_hook::ensure_track_skip_symbols(api) {
        Ok(info) => info,
        Err(err) => {
            play_music_hook::unregister_before(on_play_update_before);
            return Err(err);
        }
    };
    REGISTERED.store(true, Ordering::Release);
    HOTKEY.configure(key);

    api.log_info(&format!(
        "SkipSong enabled: gauge=+0x{gauge_off:X}, flag=+0x{flag_off:X}/+0x{:X}",
        flag_off + 1
    ));
    Ok(())
}

pub fn shutdown() {
    HOTKEY.reset();
    if REGISTERED.swap(false, Ordering::AcqRel) {
        play_music_hook::unregister_before(on_play_update_before);
    }
}

unsafe fn on_play_update_before(this: *mut u8) {
    let pending = this
        .add(PENDING_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();
    if pending >= 0 {
        HOTKEY.reset();
        return;
    }

    // 进入 State_Play 首帧同步按键状态，避免开歌前按住热键误触发
    let frame_count = this.add(STATE_FRAME_OFFSET).cast::<u32>().read_unaligned();
    if frame_count == 0 {
        let _ = HOTKEY.poll();
        return;
    }

    if HOTKEY.poll() && play_music_hook::trigger_option_track_skip(this) {
        if let Some(api) = API.get() {
            api.log_info("SkipSong triggered: option TrackSkip curtain");
        }
    }
}
