//! 共享 `UpsertUserAll` 与单曲结算状态机符号解析与钩子分发

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::gameplay::state_machine::{find_bytes, read_i32_le, read_u32_le, GameImage};
use crate::util::api::Api;

const MIN_UPSERT_BUF_SIZE: usize = 0x1000;
const UPSERT_BUF_PADDING: usize = 0x200;

type ResultSettleFn = unsafe extern "thiscall" fn(*mut c_void);

#[derive(Clone, Copy, Debug)]
pub(crate) struct UpsertSymbols {
    pub upsert_serialize: usize,
    pub client_update: usize,
    pub global_request_upsert: usize,
    pub global_poll_upsert: usize,
    pub g_system_ptr: usize,
    pub ucc_update: usize,
    pub auth_key_off: usize,
    pub upsert_buf_size: usize,
    pub is_client_online: usize,
    pub is_valid_uid_1: usize,
    pub is_valid_uid_2: usize,
    pub build_upsert_data: usize,
    pub ctor_upsert_data: usize,
    pub copy_upsert_data: usize,
    pub dtor_upsert_data: usize,
    pub user_data_off: usize,
    pub ucc_off: usize,
    pub g_udm_ptr: usize,
    pub req_save: usize,
    pub result_settle_enter: usize,
    pub result_exit_update: usize,
}

static SYMBOLS_CACHE: OnceLock<Result<UpsertSymbols, String>> = OnceLock::new();
static RESULT_SETTLE_LOCK: Mutex<usize> = Mutex::new(0);
static RESULT_SETTLE_TARGET: AtomicUsize = AtomicUsize::new(0);
static RESULT_SETTLE_ORIG: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn get_or_discover(api: &Api) -> Result<UpsertSymbols, String> {
    SYMBOLS_CACHE.get_or_init(|| discover_symbols(api)).clone()
}

pub(crate) unsafe fn resolve_user_data_ptr(syms: UpsertSymbols) -> Option<*mut c_void> {
    let udm = *(syms.g_udm_ptr as *const *const u8);
    if udm.is_null() {
        return None;
    }
    // UserDataManager pImpl 指针位于 +0x4
    let udm_impl = *(udm.add(4) as *const *mut u8);
    if udm_impl.is_null() {
        return None;
    }
    Some(udm_impl.add(syms.user_data_off).cast())
}

pub(crate) fn acquire_result_settle_hook(api: &Api, syms: UpsertSymbols) -> Result<(), String> {
    let mut ref_count = RESULT_SETTLE_LOCK
        .lock()
        .map_err(|_| "result_settle hook mutex poisoned".to_owned())?;
    if *ref_count == 0 {
        let target = syms.result_settle_enter;
        let Some(trampoline) = api.hook_create(target, hooked_result_settle as *const () as usize)
        else {
            return Err(format!(
                "PlayMusicResultAllObject::State2Enter hook could not be created @ 0x{target:08X}"
            ));
        };
        RESULT_SETTLE_ORIG.store(trampoline, Ordering::Release);
        RESULT_SETTLE_TARGET.store(target, Ordering::Release);
        if !api.hook_enable(target) {
            api.hook_remove(target);
            RESULT_SETTLE_TARGET.store(0, Ordering::Release);
            RESULT_SETTLE_ORIG.store(0, Ordering::Release);
            return Err(format!(
                "PlayMusicResultAllObject::State2Enter hook could not be enabled @ 0x{target:08X}"
            ));
        }
    }
    *ref_count += 1;
    Ok(())
}

pub(crate) fn release_result_settle_hook(api: &Api) {
    let Ok(mut ref_count) = RESULT_SETTLE_LOCK.lock() else {
        return;
    };
    if *ref_count == 0 {
        return;
    }
    *ref_count -= 1;
    if *ref_count == 0 {
        let target = RESULT_SETTLE_TARGET.swap(0, Ordering::AcqRel);
        if target != 0 {
            api.hook_disable(target);
            api.hook_remove(target);
        }
        RESULT_SETTLE_ORIG.store(0, Ordering::Release);
    }
}

