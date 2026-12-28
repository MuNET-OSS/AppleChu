use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::gameplay::hotkeys::EdgeHotkey;
use crate::gameplay::play_music_hook;
use crate::gameplay::state_machine::{find_bytes, GameImage};
use crate::util::api::Api;
use crate::util::pattern;

const RUNNING_FLAG_OFFSET: usize = 0x04;
const STATE_FRAME_OFFSET: usize = 0x0C;
const PENDING_STATE_OFFSET: usize = 0x14;
const CHILD_SM_OFFSET: usize = 0x40;
const SELECT_OBJ_OFFSET: usize = 0x68;
const SELECT_MUSIC_OBJ_OFFSET: usize = 0x6C;
// GameObjectBase::release / hide 虚表槽位（vtable[7]）
const VIEW_OBJ_HIDE_VTABLE_OFF: usize = 0x1C;
const PLAY_SELECT_STATE_RTTI: &[u8] = b".?AV?$StateMachineParam@VPlaySelect@projGame@@";

// Play::State_PlayMusicResult::update 尾部汇总了结算收尾、游客判定与目标状态索引
const PLAY_MUSIC_RESULT_TAIL_PATTERN: &str = concat!(
    "8B CF E8 ?? ?? ?? ?? 3C 01 75 44 ",
    "8B CF E8 ?? ?? ?? ?? ",
    "8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 8B C8 E8 ?? ?? ?? ?? 8D 48 ?? E8 ?? ?? ?? ?? 84 C0 75 15 ",
    "8B CF E8 ?? ?? ?? ?? 3C 01 75 0A ",
    "5F C7 46 14 ?? 00 00 00 5E C3 ",
    "5F C7 46 14 ?? 00 00 00 5E C3 ",
    "C7 46 14 00 00 00 00",
);

struct PlaySelectParentSpec {
    pattern: &'static str,
    preload_mgr_slot_off: usize,
    release_preview_rel_off: usize,
    play_mgr_slot_off: usize,
}

const PLAY_SELECT_PARENT_SPECS: &[PlaySelectParentSpec] = &[
    PlaySelectParentSpec {
        pattern: concat!(
            "56 8B F1 83 7E 40 00 74 0D 8B 46 40 8B 40 04 C1 E8 1F 34 01 74 65 ",
            "8B 0D ?? ?? ?? ?? 57 E8 ?? ?? ?? ?? ",
            "8B 3D ?? ?? ?? ?? 8B CF E8 ?? ?? ?? ?? 3C 01 74 16",
        ),
        preload_mgr_slot_off: 24,
        release_preview_rel_off: 30,
        play_mgr_slot_off: 36,
    },
    PlaySelectParentSpec {
        pattern: concat!(
            "56 8B F1 83 7E 40 00 74 0E 8B 46 40 83 78 04 00 0F 9D C0 84 C0 74 45 ",
            "8B 0D ?? ?? ?? ?? 57 E8 ?? ?? ?? ?? ",
            "8B 3D ?? ?? ?? ?? 8B CF E8 ?? ?? ?? ?? 3C 01 75 0A",
        ),
        preload_mgr_slot_off: 25,
        release_preview_rel_off: 31,
        play_mgr_slot_off: 37,
    },
];

// Play::State_PlayMusic::update（游玩结束返回父状态机，拦截后可跳过单曲结算直接收尾）
const PLAY_MUSIC_PARENT_PATTERNS: &[&str] = &[
    concat!(
        "83 EC 08 56 8B F1 83 7E 40 00 74 0D 8B 46 40 8B 40 04 C1 E8 1F 34 01 74 2E ",
        "8B 0D ?? ?? ?? ?? 8D 44 24 04 50 6A 00 8D 44 24 10 C7 44 24 0C 00 00 00 00 50 ",
        "C7 44 24 14 03 00 00 00 E8 ?? ?? ?? ?? C7 46 14",
    ),
    concat!(
        "83 EC 08 56 8B F1 83 7E 40 00 74 0E 8B 46 40 83 78 04 00 0F 9D C0 84 C0 74 2E ",
        "8B 0D ?? ?? ?? ?? 8D 44 24 04 50 6A 00 8D 44 24 10 50 ",
        "C7 44 24 10 00 00 00 00 C7 44 24 14 03 00 00 00 E8 ?? ?? ?? ?? C7 46 14",
    ),
];

struct MusicViewCleanupSpec {
    pattern: &'static str,
    view_mgr_slot_off: usize,
    info_type_id_slot_off: usize,
    get_obj_rel_off: usize,
    stage_type_id_slot_off: usize,
    hide_stage_rel_off: usize,
    chara_type_id_slot_off: usize,
    hide_chara_rel_off: usize,
}

// Play::State_PlayTutorial::update 退出打歌且不进 PlayMusicResult 时收起全部打歌 ViewObject 的标准序列
const MUSIC_VIEW_CLEANUP_SPECS: &[MusicViewCleanupSpec] = &[
    MusicViewCleanupSpec {
        pattern: concat!(
            "8B 1D ?? ?? ?? ?? 8B CB FF 35 ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
            "FF 35 ?? ?? ?? ?? 8B CB 8B F8 E8 ?? ?? ?? ?? ",
            "8B 17 8B CF 8B F0 FF 52 1C ",
            "8B CE E8 ?? ?? ?? ?? ",
            "FF 35 ?? ?? ?? ?? 8B CB E8 ?? ?? ?? ?? 8B C8 E8 ?? ?? ?? ??",
        ),
        view_mgr_slot_off: 2,
        info_type_id_slot_off: 10,
        get_obj_rel_off: 15,
        stage_type_id_slot_off: 21,
        hide_stage_rel_off: 46,
        chara_type_id_slot_off: 52,
        hide_chara_rel_off: 66,
    },
    MusicViewCleanupSpec {
        pattern: concat!(
            "8B 1D ?? ?? ?? ?? FF 35 ?? ?? ?? ?? 8B CB E8 ?? ?? ?? ?? ",
            "FF 35 ?? ?? ?? ?? 8B CB 8B F8 E8 ?? ?? ?? ?? ",
            "8B 17 8B CF 8B F0 FF 52 1C ",
            "8B CE E8 ?? ?? ?? ?? ",
            "FF 35 ?? ?? ?? ?? 8B CB E8 ?? ?? ?? ?? 8B C8 E8 ?? ?? ?? ??",
        ),
        view_mgr_slot_off: 2,
        info_type_id_slot_off: 8,
        get_obj_rel_off: 15,
        stage_type_id_slot_off: 21,
        hide_stage_rel_off: 46,
        chara_type_id_slot_off: 52,
        hide_chara_rel_off: 66,
    },
];

// Play::State_PlayMusicResult::enter 切回通用菜单背景（BgMode = 0）
const COMMON_BG_RESET_PATTERN: &str = concat!(
    "8B 0D ?? ?? ?? ?? 56 8B 35 ?? ?? ?? ?? 57 FF 35 ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
    "8B CE 8B F8 E8 ?? ?? ?? ?? 8B CF 3C 01 75 0A 6A 03 E8 ?? ?? ?? ?? 5F 5E C3 6A 00 E8 ?? ?? ?? ??",
);
const COMMON_BG_TYPE_ID_SLOT_OFF: usize = 16;
const COMMON_BG_SET_MODE_REL_OFF: usize = 53;

// PlaySelect::State4_update（主选歌界面）
const PLAY_SELECT_S4_PATTERN: &str =
    "83 EC ?? 53 56 57 8B F9 B3 01 8D 8F ?? ?? 00 00 E8 ?? ?? ?? ?? 83 E8 03";
