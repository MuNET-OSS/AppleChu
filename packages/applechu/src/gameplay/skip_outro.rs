use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::util::api::Api;

const PENDING_STATE_OFFSET: usize = 0x14;

// 音符全部打完进入 PlayFinish 后延迟 1s 再弹出右侧红色 SKIP 按钮，
// 避免短尾奏曲目闪烁，同时给玩家抬起最后一颗右轨音符的手留出缓冲
const SHOW_DELAY_MS: u64 = 1000;
// MenuButtonTable 中右侧红色 SKIP 按钮 ID（对应滑条最右两键 14/15）与点击音效 ID
const BUTTON_ID_SKIP_RIGHT: i32 = 0x12;
const SKIP_BUTTON_SE_ID: u32 = 0x91;

struct PlayFinishUpdateSpec {
    pattern: &'static [u8],
    mask: &'static str,
    play_mgr_slot_off: usize,
    is_tutorial_rel_off: usize,
    bgm_handle_off_disp: usize,
    is_bgm_playing_rel_off: usize,
}

struct PlayFinishEnterSpec {
    pattern: &'static [u8],
    mask: &'static str,
    stop_bgm_rel_off: usize,
}

struct ButtonGetObjectSpec {
    pattern: &'static [u8],
    mask: &'static str,
    type_id_slot_off: usize,
    view_mgr_slot_off: usize,
    get_obj_rel_off: usize,
}

struct ButtonPollSpec {
    pattern: &'static [u8],
    mask: &'static str,
    poll_rel_off: usize,
}

struct ButtonSeAnimSpec {
    pattern: &'static [u8],
    mask: &'static str,
    play_se_rel_off: usize,
    anim_rel_off: usize,
}

struct ButtonShowHideSpec {
    pattern: &'static [u8],
    mask: &'static str,
    preset_rel_off: usize,
    show_rel_off: usize,
    hide_rel_off: usize,
}

// 兼容带帧指针 (EBP) 与省略帧指针 (FPO/ESP) 两套编译器代码生成形态
const PLAY_FINISH_UPDATE_SPECS: &[PlayFinishUpdateSpec] = &[
    PlayFinishUpdateSpec {
        // 51 57 6A 01 8B F9 E8 ?? ?? ?? ??
        // 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 84 C0 74 16
        // 8B 4F 70 E8 ?? ?? ?? ?? 84 C0 75 3F
        // 8B 4F 70 E8 ?? ?? ?? ?? EB 31
        // 80 BF ?? ?? ?? ?? 00 75 2C
        // 8D 44 24 04 C7 44 24 04 00 00 00 00 50 8D 87 ?? ?? ?? ?? 50 E8 ?? ?? ?? ??
        pattern: &[
            0x51, 0x57, 0x6A, 0x01, 0x8B, 0xF9, 0xE8, 0, 0, 0, 0, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0,
            0, 0, 0, 0x84, 0xC0, 0x74, 0x16, 0x8B, 0x4F, 0x70, 0xE8, 0, 0, 0, 0, 0x84, 0xC0, 0x75,
            0x3F, 0x8B, 0x4F, 0x70, 0xE8, 0, 0, 0, 0, 0xEB, 0x31, 0x80, 0xBF, 0, 0, 0, 0, 0x00,
            0x75, 0x2C, 0x8D, 0x44, 0x24, 0x04, 0xC7, 0x44, 0x24, 0x04, 0x00, 0x00, 0x00, 0x00,
            0x50, 0x8D, 0x87, 0, 0, 0, 0, 0x50, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxxxxxx????",
            "xx????x????xxxx",
            "xxxx????xxxx",
            "xxxx????xx",
            "xx????xxx",
            "xxxxxxxxxxxxx",
            "xx????xx????",
        ),
        play_mgr_slot_off: 13,
        is_tutorial_rel_off: 18,
        bgm_handle_off_disp: 72,
        is_bgm_playing_rel_off: 78,
    },
    PlayFinishUpdateSpec {
        // 8D 44 24 04 50 8D 87 ?? ?? ?? ?? 50 C7 44 24 0C 00 00 00 00 E8 ?? ?? ?? ??
        pattern: &[
            0x51, 0x57, 0x6A, 0x01, 0x8B, 0xF9, 0xE8, 0, 0, 0, 0, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0,
            0, 0, 0, 0x84, 0xC0, 0x74, 0x16, 0x8B, 0x4F, 0x70, 0xE8, 0, 0, 0, 0, 0x84, 0xC0, 0x75,
            0x3F, 0x8B, 0x4F, 0x70, 0xE8, 0, 0, 0, 0, 0xEB, 0x31, 0x80, 0xBF, 0, 0, 0, 0, 0x00,
            0x75, 0x2C, 0x8D, 0x44, 0x24, 0x04, 0x50, 0x8D, 0x87, 0, 0, 0, 0, 0x50, 0xC7, 0x44,
            0x24, 0x0C, 0x00, 0x00, 0x00, 0x00, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxxxxxx????",
            "xx????x????xxxx",
            "xxxx????xxxx",
            "xxxx????xx",
            "xx????xxx",
            "xxxxxxx????xxxxxxxxxx????",
        ),
        play_mgr_slot_off: 13,
        is_tutorial_rel_off: 18,
        bgm_handle_off_disp: 64,
        is_bgm_playing_rel_off: 78,
    },
];

