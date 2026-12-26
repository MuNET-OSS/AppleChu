//! 打一首存一首（实验性）：单曲结算写入内存后经原生网络通道增量上报 `UpsertUserAllApi`。

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::autoplay;
use crate::d3d9::osd::{self, SaveStatus};
use crate::util::api::Api;

const MAX_PENDING_WAIT_FRAMES: u32 = 600;
const INFLIGHT_WARN_MS: u64 = 25_000;
const MIN_UPSERT_BUF_SIZE: usize = 0x1000;
const UPSERT_BUF_PADDING: usize = 0x200;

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
type ResultSettleFn = unsafe extern "thiscall" fn(*mut c_void);
type GlobalRequestUpsertFn = unsafe extern "C" fn(*const c_void, *const c_void) -> u8;
type GlobalPollUpsertFn = unsafe extern "C" fn(*mut i32) -> i32;
type IsClientOnlineFn = unsafe extern "C" fn() -> u8;
type IsValidUidFn = unsafe extern "C" fn(u32, u32) -> u8;
type BuildUpsertDataFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void) -> *mut c_void;
type DtorUpsertDataFn = unsafe extern "thiscall" fn(*mut c_void);

#[derive(Clone, Copy, Debug)]
struct ResolvedSymbols {
    upsert_serialize: usize,
    client_update: usize,
    global_request_upsert: usize,
    global_poll_upsert: usize,
    g_system_ptr: usize,
    ucc_update: usize,
    auth_key_off: usize,
    upsert_buf_size: usize,
    is_client_online: usize,
    is_valid_uid_1: usize,
    is_valid_uid_2: usize,
    build_upsert_data: usize,
    dtor_upsert_data: usize,
    user_data_off: usize,
    ucc_off: usize,
    g_udm_ptr: usize,
    result_settle_enter: usize,
}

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
static SYMBOLS: OnceLock<ResolvedSymbols> = OnceLock::new();
static STATE: Mutex<SaveState> = Mutex::new(SaveState::new());

static SERIALIZE_TARGET: AtomicUsize = AtomicUsize::new(0);
static SERIALIZE_ORIG: AtomicUsize = AtomicUsize::new(0);
static CLIENT_UPDATE_TARGET: AtomicUsize = AtomicUsize::new(0);
static CLIENT_UPDATE_ORIG: AtomicUsize = AtomicUsize::new(0);
static UCC_UPDATE_TARGET: AtomicUsize = AtomicUsize::new(0);
static UCC_UPDATE_ORIG: AtomicUsize = AtomicUsize::new(0);
static RESULT_SETTLE_TARGET: AtomicUsize = AtomicUsize::new(0);
static RESULT_SETTLE_ORIG: AtomicUsize = AtomicUsize::new(0);

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount64() -> u64;
}

pub fn init(api: &Api) -> Result<(), String> {
    let _ = API.set(*api);
    let syms = discover_symbols(api)?;
    let _ = SYMBOLS.set(syms);

    if let Err(err) = install_all_hooks(api, syms) {
        shutdown();
        return Err(err);
    }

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
    if let Some(api) = API.get() {
        remove_hook(api, &RESULT_SETTLE_TARGET, &RESULT_SETTLE_ORIG);
        remove_hook(api, &UCC_UPDATE_TARGET, &UCC_UPDATE_ORIG);
        remove_hook(api, &CLIENT_UPDATE_TARGET, &CLIENT_UPDATE_ORIG);
        remove_hook(api, &SERIALIZE_TARGET, &SERIALIZE_ORIG);
    }
    if let Ok(mut state) = STATE.lock() {
        *state = SaveState::new();
    }
    osd::set_save_status(SaveStatus::Idle);
}

