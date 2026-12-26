use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::gameplay::upsert_symbols::{self, UpsertSymbols};
use crate::util::api::Api;

static ENABLED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static TRACK_TAINTED: AtomicBool = AtomicBool::new(false);
static LEGACY_FALLBACK: AtomicBool = AtomicBool::new(false);
static HOTKEY: AtomicI32 = AtomicI32::new(VK_HOME);

static API_HANDLE: OnceLock<Api> = OnceLock::new();
static STATE_PTR: AtomicUsize = AtomicUsize::new(0);
static DEMO_OFF: AtomicU32 = AtomicU32::new(0);
static DEMO_IS_DWORD: AtomicBool = AtomicBool::new(false);
static PRESET_OFF: AtomicU32 = AtomicU32::new(0);

const DEMO_CHECKER_BYTE_SIG: [u8; 23] = [
    0x80, 0xB9, 0, 0, 0, 0, 0x00, 0x74, 0x00, 0x83, 0xB9, 0, 0, 0, 0, 0x00, 0x0F, 0x95, 0xC0, 0xC3,
    0x32, 0xC0, 0xC3,
];
const DEMO_CHECKER_BYTE_MASK: &str = "xx????xx?xx????xxxxxxxx";
const DEMO_CHECKER_DWORD_SIG: [u8; 23] = [
    0x83, 0xB9, 0, 0, 0, 0, 0x00, 0x75, 0x03, 0x32, 0xC0, 0xC3, 0x83, 0xB9, 0, 0, 0, 0, 0x00, 0x0F,
    0x95, 0xC0, 0xC3,
];
const DEMO_CHECKER_DWORD_MASK: &str = "xx????xxxxxxxx????xxxxx";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DemoCheckerInfo {
    addr: usize,
    demo_off: u32,
    preset_off: u32,
    is_dword: bool,
}
type CtorUpsertDataFn = unsafe extern "thiscall" fn(*mut c_void) -> *mut c_void;
type CopyUpsertDataFn = unsafe extern "thiscall" fn(*mut c_void, *const c_void) -> *mut c_void;
type DtorUpsertDataFn = unsafe extern "thiscall" fn(*mut c_void);
type ResultExitUpdateFn = unsafe extern "thiscall" fn(*mut c_void);
type RequestSaveFn = unsafe extern "thiscall" fn(*mut c_void) -> u8;

struct RollbackState {
    syms: UpsertSymbols,
    snapshot: Option<Vec<u64>>,
}

static ROLLBACK: Mutex<Option<RollbackState>> = Mutex::new(None);
static RESULT_SETTLE_SUBSCRIBED: AtomicBool = AtomicBool::new(false);
static RESULT_EXIT_ADDR: AtomicUsize = AtomicUsize::new(0);
static RESULT_EXIT_ORIG: AtomicUsize = AtomicUsize::new(0);
static REQ_SAVE_ADDR: AtomicUsize = AtomicUsize::new(0);
static REQ_SAVE_ORIG: AtomicUsize = AtomicUsize::new(0);

static JUDGE_ADDR: AtomicUsize = AtomicUsize::new(0);
static ORIG_JUDGE: AtomicUsize = AtomicUsize::new(0);
static UPSERT_ADDR: AtomicUsize = AtomicUsize::new(0);
static ORIG_UPSERT: AtomicUsize = AtomicUsize::new(0);

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateThread(
        attrs: *const c_void,
        stack_size: usize,
        start: Option<unsafe extern "system" fn(*mut c_void) -> u32>,
        param: *const c_void,
        flags: u32,
        id: *mut u32,
    ) -> usize;
    pub fn Sleep(ms: u32);
}

#[link(name = "user32")]
extern "system" {
    pub fn GetAsyncKeyState(vkey: i32) -> i16;
}
const VK_HOME: i32 = 0x24;

