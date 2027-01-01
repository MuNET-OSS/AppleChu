//! 歌曲结算页原生黄色 Retry 按钮 (保留 Track 计数直接重开同曲)

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::gameplay::state_machine::{read_u32_le, GameImage};
use crate::util::api::Api;
use crate::util::memory::PatchMemory;
use crate::util::pattern;
use crate::ux::native_button::{
    self, ButtonColor, ButtonHandle, ButtonTriggerEvent, CustomButtonSpec, BUTTON_SET_MUSIC_RESULT,
};

const PLAY_STATE_RTTI: &[u8] = b".?AV?$StateMachineParam@VPlay@projGame@@";
const PMRAO_STATE_RTTI: &[u8] =
    b".?AV?$StateMachineParam@VImpl@PlayMusicResultAllObject@projView@@";

const RUNNING_FLAG_OFFSET: usize = 0x04;
const PENDING_STATE_OFFSET: usize = 0x14;
const CHILD_SM_OFFSET: usize = 0x40;
const SCORE_READY_SUB_STATE: i32 = 6;

const PLAY_MUSIC_RESULT_TAIL_PATTERN: &str = concat!(
    "8B CF E8 ?? ?? ?? ?? 3C 01 75 44 ",
    "8B CF E8 ?? ?? ?? ?? ",
    "8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 8B C8 E8 ?? ?? ?? ?? 8D 48 ?? E8 ?? ?? ?? ?? 84 C0 75 15 ",
    "8B CF E8 ?? ?? ?? ?? 3C 01 75 0A ",
    "5F C7 46 14 ?? 00 00 00 5E C3 ",
    "5F C7 46 14 ?? 00 00 00 5E C3 ",
    "C7 46 14 00 00 00 00",
);

const PLAY_SELECT_NORMAL_PATTERNS: &[(&str, usize, usize)] = &[
    (
        concat!(
            "8B 3D ?? ?? ?? ?? 8B CF E8 ?? ?? ?? ?? 3C 01 74 16 ",
            "8B CF E8 ?? ?? ?? ?? 3C 01 74 35",
        ),
        2,
        9,
    ),
    (
        concat!(
            "8B 3D ?? ?? ?? ?? 8B CF E8 ?? ?? ?? ?? 3C 01 75 0A ",
            "5F C7 46 14 ?? 00 00 00 5E C3",
        ),
        2,
        9,
    ),
];

// Play::State_PlayMusic::update 序言后函数体 (避免被 EndPlay 等序言 Hook 破坏匹配)
const PLAY_MUSIC_PARENT_BODY_PATTERNS: &[&str] = &[
    concat!(
        "8B 0D ?? ?? ?? ?? 8D 44 24 04 50 6A 00 8D 44 24 10 C7 44 24 0C 00 00 00 00 50 ",
        "C7 44 24 14 03 00 00 00 E8 ?? ?? ?? ?? C7 46 14",
    ),
    concat!(
        "8B 0D ?? ?? ?? ?? 8D 44 24 04 50 6A 00 8D 44 24 10 50 ",
        "C7 44 24 10 00 00 00 00 C7 44 24 14 03 00 00 00 E8 ?? ?? ?? ?? C7 46 14",
    ),
];

// PMRAO 结算分数状态更新: 轮询 ScoreObject::isFinished 并推进至弹窗状态
const PMRAO_SCORE_UPDATE_PATTERN: &str =
    "56 8B F1 8B 4E ?? E8 ?? ?? ?? ?? 84 C0 74 07 C7 46 14 ?? 00 00 00 5E C3";

// ScoreObject::isFinished: 读取 [ecx+impl_off] 并查询 +sub_sm_off 子状态机
const SCORE_IS_FINISHED_PATTERN: &str = "53 56 8B 71 ?? 32 DB 8D 8E ?? ?? 00 00 E8 ?? ?? ?? ??";

// PMRAO 结算退出进入: 隐藏面板与按钮后检查访客快速退出标志字节
const PMRAO_EXIT_ENTER_PATTERN: &str = concat!(
    "56 8B F1 6A 03 8B 4E ?? E8 ?? ?? ?? ?? ",
    "8B 4E ?? 6A ?? E8 ?? ?? ?? ?? ",
    "8B 4E ?? 6A 02 E8 ?? ?? ?? ?? ",
    "8B 4E ?? 6A 00 E8 ?? ?? ?? ?? ",
    "80 BE ?? ?? 00 00 01",
);

