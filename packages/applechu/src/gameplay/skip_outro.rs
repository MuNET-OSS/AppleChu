use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::util::api::Api;
use crate::util::pattern;

const PENDING_STATE_OFFSET: usize = 0x14;

// 音符全部打完进入 PlayFinish 后延迟 1s 再弹出右侧红色 SKIP 按钮，
// 避免短尾奏曲目闪烁，同时给玩家抬起最后一颗右轨音符的手留出缓冲
const SHOW_DELAY_MS: u64 = 1000;
// MenuButtonTable 中右侧红色 SKIP 按钮 ID（对应滑条最右两键 14/15）与点击音效 ID
const BUTTON_ID_SKIP_RIGHT: i32 = 0x12;
const SKIP_BUTTON_SE_ID: u32 = 0x91;

struct PlayFinishUpdateSpec {
    pattern: &'static str,
    play_mgr_slot_off: usize,
    is_tutorial_rel_off: usize,
    bgm_handle_off_disp: usize,
    is_bgm_playing_rel_off: usize,
}

struct PlayFinishEnterSpec {
    pattern: &'static str,
    stop_bgm_rel_off: usize,
}

struct ButtonGetObjectSpec {
    pattern: &'static str,
    type_id_slot_off: usize,
    view_mgr_slot_off: usize,
    get_obj_rel_off: usize,
}

struct ButtonPollSpec {
    pattern: &'static str,
    poll_rel_off: usize,
}

struct ButtonSeAnimSpec {
    pattern: &'static str,
    play_se_rel_off: usize,
    anim_rel_off: usize,
}

struct ButtonShowHideSpec {
    pattern: &'static str,
    preset_rel_off: usize,
    show_rel_off: usize,
    hide_rel_off: usize,
}

// 兼容带帧指针 (EBP) 与省略帧指针 (FPO/ESP) 两套编译器代码生成形态
const PLAY_FINISH_UPDATE_SPECS: &[PlayFinishUpdateSpec] = &[
    PlayFinishUpdateSpec {
        pattern: concat!(
            "51 57 6A 01 8B F9 E8 ?? ?? ?? ?? ",
            "8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 84 C0 74 16 ",
            "8B 4F 70 E8 ?? ?? ?? ?? 84 C0 75 3F ",
            "8B 4F 70 E8 ?? ?? ?? ?? EB 31 ",
            "80 BF ?? ?? ?? ?? 00 75 2C ",
            "8D 44 24 04 C7 44 24 04 00 00 00 00 50 ",
            "8D 87 ?? ?? ?? ?? 50 E8 ?? ?? ?? ??",
        ),
        play_mgr_slot_off: 13,
        is_tutorial_rel_off: 18,
        bgm_handle_off_disp: 72,
        is_bgm_playing_rel_off: 78,
    },
    PlayFinishUpdateSpec {
        pattern: concat!(
            "51 57 6A 01 8B F9 E8 ?? ?? ?? ?? ",
            "8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 84 C0 74 16 ",
            "8B 4F 70 E8 ?? ?? ?? ?? 84 C0 75 3F ",
            "8B 4F 70 E8 ?? ?? ?? ?? EB 31 ",
            "80 BF ?? ?? ?? ?? 00 75 2C ",
            "8D 44 24 04 50 8D 87 ?? ?? ?? ?? 50 ",
            "C7 44 24 0C 00 00 00 00 E8 ?? ?? ?? ??",
        ),
        play_mgr_slot_off: 13,
        is_tutorial_rel_off: 18,
        bgm_handle_off_disp: 64,
        is_bgm_playing_rel_off: 78,
    },
];