const S4_SUB_SM_OFF_DISP: usize = 12;
const S4_GET_SUB_STATE_REL: usize = 17;

// PlaySelect::State5_update（难度/确认界面）
const PLAY_SELECT_S5_PATTERN: &str =
    "83 EC ?? 53 55 56 57 8B F9 E8 ?? ?? ?? ?? 80 BF ?? ?? 00 00 01 8B D8 75 5F 8D 8F ?? ?? 00 00";
const S5_SUB_SM_OFF_DISP: usize = 27;

// PlaySelect 从 State5 退回 State4 的取消辅助函数
const PLAY_SELECT_S5_CANCEL_PATTERN: &str =
    "80 7C 24 04 01 56 8B F1 75 ?? 57 8D 8E ?? ?? 00 00 E8 ?? ?? ?? ?? 3D FC 3A 00 00";

struct SelectCleanupSpec {
    pattern: &'static str,
    hide_music_rel: usize,
    hide_sub_rels: &'static [usize],
    set_mode_rel: usize,
    hide_obj_rel: usize,
    timer_off_disp: usize,
    hide_timer_rel: usize,
    hide_extra_rel: usize,
}

// PlaySelect::State4_update 内切换模式时的标准 UI 收起与退出序列
const SELECT_CLEANUP_SPECS: &[SelectCleanupSpec] = &[
    SelectCleanupSpec {
        pattern: concat!(
            "8B 4F 6C E8 ?? ?? ?? ?? ",
            "8B 4F 68 E8 ?? ?? ?? ?? ",
            "8B 4F 68 E8 ?? ?? ?? ?? ",
            "8B 4F 68 E8 ?? ?? ?? ?? ",
            "8B 4F 68 E8 ?? ?? ?? ?? ",
            "8B 4F 68 8D 44 24 ?? 6A FF 50 C7 44 24 ?? 00 00 00 00 E8 ?? ?? ?? ?? ",
            "8B 4F 68 6A 00 E8 ?? ?? ?? ?? ",
            "8B 8F ?? ?? 00 00 6A 00 E8 ?? ?? ?? ?? ",
            "8B 4F 68 6A 00 E8 ?? ?? ?? ?? ",
            "C7 47 04 00 00 00 00",
        ),
        hide_music_rel: 4,
        hide_sub_rels: &[12, 20, 28, 36],
        set_mode_rel: 59,
        hide_obj_rel: 69,
        timer_off_disp: 75,
        hide_timer_rel: 82,
        hide_extra_rel: 92,
    },
    SelectCleanupSpec {
        pattern: concat!(
            "8B 4F 6C E8 ?? ?? ?? ?? ",
            "8B 4F 68 E8 ?? ?? ?? ?? ",
            "8B 4F 68 E8 ?? ?? ?? ?? ",
            "8B 4F 68 6A FF 8D 44 24 ?? 50 C7 44 24 ?? 00 00 00 00 E8 ?? ?? ?? ?? ",
            "8B 4F 68 6A 00 E8 ?? ?? ?? ?? ",
            "8B 8F ?? ?? 00 00 6A 00 E8 ?? ?? ?? ?? ",
            "8B 4F 68 6A 00 E8 ?? ?? ?? ?? ",
            "C7 47 04 00 00 00 00",
        ),
        hide_music_rel: 4,
        hide_sub_rels: &[12, 20],
        set_mode_rel: 43,
        hide_obj_rel: 53,
        timer_off_disp: 59,
        hide_timer_rel: 66,
        hide_extra_rel: 76,
    },
];

type UpdateFn = unsafe extern "thiscall" fn(*mut u8) -> *mut c_void;
type VoidThiscallFn = unsafe extern "thiscall" fn(*mut c_void);
type U8ArgThiscallFn = unsafe extern "thiscall" fn(*mut c_void, u8);
type I32ArgThiscallFn = unsafe extern "thiscall" fn(*mut c_void, i32);
type ViewManagerGetObjFn = unsafe extern "thiscall" fn(*mut c_void, u32) -> *mut c_void;
type SetModeThiscallFn = unsafe extern "thiscall" fn(*mut c_void, *const i32, i32);
type GetI32ThiscallFn = unsafe extern "thiscall" fn(*mut c_void) -> i32;
type GetPtrThiscallFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut u8;
type GetBoolThiscallFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;

#[derive(Clone, Copy, Debug)]
struct EndPlaySymbols {
    play_select_parent_update: usize,
    play_music_parent_update: usize,
    play_select_s4_update: usize,
    play_select_s5_update: usize,
    play_select_s5_cancel: usize,
    s4_sub_sm_off: usize,
    s5_sub_sm_off: usize,
    get_sub_state_fn: usize,
    hide_music_fn: usize,
    hide_sub_fns: [usize; 4],
    hide_sub_count: usize,
    set_mode_fn: usize,
    hide_obj_fn: usize,
    timer_off: usize,
    hide_timer_fn: usize,
    hide_extra_fn: usize,
    hide_select_button_fn: usize,
    stop_select_preview_fn: usize,
    view_mgr_slot: usize,
    view_mgr_get_obj_fn: usize,
    music_info_type_id_slot: usize,
    music_stage_type_id_slot: usize,
    hide_music_stage_fn: usize,
    music_chara_type_id_slot: usize,
    hide_music_chara_fn: usize,
    common_bg_type_id_slot: usize,
    set_common_bg_mode_fn: usize,
    preload_mgr_slot: usize,
    release_preview_fn: usize,
    play_mgr_slot: usize,
    track_index_off: usize,
    finalize_session_fn: usize,
    game_data_mgr_slot: usize,
    get_user_data_fn: usize,
    get_user_info_fn: usize,
    user_info_off: usize,
    is_guest_fn: usize,
    can_show_total_result_fn: usize,
    total_result_state: i32,
    game_over_state: i32,
}

static API: OnceLock<Api> = OnceLock::new();
static SYMBOLS: OnceLock<EndPlaySymbols> = OnceLock::new();

static PARENT_TARGET: AtomicUsize = AtomicUsize::new(0);
static PARENT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static MUSIC_PARENT_TARGET: AtomicUsize = AtomicUsize::new(0);
static MUSIC_PARENT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static S4_TARGET: AtomicUsize = AtomicUsize::new(0);
static S4_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static S5_TARGET: AtomicUsize = AtomicUsize::new(0);
static S5_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PLAY_HOOK_REGISTERED: AtomicBool = AtomicBool::new(false);

static HOTKEY: EdgeHotkey = EdgeHotkey::new();
static END_PLAY_REQUESTED: AtomicBool = AtomicBool::new(false);
static EXIT_SELECT_PENDING: AtomicBool = AtomicBool::new(false);

