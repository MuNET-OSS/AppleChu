use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::gameplay::state_machine::{find_bytes, read_u32_le, GameImage};
use crate::util::api::Api;
use crate::util::pattern;

pub type PlayUpdateCallback = unsafe fn(*mut u8);

const PENDING_STATE_OFFSET: usize = 0x14;
// PlayMusic::State_Play::update 内 FPO 形态读取多人标记的指令偏移：
// 83 EC 54 53 55 56 57 6A 01 8B F9 E8 <4> E8 <4> 80 BF <disp32> 00
const PLAY_UPDATE_FPO_PARTY_OPCODE_OFF: usize = 21;
pub(crate) const PLAY_MUSIC_STATE_RTTI: &[u8] = b".?AV?$StateMachineParam@VPlayMusic@projGame@@";

type UpdateFn = unsafe extern "thiscall" fn(*mut u8) -> *mut c_void;
type GetPlayDataFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut u8;
type IsTutorialFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;

// RTTI 路径失效时的回退特征，覆盖已知三种编译形态
const PLAY_UPDATE_PATTERNS: &[&str] = &[
    "53 55 56 57 6A 01 8B F1 E8 ?? ?? ?? ?? 6A 00 8B CE E8 ?? ?? ?? ?? 8B 2D ?? ?? ?? ?? 8B CD",
    "53 56 57 6A 01 8B F1 E8 ?? ?? ?? ?? 6A 00 8B CE E8 ?? ?? ?? ?? 8B 1D ?? ?? ?? ?? 8B CB",
    "83 EC 54 53 55 56 57 6A 01 8B F9 E8 ?? ?? ?? ?? E8 ?? ?? ?? ?? 80 BF ?? ?? 00 00 00",
];

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlayFinishSymbols {
    #[allow(dead_code)]
    pub enter_addr: usize,
    pub update_addr: usize,
    pub play_mgr_slot: usize,
    pub get_play_data_fn: usize,
    pub is_tutorial_fn: usize,
    pub is_track_skip_fn: usize,
    pub party_flag_off: usize,
    pub bgm_handle_off: usize,
    pub is_bgm_playing_fn: usize,
    pub stop_bgm_fn: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LifeLayout {
    life_off: usize,
    flag_offs: [usize; 4],
    flag_count: usize,
    alt_mode_off: Option<usize>,
    max_off: usize,
    cur_off: usize,
}

#[derive(Clone, Copy, Debug)]
struct TrackSkipSymbols {
    play_mgr_slot: usize,
    get_play_data_fn: usize,
    is_tutorial_fn: usize,
    party_flag_off: usize,
    gauge_off: usize,
    track_skip_off: usize,
    life: LifeLayout,
}

static API: OnceLock<Api> = OnceLock::new();
static TRACK_SKIP_SYMBOLS: OnceLock<TrackSkipSymbols> = OnceLock::new();
static HOOK_LOCK: Mutex<()> = Mutex::new(());
static PLAY_TARGET: AtomicUsize = AtomicUsize::new(0);
static PLAY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static BEFORE_CBS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static AFTER_CB: AtomicUsize = AtomicUsize::new(0);

pub fn register_before(api: &Api, cb: PlayUpdateCallback) -> Result<usize, String> {
    let _guard = HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let target = ensure_hook_installed(api)?;
    let cb_addr = cb as usize;
    for slot in &BEFORE_CBS {
        if slot.load(Ordering::Acquire) == cb_addr {
            return Ok(target);
        }
    }
    for slot in &BEFORE_CBS {
        if slot.load(Ordering::Acquire) == 0 {
            slot.store(cb_addr, Ordering::Release);
            return Ok(target);
        }
    }
    Err("PlayMusic before-update listener slots full".to_owned())
}

pub fn register_after(api: &Api, cb: PlayUpdateCallback) -> Result<usize, String> {
    let _guard = HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let target = ensure_hook_installed(api)?;
    AFTER_CB.store(cb as usize, Ordering::Release);
    Ok(target)
}

pub fn unregister_before(cb: PlayUpdateCallback) {
    let _guard = HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cb_addr = cb as usize;
    for slot in &BEFORE_CBS {
        if slot.load(Ordering::Acquire) == cb_addr {
            slot.store(0, Ordering::Release);
        }
    }
    maybe_remove_hook();
}

pub fn unregister_after() {
    let _guard = HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    AFTER_CB.store(0, Ordering::Release);
    maybe_remove_hook();
}

pub fn ensure_track_skip_symbols(api: &Api) -> Result<(usize, usize), String> {
    if let Some(sym) = TRACK_SKIP_SYMBOLS.get() {
        return Ok((sym.gauge_off, sym.track_skip_off));
    }
    let play_update_addr = PLAY_TARGET.load(Ordering::Acquire);
    let game = GameImage::read(api)?;
    let play_finish = discover_play_finish_in_image(&game, play_update_addr)?;
    let (gauge_off, track_skip_off, life) =
        parse_is_track_skip_in_image(&game, play_finish.is_track_skip_fn)?;
    let sym = TrackSkipSymbols {
        play_mgr_slot: play_finish.play_mgr_slot,
        get_play_data_fn: play_finish.get_play_data_fn,
        is_tutorial_fn: play_finish.is_tutorial_fn,
        party_flag_off: play_finish.party_flag_off,
        gauge_off,
        track_skip_off,
        life,
    };
    let info = (sym.gauge_off, sym.track_skip_off);
    let _ = TRACK_SKIP_SYMBOLS.set(sym);
    Ok(info)
}

// 触发游戏内置选项 TrackSkip（拉窗帘强制结束），走完整 PlayFinish -> 结算收尾流程，不破坏 UI 生命周期
pub unsafe fn trigger_option_track_skip(this: *mut u8) -> bool {
    let Some(sym) = TRACK_SKIP_SYMBOLS.get() else {
        return false;
    };
    let pending = this
        .add(PENDING_STATE_OFFSET)
        .cast::<i32>()
        .read_unaligned();
    if pending >= 0 {
        return false;
    }

    // 联机对局不允许单方面跳关，避免同步卡死
    if sym.party_flag_off != 0 && this.add(sym.party_flag_off).read_unaligned() != 0 {
        return false;
    }

    let play_mgr = *(sym.play_mgr_slot as *const *mut c_void);
    if play_mgr.is_null() {
        return false;
    }
    let is_tutorial: IsTutorialFn = std::mem::transmute(sym.is_tutorial_fn);
    if is_tutorial(play_mgr) != 0 {
        return false;
    }

    let get_play_data: GetPlayDataFn = std::mem::transmute(sym.get_play_data_fn);
    let play_data = get_play_data(play_mgr);
    if play_data.is_null() {
        return false;
    }

    // Gauge 连续两字节：+0x2A8 为 trackSkip，+0x2A9 为选项强制结束标记（拉窗帘动画而非技能失败动画）
    let gauge_skip_ptr = play_data.add(sym.gauge_off + sym.track_skip_off);
    gauge_skip_ptr.write_unaligned(1u8);
    gauge_skip_ptr.add(1).write_unaligned(1u8);

    // Course 或限血技能下 isPlayEnd / isTrackSkip 改查 Life 对象归零，同步清零当前血量
    let mut life_active = 0u8;
    for i in 0..sym.life.flag_count {
        life_active |= play_data.add(sym.life.flag_offs[i]).read_unaligned();
    }
    if life_active != 0 {
        let life = play_data.add(sym.life.life_off);
        if let Some(alt_off) = sym.life.alt_mode_off {
            if life.add(1).read_unaligned() != 0 {
                life.add(alt_off).cast::<u32>().write_unaligned(0);
            } else if life.add(sym.life.max_off).cast::<u32>().read_unaligned() != 0 {
                life.add(sym.life.cur_off).cast::<u32>().write_unaligned(0);
            }
        } else if life.add(sym.life.max_off).cast::<u32>().read_unaligned() != 0 {
            life.add(sym.life.cur_off).cast::<u32>().write_unaligned(0);
        }
    }

    true
}

pub(crate) fn find_play_update_in_image(game: &GameImage) -> Option<usize> {
    let states = game.discover_state_machine_states(PLAY_MUSIC_STATE_RTTI)?;
    let mut matches = states.into_iter().filter_map(|state| {
        if state.update == 0 {
            return None;
        }
        let body = game.func_slice(state.update, 0x60)?;
        let is_standard = find_bytes(body, &[0x6A, 0x01, 0x8B, 0xF1, 0xE8]).is_some()
            && find_bytes(body, &[0x6A, 0x00, 0x8B, 0xCE, 0xE8]).is_some();
        let is_fpo = find_bytes(
            body,
            &[
                0x83, 0xEC, 0x54, 0x53, 0x55, 0x56, 0x57, 0x6A, 0x01, 0x8B, 0xF9, 0xE8,
            ],
        )
        .is_some();
        (is_standard || is_fpo).then_some(state.update)
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

pub(crate) fn discover_play_finish_in_image(
    game: &GameImage,
    play_update_addr: usize,
) -> Result<PlayFinishSymbols, String> {
    let states = game
        .discover_state_machine_states(PLAY_MUSIC_STATE_RTTI)
        .ok_or_else(|| "PlayMusic state machine was not found".to_owned())?;

    let mut matched = Vec::new();
    for state in states {
        if state.enter == 0 || state.update == 0 {
            continue;
        }
        let Some(ebody) = game.func_slice(state.enter, 0x160) else {
            continue;
        };
        if find_play_mgr_get_play_data(game, state.enter, ebody).is_some()
            && find_bytes(ebody, &[0x8B, 0x4F, 0x6C]).is_some()
            && find_bytes(ebody, &[0x6A, 0x04]).is_some()
            && find_is_track_skip_call(game, state.enter, ebody).is_some()
        {
            matched.push(state);
        }
    }
    if matched.len() != 1 {
        return Err(format!(
            "PlayFinish state identification matched {} candidates",
            matched.len()
        ));
    }

    let state = matched[0];
    let ebody = game
        .func_slice(state.enter, 0x160)
        .ok_or_else(|| "Failed to slice PlayFinish::enter".to_owned())?;
    let ubody = game
        .func_slice(state.update, 0x180)
        .ok_or_else(|| "Failed to slice PlayFinish::update".to_owned())?;

    let (play_mgr_slot, get_play_data_fn) =
        find_play_mgr_get_play_data(game, state.enter, ebody)
            .ok_or_else(|| "Failed to resolve PlayManager::getPlayData".to_owned())?;
    let (ts_pos, is_track_skip_fn) = find_is_track_skip_call(game, state.enter, ebody)
        .ok_or_else(|| "Failed to resolve PlayData::isTrackSkip".to_owned())?;

    let party_flag_off = find_bytes(&ebody[..ts_pos], &[0x8A, 0x9F])
        .and_then(|pos| read_u32_le(ebody, pos + 2))
        .map(|off| off as usize)
        .or_else(|| read_fpo_party_flag_off_in_image(game, play_update_addr))
        .unwrap_or(0);

    let stop_bgm_fn = find_stop_bgm_call(game, state.enter, ebody, ts_pos)
        .ok_or_else(|| "Failed to resolve stopBgm target".to_owned())?;
    let is_tutorial_fn = find_is_tutorial_call(game, state.update, ubody)
        .ok_or_else(|| "Failed to resolve PlayManager::isTutorial".to_owned())?;
    let (bgm_handle_off, is_bgm_playing_fn) = find_bgm_playing_call(game, state.update, ubody)
        .ok_or_else(|| "Failed to resolve isBgmPlaying target".to_owned())?;

    Ok(PlayFinishSymbols {
        enter_addr: state.enter,
        update_addr: state.update,
        play_mgr_slot,
        get_play_data_fn,
        is_tutorial_fn,
        is_track_skip_fn,
        party_flag_off,
        bgm_handle_off,
        is_bgm_playing_fn,
        stop_bgm_fn,
    })
}

fn find_play_mgr_get_play_data(
    game: &GameImage,
    func_va: usize,
    body: &[u8],
) -> Option<(usize, usize)> {
    let mut i = 0usize;
    while i + 11 <= body.len() {
        if body[i] == 0x8B && body[i + 1] == 0x0D && body[i + 6] == 0xE8 {
            if let (Some(slot), Some(target)) = (
                read_u32_le(body, i + 2),
                game.resolve_rel32_call_in(func_va, body, i + 7),
            ) {
                return Some((slot as usize, target));
            }
        }
        i += 1;
    }
    None
}

fn find_is_track_skip_call(
    game: &GameImage,
    func_va: usize,
    body: &[u8],
) -> Option<(usize, usize)> {
    let mut i = 0usize;
    while i + 9 <= body.len() {
        if body[i..i + 3] == [0x8B, 0xCE, 0xE8] && body[i + 7..i + 9] == [0x3C, 0x01] {
            if let Some(target) = game.resolve_rel32_call_in(func_va, body, i + 3) {
                return Some((i + 7, target));
            }
        }
        i += 1;
    }
    None
}

fn find_stop_bgm_call(game: &GameImage, func_va: usize, body: &[u8], from: usize) -> Option<usize> {
    // 优先匹配连续两次 push imm32; call stopBgm，避免被 2.55 在 cmp al, 1 后插入的分支干扰
    let mut i = from;
    while i + 20 <= body.len() {
        if body[i] == 0x68 && body[i + 5] == 0xE8 && body[i + 10] == 0x68 && body[i + 15] == 0xE8 {
            if let (Some(t1), Some(t2)) = (
                game.resolve_rel32_call_in(func_va, body, i + 6),
                game.resolve_rel32_call_in(func_va, body, i + 16),
            ) {
                if t1 == t2 {
                    return Some(t1);
                }
            }
        }
        i += 1;
    }
    let mut i = from;
    while i + 13 <= body.len() {
        if body[i] == 0x68 && body[i + 5] == 0xE8 && body[i + 10..i + 13] == [0x83, 0xC4, 0x04] {
            if let Some(t) = game.resolve_rel32_call_in(func_va, body, i + 6) {
                return Some(t);
            }
        }
        i += 1;
    }
    None
}

fn find_is_tutorial_call(game: &GameImage, func_va: usize, body: &[u8]) -> Option<usize> {
    // 2.55 在函数开头新增了一个 PlayManager 调用，因此必须锚定紧随其后的 [reg+0x70] 判定结构
    let mut i = 0usize;
    while i + 13 <= body.len() {
        if body[i] == 0xE8
            && body[i + 5] == 0x84
            && body[i + 6] == 0xC0
            && body[i + 7] == 0x74
            && body[i + 9] == 0x8B
            && body[i + 10] == 0x4F
            && body[i + 11] == 0x70
            && body[i + 12] == 0xE8
        {
            if let Some(target) = game.resolve_rel32_call_in(func_va, body, i + 1) {
                return Some(target);
            }
        }
        i += 1;
    }
    None
}

fn find_bgm_playing_call(game: &GameImage, func_va: usize, body: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0usize;
    while i + 6 <= body.len() {
        if body[i] == 0x8D && body[i + 1] == 0x87 {
            if let Some(off) = read_u32_le(body, i + 2) {
                let win_start = i + 6;
                let win_end = (i + 24 + 8).min(body.len());
                let mut k = win_start;
                while k + 8 <= win_end {
                    if body[k] == 0xE8 && body[k + 5..k + 8] == [0x83, 0xC4, 0x08] {
                        if let Some(target) = game.resolve_rel32_call_in(func_va, body, k + 1) {
                            return Some((off as usize, target));
                        }
                    }
                    k += 1;
                }
            }
        }
        i += 1;
    }
    None
}

fn read_fpo_party_flag_off_in_image(game: &GameImage, play_update_addr: usize) -> Option<usize> {
    if play_update_addr == 0 {
        return None;
    }
    let head = game.func_slice(play_update_addr, 32)?;
    if head.len() >= PLAY_UPDATE_FPO_PARTY_OPCODE_OFF + 6
        && head[PLAY_UPDATE_FPO_PARTY_OPCODE_OFF] == 0x80
        && head[PLAY_UPDATE_FPO_PARTY_OPCODE_OFF + 1] == 0xBF
    {
        return read_u32_le(head, PLAY_UPDATE_FPO_PARTY_OPCODE_OFF + 2).map(|off| off as usize);
    }
    None
}

#[cfg(test)]
pub(crate) fn parse_is_track_skip_for_test(
    game: &GameImage,
    raw_addr: usize,
) -> Result<(usize, usize, usize, Vec<usize>), String> {
    let (gauge_off, track_skip_off, life) = parse_is_track_skip_in_image(game, raw_addr)?;
    Ok((
        gauge_off,
        track_skip_off,
        life.life_off,
        life.flag_offs[..life.flag_count].to_vec(),
    ))
}

fn parse_is_track_skip_in_image(
    game: &GameImage,
    raw_addr: usize,
) -> Result<(usize, usize, LifeLayout), String> {
    let addr = game.resolve_thunk(raw_addr);
    let body = game
        .func_slice(addr, 0x80)
        .ok_or_else(|| "Failed to read PlayData::isTrackSkip body".to_owned())?;

    let mut flag_offs = [0usize; 4];
    let mut flag_count = 0usize;
    let mut dispatches = Vec::new();
    let mut i = 0usize;
    while i < body.len() {
        if i + 6 <= body.len() && (body[i..i + 2] == [0x8A, 0x81] || body[i..i + 2] == [0x0A, 0x81])
        {
            if let Some(off) = read_u32_le(body, i + 2) {
                if flag_count < flag_offs.len() {
                    flag_offs[flag_count] = off as usize;
                    flag_count += 1;
                }
            }
            i += 6;
        } else if i + 7 <= body.len() && body[i..i + 2] == [0x80, 0xB9] {
            if let Some(off) = read_u32_le(body, i + 2) {
                if flag_count < flag_offs.len() {
                    flag_offs[flag_count] = off as usize;
                    flag_count += 1;
                }
            }
            i += 7;
        } else if i + 11 <= body.len() && body[i..i + 2] == [0x81, 0xC1] && body[i + 6] == 0xE9 {
            if let (Some(obj_off), Some(target)) = (
                read_u32_le(body, i + 2),
                game.resolve_rel32_call_in(addr, body, i + 7),
            ) {
                dispatches.push((obj_off as usize, target));
            }
            i += 11;
        } else {
            i += 1;
        }
    }

    if flag_count == 0 {
        return Err("Unrecognized PlayData::isTrackSkip prologue".to_owned());
    }

    // 2.55 反转了 Life 与 Gauge 尾调用顺序，必须依据目标函数体内容自动归类
    let mut gauge = None;
    let mut life = None;
    for (obj_off, target) in dispatches {
        if let Ok(track_skip_off) = parse_gauge_is_track_skip_in_image(game, target) {
            gauge = Some((obj_off, track_skip_off));
        } else if let Ok((alt_mode_off, max_off, cur_off)) =
            parse_life_is_dead_in_image(game, target)
        {
            life = Some(LifeLayout {
                life_off: obj_off,
                flag_offs,
                flag_count,
                alt_mode_off,
                max_off,
                cur_off,
            });
        }
    }

    let (gauge_off, track_skip_off) =
        gauge.ok_or_else(|| "Failed to identify Gauge::isTrackSkip dispatch".to_owned())?;
    let life = life.ok_or_else(|| "Failed to identify Life::isDead dispatch".to_owned())?;
    Ok((gauge_off, track_skip_off, life))
}

fn parse_gauge_is_track_skip_in_image(game: &GameImage, raw_addr: usize) -> Result<usize, String> {
    let addr = game.resolve_thunk(raw_addr);
    let body = game
        .func_slice(addr, 0x10)
        .ok_or_else(|| "Failed to read Gauge::isTrackSkip".to_owned())?;
    // 8A 81 <disp32> C3 -> mov al, [ecx + track_skip_off]; ret
    if body.len() >= 7 && body[0] == 0x8A && body[1] == 0x81 && body[6] == 0xC3 {
        if let Some(off) = read_u32_le(body, 2) {
            return Ok(off as usize);
        }
    }
    Err("Unrecognized Gauge::isTrackSkip body".to_owned())
}

fn parse_life_is_dead_in_image(
    game: &GameImage,
    raw_addr: usize,
) -> Result<(Option<usize>, usize, usize), String> {
    let addr = game.resolve_thunk(raw_addr);
    let body = game
        .func_slice(addr, 0x30)
        .ok_or_else(|| "Failed to read Life::isDead".to_owned())?;
    // 形态 1：32 C0 38 41 01 74 08 83 79 <alt> 00 0F 94 C0 C3 83 79 <max> 00 74 0F 83 79 <cur> 00
    if body.len() >= 24
        && body[0] == 0x32
        && body[1] == 0xC0
        && body[2] == 0x38
        && body[3] == 0x41
        && body[4] == 0x01
        && body[5] == 0x74
        && body[6] == 0x08
        && body[7] == 0x83
        && body[8] == 0x79
        && body[15] == 0x83
        && body[16] == 0x79
        && body[21] == 0x83
        && body[22] == 0x79
    {
        return Ok((Some(body[9] as usize), body[17] as usize, body[23] as usize));
    }
    // 形态 2：32 C0 83 79 <max> 00 74 0F 83 79 <cur> 00
    if body.len() >= 11
        && body[0] == 0x32
        && body[1] == 0xC0
        && body[2] == 0x83
        && body[3] == 0x79
        && body[6] == 0x74
        && body[8] == 0x83
        && body[9] == 0x79
    {
        return Ok((None, body[4] as usize, body[10] as usize));
    }
    Err("Unrecognized Life::isDead body".to_owned())
}

fn ensure_hook_installed(api: &Api) -> Result<usize, String> {
    let _ = API.set(*api);
    let existing = PLAY_TARGET.load(Ordering::Acquire);
    if existing != 0 {
        return Ok(existing);
    }

    let target = GameImage::read(api)
        .ok()
        .and_then(|game| find_play_update_in_image(&game))
        .or_else(|| {
            PLAY_UPDATE_PATTERNS
                .iter()
                .find_map(|pat| scan_pattern(api, pat))
        })
        .ok_or_else(|| "PlayMusic update method was not found".to_owned())?;

    let Some(trampoline) = api.hook_create(target, hooked_play_update as *const () as usize) else {
        return Err("PlayMusic update hook could not be created".to_owned());
    };
    PLAY_ORIGINAL.store(trampoline, Ordering::Release);
    PLAY_TARGET.store(target, Ordering::Release);
    if !api.hook_enable(target) {
        api.hook_remove(target);
        PLAY_TARGET.store(0, Ordering::Release);
        PLAY_ORIGINAL.store(0, Ordering::Release);
        return Err("PlayMusic update hook could not be enabled".to_owned());
    }

    api.log_info(&format!(
        "PlayMusic shared update hook enabled @ 0x{target:08X}"
    ));
    Ok(target)
}

fn maybe_remove_hook() {
    let any_before = BEFORE_CBS
        .iter()
        .any(|slot| slot.load(Ordering::Acquire) != 0);
    if any_before || AFTER_CB.load(Ordering::Acquire) != 0 {
        return;
    }
    if let Some(api) = API.get() {
        let target = PLAY_TARGET.swap(0, Ordering::AcqRel);
        if target != 0 {
            api.hook_disable(target);
            api.hook_remove(target);
        }
    }
    PLAY_ORIGINAL.store(0, Ordering::Release);
}

fn scan_pattern(api: &Api, pattern_str: &str) -> Option<usize> {
    let text = pattern::scan_range(api, api.text_base(), api.text_size(), pattern_str);
    if text != 0 {
        return Some(text);
    }
    let image = pattern::scan(api, pattern_str);
    (image != 0).then_some(image)
}

unsafe extern "fastcall" fn hooked_play_update(this: *mut u8, _edx: *mut c_void) -> *mut c_void {
    let original_address = PLAY_ORIGINAL.load(Ordering::Acquire);
    if original_address == 0 || this.is_null() {
        return std::ptr::null_mut();
    }

    for slot in &BEFORE_CBS {
        let before_addr = slot.load(Ordering::Acquire);
        if before_addr != 0 {
            let before: PlayUpdateCallback = std::mem::transmute(before_addr);
            before(this);
        }
    }

    let original: UpdateFn = std::mem::transmute(original_address);
    let result = original(this);

    let after_addr = AFTER_CB.load(Ordering::Acquire);
    if after_addr != 0 {
        let after: PlayUpdateCallback = std::mem::transmute(after_addr);
        after(this);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn put_play_music_sm(image: &mut [u8], play_upd: usize, pf_enter: usize, pf_upd: usize) {
        let text_base = BASE + TEXT_OFF;
        let name = b".?AV?$StateMachineParam@VPlayMusic@projGame@@$0BF@@earth@@\0";
        let name_off = RDATA_OFF + 0x10;
        image[name_off..name_off + name.len()].copy_from_slice(name);
        let td_va = (BASE + name_off - 8) as u32;
        let col_off = RDATA_OFF + 0x80;
        write_u32(image, col_off, 0);
        write_u32(image, col_off + 4, 0);
        write_u32(image, col_off + 8, 0);
        write_u32(image, col_off + 12, td_va);
        let vt_off = RDATA_OFF + 0xA0;
        write_u32(image, vt_off - 4, (BASE + col_off) as u32);
        write_u32(image, vt_off, (text_base + 0x10) as u32);

        let ctor = TEXT_OFF + 0x100;
        let init = TEXT_OFF + 0x200;
        image[ctor] = 0xC7;
        image[ctor + 1] = 0x06;
        write_u32(image, ctor + 2, (BASE + vt_off) as u32);
        image[ctor + 6] = 0xE8;
        write_rel(image, ctor + 7, init);
        image[ctor + 11] = 0xC3;

        // 刻意使用非固定状态下标（state 15 与 state 19），验证不依赖硬编码枚举
        let mut p = init;
        image[p..p + 2].copy_from_slice(&[0xC7, 0x81]);
        write_u32(image, p + 2, 4 + 15 * 12 + 4);
        write_u32(image, p + 6, (BASE + play_upd) as u32);
        p += 10;
        image[p..p + 2].copy_from_slice(&[0xC7, 0x81]);
        write_u32(image, p + 2, 4 + 19 * 12);
        write_u32(image, p + 6, (BASE + pf_enter) as u32);
        p += 10;
        image[p..p + 2].copy_from_slice(&[0xC7, 0x81]);
        write_u32(image, p + 2, 4 + 19 * 12 + 4);
        write_u32(image, p + 6, (BASE + pf_upd) as u32);
        p += 10;
        image[p] = 0xC3;
    }

    #[test]
    fn parse_is_track_skip_supports_bitwise_single_flag_and_reversed_short_circuit() {
        let text_base = BASE + TEXT_OFF;
        let gauge_off = TEXT_OFF + 0x100;
        let life_off = TEXT_OFF + 0x140;
        let mut image = vec![0xCCu8; 0x3000];

        // Gauge::isTrackSkip: mov al, [ecx + 0x2A8]; ret
        image[gauge_off..gauge_off + 7]
            .copy_from_slice(&[0x8A, 0x81, 0xA8, 0x02, 0x00, 0x00, 0xC3]);
        // Life::isDead 形态 1
        image[life_off..life_off + 24].copy_from_slice(&[
            0x32, 0xC0, 0x38, 0x41, 0x01, 0x74, 0x08, 0x83, 0x79, 0x48, 0x00, 0x0F, 0x94, 0xC0,
            0xC3, 0x83, 0x79, 0x10, 0x00, 0x74, 0x0F, 0x83, 0x79, 0x14,
        ]);

        // 形态 A: 3-flag 位或 + life 在前
        let ts_a = TEXT_OFF + 0x200;
        let mut p = ts_a;
        image[p..p + 2].copy_from_slice(&[0x8A, 0x81]);
        write_u32(&mut image, p + 2, 0x876);
        p += 6;
        image[p..p + 2].copy_from_slice(&[0x0A, 0x81]);
        write_u32(&mut image, p + 2, 0x875);
        p += 6;
        image[p..p + 2].copy_from_slice(&[0x0A, 0x81]);
        write_u32(&mut image, p + 2, 0x874);
        p += 6;
        image[p..p + 4].copy_from_slice(&[0x3C, 0x01, 0x75, 0x0B]);
        p += 4;
        image[p..p + 2].copy_from_slice(&[0x81, 0xC1]);
        write_u32(&mut image, p + 2, 0x770);
        image[p + 6] = 0xE9;
        write_rel(&mut image, p + 7, life_off);
        p += 11;
        image[p..p + 2].copy_from_slice(&[0x81, 0xC1]);
        write_u32(&mut image, p + 2, 0x350);
        image[p + 6] = 0xE9;
        write_rel(&mut image, p + 7, gauge_off);

        // 形态 B: 2.55 短路 cmp + gauge 在前
        let ts_b = TEXT_OFF + 0x300;
        let mut p = ts_b;
        for f in [0x888u32, 0x889, 0x88A] {
            image[p..p + 2].copy_from_slice(&[0x80, 0xB9]);
            write_u32(&mut image, p + 2, f);
            image[p + 6] = 0x00;
            image[p + 7..p + 9].copy_from_slice(&[0x75, 0x0B]);
            p += 9;
        }
        image[p..p + 2].copy_from_slice(&[0x81, 0xC1]);
        write_u32(&mut image, p + 2, 0x350);
        image[p + 6] = 0xE9;
        write_rel(&mut image, p + 7, gauge_off);
        p += 11;
        image[p..p + 2].copy_from_slice(&[0x81, 0xC1]);
        write_u32(&mut image, p + 2, 0x770);
        image[p + 6] = 0xE9;
        write_rel(&mut image, p + 7, life_off);

        // 形态 C: 1-flag 旧版
        let ts_c = TEXT_OFF + 0x400;
        let mut p = ts_c;
        image[p..p + 2].copy_from_slice(&[0x80, 0xB9]);
        write_u32(&mut image, p + 2, 0x800);
        image[p + 6] = 0x01;
        image[p + 7..p + 9].copy_from_slice(&[0x75, 0x0B]);
        p += 9;
        image[p..p + 2].copy_from_slice(&[0x81, 0xC1]);
        write_u32(&mut image, p + 2, 0x720);
        image[p + 6] = 0xE9;
        write_rel(&mut image, p + 7, life_off);
        p += 11;
        image[p..p + 2].copy_from_slice(&[0x81, 0xC1]);
        write_u32(&mut image, p + 2, 0x340);
        image[p + 6] = 0xE9;
        write_rel(&mut image, p + 7, gauge_off);

        let game = GameImage::from_parts(image, BASE, text_base, TEXT_SIZE);
        let (ga, tsa, la) = parse_is_track_skip_in_image(&game, BASE + ts_a).unwrap();
        assert_eq!(
            (ga, tsa, la.flag_count, la.life_off),
            (0x350, 0x2A8, 3, 0x770)
        );
        assert_eq!(&la.flag_offs[..3], &[0x876, 0x875, 0x874]);

        let (gb, tsb, lb) = parse_is_track_skip_in_image(&game, BASE + ts_b).unwrap();
        assert_eq!(
            (gb, tsb, lb.flag_count, lb.life_off),
            (0x350, 0x2A8, 3, 0x770)
        );
        assert_eq!(&lb.flag_offs[..3], &[0x888, 0x889, 0x88A]);

        let (gc, tsc, lc) = parse_is_track_skip_in_image(&game, BASE + ts_c).unwrap();
        assert_eq!(
            (gc, tsc, lc.flag_count, lc.life_off),
            (0x340, 0x2A8, 1, 0x720)
        );
        assert_eq!(&lc.flag_offs[..1], &[0x800]);
    }

    #[test]
    fn discover_play_finish_handles_250_and_255_variants() {
        for (variant, party_off, bgm_off, extra_branch) in [
            ("250", 0x5F8usize, 0x54Cusize, false),
            ("255", 0x848usize, 0x564usize, true),
        ] {
            let mut image = vec![0xCCu8; 0x3800];
            let play_upd = TEXT_OFF + 0x500;
            let pf_enter = TEXT_OFF + 0x600;
            let pf_upd = TEXT_OFF + 0x800;
            let fn_get_data = TEXT_OFF + 0xA00;
            let fn_is_skip = TEXT_OFF + 0xA20;
            let fn_stop_bgm = TEXT_OFF + 0xA40;
            let fn_is_tut = TEXT_OFF + 0xA60;
            let fn_is_bgm = TEXT_OFF + 0xA80;
            let fn_new_255 = TEXT_OFF + 0xAA0;

            put_play_music_sm(&mut image, play_upd, pf_enter, pf_upd);
            image[play_upd..play_upd + 16].copy_from_slice(&[
                0x6A, 0x01, 0x8B, 0xF1, 0xE8, 0, 0, 0, 0, 0x6A, 0x00, 0x8B, 0xCE, 0xE8, 0, 0,
            ]);

            let mut p = pf_enter;
            image[p..p + 2].copy_from_slice(&[0x8B, 0x0D]);
            write_u32(&mut image, p + 2, 0x01D0_0000);
            image[p + 6] = 0xE8;
            write_rel(&mut image, p + 7, fn_get_data);
            p += 11;
            image[p..p + 5].copy_from_slice(&[0x8B, 0x4F, 0x6C, 0x6A, 0x04]);
            p += 5;
            image[p..p + 2].copy_from_slice(&[0x8A, 0x9F]);
            write_u32(&mut image, p + 2, party_off as u32);
            p += 6;
            image[p..p + 3].copy_from_slice(&[0x8B, 0xCE, 0xE8]);
            write_rel(&mut image, p + 3, fn_is_skip);
            image[p + 7..p + 9].copy_from_slice(&[0x3C, 0x01]);
            p += 9;
            if extra_branch {
                image[p..p + 10]
                    .copy_from_slice(&[0x75, 0x20, 0x3A, 0xD8, 0x75, 0x0F, 0x84, 0xC0, 0x74, 0x05]);
                p += 10;
            }
            image[p] = 0x68;
            write_u32(&mut image, p + 1, 0x01C0_0001);
            image[p + 5] = 0xE8;
            write_rel(&mut image, p + 6, fn_stop_bgm);
            image[p + 10] = 0x68;
            write_u32(&mut image, p + 11, 0x01C0_0002);
            image[p + 15] = 0xE8;
            write_rel(&mut image, p + 16, fn_stop_bgm);
            image[p + 20] = 0xC3;

            let mut u = pf_upd;
            if extra_branch {
                // 2.55 开头新增的分支调用不能被误认为 isTutorial
                image[u] = 0xE8;
                write_rel(&mut image, u + 1, fn_new_255);
                image[u + 5..u + 9].copy_from_slice(&[0x3C, 0x01, 0x75, 0x10]);
                u += 9;
            }
            image[u] = 0xE8;
            write_rel(&mut image, u + 1, fn_is_tut);
            image[u + 5..u + 13].copy_from_slice(&[0x84, 0xC0, 0x74, 0x16, 0x8B, 0x4F, 0x70, 0xE8]);
            // 填充 4 字节 call 位移，避免 func_slice 在 0xCC 处提前截断
            image[u + 13..u + 17].fill(0x00);
            u += 17;
            image[u..u + 2].copy_from_slice(&[0x8D, 0x87]);
            write_u32(&mut image, u + 2, bgm_off as u32);
            u += 6;
            if extra_branch {
                // 模拟 2.55 的 cmovne 插入
                image[u..u + 3].copy_from_slice(&[0x0F, 0x45, 0xD9]);
                u += 3;
            }
            image[u] = 0x50;
            image[u + 1] = 0xE8;
            write_rel(&mut image, u + 2, fn_is_bgm);
            image[u + 6..u + 9].copy_from_slice(&[0x83, 0xC4, 0x08]);

            let game = GameImage::from_parts(image, BASE, BASE + TEXT_OFF, TEXT_SIZE);
            assert_eq!(
                find_play_update_in_image(&game),
                Some(BASE + play_upd),
                "{variant}"
            );
            let sym = discover_play_finish_in_image(&game, BASE + play_upd).expect(variant);
            assert_eq!(sym.enter_addr, BASE + pf_enter, "{variant}");
            assert_eq!(sym.update_addr, BASE + pf_upd, "{variant}");
            assert_eq!(sym.play_mgr_slot, 0x01D0_0000, "{variant}");
            assert_eq!(sym.get_play_data_fn, BASE + fn_get_data, "{variant}");
            assert_eq!(sym.is_track_skip_fn, BASE + fn_is_skip, "{variant}");
            assert_eq!(sym.party_flag_off, party_off, "{variant}");
            assert_eq!(sym.stop_bgm_fn, BASE + fn_stop_bgm, "{variant}");
            assert_eq!(sym.is_tutorial_fn, BASE + fn_is_tut, "{variant}");
            assert_eq!(sym.bgm_handle_off, bgm_off, "{variant}");
            assert_eq!(sym.is_bgm_playing_fn, BASE + fn_is_bgm, "{variant}");
        }
    }
}
