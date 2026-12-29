use super::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

const D3DCREATE_PUREDEVICE: u32 = 0x0000_0010;

fn sanitize_behavior_flags(behavior_flags: u32) -> u32 {
    // 移除 PUREDEVICE 以允许 OSD 与外部 Mod 使用 StateBlock 保存和恢复渲染状态
    behavior_flags & !D3DCREATE_PUREDEVICE
}

fn build_fullscreen_display_mode_ex(
    params: &D3dPresentParameters,
    queried_refresh_rate: u32,
) -> Option<D3dDisplayModeEx> {
    if params.windowed != 0 {
        return None;
    }
    let refresh_rate = if params.full_screen_refresh_rate_in_hz != 0 {
        params.full_screen_refresh_rate_in_hz
    } else {
        queried_refresh_rate
    };
    Some(D3dDisplayModeEx {
        size: std::mem::size_of::<D3dDisplayModeEx>() as u32,
        width: params.back_buffer_width,
        height: params.back_buffer_height,
        refresh_rate,
        format: params.back_buffer_format,
        scan_line_ordering: D3DSCANLINEORDERING_PROGRESSIVE,
    })
}

pub unsafe fn install_early(game_base: usize) {
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }

    let mut freq = 0i64;
    QueryPerformanceFrequency(&mut freq);
    QPC_FREQ.store(freq as usize, Ordering::SeqCst);

    match hook_iat(
        game_base,
        D3D9_DLL_NAME,
        DIRECT3D_CREATE9_NAME,
        hooked_direct3d_create9 as *const (),
    ) {
        Some(original) => {
            ORIGINAL_DIRECT3D_CREATE9.store(original as usize, Ordering::SeqCst);
            log_info("D3D9 entry hook installed");
        }
        None => {
            HOOK_INSTALLED.store(false, Ordering::SeqCst);
            log_warn("Direct3DCreate9 was not found; D3D9 compatibility was skipped");
        }
    }
}

unsafe fn try_create_d3d9ex(sdk_version: u32) -> *mut c_void {
    let module = GetModuleHandleA(c"d3d9.dll".as_ptr().cast());
    if module.is_null() {
        log_warn("D3D9Ex: d3d9.dll module handle was null; falling back to D3D9");
        return std::ptr::null_mut();
    }
    let Some(proc_addr) = GetProcAddress(module, c"Direct3DCreate9Ex".as_ptr().cast()) else {
        log_warn("D3D9Ex: Direct3DCreate9Ex export was not found; falling back to D3D9");
        return std::ptr::null_mut();
    };
    let create_ex: Direct3DCreate9ExFn = std::mem::transmute(proc_addr);
    let mut d3d9ex: *mut c_void = std::ptr::null_mut();
    let hr = create_ex(sdk_version, &mut d3d9ex);
    if hr < 0 || d3d9ex.is_null() {
        log_warn(&format!(
            "D3D9Ex: Direct3DCreate9Ex failed (hr=0x{:08X}); falling back to D3D9",
            hr as u32
        ));
        return std::ptr::null_mut();
    }
    d3d9ex
}

unsafe extern "system" fn hooked_direct3d_create9(sdk_version: u32) -> *mut c_void {
    if D3D9EX_ENABLED.load(Ordering::SeqCst) {
        let d3d9ex = try_create_d3d9ex(sdk_version);
        if !d3d9ex.is_null() {
            D3D9EX_ACTIVE.store(true, Ordering::SeqCst);
            log_info("D3D9Ex: Direct3DCreate9Ex initialized");
            hook_create_device(d3d9ex);
            return d3d9ex;
        }
        D3D9EX_ACTIVE.store(false, Ordering::SeqCst);
    }

    let addr = ORIGINAL_DIRECT3D_CREATE9.load(Ordering::SeqCst);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let original: Direct3DCreate9Fn = std::mem::transmute(addr);
    let d3d = original(sdk_version);
    if !d3d.is_null() {
        hook_create_device(d3d);
    }
    d3d
}

