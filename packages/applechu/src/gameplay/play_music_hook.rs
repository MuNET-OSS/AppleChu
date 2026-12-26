use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::util::api::Api;
use crate::util::pattern;

pub type PlayUpdateCallback = unsafe fn(*mut u8);

const PENDING_STATE_OFFSET: usize = 0x14;
// PlayMusic::State_Play::update 内 FPO 形态读取多人标记的指令偏移：
// 83 EC 54 53 55 56 57 6A 01 8B F9 E8 <4> E8 <4> 80 BF <disp32> 00
const PLAY_UPDATE_FPO_PARTY_OPCODE_OFF: usize = 21;

type UpdateFn = unsafe extern "thiscall" fn(*mut u8) -> *mut c_void;
type GetPlayDataFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut u8;
type IsTutorialFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;

// PlayMusic::State_Play::update 存在三种编译器形态，通过特征统一发现并共享挂钩
const PLAY_UPDATE_PATTERNS: &[&str] = &[
    "53 55 56 57 6A 01 8B F1 E8 ?? ?? ?? ?? 6A 00 8B CE E8 ?? ?? ?? ?? 8B 2D ?? ?? ?? ?? 8B CD",
    "53 56 57 6A 01 8B F1 E8 ?? ?? ?? ?? 6A 00 8B CE E8 ?? ?? ?? ?? 8B 1D ?? ?? ?? ?? 8B CB",
    "83 EC 54 53 55 56 57 6A 01 8B F9 E8 ?? ?? ?? ?? E8 ?? ?? ?? ?? 80 BF ?? ?? 00 00 00",
];

struct PlayFinishEnterSpec {
    pattern: &'static str,
    play_mgr_slot_off: usize,
    get_play_data_rel_off: usize,
    party_flag_disp_off: Option<usize>,
    is_track_skip_rel_off: usize,
}

const PLAY_FINISH_ENTER_SPECS: &[PlayFinishEnterSpec] = &[
    PlayFinishEnterSpec {
        pattern: concat!(
            "53 56 57 8B F9 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
            "8B 4F 6C 8B F0 6A 04 E8 ?? ?? ?? ?? ",
            "8A 9F ?? ?? ?? ?? 8B CE E8 ?? ?? ?? ?? 3C 01",
        ),
        play_mgr_slot_off: 7,
        get_play_data_rel_off: 12,
        party_flag_disp_off: Some(30),
        is_track_skip_rel_off: 37,
    },
    PlayFinishEnterSpec {
        pattern: concat!(
            "56 57 8B F9 8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? ",
            "8B 4F 6C 6A 04 8B F0 E8 ?? ?? ?? ?? ",
            "8B CE E8 ?? ?? ?? ?? 3C 01",
        ),
        play_mgr_slot_off: 6,
        get_play_data_rel_off: 11,
        party_flag_disp_off: None,
        is_track_skip_rel_off: 30,
    },
];

struct PlayFinishUpdateSpec {
    pattern: &'static str,
    is_tutorial_rel_off: usize,
}

const PLAY_FINISH_UPDATE_SPECS: &[PlayFinishUpdateSpec] = &[PlayFinishUpdateSpec {
    pattern: concat!(
        "51 57 6A 01 8B F9 E8 ?? ?? ?? ?? ",
        "8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 84 C0 74 16 ",
        "8B 4F 70 E8 ?? ?? ?? ?? 84 C0 75 3F",
    ),
    is_tutorial_rel_off: 18,
}];

