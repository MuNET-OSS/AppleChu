use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::util::api::Api;

const CURRENT_STATE_OFFSET: usize = 0x10;
const PENDING_STATE_OFFSET: usize = 0x14;
const PLAY_FINISH_STATE: i32 = 0x12;

// 音符全部打完进入 PlayFinish 后延迟 1s 再弹出右侧红色 SKIP 按钮，
// 避免短尾奏曲目闪烁，同时给玩家抬起最后一颗右轨音符的手留出缓冲
const SHOW_DELAY_MS: u64 = 1000;
// MenuButtonTable 中右侧红色 SKIP 按钮 ID（对应滑条最右两键 14/15）与点击音效 ID
const BUTTON_ID_SKIP_RIGHT: i32 = 0x12;
const SKIP_BUTTON_SE_ID: u32 = 0x91;

// PlayFinish::update:
//   51 57 6A 01 8B F9 E8 ?? ?? ?? ??
//   8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 84 C0 74 16
//   8B 4F 70 E8 ?? ?? ?? ?? 84 C0 75 3F
//   8B 4F 70 E8 ?? ?? ?? ?? EB 31
//   80 BF ?? ?? ?? ?? 00 75 2C
//   8D 44 24 04 C7 44 24 04 00 00 00 00 50
//   8D 87 ?? ?? ?? ?? 50 E8 ?? ?? ?? ??
const PLAY_FINISH_UPDATE_PATTERN: &[u8] = &[
    0x51, 0x57, 0x6A, 0x01, 0x8B, 0xF9, 0xE8, 0, 0, 0, 0, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0,
    0x84, 0xC0, 0x74, 0x16, 0x8B, 0x4F, 0x70, 0xE8, 0, 0, 0, 0, 0x84, 0xC0, 0x75, 0x3F, 0x8B, 0x4F,
    0x70, 0xE8, 0, 0, 0, 0, 0xEB, 0x31, 0x80, 0xBF, 0, 0, 0, 0, 0x00, 0x75, 0x2C, 0x8D, 0x44, 0x24,
    0x04, 0xC7, 0x44, 0x24, 0x04, 0x00, 0x00, 0x00, 0x00, 0x50, 0x8D, 0x87, 0, 0, 0, 0, 0x50, 0xE8,
    0, 0, 0, 0,
];
const PLAY_FINISH_UPDATE_MASK: &str = concat!(
    "xxxxxxx????",
    "xx????x????xxxx",
    "xxxx????xxxx",
    "xxxx????xx",
    "xx????xxx",
    "xxxxxxxxxxxxx",
    "xx????xx????",
);
const PLAY_MGR_SLOT_OFF: usize = 13;
const IS_TUTORIAL_REL_OFF: usize = 18;
const BGM_HANDLE_OFF_DISP: usize = 72;
const IS_BGM_PLAYING_REL_OFF: usize = 78;

// PlayFinish::enter:
//   53 56 57 8B F9 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ??
//   8B 4F 6C 8B F0 6A 04 E8 ?? ?? ?? ??
//   8A 9F ?? ?? ?? ?? 8B CE E8 ?? ?? ?? ?? 3C 01 75 39
//   68 ?? ?? ?? ?? E8 ?? ?? ?? ??
const PLAY_FINISH_ENTER_PATTERN: &[u8] = &[
    0x53, 0x56, 0x57, 0x8B, 0xF9, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8B, 0x4F, 0x6C, 0x8B,
    0xF0, 0x6A, 0x04, 0xE8, 0, 0, 0, 0, 0x8A, 0x9F, 0, 0, 0, 0, 0x8B, 0xCE, 0xE8, 0, 0, 0, 0, 0x3C,
    0x01, 0x75, 0x39, 0x68, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0,
];
const PLAY_FINISH_ENTER_MASK: &str = concat!(
    "xxxxxxx????x????",
    "xxxxxxxx????",
    "xx????xxx????xxxx",
    "x????x????",
);
const STOP_BGM_REL_OFF: usize = 51;