pub fn init(api: &Api, key: i32) -> Result<(), String> {
    let _ = API.set(*api);
    let sym = discover_symbols(api)?;
    let _ = SYMBOLS.set(sym);

    install_hook(
        api,
        sym.play_select_parent_update,
        hooked_parent_select_update as *const () as usize,
        &PARENT_TARGET,
        &PARENT_ORIGINAL,
        "Play::State_PlaySelect::update",
    )?;
    if let Err(err) = install_hook(
        api,
        sym.play_music_parent_update,
        hooked_parent_music_update as *const () as usize,
        &MUSIC_PARENT_TARGET,
        &MUSIC_PARENT_ORIGINAL,
        "Play::State_PlayMusic::update",
    ) {
        shutdown();
        return Err(err);
    }
    if let Err(err) = install_hook(
        api,
        sym.play_select_s4_update,
        hooked_select_s4_update as *const () as usize,
        &S4_TARGET,
        &S4_ORIGINAL,
        "PlaySelect::State4::update",
    ) {
        shutdown();
        return Err(err);
    }
    if let Err(err) = install_hook(
        api,
        sym.play_select_s5_update,
        hooked_select_s5_update as *const () as usize,
        &S5_TARGET,
        &S5_ORIGINAL,
        "PlaySelect::State5::update",
    ) {
        shutdown();
        return Err(err);
    }
    if let Err(err) = play_music_hook::register_before(api, on_play_music_update_before)
        .and_then(|_| play_music_hook::ensure_track_skip_symbols(api))
    {
        play_music_hook::unregister_before(on_play_music_update_before);
        shutdown();
        return Err(err);
    }
    PLAY_HOOK_REGISTERED.store(true, Ordering::Release);

    END_PLAY_REQUESTED.store(false, Ordering::Release);
    EXIT_SELECT_PENDING.store(false, Ordering::Release);
    HOTKEY.configure(key);

    api.log_info(&format!(
        "EndPlay enabled: TotalResult={}, GameOver={}, select_parent @ 0x{:08X}, music_parent @ 0x{:08X}, s4 @ 0x{:08X}, s5 @ 0x{:08X}, hide_btn @ 0x{:08X}, stop_preview @ 0x{:08X}",
        sym.total_result_state,
        sym.game_over_state,
        sym.play_select_parent_update,
        sym.play_music_parent_update,
        sym.play_select_s4_update,
        sym.play_select_s5_update,
        sym.hide_select_button_fn,
        sym.stop_select_preview_fn,
    ));
    Ok(())
}

pub fn shutdown() {
    HOTKEY.reset();
    END_PLAY_REQUESTED.store(false, Ordering::Release);
    EXIT_SELECT_PENDING.store(false, Ordering::Release);
    if PLAY_HOOK_REGISTERED.swap(false, Ordering::AcqRel) {
        play_music_hook::unregister_before(on_play_music_update_before);
    }
    if let Some(api) = API.get() {
        remove_hook(api, &S5_TARGET, &S5_ORIGINAL);
        remove_hook(api, &S4_TARGET, &S4_ORIGINAL);
        remove_hook(api, &MUSIC_PARENT_TARGET, &MUSIC_PARENT_ORIGINAL);
        remove_hook(api, &PARENT_TARGET, &PARENT_ORIGINAL);
    }
}

