//! 打一首存一首（实验性）：单曲结算写入内存后经原生网络通道增量上报 `UpsertUserAllApi`。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::autoplay;
use crate::d3d9::osd::{self, SaveStatus};
use crate::gameplay::upsert_symbols::{self, UpsertSymbols};
use crate::util::api::Api;

const MAX_PENDING_WAIT_FRAMES: u32 = 600;
const INFLIGHT_WARN_MS: u64 = 25_000;

type SerializeFn = unsafe extern "thiscall" fn(
    *mut c_void,
    *mut c_void,
    u32,
    u32,
    *const c_void,
    *const c_void,
) -> *mut c_void;
type ClientUpdateFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;
type UccUpdateFn = unsafe extern "thiscall" fn(*mut c_void);
type GlobalRequestUpsertFn = unsafe extern "C" fn(*const c_void, *const c_void) -> u8;
type GlobalPollUpsertFn = unsafe extern "C" fn(*mut i32) -> i32;
type IsClientOnlineFn = unsafe extern "C" fn() -> u8;
type IsValidUidFn = unsafe extern "C" fn(u32, u32) -> u8;
type BuildUpsertDataFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void) -> *mut c_void;
type DtorUpsertDataFn = unsafe extern "thiscall" fn(*mut c_void);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    InFlight {
        sent_playlogs: usize,
        sent_nb_logs: usize,
        start_tick: u64,
        warned_slow: bool,
    },
}

struct SaveState {
    session_uid: u64,
    uploaded_playlogs: usize,
    uploaded_nb_logs: usize,
    pending_trigger: bool,
    pending_wait_frames: u32,
    in_mid_session_serialize: bool,
    last_serialize_counts: Option<(usize, usize, bool)>,
    phase: Phase,
    gameover_in_flight: bool,
}