unsafe fn hook_create_device(d3d: *mut c_void) {
    if ORIGINAL_CREATE_DEVICE.load(Ordering::SeqCst) != 0 {
        return;
    }
    let slot = vtable_slot(d3d, D3D9_CREATE_DEVICE_INDEX);
    if slot.is_null() {
        return;
    }
    let current = *slot;
    let detour = hooked_create_device as *const () as usize;
    if current == detour {
        return;
    }
    if patch_slot(slot, detour) {
        ORIGINAL_CREATE_DEVICE.store(current, Ordering::SeqCst);
        log_info("D3D9 device creation hook installed");
    } else {
        log_warn("Failed to install the D3D9 device creation hook");
    }
}

unsafe fn query_adapter_refresh_rate(d3d: *mut c_void, adapter: u32) -> u32 {
    if d3d.is_null() {
        return 0;
    }
    let slot = vtable_slot(d3d, D3D9_GET_ADAPTER_DISPLAY_MODE_INDEX);
    if slot.is_null() || *slot == 0 {
        return 0;
    }
    let get_mode: GetAdapterDisplayModeFn = std::mem::transmute(*slot);
    let mut mode = D3dDisplayMode::default();
    if get_mode(d3d, adapter, &mut mode) >= 0 {
        mode.refresh_rate
    } else {
        0
    }
}

unsafe fn create_device_attempt(
    this: *mut c_void,
    orig_create_device: usize,
    adapter: u32,
    device_type: u32,
    focus_window: usize,
    behavior_flags: u32,
    presentation_parameters: *mut D3dPresentParameters,
    returned_device_interface: *mut *mut c_void,
) -> i32 {
    if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
        let mut mode_ex = if let Some(params) = unsafe { presentation_parameters.as_ref() } {
            if let Ok(mut guard) = SAVED_PRESENT_PARAMS.lock() {
                *guard = Some(*params);
            }
            let queried_hz = if params.windowed == 0 && params.full_screen_refresh_rate_in_hz == 0 {
                query_adapter_refresh_rate(this, adapter)
            } else {
                0
            };
            build_fullscreen_display_mode_ex(params, queried_hz)
        } else {
            None
        };
        if let Ok(mut guard) = SAVED_DISPLAY_MODE_EX.lock() {
            *guard = mode_ex;
        }

        let create_ex_slot = vtable_slot(this, D3D9EX_CREATE_DEVICE_EX_INDEX);
        let hr = if !create_ex_slot.is_null() && *create_ex_slot != 0 {
            let create_ex: CreateDeviceExFn = std::mem::transmute(*create_ex_slot);
            let mode_ptr = mode_ex
                .as_mut()
                .map_or(std::ptr::null_mut(), |m| m as *mut D3dDisplayModeEx);
            let hr = create_ex(
                this,
                adapter,
                device_type,
                focus_window,
                behavior_flags,
                presentation_parameters,
                mode_ptr,
                returned_device_interface,
            );
            if hr >= 0 {
                if let Some(params) = unsafe { presentation_parameters.as_ref() } {
                    let hz = mode_ex
                        .map(|m| m.refresh_rate)
                        .unwrap_or(params.full_screen_refresh_rate_in_hz);
                    log_info(&format!(
                        "D3D9Ex: CreateDeviceEx succeeded adapter={adapter} {}x{}@{}Hz fmt={} windowed={} swap={} count={} flags=0x{:X} interval=0x{:X} behavior=0x{:X}",
                        params.back_buffer_width,
                        params.back_buffer_height,
                        hz,
                        params.back_buffer_format,
                        params.windowed,
                        params.swap_effect,
                        params.back_buffer_count,
                        params.flags,
                        params.presentation_interval,
                        behavior_flags,
                    ));
                }
            } else {
                log_warn(&format!(
                    "D3D9Ex: CreateDeviceEx failed (hr=0x{:08X}); falling back to CreateDevice",
                    hr as u32
                ));
            }
            hr
        } else {
            log_warn("D3D9Ex: CreateDeviceEx slot missing; falling back to CreateDevice");
            -1
        };

        if hr >= 0 {
            return hr;
        }
    }

    let original: CreateDeviceFn = std::mem::transmute(orig_create_device);
    original(
        this,
        adapter,
        device_type,
        focus_window,
        behavior_flags,
        presentation_parameters,
        returned_device_interface,
    )
}