// PlayMusicTutorialObject 获取全局 projView::ButtonObject:
//   FF 35 ?? ?? ?? ??  push [g_buttonObjectTypeId]
//   8B 0D ?? ?? ?? ??  mov ecx, [g_viewManager]
//   E8 ?? ?? ?? ??     call ViewManager::getObject
//   8D 4D D4 89 46 68 C7 45 D4 27 00 00 00
const BUTTON_GET_OBJECT_PATTERN: &[u8] = &[
    0xFF, 0x35, 0, 0, 0, 0, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8D, 0x4D, 0xD4, 0x89, 0x46,
    0x68, 0xC7, 0x45, 0xD4, 0x27, 0x00, 0x00, 0x00,
];
const BUTTON_GET_OBJECT_MASK: &str = "xx????xx????x????xxxxxxxxxxxxx";
const BUTTON_TYPE_ID_SLOT_OFF: usize = 2;
const VIEW_MGR_SLOT_OFF: usize = 8;
const VIEW_MGR_GET_OBJ_REL_OFF: usize = 13;

// PlayMusicTutorialObject 轮询 ButtonObject 触控输入:
//   8B 4B 68 85 C0 8D 45 DC 50 0F 94 45 F3 E8 ?? ?? ?? ??
//   E8 ?? ?? ?? ?? 8B 4D DC 3B C8 73 6D 83 F9 12 7C 68 83 F9 13 7E 23 83 F9 14 75 5E
const BUTTON_POLL_PATTERN: &[u8] = &[
    0x8B, 0x4B, 0x68, 0x85, 0xC0, 0x8D, 0x45, 0xDC, 0x50, 0x0F, 0x94, 0x45, 0xF3, 0xE8, 0, 0, 0, 0,
    0xE8, 0, 0, 0, 0, 0x8B, 0x4D, 0xDC, 0x3B, 0xC8, 0x73, 0x6D, 0x83, 0xF9, 0x12, 0x7C, 0x68, 0x83,
    0xF9, 0x13, 0x7E, 0x23, 0x83, 0xF9, 0x14, 0x75, 0x5E,
];
const BUTTON_POLL_MASK: &str = "xxxxxxxxxxxxxx????x????xxxxxxxxxxxxxxxxxxxxxx";
const BUTTON_POLL_REL_OFF: usize = 14;

// PlayMusicTutorialObject 播放按钮音效 (SE 0x91) 与按下动画:
//   C7 45 D4 91 00 00 00 8B 00 6A 01 89 45 E8 8D 45 D0 6A 00 50 8D 45 D4
//   C7 45 D0 00 00 00 00 50 8D 45 C4 50 E8 ?? ?? ?? ?? 83 C4 14
//   8B 45 E8 3B 83 ?? ?? ?? ?? 0F 84 ?? ?? ?? ?? 8B 4B 68 8D 45 DC 6A 01 50 E8 ?? ?? ?? ??
const BUTTON_SE_AND_ANIM_PATTERN: &[u8] = &[
    0xC7, 0x45, 0xD4, 0x91, 0x00, 0x00, 0x00, 0x8B, 0x00, 0x6A, 0x01, 0x89, 0x45, 0xE8, 0x8D, 0x45,
    0xD0, 0x6A, 0x00, 0x50, 0x8D, 0x45, 0xD4, 0xC7, 0x45, 0xD0, 0x00, 0x00, 0x00, 0x00, 0x50, 0x8D,
    0x45, 0xC4, 0x50, 0xE8, 0, 0, 0, 0, 0x83, 0xC4, 0x14, 0x8B, 0x45, 0xE8, 0x3B, 0x83, 0, 0, 0, 0,
    0x0F, 0x84, 0, 0, 0, 0, 0x8B, 0x4B, 0x68, 0x8D, 0x45, 0xDC, 0x6A, 0x01, 0x50, 0xE8, 0, 0, 0, 0,
];
const BUTTON_SE_AND_ANIM_MASK: &str = concat!(
    "xxxxxxxxxxxxxxxxxxxxxxx",
    "xxxxxxxxxxxxx????xxx",
    "xxxxx????xx????xxxxxxxxxx????",
);
const PLAY_SE_REL_OFF: usize = 36;
const BUTTON_ANIM_REL_OFF: usize = 68;