impl SaveState {
    const fn new() -> Self {
        Self {
            session_uid: 0,
            uploaded_playlogs: 0,
            uploaded_nb_logs: 0,
            pending_trigger: false,
            pending_wait_frames: 0,
            in_mid_session_serialize: false,
            last_serialize_counts: None,
            phase: Phase::Idle,
            gameover_in_flight: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TrimResult {
    sent_playlogs: usize,
    sent_nb_logs: usize,
    reset_watermarks: bool,
}

static API: OnceLock<Api> = OnceLock::new();
static SYMBOLS: OnceLock<UpsertSymbols> = OnceLock::new();
static STATE: Mutex<SaveState> = Mutex::new(SaveState::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);

static SERIALIZE_TARGET: AtomicUsize = AtomicUsize::new(0);
static SERIALIZE_ORIG: AtomicUsize = AtomicUsize::new(0);
static CLIENT_UPDATE_TARGET: AtomicUsize = AtomicUsize::new(0);
static CLIENT_UPDATE_ORIG: AtomicUsize = AtomicUsize::new(0);
static UCC_UPDATE_TARGET: AtomicUsize = AtomicUsize::new(0);
static UCC_UPDATE_ORIG: AtomicUsize = AtomicUsize::new(0);
static RESULT_SETTLE_SUBSCRIBED: AtomicBool = AtomicBool::new(false);

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

pub fn init(api: &Api) -> Result<(), String> {
    let _ = API.set(*api);
    let syms = upsert_symbols::get_or_discover(api)?;
    let _ = SYMBOLS.set(syms);

    if let Err(err) = install_all_hooks(api, syms) {
        shutdown();
        return Err(err);
    }

    ACTIVE.store(true, Ordering::Release);
    api.log_info(&format!(
        concat!(
            "ImmediateSave enabled: serialize=0x{:08X}, client_update=0x{:08X}, ",
            "ucc_update=0x{:08X}, result_settle=0x{:08X}, req=0x{:08X}, poll=0x{:08X}, ",
            "sys=0x{:08X}, udm=0x{:08X}, buf=0x{:X}"
        ),
        syms.upsert_serialize,
        syms.client_update,
        syms.ucc_update,
        syms.result_settle_enter,
        syms.global_request_upsert,
        syms.global_poll_upsert,
        syms.g_system_ptr,
        syms.g_udm_ptr,
        syms.upsert_buf_size,
    ));
    Ok(())
}

pub fn shutdown() {
    ACTIVE.store(false, Ordering::Release);
    if let Some(api) = API.get() {
        if RESULT_SETTLE_SUBSCRIBED.swap(false, Ordering::AcqRel) {
            upsert_symbols::release_result_settle_hook(api);
        }
        remove_hook(api, &UCC_UPDATE_TARGET, &UCC_UPDATE_ORIG);
        remove_hook(api, &CLIENT_UPDATE_TARGET, &CLIENT_UPDATE_ORIG);
        remove_hook(api, &SERIALIZE_TARGET, &SERIALIZE_ORIG);
    }
    if let Ok(mut state) = STATE.lock() {
        *state = SaveState::new();
    }
    osd::set_save_status(SaveStatus::Idle);
}

fn install_all_hooks(api: &Api, syms: UpsertSymbols) -> Result<(), String> {
    install_hook(
        api,
        syms.upsert_serialize,
        hooked_serialize as *const () as usize,
        &SERIALIZE_TARGET,
        &SERIALIZE_ORIG,
        "UpsertUserAll::serialize",
    )?;
    install_hook(
        api,
        syms.client_update,
        hooked_client_update as *const () as usize,
        &CLIENT_UPDATE_TARGET,
        &CLIENT_UPDATE_ORIG,
        "Client::update",
    )?;
    install_hook(
        api,
        syms.ucc_update,
        hooked_ucc_update as *const () as usize,
        &UCC_UPDATE_TARGET,
        &UCC_UPDATE_ORIG,
        "UserClientCtrl::updateUpsertUserAll",
    )?;
    upsert_symbols::acquire_result_settle_hook(api, syms)?;
    RESULT_SETTLE_SUBSCRIBED.store(true, Ordering::Release);
    Ok(())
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
        api.hook_remove(target);
        target_slot.store(0, Ordering::Release);
        orig_slot.store(0, Ordering::Release);
        return Err(format!("{name} hook could not be enabled @ 0x{target:08X}"));
    }
    Ok(())
}

fn remove_hook(api: &Api, target_slot: &AtomicUsize, orig_slot: &AtomicUsize) {
    let target = target_slot.swap(0, Ordering::AcqRel);
    if target != 0 {
        api.hook_disable(target);
        api.hook_remove(target);
    }
    orig_slot.store(0, Ordering::Release);
}

unsafe fn read_system_state(syms: UpsertSymbols) -> Option<u32> {
    let sys_ptr = *(syms.g_system_ptr as *const *const u8);
    if sys_ptr.is_null() {
        return None;
    }
    Some(*(sys_ptr.add(0x10) as *const u32))
}

unsafe fn read_msvc_string_slice<'a>(s: *const c_void) -> Option<(&'a mut [u8], *mut u32)> {
    if s.is_null() {
        return None;
    }
    let base = s as *mut u8;
    let size = *(base.add(0x10) as *const u32) as usize;
    let cap = *(base.add(0x14) as *const u32) as usize;
    if size == 0 || size > cap {
        return None;
    }
    let data_ptr = if cap < 16 {
        base
    } else {
        *(base as *const *mut u8)
    };
    if data_ptr.is_null() {
        return None;
    }
    Some((
        std::slice::from_raw_parts_mut(data_ptr, size),
        base.add(0x10) as *mut u32,
    ))
}

pub(crate) fn on_after_result_settle() {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }

    if autoplay::is_enabled() || autoplay::was_used() {
        log_info("ImmediateSave: skipped because autoplay was used");
        return;
    }