// PlayManager::isAllTracksFinished 从 [esi + track_index_off] 读取 trackIndex
const TRACK_INDEX_LOAD_PATTERNS: &[(&str, usize)] = &[
    ("8B 4E ?? BF 01 00 00 00 3B C8", 2),
    ("8B 4E ?? 0F B6 DB BF 01 00 00 00 3B C8", 2),
    ("8B 46 ?? BF 01 00 00 00 3B C8", 2),
    ("8B 4F ?? BF 01 00 00 00 3B C8", 2),
];

type ThiscallVoidFn = unsafe extern "thiscall" fn(*mut u8);
type ThiscallBoolFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;
type ThiscallI32Fn = unsafe extern "thiscall" fn(*mut c_void) -> i32;

#[derive(Clone, Copy, Debug)]
struct ResultRetrySymbols {
    play_music_result_update: usize,
    play_music_state: i32,
    play_mgr_slot: usize,
    is_normal_mode_fn: usize,
    track_index_off: usize,
    pmrao_score_update: usize,
    score_obj_off: usize,
    score_impl_off: usize,
    score_sub_sm_off: usize,
    score_get_sub_state_fn: usize,
    pmrao_exit_enter: usize,
    pmrao_exit_state: i32,
    pmrao_guest_flag_off: usize,
}

static API: OnceLock<Api> = OnceLock::new();
static SYMBOLS: OnceLock<ResultRetrySymbols> = OnceLock::new();
static BUTTON_HANDLE: Mutex<Option<ButtonHandle>> = Mutex::new(None);

static PMR_UPDATE_TARGET: AtomicUsize = AtomicUsize::new(0);
static PMR_UPDATE_ORIG: AtomicUsize = AtomicUsize::new(0);
static PMRAO_SCORE_TARGET: AtomicUsize = AtomicUsize::new(0);
static PMRAO_SCORE_ORIG: AtomicUsize = AtomicUsize::new(0);
static PMRAO_EXIT_TARGET: AtomicUsize = AtomicUsize::new(0);
static PMRAO_EXIT_ORIG: AtomicUsize = AtomicUsize::new(0);

static RETRY_PENDING: AtomicBool = AtomicBool::new(false);
static RETRY_EXITING: AtomicBool = AtomicBool::new(false);
static BUTTON_ENABLED: AtomicBool = AtomicBool::new(false);

pub fn init(api: &Api) -> Result<(), String> {
    let _ = API.set(*api);
    let image = GameImage::read(api)?;
    let sym = discover_in_memory(api, &image)?;
    let _ = SYMBOLS.set(sym);

    install_hook(
        api,
        sym.pmrao_score_update,
        hook_pmrao_score_update as *const () as usize,
        &PMRAO_SCORE_TARGET,
        &PMRAO_SCORE_ORIG,
        "PlayMusicResultAllObject::ScoreUpdate",
    )?;
    if let Err(err) = install_hook(
        api,
        sym.pmrao_exit_enter,
        hook_pmrao_exit_enter as *const () as usize,
        &PMRAO_EXIT_TARGET,
        &PMRAO_EXIT_ORIG,
        "PlayMusicResultAllObject::ExitEnter",
    ) {
        shutdown();
        return Err(err);
    }
    if let Err(err) = install_hook(
        api,
        sym.play_music_result_update,
        hook_play_music_result_update as *const () as usize,
        &PMR_UPDATE_TARGET,
        &PMR_UPDATE_ORIG,
        "Play::State_PlayMusicResult::update",
    ) {
        shutdown();
        return Err(err);
    }

    let mut spec = CustomButtonSpec::new(BUTTON_SET_MUSIC_RESULT, 3, ButtonColor::Yellow)
        .with_label("Retry")
        .with_condition(retry_button_visible)
        .with_on_trigger(on_retry_triggered);
    spec.enabled = false;

    let handle = match native_button::register_button(api, spec) {
        Ok(handle) => handle,
        Err(err) => {
            shutdown();
            return Err(err);
        }
    };

    if let Ok(mut slot) = BUTTON_HANDLE.lock() {
        *slot = Some(handle);
    }
    RETRY_PENDING.store(false, Ordering::Release);
    RETRY_EXITING.store(false, Ordering::Release);
    BUTTON_ENABLED.store(false, Ordering::Release);

    api.log_info(&format!(
        "ResultRetry enabled: play_music_state={}, pmrao_exit_state={}, pmr_update=0x{:08X}, pmrao_score=0x{:08X}, pmrao_exit=0x{:08X}, track_off=0x{:X}",
        sym.play_music_state,
        sym.pmrao_exit_state,
        sym.play_music_result_update,
        sym.pmrao_score_update,
        sym.pmrao_exit_enter,
        sym.track_index_off,
    ));
    Ok(())
}

