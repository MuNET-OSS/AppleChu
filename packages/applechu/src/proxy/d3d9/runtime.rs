use super::*;
use std::time::Duration;

static OCCLUDED: AtomicBool = AtomicBool::new(false);
static LAST_EX_WARN_QPC: AtomicUsize = AtomicUsize::new(0);

pub(super) unsafe extern "system" fn hooked_present(
    this: *mut c_void,
    source_rect: *const c_void,
    dest_rect: *const c_void,
    dest_window_override: usize,
    dirty_region: *const c_void,
) -> i32 {
    frame_lock_wait();
    run_present_callbacks(this);

    let mut scaled_src = high_res::D3dWinRect::default();
    let source_rect = high_res::scale_rect_if_active(source_rect, &mut scaled_src);

    if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
        return present_ex(
            this,
            source_rect,
            dest_rect,
            dest_window_override,
            dirty_region,
        );
    }

    let addr = ORIGINAL_PRESENT.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_DEVICELOST;
    }
    let original: PresentFn = std::mem::transmute(addr);
    let result = original(
        this,
        source_rect,
        dest_rect,
        dest_window_override,
        dirty_region,
    );
    if result == D3DERR_DEVICELOST {
        recover_device(this);
    }
    result
}

unsafe fn present_ex(
    this: *mut c_void,
    source_rect: *const c_void,
    dest_rect: *const c_void,
    dest_window_override: usize,
    dirty_region: *const c_void,
) -> i32 {
    let present_ex_addr = ORIGINAL_PRESENT_EX.load(Ordering::SeqCst);
    let result = if present_ex_addr != 0 {
        let original: PresentExFn = std::mem::transmute(present_ex_addr);
        original(
            this,
            source_rect,
            dest_rect,
            dest_window_override,
            dirty_region,
            0,
        )
    } else {
        let addr = ORIGINAL_PRESENT.load(Ordering::SeqCst);
        if addr == 0 {
            return D3D_OK;
        }
        let original: PresentFn = std::mem::transmute(addr);
        original(
            this,
            source_rect,
            dest_rect,
            dest_window_override,
            dirty_region,
        )
    };

    // chusanApp.exe 严格按 hr == 0 判定 Present 成功，S_PRESENT_* 也必须吞掉并返回 D3D_OK
    match result {
        D3D_OK => {
            if OCCLUDED.swap(false, Ordering::AcqRel) {
                log_info("D3D9Ex: window restored from occluded state");
            }
            D3D_OK
        }
        S_PRESENT_OCCLUDED => {
            if !OCCLUDED.swap(true, Ordering::AcqRel) {
                log_info("D3D9Ex: display occluded (Alt+Tab / minimized)");
            }
            std::thread::sleep(Duration::from_millis(8));
            D3D_OK
        }
        S_PRESENT_MODE_CHANGED => {
            log_info("D3D9Ex: S_PRESENT_MODE_CHANGED, attempting ResetEx");
            let _ = reset_ex_with_saved_params(this);
            D3D_OK
        }
        D3DERR_DEVICEHUNG | D3DERR_DEVICELOST | D3DERR_DEVICENOTRESET => {
            log_warn_throttled(&format!(
                "D3D9Ex: PresentEx returned 0x{:08X}; checking device state",
                result as u32
            ));
            let check_addr = ORIGINAL_CHECK_DEVICE_STATE.load(Ordering::SeqCst);
            if check_addr != 0 {
                let check: CheckDeviceStateFn = std::mem::transmute(check_addr);
                let state = check(this, GAME_HWND.load(Ordering::SeqCst));
                if state == S_PRESENT_OCCLUDED {
                    if !OCCLUDED.swap(true, Ordering::AcqRel) {
                        log_info("D3D9Ex: display occluded (via CheckDeviceState)");
                    }
                    std::thread::sleep(Duration::from_millis(8));
                    return D3D_OK;
                }
            }
            let _ = reset_ex_with_saved_params(this);
            D3D_OK
        }
        D3DERR_DEVICEREMOVED => {
            log_error("D3D9Ex: D3DERR_DEVICEREMOVED");
            result
        }
        other => {
            log_warn_throttled(&format!(
                "D3D9Ex: unexpected PresentEx result 0x{:08X}",
                other as u32
            ));
            D3D_OK
        }
    }
}