unsafe extern "system" fn hooked_create_device(
    this: *mut c_void,
    _adapter: u32,
    device_type: u32,
    focus_window: usize,
    behavior_flags: u32,
    presentation_parameters: *mut D3dPresentParameters,
    returned_device_interface: *mut *mut c_void,
) -> i32 {
    let addr = ORIGINAL_CREATE_DEVICE.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    if WINDOWED_MODE.load(Ordering::SeqCst) {
        // SAFETY: [类别 8：FFI 边界] Direct3D 保证非空参数在调用期间指向可写且正确对齐的展示参数。
        if let Some(parameters) = unsafe { presentation_parameters.as_mut() } {
            parameters.force_windowed();
        }
    }
    // 显示适配器始终使用配置值，不沿用游戏传入值
    let adapter = if !this.is_null() {
        let get_adapter_count: GetAdapterCountFn = std::mem::transmute(
            *(*(this as *const *const usize)).add(D3D9_GET_ADAPTER_COUNT_INDEX),
        );
        let adapter_count = get_adapter_count(this);
        let configured_adapter = crate::gfx::monitor::preferred_adapter().max(0) as u32;
        let selected = crate::gfx::monitor::select_adapter(adapter_count);
        SELECTED_ADAPTER.store(selected, Ordering::SeqCst);
        if configured_adapter == selected {
            log_info(&format!("D3D9 is using display adapter {selected}"));
        } else {
            log_warn(&format!(
                "gfx: requested adapter {configured_adapter}, but adapter count is {adapter_count}; using adapter 0"
            ));
        }
        selected
    } else {
        SELECTED_ADAPTER.store(0, Ordering::SeqCst);
        0
    };
    let behavior_flags = sanitize_behavior_flags(behavior_flags);

    let mut orig_size = None;
    if let Some(params) = unsafe { presentation_parameters.as_mut() } {
        if let Some((target_w, target_h)) =
            high_res::resolve_target_for_device(this, adapter, params)
        {
            orig_size = Some((params.back_buffer_width, params.back_buffer_height));
            params.back_buffer_width = target_w;
            params.back_buffer_height = target_h;
            high_res::activate(target_w, target_h);
            log_info(&format!(
                "NativeHighRes: rendering at {target_w}x{target_h} (windowed={})",
                params.windowed
            ));
        } else {
            high_res::deactivate();
        }
    } else {
        high_res::deactivate();
    }

    let mut result = create_device_attempt(
        this,
        addr,
        adapter,
        device_type,
        focus_window,
        behavior_flags,
        presentation_parameters,
        returned_device_interface,
    );

    if result < 0 {
        if let Some((orig_w, orig_h)) = orig_size {
            log_warn(&format!(
                "NativeHighRes: device creation failed (hr=0x{:08X}); falling back to {orig_w}x{orig_h}",
                result as u32
            ));
            high_res::deactivate();
            if let Some(params) = unsafe { presentation_parameters.as_mut() } {
                params.back_buffer_width = orig_w;
                params.back_buffer_height = orig_h;
            }
            result = create_device_attempt(
                this,
                addr,
                adapter,
                device_type,
                focus_window,
                behavior_flags,
                presentation_parameters,
                returned_device_interface,
            );
        }
    }

    if result >= 0 && !returned_device_interface.is_null() {
        let device = *returned_device_interface;
        if !device.is_null() {
            let target_hwnd = unsafe { presentation_parameters.as_ref() }
                .map(|p| p.device_window)
                .filter(|&h| h != 0)
                .unwrap_or(focus_window);
            GAME_HWND.store(focus_window, Ordering::SeqCst);
            hook_device(device, presentation_parameters);
            if high_res::is_active() {
                high_res::on_device_reset();
                high_res::fit_borderless_window(this, adapter, target_hwnd);
            }
        }
    }
    result
}