// PlayMusicTutorialObject 查询 TutorialExitTable 预设并显示/隐藏右侧红色 SKIP 按钮:
//   8D 45 E4 50 8D 4D E8 E8 ?? ?? ?? ??
//   83 BB ?? ?? ?? ?? 00 8B 45 E4 75 10 83 C9 FF 80 BB ?? ?? ?? ?? 00 0F 44 C1 89 45 E4
//   39 83 ?? ?? ?? ?? 89 83 ?? ?? ?? ?? 0F 95 C1 88 8B ?? ?? ?? ??
//   85 C0 78 23 E8 ?? ?? ?? ?? 39 45 E4 7D 19
//   8B 4B 68 8D 45 D0 50 8D 45 E4 C7 45 D0 01 00 00 00 50 E8 ?? ?? ?? ??
//   EB 11 8B 4B 68 E8 ?? ?? ?? ??
const BUTTON_SHOW_HIDE_PATTERN: &[u8] = &[
    0x8D, 0x45, 0xE4, 0x50, 0x8D, 0x4D, 0xE8, 0xE8, 0, 0, 0, 0, 0x83, 0xBB, 0, 0, 0, 0, 0x00, 0x8B,
    0x45, 0xE4, 0x75, 0x10, 0x83, 0xC9, 0xFF, 0x80, 0xBB, 0, 0, 0, 0, 0x00, 0x0F, 0x44, 0xC1, 0x89,
    0x45, 0xE4, 0x39, 0x83, 0, 0, 0, 0, 0x89, 0x83, 0, 0, 0, 0, 0x0F, 0x95, 0xC1, 0x88, 0x8B, 0, 0,
    0, 0, 0x85, 0xC0, 0x78, 0x23, 0xE8, 0, 0, 0, 0, 0x39, 0x45, 0xE4, 0x7D, 0x19, 0x8B, 0x4B, 0x68,
    0x8D, 0x45, 0xD0, 0x50, 0x8D, 0x45, 0xE4, 0xC7, 0x45, 0xD0, 0x01, 0x00, 0x00, 0x00, 0x50, 0xE8,
    0, 0, 0, 0, 0xEB, 0x11, 0x8B, 0x4B, 0x68, 0xE8, 0, 0, 0, 0,
];
const BUTTON_SHOW_HIDE_MASK: &str = concat!(
    "xxxxxxxx????",
    "xx????xxxxxxxxxxx????xxxxxxx",
    "xx????xx????xxxxx????",
    "xxxxx????xxxxx",
    "xxxxxxxxxxxxxxxxxxx????",
    "xxxxxx????",
);
const TUTORIAL_PRESET_REL_OFF: usize = 8;
const BUTTON_SHOW_REL_OFF: usize = 94;
const BUTTON_HIDE_REL_OFF: usize = 104;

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

    let update_addr = scan_pattern(api, PLAY_FINISH_UPDATE_PATTERN, PLAY_FINISH_UPDATE_MASK)
        .ok_or_else(|| "PlayFinish::update signature was not found".to_owned())?;
    let enter_addr = scan_pattern(api, PLAY_FINISH_ENTER_PATTERN, PLAY_FINISH_ENTER_MASK)
        .ok_or_else(|| "PlayFinish::enter signature was not found".to_owned())?;
    let get_obj_addr = scan_pattern(api, BUTTON_GET_OBJECT_PATTERN, BUTTON_GET_OBJECT_MASK)
        .ok_or_else(|| "ButtonObject ViewManager lookup signature was not found".to_owned())?;
    let poll_addr = scan_pattern(api, BUTTON_POLL_PATTERN, BUTTON_POLL_MASK)
        .ok_or_else(|| "ButtonObject poll signature was not found".to_owned())?;
    let se_anim_addr = scan_pattern(api, BUTTON_SE_AND_ANIM_PATTERN, BUTTON_SE_AND_ANIM_MASK)
        .ok_or_else(|| "ButtonObject SE/anim signature was not found".to_owned())?;
    let show_hide_addr = scan_pattern(api, BUTTON_SHOW_HIDE_PATTERN, BUTTON_SHOW_HIDE_MASK)
        .ok_or_else(|| "ButtonObject show/hide signature was not found".to_owned())?;

    let play_mgr_slot = read_u32(api, update_addr + PLAY_MGR_SLOT_OFF)
        .ok_or_else(|| "Failed to read PlayManager slot".to_owned())?
        as usize;
    let is_tutorial = resolve_rel32_call(api, update_addr + IS_TUTORIAL_REL_OFF)
        .ok_or_else(|| "Failed to resolve isTutorial target".to_owned())?;
    let bgm_handle_off = read_u32(api, update_addr + BGM_HANDLE_OFF_DISP)
        .ok_or_else(|| "Failed to read BGM handle offset".to_owned())?
        as usize;
    let is_bgm_playing = resolve_rel32_call(api, update_addr + IS_BGM_PLAYING_REL_OFF)
        .ok_or_else(|| "Failed to resolve isBgmPlaying target".to_owned())?;
    let stop_bgm = resolve_rel32_call(api, enter_addr + STOP_BGM_REL_OFF)
        .ok_or_else(|| "Failed to resolve stopBgm target".to_owned())?;

    let button_type_id_slot = read_u32(api, get_obj_addr + BUTTON_TYPE_ID_SLOT_OFF)
        .ok_or_else(|| "Failed to read ButtonObject type id slot".to_owned())?
        as usize;
    let view_mgr_slot = read_u32(api, get_obj_addr + VIEW_MGR_SLOT_OFF)
        .ok_or_else(|| "Failed to read ViewManager slot".to_owned())?
        as usize;
    let view_mgr_get_obj = resolve_rel32_call(api, get_obj_addr + VIEW_MGR_GET_OBJ_REL_OFF)
        .ok_or_else(|| "Failed to resolve ViewManager::getObject target".to_owned())?;
    let button_poll = resolve_rel32_call(api, poll_addr + BUTTON_POLL_REL_OFF)
        .ok_or_else(|| "Failed to resolve ButtonObject::pollTouch target".to_owned())?;
    let play_se = resolve_rel32_call(api, se_anim_addr + PLAY_SE_REL_OFF)
        .ok_or_else(|| "Failed to resolve playSe target".to_owned())?;
    let button_anim = resolve_rel32_call(api, se_anim_addr + BUTTON_ANIM_REL_OFF)
        .ok_or_else(|| "Failed to resolve ButtonObject::playPressAnim target".to_owned())?;
    let tutorial_preset = resolve_rel32_call(api, show_hide_addr + TUTORIAL_PRESET_REL_OFF)
        .ok_or_else(|| "Failed to resolve TutorialExitTable preset lookup".to_owned())?;
    let button_show = resolve_rel32_call(api, show_hide_addr + BUTTON_SHOW_REL_OFF)
        .ok_or_else(|| "Failed to resolve ButtonObject::show target".to_owned())?;
    let button_hide = resolve_rel32_call(api, show_hide_addr + BUTTON_HIDE_REL_OFF)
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
        hide_native_button_if_shown();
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