unsafe extern "fastcall" fn hooked_result_settle(this: *mut c_void, _edx: *mut c_void) {
    let orig_addr = RESULT_SETTLE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return;
    }

    crate::autoplay::on_before_result_settle();

    let orig: ResultSettleFn = std::mem::transmute(orig_addr);
    orig(this);

    crate::gameplay::immediate_save::on_after_result_settle();
}

fn discover_symbols(api: &Api) -> Result<UpsertSymbols, String> {
    let game = GameImage::read(api)?;
    let game_base = game.game_base();
    let text_base = game.text_base();
    let image = game.image();
    let text = game.text();

    let thunks = build_thunk_map(text, text_base);

    // 1. "upsertUserAll\0" -> write_json
    let str_off = find_bytes(image, b"upsertUserAll\0")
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
    let client_vt = game
        .find_rtti_vtable_exact(b".?AVClient@projClient@@\0")
        .ok_or_else(|| "Client vtable not found via RTTI".to_owned())?;
    let client_vt_off = client_vt
        .checked_sub(game_base)
        .ok_or_else(|| "Client vtable out of bounds".to_owned())?;
    let client_update_entry = read_u32_le(image, client_vt_off + 8)
        .ok_or_else(|| "Client vtable[2] unreadable".to_owned())?
        as usize;
    let client_update_wrapper = resolve_thunk(text, text_base, client_update_entry);
    // Client::update 是返回 bool 的短 wrapper，解开到内部 ClientImpl::update 以免破坏返回值和短函数指令
    let client_update = unwrap_client_update_target(text, text_base, client_update_wrapper);
    let mut slot_off = None;
    for idx in 0..50usize {
        let Some(entry) = read_u32_le(image, client_vt_off + idx * 4) else {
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

    // 10. UserClientCtrl::requestUpsertUserAll & UpsertUserAllData ctor/copy/dtor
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
    let bud_off = build_upsert_data
        .checked_sub(text_base)
        .ok_or_else(|| "build_upsert_data out of bounds".to_owned())?;
    // build_upsert_data 入口前两次直接调用依次为 UpsertUserAllData 默认构造与拷贝赋值运算符
    let bud_calls = collect_direct_calls(
        text,
        text_base,
        bud_off,
        bud_off.saturating_add(0x80).min(text.len()),
    );
    if bud_calls.len() < 2 {
        return Err(format!(
            "build_upsert_data ctor/copy calls insufficient: {}",
            bud_calls.len()
        ));
    }
    let ctor_upsert_data = bud_calls[0];
    let copy_upsert_data = bud_calls[1];

    let dtor_calls = collect_direct_calls(
        text,
        text_base,
        lea_off.saturating_add(6),
        lea_off.saturating_add(50).min(text.len()),
    );
    let dtor_upsert_data = *dtor_calls
        .get(1)
        .ok_or_else(|| "dtor_upsert_data not found".to_owned())?;

    // 11. UserDataManager offsets, requestSave & singleton ptr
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
    let pmr_all_states = game
        .discover_state_machine_states(
            b".?AV?$StateMachineParam@VImpl@PlayMusicResultAllObject@projView@@",
        )
        .ok_or_else(|| "PlayMusicResultAllObject state machine not found".to_owned())?;
    let result_settle_enter = pmr_all_states
        .iter()
        .find(|state| state.index == 2 && state.enter != 0)
        .map(|state| state.enter)
        .ok_or_else(|| "PlayMusicResultAllObject State2 enter not found".to_owned())?;

    // 13. PlayMusicResult@projGame State 1 update（负责停止结算 UI 并切至 State 2 离场）
    let pmr_states = game
        .discover_state_machine_states(b".?AV?$StateMachineParam@VPlayMusicResult@projGame@@")
        .ok_or_else(|| "PlayMusicResult state machine not found".to_owned())?;
    let result_exit_update = pmr_states
        .iter()
        .find(|state| state.index == 1 && state.update != 0)
        .map(|state| state.update)
        .ok_or_else(|| "PlayMusicResult State1 update not found".to_owned())?;

    Ok(UpsertSymbols {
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
        ctor_upsert_data,
        copy_upsert_data,
        dtor_upsert_data,
        user_data_off,
        ucc_off,
        g_udm_ptr,
        req_save,
        result_settle_enter,
        result_exit_update,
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

#[cfg(test)]
mod tests {
    use super::*;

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