pub fn shutdown() {
    RETRY_PENDING.store(false, Ordering::Release);
    RETRY_EXITING.store(false, Ordering::Release);
    BUTTON_ENABLED.store(false, Ordering::Release);

    if let Ok(mut slot) = BUTTON_HANDLE.lock() {
        if let Some(handle) = slot.take() {
            native_button::unregister_button(handle);
        }
    }
    if let Some(api) = API.get() {
        remove_hook(api, &PMR_UPDATE_TARGET, &PMR_UPDATE_ORIG);
        remove_hook(api, &PMRAO_EXIT_TARGET, &PMRAO_EXIT_ORIG);
        remove_hook(api, &PMRAO_SCORE_TARGET, &PMRAO_SCORE_ORIG);
    }
}

fn retry_button_visible() -> bool {
    if RETRY_EXITING.load(Ordering::Acquire) {
        return false;
    }
    let Some(sym) = SYMBOLS.get() else {
        return false;
    };
    unsafe { is_normal_play_mode(sym) }
}

fn on_retry_triggered(_ev: ButtonTriggerEvent) {
    if RETRY_EXITING.load(Ordering::Acquire) {
        return;
    }
    RETRY_PENDING.store(true, Ordering::Release);
    set_retry_enabled(false);
    if let Some(api) = API.get() {
        api.log_info("ResultRetry triggered from song result screen");
    }
}

fn set_retry_enabled(enabled: bool) {
    if BUTTON_ENABLED.swap(enabled, Ordering::AcqRel) != enabled {
        if let Ok(slot) = BUTTON_HANDLE.lock() {
            if let Some(handle) = *slot {
                native_button::set_button_enabled(handle, enabled);
            }
        }
    }
}

unsafe fn is_normal_play_mode(sym: &ResultRetrySymbols) -> bool {
    let play_mgr = *(sym.play_mgr_slot as *const *mut c_void);
    if play_mgr.is_null() {
        return false;
    }
    let is_normal: ThiscallBoolFn = std::mem::transmute(sym.is_normal_mode_fn);
    is_normal(play_mgr) == 1
}

unsafe fn query_score_sub_state(pmrao_impl: *mut u8, sym: &ResultRetrySymbols) -> Option<i32> {
    let score_obj = pmrao_impl
        .add(sym.score_obj_off)
        .cast::<*mut u8>()
        .read_unaligned();
    if score_obj.is_null() {
        return None;
    }
    let score_impl = score_obj
        .add(sym.score_impl_off)
        .cast::<*mut u8>()
        .read_unaligned();
    if score_impl.is_null() {
        return None;
    }
    let get_sub: ThiscallI32Fn = std::mem::transmute(sym.score_get_sub_state_fn);
    Some(get_sub(score_impl.add(sym.score_sub_sm_off).cast()))
}

unsafe fn decrement_track_index(sym: &ResultRetrySymbols) -> Option<u32> {
    let play_mgr = *(sym.play_mgr_slot as *const *mut u8);
    if play_mgr.is_null() {
        return None;
    }
    // PlayManager pImpl 指针位于 +0x04
    let impl_ptr = play_mgr.cast::<*mut u8>().add(1).read_unaligned();
    if impl_ptr.is_null() {
        return None;
    }
    let field = impl_ptr.add(sym.track_index_off).cast::<u32>();
    let cur = field.read_unaligned();
    let restored = cur.saturating_sub(1);
    field.write_unaligned(restored);
    Some(restored)
}

unsafe extern "thiscall" fn hook_pmrao_score_update(this: *mut u8) {
    let orig_addr = PMRAO_SCORE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 || this.is_null() {
        return;
    }

    if let Some(sym) = SYMBOLS.get() {
        if RETRY_PENDING.swap(false, Ordering::AcqRel) {
            RETRY_EXITING.store(true, Ordering::Release);
            set_retry_enabled(false);
            // 直接切到结算退出状态以跳过解锁弹窗与地图流程
            this.add(PENDING_STATE_OFFSET)
                .cast::<i32>()
                .write_unaligned(sym.pmrao_exit_state);
            return;
        }

        let ready = !RETRY_EXITING.load(Ordering::Acquire)
            && is_normal_play_mode(sym)
            && query_score_sub_state(this, sym) == Some(SCORE_READY_SUB_STATE);
        set_retry_enabled(ready);
    }

    let orig: ThiscallVoidFn = std::mem::transmute(orig_addr);
    orig(this);
}