const PLAY_FINISH_ENTER_SPECS: &[PlayFinishEnterSpec] = &[
    PlayFinishEnterSpec {
        pattern: concat!(
            "53 56 57 8B F9 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
            "8B 4F 6C 8B F0 6A 04 E8 ?? ?? ?? ?? ",
            "8A 9F ?? ?? ?? ?? 8B CE E8 ?? ?? ?? ?? 3C 01 75 39 ",
            "68 ?? ?? ?? ?? E8 ?? ?? ?? ??",
        ),
        stop_bgm_rel_off: 51,
    },
    PlayFinishEnterSpec {
        pattern: concat!(
            "56 57 8B F9 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
            "8B 4F 6C 6A 04 8B F0 E8 ?? ?? ?? ?? ",
            "8B CE E8 ?? ?? ?? ?? 3C 01 75 17 ",
            "68 ?? ?? ?? ?? E8 ?? ?? ?? ??",
        ),
        stop_bgm_rel_off: 44,
    },
];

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

// PlayMusicTutorialObject 轮询 ButtonObject 触控输入
const BUTTON_POLL_SPECS: &[ButtonPollSpec] = &[
    ButtonPollSpec {
        pattern: concat!(
            "8B 4B 68 85 C0 8D 45 DC 50 0F 94 45 F3 E8 ?? ?? ?? ?? ",
            "E8 ?? ?? ?? ?? 8B 4D DC 3B C8 73 6D ",
            "83 F9 12 7C 68 83 F9 13 7E 23 83 F9 14 75 5E",
        ),
        poll_rel_off: 14,
    },
    ButtonPollSpec {
        pattern: concat!(
            "8B 4D 68 85 C0 8D 44 24 ?? 50 0F 94 44 24 ?? E8 ?? ?? ?? ?? ",
            "E8 ?? ?? ?? ?? 8B 4C 24 ?? 3B C8 0F 83 ?? ?? ?? ?? ",
            "83 F9 12 0F 8C ?? ?? ?? ?? 83 F9 13 7E ?? 83 F9 14 0F 85 ?? ?? ?? ??",
        ),
        poll_rel_off: 16,
    },
];

// PlayMusicTutorialObject 播放按钮音效 (SE 0x91) 与按下动画
const BUTTON_SE_AND_ANIM_SPECS: &[ButtonSeAnimSpec] = &[
    ButtonSeAnimSpec {
        pattern: concat!(
            "C7 45 D4 91 00 00 00 8B 00 6A 01 89 45 E8 8D 45 D0 6A 00 50 8D 45 D4 ",
            "C7 45 D0 00 00 00 00 50 8D 45 C4 50 E8 ?? ?? ?? ?? 83 C4 14 ",
            "8B 45 E8 3B 83 ?? ?? ?? ?? 0F 84 ?? ?? ?? ?? ",
            "8B 4B 68 8D 45 DC 6A 01 50 E8 ?? ?? ?? ??",
        ),
        play_se_rel_off: 36,
        anim_rel_off: 68,
    },
    ButtonSeAnimSpec {
        pattern: concat!(
            "C7 44 24 ?? 00 00 00 00 C7 44 24 ?? 91 00 00 00 ",
            "8D 44 24 ?? 50 E8 ?? ?? ?? ?? 83 C4 14 ",
            "8B 44 24 ?? 3B 07 0F 84 ?? ?? ?? ?? ",
            "8B 4D 68 6A 01 8D 44 24 ?? 50 E8 ?? ?? ?? ??",
        ),
        play_se_rel_off: 22,
        anim_rel_off: 52,
    },
];