unsafe fn on_play_music_update_before(this: *mut u8) {
    let pending = this
        .add(PENDING_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();
    if pending >= 0 {
        HOTKEY.reset();
        return;
    }

    let frame_count = this.add(STATE_FRAME_OFFSET).cast::<u32>().read_unaligned();
    if frame_count == 0 {
        END_PLAY_REQUESTED.store(false, Ordering::Release);
        let _ = HOTKEY.poll();
        return;
    }

    if HOTKEY.poll() && play_music_hook::trigger_option_track_skip(this) {
        END_PLAY_REQUESTED.store(true, Ordering::Release);
        if let Some(api) = API.get() {
            api.log_info("EndPlay triggered during PlayMusic: option TrackSkip curtain");
        }
    }
}

unsafe extern "fastcall" fn hooked_select_s4_update(
    this: *mut u8,
    _edx: *mut c_void,
) -> *mut c_void {
    let original_addr = S4_ORIGINAL.load(Ordering::Acquire);
    if original_addr == 0 || this.is_null() {
        return std::ptr::null_mut();
    }

    if let Some(sym) = SYMBOLS.get() {
        let pending = this
            .add(PENDING_STATE_OFFSET)
            .cast::<i32>()
            .read_unaligned();
        if pending < 0 {
            let get_sub: GetI32ThiscallFn = std::mem::transmute(sym.get_sub_state_fn);
            let sub_state = get_sub(this.add(sym.s4_sub_sm_off).cast());

            if EXIT_SELECT_PENDING.load(Ordering::Acquire) {
                if sub_state == 0 {
                    EXIT_SELECT_PENDING.store(false, Ordering::Release);
                    perform_select_exit_cleanup(this, sym);
                    return std::ptr::null_mut();
                }
            } else {
                let frame_count = this.add(STATE_FRAME_OFFSET).cast::<u32>().read_unaligned();
                if frame_count == 0 {
                    END_PLAY_REQUESTED.store(false, Ordering::Release);
                    let _ = HOTKEY.poll();
                } else if sub_state == 0 && HOTKEY.poll() {
                    END_PLAY_REQUESTED.store(true, Ordering::Release);
                    perform_select_exit_cleanup(this, sym);
                    if let Some(api) = API.get() {
                        api.log_info("EndPlay triggered from PlaySelect");
                    }
                    return std::ptr::null_mut();
                }
            }
        }
    }

    let original: UpdateFn = std::mem::transmute(original_addr);
    original(this)
}

unsafe extern "fastcall" fn hooked_select_s5_update(
    this: *mut u8,
    _edx: *mut c_void,
) -> *mut c_void {
    let original_addr = S5_ORIGINAL.load(Ordering::Acquire);
    if original_addr == 0 || this.is_null() {
        return std::ptr::null_mut();
    }

    if let Some(sym) = SYMBOLS.get() {
        let pending = this
            .add(PENDING_STATE_OFFSET)
            .cast::<i32>()
            .read_unaligned();
        if pending < 0 {
            let get_sub: GetI32ThiscallFn = std::mem::transmute(sym.get_sub_state_fn);
            let sub_state = get_sub(this.add(sym.s5_sub_sm_off).cast());
            let frame_count = this.add(STATE_FRAME_OFFSET).cast::<u32>().read_unaligned();
            if frame_count == 0 {
                let _ = HOTKEY.poll();
            } else if sub_state == 0 && HOTKEY.poll() {
                // 先通过内置取消逻辑收起确认面板并退回 State4，下一帧立即执行完整选歌清理
                END_PLAY_REQUESTED.store(true, Ordering::Release);
                EXIT_SELECT_PENDING.store(true, Ordering::Release);
                let cancel_s5: U8ArgThiscallFn = std::mem::transmute(sym.play_select_s5_cancel);
                cancel_s5(this.cast(), 0);
                if let Some(api) = API.get() {
                    api.log_info("EndPlay triggered from PlaySelect confirm");
                }
                return std::ptr::null_mut();
            }
        }
    }

    let original: UpdateFn = std::mem::transmute(original_addr);
    original(this)
}

unsafe fn perform_select_exit_cleanup(this: *mut u8, sym: &EndPlaySymbols) {
    let music_obj = this
        .add(SELECT_MUSIC_OBJ_OFFSET)
        .cast::<*mut c_void>()
        .read_unaligned();
    if !music_obj.is_null() {
        let hide_music: VoidThiscallFn = std::mem::transmute(sym.hide_music_fn);
        hide_music(music_obj);
        hide_view_object(music_obj);
    }

    let select_obj = this
        .add(SELECT_OBJ_OFFSET)
        .cast::<*mut c_void>()
        .read_unaligned();
    if !select_obj.is_null() {
        for i in 0..sym.hide_sub_count {
            let hide_sub: VoidThiscallFn = std::mem::transmute(sym.hide_sub_fns[i]);
            hide_sub(select_obj);
        }
        let zero_mode: i32 = 0;
        let set_mode: SetModeThiscallFn = std::mem::transmute(sym.set_mode_fn);
        set_mode(select_obj, &zero_mode, -1);

        let hide_obj: U8ArgThiscallFn = std::mem::transmute(sym.hide_obj_fn);
        hide_obj(select_obj, 0);
    }

    let timer_obj = this
        .add(sym.timer_off)
        .cast::<*mut c_void>()
        .read_unaligned();
    if !timer_obj.is_null() {
        let hide_timer: U8ArgThiscallFn = std::mem::transmute(sym.hide_timer_fn);
        hide_timer(timer_obj, 0);
    }

    if !select_obj.is_null() {
        let hide_extra: U8ArgThiscallFn = std::mem::transmute(sym.hide_extra_fn);
        hide_extra(select_obj, 0);

        // 跳过 PlayMusic 直达结算时需主动收起滑条按钮 停止卸载试听并立即隐藏选歌主视图
        let hide_button: VoidThiscallFn = std::mem::transmute(sym.hide_select_button_fn);
        hide_button(select_obj);

        let stop_preview: VoidThiscallFn = std::mem::transmute(sym.stop_select_preview_fn);
        stop_preview(select_obj);

        hide_view_object(select_obj);
    }

    this.add(RUNNING_FLAG_OFFSET)
        .cast::<i32>()
        .write_unaligned(0);
}

unsafe fn hide_view_object(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let vtable = *(obj as *const *const usize);
    if vtable.is_null() {
        return;
    }
    let hide_addr = *(vtable.byte_add(VIEW_OBJ_HIDE_VTABLE_OFF));
    if hide_addr != 0 {
        let hide: VoidThiscallFn = std::mem::transmute(hide_addr);
        hide(obj);
    }
}

unsafe extern "fastcall" fn hooked_parent_select_update(
    this: *mut u8,
    _edx: *mut c_void,
) -> *mut c_void {
    let original_addr = PARENT_ORIGINAL.load(Ordering::Acquire);
    if original_addr == 0 || this.is_null() {
        return std::ptr::null_mut();
    }

    let child = this.add(CHILD_SM_OFFSET).cast::<*mut u8>().read_unaligned();
    let child_finished = child.is_null()
        || child
            .add(RUNNING_FLAG_OFFSET)
            .cast::<i32>()
            .read_unaligned()
            >= 0;

    if child_finished && END_PLAY_REQUESTED.swap(false, Ordering::AcqRel) {
        EXIT_SELECT_PENDING.store(false, Ordering::Release);
        if let Some(sym) = SYMBOLS.get() {
            let next_state = finalize_and_choose_end_state(sym, true);
            this.add(PENDING_STATE_OFFSET)
                .cast::<i32>()
                .write_unaligned(next_state);
            if let Some(api) = API.get() {
                api.log_info(&format!("EndPlay redirecting Play -> state {next_state}"));
            }
            return std::ptr::null_mut();
        }
    }

    let original: UpdateFn = std::mem::transmute(original_addr);
    original(this)
}

unsafe extern "fastcall" fn hooked_parent_music_update(
    this: *mut u8,
    _edx: *mut c_void,
) -> *mut c_void {
    let original_addr = MUSIC_PARENT_ORIGINAL.load(Ordering::Acquire);
    if original_addr == 0 || this.is_null() {
        return std::ptr::null_mut();
    }

    let child = this.add(CHILD_SM_OFFSET).cast::<*mut u8>().read_unaligned();
    let child_finished = child.is_null()
        || child
            .add(RUNNING_FLAG_OFFSET)
            .cast::<i32>()
            .read_unaligned()
            >= 0;

    let original: UpdateFn = std::mem::transmute(original_addr);
    let result = original(this);

    if child_finished && END_PLAY_REQUESTED.swap(false, Ordering::AcqRel) {
        if let Some(sym) = SYMBOLS.get() {
            cleanup_music_views_and_restore_bg(sym);
            let next_state = finalize_and_choose_end_state(sym, true);
            this.add(PENDING_STATE_OFFSET)
                .cast::<i32>()
                .write_unaligned(next_state);
            if let Some(api) = API.get() {
                api.log_info(&format!(
                    "EndPlay redirecting Play (after PlayMusic) -> state {next_state}"
                ));
            }
        }
    }

    result
}

unsafe fn cleanup_music_views_and_restore_bg(sym: &EndPlaySymbols) {
    let view_mgr = *(sym.view_mgr_slot as *const *mut c_void);
    if view_mgr.is_null() {
        return;
    }
    let get_obj: ViewManagerGetObjFn = std::mem::transmute(sym.view_mgr_get_obj_fn);

    let info_id = *(sym.music_info_type_id_slot as *const u32);
    let info_obj = get_obj(view_mgr, info_id);
    hide_view_object(info_obj);

    let stage_id = *(sym.music_stage_type_id_slot as *const u32);
    let stage_obj = get_obj(view_mgr, stage_id);
    if !stage_obj.is_null() {
        let hide_stage: VoidThiscallFn = std::mem::transmute(sym.hide_music_stage_fn);
        hide_stage(stage_obj);
    }

    let chara_id = *(sym.music_chara_type_id_slot as *const u32);
    let chara_obj = get_obj(view_mgr, chara_id);
    if !chara_obj.is_null() {
        let hide_chara: VoidThiscallFn = std::mem::transmute(sym.hide_music_chara_fn);
        hide_chara(chara_obj);
    }

    let bg_id = *(sym.common_bg_type_id_slot as *const u32);
    let bg_obj = get_obj(view_mgr, bg_id);
    if !bg_obj.is_null() {
        let set_bg_mode: I32ArgThiscallFn = std::mem::transmute(sym.set_common_bg_mode_fn);
        set_bg_mode(bg_obj, 0);
    }
}

unsafe fn finalize_and_choose_end_state(sym: &EndPlaySymbols, release_select_preview: bool) -> i32 {
    if release_select_preview {
        let preload_mgr = *(sym.preload_mgr_slot as *const *mut c_void);
        if !preload_mgr.is_null() {
            let release_preview: VoidThiscallFn = std::mem::transmute(sym.release_preview_fn);
            release_preview(preload_mgr);
        }
    }

    let play_mgr = *(sym.play_mgr_slot as *const *mut c_void);
    if play_mgr.is_null() {
        return sym.game_over_state;
    }

    let finalize_session: VoidThiscallFn = std::mem::transmute(sym.finalize_session_fn);
    finalize_session(play_mgr);

    // 尚未完成任何曲目时跳过 PlayTotalResult，直接走 PlayGameOver 释放登录态
    let impl_ptr = play_mgr.cast::<*mut u8>().add(1).read_unaligned();
    let played_tracks = if impl_ptr.is_null() {
        0u32
    } else {
        impl_ptr
            .add(sym.track_index_off)
            .cast::<u32>()
            .read_unaligned()
    };
    if played_tracks == 0 {
        return sym.game_over_state;
    }

    let is_guest = check_is_guest(sym);
    if is_guest {
        return sym.game_over_state;
    }

    let can_show_total: GetBoolThiscallFn = std::mem::transmute(sym.can_show_total_result_fn);
    if can_show_total(play_mgr) == 1 {
        sym.total_result_state
    } else {
        sym.game_over_state
    }
}

unsafe fn check_is_guest(sym: &EndPlaySymbols) -> bool {
    let game_data_mgr = *(sym.game_data_mgr_slot as *const *mut c_void);
    if game_data_mgr.is_null() {
        return true;
    }
    let get_user_data: GetPtrThiscallFn = std::mem::transmute(sym.get_user_data_fn);
    let user_data = get_user_data(game_data_mgr);
    if user_data.is_null() {
        return true;
    }
    let get_user_info: GetPtrThiscallFn = std::mem::transmute(sym.get_user_info_fn);
    let user_info = get_user_info(user_data.cast());
    if user_info.is_null() {
        return true;
    }
    let is_guest: GetBoolThiscallFn = std::mem::transmute(sym.is_guest_fn);
    is_guest(user_info.add(sym.user_info_off).cast()) != 0
}

fn discover_symbols(api: &Api) -> Result<EndPlaySymbols, String> {
    let (parent_addr, parent_spec) = PLAY_SELECT_PARENT_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "Play::State_PlaySelect::update signature was not found".to_owned())?;
    let music_parent_addr = PLAY_MUSIC_PARENT_PATTERNS
        .iter()
        .find_map(|pat| scan_pattern(api, pat))
        .ok_or_else(|| "Play::State_PlayMusic::update signature was not found".to_owned())?;

    let preload_mgr_slot = read_u32(api, parent_addr + parent_spec.preload_mgr_slot_off)
        .ok_or_else(|| "Failed to read preload manager slot".to_owned())?
        as usize;
    let release_preview_fn =
        resolve_rel32_call(api, parent_addr + parent_spec.release_preview_rel_off)
            .ok_or_else(|| "Failed to resolve preview release target".to_owned())?;
    let play_mgr_slot = read_u32(api, parent_addr + parent_spec.play_mgr_slot_off)
        .ok_or_else(|| "Failed to read PlayManager slot".to_owned())?
        as usize;

    let pmr_tail = scan_pattern(api, PLAY_MUSIC_RESULT_TAIL_PATTERN)
        .ok_or_else(|| "Play::State_PlayMusicResult::update signature was not found".to_owned())?;
    let is_all_tracks_finished = resolve_rel32_call(api, pmr_tail + 3)
        .ok_or_else(|| "Failed to resolve isAllTracksFinished".to_owned())?;
    let track_index_off = parse_track_index_offset(api, is_all_tracks_finished)?;
    let finalize_session_fn = resolve_rel32_call(api, pmr_tail + 14)
        .ok_or_else(|| "Failed to resolve finalizeSession".to_owned())?;
    let game_data_mgr_slot = read_u32(api, pmr_tail + 20)
        .ok_or_else(|| "Failed to read GameDataManager slot".to_owned())?
        as usize;
    let get_user_data_fn = resolve_rel32_call(api, pmr_tail + 25)
        .ok_or_else(|| "Failed to resolve getUserData".to_owned())?;
    let get_user_info_fn = resolve_rel32_call(api, pmr_tail + 32)
        .ok_or_else(|| "Failed to resolve getUserInfo".to_owned())?;
    let user_info_off = read_u8(api, pmr_tail + 38)
        .ok_or_else(|| "Failed to read user info offset".to_owned())?
        as usize;
    let is_guest_fn = resolve_rel32_call(api, pmr_tail + 40)
        .ok_or_else(|| "Failed to resolve isGuest".to_owned())?;
    let can_show_total_result_fn = resolve_rel32_call(api, pmr_tail + 51)
        .ok_or_else(|| "Failed to resolve canShowTotalResult".to_owned())?;
    let total_result_state = read_u32(api, pmr_tail + 63)
        .ok_or_else(|| "Failed to read TotalResult state index".to_owned())?
        as i32;
    let game_over_state = read_u32(api, pmr_tail + 73)
        .ok_or_else(|| "Failed to read GameOver state index".to_owned())?
        as i32;

    let s4_addr = scan_pattern(api, PLAY_SELECT_S4_PATTERN)
        .ok_or_else(|| "PlaySelect::State4::update signature was not found".to_owned())?;
    let s4_sub_sm_off = read_u32(api, s4_addr + S4_SUB_SM_OFF_DISP)
        .ok_or_else(|| "Failed to read State4 sub-state offset".to_owned())?
        as usize;
    let get_sub_state_fn = resolve_rel32_call(api, s4_addr + S4_GET_SUB_STATE_REL)
        .ok_or_else(|| "Failed to resolve sub-state getter".to_owned())?;

    let s5_addr = scan_pattern(api, PLAY_SELECT_S5_PATTERN)
        .ok_or_else(|| "PlaySelect::State5::update signature was not found".to_owned())?;
    let s5_sub_sm_off = read_u32(api, s5_addr + S5_SUB_SM_OFF_DISP)
        .ok_or_else(|| "Failed to read State5 sub-state offset".to_owned())?
        as usize;

    let s5_cancel_addr = scan_pattern(api, PLAY_SELECT_S5_CANCEL_PATTERN)
        .ok_or_else(|| "PlaySelect::State5 cancel helper was not found".to_owned())?;

    let (cleanup_addr, cleanup_spec) = SELECT_CLEANUP_SPECS
        .iter()
        .find_map(|spec| {
            let hit = pattern::scan_range(api, s4_addr, 0x2A0, spec.pattern);
            (hit != 0).then_some((hit, spec))
        })
        .ok_or_else(|| "PlaySelect exit cleanup block was not found".to_owned())?;

    let hide_music_fn = resolve_rel32_call(api, cleanup_addr + cleanup_spec.hide_music_rel)
        .ok_or_else(|| "Failed to resolve hideMusic".to_owned())?;
    let mut hide_sub_fns = [0usize; 4];
    for (idx, rel) in cleanup_spec.hide_sub_rels.iter().enumerate() {
        hide_sub_fns[idx] = resolve_rel32_call(api, cleanup_addr + *rel)
            .ok_or_else(|| "Failed to resolve hideSub".to_owned())?;
    }
    let set_mode_fn = resolve_rel32_call(api, cleanup_addr + cleanup_spec.set_mode_rel)
        .ok_or_else(|| "Failed to resolve setMode".to_owned())?;
    let hide_obj_fn = resolve_rel32_call(api, cleanup_addr + cleanup_spec.hide_obj_rel)
        .ok_or_else(|| "Failed to resolve hideObj".to_owned())?;
    let timer_off = read_u32(api, cleanup_addr + cleanup_spec.timer_off_disp)
        .ok_or_else(|| "Failed to read timer object offset".to_owned())?
        as usize;
    let hide_timer_fn = resolve_rel32_call(api, cleanup_addr + cleanup_spec.hide_timer_rel)
        .ok_or_else(|| "Failed to resolve hideTimer".to_owned())?;
    let hide_extra_fn = resolve_rel32_call(api, cleanup_addr + cleanup_spec.hide_extra_rel)
        .ok_or_else(|| "Failed to resolve hideExtra".to_owned())?;

    let (mv_addr, mv_spec) = MUSIC_VIEW_CLEANUP_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "PlayMusic view cleanup sequence was not found".to_owned())?;
    let view_mgr_slot = read_u32(api, mv_addr + mv_spec.view_mgr_slot_off)
        .ok_or_else(|| "Failed to read ViewManager slot".to_owned())?
        as usize;
    let music_info_type_id_slot = read_u32(api, mv_addr + mv_spec.info_type_id_slot_off)
        .ok_or_else(|| "Failed to read PlayMusicInfoObject type id slot".to_owned())?
        as usize;
    let view_mgr_get_obj_fn = resolve_rel32_call(api, mv_addr + mv_spec.get_obj_rel_off)
        .ok_or_else(|| "Failed to resolve ViewManager::getObject".to_owned())?;
    let music_stage_type_id_slot = read_u32(api, mv_addr + mv_spec.stage_type_id_slot_off)
        .ok_or_else(|| "Failed to read PlayMusic stage type id slot".to_owned())?
        as usize;
    let hide_music_stage_fn = resolve_rel32_call(api, mv_addr + mv_spec.hide_stage_rel_off)
        .ok_or_else(|| "Failed to resolve PlayMusic stage hide".to_owned())?;
    let music_chara_type_id_slot = read_u32(api, mv_addr + mv_spec.chara_type_id_slot_off)
        .ok_or_else(|| "Failed to read PlayMusic chara type id slot".to_owned())?
        as usize;
    let hide_music_chara_fn = resolve_rel32_call(api, mv_addr + mv_spec.hide_chara_rel_off)
        .ok_or_else(|| "Failed to resolve PlayMusic chara hide".to_owned())?;

    let bg_reset_addr = scan_pattern(api, COMMON_BG_RESET_PATTERN)
        .ok_or_else(|| "Play::State_PlayMusicResult::enter signature was not found".to_owned())?;
    let common_bg_type_id_slot = read_u32(api, bg_reset_addr + COMMON_BG_TYPE_ID_SLOT_OFF)
        .ok_or_else(|| "Failed to read CommonBgObject type id slot".to_owned())?
        as usize;
    let set_common_bg_mode_fn = resolve_rel32_call(api, bg_reset_addr + COMMON_BG_SET_MODE_REL_OFF)
        .ok_or_else(|| "Failed to resolve CommonBgObject::setMode".to_owned())?;

    let game = GameImage::read(api)?;
    let hide_select_button_fn = discover_hide_select_button_in_image(&game)?;
    let stop_select_preview_fn = discover_stop_select_preview_in_image(&game)?;

    Ok(EndPlaySymbols {
        play_select_parent_update: parent_addr,
        play_music_parent_update: music_parent_addr,
        play_select_s4_update: s4_addr,
        play_select_s5_update: s5_addr,
        play_select_s5_cancel: s5_cancel_addr,
        s4_sub_sm_off,
        s5_sub_sm_off,
        get_sub_state_fn,
        hide_music_fn,
        hide_sub_fns,
        hide_sub_count: cleanup_spec.hide_sub_rels.len(),
        set_mode_fn,
        hide_obj_fn,
        timer_off,
        hide_timer_fn,
        hide_extra_fn,
        hide_select_button_fn,
        stop_select_preview_fn,
        view_mgr_slot,
        view_mgr_get_obj_fn,
        music_info_type_id_slot,
        music_stage_type_id_slot,
        hide_music_stage_fn,
        music_chara_type_id_slot,
        hide_music_chara_fn,
        common_bg_type_id_slot,
        set_common_bg_mode_fn,
        preload_mgr_slot,
        release_preview_fn,
        play_mgr_slot,
        track_index_off,
        finalize_session_fn,
        game_data_mgr_slot,
        get_user_data_fn,
        get_user_info_fn,
        user_info_off,
        is_guest_fn,
        can_show_total_result_fn,
        total_result_state,
        game_over_state,
    })
}