pub fn init(api: &Api, hotkey: i32) {
    let _ = API_HANDLE.set(*api);
    HOTKEY.store(hotkey, Ordering::Relaxed);
    RUNNING.store(true, Ordering::Relaxed);

    let text_base = api.text_base();
    let text_size = api.text_size();
    let game_base = api.game_base();
    let game_size = api.game_size();
    if text_base == 0 || text_size == 0 || game_base == 0 || game_size == 0 {
        api.log_error("Autoplay init failed: invalid game module info");
        return;
    }

    let Some(checker) = find_demo_checker(api, text_base, text_size) else {
        api.log_error("Autoplay init failed: demo checker not found");
        return;
    };
    let demo_checker = checker.addr;
    DEMO_OFF.store(checker.demo_off, Ordering::Release);
    DEMO_IS_DWORD.store(checker.is_dword, Ordering::Release);
    PRESET_OFF.store(checker.preset_off, Ordering::Release);
    api.log_info(&format!(
        "Autoplay demo checker @ 0x{demo_checker:08X}, offsets +0x{:X}/+0x{:X}, dword={}",
        checker.demo_off, checker.preset_off, checker.is_dword
    ));

    let judge = find_judge_check(api, text_base, text_size);
    if judge == 0 {
        api.log_error("Autoplay init failed: JudgeTapChecker::check not found");
        return;
    }
    JUDGE_ADDR.store(judge, Ordering::Release);
    api.log_info(&format!("Autoplay JudgeTapChecker::check @ 0x{judge:08X}"));

    let state_ptr = find_state_ptr(api, text_base, text_size, checker, game_base, game_size);
    if state_ptr == 0 {
        api.log_error("Autoplay init failed: global game state pointer not found");
        return;
    }
    STATE_PTR.store(state_ptr, Ordering::Release);
    api.log_info(&format!("Autoplay game state ptr @ 0x{state_ptr:08X}"));

    let Some(trampoline) = api.hook_create(judge, hooked_judge_check as *const () as usize) else {
        api.log_error("Autoplay init failed: failed to create judge hook");
        return;
    };
    ORIG_JUDGE.store(trampoline, Ordering::Release);
    if !api.hook_enable(judge) {
        api.log_error("Autoplay init failed: failed to enable judge hook");
        return;
    }

    unsafe {
        CreateThread(
            ptr::null(),
            0,
            Some(demo_write_thread),
            ptr::null(),
            0,
            ptr::null_mut(),
        );
        CreateThread(
            ptr::null(),
            0,
            Some(hotkey_thread),
            ptr::null(),
            0,
            ptr::null_mut(),
        );
    }
    api.log_info(&format!(
        "Autoplay enabled: toggle with {}, writes demo/preset flag when on",
        hotkey_name(hotkey)
    ));
}