unsafe fn hook_device(device: *mut c_void, presentation_parameters: *mut D3dPresentParameters) {
    if DEVICE_HOOKED.swap(true, Ordering::SeqCst) {
        return;
    }
    DEVICE_PTR.store(device as usize, Ordering::SeqCst);
    PRESENTATION_PARAMETERS.store(presentation_parameters as usize, Ordering::SeqCst);

    remember_slot(
        device,
        DEVICE_TEST_COOPERATIVE_LEVEL_INDEX,
        &ORIGINAL_TEST_COOPERATIVE_LEVEL,
    );

    let mut installed = Vec::new();
    let d3d9ex_active = D3D9EX_ACTIVE.load(Ordering::SeqCst);
    let high_res_active = high_res::is_active();
    if d3d9ex_active {
        remember_slot(device, DEVICE_PRESENT_EX_INDEX, &ORIGINAL_PRESENT_EX);
        remember_slot(
            device,
            DEVICE_CHECK_DEVICE_STATE_INDEX,
            &ORIGINAL_CHECK_DEVICE_STATE,
        );
        remember_slot(device, DEVICE_RESET_EX_INDEX, &ORIGINAL_RESET_EX);
        managed::install_device_hooks(device, &mut installed);
    }

    if d3d9ex_active || high_res_active {
        hook_slot(
            device,
            DEVICE_CREATE_TEXTURE_INDEX,
            shared_create_texture as *const () as usize,
            &ORIGINAL_CREATE_TEXTURE,
            "CreateTexture",
            &mut installed,
        );
        hook_slot(
            device,
            DEVICE_STRETCH_RECT_INDEX,
            shared_stretch_rect as *const () as usize,
            &ORIGINAL_STRETCH_RECT,
            "StretchRect",
            &mut installed,
        );
        hook_slot(
            device,
            DEVICE_COLOR_FILL_INDEX,
            shared_color_fill as *const () as usize,
            &ORIGINAL_COLOR_FILL,
            "ColorFill",
            &mut installed,
        );
        hook_slot(
            device,
            DEVICE_SET_RENDER_TARGET_INDEX,
            shared_set_render_target as *const () as usize,
            &ORIGINAL_SET_RENDER_TARGET,
            "SetRenderTarget",
            &mut installed,
        );
    }

    if high_res_active {
        high_res::install_device_hooks(device, &mut installed);
    }

    hook_slot(
        device,
        DEVICE_RESET_INDEX,
        runtime::hooked_reset as *const () as usize,
        &ORIGINAL_RESET,
        "Reset",
        &mut installed,
    );
    hook_slot(
        device,
        DEVICE_PRESENT_INDEX,
        runtime::hooked_present as *const () as usize,
        &ORIGINAL_PRESENT,
        "Present",
        &mut installed,
    );
    hook_slot(
        device,
        DEVICE_END_SCENE_INDEX,
        runtime::hooked_end_scene as *const () as usize,
        &ORIGINAL_END_SCENE,
        "EndScene",
        &mut installed,
    );
    if !installed.is_empty() {
        log_info(&format!(
            "D3D9 device hooks installed ({}): {}",
            installed.len(),
            installed.join(", ")
        ));
    }
}