fn discover_hide_select_button_in_image(game: &GameImage) -> Result<usize, String> {
    let states = game
        .discover_state_machine_states(PLAY_SELECT_STATE_RTTI)
        .ok_or_else(|| "PlaySelect state machine was not found".to_owned())?;

    let mut matched = Vec::new();
    for state in states {
        if state.update == 0 {
            continue;
        }
        let Some(body) = game.func_slice(state.update, 0x300) else {
            continue;
        };
        for target in iter_direct_targets(game, state.update, body, false) {
            if is_select_hide_button(game, target) && !matched.contains(&target) {
                matched.push(target);
            }
        }
    }

    if matched.len() != 1 {
        return Err(format!(
            "PlaySelectObject button hide identification matched {} candidates",
            matched.len()
        ));
    }
    Ok(matched[0])
}

fn is_select_hide_button(game: &GameImage, func_va: usize) -> bool {
    let Some(body) = game.func_slice(func_va, 0x20) else {
        return false;
    };
    // mov ecx, [ecx+8]; mov ecx, [ecx+8]; jmp ButtonObject::hide
    if body.len() < 11 || body[..7] != [0x8B, 0x49, 0x08, 0x8B, 0x49, 0x08, 0xE9] {
        return false;
    }
    let Some(btn_hide) = game.resolve_rel32_call_in(func_va, body, 7) else {
        return false;
    };
    let Some(btn_body) = game.func_slice(btn_hide, 0x30) else {
        return false;
    };
    if find_bytes(btn_body, &[0xFF, 0xD0]).is_none() {
        return false;
    }
    iter_direct_targets(game, btn_hide, btn_body, true)
        .into_iter()
        .any(|impl_hide| {
            game.func_slice(impl_hide, 0x60)
                .is_some_and(|b| find_bytes(b, &[0xF3, 0xAB]).is_some())
        })
}