const PLAY_FINISH_ENTER_SPECS: &[PlayFinishEnterSpec] = &[
    PlayFinishEnterSpec {
        // 53 56 57 8B F9 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ??
        // 8B 4F 6C 8B F0 6A 04 E8 ?? ?? ?? ??
        // 8A 9F ?? ?? ?? ?? 8B CE E8 ?? ?? ?? ?? 3C 01 75 39 68 ?? ?? ?? ?? E8 ?? ?? ?? ??
        pattern: &[
            0x53, 0x56, 0x57, 0x8B, 0xF9, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8B, 0x4F,
            0x6C, 0x8B, 0xF0, 0x6A, 0x04, 0xE8, 0, 0, 0, 0, 0x8A, 0x9F, 0, 0, 0, 0, 0x8B, 0xCE,
            0xE8, 0, 0, 0, 0, 0x3C, 0x01, 0x75, 0x39, 0x68, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxxxxxx????x????",
            "xxxxxxxx????",
            "xx????xxx????xxxx",
            "x????x????",
        ),
        stop_bgm_rel_off: 51,
    },
    PlayFinishEnterSpec {
        // 56 57 8B F9 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ??
        // 8B 4F 6C 6A 04 8B F0 E8 ?? ?? ?? ??
        // 8B CE E8 ?? ?? ?? ?? 3C 01 75 17 68 ?? ?? ?? ?? E8 ?? ?? ?? ??
        pattern: &[
            0x56, 0x57, 0x8B, 0xF9, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8B, 0x4F, 0x6C,
            0x6A, 0x04, 0x8B, 0xF0, 0xE8, 0, 0, 0, 0, 0x8B, 0xCE, 0xE8, 0, 0, 0, 0, 0x3C, 0x01,
            0x75, 0x17, 0x68, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxxxxx????x????",
            "xxxxxxxx????",
            "xxx????xxxx",
            "x????x????",
        ),
        stop_bgm_rel_off: 44,
    },
];