pub fn shutdown() {
    RUNNING.store(false, Ordering::Relaxed);
    ENABLED.store(false, Ordering::Relaxed);
    if let Some(api) = API_HANDLE.get() {
        let judge = JUDGE_ADDR.swap(0, Ordering::AcqRel);
        if judge != 0 {
            api.hook_disable(judge);
            api.hook_remove(judge);
        }
        api.log_info("Autoplay cleaned up");
    }
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn was_used() -> bool {
    TRACK_TAINTED.load(Ordering::Acquire)
}

pub fn is_track_tainted() -> bool {
    if TRACK_TAINTED.load(Ordering::Acquire) {
        return true;
    }
    if LEGACY_FALLBACK.load(Ordering::Acquire) && ENABLED.load(Ordering::Acquire) {
        return true;
    }
    has_pending_snapshot()
}

pub fn on_before_result_settle() {
    if has_pending_snapshot() {
        unsafe { restore_snapshot_only("before_next_settle") };
    }
    if ENABLED.load(Ordering::Acquire) {
        TRACK_TAINTED.store(true, Ordering::Release);
    }
    if !TRACK_TAINTED.load(Ordering::Acquire) {
        return;
    }
    unsafe { take_user_data_snapshot() };
}

fn reset_track_tainted() {
    TRACK_TAINTED.store(false, Ordering::Release);
}

fn has_pending_snapshot() -> bool {
    ROLLBACK
        .lock()
        .ok()
        .is_some_and(|guard| guard.as_ref().is_some_and(|st| st.snapshot.is_some()))
}

fn find_demo_checker(api: &Api, text_base: usize, text_size: u32) -> Option<DemoCheckerInfo> {
    let byte_addr = api.aob_scan(
        text_base,
        text_size,
        &DEMO_CHECKER_BYTE_SIG,
        DEMO_CHECKER_BYTE_MASK,
    );
    if byte_addr != 0 {
        let demo_off = read_u32(api, byte_addr.wrapping_add(2))?;
        let preset_off = read_u32(api, byte_addr.wrapping_add(11))?;
        return Some(DemoCheckerInfo {
            addr: byte_addr,
            demo_off,
            preset_off,
            is_dword: false,
        });
    }

    let dword_addr = api.aob_scan(
        text_base,
        text_size,
        &DEMO_CHECKER_DWORD_SIG,
        DEMO_CHECKER_DWORD_MASK,
    );
    if dword_addr != 0 {
        let demo_off = read_u32(api, dword_addr.wrapping_add(2))?;
        let preset_off = read_u32(api, dword_addr.wrapping_add(14))?;
        return Some(DemoCheckerInfo {
            addr: dword_addr,
            demo_off,
            preset_off,
            is_dword: true,
        });
    }

    None
}

fn find_judge_check(api: &Api, text_base: usize, text_size: u32) -> usize {
    let sig: [u8; 22] = [
        0xF3, 0x0F, 0x10, 0x41, 0x04, 0xF3, 0x0F, 0x10, 0x54, 0x24, 0x04, 0x0F, 0x2F, 0xC2, 0x76,
        0x00, 0x83, 0xC8, 0xFF, 0xC2, 0x08, 0x00,
    ];
    let found = api.aob_scan(text_base, text_size, &sig, "xxxxxxxxxxxxxxx?xxxxxx");
    if found == 0 {
        return 0;
    }
    for back in 1..0x200usize {
        let Some(addr) = found.checked_sub(back) else {
            break;
        };
        if addr < text_base {
            break;
        }
        let mut buf = [0u8; 5];
        if !api.mem_read(addr, &mut buf) {
            continue;
        }
        if buf[0] == 0x55 && buf[1] == 0x8B && buf[2] == 0xEC && buf[3] == 0x6A && buf[4] == 0xFF {
            return addr;
        }
        if buf[0] == 0x55 && buf[1] == 0x8B && buf[2] == 0xEC && buf[3] == 0x83 && buf[4] == 0xEC {
            return addr;
        }
    }
    found
}

fn find_state_ptr(
    api: &Api,
    text_base: usize,
    text_size: u32,
    checker: DemoCheckerInfo,
    game_base: usize,
    game_size: u32,
) -> usize {
    let mut text = vec![0; text_size as usize];
    if !api.mem_read(text_base, &mut text) {
        return 0;
    }
    let game_end = game_base.saturating_add(game_size as usize);

    if !checker.is_dword {
        let demo_checker = checker.addr;
        let demo_off = checker.demo_off;
        let demo_checker_end = demo_checker.wrapping_add(24);

        for i in 0..text.len().saturating_sub(7) {
            let addr = text_base.wrapping_add(i);
            if (demo_checker..demo_checker_end).contains(&addr) || text[i] != 0x80 {
                continue;
            }
            let modrm = text[i + 1];
            if !(0xB8..=0xBF).contains(&modrm) || modrm == 0xBC {
                continue;
            }
            if read_le_u32(&text, i + 2) != Some(demo_off) || text[i + 6] != 0 {
                continue;
            }

            let rm = (modrm & 7) as usize;
            let start = i.saturating_sub(300);
            for q in (start..i.saturating_sub(4)).rev() {
                if rm == 0 && text[q] == 0xA1 {
                    if let Some(target) = read_le_u32(&text, q + 1).map(|value| value as usize) {
                        if (game_base..game_end).contains(&target) {
                            return target;
                        }
                    }
                }
                if q + 6 <= text.len() && text[q] == 0x8B && text[q + 1] == ((rm << 3) | 0x05) as u8
                {
                    if let Some(target) = read_le_u32(&text, q + 2).map(|value| value as usize) {
                        if (game_base..game_end).contains(&target) {
                            return target;
                        }
                    }
                }
            }
        }
    }

    // 2.55 起直接调用或经 E9 thunk 调用 demo_checker，前条指令即 `mov ecx, [global_ptr]`
    find_state_ptr_by_callers(&text, text_base, checker.addr, game_base, game_end)
}

fn find_state_ptr_by_callers(
    text: &[u8],
    text_base: usize,
    demo_checker: usize,
    game_base: usize,
    game_end: usize,
) -> usize {
    for j in 6..text.len().saturating_sub(5) {
        if text[j] != 0xE8 {
            continue;
        }
        let Some(rel) = read_le_i32(text, j + 1) else {
            continue;
        };
        let call_target = text_base
            .wrapping_add(j)
            .wrapping_add(5)
            .wrapping_add_signed(rel as isize);
        let matched = call_target == demo_checker
            || jump_target(text, text_base, call_target) == Some(demo_checker);
        if !matched {
            continue;
        }
        if text[j - 6] == 0x8B && text[j - 5] == 0x0D {
            if let Some(target) = read_le_u32(text, j - 4).map(|value| value as usize) {
                if (game_base..game_end).contains(&target) {
                    return target;
                }
            }
        }
    }
    0
}

unsafe extern "fastcall" fn hooked_judge_check(
    ecx: *mut c_void,
    edx: *mut c_void,
    td: f32,
    input: u8,
) -> i32 {
    if ENABLED.load(Ordering::Relaxed) {
        TRACK_TAINTED.store(true, Ordering::Release);
        write_demo_flags();
    }

    let orig: unsafe extern "fastcall" fn(*mut c_void, *mut c_void, f32, u8) -> i32 =
        std::mem::transmute(ORIG_JUDGE.load(Ordering::Acquire));
    orig(ecx, edx, td, input)
}

unsafe extern "system" fn demo_write_thread(_: *mut c_void) -> u32 {
    let mut was_enabled = false;
    while RUNNING.load(Ordering::Relaxed) {
        let enabled = ENABLED.load(Ordering::Relaxed);
        if enabled {
            write_demo_flags();
            if !was_enabled {
                log_info("Autoplay ON: writing demo/preset flag");
            }
        } else if was_enabled {
            clear_demo_flag();
            log_info("Autoplay OFF");
        }
        was_enabled = enabled;
        Sleep(16);
    }
    clear_demo_flag();
    0
}

unsafe extern "system" fn hotkey_thread(_: *mut c_void) -> u32 {
    while RUNNING.load(Ordering::Relaxed) {
        if GetAsyncKeyState(HOTKEY.load(Ordering::Relaxed)) & 1 != 0 {
            let new_state = !ENABLED.load(Ordering::Relaxed);
            ENABLED.store(new_state, Ordering::Relaxed);
            if new_state && LEGACY_FALLBACK.load(Ordering::Acquire) {
                TRACK_TAINTED.store(true, Ordering::Release);
            }
        }
        Sleep(50);
    }
    0
}

fn write_demo_flags() {
    let Some(api) = API_HANDLE.get() else {
        return;
    };
    let Some(state) = read_usize(api, STATE_PTR.load(Ordering::Acquire)) else {
        return;
    };
    if state == 0 {
        return;
    }
    let demo_off = DEMO_OFF.load(Ordering::Acquire) as usize;
    let preset_off = PRESET_OFF.load(Ordering::Acquire) as usize;
    if DEMO_IS_DWORD.load(Ordering::Acquire) {
        let _ = api.mem_write(state.wrapping_add(demo_off), &1u32.to_le_bytes());
    } else {
        let _ = api.mem_write(state.wrapping_add(demo_off), &[1]);
    }
    let _ = api.mem_write(state.wrapping_add(preset_off), &1u32.to_le_bytes());
}

fn clear_demo_flag() {
    let Some(api) = API_HANDLE.get() else {
        return;
    };
    let Some(state) = read_usize(api, STATE_PTR.load(Ordering::Acquire)) else {
        return;
    };
    if state != 0 {
        let address = state.wrapping_add(DEMO_OFF.load(Ordering::Acquire) as usize);
        if DEMO_IS_DWORD.load(Ordering::Acquire) {
            let _ = api.mem_write(address, &0u32.to_le_bytes());
        } else {
            let _ = api.mem_write(address, &[0]);
        }
    }
}

pub fn init_upload_guard(api: &Api) {
    let _ = API_HANDLE.set(*api);

    match upsert_symbols::get_or_discover(api) {
        Ok(syms) => match install_per_track_rollback(api, syms) {
            Ok(()) => {
                api.log_info(&format!(
                    concat!(
                        "Autoplay per-track rollback enabled: settle=0x{:08X}, exit=0x{:08X}, ",
                        "req_save=0x{:08X}, ctor=0x{:08X}, copy=0x{:08X}, dtor=0x{:08X}, ",
                        "udm=0x{:08X}+0x{:X}"
                    ),
                    syms.result_settle_enter,
                    syms.result_exit_update,
                    syms.req_save,
                    syms.ctor_upsert_data,
                    syms.copy_upsert_data,
                    syms.dtor_upsert_data,
                    syms.g_udm_ptr,
                    syms.user_data_off,
                ));
                return;
            }
            Err(err) => {
                api.log_warn(&format!(
                    "Autoplay per-track rollback hook failed ({err}), falling back to legacy upload guard"
                ));
                cleanup_per_track_rollback(api);
            }
        },
        Err(err) => {
            api.log_warn(&format!(
                "Autoplay per-track rollback symbols unavailable ({err}), falling back to legacy upload guard"
            ));
        }
    }

    init_legacy_upload_guard(api);
}

fn install_per_track_rollback(api: &Api, syms: UpsertSymbols) -> Result<(), String> {
    if let Ok(mut guard) = ROLLBACK.lock() {
        *guard = Some(RollbackState {
            syms,
            snapshot: None,
        });
    }

    install_guard_hook(
        api,
        syms.result_exit_update,
        hooked_result_exit_update as *const () as usize,
        &RESULT_EXIT_ADDR,
        &RESULT_EXIT_ORIG,
        "PlayMusicResult::State1Update",
    )?;
    install_guard_hook(
        api,
        syms.req_save,
        hooked_request_save as *const () as usize,
        &REQ_SAVE_ADDR,
        &REQ_SAVE_ORIG,
        "UserDataManager::Impl::requestSave",
    )?;
    upsert_symbols::acquire_result_settle_hook(api, syms)?;
    RESULT_SETTLE_SUBSCRIBED.store(true, Ordering::Release);
    Ok(())
}

fn install_guard_hook(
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

fn remove_guard_hook(api: &Api, target_slot: &AtomicUsize, orig_slot: &AtomicUsize) {
    let target = target_slot.swap(0, Ordering::AcqRel);
    if target != 0 {
        api.hook_disable(target);
        api.hook_remove(target);
    }
    orig_slot.store(0, Ordering::Release);
}

fn cleanup_per_track_rollback(api: &Api) {
    if RESULT_SETTLE_SUBSCRIBED.swap(false, Ordering::AcqRel) {
        upsert_symbols::release_result_settle_hook(api);
    }
    remove_guard_hook(api, &REQ_SAVE_ADDR, &REQ_SAVE_ORIG);
    remove_guard_hook(api, &RESULT_EXIT_ADDR, &RESULT_EXIT_ORIG);
    if let Ok(mut guard) = ROLLBACK.lock() {
        *guard = None;
    }
}

fn init_legacy_upload_guard(api: &Api) {
    let upsert = find_upsert_function(
        api,
        api.text_base(),
        api.text_size(),
        api.game_base(),
        api.game_size(),
    );
    if upsert == 0 {
        api.log_warn("Autoplay upload guard init failed: UpsertUserAll not found, scores may upload during autoplay");
        return;
    }

    let Some(trampoline) = api.hook_create(upsert, hooked_upsert as *const () as usize) else {
        api.log_warn("Autoplay upload guard init failed: failed to create UpsertUserAll hook");
        return;
    };
    if !api.hook_enable(upsert) {
        api.hook_remove(upsert);
        api.log_warn("Autoplay upload guard init failed: failed to enable UpsertUserAll hook");
        return;
    }

    UPSERT_ADDR.store(upsert, Ordering::Release);
    ORIG_UPSERT.store(trampoline, Ordering::Release);
    LEGACY_FALLBACK.store(true, Ordering::Release);
    api.log_info(&format!(
        "Autoplay legacy upload guard enabled: UpsertUserAll @ 0x{upsert:08X}, scores blocked during autoplay"
    ));
}

pub fn shutdown_upload_guard() {
    if let Some(api) = API_HANDLE.get() {
        cleanup_per_track_rollback(api);
        remove_guard_hook(api, &UPSERT_ADDR, &ORIG_UPSERT);
        api.log_info("Autoplay upload guard cleaned up");
    }
    LEGACY_FALLBACK.store(false, Ordering::Release);
    reset_track_tainted();
}

unsafe fn take_user_data_snapshot() {
    let syms = match ROLLBACK.lock() {
        Ok(guard) => match guard.as_ref() {
            Some(st) => st.syms,
            None => return,
        },
        Err(_) => return,
    };

    let Some(user_data_ptr) = upsert_symbols::resolve_user_data_ptr(syms) else {
        return;
    };

    // 8 字节对齐缓冲，容纳 UpsertUserAllData 深拷贝快照
    let words = syms.upsert_buf_size.div_ceil(8);
    let mut buf = vec![0u64; words];
    let buf_ptr = buf.as_mut_ptr().cast::<c_void>();

    let ctor: CtorUpsertDataFn = std::mem::transmute(syms.ctor_upsert_data);
    let copy: CopyUpsertDataFn = std::mem::transmute(syms.copy_upsert_data);
    ctor(buf_ptr);
    copy(buf_ptr, user_data_ptr.cast_const());

    let prev = match ROLLBACK.lock() {
        Ok(mut guard) => {
            if let Some(st) = guard.as_mut() {
                st.snapshot.replace(buf)
            } else {
                Some(buf)
            }
        }
        Err(_) => Some(buf),
    };

    if let Some(mut old_buf) = prev {
        let dtor: DtorUpsertDataFn = std::mem::transmute(syms.dtor_upsert_data);
        dtor(old_buf.as_mut_ptr().cast::<c_void>());
    }

    log_info("Autoplay: snapshotted UserData before tainted track settlement");
}

unsafe fn restore_snapshot_only(reason: &str) {
    let taken = match ROLLBACK.lock() {
        Ok(mut guard) => guard
            .as_mut()
            .and_then(|st| st.snapshot.take().map(|buf| (st.syms, buf))),
        Err(_) => None,
    };

    let Some((syms, mut buf)) = taken else {
        return;
    };

    if let Some(user_data_ptr) = upsert_symbols::resolve_user_data_ptr(syms) {
        let copy: CopyUpsertDataFn = std::mem::transmute(syms.copy_upsert_data);
        copy(user_data_ptr, buf.as_ptr().cast::<c_void>());
        log_info(&format!(
            "Autoplay: rolled back tainted track UserData ({reason})"
        ));
    }

    let dtor: DtorUpsertDataFn = std::mem::transmute(syms.dtor_upsert_data);
    dtor(buf.as_mut_ptr().cast::<c_void>());
}

unsafe fn restore_and_clear_track(reason: &str) {
    restore_snapshot_only(reason);
    reset_track_tainted();
}

unsafe extern "fastcall" fn hooked_result_exit_update(this: *mut c_void, _edx: *mut c_void) {
    let orig_addr = RESULT_EXIT_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return;
    }
    let orig: ResultExitUpdateFn = std::mem::transmute(orig_addr);
    orig(this);

    // StateMachine 待切状态位于 +0x14，为 2 时 PlayMusicResultAllObject 与结算 UI 已全部停止
    let next_state = *(this.cast::<u8>().add(0x14) as *const u32);
    if next_state == 2 {
        restore_and_clear_track("result_exit");
    }
}

unsafe extern "fastcall" fn hooked_request_save(this: *mut c_void, _edx: *mut c_void) -> u8 {
    restore_and_clear_track("request_save");

    let orig_addr = REQ_SAVE_ORIG.load(Ordering::Acquire);
    if orig_addr == 0 {
        return 0;
    }
    let orig: RequestSaveFn = std::mem::transmute(orig_addr);
    orig(this)
}

unsafe extern "C" fn hooked_upsert(a: *mut c_void, b: *mut c_void, c: *mut c_void) {
    if is_enabled() || was_used() {
        if let Some(api) = API_HANDLE.get() {
            api.log_info("Autoplay upload guard: upload blocked because autoplay was used");
        }
        reset_track_tainted();
        return;
    }

    let orig: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
        std::mem::transmute(ORIG_UPSERT.load(Ordering::Acquire));
    orig(a, b, c);
}

fn find_upsert_function(
    api: &Api,
    text_base: usize,
    text_size: u32,
    module_base: usize,
    module_size: u32,
) -> usize {
    let str_addr = api.aob_scan(
        module_base,
        module_size,
        b"upsertUserAll\0",
        "xxxxxxxxxxxxxx",
    );
    if str_addr == 0 {
        return 0;
    }

    let mut push_pattern = [0u8; 5];
    push_pattern[0] = 0x68;
    push_pattern[1..5].copy_from_slice(&(str_addr as u32).to_le_bytes());
    let push_site = api.aob_scan(text_base, text_size, &push_pattern, "xxxxx");
    if push_site == 0 {
        return 0;
    }

    let mut text = vec![0; text_size as usize];
    if !api.mem_read(text_base, &mut text) {
        return 0;
    }
    let Some(push_offset) = push_site.checked_sub(text_base) else {
        return 0;
    };

    for back in 1..0x200usize {
        let Some(q) = push_offset.checked_sub(back) else {
            break;
        };
        if q + 5 > text.len() {
            continue;
        }
        if text[q..q + 5] == [0x55, 0x8B, 0xEC, 0x6A, 0xFF] {
            let data_builder = text_base.wrapping_add(q);
            return find_caller_function(&text, text_base, data_builder).unwrap_or(0);
        }
    }
    0
}

fn find_caller_function(text: &[u8], text_base: usize, data_builder: usize) -> Option<usize> {
    for j in 0..text.len().saturating_sub(5) {
        if text[j] != 0xE8 {
            continue;
        }
        let rel = read_le_i32(text, j + 1)?;
        let call_target = text_base
            .wrapping_add(j)
            .wrapping_add(5)
            .wrapping_add(rel as usize);
        let matched = call_target == data_builder
            || jump_target(text, text_base, call_target) == Some(data_builder);
        if !matched {
            continue;
        }

        for back in 1..0x200usize {
            let Some(f) = j.checked_sub(back) else {
                break;
            };
            if f + 5 <= text.len() && text[f..f + 5] == [0x55, 0x8B, 0xEC, 0x6A, 0xFF] {
                return Some(text_base.wrapping_add(f));
            }
        }
    }
    None
}

fn jump_target(text: &[u8], text_base: usize, target: usize) -> Option<usize> {
    let offset = target.checked_sub(text_base)?;
    let end = offset.checked_add(5)?;
    if end > text.len() || text[offset] != 0xE9 {
        return None;
    }
    let rel = read_le_i32(text, offset.checked_add(1)?)?;
    Some(target.wrapping_add(5).wrapping_add_signed(rel as isize))
}

fn hotkey_name(vk: i32) -> String {
    match vk {
        VK_HOME => "Home".to_owned(),
        0x21 => "PageUp".to_owned(),
        0x22 => "PageDown".to_owned(),
        0x23 => "End".to_owned(),
        0x2D => "Insert".to_owned(),
        0x2E => "Delete".to_owned(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk as u32).unwrap_or('?').to_string(),
        _ => format!("VK 0x{vk:02X}"),
    }
}

fn read_u32(api: &Api, addr: usize) -> Option<u32> {
    let mut bytes = [0; 4];
    api.mem_read(addr, &mut bytes)
        .then(|| u32::from_le_bytes(bytes))
}

fn read_usize(api: &Api, addr: usize) -> Option<usize> {
    let mut bytes = [0; std::mem::size_of::<usize>()];
    api.mem_read(addr, &mut bytes)
        .then(|| usize::from_le_bytes(bytes))
}

fn read_le_u32(buf: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_le_i32(buf: &[u8], offset: usize) -> Option<i32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

fn log_info(message: &str) {
    if let Some(api) = API_HANDLE.get() {
        api.log_info(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches_aob(bytes: &[u8], pattern: &[u8], mask: &str) -> bool {
        bytes.len() == pattern.len()
            && pattern.len() == mask.len()
            && bytes.iter().zip(pattern.iter().zip(mask.as_bytes())).all(
                |(actual, (expected, kind))| *kind != b'?' && *actual == *expected || *kind == b'?',
            )
    }

    #[test]
    fn demo_checker_dword_signature_matches_255_layout_and_offsets() {
        assert_eq!(DEMO_CHECKER_BYTE_SIG.len(), DEMO_CHECKER_BYTE_MASK.len());
        assert_eq!(DEMO_CHECKER_DWORD_SIG.len(), DEMO_CHECKER_DWORD_MASK.len());

        // 2.55 demo_checker (rva 0x754160) 真实机器码
        let bytes_255 = [
            0x83, 0xB9, 0xD0, 0x02, 0x00, 0x00, 0x00, 0x75, 0x03, 0x32, 0xC0, 0xC3, 0x83, 0xB9,
            0x60, 0x03, 0x00, 0x00, 0x00, 0x0F, 0x95, 0xC0, 0xC3,
        ];
        assert!(matches_aob(
            &bytes_255,
            &DEMO_CHECKER_DWORD_SIG,
            DEMO_CHECKER_DWORD_MASK
        ));
        assert_eq!(read_le_u32(&bytes_255, 2), Some(0x2D0));
        assert_eq!(read_le_u32(&bytes_255, 14), Some(0x360));
    }

    #[test]
    fn find_state_ptr_by_callers_resolves_direct_and_thunk_calls() {
        let text_base = 0x0040_1000usize;
        let game_base = 0x0040_0000usize;
        let game_end = 0x0200_0000usize;
        let target_ptr = 0x01D0_A984u32;

        // 场景 A: 经由 E9 thunk 跳转到 demo_checker
        let mut text = vec![0x90u8; 0x200];
        let thunk_off = 0x20usize;
        let checker_off = 0x100usize;
        let demo_checker = text_base + checker_off;
        let rel_thunk = (demo_checker as isize - (text_base + thunk_off + 5) as isize) as i32;
        text[thunk_off] = 0xE9;
        text[thunk_off + 1..thunk_off + 5].copy_from_slice(&rel_thunk.to_le_bytes());

        let caller_off = 0x80usize;
        text[caller_off - 6..caller_off - 4].copy_from_slice(&[0x8B, 0x0D]);
        text[caller_off - 4..caller_off].copy_from_slice(&target_ptr.to_le_bytes());
        let rel_call =
            ((text_base + thunk_off) as isize - (text_base + caller_off + 5) as isize) as i32;
        text[caller_off] = 0xE8;
        text[caller_off + 1..caller_off + 5].copy_from_slice(&rel_call.to_le_bytes());

        assert_eq!(
            find_state_ptr_by_callers(&text, text_base, demo_checker, game_base, game_end),
            target_ptr as usize
        );

        // 场景 B: 无 thunk，直接 E8 调用 demo_checker（含负向相对偏移）
        let mut direct_text = vec![0x90u8; 0x200];
        let checker_off2 = 0x40usize;
        let caller_off2 = 0x100usize;
        let demo_checker2 = text_base + checker_off2;
        direct_text[caller_off2 - 6..caller_off2 - 4].copy_from_slice(&[0x8B, 0x0D]);
        direct_text[caller_off2 - 4..caller_off2].copy_from_slice(&target_ptr.to_le_bytes());
        let rel_direct = (demo_checker2 as isize - (text_base + caller_off2 + 5) as isize) as i32;
        direct_text[caller_off2] = 0xE8;
        direct_text[caller_off2 + 1..caller_off2 + 5].copy_from_slice(&rel_direct.to_le_bytes());

        assert_eq!(
            find_state_ptr_by_callers(&direct_text, text_base, demo_checker2, game_base, game_end),
            target_ptr as usize
        );
    }
}