fn discover_stop_select_preview_in_image(game: &GameImage) -> Result<usize, String> {
    let states = game
        .discover_state_machine_states(play_music_hook::PLAY_MUSIC_STATE_RTTI)
        .ok_or_else(|| "PlayMusic state machine was not found".to_owned())?;

    let mut matched = Vec::new();
    for state in states {
        if state.update == 0 {
            continue;
        }
        let Some(body) = game.func_slice(state.update, 0x160) else {
            continue;
        };
        for target in iter_direct_targets(game, state.update, body, false) {
            if is_select_stop_and_unload_preview(game, target) && !matched.contains(&target) {
                matched.push(target);
            }
        }
    }

    if matched.len() != 1 {
        return Err(format!(
            "PlaySelectObject preview stop/unload identification matched {} candidates",
            matched.len()
        ));
    }
    Ok(matched[0])
}

fn iter_direct_targets(
    game: &GameImage,
    func_va: usize,
    body: &[u8],
    include_jmp: bool,
) -> Vec<usize> {
    let mut targets = Vec::new();
    let mut i = 0usize;
    while i + 5 <= body.len() {
        if body[i] == 0xE8 || (include_jmp && body[i] == 0xE9) {
            if let Some(target) = game.resolve_rel32_call_in(func_va, body, i + 1) {
                targets.push(target);
            }
        }
        i += 1;
    }
    targets
}

fn is_music_preview_stop(game: &GameImage, func_va: usize) -> bool {
    let Some(body) = game.func_slice(func_va, 0xA0) else {
        return false;
    };
    // 试听双缓冲 BGM 槽位 0x2C/0x2D 与曲目 ID 重置值 -1
    find_bytes(body, &0x2Cu32.to_le_bytes()).is_some()
        && find_bytes(body, &0x2Du32.to_le_bytes()).is_some()
        && find_bytes(body, &u32::MAX.to_le_bytes()).is_some()
}

fn is_music_preview_stop_and_unload(game: &GameImage, func_va: usize, stop_fn: usize) -> bool {
    let Some(body) = game.func_slice(func_va, 0x60) else {
        return false;
    };
    // 试听 CueSheet 槽位 4/5
    if find_bytes(body, &4u32.to_le_bytes()).is_none()
        || find_bytes(body, &5u32.to_le_bytes()).is_none()
    {
        return false;
    }
    iter_direct_targets(game, func_va, body, true)
        .into_iter()
        .any(|t| t == stop_fn)
}