#[derive(Clone, Copy, Debug)]
struct LifeLayout {
    life_off: usize,
    flag_offs: [usize; 3],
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
    let sym = discover_track_skip_symbols(api, play_update_addr)?;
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
    if life_active == 1 {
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

fn discover_track_skip_symbols(
    api: &Api,
    play_update_addr: usize,
) -> Result<TrackSkipSymbols, String> {
    let (enter_addr, enter_spec) = PLAY_FINISH_ENTER_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "PlayFinish::enter signature was not found".to_owned())?;
    let (update_addr, update_spec) = PLAY_FINISH_UPDATE_SPECS
        .iter()
        .find_map(|spec| scan_pattern(api, spec.pattern).map(|addr| (addr, spec)))
        .ok_or_else(|| "PlayFinish::update signature was not found".to_owned())?;

    let play_mgr_slot = read_u32(api, enter_addr + enter_spec.play_mgr_slot_off)
        .ok_or_else(|| "Failed to read PlayManager slot".to_owned())?
        as usize;
    let get_play_data_fn =
        resolve_rel32_call(api, enter_addr + enter_spec.get_play_data_rel_off)
            .ok_or_else(|| "Failed to resolve PlayManager::getPlayData".to_owned())?;
    let is_tutorial_fn = resolve_rel32_call(api, update_addr + update_spec.is_tutorial_rel_off)
        .ok_or_else(|| "Failed to resolve PlayManager::isTutorial".to_owned())?;
    let is_track_skip = resolve_rel32_call(api, enter_addr + enter_spec.is_track_skip_rel_off)
        .ok_or_else(|| "Failed to resolve PlayData::isTrackSkip".to_owned())?;

    let party_flag_off = if let Some(off) = enter_spec.party_flag_disp_off {
        read_u32(api, enter_addr + off)
            .ok_or_else(|| "Failed to read party flag offset".to_owned())? as usize
    } else if play_update_addr != 0 {
        read_fpo_party_flag_off(api, play_update_addr).unwrap_or(0)
    } else {
        0
    };

    let (gauge_off, track_skip_off, life) = parse_is_track_skip(api, is_track_skip)?;

    Ok(TrackSkipSymbols {
        play_mgr_slot,
        get_play_data_fn,
        is_tutorial_fn,
        party_flag_off,
        gauge_off,
        track_skip_off,
        life,
    })
}

fn read_fpo_party_flag_off(api: &Api, play_update_addr: usize) -> Option<usize> {
    let mut head = [0u8; 32];
    if !api.mem_read(play_update_addr, &mut head) {
        return None;
    }
    if head[PLAY_UPDATE_FPO_PARTY_OPCODE_OFF] == 0x80
        && head[PLAY_UPDATE_FPO_PARTY_OPCODE_OFF + 1] == 0xBF
    {
        let off = u32::from_le_bytes(
            head[PLAY_UPDATE_FPO_PARTY_OPCODE_OFF + 2..PLAY_UPDATE_FPO_PARTY_OPCODE_OFF + 6]
                .try_into()
                .ok()?,
        ) as usize;
        return Some(off);
    }
    None
}

fn parse_is_track_skip(api: &Api, raw_addr: usize) -> Result<(usize, usize, LifeLayout), String> {
    let addr = follow_jmp_thunk(api, raw_addr);
    let mut bytes = [0u8; 48];
    if !api.mem_read(addr, &mut bytes) {
        return Err("Failed to read PlayData::isTrackSkip body".to_owned());
    }

    // 两种分支形态：
    // 1) 8A 81 <f0:4> 0A 81 <f1:4> 0A 81 <f2:4> 3C 01 75 0B 81 C1 <life:4> E9 <rel:4> 81 C1 <gauge:4> E9 <rel:4>
    // 2) 80 B9 <f0:4> 01 75 0B 81 C1 <life:4> E9 <rel:4> 81 C1 <gauge:4> E9 <rel:4>
    let (flag_offs, flag_count, tail_off) = if bytes[0] == 0x8A
        && bytes[1] == 0x81
        && bytes[6] == 0x0A
        && bytes[7] == 0x81
        && bytes[12] == 0x0A
        && bytes[13] == 0x81
        && bytes[18] == 0x3C
        && bytes[19] == 0x01
        && bytes[20] == 0x75
        && bytes[21] == 0x0B
    {
        let f0 = u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize;
        let f1 = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let f2 = u32::from_le_bytes(bytes[14..18].try_into().unwrap()) as usize;
        ([f0, f1, f2], 3, 22)
    } else if bytes[0] == 0x80
        && bytes[1] == 0xB9
        && bytes[6] == 0x01
        && bytes[7] == 0x75
        && bytes[8] == 0x0B
    {
        let f0 = u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize;
        ([f0, 0, 0], 1, 9)
    } else {
        return Err("Unrecognized PlayData::isTrackSkip prologue".to_owned());
    };

    if bytes[tail_off] != 0x81
        || bytes[tail_off + 1] != 0xC1
        || bytes[tail_off + 6] != 0xE9
        || bytes[tail_off + 11] != 0x81
        || bytes[tail_off + 12] != 0xC1
        || bytes[tail_off + 17] != 0xE9
    {
        return Err("Unrecognized PlayData::isTrackSkip dispatch tail".to_owned());
    }

    let life_off =
        u32::from_le_bytes(bytes[tail_off + 2..tail_off + 6].try_into().unwrap()) as usize;
    let life_is_dead_addr =
        resolve_rel32_call(api, addr + tail_off + 7).ok_or("Failed to resolve Life::isDead")?;
    let gauge_off =
        u32::from_le_bytes(bytes[tail_off + 13..tail_off + 17].try_into().unwrap()) as usize;
    let gauge_is_skip_addr = resolve_rel32_call(api, addr + tail_off + 18)
        .ok_or("Failed to resolve Gauge::isTrackSkip")?;

    let track_skip_off = parse_gauge_is_track_skip(api, gauge_is_skip_addr)?;
    let (alt_mode_off, max_off, cur_off) = parse_life_is_dead(api, life_is_dead_addr)?;

    Ok((
        gauge_off,
        track_skip_off,
        LifeLayout {
            life_off,
            flag_offs,
            flag_count,
            alt_mode_off,
            max_off,
            cur_off,
        },
    ))
}

fn parse_gauge_is_track_skip(api: &Api, raw_addr: usize) -> Result<usize, String> {
    let addr = follow_jmp_thunk(api, raw_addr);
    let mut bytes = [0u8; 8];
    if !api.mem_read(addr, &mut bytes) {
        return Err("Failed to read Gauge::isTrackSkip".to_owned());
    }
    // 8A 81 <disp32> C3 -> mov al, [ecx + track_skip_off]; ret
    if bytes[0] == 0x8A && bytes[1] == 0x81 && bytes[6] == 0xC3 {
        let off = u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize;
        return Ok(off);
    }
    Err("Unrecognized Gauge::isTrackSkip body".to_owned())
}

fn parse_life_is_dead(api: &Api, raw_addr: usize) -> Result<(Option<usize>, usize, usize), String> {
    let addr = follow_jmp_thunk(api, raw_addr);
    let mut bytes = [0u8; 40];
    if !api.mem_read(addr, &mut bytes) {
        return Err("Failed to read Life::isDead".to_owned());
    }
    // 形态 1：32 C0 38 41 01 74 08 83 79 <alt> 00 0F 94 C0 C3 83 79 <max> 00 74 0F 83 79 <cur> 00
    if bytes[0] == 0x32
        && bytes[1] == 0xC0
        && bytes[2] == 0x38
        && bytes[3] == 0x41
        && bytes[4] == 0x01
        && bytes[5] == 0x74
        && bytes[6] == 0x08
        && bytes[7] == 0x83
        && bytes[8] == 0x79
        && bytes[15] == 0x83
        && bytes[16] == 0x79
        && bytes[21] == 0x83
        && bytes[22] == 0x79
    {
        return Ok((
            Some(bytes[9] as usize),
            bytes[17] as usize,
            bytes[23] as usize,
        ));
    }
    // 形态 2：32 C0 83 79 <max> 00 74 0F 83 79 <cur> 00
    if bytes[0] == 0x32
        && bytes[1] == 0xC0
        && bytes[2] == 0x83
        && bytes[3] == 0x79
        && bytes[6] == 0x74
        && bytes[8] == 0x83
        && bytes[9] == 0x79
    {
        return Ok((None, bytes[4] as usize, bytes[10] as usize));
    }
    Err("Unrecognized Life::isDead body".to_owned())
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

fn ensure_hook_installed(api: &Api) -> Result<usize, String> {
    let _ = API.set(*api);
    let existing = PLAY_TARGET.load(Ordering::Acquire);
    if existing != 0 {
        return Ok(existing);
    }

    let target = PLAY_UPDATE_PATTERNS
        .iter()
        .find_map(|pat| scan_pattern(api, pat))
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

fn read_u32(api: &Api, addr: usize) -> Option<u32> {
    let mut bytes = [0u8; 4];
    api.mem_read(addr, &mut bytes)
        .then(|| u32::from_le_bytes(bytes))
}

fn resolve_rel32_call(api: &Api, disp_addr: usize) -> Option<usize> {
    let rel = read_u32(api, disp_addr)? as i32;
    disp_addr.checked_add(4)?.checked_add_signed(rel as isize)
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
    fn play_music_hook_patterns_align_with_extracted_offsets() {
        for pat in PLAY_UPDATE_PATTERNS {
            assert!(!parse_tokens(pat).is_empty());
        }
        for spec in PLAY_FINISH_ENTER_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.play_mgr_slot_off - 2], Some(0x8B));
            assert_eq!(bytes[spec.get_play_data_rel_off - 1], Some(0xE8));
            assert_eq!(bytes[spec.is_track_skip_rel_off - 1], Some(0xE8));
            if let Some(off) = spec.party_flag_disp_off {
                assert_eq!(bytes[off - 2], Some(0x8A));
                assert_eq!(bytes[off - 1], Some(0x9F));
            }
        }
        for spec in PLAY_FINISH_UPDATE_SPECS {
            let bytes = parse_tokens(spec.pattern);
            assert_eq!(bytes[spec.is_tutorial_rel_off - 1], Some(0xE8));
        }
    }
}