    if let Ok(mut state) = STATE.lock() {
        state.pending_trigger = true;
        state.pending_wait_frames = 0;
        // 进入单曲结算代表上一局 GameOver 保存必定已结束，避免残留标记永久阻断后续保存
        state.gameover_in_flight = false;
    }
}

unsafe extern "fastcall" fn hooked_client_update(this: *mut c_void, _edx: *mut c_void) -> u8 {
    let orig_addr = CLIENT_UPDATE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return 0;
    }
    let orig: ClientUpdateFn = std::mem::transmute(orig_addr);
    let ret = orig(this);

    let Some(syms) = SYMBOLS.get().copied() else {
        return ret;
    };

    // 先检查是否处于 in-flight 状态，避免持锁调用游戏函数造成重入死锁
    let inflight = match STATE.lock() {
        Ok(state) => match state.phase {
            Phase::InFlight {
                sent_playlogs,
                sent_nb_logs,
                start_tick,
                warned_slow,
            } => Some((sent_playlogs, sent_nb_logs, start_tick, warned_slow)),
            Phase::Idle => None,
        },
        Err(_) => return ret,
    };

    if let Some((sent_playlogs, sent_nb_logs, start_tick, warned_slow)) = inflight {
        poll_inflight(syms, sent_playlogs, sent_nb_logs, start_tick, warned_slow);
        return ret;
    }

    let should_try = match STATE.lock() {
        Ok(state) => {
            state.phase == Phase::Idle && state.pending_trigger && !state.gameover_in_flight
        }
        Err(_) => return ret,
    };
    if !should_try {
        return ret;
    }

    if autoplay::is_enabled() || autoplay::was_used() {
        if let Ok(mut state) = STATE.lock() {
            state.pending_trigger = false;
        }
        log_info("ImmediateSave: cancelled pending save because autoplay was used");
        return ret;
    }

    let sys_state = read_system_state(syms);
    if sys_state != Some(0) {
        if let Ok(mut state) = STATE.lock() {
            state.pending_wait_frames = state.pending_wait_frames.saturating_add(1);
            if state.pending_wait_frames > MAX_PENDING_WAIT_FRAMES {
                state.pending_trigger = false;
                log_warn("ImmediateSave: timed out waiting for projClient::System idle state");
                osd::set_save_status(SaveStatus::Failed);
            }
        }
        return ret;
    }

    try_dispatch_mid_session_save(syms);
    ret
}

unsafe fn poll_inflight(
    syms: UpsertSymbols,
    sent_playlogs: usize,
    sent_nb_logs: usize,
    start_tick: u64,
    warned_slow: bool,
) {
    let poll_fn: GlobalPollUpsertFn = std::mem::transmute(syms.global_poll_upsert);
    let mut ret_code = 0i32;
    let status = poll_fn(&mut ret_code);
    match status {
        2 => {
            let elapsed = GetTickCount64().saturating_sub(start_tick);
            if !warned_slow && elapsed >= INFLIGHT_WARN_MS {
                log_warn("ImmediateSave: UpsertUserAllApi still pending after 25s");
                if let Ok(mut state) = STATE.lock() {
                    if let Phase::InFlight {
                        warned_slow: ref mut flag,
                        ..
                    } = state.phase
                    {
                        *flag = true;
                    }
                }
            }
        }
        1 => {
            if ret_code == 1 {
                if let Ok(mut state) = STATE.lock() {
                    state.uploaded_playlogs = state.uploaded_playlogs.saturating_add(sent_playlogs);
                    state.uploaded_nb_logs = state.uploaded_nb_logs.saturating_add(sent_nb_logs);
                    state.phase = Phase::Idle;
                    log_info(&format!(
                        "ImmediateSave: saved (sent_playlogs={sent_playlogs}, sent_nb={sent_nb_logs}, watermark={}/{})",
                        state.uploaded_playlogs, state.uploaded_nb_logs
                    ));
                }
                osd::set_save_status(SaveStatus::Saved);
            } else {
                if let Ok(mut state) = STATE.lock() {
                    state.phase = Phase::Idle;
                }
                log_warn(&format!(
                    "ImmediateSave: server returned returnCode={ret_code}, keeping watermark"
                ));
                osd::set_save_status(SaveStatus::Failed);
            }
        }
        other => {
            if let Ok(mut state) = STATE.lock() {
                state.phase = Phase::Idle;
            }
            log_warn(&format!(
                "ImmediateSave: request failed (poll={other}), keeping watermark"
            ));
            osd::set_save_status(SaveStatus::Failed);
        }
    }
}