// PlayMusicTutorialObject 获取全局 projView::ButtonObject:
//   push [g_buttonObjectTypeId]; mov ecx, [g_viewManager]; call ViewManager::getObject
const BUTTON_GET_OBJECT_SPECS: &[ButtonGetObjectSpec] = &[
    ButtonGetObjectSpec {
        pattern: &[
            0xFF, 0x35, 0, 0, 0, 0, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8D, 0x4D, 0xD4,
            0x89, 0x46, 0x68, 0xC7, 0x45, 0xD4, 0x27, 0x00, 0x00, 0x00,
        ],
        mask: "xx????xx????x????xxxxxxxxxxxxx",
        type_id_slot_off: 2,
        view_mgr_slot_off: 8,
        get_obj_rel_off: 13,
    },
    ButtonGetObjectSpec {
        pattern: &[
            0xFF, 0x35, 0, 0, 0, 0, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8D, 0x4C, 0x24,
            0x08, 0x89, 0x46, 0x68, 0xC7, 0x44, 0x24, 0x08, 0x27, 0x00, 0x00, 0x00,
        ],
        mask: "xx????xx????x????xxxxxxxxxxxxxxx",
        type_id_slot_off: 2,
        view_mgr_slot_off: 8,
        get_obj_rel_off: 13,
    },
];

// PlayMusicTutorialObject 轮询 ButtonObject 触控输入
const BUTTON_POLL_SPECS: &[ButtonPollSpec] = &[
    ButtonPollSpec {
        pattern: &[
            0x8B, 0x4B, 0x68, 0x85, 0xC0, 0x8D, 0x45, 0xDC, 0x50, 0x0F, 0x94, 0x45, 0xF3, 0xE8, 0,
            0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8B, 0x4D, 0xDC, 0x3B, 0xC8, 0x73, 0x6D, 0x83, 0xF9, 0x12,
            0x7C, 0x68, 0x83, 0xF9, 0x13, 0x7E, 0x23, 0x83, 0xF9, 0x14, 0x75, 0x5E,
        ],
        mask: "xxxxxxxxxxxxxx????x????xxxxxxxxxxxxxxxxxxxxxx",
        poll_rel_off: 14,
    },
    ButtonPollSpec {
        pattern: &[
            0x8B, 0x4D, 0x68, 0x85, 0xC0, 0x8D, 0x44, 0x24, 0, 0x50, 0x0F, 0x94, 0x44, 0x24, 0,
            0xE8, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x8B, 0x4C, 0x24, 0, 0x3B, 0xC8, 0x0F, 0x83, 0, 0,
            0, 0, 0x83, 0xF9, 0x12, 0x0F, 0x8C, 0, 0, 0, 0, 0x83, 0xF9, 0x13, 0x7E, 0, 0x83, 0xF9,
            0x14, 0x0F, 0x85, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxxxxxxx?xxxxx?x????",
            "x????xxx?xxxx????",
            "xxxxx????xxxx?xxxxx????",
        ),
        poll_rel_off: 16,
    },
];

// PlayMusicTutorialObject 播放按钮音效 (SE 0x91) 与按下动画
const BUTTON_SE_AND_ANIM_SPECS: &[ButtonSeAnimSpec] = &[
    ButtonSeAnimSpec {
        pattern: &[
            0xC7, 0x45, 0xD4, 0x91, 0x00, 0x00, 0x00, 0x8B, 0x00, 0x6A, 0x01, 0x89, 0x45, 0xE8,
            0x8D, 0x45, 0xD0, 0x6A, 0x00, 0x50, 0x8D, 0x45, 0xD4, 0xC7, 0x45, 0xD0, 0x00, 0x00,
            0x00, 0x00, 0x50, 0x8D, 0x45, 0xC4, 0x50, 0xE8, 0, 0, 0, 0, 0x83, 0xC4, 0x14, 0x8B,
            0x45, 0xE8, 0x3B, 0x83, 0, 0, 0, 0, 0x0F, 0x84, 0, 0, 0, 0, 0x8B, 0x4B, 0x68, 0x8D,
            0x45, 0xDC, 0x6A, 0x01, 0x50, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxxxxxxxxxxxxxxxxxxxxxx",
            "xxxxxxxxxxxxx????xxx",
            "xxxxx????xx????xxxxxxxxxx????",
        ),
        play_se_rel_off: 36,
        anim_rel_off: 68,
    },
    ButtonSeAnimSpec {
        pattern: &[
            0xC7, 0x44, 0x24, 0, 0x00, 0x00, 0x00, 0x00, 0xC7, 0x44, 0x24, 0, 0x91, 0x00, 0x00,
            0x00, 0x8D, 0x44, 0x24, 0, 0x50, 0xE8, 0, 0, 0, 0, 0x83, 0xC4, 0x14, 0x8B, 0x44, 0x24,
            0, 0x3B, 0x07, 0x0F, 0x84, 0, 0, 0, 0, 0x8B, 0x4D, 0x68, 0x6A, 0x01, 0x8D, 0x44, 0x24,
            0, 0x50, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxx?xxxxxxx?xxxx",
            "xxx?xx????xxx",
            "xxx?xxxx????xxxxxxxx?xx????",
        ),
        play_se_rel_off: 22,
        anim_rel_off: 52,
    },
];