unsafe fn show_native_button() {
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

unsafe fn hide_native_button_if_shown() {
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

    let current = this
        .add(CURRENT_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();
    let pending_before = this
        .add(PENDING_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();

    if current == PLAY_FINISH_STATE && pending_before < 0 && !is_tutorial_active() {
        handle_play_finish_frame(this);
    } else {
        hide_native_button_if_shown();
        reset_session_state();
    }

    let original: UpdateFn = std::mem::transmute(original_addr);
    let result = original(this);

    let pending_after = this
        .add(PENDING_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();
    if pending_after >= 0 {
        hide_native_button_if_shown();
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
        hide_native_button_if_shown();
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
        hide_native_button_if_shown();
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

    show_native_button();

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

fn scan_pattern(api: &Api, pattern: &[u8], mask: &str) -> Option<usize> {
    let text = api.aob_scan(api.text_base(), api.text_size(), pattern, mask);
    if text != 0 {
        return Some(text);
    }
    let image = api.aob_scan(api.game_base(), api.game_size(), pattern, mask);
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

    #[test]
    fn skip_outro_patterns_match_mask_lengths_and_offsets() {
        assert_eq!(
            PLAY_FINISH_UPDATE_PATTERN.len(),
            PLAY_FINISH_UPDATE_MASK.len()
        );
        assert_eq!(
            PLAY_FINISH_ENTER_PATTERN.len(),
            PLAY_FINISH_ENTER_MASK.len()
        );
        assert_eq!(
            BUTTON_GET_OBJECT_PATTERN.len(),
            BUTTON_GET_OBJECT_MASK.len()
        );
        assert_eq!(BUTTON_POLL_PATTERN.len(), BUTTON_POLL_MASK.len());
        assert_eq!(
            BUTTON_SE_AND_ANIM_PATTERN.len(),
            BUTTON_SE_AND_ANIM_MASK.len()
        );
        assert_eq!(BUTTON_SHOW_HIDE_PATTERN.len(), BUTTON_SHOW_HIDE_MASK.len());

        assert_eq!(PLAY_FINISH_UPDATE_PATTERN[PLAY_MGR_SLOT_OFF - 2], 0x8B);
        assert_eq!(PLAY_FINISH_UPDATE_PATTERN[IS_TUTORIAL_REL_OFF - 1], 0xE8);
        assert_eq!(PLAY_FINISH_UPDATE_PATTERN[BGM_HANDLE_OFF_DISP - 2], 0x8D);
        assert_eq!(PLAY_FINISH_UPDATE_PATTERN[IS_BGM_PLAYING_REL_OFF - 1], 0xE8);
        assert_eq!(PLAY_FINISH_ENTER_PATTERN[STOP_BGM_REL_OFF - 1], 0xE8);

        assert_eq!(BUTTON_GET_OBJECT_PATTERN[BUTTON_TYPE_ID_SLOT_OFF - 2], 0xFF);
        assert_eq!(BUTTON_GET_OBJECT_PATTERN[VIEW_MGR_SLOT_OFF - 2], 0x8B);
        assert_eq!(
            BUTTON_GET_OBJECT_PATTERN[VIEW_MGR_GET_OBJ_REL_OFF - 1],
            0xE8
        );
        assert_eq!(BUTTON_POLL_PATTERN[BUTTON_POLL_REL_OFF - 1], 0xE8);
        assert_eq!(BUTTON_SE_AND_ANIM_PATTERN[PLAY_SE_REL_OFF - 1], 0xE8);
        assert_eq!(BUTTON_SE_AND_ANIM_PATTERN[BUTTON_ANIM_REL_OFF - 1], 0xE8);
        assert_eq!(BUTTON_SHOW_HIDE_PATTERN[TUTORIAL_PRESET_REL_OFF - 1], 0xE8);
        assert_eq!(BUTTON_SHOW_HIDE_PATTERN[BUTTON_SHOW_REL_OFF - 1], 0xE8);
        assert_eq!(BUTTON_SHOW_HIDE_PATTERN[BUTTON_HIDE_REL_OFF - 1], 0xE8);
    }
}