unsafe fn try_dispatch_mid_session_save(syms: UpsertSymbols) {
    let is_online: IsClientOnlineFn = std::mem::transmute(syms.is_client_online);
    if is_online() != 1 {
        clear_pending_trigger();
        return;
    }
    let udm = *(syms.g_udm_ptr as *const *const u8);
    if udm.is_null() {
        clear_pending_trigger();
        return;
    }
    let udm_impl = *(udm.add(4) as *const *mut u8);
    if udm_impl.is_null() {
        clear_pending_trigger();
        return;
    }
    let ucc = udm_impl.add(syms.ucc_off);
    if *ucc.add(0x10) != 1 {
        clear_pending_trigger();
        return;
    }
    let uid_lo = *(ucc.add(8) as *const u32);
    let uid_hi = *(ucc.add(0xC) as *const u32);
    let is_valid_1: IsValidUidFn = std::mem::transmute(syms.is_valid_uid_1);
    let is_valid_2: IsValidUidFn = std::mem::transmute(syms.is_valid_uid_2);
    if is_valid_1(uid_lo, uid_hi) != 1 && is_valid_2(uid_lo, uid_hi) != 1 {
        clear_pending_trigger();
        return;
    }
    let uid = ((uid_hi as u64) << 32) | (uid_lo as u64);

    if let Ok(mut state) = STATE.lock() {
        if state.session_uid != uid {
            state.uploaded_playlogs = 0;
            state.uploaded_nb_logs = 0;
            state.session_uid = uid;
        }
        state.pending_trigger = false;
        state.in_mid_session_serialize = true;
        state.last_serialize_counts = None;
    }

    // 用 Vec<u64> 保证 8 字节对齐，并清零模拟原函数栈上构造缓冲
    let words = syms.upsert_buf_size.div_ceil(8);
    let mut buf = vec![0u64; words];
    let buf_ptr = buf.as_mut_ptr() as *mut c_void;

    let build_fn: BuildUpsertDataFn = std::mem::transmute(syms.build_upsert_data);
    build_fn(udm_impl.add(syms.user_data_off) as *mut c_void, buf_ptr);

    let req_fn: GlobalRequestUpsertFn = std::mem::transmute(syms.global_request_upsert);
    let ok = req_fn(buf_ptr, ucc.add(syms.auth_key_off) as *const c_void) != 0;

    // 无论请求是否入队成功，都必须立即析构临时 UpsertUserAllData 释放 C++ 容器堆内存
    let dtor_fn: DtorUpsertDataFn = std::mem::transmute(syms.dtor_upsert_data);
    dtor_fn(buf_ptr);

    let counts = match STATE.lock() {
        Ok(mut state) => {
            state.in_mid_session_serialize = false;
            let c = state.last_serialize_counts.take().unwrap_or((0, 0, false));
            if ok {
                if c.2 {
                    state.uploaded_playlogs = 0;
                    state.uploaded_nb_logs = 0;
                }
                state.phase = Phase::InFlight {
                    sent_playlogs: c.0,
                    sent_nb_logs: c.1,
                    start_tick: GetTickCount64(),
                    warned_slow: false,
                };
            }
            c
        }
        Err(_) => return,
    };

    if ok {
        osd::set_save_status(SaveStatus::Saving);
        log_info(&format!(
            "ImmediateSave: dispatched UpsertUserAllApi (uid={uid}, sent_playlogs={}, sent_nb={})",
            counts.0, counts.1
        ));
    } else {
        osd::set_save_status(SaveStatus::Failed);
        log_warn("ImmediateSave: global_request_upsert returned false");
    }
}