unsafe extern "thiscall" fn hook_pmrao_exit_enter(this: *mut u8) {
    let orig_addr = PMRAO_EXIT_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 || this.is_null() {
        return;
    }
    set_retry_enabled(false);
    let orig: ThiscallVoidFn = std::mem::transmute(orig_addr);

    if RETRY_EXITING.load(Ordering::Acquire) {
        if let Some(sym) = SYMBOLS.get() {
            // 复用 S11::enter 原生访客快速退出分支以干净跳过地图/课题流程
            let guest_ptr = this.add(sym.pmrao_guest_flag_off);
            let orig_guest = guest_ptr.read_unaligned();
            guest_ptr.write_unaligned(1);
            orig(this);
            guest_ptr.write_unaligned(orig_guest);
            return;
        }
    }

    orig(this);
}

unsafe extern "thiscall" fn hook_play_music_result_update(this: *mut u8) {
    let orig_addr = PMR_UPDATE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 || this.is_null() {
        return;
    }

    let child = this.add(CHILD_SM_OFFSET).cast::<*mut u8>().read_unaligned();
    let child_finished = child.is_null()
        || child
            .add(RUNNING_FLAG_OFFSET)
            .cast::<i32>()
            .read_unaligned()
            >= 0;

    let do_retry = child_finished && RETRY_EXITING.swap(false, Ordering::AcqRel);
    if child_finished {
        RETRY_PENDING.store(false, Ordering::Release);
        set_retry_enabled(false);
    }

    let restored_track = if do_retry {
        SYMBOLS.get().and_then(|sym| decrement_track_index(sym))
    } else {
        None
    };

    let orig: ThiscallVoidFn = std::mem::transmute(orig_addr);
    orig(this);

    if do_retry {
        if let Some(sym) = SYMBOLS.get() {
            this.add(PENDING_STATE_OFFSET)
                .cast::<i32>()
                .write_unaligned(sym.play_music_state);
            if let Some(api) = API.get() {
                api.log_info(&format!(
                    "ResultRetry redirecting Play -> state {} (track_index={:?})",
                    sym.play_music_state, restored_track
                ));
            }
        }
    }
}

fn install_hook(
    api: &Api,
    target: usize,
    detour: usize,
    target_slot: &AtomicUsize,
    orig_slot: &AtomicUsize,
    name: &str,
) -> Result<(), String> {
    let Some(trampoline) = api.hook_create(target, detour) else {
        return Err(format!("{name} hook could not be created @ 0x{target:08X}"));
    };
    orig_slot.store(trampoline, Ordering::Release);
    target_slot.store(target, Ordering::Release);
    if !api.hook_enable(target) {
        let _ = api.hook_remove(target);
        target_slot.store(0, Ordering::Release);
        orig_slot.store(0, Ordering::Release);
        return Err(format!("{name} hook could not be enabled @ 0x{target:08X}"));
    }
    Ok(())
}

fn remove_hook(api: &Api, target_slot: &AtomicUsize, orig_slot: &AtomicUsize) {
    let target = target_slot.swap(0, Ordering::AcqRel);
    if target != 0 {
        let _ = api.hook_disable(target);
        let _ = api.hook_remove(target);
    }
    orig_slot.store(0, Ordering::Release);
}

fn resolve_thunk_deep(image: &GameImage, mut va: usize) -> usize {
    for _ in 0..4 {
        let next = image.resolve_thunk(va);
        if next == va {
            break;
        }
        va = next;
    }
    va
}

fn read_u8_in(image: &GameImage, va: usize) -> Option<u8> {
    let off = va.checked_sub(image.game_base())?;
    image.image().get(off).copied()
}

fn read_u32_in(image: &GameImage, va: usize) -> Option<u32> {
    let off = va.checked_sub(image.game_base())?;
    read_u32_le(image.image(), off)
}

fn resolve_call_in(image: &GameImage, rel32_va: usize) -> Option<usize> {
    let rel = read_u32_in(image, rel32_va)? as i32;
    let next = rel32_va.checked_add(4)?;
    let target = next.checked_add_signed(rel as isize)?;
    image
        .contains_text(target)
        .then(|| resolve_thunk_deep(image, target))
}

fn scan_func_body<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
    fn_va: usize,
    max_len: usize,
    pat: &str,
) -> usize {
    let Some(body) = image.func_slice(fn_va, max_len) else {
        return 0;
    };
    if body.is_empty() {
        return 0;
    }
    pattern::scan_range(mem, fn_va, body.len() as u32, pat)
}