// PlayMusicTutorialObject 查询 TutorialExitTable 预设并显示/隐藏右侧红色 SKIP 按钮
const BUTTON_SHOW_HIDE_SPECS: &[ButtonShowHideSpec] = &[
    ButtonShowHideSpec {
        pattern: &[
            0x8D, 0x45, 0xE4, 0x50, 0x8D, 0x4D, 0xE8, 0xE8, 0, 0, 0, 0, 0x83, 0xBB, 0, 0, 0, 0,
            0x00, 0x8B, 0x45, 0xE4, 0x75, 0x10, 0x83, 0xC9, 0xFF, 0x80, 0xBB, 0, 0, 0, 0, 0x00,
            0x0F, 0x44, 0xC1, 0x89, 0x45, 0xE4, 0x39, 0x83, 0, 0, 0, 0, 0x89, 0x83, 0, 0, 0, 0,
            0x0F, 0x95, 0xC1, 0x88, 0x8B, 0, 0, 0, 0, 0x85, 0xC0, 0x78, 0x23, 0xE8, 0, 0, 0, 0,
            0x39, 0x45, 0xE4, 0x7D, 0x19, 0x8B, 0x4B, 0x68, 0x8D, 0x45, 0xD0, 0x50, 0x8D, 0x45,
            0xE4, 0xC7, 0x45, 0xD0, 0x01, 0x00, 0x00, 0x00, 0x50, 0xE8, 0, 0, 0, 0, 0xEB, 0x11,
            0x8B, 0x4B, 0x68, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxxxxxxx????",
            "xx????xxxxxxxxxxx????xxxxxxx",
            "xx????xx????xxxxx????",
            "xxxxx????xxxxx",
            "xxxxxxxxxxxxxxxxxxx????",
            "xxxxxx????",
        ),
        preset_rel_off: 8,
        show_rel_off: 94,
        hide_rel_off: 104,
    },
    ButtonShowHideSpec {
        pattern: &[
            0x8D, 0x44, 0x24, 0, 0x50, 0x8D, 0x4C, 0x24, 0, 0xE8, 0, 0, 0, 0, 0x83, 0x3F, 0x00,
            0x8B, 0x44, 0x24, 0, 0x75, 0x11, 0x83, 0xC9, 0xFF, 0x80, 0xBD, 0, 0, 0, 0, 0x00, 0x0F,
            0x44, 0xC1, 0x89, 0x44, 0x24, 0, 0x39, 0x85, 0, 0, 0, 0, 0x89, 0x85, 0, 0, 0, 0, 0x0F,
            0x95, 0xC1, 0x88, 0x8D, 0, 0, 0, 0, 0x85, 0xC0, 0x78, 0x27, 0xE8, 0, 0, 0, 0, 0x39,
            0x44, 0x24, 0, 0x7D, 0x1C, 0x8B, 0x4D, 0x68, 0x8D, 0x44, 0x24, 0, 0x50, 0x8D, 0x44,
            0x24, 0, 0x50, 0xC7, 0x44, 0x24, 0, 0x01, 0x00, 0x00, 0x00, 0xE8, 0, 0, 0, 0, 0xEB,
            0x11, 0x8B, 0x4D, 0x68, 0xE8, 0, 0, 0, 0,
        ],
        mask: concat!(
            "xxx?xxxx?x????",
            "xxxxxx?xxxxxxx????xxxxxxx?",
            "xx????xx????xxxxx????",
            "xxxxx????xxx?xx",
            "xxxxxx?xxxx?xxxx?xxxxx????",
            "xxxxxx????",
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
        .find_map(|spec| scan_pattern(api, spec.pattern, spec.mask).map(|addr| (addr, spec)))
        .ok_or_else(|| "PlayFinish::update signature was not found".to_owned())?;
    let (enter_addr, enter_spec) = PLAY_FINISH_ENTER_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern, spec.mask).map(|addr| (addr, spec)))
        .ok_or_else(|| "PlayFinish::enter signature was not found".to_owned())?;
    let (get_obj_addr, get_obj_spec) = BUTTON_GET_OBJECT_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern, spec.mask).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject ViewManager lookup signature was not found".to_owned())?;
    let (poll_addr, poll_spec) = BUTTON_POLL_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern, spec.mask).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject poll signature was not found".to_owned())?;
    let (se_anim_addr, se_anim_spec) = BUTTON_SE_AND_ANIM_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern, spec.mask).map(|addr| (addr, spec)))
        .ok_or_else(|| "ButtonObject SE/anim signature was not found".to_owned())?;
    let (show_hide_addr, show_hide_spec) = BUTTON_SHOW_HIDE_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern, spec.mask).map(|addr| (addr, spec)))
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
        for spec in PLAY_FINISH_UPDATE_SPECS {
            assert_eq!(spec.pattern.len(), spec.mask.len());
            assert_eq!(spec.pattern[spec.play_mgr_slot_off - 2], 0x8B);
            assert_eq!(spec.pattern[spec.is_tutorial_rel_off - 1], 0xE8);
            assert_eq!(spec.pattern[spec.bgm_handle_off_disp - 2], 0x8D);
            assert_eq!(spec.pattern[spec.is_bgm_playing_rel_off - 1], 0xE8);
        }
        for spec in PLAY_FINISH_ENTER_SPECS {
            assert_eq!(spec.pattern.len(), spec.mask.len());
            assert_eq!(spec.pattern[spec.stop_bgm_rel_off - 1], 0xE8);
        }
        for spec in BUTTON_GET_OBJECT_SPECS {
            assert_eq!(spec.pattern.len(), spec.mask.len());
            assert_eq!(spec.pattern[spec.type_id_slot_off - 2], 0xFF);
            assert_eq!(spec.pattern[spec.view_mgr_slot_off - 2], 0x8B);
            assert_eq!(spec.pattern[spec.get_obj_rel_off - 1], 0xE8);
        }
        for spec in BUTTON_POLL_SPECS {
            assert_eq!(spec.pattern.len(), spec.mask.len());
            assert_eq!(spec.pattern[spec.poll_rel_off - 1], 0xE8);
        }
        for spec in BUTTON_SE_AND_ANIM_SPECS {
            assert_eq!(spec.pattern.len(), spec.mask.len());
            assert_eq!(spec.pattern[spec.play_se_rel_off - 1], 0xE8);
            assert_eq!(spec.pattern[spec.anim_rel_off - 1], 0xE8);
        }
        for spec in BUTTON_SHOW_HIDE_SPECS {
            assert_eq!(spec.pattern.len(), spec.mask.len());
            assert_eq!(spec.pattern[spec.preset_rel_off - 1], 0xE8);
            assert_eq!(spec.pattern[spec.show_rel_off - 1], 0xE8);
            assert_eq!(spec.pattern[spec.hide_rel_off - 1], 0xE8);
        }
    }
}