// PlayMusicTutorialObject 查询 TutorialExitTable 预设并显示/隐藏右侧红色 SKIP 按钮
const BUTTON_SHOW_HIDE_SPECS: &[ButtonShowHideSpec] = &[
    ButtonShowHideSpec {
        pattern: concat!(
            "8D 45 E4 50 8D 4D E8 E8 ?? ?? ?? ?? ",
            "83 BB ?? ?? ?? ?? 00 8B 45 E4 75 10 83 C9 FF 80 BB ?? ?? ?? ?? 00 0F 44 C1 89 45 E4 ",
            "39 83 ?? ?? ?? ?? 89 83 ?? ?? ?? ?? 0F 95 C1 88 8B ?? ?? ?? ?? ",
            "85 C0 78 23 E8 ?? ?? ?? ?? 39 45 E4 7D 19 ",
            "8B 4B 68 8D 45 D0 50 8D 45 E4 C7 45 D0 01 00 00 00 50 E8 ?? ?? ?? ?? ",
            "EB 11 8B 4B 68 E8 ?? ?? ?? ??",
        ),
        preset_rel_off: 8,
        show_rel_off: 94,
        hide_rel_off: 104,
    },
    ButtonShowHideSpec {
        pattern: concat!(
            "8D 44 24 ?? 50 8D 4C 24 ?? E8 ?? ?? ?? ?? ",
            "83 3F 00 8B 44 24 ?? 75 11 83 C9 FF 80 BD ?? ?? ?? ?? 00 0F 44 C1 89 44 24 ?? ",
            "39 85 ?? ?? ?? ?? 89 85 ?? ?? ?? ?? 0F 95 C1 88 8D ?? ?? ?? ?? ",
            "85 C0 78 27 E8 ?? ?? ?? ?? 39 44 24 ?? 7D 1C ",
            "8B 4D 68 8D 44 24 ?? 50 8D 44 24 ?? 50 C7 44 24 ?? 01 00 00 00 E8 ?? ?? ?? ?? ",
            "EB 11 8B 4D 68 E8 ?? ?? ?? ??",
        ),
        preset_rel_off: 10,
        show_rel_off: 98,
        hide_rel_off: 108,
    },
];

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

    let (update_addr, update_spec) = PLAY_FINISH_UPDATE_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "PlayFinish::update signature was not found".to_owned())?;
    let (enter_addr, enter_spec) = PLAY_FINISH_ENTER_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "PlayFinish::enter signature was not found".to_owned())?;
    let (get_obj_addr, get_obj_spec) = BUTTON_GET_OBJECT_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject ViewManager lookup signature was not found".to_owned())?;
    let (poll_addr, poll_spec) = BUTTON_POLL_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject poll signature was not found".to_owned())?;
    let (se_anim_addr, se_anim_spec) = BUTTON_SE_AND_ANIM_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject SE/anim signature was not found".to_owned())?;
    let (show_hide_addr, show_hide_spec) = BUTTON_SHOW_HIDE_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject show/hide signature was not found".to_owned())?;

    let play_mgr_slot = read_u32(api, update_addr + update_spec.play_mgr_slot_off)
        .ok_or_else(|| "Failed to read PlayManager slot".to_owned())?
        as usize;
    let is_tutorial = resolve_rel32_call(api, update_addr + update_spec.is_tutorial_rel_off)
        .ok_or_else(|| "Failed to resolve isTutorial target".to_owned())?;
    let bgm_handle_off = read_u32(api, update_addr + update_spec.bgm_handle_off_disp)
        .ok_or_else(|| "Failed to read BGM handle offset".to_owned())?
        as usize;
    let is_bgm_playing = resolve_rel32_call(api, update_addr + update_spec.is_bgm_playing_rel_off)
        .ok_or_else(|| "Failed to resolve isBgmPlaying target".to_owned())?;
    let stop_bgm = resolve_rel32_call(api, enter_addr + enter_spec.stop_bgm_rel_off)
        .ok_or_else(|| "Failed to resolve stopBgm target".to_owned())?;

    let button_type_id_slot = read_u32(api, get_obj_addr + get_obj_spec.type_id_slot_off)
        .ok_or_else(|| "Failed to read ButtonObject type id slot".to_owned())?
        as usize;
    let view_mgr_slot = read_u32(api, get_obj_addr + get_obj_spec.view_mgr_slot_off)
        .ok_or_else(|| "Failed to read ViewManager slot".to_owned())?
        as usize;
    let view_mgr_get_obj = resolve_rel32_call(api, get_obj_addr + get_obj_spec.get_obj_rel_off)
        .ok_or_else(|| "Failed to resolve ViewManager::getObject target".to_owned())?;
    let button_poll = resolve_rel32_call(api, poll_addr + poll_spec.poll_rel_off)
        .ok_or_else(|| "Failed to resolve ButtonObject::pollTouch target".to_owned())?;
    let play_se = resolve_rel32_call(api, se_anim_addr + se_anim_spec.play_se_rel_off)
        .ok_or_else(|| "Failed to resolve playSe target".to_owned())?;
    let button_anim = resolve_rel32_call(api, se_anim_addr + se_anim_spec.anim_rel_off)
        .ok_or_else(|| "Failed to resolve ButtonObject::playPressAnim target".to_owned())?;
    let tutorial_preset =
        resolve_rel32_call(api, show_hide_addr + show_hide_spec.preset_rel_off)
            .ok_or_else(|| "Failed to resolve TutorialExitTable preset lookup".to_owned())?;
    let button_show = resolve_rel32_call(api, show_hide_addr + show_hide_spec.show_rel_off)
        .ok_or_else(|| "Failed to resolve ButtonObject::show target".to_owned())?;
    let button_hide = resolve_rel32_call(api, show_hide_addr + show_hide_spec.hide_rel_off)
        .ok_or_else(|| "Failed to resolve ButtonObject::hide target".to_owned())?;

    PLAY_MGR_SLOT.store(play_mgr_slot, Ordering::Release);
    IS_TUTORIAL_FN.store(is_tutorial, Ordering::Release);
    BGM_HANDLE_OFFSET.store(bgm_handle_off, Ordering::Release);
    IS_BGM_PLAYING_FN.store(is_bgm_playing, Ordering::Release);
    STOP_BGM_FN.store(stop_bgm, Ordering::Release);

    VIEW_MGR_SLOT.store(view_mgr_slot, Ordering::Release);
    BUTTON_TYPE_ID_SLOT.store(button_type_id_slot, Ordering::Release);
    VIEW_MGR_GET_OBJ_FN.store(view_mgr_get_obj, Ordering::Release);
    TUTORIAL_PRESET_FN.store(tutorial_preset, Ordering::Release);
    BUTTON_SHOW_FN.store(button_show, Ordering::Release);
    BUTTON_HIDE_FN.store(button_hide, Ordering::Release);
    BUTTON_POLL_FN.store(button_poll, Ordering::Release);
    BUTTON_ANIM_FN.store(button_anim, Ordering::Release);
    PLAY_SE_FN.store(play_se, Ordering::Release);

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
        "SkipOutro enabled: PlayFinish @ 0x{update_addr:08X}, show @ 0x{button_show:08X}, hide @ 0x{button_hide:08X}, poll @ 0x{button_poll:08X}"
    ));
    Ok(())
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

    #[test]
    fn skip_outro_patterns_parse_and_align_with_extracted_offsets() {
        for spec in PLAY_FINISH_UPDATE_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.play_mgr_slot_off - 2], Some(0x8B));
            assert_eq!(bytes[spec.is_tutorial_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.bgm_handle_off_disp - 2], Some(0x8D));
            assert_eq!(bytes[spec.is_bgm_playing_rel_off - 1], Some(0xE8));
        }
        for spec in PLAY_FINISH_ENTER_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.stop_bgm_rel_off - 1], Some(0xE8));
        }
        for spec in BUTTON_GET_OBJECT_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.type_id_slot_off - 2], Some(0xFF));
            assert_eq!(bytes[spec.view_mgr_slot_off - 2], Some(0x8B));
            assert_eq!(bytes[spec.get_obj_rel_off - 1], Some(0xE8));
        }
        for spec in BUTTON_POLL_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.poll_rel_off - 1], Some(0xE8));
        }
        for spec in BUTTON_SE_AND_ANIM_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.play_se_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.anim_rel_off - 1], Some(0xE8));
        }
        for spec in BUTTON_SHOW_HIDE_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.preset_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.show_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.hide_rel_off - 1], Some(0xE8));
        }
    }
}