unsafe fn reset_ex_with_saved_params(device: *mut c_void) -> i32 {
    let reset_ex_addr = ORIGINAL_RESET_EX.load(Ordering::SeqCst);
    if reset_ex_addr == 0 {
        return D3DERR_DEVICENOTRESET;
    }
    let Some(mut params) = SAVED_PRESENT_PARAMS.lock().ok().and_then(|g| *g) else {
        log_warn("D3D9Ex: ResetEx skipped because no saved presentation parameters exist");
        return D3DERR_DEVICENOTRESET;
    };
    let mut mode_ex = SAVED_DISPLAY_MODE_EX.lock().ok().and_then(|g| *g);
    let mode_ptr = if params.windowed == 0 {
        mode_ex
            .as_mut()
            .map_or(std::ptr::null_mut(), |m| m as *mut D3dDisplayModeEx)
    } else {
        std::ptr::null_mut()
    };

    run_reset_callbacks(device, 0);
    let reset_ex: ResetExFn = std::mem::transmute(reset_ex_addr);
    let hr = reset_ex(device, &mut params, mode_ptr);
    if hr == D3D_OK {
        high_res::on_device_reset();
        run_reset_callbacks(device, 1);
        log_info("D3D9Ex: ResetEx succeeded");
    } else {
        log_warn_throttled(&format!("D3D9Ex: ResetEx failed (hr=0x{:08X})", hr as u32));
    }
    hr
}

fn log_warn_throttled(msg: &str) {
    let freq = QPC_FREQ.load(Ordering::Relaxed) as u64;
    if freq == 0 {
        log_warn(msg);
        return;
    }
    let mut now = 0i64;
    unsafe {
        QueryPerformanceCounter(&mut now);
    }
    let now = now as u64;
    let last = LAST_EX_WARN_QPC.load(Ordering::Relaxed) as u64;
    // 最快每秒打印一次，避免设备异常时刷爆日志
    if last == 0 || now.wrapping_sub(last) >= freq {
        LAST_EX_WARN_QPC.store(now as usize, Ordering::Relaxed);
        log_warn(msg);
    }
}

pub(super) unsafe extern "system" fn hooked_end_scene(this: *mut c_void) -> i32 {
    let addr = ORIGINAL_END_SCENE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3D_OK;
    }
    let original: EndSceneFn = std::mem::transmute(addr);
    original(this)
}

pub(super) unsafe extern "system" fn hooked_reset(
    this: *mut c_void,
    presentation_parameters: *mut c_void,
) -> i32 {
    if !presentation_parameters.is_null() {
        PRESENTATION_PARAMETERS.store(presentation_parameters as usize, Ordering::SeqCst);
        let params_mut = &mut *(presentation_parameters as *mut D3dPresentParameters);
        if WINDOWED_MODE.load(Ordering::SeqCst) {
            params_mut.force_windowed();
        }
        if high_res::is_active() {
            high_res::scale_target_size(
                &mut params_mut.back_buffer_width,
                &mut params_mut.back_buffer_height,
            );
        }
        if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
            let params = *params_mut;
            if let Ok(mut guard) = SAVED_PRESENT_PARAMS.lock() {
                *guard = Some(params);
            }
            if params.windowed == 0 {
                if let Ok(mut guard) = SAVED_DISPLAY_MODE_EX.lock() {
                    let prev_hz = guard.map(|m| m.refresh_rate).unwrap_or(0);
                    let hz = if params.full_screen_refresh_rate_in_hz != 0 {
                        params.full_screen_refresh_rate_in_hz
                    } else {
                        prev_hz
                    };
                    *guard = Some(D3dDisplayModeEx {
                        size: std::mem::size_of::<D3dDisplayModeEx>() as u32,
                        width: params.back_buffer_width,
                        height: params.back_buffer_height,
                        refresh_rate: hz,
                        format: params.back_buffer_format,
                        scan_line_ordering: D3DSCANLINEORDERING_PROGRESSIVE,
                    });
                }
            }
        }
    }
    run_reset_callbacks(this, 0);

    if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
        let reset_ex_addr = ORIGINAL_RESET_EX.load(Ordering::SeqCst);
        if reset_ex_addr != 0 {
            let params_ptr = presentation_parameters as *mut D3dPresentParameters;
            let mut mode_ex = if !params_ptr.is_null() && (*params_ptr).windowed == 0 {
                SAVED_DISPLAY_MODE_EX.lock().ok().and_then(|g| *g)
            } else {
                None
            };
            let mode_ptr = mode_ex
                .as_mut()
                .map_or(std::ptr::null_mut(), |m| m as *mut D3dDisplayModeEx);
            let reset_ex: ResetExFn = std::mem::transmute(reset_ex_addr);
            let result = reset_ex(this, params_ptr, mode_ptr);
            if result == D3D_OK {
                high_res::on_device_reset();
                run_reset_callbacks(this, 1);
            }
            return result;
        }
    }

    let addr = ORIGINAL_RESET.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_DEVICELOST;
    }
    let original: ResetFn = std::mem::transmute(addr);
    let result = original(this, presentation_parameters);
    if result == D3D_OK {
        high_res::on_device_reset();
        run_reset_callbacks(this, 1);
    }
    result
}

