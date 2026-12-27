use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::gameplay::play_music_hook;
use crate::gameplay::state_machine::{find_bytes, GameImage};
use crate::util::api::Api;
use crate::util::pattern;

const PENDING_STATE_OFFSET: usize = 0x14;
const TUTORIAL_OBJECT_STATE_RTTI: &[u8] =
    b".?AV?$StateMachineParam@VImpl@PlayMusicTutorialObject@projView@@";

// 音符全部打完进入 PlayFinish 后延迟 1s 再弹出右侧红色 SKIP 按钮，
// 避免短尾奏曲目闪烁，同时给玩家抬起最后一颗右轨音符的手留出缓冲
const SHOW_DELAY_MS: u64 = 1000;
// MenuButtonTable 中右侧红色 SKIP 按钮 ID（对应滑条最右两键 14/15）与点击音效 ID
const BUTTON_ID_SKIP_RIGHT: i32 = 0x12;
const SKIP_BUTTON_SE_ID: u32 = 0x91;

struct ButtonGetObjectSpec {
    pattern: &'static str,
    type_id_slot_off: usize,
    view_mgr_slot_off: usize,
    get_obj_rel_off: usize,
}

// PlayMusicTutorialObject 获取全局 projView::ButtonObject:
//   push [g_buttonObjectTypeId]; mov ecx, [g_viewManager]; call ViewManager::getObject
const BUTTON_GET_OBJECT_SPECS: &[ButtonGetObjectSpec] = &[
    ButtonGetObjectSpec {
        pattern: concat!(
            "FF 35 ?? ?? ?? ?? 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
            "8D 4D D4 89 46 68 C7 45 D4 27 00 00 00",
        ),
        type_id_slot_off: 2,
        view_mgr_slot_off: 8,
        get_obj_rel_off: 13,
    },
    ButtonGetObjectSpec {
        pattern: concat!(
            "FF 35 ?? ?? ?? ?? 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
            "8D 4C 24 08 89 46 68 C7 44 24 08 27 00 00 00",
        ),
        type_id_slot_off: 2,
        view_mgr_slot_off: 8,
        get_obj_rel_off: 13,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TutorialButtonFns {
    poll: usize,
    play_se: usize,
    anim: usize,
    preset: usize,
    show: usize,
    hide: usize,
}

type UpdateFn = unsafe extern "thiscall" fn(*mut u8) -> *mut c_void;
type IsTutorialFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;
type IsBgmPlayingFn = unsafe extern "C" fn(*const u32, *mut u32) -> u8;
type StopBgmFn = unsafe extern "C" fn(*const u32);
type ViewManagerGetObjectFn = unsafe extern "thiscall" fn(*mut c_void, u32) -> *mut c_void;
type TutorialExitPresetFn = unsafe extern "thiscall" fn(*const i32, *mut i32);
type ButtonShowFn = unsafe extern "thiscall" fn(*mut c_void, *const i32, *const i32);
type ButtonHideFn = unsafe extern "thiscall" fn(*mut c_void);
type ButtonPollTouchFn = unsafe extern "thiscall" fn(*mut c_void, *mut i32) -> *mut i32;
type ButtonPlayAnimFn = unsafe extern "thiscall" fn(*mut c_void, *const i32, i32);
type PlaySeFn = unsafe extern "C" fn(*mut u32, *const u32, *const u32, u32, u32);

static API: OnceLock<Api> = OnceLock::new();
static UPDATE_TARGET: AtomicUsize = AtomicUsize::new(0);
static UPDATE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PLAY_MGR_SLOT: AtomicUsize = AtomicUsize::new(0);
static IS_TUTORIAL_FN: AtomicUsize = AtomicUsize::new(0);
static IS_BGM_PLAYING_FN: AtomicUsize = AtomicUsize::new(0);
static STOP_BGM_FN: AtomicUsize = AtomicUsize::new(0);
static BGM_HANDLE_OFFSET: AtomicUsize = AtomicUsize::new(0x54C);

static VIEW_MGR_SLOT: AtomicUsize = AtomicUsize::new(0);
static BUTTON_TYPE_ID_SLOT: AtomicUsize = AtomicUsize::new(0);
static VIEW_MGR_GET_OBJ_FN: AtomicUsize = AtomicUsize::new(0);
static TUTORIAL_PRESET_FN: AtomicUsize = AtomicUsize::new(0);
static BUTTON_SHOW_FN: AtomicUsize = AtomicUsize::new(0);
static BUTTON_HIDE_FN: AtomicUsize = AtomicUsize::new(0);
static BUTTON_POLL_FN: AtomicUsize = AtomicUsize::new(0);
static BUTTON_ANIM_FN: AtomicUsize = AtomicUsize::new(0);
static PLAY_SE_FN: AtomicUsize = AtomicUsize::new(0);

static BUTTON_SHOWN: AtomicBool = AtomicBool::new(false);
static SKIP_TRIGGERED: AtomicBool = AtomicBool::new(false);
static ENTERED_AT_MS: AtomicU64 = AtomicU64::new(0);

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

pub fn init(api: &Api) -> Result<(), String> {
    let _ = API.set(*api);

    let game = GameImage::read(api)?;
    let play_finish = play_music_hook::discover_play_finish_in_image(&game, 0)?;
    let button_fns = discover_tutorial_button_fns(&game)?;

    let (get_obj_addr, get_obj_spec) = BUTTON_GET_OBJECT_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject ViewManager lookup signature was not found".to_owned())?;

    let button_type_id_slot = read_u32(api, get_obj_addr + get_obj_spec.type_id_slot_off)
        .ok_or_else(|| "Failed to read ButtonObject type id slot".to_owned())?
        as usize;
    let view_mgr_slot = read_u32(api, get_obj_addr + get_obj_spec.view_mgr_slot_off)
        .ok_or_else(|| "Failed to read ViewManager slot".to_owned())?
        as usize;
    let view_mgr_get_obj = resolve_rel32_call(api, get_obj_addr + get_obj_spec.get_obj_rel_off)
        .ok_or_else(|| "Failed to resolve ViewManager::getObject target".to_owned())?;

    PLAY_MGR_SLOT.store(play_finish.play_mgr_slot, Ordering::Release);
    IS_TUTORIAL_FN.store(play_finish.is_tutorial_fn, Ordering::Release);
    BGM_HANDLE_OFFSET.store(play_finish.bgm_handle_off, Ordering::Release);
    IS_BGM_PLAYING_FN.store(play_finish.is_bgm_playing_fn, Ordering::Release);
    STOP_BGM_FN.store(play_finish.stop_bgm_fn, Ordering::Release);

    VIEW_MGR_SLOT.store(view_mgr_slot, Ordering::Release);
    BUTTON_TYPE_ID_SLOT.store(button_type_id_slot, Ordering::Release);
    VIEW_MGR_GET_OBJ_FN.store(view_mgr_get_obj, Ordering::Release);
    TUTORIAL_PRESET_FN.store(button_fns.preset, Ordering::Release);
    BUTTON_SHOW_FN.store(button_fns.show, Ordering::Release);
    BUTTON_HIDE_FN.store(button_fns.hide, Ordering::Release);
    BUTTON_POLL_FN.store(button_fns.poll, Ordering::Release);
    BUTTON_ANIM_FN.store(button_fns.anim, Ordering::Release);
    PLAY_SE_FN.store(button_fns.play_se, Ordering::Release);

    let update_addr = play_finish.update_addr;
    let Some(trampoline) =
        api.hook_create(update_addr, hooked_play_finish_update as *const () as usize)
    else {
        return Err("PlayFinish::update hook could not be created".to_owned());
    };
    UPDATE_ORIGINAL.store(trampoline, Ordering::Release);
    UPDATE_TARGET.store(update_addr, Ordering::Release);
    if !api.hook_enable(update_addr) {
        api.hook_remove(update_addr);
        UPDATE_TARGET.store(0, Ordering::Release);
        UPDATE_ORIGINAL.store(0, Ordering::Release);
        return Err("PlayFinish::update hook could not be enabled".to_owned());
    }

    api.log_info(&format!(
        "SkipOutro enabled: PlayFinish @ 0x{update_addr:08X}, show @ 0x{:08X}, hide @ 0x{:08X}, poll @ 0x{:08X}",
        button_fns.show, button_fns.hide, button_fns.poll
    ));
    Ok(())
}

fn discover_tutorial_button_fns(game: &GameImage) -> Result<TutorialButtonFns, String> {
    let states = game
        .discover_state_machine_states(TUTORIAL_OBJECT_STATE_RTTI)
        .ok_or_else(|| "PlayMusicTutorialObject state machine was not found".to_owned())?;
    let tut_update = states
        .into_iter()
        .find(|state| state.index == 2 && state.update != 0)
        .map(|state| state.update)
        .ok_or_else(|| "PlayMusicTutorialObject State2 update was not found".to_owned())?;
    let body = game
        .func_slice(tut_update, 0xA00)
        .ok_or_else(|| "Failed to read PlayMusicTutorialObject State2 update".to_owned())?;
    extract_tutorial_button_fns(game, tut_update, body)
}

fn is_load_button_obj(bytes: &[u8]) -> bool {
    bytes.len() >= 3 && bytes[0] == 0x8B && (0x48..=0x4F).contains(&bytes[1]) && bytes[2] == 0x68
}

fn contains_load_button_obj(bytes: &[u8]) -> bool {
    bytes.windows(3).any(is_load_button_obj)
}

fn extract_tutorial_button_fns(
    game: &GameImage,
    func_va: usize,
    body: &[u8],
) -> Result<TutorialButtonFns, String> {
    // 1. 通过按钮 ID 区间判断 (0x12/0x13/0x14) 锚定之前的 pollTouch 调用
    let mut p12 = None;
    let mut i = 0usize;
    while i + 3 <= body.len() {
        if body[i..i + 3] == [0x83, 0xF9, 0x12] {
            let has_13 = body
                .get(i + 3..(i + 16).min(body.len()))
                .is_some_and(|s| find_bytes(s, &[0x83, 0xF9, 0x13]).is_some());
            let has_14 = body
                .get(i + 6..(i + 28).min(body.len()))
                .is_some_and(|s| find_bytes(s, &[0x83, 0xF9, 0x14]).is_some());
            if has_13 && has_14 {
                p12 = Some(i);
                break;
            }
        }
        i += 1;
    }
    let p12 = p12.ok_or_else(|| "ButtonObject poll anchor was not found".to_owned())?;

    let mut poll = None;
    let poll_start = p12.saturating_sub(48);
    let mut k = p12.saturating_sub(10);
    while k >= poll_start {
        if body[k] == 0xE8 && body.get(k + 5) == Some(&0xE8) {
            let pre_ok = contains_load_button_obj(&body[k.saturating_sub(24)..k]);
            if pre_ok {
                if let (Some(t1), Some(_t2)) = (
                    game.resolve_rel32_call_in(func_va, body, k + 1),
                    game.resolve_rel32_call_in(func_va, body, k + 6),
                ) {
                    poll = Some(t1);
                    break;
                }
            }
        }
        if k == 0 {
            break;
        }
        k -= 1;
    }
    let poll = poll.ok_or_else(|| "ButtonObject::pollTouch call was not found".to_owned())?;

    // 2. 通过右侧跳过音效 ID (0x91) 锚定 playSe 与紧随其后的按下动画调用
    let se_bytes = SKIP_BUTTON_SE_ID.to_le_bytes();
    let p91 = p12
        + find_bytes(&body[p12..], &se_bytes)
            .ok_or_else(|| "Skip button SE id anchor was not found".to_owned())?;

    let mut play_se_info = None;
    let se_end_limit = (p91 + 64).min(body.len());
    let mut k = p91 + 4;
    while k + 8 <= se_end_limit {
        if body[k] == 0xE8 && body[k + 5..k + 8] == [0x83, 0xC4, 0x14] {
            if let Some(target) = game.resolve_rel32_call_in(func_va, body, k + 1) {
                play_se_info = Some((target, k + 8));
                break;
            }
        }
        k += 1;
    }
    let (play_se, p_se_end) = play_se_info.ok_or_else(|| "playSe call was not found".to_owned())?;

    let mut anim = None;
    let anim_limit = (p_se_end + 56).min(body.len());
    let mut k = p_se_end;
    while k + 3 <= anim_limit && anim.is_none() {
        if is_load_button_obj(&body[k..]) {
            let call_limit = (k + 24).min(body.len());
            let mut j = k + 3;
            while j + 5 <= call_limit {
                if body[j] == 0xE8 && find_bytes(&body[k + 3..j], &[0x6A, 0x01]).is_some() {
                    if let Some(target) = game.resolve_rel32_call_in(func_va, body, j + 1) {
                        anim = Some(target);
                        break;
                    }
                }
                j += 1;
            }
        }
        k += 1;
    }
    let anim = anim.ok_or_else(|| "ButtonObject::playPressAnim call was not found".to_owned())?;

    // 3. 在 show/hide 的 if/else 分支结构中提取 show、hide 与前置的预设查表调用
    let mut show_hide = None;
    let mut k = p_se_end;
    while k + 15 <= body.len() {
        if body[k] == 0xE8
            && body[k + 5] == 0xEB
            && is_load_button_obj(&body[k + 7..])
            && body[k + 10] == 0xE8
            && contains_load_button_obj(&body[k.saturating_sub(28)..k])
        {
            if let (Some(show_fn), Some(hide_fn)) = (
                game.resolve_rel32_call_in(func_va, body, k + 1),
                game.resolve_rel32_call_in(func_va, body, k + 11),
            ) {
                show_hide = Some((k, show_fn, hide_fn));
                break;
            }
        }
        k += 1;
    }
    let (p_show, show, hide) =
        show_hide.ok_or_else(|| "ButtonObject show/hide calls were not found".to_owned())?;

    let mut preset = None;
    let mut k = p_show.saturating_sub(3);
    while k >= p_se_end {
        if body.get(k..k + 3) == Some(&[0x83, 0xC9, 0xFF])
            && body
                .get(k + 3..(k + 19).min(p_show))
                .is_some_and(|s| find_bytes(s, &[0x0F, 0x44, 0xC1]).is_some())
        {
            let call_floor = k.saturating_sub(32).max(p_se_end);
            let mut j = k.saturating_sub(5);
            while j >= call_floor {
                if body[j] == 0xE8 {
                    if let Some(target) = game.resolve_rel32_call_in(func_va, body, j + 1) {
                        preset = Some(target);
                        break;
                    }
                }
                if j == 0 {
                    break;
                }
                j -= 1;
            }
            if preset.is_some() {
                break;
            }
        }
        if k == 0 {
            break;
        }
        k -= 1;
    }
    let preset =
        preset.ok_or_else(|| "TutorialExitTable preset lookup call was not found".to_owned())?;

    Ok(TutorialButtonFns {
        poll,
        play_se,
        anim,
        preset,
        show,
        hide,
    })
}

pub fn shutdown() {
    unsafe {
        hide_button_if_shown();
    }
    reset_session_state();
    if let Some(api) = API.get() {
        let target = UPDATE_TARGET.swap(0, Ordering::AcqRel);
        if target != 0 {
            api.hook_disable(target);
            api.hook_remove(target);
        }
    }
    UPDATE_ORIGINAL.store(0, Ordering::Release);
}

fn reset_session_state() {
    SKIP_TRIGGERED.store(false, Ordering::Release);
    ENTERED_AT_MS.store(0, Ordering::Release);
}

unsafe fn get_button_object() -> *mut c_void {
    let view_mgr_slot = VIEW_MGR_SLOT.load(Ordering::Acquire);
    let type_id_slot = BUTTON_TYPE_ID_SLOT.load(Ordering::Acquire);
    let get_obj_addr = VIEW_MGR_GET_OBJ_FN.load(Ordering::Acquire);
    if view_mgr_slot == 0 || type_id_slot == 0 || get_obj_addr == 0 {
        return std::ptr::null_mut();
    }
    let view_mgr = *(view_mgr_slot as *const *mut c_void);
    if view_mgr.is_null() {
        return std::ptr::null_mut();
    }
    let type_id = *(type_id_slot as *const u32);
    let get_obj: ViewManagerGetObjectFn = std::mem::transmute(get_obj_addr);
    get_obj(view_mgr, type_id)
}

unsafe fn show_button() {
    if BUTTON_SHOWN.load(Ordering::Acquire) {
        return;
    }
    let preset_fn_addr = TUTORIAL_PRESET_FN.load(Ordering::Acquire);
    let show_fn_addr = BUTTON_SHOW_FN.load(Ordering::Acquire);
    if preset_fn_addr == 0 || show_fn_addr == 0 {
        return;
    }
    let btn = get_button_object();
    if btn.is_null() {
        return;
    }

    // 从 TutorialExitTable[0] 动态读取 TutorialSkip 预设 ID，避免硬编码表索引
    let exit_state_none: i32 = 0;
    let mut preset_id: i32 = -1;
    let get_preset: TutorialExitPresetFn = std::mem::transmute(preset_fn_addr);
    get_preset(&exit_state_none, &mut preset_id);
    if preset_id < 0 {
        return;
    }

    let mode: i32 = 1;
    let show: ButtonShowFn = std::mem::transmute(show_fn_addr);
    show(btn, &preset_id, &mode);
    BUTTON_SHOWN.store(true, Ordering::Release);
    if let Some(api) = API.get() {
        api.log_info(&format!(
            "SkipOutro: TutorialSkip button shown (preset=0x{preset_id:X})"
        ));
    }
}

unsafe fn hide_button_if_shown() {
    if !BUTTON_SHOWN.swap(false, Ordering::AcqRel) {
        return;
    }
    let hide_fn_addr = BUTTON_HIDE_FN.load(Ordering::Acquire);
    if hide_fn_addr == 0 {
        return;
    }
    let btn = get_button_object();
    if btn.is_null() {
        return;
    }
    let hide: ButtonHideFn = std::mem::transmute(hide_fn_addr);
    hide(btn);
}

unsafe extern "fastcall" fn hooked_play_finish_update(
    this: *mut u8,
    _edx: *mut c_void,
) -> *mut c_void {
    let original_addr = UPDATE_ORIGINAL.load(Ordering::Acquire);
    if original_addr == 0 || this.is_null() {
        return std::ptr::null_mut();
    }

    // 仅由 PlayFinish 状态派发进入，检查待切状态槽位即可兼容不同版本的状态枚举值
    let pending_before = this
        .add(PENDING_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();

    if pending_before < 0 && !is_tutorial_active() {
        handle_play_finish_frame(this);
    } else {
        hide_button_if_shown();
        reset_session_state();
    }

    let original: UpdateFn = std::mem::transmute(original_addr);
    let result = original(this);

    let pending_after = this
        .add(PENDING_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();
    if pending_after >= 0 {
        hide_button_if_shown();
        reset_session_state();
    }
    result
}

unsafe fn is_tutorial_active() -> bool {
    let slot = PLAY_MGR_SLOT.load(Ordering::Acquire);
    let func_addr = IS_TUTORIAL_FN.load(Ordering::Acquire);
    if slot == 0 || func_addr == 0 {
        return true;
    }
    let mgr = *(slot as *const *mut c_void);
    if mgr.is_null() {
        return true;
    }
    let func: IsTutorialFn = std::mem::transmute(func_addr);
    func(mgr) != 0
}

unsafe fn handle_play_finish_frame(this: *mut u8) {
    let is_bgm_addr = IS_BGM_PLAYING_FN.load(Ordering::Acquire);
    let stop_bgm_addr = STOP_BGM_FN.load(Ordering::Acquire);
    if is_bgm_addr == 0 || stop_bgm_addr == 0 {
        hide_button_if_shown();
        reset_session_state();
        return;
    }

    let bgm_handle_ptr = this
        .add(BGM_HANDLE_OFFSET.load(Ordering::Acquire))
        .cast::<u32>();
    let is_bgm_playing: IsBgmPlayingFn = std::mem::transmute(is_bgm_addr);
    let mut status = 0u32;
    let playing = is_bgm_playing(bgm_handle_ptr, &mut status) != 0;

    if !playing {
        hide_button_if_shown();
        reset_session_state();
        return;
    }
    if SKIP_TRIGGERED.load(Ordering::Acquire) {
        return;
    }

    let now = GetTickCount64();
    let entered = ENTERED_AT_MS.load(Ordering::Acquire);
    let entered = if entered == 0 {
        ENTERED_AT_MS.store(now, Ordering::Release);
        now
    } else {
        entered
    };

    if now.saturating_sub(entered) < SHOW_DELAY_MS {
        return;
    }

    show_button();

    let poll_fn_addr = BUTTON_POLL_FN.load(Ordering::Acquire);
    if poll_fn_addr == 0 {
        return;
    }
    let btn = get_button_object();
    if btn.is_null() {
        return;
    }

    let mut pressed_btn_id: i32 = -1;
    let poll_touch: ButtonPollTouchFn = std::mem::transmute(poll_fn_addr);
    poll_touch(btn, &mut pressed_btn_id);

    if pressed_btn_id == BUTTON_ID_SKIP_RIGHT {
        SKIP_TRIGGERED.store(true, Ordering::Release);

        let anim_fn_addr = BUTTON_ANIM_FN.load(Ordering::Acquire);
        if anim_fn_addr != 0 {
            let play_anim: ButtonPlayAnimFn = std::mem::transmute(anim_fn_addr);
            play_anim(btn, &pressed_btn_id, 1);
        }

        let se_fn_addr = PLAY_SE_FN.load(Ordering::Acquire);
        if se_fn_addr != 0 {
            let play_se: PlaySeFn = std::mem::transmute(se_fn_addr);
            let mut se_handle: u32 = 0;
            let se_id: u32 = SKIP_BUTTON_SE_ID;
            let zero: u32 = 0;
            play_se(&mut se_handle, &se_id, &zero, 0, 1);
        }

        let stop_bgm: StopBgmFn = std::mem::transmute(stop_bgm_addr);
        stop_bgm(bgm_handle_ptr);
        if let Some(api) = API.get() {
            api.log_info("SkipOutro triggered: SkipRight pressed, stopped trailing BGM");
        }
    }
}

fn scan_pattern(api: &Api, pattern_str: &str) -> Option<usize> {
    let text = pattern::scan_range(api, api.text_base(), api.text_size(), pattern_str);
    if text != 0 {
        return Some(text);
    }
    let image = pattern::scan(api, pattern_str);
    (image != 0).then_some(image)
}

fn read_u32(api: &Api, addr: usize) -> Option<u32> {
    let mut bytes = [0u8; 4];
    api.mem_read(addr, &mut bytes)
        .then(|| u32::from_le_bytes(bytes))
}

fn resolve_rel32_call(api: &Api, disp_addr: usize) -> Option<usize> {
    let rel = read_u32(api, disp_addr)? as i32;
    disp_addr.checked_add(4)?.checked_add_signed(rel as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: usize = 0x0040_0000;
    const TEXT_OFF: usize = 0x1000;
    const TEXT_SIZE: usize = 0x1000;

    fn parse_tokens(pattern_str: &str) -> Vec<Option<u8>> {
        pattern_str
            .split_whitespace()
            .map(|token| {
                if token == "??" || token == "?" {
                    None
                } else {
                    Some(u8::from_str_radix(token, 16).expect("valid hex byte"))
                }
            })
            .collect()
    }

    fn write_rel(buf: &mut [u8], disp_off: usize, target_off: usize) {
        let rel = (target_off as isize - (disp_off + 4) as isize) as i32;
        buf[disp_off..disp_off + 4].copy_from_slice(&rel.to_le_bytes());
    }

    #[test]
    fn button_get_object_patterns_align_with_extracted_offsets() {
        for spec in BUTTON_GET_OBJECT_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.type_id_slot_off - 2], Some(0xFF));
            assert_eq!(bytes[spec.view_mgr_slot_off - 2], Some(0x8B));
            assert_eq!(bytes[spec.get_obj_rel_off - 1], Some(0xE8));
        }
    }

    #[test]
    fn extract_tutorial_button_fns_handles_ebp_fpo_and_255_variants() {
        let text_base = BASE + TEXT_OFF;
        let func_off = TEXT_OFF + 0x100;
        let fn_poll = TEXT_OFF + 0x500;
        let fn_helper = TEXT_OFF + 0x520;
        let fn_se = TEXT_OFF + 0x540;
        let fn_anim = TEXT_OFF + 0x560;
        let fn_preset = TEXT_OFF + 0x580;
        let fn_show = TEXT_OFF + 0x5A0;
        let fn_hide = TEXT_OFF + 0x5C0;

        for (label, obj_modrm, use_esi_cmp) in [
            ("250_ebp", 0x4Bu8, false),
            ("fpo", 0x4Du8, false),
            ("255_esi", 0x4Bu8, true),
        ] {
            let mut image = vec![0xCCu8; 0x3000];
            let mut p = func_off;
            // poll block
            image[p..p + 10].copy_from_slice(&[
                0x8B, obj_modrm, 0x68, 0x85, 0xC0, 0x8D, 0x45, 0xDC, 0x50, 0x90,
            ]);
            p += 10;
            image[p] = 0xE8;
            write_rel(&mut image, p + 1, fn_poll);
            p += 5;
            image[p] = 0xE8;
            write_rel(&mut image, p + 1, fn_helper);
            p += 5;
            image[p..p + 15].copy_from_slice(&[
                0x83, 0xF9, 0x12, 0x7C, 0x60, 0x83, 0xF9, 0x13, 0x7E, 0x1F, 0x83, 0xF9, 0x14, 0x75,
                0x56,
            ]);
            p += 15;
            // SE 0x91 block
            image[p..p + 7].copy_from_slice(&[0xC7, 0x45, 0xD4, 0x91, 0x00, 0x00, 0x00]);
            p += 7;
            image[p..p + 2].copy_from_slice(&[0x50, 0xE8]);
            write_rel(&mut image, p + 2, fn_se);
            image[p + 6..p + 9].copy_from_slice(&[0x83, 0xC4, 0x14]);
            p += 9;
            // anim block
            image[p..p + 7].copy_from_slice(&[0x8B, obj_modrm, 0x68, 0x6A, 0x01, 0x50, 0xE8]);
            write_rel(&mut image, p + 7, fn_anim);
            p += 11;
            // preset + cmp (ebx+0x328 vs [esi]) + show/hide block
            image[p] = 0xE8;
            write_rel(&mut image, p + 1, fn_preset);
            p += 5;
            if use_esi_cmp {
                image[p..p + 3].copy_from_slice(&[0x83, 0x3E, 0x00]);
                p += 3;
            } else {
                image[p..p + 7].copy_from_slice(&[0x83, 0xBB, 0x28, 0x03, 0x00, 0x00, 0x00]);
                p += 7;
            }
            image[p..p + 6].copy_from_slice(&[0x83, 0xC9, 0xFF, 0x0F, 0x44, 0xC1]);
            p += 6;
            image[p..p + 9]
                .copy_from_slice(&[0x8B, obj_modrm, 0x68, 0x50, 0x90, 0x90, 0x90, 0x50, 0xE8]);
            write_rel(&mut image, p + 9, fn_show);
            p += 13;
            image[p..p + 6].copy_from_slice(&[0xEB, 0x11, 0x8B, obj_modrm, 0x68, 0xE8]);
            write_rel(&mut image, p + 6, fn_hide);

            let game = GameImage::from_parts(image, BASE, text_base, TEXT_SIZE);
            let body = game.func_slice(BASE + func_off, 0x200).unwrap();
            let got = extract_tutorial_button_fns(&game, BASE + func_off, body).expect(label);
            assert_eq!(
                got,
                TutorialButtonFns {
                    poll: BASE + fn_poll,
                    play_se: BASE + fn_se,
                    anim: BASE + fn_anim,
                    preset: BASE + fn_preset,
                    show: BASE + fn_show,
                    hide: BASE + fn_hide,
                },
                "{label}"
            );
        }
    }

    fn find_button_get_object_in_image(game: &GameImage) -> Option<usize> {
        let text = game.text();
        let text_base = game.text_base();
        for spec in BUTTON_GET_OBJECT_SPECS {
            let tokens: Vec<Option<u8>> = spec
                .pattern
                .split_whitespace()
                .map(|t| {
                    if t == "??" || t == "?" {
                        None
                    } else {
                        u8::from_str_radix(t, 16).ok()
                    }
                })
                .collect();
            if let Some(pos) = text.windows(tokens.len()).position(|w| {
                w.iter()
                    .zip(tokens.iter())
                    .all(|(actual, expected)| expected.is_none_or(|b| *actual == b))
            }) {
                return Some(text_base + pos);
            }
        }
        None
    }

    #[test]
    #[ignore = "需要本地多版本 chusanApp.exe 样本"]
    fn verify_all_local_chusan_versions() {
        use crate::gameplay::state_machine::tests::load_pe_image;

        struct Expected {
            ver: &'static str,
            path: &'static str,
            play_upd: usize,
            pf_enter: usize,
            pf_upd: usize,
            play_mgr: usize,
            get_play_data: usize,
            is_tutorial: usize,
            is_track_skip: usize,
            party_off: usize,
            bgm_off: usize,
            is_bgm_playing: usize,
            stop_bgm: usize,
            gauge_off: usize,
            track_skip_off: usize,
            life_off: usize,
            flags: &'static [usize],
            btn_get_obj: usize,
            tut_fns: TutorialButtonFns,
            pmr_state1_upd: usize,
        }

        let cases = [
            Expected {
                ver: "245",
                path: "/mnt/Arcade/SDHD245/bin/chusanApp.exe",
                play_upd: 0x00DA_3480,
                pf_enter: 0x00DA_1B60,
                pf_upd: 0x00DA_2F30,
                play_mgr: 0x01C7_7E34,
                get_play_data: 0x00AF_8990,
                is_tutorial: 0x00B0_0BE0,
                is_track_skip: 0x00B9_83E0,
                party_off: 0x5F8,
                bgm_off: 0x54C,
                is_bgm_playing: 0x00A8_4C90,
                stop_bgm: 0x00A8_5C90,
                gauge_off: 0x350,
                track_skip_off: 0x2A8,
                life_off: 0x770,
                flags: &[0x876, 0x875, 0x874],
                btn_get_obj: 0x00CE_C2AB,
                tut_fns: TutorialButtonFns {
                    poll: 0x00B3_3E50,
                    play_se: 0x00A8_5440,
                    anim: 0x00B3_46D0,
                    preset: 0x0119_AF00,
                    show: 0x00B3_4830,
                    hide: 0x00B3_4640,
                },
                pmr_state1_upd: 0x00DE_0480,
            },
            Expected {
                ver: "250",
                path: "/mnt/Arcade/SDHD250/bin/chusanApp.250.exe",
                play_upd: 0x00DD_42D0,
                pf_enter: 0x00DD_29D0,
                pf_upd: 0x00DD_3E10,
                play_mgr: 0x01CB_969C,
                get_play_data: 0x00B1_06C0,
                is_tutorial: 0x00B1_8DF0,
                is_track_skip: 0x00BB_AF80,
                party_off: 0x5F8,
                bgm_off: 0x54C,
                is_bgm_playing: 0x00A9_C110,
                stop_bgm: 0x00A9_D110,
                gauge_off: 0x350,
                track_skip_off: 0x2A8,
                life_off: 0x770,
                flags: &[0x876, 0x875, 0x874],
                btn_get_obj: 0x00D1_1D5B,
                tut_fns: TutorialButtonFns {
                    poll: 0x00B4_D070,
                    play_se: 0x00A9_C8C0,
                    anim: 0x00B4_DE50,
                    preset: 0x011C_EEB0,
                    show: 0x00B4_DFB0,
                    hide: 0x00B4_DD80,
                },
                pmr_state1_upd: 0x00E1_16E0,
            },
            Expected {
                ver: "251",
                path: "/mnt/Arcade/SDHD250/bin/chusanApp.251.exe",
                play_upd: 0x00DD_42D0,
                pf_enter: 0x00DD_29D0,
                pf_upd: 0x00DD_3E10,
                play_mgr: 0x01CB_969C,
                get_play_data: 0x00B1_06C0,
                is_tutorial: 0x00B1_8DF0,
                is_track_skip: 0x00BB_AF80,
                party_off: 0x5F8,
                bgm_off: 0x54C,
                is_bgm_playing: 0x00A9_C110,
                stop_bgm: 0x00A9_D110,
                gauge_off: 0x350,
                track_skip_off: 0x2A8,
                life_off: 0x770,
                flags: &[0x876, 0x875, 0x874],
                btn_get_obj: 0x00D1_1D5B,
                tut_fns: TutorialButtonFns {
                    poll: 0x00B4_D070,
                    play_se: 0x00A9_C8C0,
                    anim: 0x00B4_DE50,
                    preset: 0x011C_EEB0,
                    show: 0x00B4_DFB0,
                    hide: 0x00B4_DD80,
                },
                pmr_state1_upd: 0x00E1_16E0,
            },
            Expected {
                ver: "255",
                path: "/mnt/Arcade/SDHD255/bin/chusanApp.exe",
                play_upd: 0x00DF_5200,
                pf_enter: 0x00DF_3880,
                pf_upd: 0x00DF_4CE0,
                play_mgr: 0x01D0_A954,
                get_play_data: 0x00B2_1300,
                is_tutorial: 0x00B2_9FC0,
                is_track_skip: 0x00BC_E1E0,
                party_off: 0x848,
                bgm_off: 0x564,
                is_bgm_playing: 0x00AA_C130,
                stop_bgm: 0x00AA_D130,
                gauge_off: 0x350,
                track_skip_off: 0x2A8,
                life_off: 0x770,
                flags: &[0x888, 0x889, 0x88A],
                btn_get_obj: 0x00D2_C26B,
                tut_fns: TutorialButtonFns {
                    poll: 0x00B5_E620,
                    play_se: 0x00AA_C8E0,
                    anim: 0x00B5_F400,
                    preset: 0x0120_8C20,
                    show: 0x00B5_F560,
                    hide: 0x00B5_F330,
                },
                pmr_state1_upd: 0x00E3_5140,
            },
        ];

        for c in cases {
            let game = load_pe_image(c.path).unwrap_or_else(|| panic!("failed to load {}", c.path));
            let play_upd = play_music_hook::find_play_update_in_image(&game)
                .unwrap_or_else(|| panic!("{}: State_Play::update not found", c.ver));
            assert_eq!(play_upd, c.play_upd, "{}: State_Play::update", c.ver);

            let pf = play_music_hook::discover_play_finish_in_image(&game, play_upd)
                .unwrap_or_else(|e| panic!("{}: PlayFinish failed: {e}", c.ver));
            assert_eq!(pf.enter_addr, c.pf_enter, "{}: pf_enter", c.ver);
            assert_eq!(pf.update_addr, c.pf_upd, "{}: pf_upd", c.ver);
            assert_eq!(pf.play_mgr_slot, c.play_mgr, "{}: play_mgr", c.ver);
            assert_eq!(
                pf.get_play_data_fn, c.get_play_data,
                "{}: get_play_data",
                c.ver
            );
            assert_eq!(pf.is_tutorial_fn, c.is_tutorial, "{}: is_tutorial", c.ver);
            assert_eq!(
                pf.is_track_skip_fn, c.is_track_skip,
                "{}: is_track_skip",
                c.ver
            );
            assert_eq!(pf.party_flag_off, c.party_off, "{}: party_off", c.ver);
            assert_eq!(pf.bgm_handle_off, c.bgm_off, "{}: bgm_off", c.ver);
            assert_eq!(
                pf.is_bgm_playing_fn, c.is_bgm_playing,
                "{}: is_bgm_playing",
                c.ver
            );
            assert_eq!(pf.stop_bgm_fn, c.stop_bgm, "{}: stop_bgm", c.ver);

            let (gauge_off, ts_off, life_off, flags) =
                play_music_hook::parse_is_track_skip_for_test(&game, pf.is_track_skip_fn)
                    .unwrap_or_else(|e| panic!("{}: isTrackSkip parse failed: {e}", c.ver));
            assert_eq!(gauge_off, c.gauge_off, "{}: gauge_off", c.ver);
            assert_eq!(ts_off, c.track_skip_off, "{}: track_skip_off", c.ver);
            assert_eq!(life_off, c.life_off, "{}: life_off", c.ver);
            assert_eq!(flags.as_slice(), c.flags, "{}: flags", c.ver);

            assert_eq!(
                find_button_get_object_in_image(&game),
                Some(c.btn_get_obj),
                "{}: btn_get_obj",
                c.ver
            );
            let tut = discover_tutorial_button_fns(&game)
                .unwrap_or_else(|e| panic!("{}: tut_fns failed: {e}", c.ver));
            assert_eq!(tut, c.tut_fns, "{}: tut_fns", c.ver);

            // upsert_symbols 复用的两个状态机
            let pmr_all = game
                .discover_state_machine_states(
                    b".?AV?$StateMachineParam@VImpl@PlayMusicResultAllObject@projView@@",
                )
                .unwrap_or_else(|| panic!("{}: PMRAll SM not found", c.ver));
            assert!(
                pmr_all.iter().any(|s| s.index == 2 && s.enter != 0),
                "{}: PMRAll state2 enter missing (found {} states)",
                c.ver,
                pmr_all.len()
            );
            let pmr = game
                .discover_state_machine_states(
                    b".?AV?$StateMachineParam@VPlayMusicResult@projGame@@",
                )
                .unwrap_or_else(|| panic!("{}: PMR SM not found", c.ver));
            assert_eq!(
                pmr.iter().find(|s| s.index == 1).map(|s| s.update),
                Some(c.pmr_state1_upd),
                "{}: PMR state1 update",
                c.ver
            );
        }
    }
}