fn is_select_stop_and_unload_preview(game: &GameImage, func_va: usize) -> bool {
    let Some(body) = game.func_slice(func_va, 0x60) else {
        return false;
    };
    if body.len() < 20 {
        return false;
    }
    let targets = iter_direct_targets(game, func_va, body, true);
    let Some(stop_fn) = targets
        .iter()
        .copied()
        .find(|&t| is_music_preview_stop(game, t))
    else {
        return false;
    };
    targets
        .into_iter()
        .any(|t| is_music_preview_stop_and_unload(game, t, stop_fn))
}

fn parse_track_index_offset(api: &Api, raw_addr: usize) -> Result<usize, String> {
    let addr = follow_jmp_thunk(api, raw_addr);
    let mut bytes = [0u8; 24];
    if !api.mem_read(addr, &mut bytes) {
        return Err("Failed to read isAllTracksFinished".to_owned());
    }
    // 53 56 8B 71 04 ... E8 <4> 8B 4E <track_idx_off>
    if bytes[2] == 0x8B
        && bytes[3] == 0x71
        && bytes[4] == 0x04
        && bytes[15] == 0x8B
        && bytes[16] == 0x4E
    {
        return Ok(bytes[17] as usize);
    }
    Err("Unrecognized isAllTracksFinished body".to_owned())
}

fn install_hook(
    api: &Api,
    target: usize,
    detour: usize,
    target_slot: &AtomicUsize,
    original_slot: &AtomicUsize,
    name: &str,
) -> Result<(), String> {
    let Some(trampoline) = api.hook_create(target, detour) else {
        return Err(format!("{name} hook could not be created"));
    };
    original_slot.store(trampoline, Ordering::Release);
    target_slot.store(target, Ordering::Release);
    if !api.hook_enable(target) {
        api.hook_remove(target);
        target_slot.store(0, Ordering::Release);
        original_slot.store(0, Ordering::Release);
        return Err(format!("{name} hook could not be enabled"));
    }
    Ok(())
}

fn remove_hook(api: &Api, target_slot: &AtomicUsize, original_slot: &AtomicUsize) {
    let target = target_slot.swap(0, Ordering::AcqRel);
    if target != 0 {
        api.hook_disable(target);
        api.hook_remove(target);
    }
    original_slot.store(0, Ordering::Release);
}

fn follow_jmp_thunk(api: &Api, addr: usize) -> usize {
    let mut buf = [0u8; 5];
    if api.mem_read(addr, &mut buf) && buf[0] == 0xE9 {
        let rel = i32::from_le_bytes(buf[1..5].try_into().unwrap());
        if let Some(target) = addr
            .checked_add(5)
            .and_then(|n| n.checked_add_signed(rel as isize))
        {
            return target;
        }
    }
    addr
}

fn scan_pattern(api: &Api, pattern_str: &str) -> Option<usize> {
    let text = pattern::scan_range(api, api.text_base(), api.text_size(), pattern_str);
    if text != 0 {
        return Some(text);
    }
    let image = pattern::scan(api, pattern_str);
    (image != 0).then_some(image)
}