unsafe fn recover_device(device: *mut c_void) {
    if device.is_null() || RECOVERING.swap(true, Ordering::SeqCst) {
        return;
    }
    log_info("D3D9 device lost; waiting for recovery");

    let test_addr = ORIGINAL_TEST_COOPERATIVE_LEVEL.load(Ordering::SeqCst);
    let reset_addr = ORIGINAL_RESET.load(Ordering::SeqCst);

    for _ in 0..MAX_RECOVERY_ATTEMPTS {
        let state = if test_addr != 0 {
            let test: TestCooperativeLevelFn = std::mem::transmute(test_addr);
            test(device)
        } else {
            D3DERR_DEVICELOST
        };

        if state == D3DERR_DEVICENOTRESET {
            let params = PRESENTATION_PARAMETERS.load(Ordering::SeqCst) as *mut c_void;
            if !params.is_null() && reset_addr != 0 {
                run_reset_callbacks(device, 0);
                let reset: ResetFn = std::mem::transmute(reset_addr);
                if reset(device, params) == D3D_OK {
                    high_res::on_device_reset();
                    run_reset_callbacks(device, 1);
                    log_info("D3D9 device recovered");
                } else {
                    log_warn("D3D9 device recovery failed");
                }
            }
            break;
        }

        if state == D3D_OK {
            break;
        }

        std::thread::sleep(std::time::Duration::from_millis(RECOVERY_WAIT_MS));
    }

    RECOVERING.store(false, Ordering::SeqCst);
}

unsafe fn run_present_callbacks(device: *mut c_void) {
    for slot in &PRESENT_CALLBACKS {
        let addr = slot.load(Ordering::SeqCst);
        if addr != 0 {
            let cb: ChuModPresentCallback = std::mem::transmute(addr);
            cb(device);
        }
    }
}

unsafe fn run_reset_callbacks(device: *mut c_void, phase: u32) {
    for slot in &RESET_CALLBACKS {
        let addr = slot.load(Ordering::SeqCst);
        if addr != 0 {
            let cb: ChuModResetCallback = std::mem::transmute(addr);
            cb(device, phase);
        }
    }
}

unsafe fn frame_lock_wait() {
    let fps = FRAME_LOCK_FPS.load(Ordering::SeqCst);
    let freq = QPC_FREQ.load(Ordering::SeqCst) as u64;
    if fps == 0 || freq == 0 {
        return;
    }
    let target_interval = freq / fps as u64;
    let last = LAST_FRAME_QPC.load(Ordering::SeqCst) as u64;
    loop {
        let mut now = 0i64;
        QueryPerformanceCounter(&mut now);
        let now = now as u64;
        if now.wrapping_sub(last) >= target_interval {
            LAST_FRAME_QPC.store(now as usize, Ordering::SeqCst);
            return;
        }
        std::hint::spin_loop();
    }
}

pub unsafe extern "C" fn api_register_present_callback(
    callback: Option<ChuModPresentCallback>,
) -> i32 {
    let Some(cb) = callback else { return -1 };
    let value = cb as usize;
    for slot in &PRESENT_CALLBACKS {
        if slot
            .compare_exchange(0, value, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return 0;
        }
    }
    -1
}

pub unsafe extern "C" fn api_register_reset_callback(callback: Option<ChuModResetCallback>) -> i32 {
    let Some(cb) = callback else { return -1 };
    let value = cb as usize;
    for slot in &RESET_CALLBACKS {
        if slot
            .compare_exchange(0, value, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return 0;
        }
    }
    -1
}

pub unsafe extern "C" fn api_set_frame_lock(fps: u32) -> i32 {
    FRAME_LOCK_FPS.store(fps, Ordering::SeqCst);
    0
}

pub unsafe extern "C" fn api_get_d3d9_device() -> *mut c_void {
    DEVICE_PTR.load(Ordering::SeqCst) as *mut c_void
}

pub unsafe extern "C" fn api_get_game_hwnd() -> usize {
    GAME_HWND.load(Ordering::SeqCst)
}