fn clear_pending_trigger() {
    if let Ok(mut state) = STATE.lock() {
        state.pending_trigger = false;
    }
}

unsafe extern "fastcall" fn hooked_serialize(
    this: *mut c_void,
    _edx: *mut c_void,
    out_str: *mut c_void,
    uid_lo: u32,
    uid_hi: u32,
    data: *const c_void,
    auth_key: *const c_void,
) -> *mut c_void {
    let orig_addr = SERIALIZE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return std::ptr::null_mut();
    }
    let orig: SerializeFn = std::mem::transmute(orig_addr);
    let ret = orig(this, out_str, uid_lo, uid_hi, data, auth_key);

    let Some((slice, size_ptr)) = read_msvc_string_slice(out_str) else {
        return ret;
    };
    let uid = ((uid_hi as u64) << 32) | (uid_lo as u64);

    let (is_mid, uploaded_playlogs, uploaded_nb_logs) = match STATE.lock() {
        Ok(mut state) => {
            if state.session_uid != uid {
                state.uploaded_playlogs = 0;
                state.uploaded_nb_logs = 0;
                state.session_uid = uid;
            }
            (
                state.in_mid_session_serialize,
                state.uploaded_playlogs,
                state.uploaded_nb_logs,
            )
        }
        Err(_) => return ret,
    };

    let orig_len = slice.len();
    let Some((trimmed, result)) =
        trim_upsert_json(slice, is_mid, uploaded_playlogs, uploaded_nb_logs)
    else {
        return ret;
    };

    // 原地覆写到游戏 std::string 已有缓冲区，避免跨 CRT 堆重新分配
    if trimmed.len() <= orig_len {
        let new_len = trimmed.len();
        std::ptr::copy_nonoverlapping(trimmed.as_ptr(), slice.as_mut_ptr(), new_len);
        *slice.as_mut_ptr().add(new_len) = 0;
        *size_ptr = new_len as u32;

        if let Ok(mut state) = STATE.lock() {
            if is_mid {
                state.last_serialize_counts = Some((
                    result.sent_playlogs,
                    result.sent_nb_logs,
                    result.reset_watermarks,
                ));
            } else if result.reset_watermarks {
                state.uploaded_playlogs = 0;
                state.uploaded_nb_logs = 0;
            }
        }

        log_info(&format!(
            "ImmediateSave: trimmed JSON (mid={is_mid}, len={orig_len}->{new_len}, sent_playlogs={}, sent_nb={}, reset={})",
            result.sent_playlogs, result.sent_nb_logs, result.reset_watermarks
        ));
    }

    ret
}

unsafe extern "fastcall" fn hooked_ucc_update(this: *mut c_void, _edx: *mut c_void) {
    let orig_addr = UCC_UPDATE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return;
    }
    let Some(syms) = SYMBOLS.get().copied() else {
        let orig: UccUpdateFn = std::mem::transmute(orig_addr);
        orig(this);
        return;
    };

    // 中途保存尚未回来时推迟原生 GameOver 上报，防止撞上单槽 projClient::System 状态机
    if let Ok(mut state) = STATE.lock() {
        if matches!(state.phase, Phase::InFlight { .. }) {
            state.pending_trigger = false;
            return;
        }
        state.gameover_in_flight = true;
        state.pending_trigger = false;
    }

    let was_busy = read_system_state(syms).is_some_and(|s| s != 0);
    let orig: UccUpdateFn = std::mem::transmute(orig_addr);
    orig(this);
    let now_idle = read_system_state(syms) == Some(0);

    // 每次原生 update 返回后按实际空闲状态更新标记，避免首帧发包失败或中止时永久卡在 true
    if let Ok(mut state) = STATE.lock() {
        if was_busy && now_idle {
            state.uploaded_playlogs = 0;
            state.uploaded_nb_logs = 0;
        }
        state.gameover_in_flight = !now_idle;
    }
}