fn read_u8(api: &Api, addr: usize) -> Option<u8> {
    let mut byte = [0u8; 1];
    api.mem_read(addr, &mut byte).then_some(byte[0])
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
    fn end_play_patterns_align_with_extracted_offsets() {
        let pmr = parse_tokens(PLAY_MUSIC_RESULT_TAIL_PATTERN);
        assert_eq!(pmr[2], Some(0xE8));
        assert_eq!(pmr[13], Some(0xE8));
        assert_eq!(pmr[18], Some(0x8B));
        assert_eq!(pmr[19], Some(0x0D));
        assert_eq!(pmr[24], Some(0xE8));
        assert_eq!(pmr[31], Some(0xE8));
        assert_eq!(pmr[36], Some(0x8D));
        assert_eq!(pmr[37], Some(0x48));
        assert_eq!(pmr[39], Some(0xE8));
        assert_eq!(pmr[50], Some(0xE8));
        assert_eq!(pmr[60], Some(0xC7));
        assert_eq!(pmr[62], Some(0x14));
        assert_eq!(pmr[70], Some(0xC7));
        assert_eq!(pmr[72], Some(0x14));

        for spec in PLAY_SELECT_PARENT_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.preload_mgr_slot_off - 2], Some(0x8B));
            assert_eq!(bytes[spec.release_preview_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.play_mgr_slot_off - 2], Some(0x8B));
        }

        for pat in PLAY_MUSIC_PARENT_PATTERNS {
            assert!(!parse_tokens(pat).is_empty());
        }

        for spec in MUSIC_VIEW_CLEANUP_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.view_mgr_slot_off - 2], Some(0x8B));
            assert_eq!(bytes[spec.info_type_id_slot_off - 2], Some(0xFF));
            assert_eq!(bytes[spec.get_obj_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.stage_type_id_slot_off - 2], Some(0xFF));
            assert_eq!(bytes[spec.hide_stage_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.chara_type_id_slot_off - 2], Some(0xFF));
            assert_eq!(bytes[spec.hide_chara_rel_off - 1], Some(0xE8));
        }

        let bg = parse_tokens(COMMON_BG_RESET_PATTERN);
        assert_eq!(bg[COMMON_BG_TYPE_ID_SLOT_OFF - 2], Some(0xFF));
        assert_eq!(bg[COMMON_BG_SET_MODE_REL_OFF - 1], Some(0xE8));

        let s4 = parse_tokens(PLAY_SELECT_S4_PATTERN);
        assert_eq!(s4[S4_SUB_SM_OFF_DISP - 2], Some(0x8D));
        assert_eq!(s4[S4_SUB_SM_OFF_DISP - 1], Some(0x8F));
        assert_eq!(s4[S4_GET_SUB_STATE_REL - 1], Some(0xE8));

        let s5 = parse_tokens(PLAY_SELECT_S5_PATTERN);
        assert_eq!(s5[S5_SUB_SM_OFF_DISP - 2], Some(0x8D));
        assert_eq!(s5[S5_SUB_SM_OFF_DISP - 1], Some(0x8F));

        for spec in SELECT_CLEANUP_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.hide_music_rel - 1], Some(0xE8));
            for rel in spec.hide_sub_rels {
                assert_eq!(bytes[*rel - 1], Some(0xE8));
            }
            assert_eq!(bytes[spec.set_mode_rel - 1], Some(0xE8));
            assert_eq!(bytes[spec.hide_obj_rel - 1], Some(0xE8));
            assert_eq!(bytes[spec.timer_off_disp - 2], Some(0x8B));
            assert_eq!(bytes[spec.timer_off_disp - 1], Some(0x8F));
            assert_eq!(bytes[spec.hide_timer_rel - 1], Some(0xE8));
            assert_eq!(bytes[spec.hide_extra_rel - 1], Some(0xE8));
        }
    }

    #[test]
    fn discover_stop_select_preview_finds_unique_candidate_from_play_music_states() {
        const BASE: usize = 0x0040_0000;
        const TEXT_OFF: usize = 0x1000;
        const TEXT_SIZE: usize = 0x2000;
        const RDATA_OFF: usize = 0x3000;

        fn write_u32(buf: &mut [u8], off: usize, val: u32) {
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }

        fn write_rel(buf: &mut [u8], disp_off: usize, target_off: usize) {
            let rel = (target_off as isize - (disp_off + 4) as isize) as i32;
            buf[disp_off..disp_off + 4].copy_from_slice(&rel.to_le_bytes());
        }

        let mut image = vec![0xCCu8; 0x4000];
        let text_base = BASE + TEXT_OFF;

        let name = b".?AV?$StateMachineParam@VPlayMusic@projGame@@$0BF@@earth@@\0";
        let name_off = RDATA_OFF + 0x10;
        image[name_off..name_off + name.len()].copy_from_slice(name);
        let td_va = (BASE + name_off - 8) as u32;
        let col_off = RDATA_OFF + 0x80;
        write_u32(&mut image, col_off, 0);
        write_u32(&mut image, col_off + 4, 0);
        write_u32(&mut image, col_off + 8, 0);
        write_u32(&mut image, col_off + 12, td_va);
        let vt_off = RDATA_OFF + 0xA0;
        write_u32(&mut image, vt_off - 4, (BASE + col_off) as u32);
        write_u32(&mut image, vt_off, (text_base + 0x10) as u32);

        let ctor = TEXT_OFF + 0x100;
        let init = TEXT_OFF + 0x140;
        let s4_upd = TEXT_OFF + 0x200;
        let select_stop_unload = TEXT_OFF + 0x300;
        let preview_stop = TEXT_OFF + 0x400;
        let preview_unload = TEXT_OFF + 0x480;
        let stop_bgm = TEXT_OFF + 0x500;
        image[stop_bgm] = 0xC3;

        image[ctor] = 0xC7;
        image[ctor + 1] = 0x06;
        write_u32(&mut image, ctor + 2, (BASE + vt_off) as u32);
        image[ctor + 6] = 0xE8;
        write_rel(&mut image, ctor + 7, init);
        image[ctor + 11] = 0xC3;

        image[init..init + 2].copy_from_slice(&[0xC7, 0x41]);
        image[init + 2] = 4 + 4 * 12 + 4;
        write_u32(&mut image, init + 3, (BASE + s4_upd) as u32);
        image[init + 7] = 0xC3;

        image[s4_upd..s4_upd + 3].copy_from_slice(&[0x8B, 0x4E, 0x78]);
        image[s4_upd + 3] = 0xE8;
        write_rel(&mut image, s4_upd + 4, select_stop_unload);
        image[s4_upd + 8] = 0xC3;

        let mut p = select_stop_unload;
        image[p..p + 4].copy_from_slice(&[0x56, 0x8B, 0x71, 0x08]);
        p += 4;
        image[p] = 0xE8;
        write_rel(&mut image, p + 1, preview_stop);
        p += 5;
        image[p..p + 5].copy_from_slice(&[0x68, 0x00, 0x00, 0x00, 0x00]);
        p += 5;
        image[p] = 0xE8;
        write_rel(&mut image, p + 1, stop_bgm);
        p += 5;
        image[p] = 0xE9;
        write_rel(&mut image, p + 1, preview_unload);

        let mut p = preview_stop;
        image[p..p + 3].copy_from_slice(&[0xC7, 0x04, 0x24]);
        write_u32(&mut image, p + 3, 0x2C);
        p += 7;
        image[p..p + 3].copy_from_slice(&[0xC7, 0x04, 0x24]);
        write_u32(&mut image, p + 3, 0x2D);
        p += 7;
        image[p..p + 2].copy_from_slice(&[0xC7, 0x86]);
        write_u32(&mut image, p + 2, 0x94);
        write_u32(&mut image, p + 6, u32::MAX);
        p += 10;
        image[p] = 0xC3;

        let mut p = preview_unload;
        image[p] = 0xE8;
        write_rel(&mut image, p + 1, preview_stop);
        p += 5;
        image[p..p + 3].copy_from_slice(&[0xC7, 0x04, 0x24]);
        write_u32(&mut image, p + 3, 4);
        p += 7;
        image[p..p + 3].copy_from_slice(&[0xC7, 0x04, 0x24]);
        write_u32(&mut image, p + 3, 5);
        p += 7;
        image[p] = 0xC3;

        let game = GameImage::from_parts(image, BASE, text_base, TEXT_SIZE);
        assert_eq!(
            discover_stop_select_preview_in_image(&game).unwrap(),
            BASE + select_stop_unload
        );
    }

    #[test]
    fn discover_hide_select_button_finds_unique_candidate_from_play_select_states() {
        const BASE: usize = 0x0040_0000;
        const TEXT_OFF: usize = 0x1000;
        const TEXT_SIZE: usize = 0x2000;
        const RDATA_OFF: usize = 0x3000;

        fn write_u32(buf: &mut [u8], off: usize, val: u32) {
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }

        fn write_rel(buf: &mut [u8], disp_off: usize, target_off: usize) {
            let rel = (target_off as isize - (disp_off + 4) as isize) as i32;
            buf[disp_off..disp_off + 4].copy_from_slice(&rel.to_le_bytes());
        }

        let mut image = vec![0xCCu8; 0x4000];
        let text_base = BASE + TEXT_OFF;

        let name = b".?AV?$StateMachineParam@VPlaySelect@projGame@@$0O@@earth@@\0";
        let name_off = RDATA_OFF + 0x10;
        image[name_off..name_off + name.len()].copy_from_slice(name);
        let td_va = (BASE + name_off - 8) as u32;
        let col_off = RDATA_OFF + 0x80;
        write_u32(&mut image, col_off, 0);
        write_u32(&mut image, col_off + 4, 0);
        write_u32(&mut image, col_off + 8, 0);
        write_u32(&mut image, col_off + 12, td_va);
        let vt_off = RDATA_OFF + 0xA0;
        write_u32(&mut image, vt_off - 4, (BASE + col_off) as u32);
        write_u32(&mut image, vt_off, (text_base + 0x10) as u32);

        let ctor = TEXT_OFF + 0x100;
        let init = TEXT_OFF + 0x140;
        let s8_upd = TEXT_OFF + 0x200;
        let select_hide_btn = TEXT_OFF + 0x300;
        let btn_hide = TEXT_OFF + 0x380;
        let btn_impl_hide = TEXT_OFF + 0x400;

        image[ctor] = 0xC7;
        image[ctor + 1] = 0x06;
        write_u32(&mut image, ctor + 2, (BASE + vt_off) as u32);
        image[ctor + 6] = 0xE8;
        write_rel(&mut image, ctor + 7, init);
        image[ctor + 11] = 0xC3;

        image[init..init + 2].copy_from_slice(&[0xC7, 0x41]);
        image[init + 2] = 4 + 8 * 12 + 4;
        write_u32(&mut image, init + 3, (BASE + s8_upd) as u32);
        image[init + 7] = 0xC3;

        image[s8_upd..s8_upd + 3].copy_from_slice(&[0x8B, 0x4E, 0x68]);
        image[s8_upd + 3] = 0xE8;
        write_rel(&mut image, s8_upd + 4, select_hide_btn);
        image[s8_upd + 8] = 0xC3;

        image[select_hide_btn..select_hide_btn + 7]
            .copy_from_slice(&[0x8B, 0x49, 0x08, 0x8B, 0x49, 0x08, 0xE9]);
        write_rel(&mut image, select_hide_btn + 7, btn_hide);

        image[btn_hide..btn_hide + 7].copy_from_slice(&[0x56, 0x8B, 0xF1, 0xFF, 0xD0, 0x5E, 0xE9]);
        write_rel(&mut image, btn_hide + 7, btn_impl_hide);

        image[btn_impl_hide..btn_impl_hide + 3].copy_from_slice(&[0xF3, 0xAB, 0xC3]);

        let game = GameImage::from_parts(image, BASE, text_base, TEXT_SIZE);
        assert_eq!(
            discover_hide_select_button_in_image(&game).unwrap(),
            BASE + select_hide_btn
        );
    }
}