unsafe extern "system" fn shared_create_texture(
    this: *mut c_void,
    mut width: u32,
    mut height: u32,
    levels: u32,
    usage: u32,
    format: u32,
    pool: u32,
    texture: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_TEXTURE.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    if high_res::is_active()
        && (usage & (high_res::D3DUSAGE_RENDERTARGET | high_res::D3DUSAGE_DEPTHSTENCIL)) != 0
    {
        high_res::scale_target_size(&mut width, &mut height);
    }
    let original: CreateTextureFn = std::mem::transmute(addr);
    if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
        managed::handle_create_texture(
            original,
            this,
            width,
            height,
            levels,
            usage,
            format,
            pool,
            texture,
            shared_handle,
        )
    } else {
        original(
            this,
            width,
            height,
            levels,
            usage,
            format,
            pool,
            texture,
            shared_handle,
        )
    }
}

unsafe extern "system" fn shared_stretch_rect(
    this: *mut c_void,
    source_surface: *mut c_void,
    source_rect: *const c_void,
    dest_surface: *mut c_void,
    dest_rect: *const c_void,
    filter: u32,
) -> i32 {
    let addr = ORIGINAL_STRETCH_RECT.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let (src, dst) = if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
        managed::unwrap_stretch_rect_surfaces(source_surface, dest_surface)
    } else {
        (source_surface, dest_surface)
    };
    let mut scaled_src = high_res::D3dWinRect::default();
    let mut scaled_dst = high_res::D3dWinRect::default();
    let (src_rect, dst_rect) = if high_res::is_active() {
        (
            high_res::maybe_scale_surface_rect(src, source_rect, &mut scaled_src),
            high_res::maybe_scale_surface_rect(dst, dest_rect, &mut scaled_dst),
        )
    } else {
        (source_rect, dest_rect)
    };
    let original: StretchRectFn = std::mem::transmute(addr);
    original(this, src, src_rect, dst, dst_rect, filter)
}

unsafe extern "system" fn shared_color_fill(
    this: *mut c_void,
    surface: *mut c_void,
    rect: *const c_void,
    color: u32,
) -> i32 {
    let addr = ORIGINAL_COLOR_FILL.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let dst = if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
        managed::unwrap_gpu_surface_for_write(surface)
    } else {
        surface
    };
    let mut scaled_rect = high_res::D3dWinRect::default();
    let rect = if high_res::is_active() {
        high_res::maybe_scale_surface_rect(dst, rect, &mut scaled_rect)
    } else {
        rect
    };
    let original: ColorFillFn = std::mem::transmute(addr);
    original(this, dst, rect, color)
}

unsafe extern "system" fn shared_set_render_target(
    this: *mut c_void,
    render_target_index: u32,
    render_target: *mut c_void,
) -> i32 {
    let addr = ORIGINAL_SET_RENDER_TARGET.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let rt = if D3D9EX_ACTIVE.load(Ordering::SeqCst) {
        managed::unwrap_gpu_surface_for_write(render_target)
    } else {
        render_target
    };
    let original: SetRenderTargetFn = std::mem::transmute(addr);
    let hr = original(this, render_target_index, rt);
    if render_target_index == 0 && hr >= 0 && high_res::is_active() {
        high_res::on_set_render_target0(rt);
    }
    hr
}

unsafe fn remember_slot(device: *mut c_void, index: usize, original: &AtomicUsize) {
    if original.load(Ordering::SeqCst) != 0 {
        return;
    }
    let slot = vtable_slot(device, index);
    if !slot.is_null() {
        original.store(*slot, Ordering::SeqCst);
    }
}

pub(super) unsafe fn hook_slot_helper(
    device: *mut c_void,
    index: usize,
    detour: usize,
    original: &AtomicUsize,
    name: &'static str,
    installed: &mut Vec<&'static str>,
) {
    hook_slot(device, index, detour, original, name, installed);
}