fn trim_upsert_json(
    input: &[u8],
    is_mid_session: bool,
    uploaded_playlogs: usize,
    uploaded_nb_logs: usize,
) -> Option<(Vec<u8>, TrimResult)> {
    let root_obj = find_object_field_range(input, 0, input.len(), b"upsertUserAll")?;
    if input.get(root_obj.0) != Some(&b'{') {
        return None;
    }

    let playlog_range = find_object_field_range(input, root_obj.0, root_obj.1, b"userPlaylogList");
    let nb_range = find_object_field_range(input, root_obj.0, root_obj.1, b"userNetBattlelogList");
    let team_range = find_object_field_range(input, root_obj.0, root_obj.1, b"userTeamPoint");

    let playlog_items = playlog_range
        .and_then(|(s, e)| parse_array_elements(input, s, e))
        .unwrap_or_default();
    let nb_items = nb_range
        .and_then(|(s, e)| parse_array_elements(input, s, e))
        .unwrap_or_default();

    let mut reset_watermarks = false;
    let eff_playlogs = if playlog_items.len() < uploaded_playlogs {
        reset_watermarks = true;
        0
    } else {
        uploaded_playlogs
    };
    let eff_nb = if nb_items.len() < uploaded_nb_logs {
        reset_watermarks = true;
        0
    } else {
        uploaded_nb_logs
    };

    let mut replacements: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    let mut sent_playlogs = 0usize;
    let mut sent_nb_logs = 0usize;

    if let Some((s, e)) = playlog_range {
        if input.get(s) == Some(&b'[') {
            let kept = &playlog_items[eff_playlogs..];
            sent_playlogs = kept.len();
            if eff_playlogs > 0 {
                replacements.push((s, e, rebuild_json_array(input, kept)));
            }
        }
    }
    if let Some((s, e)) = nb_range {
        if input.get(s) == Some(&b'[') {
            let kept = &nb_items[eff_nb..];
            sent_nb_logs = kept.len();
            if eff_nb > 0 {
                replacements.push((s, e, rebuild_json_array(input, kept)));
            }
        }
    }
    if is_mid_session {
        if let Some((s, e)) = team_range {
            if input.get(s) == Some(&b'[') && e.saturating_sub(s) > 2 {
                replacements.push((s, e, b"[]".to_vec()));
            }
        }
    }

    replacements.sort_by_key(|(s, _, _)| *s);
    let mut output = Vec::with_capacity(input.len());
    let mut cursor = 0usize;
    for (s, e, rep) in replacements {
        if s < cursor || e > input.len() {
            return None;
        }
        output.extend_from_slice(&input[cursor..s]);
        output.extend_from_slice(&rep);
        cursor = e;
    }
    output.extend_from_slice(&input[cursor..]);

    if output.len() > input.len() {
        return None;
    }

    Some((
        output,
        TrimResult {
            sent_playlogs,
            sent_nb_logs,
            reset_watermarks,
        },
    ))
}

fn rebuild_json_array(input: &[u8], elements: &[(usize, usize)]) -> Vec<u8> {
    if elements.is_empty() {
        return b"[]".to_vec();
    }
    let mut out = Vec::new();
    out.push(b'[');
    for (idx, &(s, e)) in elements.iter().enumerate() {
        if idx > 0 {
            out.push(b',');
        }
        out.extend_from_slice(&input[s..e]);
    }
    out.push(b']');
    out
}