fn discover_in_memory<M: PatchMemory>(
    mem: &M,
    image: &GameImage,
) -> Result<ResultRetrySymbols, String> {
    let play_states = image
        .discover_state_machine_states(PLAY_STATE_RTTI)
        .ok_or_else(|| "Play state machine not found".to_owned())?;

    let mut play_music_result_update = 0usize;
    let mut pmr_tail_va = 0usize;
    let mut play_music_state = None;
    let mut play_mgr_slot = 0usize;
    let mut is_normal_mode_fn = 0usize;

    for state in &play_states {
        if state.update == 0 {
            continue;
        }
        let upd = resolve_thunk_deep(image, state.update);

        if play_music_result_update == 0 {
            let hit = scan_func_body(mem, image, upd, 0x100, PLAY_MUSIC_RESULT_TAIL_PATTERN);
            if hit != 0 {
                play_music_result_update = upd;
                pmr_tail_va = hit;
            }
        }

        if play_music_state.is_none()
            && PLAY_MUSIC_PARENT_BODY_PATTERNS
                .iter()
                .any(|pat| scan_func_body(mem, image, upd, 0x80, pat) != 0)
        {
            play_music_state = Some(state.index as i32);
        }

        if is_normal_mode_fn == 0 {
            for &(pat, mgr_off, fn_off) in PLAY_SELECT_NORMAL_PATTERNS {
                let hit = scan_func_body(mem, image, upd, 0x100, pat);
                if hit != 0 {
                    play_mgr_slot = read_u32_in(image, hit + mgr_off)
                        .ok_or_else(|| "Failed to read PlayManager slot".to_owned())?
                        as usize;
                    is_normal_mode_fn = resolve_call_in(image, hit + fn_off)
                        .ok_or_else(|| "Failed to resolve PlayManager::isNormalMode".to_owned())?;
                    break;
                }
            }
        }
    }

    if play_music_result_update == 0 || pmr_tail_va == 0 {
        return Err("Play::State_PlayMusicResult::update not found".to_owned());
    }
    let play_music_state =
        play_music_state.ok_or_else(|| "Play::State_PlayMusic state index not found".to_owned())?;
    if play_mgr_slot == 0 || is_normal_mode_fn == 0 {
        return Err("PlayManager::isNormalMode not found".to_owned());
    }

    let is_all_tracks_finished = resolve_call_in(image, pmr_tail_va + 3)
        .ok_or_else(|| "Failed to resolve PlayManager::isAllTracksFinished".to_owned())?;
    let track_index_off = TRACK_INDEX_LOAD_PATTERNS
        .iter()
        .find_map(|&(pat, disp_off)| {
            let hit = scan_func_body(mem, image, is_all_tracks_finished, 0x40, pat);
            (hit != 0).then(|| read_u8_in(image, hit + disp_off).map(usize::from))?
        })
        .ok_or_else(|| "Failed to extract PlayManager track_index offset".to_owned())?;

    let pmrao_states = image
        .discover_state_machine_states(PMRAO_STATE_RTTI)
        .ok_or_else(|| "PlayMusicResultAllObject state machine not found".to_owned())?;

    let mut pmrao_score_update = 0usize;
    let mut score_obj_off = 0usize;
    let mut score_is_finished_fn = 0usize;
    let mut pmrao_exit_enter = 0usize;
    let mut pmrao_exit_state = None;
    let mut pmrao_guest_flag_off = 0usize;

    for state in &pmrao_states {
        if pmrao_score_update == 0 && state.update != 0 {
            let upd = resolve_thunk_deep(image, state.update);
            let hit = scan_func_body(mem, image, upd, 0x30, PMRAO_SCORE_UPDATE_PATTERN);
            if hit != 0 {
                pmrao_score_update = upd;
                score_obj_off = read_u8_in(image, hit + 5)
                    .ok_or_else(|| "Failed to read ScoreObject offset".to_owned())?
                    as usize;
                score_is_finished_fn = resolve_call_in(image, hit + 7)
                    .ok_or_else(|| "Failed to resolve ScoreObject::isFinished".to_owned())?;
            }
        }

        if pmrao_exit_enter == 0 && state.enter != 0 {
            let ent = resolve_thunk_deep(image, state.enter);
            let hit = scan_func_body(mem, image, ent, 0x60, PMRAO_EXIT_ENTER_PATTERN);
            if hit != 0 {
                pmrao_exit_enter = ent;
                pmrao_exit_state = Some(state.index as i32);
                // 末尾 7 字节: 80 BE <disp32> 01 (cmp byte [esi + guest_flag_off], 1)
                pmrao_guest_flag_off = read_u32_in(image, hit + 45)
                    .ok_or_else(|| "Failed to read PMRAO guest flag offset".to_owned())?
                    as usize;
            }
        }
    }

    if pmrao_score_update == 0 || score_is_finished_fn == 0 {
        return Err("PlayMusicResultAllObject score update state not found".to_owned());
    }
    let pmrao_exit_state = pmrao_exit_state
        .ok_or_else(|| "PlayMusicResultAllObject exit state not found".to_owned())?;

    let score_hit = scan_func_body(
        mem,
        image,
        score_is_finished_fn,
        0x40,
        SCORE_IS_FINISHED_PATTERN,
    );
    if score_hit == 0 {
        return Err("PlayMusicResultScoreObject::isFinished pattern not found".to_owned());
    }
    let score_impl_off = read_u8_in(image, score_hit + 4)
        .ok_or_else(|| "Failed to read ScoreObject impl offset".to_owned())?
        as usize;
    let score_sub_sm_off = read_u32_in(image, score_hit + 9)
        .ok_or_else(|| "Failed to read ScoreObject sub_sm offset".to_owned())?
        as usize;
    let score_get_sub_state_fn = resolve_call_in(image, score_hit + 14)
        .ok_or_else(|| "Failed to resolve ScoreObject sub_sm getter".to_owned())?;

    Ok(ResultRetrySymbols {
        play_music_result_update,
        play_music_state,
        play_mgr_slot,
        is_normal_mode_fn,
        track_index_off,
        pmrao_score_update,
        score_obj_off,
        score_impl_off,
        score_sub_sm_off,
        score_get_sub_state_fn,
        pmrao_exit_enter,
        pmrao_exit_state,
        pmrao_guest_flag_off,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ImageMem<'a>(&'a GameImage);

    impl PatchMemory for ImageMem<'_> {
        fn game_base(&self) -> usize {
            self.0.game_base()
        }

        fn game_size(&self) -> u32 {
            self.0.image().len() as u32
        }

        fn mem_read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let Some(off) = addr.checked_sub(self.0.game_base()) else {
                return false;
            };
            let Some(slice) = self.0.image().get(off..off.saturating_add(buf.len())) else {
                return false;
            };
            buf.copy_from_slice(slice);
            true
        }

        fn mem_write(&self, _addr: usize, _data: &[u8]) -> bool {
            false
        }

        fn log_info(&self, _message: &str) {}

        fn log_warn(&self, _message: &str) {}

        fn aob_scan(&self, start: usize, size: u32, pattern: &[u8], mask: &str) -> usize {
            let Some(off) = start.checked_sub(self.0.game_base()) else {
                return 0;
            };
            let image = self.0.image();
            let end = off.saturating_add(size as usize).min(image.len());
            if end <= off || pattern.is_empty() || pattern.len() != mask.len() {
                return 0;
            }
            let hay = &image[off..end];
            let mask_bytes = mask.as_bytes();
            for i in 0..=hay.len().saturating_sub(pattern.len()) {
                let matched =
                    (0..pattern.len()).all(|j| mask_bytes[j] == b'?' || hay[i + j] == pattern[j]);
                if matched {
                    return self.0.game_base() + off + i;
                }
            }
            0
        }
    }

    fn build_synthetic_image(
        score_exit_state_arg: u8,
        hook_play_music_prologue: bool,
    ) -> GameImage {
        const BASE: usize = 0x0040_0000;
        const TEXT_OFF: usize = 0x1000;
        const TEXT_SIZE: usize = 0x3000;
        const RDATA_OFF: usize = 0x4000;

        fn write_u32(buf: &mut [u8], off: usize, val: u32) {
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }

        fn write_rel(buf: &mut [u8], disp_off: usize, target_off: usize) {
            let rel = (target_off as isize - (disp_off + 4) as isize) as i32;
            buf[disp_off..disp_off + 4].copy_from_slice(&rel.to_le_bytes());
        }

        fn emit_rtti_vtable(
            buf: &mut [u8],
            rtti_name: &[u8],
            td_off: usize,
            col_off: usize,
            vt_off: usize,
            ctor_off: usize,
            states: &[(usize, Option<usize>, Option<usize>)],
        ) {
            buf[td_off + 8..td_off + 8 + rtti_name.len()].copy_from_slice(rtti_name);
            write_u32(buf, col_off, 0);
            write_u32(buf, col_off + 4, 0);
            write_u32(buf, col_off + 8, 0);
            write_u32(buf, col_off + 12, (BASE + td_off) as u32);
            write_u32(buf, vt_off - 4, (BASE + col_off) as u32);
            write_u32(buf, vt_off, (BASE + TEXT_OFF + 0x10) as u32);

            let mut p = ctor_off;
            // mov dword ptr [esi], vt_va
            buf[p..p + 2].copy_from_slice(&[0xC7, 0x06]);
            write_u32(buf, p + 2, (BASE + vt_off) as u32);
            p += 6;
            for &(idx, enter_off, update_off) in states {
                if let Some(ent) = enter_off {
                    let disp = (4 + idx * 12) as u32;
                    buf[p..p + 2].copy_from_slice(&[0xC7, 0x86]);
                    write_u32(buf, p + 2, disp);
                    write_u32(buf, p + 6, (BASE + ent) as u32);
                    p += 10;
                }
                if let Some(upd) = update_off {
                    let disp = (8 + idx * 12) as u32;
                    buf[p..p + 2].copy_from_slice(&[0xC7, 0x86]);
                    write_u32(buf, p + 2, disp);
                    write_u32(buf, p + 6, (BASE + upd) as u32);
                    p += 10;
                }
            }
            buf[p] = 0xC3;
        }

        let mut img = vec![0xCCu8; 0x5000];
        img[TEXT_OFF + 0x10] = 0xC3;

        let play_mgr_va = 0x01CB_969Cu32;
        let is_normal_off = TEXT_OFF + 0x100;
        let is_all_finished_off = TEXT_OFF + 0x140;
        let score_is_finished_off = TEXT_OFF + 0x1A0;
        let score_get_sub_off = TEXT_OFF + 0x200;
        let dummy_callee_off = TEXT_OFF + 0x240;
        img[is_normal_off] = 0xC3;
        img[score_get_sub_off] = 0xC3;
        img[dummy_callee_off] = 0xC3;

        // PlayManager::isAllTracksFinished: 8B 4E 20 BF 01 00 00 00 3B C8
        img[is_all_finished_off..is_all_finished_off + 11].copy_from_slice(&[
            0x8B, 0x4E, 0x20, 0xBF, 0x01, 0x00, 0x00, 0x00, 0x3B, 0xC8, 0xC3,
        ]);

        // ScoreObject::isFinished
        let sfin = [
            0x53, 0x56, 0x8B, 0x71, 0x08, 0x32, 0xDB, 0x8D, 0x8E, 0xE8, 0x01, 0x00, 0x00, 0xE8,
            0x00, 0x00, 0x00, 0x00, 0xC3,
        ];
        img[score_is_finished_off..score_is_finished_off + sfin.len()].copy_from_slice(&sfin);
        write_rel(&mut img, score_is_finished_off + 14, score_get_sub_off);

        // State_Init::update 紧贴 State_PlayMusic::update 前 16 字节 (模拟 2.55 布局防止越界误判)
        let state_init_upd = TEXT_OFF + 0x400;
        img[state_init_upd] = 0xC3;

        let play_music_upd = TEXT_OFF + 0x410;
        let pm_body = [
            0x83, 0xEC, 0x08, 0x56, 0x8B, 0xF1, 0x8B, 0x0D, 0x88, 0x0C, 0xCA, 0x01, 0x8D, 0x44,
            0x24, 0x04, 0x50, 0x6A, 0x00, 0x8D, 0x44, 0x24, 0x10, 0xC7, 0x44, 0x24, 0x0C, 0x00,
            0x00, 0x00, 0x00, 0x50, 0xC7, 0x44, 0x24, 0x14, 0x03, 0x00, 0x00, 0x00, 0xE8, 0x00,
            0x00, 0x00, 0x00, 0xC7, 0x46, 0x14, 0x0C, 0x00, 0x00, 0x00, 0xC3,
        ];
        img[play_music_upd..play_music_upd + pm_body.len()].copy_from_slice(&pm_body);
        write_rel(&mut img, play_music_upd + 41, dummy_callee_off);
        if hook_play_music_prologue {
            img[play_music_upd..play_music_upd + 5]
                .copy_from_slice(&[0xE9, 0x00, 0x00, 0x00, 0x60]);
        }

        let play_select_upd = TEXT_OFF + 0x480;
        let ps_body = [
            0x8B, 0x3D, 0x00, 0x00, 0x00, 0x00, 0x8B, 0xCF, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x3C,
            0x01, 0x74, 0x16, 0x8B, 0xCF, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x01, 0x74, 0x35,
            0xC3,
        ];
        img[play_select_upd..play_select_upd + ps_body.len()].copy_from_slice(&ps_body);
        write_u32(&mut img, play_select_upd + 2, play_mgr_va);
        write_rel(&mut img, play_select_upd + 9, is_normal_off);
        write_rel(&mut img, play_select_upd + 20, dummy_callee_off);

        let pmr_upd = TEXT_OFF + 0x500;
        let pmr_tail = [
            0x8B, 0xCF, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x01, 0x75, 0x44, 0x8B, 0xCF, 0xE8,
            0x00, 0x00, 0x00, 0x00, 0x8B, 0x0D, 0x00, 0x00, 0x00, 0x00, 0xE8, 0x00, 0x00, 0x00,
            0x00, 0x8B, 0xC8, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x8D, 0x48, 0x08, 0xE8, 0x00, 0x00,
            0x00, 0x00, 0x84, 0xC0, 0x75, 0x15, 0x8B, 0xCF, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x3C,
            0x01, 0x75, 0x0A, 0x5F, 0xC7, 0x46, 0x14, 0x0D, 0x00, 0x00, 0x00, 0x5E, 0xC3, 0x5F,
            0xC7, 0x46, 0x14, 0x0E, 0x00, 0x00, 0x00, 0x5E, 0xC3, 0xC7, 0x46, 0x14, 0x00, 0x00,
            0x00, 0x00, 0xC3,
        ];
        img[pmr_upd..pmr_upd + pmr_tail.len()].copy_from_slice(&pmr_tail);
        write_rel(&mut img, pmr_upd + 3, is_all_finished_off);
        for rel_off in [14, 25, 32, 40, 51] {
            write_rel(&mut img, pmr_upd + rel_off, dummy_callee_off);
        }

        let pmrao_score_upd = TEXT_OFF + 0x600;
        let score_upd = [
            0x56, 0x8B, 0xF1, 0x8B, 0x4E, 0x7C, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x84, 0xC0, 0x74,
            0x07, 0xC7, 0x46, 0x14, 0x05, 0x00, 0x00, 0x00, 0x5E, 0xC3,
        ];
        img[pmrao_score_upd..pmrao_score_upd + score_upd.len()].copy_from_slice(&score_upd);
        write_rel(&mut img, pmrao_score_upd + 7, score_is_finished_off);

        let pmrao_exit_ent = TEXT_OFF + 0x660;
        let exit_ent = [
            0x56,
            0x8B,
            0xF1,
            0x6A,
            0x03,
            0x8B,
            0x4E,
            0x70,
            0xE8,
            0x00,
            0x00,
            0x00,
            0x00,
            0x8B,
            0x4E,
            0x7C,
            0x6A,
            score_exit_state_arg,
            0xE8,
            0x00,
            0x00,
            0x00,
            0x00,
            0x8B,
            0x4E,
            0x70,
            0x6A,
            0x02,
            0xE8,
            0x00,
            0x00,
            0x00,
            0x00,
            0x8B,
            0x4E,
            0x74,
            0x6A,
            0x00,
            0xE8,
            0x00,
            0x00,
            0x00,
            0x00,
            0x80,
            0xBE,
            0xF8,
            0x01,
            0x00,
            0x00,
            0x01,
            0xC3,
        ];
        img[pmrao_exit_ent..pmrao_exit_ent + exit_ent.len()].copy_from_slice(&exit_ent);
        for rel_off in [9, 19, 29, 39] {
            write_rel(&mut img, pmrao_exit_ent + rel_off, dummy_callee_off);
        }

        emit_rtti_vtable(
            &mut img,
            PLAY_STATE_RTTI,
            RDATA_OFF + 0x020,
            RDATA_OFF + 0x080,
            RDATA_OFF + 0x0C0,
            TEXT_OFF + 0x700,
            &[
                (0, None, Some(state_init_upd)),
                (9, None, Some(play_select_upd)),
                (11, None, Some(play_music_upd)),
                (12, None, Some(pmr_upd)),
            ],
        );
        emit_rtti_vtable(
            &mut img,
            PMRAO_STATE_RTTI,
            RDATA_OFF + 0x120,
            RDATA_OFF + 0x1A0,
            RDATA_OFF + 0x1E0,
            TEXT_OFF + 0x800,
            &[
                (4, None, Some(pmrao_score_upd)),
                (11, Some(pmrao_exit_ent), None),
            ],
        );

        GameImage::from_parts(img, BASE, BASE + TEXT_OFF, TEXT_SIZE)
    }

    #[test]
    fn discover_result_retry_matches_synthetic_250_and_255_layouts() {
        for (exit_arg, hooked) in [(0x05u8, false), (0x04u8, true)] {
            let image = build_synthetic_image(exit_arg, hooked);
            let mem = ImageMem(&image);
            let sym = discover_in_memory(&mem, &image)
                .expect("synthetic result_retry discovery should succeed");

            assert_eq!(sym.play_music_state, 11);
            assert_eq!(sym.play_mgr_slot, 0x01CB_969C);
            assert_eq!(sym.track_index_off, 0x20);
            assert_eq!(sym.score_obj_off, 0x7C);
            assert_eq!(sym.score_impl_off, 0x08);
            assert_eq!(sym.score_sub_sm_off, 0x1E8);
            assert_eq!(sym.pmrao_exit_state, 11);
            assert_eq!(sym.pmrao_guest_flag_off, 0x1F8);
        }
    }
}