unsafe fn hook_slot(
    device: *mut c_void,
    index: usize,
    detour: usize,
    original: &AtomicUsize,
    name: &'static str,
    installed: &mut Vec<&'static str>,
) {
    let slot = vtable_slot(device, index);
    if slot.is_null() {
        return;
    }
    let current = *slot;
    if current == detour || original.load(Ordering::SeqCst) != 0 {
        return;
    }
    if patch_slot(slot, detour) {
        original.store(current, Ordering::SeqCst);
        installed.push(name);
    } else {
        log_warn(&format!(
            "Failed to install D3D9 device method hook: {name}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "system" fn fake_create_device(
        _this: *mut c_void,
        _adapter: u32,
        _device_type: u32,
        _focus_window: usize,
        _behavior_flags: u32,
        _presentation_parameters: *mut D3dPresentParameters,
        _returned_device_interface: *mut *mut c_void,
    ) -> i32 {
        0
    }

    #[test]
    fn sanitize_behavior_flags_strips_puredevice_only() {
        // Given: 游戏传入包含 PUREDEVICE 的硬件顶点处理标志
        let flags = 0x0000_0040 | 0x0000_0004 | D3DCREATE_PUREDEVICE;

        // When: 过滤创建设备标志
        let sanitized = sanitize_behavior_flags(flags);

        // Then: 仅移除 PUREDEVICE，其余行为标志保持不变
        assert_eq!(sanitized, 0x0000_0040 | 0x0000_0004);
        assert_eq!(sanitized & D3DCREATE_PUREDEVICE, 0);
    }

    #[test]
    fn build_fullscreen_display_mode_ex_handles_windowed_and_refresh_fallback() {
        let mut params = D3dPresentParameters::default();
        params.windowed = 1;
        assert!(build_fullscreen_display_mode_ex(&params, 120).is_none());

        params.windowed = 0;
        params.back_buffer_width = 1920;
        params.back_buffer_height = 1080;
        params.back_buffer_format = 22;
        params.full_screen_refresh_rate_in_hz = 0;
        let mode = build_fullscreen_display_mode_ex(&params, 120).unwrap();
        assert_eq!(mode.size, 24);
        assert_eq!(mode.width, 1920);
        assert_eq!(mode.height, 1080);
        assert_eq!(mode.refresh_rate, 120);
        assert_eq!(mode.format, 22);
        assert_eq!(mode.scan_line_ordering, D3DSCANLINEORDERING_PROGRESSIVE);
    }

    #[test]
    #[cfg_attr(miri, ignore = "Win32 vtable 函数地址通过 usize 保存")]
    fn create_device_forces_windowed_without_d3d9ex() {
        // Given: loader 直接代理普通 D3D9，游戏仍传入全屏参数。
        let previous_create_device =
            ORIGINAL_CREATE_DEVICE.swap(fake_create_device as *const () as usize, Ordering::SeqCst);
        let previous_windowed = WINDOWED_MODE.swap(true, Ordering::SeqCst);
        let previous_d3d9ex = D3D9EX_ACTIVE.swap(false, Ordering::SeqCst);
        let mut parameters = D3dPresentParameters::default();
        parameters.full_screen_refresh_rate_in_hz = 60;

        // When: 参数经过 loader 的通用 CreateDevice hook。
        // SAFETY: [类别 8：FFI 边界] 假函数签名与 CreateDeviceFn 完全一致，参数在本次调用期间有效。
        let result = unsafe {
            hooked_create_device(
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                &mut parameters,
                std::ptr::null_mut(),
            )
        };
        ORIGINAL_CREATE_DEVICE.store(previous_create_device, Ordering::SeqCst);
        WINDOWED_MODE.store(previous_windowed, Ordering::SeqCst);
        D3D9EX_ACTIVE.store(previous_d3d9ex, Ordering::SeqCst);

        // Then: 普通 D3D9 后端也收到窗口展示参数。
        assert_eq!(result, 0);
        assert_eq!(parameters.windowed, 1);
        assert_eq!(parameters.full_screen_refresh_rate_in_hz, 0);
    }
}