fn skip_ws(input: &[u8], mut i: usize, end: usize) -> usize {
    while i < end && matches!(input[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn scan_string_end(input: &[u8], start: usize, end: usize) -> Option<usize> {
    if input.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < end {
        match input[i] {
            b'\\' => i += 2,
            b'"' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn scan_value_end(input: &[u8], start: usize, end: usize) -> Option<usize> {
    let i = skip_ws(input, start, end);
    if i >= end {
        return None;
    }
    match input[i] {
        b'"' => scan_string_end(input, i, end),
        b'{' | b'[' => {
            let mut stack = vec![input[i]];
            let mut pos = i + 1;
            while pos < end {
                match input[pos] {
                    b'"' => {
                        pos = scan_string_end(input, pos, end)?;
                        continue;
                    }
                    b'{' | b'[' => stack.push(input[pos]),
                    b'}' => {
                        if stack.pop() != Some(b'{') {
                            return None;
                        }
                        if stack.is_empty() {
                            return Some(pos + 1);
                        }
                    }
                    b']' => {
                        if stack.pop() != Some(b'[') {
                            return None;
                        }
                        if stack.is_empty() {
                            return Some(pos + 1);
                        }
                    }
                    _ => {}
                }
                pos += 1;
            }
            None
        }
        _ => {
            let mut pos = i;
            while pos < end
                && !matches!(
                    input[pos],
                    b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                pos += 1;
            }
            (pos > i).then_some(pos)
        }
    }
}

fn find_object_field_range(
    input: &[u8],
    obj_start: usize,
    obj_end: usize,
    key: &[u8],
) -> Option<(usize, usize)> {
    let mut pos = skip_ws(input, obj_start, obj_end);
    if input.get(pos) != Some(&b'{') {
        return None;
    }
    pos = skip_ws(input, pos + 1, obj_end);
    while pos < obj_end {
        if input[pos] == b'}' {
            return None;
        }
        let key_end = scan_string_end(input, pos, obj_end)?;
        let raw_key = &input[pos + 1..key_end - 1];
        pos = skip_ws(input, key_end, obj_end);
        if input.get(pos) != Some(&b':') {
            return None;
        }
        let val_start = skip_ws(input, pos + 1, obj_end);
        let val_end = scan_value_end(input, val_start, obj_end)?;
        if raw_key == key {
            return Some((val_start, val_end));
        }
        pos = skip_ws(input, val_end, obj_end);
        if input.get(pos) == Some(&b',') {
            pos = skip_ws(input, pos + 1, obj_end);
        } else {
            return None;
        }
    }
    None
}

fn parse_array_elements(
    input: &[u8],
    arr_start: usize,
    arr_end: usize,
) -> Option<Vec<(usize, usize)>> {
    let mut pos = skip_ws(input, arr_start, arr_end);
    if input.get(pos) != Some(&b'[') {
        return None;
    }
    pos = skip_ws(input, pos + 1, arr_end);
    let mut elements = Vec::new();
    while pos < arr_end {
        if input[pos] == b']' {
            return Some(elements);
        }
        let elem_end = scan_value_end(input, pos, arr_end)?;
        elements.push((pos, elem_end));
        pos = skip_ws(input, elem_end, arr_end);
        if input.get(pos) == Some(&b',') {
            pos = skip_ws(input, pos + 1, arr_end);
        } else if input.get(pos) == Some(&b']') {
            return Some(elements);
        } else {
            return None;
        }
    }
    None
}

fn log_info(msg: &str) {
    if let Some(api) = API.get() {
        api.log_info(msg);
    }
}

fn log_warn(msg: &str) {
    if let Some(api) = API.get() {
        api.log_warn(msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_first_track_mid_session_keeps_playlog_and_clears_team_point() {
        let input = br#"{"userId":"123","upsertUserAll":{"userPlaylogList":[{"musicId":"1","track":"1"}],"userNetBattlelogList":[],"userTeamPoint":[{"teamPoint":"50"}]}}"#;
        let (out, res) = trim_upsert_json(input, true, 0, 0).unwrap();
        let out_str = std::str::from_utf8(&out).unwrap();
        assert!(out.len() <= input.len());
        assert_eq!(
            res,
            TrimResult {
                sent_playlogs: 1,
                sent_nb_logs: 0,
                reset_watermarks: false
            }
        );
        assert!(out_str.contains(r#""userPlaylogList":[{"musicId":"1","track":"1"}]"#));
        assert!(out_str.contains(r#""userTeamPoint":[]"#));
    }

    #[test]
    fn trim_second_track_slices_playlog_and_net_battle_logs() {
        let input = br#"{"upsertUserAll":{"userPlaylogList":[{"musicId":"1","track":"1"},{"musicId":"2","track":"2"}],"userNetBattlelogList":[{"id":"1"},{"id":"2"}],"userTeamPoint":[{"teamPoint":"100"}]}}"#;
        let (out, res) = trim_upsert_json(input, true, 1, 1).unwrap();
        let out_str = std::str::from_utf8(&out).unwrap();
        assert!(out.len() <= input.len());
        assert_eq!(
            res,
            TrimResult {
                sent_playlogs: 1,
                sent_nb_logs: 1,
                reset_watermarks: false
            }
        );
        assert!(out_str.contains(r#""userPlaylogList":[{"musicId":"2","track":"2"}]"#));
        assert!(out_str.contains(r#""userNetBattlelogList":[{"id":"2"}]"#));
        assert!(out_str.contains(r#""userTeamPoint":[]"#));
    }

    #[test]
    fn trim_gameover_removes_uploaded_playlogs_but_keeps_team_point() {
        let input = br#"{"upsertUserAll":{"userPlaylogList":[{"t":1},{"t":2},{"t":3}],"userNetBattlelogList":[],"userTeamPoint":[{"teamPoint":"150"}]}}"#;
        let (out, res) = trim_upsert_json(input, false, 3, 0).unwrap();
        let out_str = std::str::from_utf8(&out).unwrap();
        assert!(out.len() <= input.len());
        assert_eq!(
            res,
            TrimResult {
                sent_playlogs: 0,
                sent_nb_logs: 0,
                reset_watermarks: false
            }
        );
        assert!(out_str.contains(r#""userPlaylogList":[]"#));
        assert!(out_str.contains(r#""userTeamPoint":[{"teamPoint":"150"}]"#));
    }

    #[test]
    fn trim_handles_escaped_quotes_and_brackets_in_strings() {
        let input = br#"{"upsertUserAll":{"userPlaylogList":[{"name":"A[1],{\"x\":2}","track":1},{"name":"B]3,4","track":2}],"userTeamPoint":[{"tp":1}]}}"#;
        let (out, res) = trim_upsert_json(input, true, 1, 0).unwrap();
        let out_str = std::str::from_utf8(&out).unwrap();
        assert!(out.len() <= input.len());
        assert_eq!(res.sent_playlogs, 1);
        assert!(out_str.contains(r#""userPlaylogList":[{"name":"B]3,4","track":2}]"#));
        assert!(out_str.contains(r#""userTeamPoint":[]"#));
    }

    #[test]
    fn trim_resets_watermark_when_new_session_has_fewer_playlogs() {
        let input = br#"{"upsertUserAll":{"userPlaylogList":[{"musicId":"99","track":"1"}],"userTeamPoint":[]}}"#;
        let (out, res) = trim_upsert_json(input, true, 3, 1).unwrap();
        let out_str = std::str::from_utf8(&out).unwrap();
        assert_eq!(
            res,
            TrimResult {
                sent_playlogs: 1,
                sent_nb_logs: 0,
                reset_watermarks: true
            }
        );
        assert!(out_str.contains(r#""userPlaylogList":[{"musicId":"99","track":"1"}]"#));
    }
}