fn install_all_hooks(api: &Api, syms: ResolvedSymbols) -> Result<(), String> {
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
    install_hook(
        api,
        syms.result_settle_enter,
        hooked_result_settle as *const () as usize,
        &RESULT_SETTLE_TARGET,
        &RESULT_SETTLE_ORIG,
        "PlayMusicResultAllObject::State2Enter",
    )?;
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

fn discover_symbols(api: &Api) -> Result<ResolvedSymbols, String> {
    let game_base = api.game_base();
    let game_size = api.game_size() as usize;
    let text_base = api.text_base();
    let text_size = api.text_size() as usize;
    if game_base == 0 || game_size == 0 || text_base == 0 || text_size == 0 {
        return Err("invalid game module info".to_owned());
    }

    // 一次性读入镜像字节，避免在多级调用链追踪中反复跨 API 读取
    let mut image = vec![0u8; game_size];
    if !api.mem_read(game_base, &mut image) {
        return Err("failed to read game image memory".to_owned());
    }
    let text_off = text_base
        .checked_sub(game_base)
        .ok_or_else(|| "text_base below game_base".to_owned())?;
    let text_end = text_off
        .checked_add(text_size)
        .filter(|end| *end <= image.len())
        .ok_or_else(|| "text section out of image bounds".to_owned())?;
    let text = &image[text_off..text_end];

    let thunks = build_thunk_map(text, text_base);

    // 1. "upsertUserAll\0" -> write_json
    let str_off = find_bytes(&image, b"upsertUserAll\0")
        .ok_or_else(|| "string 'upsertUserAll' not found".to_owned())?;
    let str_va = game_base + str_off;
    let mut push_pat = [0u8; 5];
    push_pat[0] = 0x68;
    push_pat[1..5].copy_from_slice(&(str_va as u32).to_le_bytes());
    let push_off =
        find_bytes(text, &push_pat).ok_or_else(|| "push 'upsertUserAll' not found".to_owned())?;
    let write_json = find_func_start_eh(text, text_base, text_base + push_off, 0x400)
        .ok_or_else(|| "write_json start not found".to_owned())?;

    // 2. write_json caller -> autoplay_target
    let c1 = find_calls(text, text_base, write_json, &thunks);
    let autoplay_target = c1
        .first()
        .and_then(|site| find_func_start_eh(text, text_base, *site, 0x400))
        .ok_or_else(|| "autoplay_target not found".to_owned())?;

    // 3. autoplay_target caller -> UpsertUserAll::serialize
    let c2 = find_calls(text, text_base, autoplay_target, &thunks);
    let upsert_serialize = c2
        .first()
        .and_then(|site| {
            find_func_start_eh(text, text_base, *site, 0x1000)
                .or_else(|| find_func_start_cc(text, text_base, *site, 0x1000))
        })
        .ok_or_else(|| "UpsertUserAll::serialize not found".to_owned())?;

    // 4. serialize caller -> ClientImpl::requestUpsertUserAll
    let c3 = find_calls(text, text_base, upsert_serialize, &thunks);
    let client_impl_req = c3
        .first()
        .and_then(|site| find_func_start_eh(text, text_base, *site, 0x1000))
        .ok_or_else(|| "ClientImpl::requestUpsertUserAll not found".to_owned())?;

    // 5. ClientImpl::requestUpsertUserAll caller -> Client vtable wrapper
    let c4 = find_calls(text, text_base, client_impl_req, &thunks);
    let client_vfn = c4
        .first()
        .and_then(|site| find_func_start_cc(text, text_base, *site, 0x1000))
        .ok_or_else(|| "Client::requestUpsertUserAll wrapper not found".to_owned())?;

    // 6. Client vtable (RTTI) -> client_update & slot_off
    let client_vt = find_rtti_vtable_in_memory(&image, game_base, b".?AVClient@projClient@@\0")
        .ok_or_else(|| "Client vtable not found via RTTI".to_owned())?;
    let client_vt_off = client_vt
        .checked_sub(game_base)
        .ok_or_else(|| "Client vtable out of bounds".to_owned())?;
    let client_update_entry = read_u32_le(&image, client_vt_off + 8)
        .ok_or_else(|| "Client vtable[2] unreadable".to_owned())?
        as usize;
    let client_update_wrapper = resolve_thunk(text, text_base, client_update_entry);
    // Client::update 是返回 bool 的短 wrapper，解开到内部 ClientImpl::update 以免破坏返回值和短函数指令
    let client_update = unwrap_client_update_target(text, text_base, client_update_wrapper);
    let mut slot_off = None;
    for idx in 0..50usize {
        let Some(entry) = read_u32_le(&image, client_vt_off + idx * 4) else {
            break;
        };
        if resolve_thunk(text, text_base, entry as usize) == client_vfn {
            slot_off = Some((idx * 4) as u8);
            break;
        }
    }
    let slot_off =
        slot_off.ok_or_else(|| "Client::requestUpsertUserAll slot not found".to_owned())?;

    // 7. System::requestUpsertUserAll
    let pat7 = [
        0x8B, 0x01, 0x8B, 0x40, slot_off, 0xFF, 0xD0, 0x84, 0xC0, 0x74, 0x07, 0xC7, 0x46, 0x10,
    ];
    let p7 = find_bytes(text, &pat7)
        .ok_or_else(|| "System::requestUpsertUserAll pattern not found".to_owned())?;
    let sys_req = find_func_start_cc(text, text_base, text_base + p7, 0x1000)
        .ok_or_else(|| "System::requestUpsertUserAll start not found".to_owned())?;

    // 8. global_request_upsert & g_system_ptr
    let c8 = find_calls(text, text_base, sys_req, &thunks);
    let global_request_upsert = c8
        .first()
        .and_then(|site| find_func_start_cc(text, text_base, *site, 0x1000))
        .ok_or_else(|| "global_request_upsert not found".to_owned())?;
    let gro_off = global_request_upsert
        .checked_sub(text_base)
        .ok_or_else(|| "global_request_upsert out of bounds".to_owned())?;
    let gro_head = text
        .get(gro_off..gro_off.saturating_add(0x20))
        .ok_or_else(|| "global_request_upsert head truncated".to_owned())?;
    let p_sys = find_bytes(gro_head, &[0x8B, 0x0D])
        .ok_or_else(|| "g_system_ptr load not found".to_owned())?;
    let g_system_ptr = read_u32_le(gro_head, p_sys + 2)
        .ok_or_else(|| "g_system_ptr unreadable".to_owned())? as usize;

    // 9. UserClientCtrl::updateUpsertUserAll, offsets, global_poll_upsert
    let c9 = find_calls(text, text_base, global_request_upsert, &thunks);
    let call_site = *c9
        .first()
        .ok_or_else(|| "global_request_upsert caller not found".to_owned())?;
    let ucc_update = find_func_start_cc(text, text_base, call_site, 0x1000)
        .ok_or_else(|| "UserClientCtrl::updateUpsertUserAll not found".to_owned())?;
    let cs_off = call_site - text_base;
    let pre_cs = text
        .get(cs_off.saturating_sub(16)..cs_off)
        .ok_or_else(|| "ucc_update pre-call slice truncated".to_owned())?;
    let p_lea = find_bytes(pre_cs, &[0x8D, 0x86])
        .ok_or_else(|| "upsert_data_off lea not found".to_owned())?;
    let upsert_data_off =
        read_u32_le(pre_cs, p_lea + 2).ok_or_else(|| "upsert_data_off unreadable".to_owned())?;
    let p_auth =
        find_bytes(pre_cs, &[0x8D, 0x46]).ok_or_else(|| "auth_key_off lea not found".to_owned())?;
    let auth_key_off = *pre_cs
        .get(p_auth + 2)
        .ok_or_else(|| "auth_key_off unreadable".to_owned())? as usize;

    let g_sys_bytes = (g_system_ptr as u32).to_le_bytes();
    let mut global_poll_upsert = None;
    let poll_scan_end = cs_off
        .saturating_add(0x80)
        .min(text.len().saturating_sub(5));
    for k in cs_off.saturating_add(5)..poll_scan_end {
        if text[k] != 0xE8 {
            continue;
        }
        let Some(rel) = read_i32_le(text, k + 1) else {
            continue;
        };
        let dst = resolve_thunk(
            text,
            text_base,
            (text_base + k + 5).wrapping_add_signed(rel as isize),
        );
        if let Some(doff) = dst.checked_sub(text_base) {
            if let Some(head) = text.get(doff..doff.saturating_add(0x20)) {
                if find_bytes(head, &g_sys_bytes).is_some() {
                    global_poll_upsert = Some(dst);
                    break;
                }
            }
        }
    }
    let global_poll_upsert =
        global_poll_upsert.ok_or_else(|| "global_poll_upsert not found".to_owned())?;

    // 10. UserClientCtrl::requestUpsertUserAll & helpers
    let mut pat10 = [0u8; 6];
    pat10[0..2].copy_from_slice(&[0x8D, 0x8E]);
    pat10[2..6].copy_from_slice(&upsert_data_off.to_le_bytes());
    let lea_off =
        find_bytes(text, &pat10).ok_or_else(|| "upsert_data_off copy site not found".to_owned())?;
    let lea_site = text_base + lea_off;
    let ucc_req = find_func_start_eh(text, text_base, lea_site, 0x1000)
        .ok_or_else(|| "UserClientCtrl::requestUpsertUserAll not found".to_owned())?;
    let ucc_req_off = ucc_req - text_base;
    let ucc_head = text
        .get(ucc_req_off..ucc_req_off.saturating_add(0x20))
        .ok_or_else(|| "ucc_req head truncated".to_owned())?;
    let p_sub = find_bytes(ucc_head, &[0x81, 0xEC])
        .ok_or_else(|| "ucc_req stack size not found".to_owned())?;
    let raw_stack_sz = read_u32_le(ucc_head, p_sub + 2)
        .ok_or_else(|| "ucc_req stack size unreadable".to_owned())? as usize;
    let upsert_buf_size = raw_stack_sz
        .saturating_add(UPSERT_BUF_PADDING)
        .max(MIN_UPSERT_BUF_SIZE);

    let ucc_calls = collect_direct_calls(text, text_base, ucc_req_off, lea_off);
    if ucc_calls.len() < 4 {
        return Err(format!(
            "ucc_req helper calls insufficient: {}",
            ucc_calls.len()
        ));
    }
    let is_client_online = ucc_calls[0];
    let is_valid_uid_1 = ucc_calls[2];
    let is_valid_uid_2 = ucc_calls[3];

    let build_calls = collect_direct_calls(text, text_base, lea_off.saturating_sub(25), lea_off);
    let build_upsert_data = *build_calls
        .last()
        .ok_or_else(|| "build_upsert_data not found".to_owned())?;
    let dtor_calls = collect_direct_calls(
        text,
        text_base,
        lea_off.saturating_add(6),
        lea_off.saturating_add(50).min(text.len()),
    );
    let dtor_upsert_data = *dtor_calls
        .get(1)
        .ok_or_else(|| "dtor_upsert_data not found".to_owned())?;

    // 11. UserDataManager offsets & singleton ptr
    let c11 = find_calls(text, text_base, ucc_req, &thunks);
    let c11_site = *c11
        .first()
        .ok_or_else(|| "ucc_req caller not found".to_owned())?;
    let c11_off = c11_site - text_base;
    let pre11 = text
        .get(c11_off.saturating_sub(20)..c11_off)
        .ok_or_else(|| "req_save pre-call truncated".to_owned())?;
    let p_ud =
        find_bytes(pre11, &[0x8D, 0x87]).ok_or_else(|| "user_data_off lea not found".to_owned())?;
    let user_data_off =
        read_u32_le(pre11, p_ud + 2).ok_or_else(|| "user_data_off unreadable".to_owned())? as usize;
    let p_ucc =
        find_bytes(pre11, &[0x8D, 0x4F]).ok_or_else(|| "ucc_off lea not found".to_owned())?;
    let ucc_off = *pre11
        .get(p_ucc + 2)
        .ok_or_else(|| "ucc_off unreadable".to_owned())? as usize;

    let req_save =
        find_pattern_backwards(text, text_base, c11_site, 0x800, &[0x55, 0x8D, 0x6C, 0x24])
            .or_else(|| find_func_start_eh(text, text_base, c11_site, 0x800))
            .ok_or_else(|| "UserDataManager::Impl::requestSave not found".to_owned())?;
    let c12 = find_calls(text, text_base, req_save, &thunks);
    let req_save_wrap = c12
        .first()
        .and_then(|site| find_func_start_cc(text, text_base, *site, 0x1000))
        .ok_or_else(|| "requestSave wrapper not found".to_owned())?;
    let c13 = find_calls(text, text_base, req_save_wrap, &thunks);
    let c13_site = *c13
        .first()
        .ok_or_else(|| "requestSave wrapper caller not found".to_owned())?;
    let c13_off = c13_site - text_base;
    let pre13 = text
        .get(c13_off.saturating_sub(10)..c13_off)
        .ok_or_else(|| "g_udm_ptr pre-call truncated".to_owned())?;
    let p_udm =
        find_bytes(pre13, &[0x8B, 0x0D]).ok_or_else(|| "g_udm_ptr load not found".to_owned())?;
    let g_udm_ptr =
        read_u32_le(pre13, p_udm + 2).ok_or_else(|| "g_udm_ptr unreadable".to_owned())? as usize;

    // 12. PlayMusicResultAllObject::Impl State 2 enter
    let smp_vt = find_rtti_vtable_prefix_in_memory(
        &image,
        game_base,
        b".?AV?$StateMachineParam@VImpl@PlayMusicResultAllObject@projView@@",
    )
    .ok_or_else(|| "PlayMusicResultAllObject StateMachineParam vtable not found".to_owned())?;
    let smp_ref_off = find_bytes(text, &(smp_vt as u32).to_le_bytes())
        .ok_or_else(|| "StateMachineParam vtable ref not found in .text".to_owned())?;
    let mut init_fn = None;
    let scan_end = smp_ref_off.saturating_add(0x100).min(text.len());
    for k in smp_ref_off.saturating_add(4)..scan_end {
        if text[k] == 0xC3 {
            break;
        }
        if text[k] != 0xE8 || k + 5 > text.len() {
            continue;
        }
        let Some(rel) = read_i32_le(text, k + 1) else {
            continue;
        };
        let dst = (text_base + k + 5).wrapping_add_signed(rel as isize);
        if !(text_base..text_base + text.len()).contains(&dst) {
            continue;
        }
        let resolved = resolve_thunk(text, text_base, dst);
        if let Some(doff) = resolved.checked_sub(text_base) {
            if let Some(head) = text.get(doff..doff.saturating_add(0x80).min(text.len())) {
                if find_bytes(head, &[0xC7, 0x41]).is_some()
                    || find_bytes(head, &[0xC7, 0x81]).is_some()
                {
                    init_fn = Some(resolved);
                    break;
                }
            }
        }
    }
    let mut cur =
        init_fn.ok_or_else(|| "PlayMusicResultAllObject state init fn not found".to_owned())?;
    let mut result_settle_enter = None;
    for _ in 0..20 {
        let Some(off) = cur.checked_sub(text_base) else {
            break;
        };
        let Some(end_rel) = find_bytes(&text[off..], &[0xCC, 0xCC, 0xCC]) else {
            break;
        };
        let body = &text[off..off + end_rel.max(4).min(text.len() - off)];
        if let Some(p1c) = find_bytes(body, &[0xC7, 0x41, 0x1C]) {
            if let Some(target) = read_u32_le(body, p1c + 3) {
                result_settle_enter = Some(resolve_thunk(text, text_base, target as usize));
                break;
            }
        }
        let tail_start = body.len().saturating_sub(10);
        if let Some(jmp_rel) = body[tail_start..].iter().rposition(|b| *b == 0xE9) {
            let jmp_pos = tail_start + jmp_rel;
            let Some(rel) = read_i32_le(body, jmp_pos + 1) else {
                break;
            };
            cur = resolve_thunk(
                text,
                text_base,
                (cur + jmp_pos + 5).wrapping_add_signed(rel as isize),
            );
        } else {
            break;
        }
    }
    let result_settle_enter = result_settle_enter
        .ok_or_else(|| "PlayMusicResultAllObject State2 enter not found".to_owned())?;

    Ok(ResolvedSymbols {
        upsert_serialize,
        client_update,
        global_request_upsert,
        global_poll_upsert,
        g_system_ptr,
        ucc_update,
        auth_key_off,
        upsert_buf_size,
        is_client_online,
        is_valid_uid_1,
        is_valid_uid_2,
        build_upsert_data,
        dtor_upsert_data,
        user_data_off,
        ucc_off,
        g_udm_ptr,
        result_settle_enter,
    })
}

fn collect_direct_calls(text: &[u8], text_base: usize, start: usize, end: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut k = start;
    while k + 5 <= end && k + 5 <= text.len() {
        if text[k] == 0xE8 {
            if let Some(rel) = read_i32_le(text, k + 1) {
                let dst = (text_base + k + 5).wrapping_add_signed(rel as isize);
                out.push(resolve_thunk(text, text_base, dst));
            }
            k += 5;
        } else {
            k += 1;
        }
    }
    out
}

fn build_thunk_map(text: &[u8], text_base: usize) -> Vec<(usize, usize)> {
    // 仅扫描 .text 开头 ILT 区域构建 (target, thunk) 对，避免全段构建巨型 HashMap
    let limit = text.len().min(0x120_000).saturating_sub(5);
    let mut map = Vec::new();
    for i in 0..limit {
        if text[i] == 0xE9 {
            if let Some(rel) = read_i32_le(text, i + 1) {
                let thunk = text_base + i;
                let dst = (thunk + 5).wrapping_add_signed(rel as isize);
                map.push((dst, thunk));
            }
        }
    }
    map
}

fn find_calls(
    text: &[u8],
    text_base: usize,
    target: usize,
    thunks: &[(usize, usize)],
) -> Vec<usize> {
    let mut targets = vec![target];
    for &(dst, thunk) in thunks {
        if dst == target {
            targets.push(thunk);
        }
    }
    let mut calls = Vec::new();
    for i in 0..text.len().saturating_sub(5) {
        if text[i] == 0xE8 || text[i] == 0xE9 {
            let Some(rel) = read_i32_le(text, i + 1) else {
                continue;
            };
            let site = text_base + i;
            let dst = (site + 5).wrapping_add_signed(rel as isize);
            if targets.contains(&dst) && !targets.contains(&site) {
                calls.push(site);
            }
        }
    }
    calls
}

fn resolve_thunk(text: &[u8], text_base: usize, va: usize) -> usize {
    if let Some(off) = va.checked_sub(text_base) {
        if off + 5 <= text.len() && text[off] == 0xE9 {
            if let Some(rel) = read_i32_le(text, off + 1) {
                return (va + 5).wrapping_add_signed(rel as isize);
            }
        }
    }
    va
}

fn unwrap_client_update_target(text: &[u8], text_base: usize, wrapper: usize) -> usize {
    if let Some(off) = wrapper.checked_sub(text_base) {
        if off + 8 <= text.len() && text[off..off + 4] == [0x8B, 0x49, 0x04, 0xE8] {
            if let Some(rel) = read_i32_le(text, off + 4) {
                let target = (wrapper + 8).wrapping_add_signed(rel as isize);
                return resolve_thunk(text, text_base, target);
            }
        }
    }
    wrapper
}

fn find_func_start_eh(text: &[u8], text_base: usize, va: usize, max_back: usize) -> Option<usize> {
    find_pattern_backwards(
        text,
        text_base,
        va,
        max_back,
        &[0x55, 0x8B, 0xEC, 0x6A, 0xFF],
    )
}

fn find_pattern_backwards(
    text: &[u8],
    text_base: usize,
    va: usize,
    max_back: usize,
    pattern: &[u8],
) -> Option<usize> {
    let off = va.checked_sub(text_base)?;
    for back in 1..=max_back {
        let q = off.checked_sub(back)?;
        if text.get(q..q + pattern.len()) == Some(pattern) {
            return Some(text_base + q);
        }
    }
    None
}

fn find_func_start_cc(text: &[u8], text_base: usize, va: usize, max_back: usize) -> Option<usize> {
    let off = va.checked_sub(text_base)?;
    for back in 1..=max_back {
        let q = off.checked_sub(back)?;
        if q >= 3 && text[q - 3..q] == [0xCC, 0xCC, 0xCC] && text.get(q).is_some_and(|b| *b != 0xCC)
        {
            return Some(text_base + q);
        }
    }
    None
}

fn find_rtti_vtable_in_memory(image: &[u8], game_base: usize, type_name: &[u8]) -> Option<usize> {
    let name_off = find_bytes(image, type_name)?;
    rtti_vtable_from_type_name_offset(image, game_base, name_off)
}

fn find_rtti_vtable_prefix_in_memory(
    image: &[u8],
    game_base: usize,
    prefix: &[u8],
) -> Option<usize> {
    let name_off = find_bytes(image, prefix)?;
    rtti_vtable_from_type_name_offset(image, game_base, name_off)
}

fn rtti_vtable_from_type_name_offset(
    image: &[u8],
    game_base: usize,
    name_off: usize,
) -> Option<usize> {
    let td_va = game_base.checked_add(name_off.checked_sub(8)?)?;
    let td_pat = (td_va as u32).to_le_bytes();
    let mut search_from = 0usize;
    while let Some(rel) = find_bytes(&image[search_from..], &td_pat) {
        let ref_off = search_from + rel;
        search_from = ref_off + 1;
        let Some(col_off) = ref_off.checked_sub(12) else {
            continue;
        };
        if read_u32_le(image, col_off) != Some(0) {
            continue;
        }
        let col_va = game_base + col_off;
        if let Some(vt_col_off) = find_bytes(image, &(col_va as u32).to_le_bytes()) {
            return Some(game_base + vt_col_off + 4);
        }
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_i32_le(buf: &[u8], offset: usize) -> Option<i32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

unsafe fn read_system_state(syms: ResolvedSymbols) -> Option<u32> {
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

unsafe extern "fastcall" fn hooked_result_settle(this: *mut c_void, _edx: *mut c_void) {
    let orig_addr = RESULT_SETTLE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return;
    }
    let orig: ResultSettleFn = std::mem::transmute(orig_addr);
    orig(this);

    if autoplay::is_enabled() || autoplay::was_used() {
        log_info("ImmediateSave: skipped because autoplay was used");
        return;
    }

    if let Ok(mut state) = STATE.lock() {
        state.pending_trigger = true;
        state.pending_wait_frames = 0;
        // 进入单曲结算代表上一局原生 GameOver 保存必定已结束，避免残留标记永久阻断后续保存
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
    syms: ResolvedSymbols,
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

unsafe fn try_dispatch_mid_session_save(syms: ResolvedSymbols) {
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

    #[test]
    fn unwrap_client_update_follows_wrapper_call_and_thunk() {
        let text_base = 0x0040_1000usize;
        let mut text = vec![0xCCu8; 0x200];
        let wrapper_off = 0x10usize;
        let thunk_off = 0x40usize;
        let impl_off = 0x100usize;

        let rel_call = (thunk_off as isize - (wrapper_off + 8) as isize) as i32;
        text[wrapper_off..wrapper_off + 4].copy_from_slice(&[0x8B, 0x49, 0x04, 0xE8]);
        text[wrapper_off + 4..wrapper_off + 8].copy_from_slice(&rel_call.to_le_bytes());

        let rel_jmp = (impl_off as isize - (thunk_off + 5) as isize) as i32;
        text[thunk_off] = 0xE9;
        text[thunk_off + 1..thunk_off + 5].copy_from_slice(&rel_jmp.to_le_bytes());

        assert_eq!(
            unwrap_client_update_target(&text, text_base, text_base + wrapper_off),
            text_base + impl_off
        );
        assert_eq!(
            unwrap_client_update_target(&text, text_base, text_base + impl_off),
            text_base + impl_off
        );
    }
}
