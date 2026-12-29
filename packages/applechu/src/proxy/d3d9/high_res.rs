//! 原生 2K / 4K 高分辨率渲染模块。
//! 在目标显示器支持高于 1080p 的 16:9 分辨率时，放大 BackBuffer、
//! 全屏 RenderTarget 与深度缓冲，并在绘制目标处于高分辨率状态时双向换算坐标。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use super::hooks::hook_slot_helper;
use super::iat_hook::vtable_slot;
use super::{
    log_info, D3dDisplayMode, D3dSurfaceDesc, D3D9_GET_ADAPTER_DISPLAY_MODE_INDEX, FRAMED_MODE,
    WINDOWED_MODE,
};
use crate::d3d9::D3dPresentParameters;

pub(super) const BASE_WIDTH: u32 = 1920;
pub(super) const BASE_HEIGHT: u32 = 1080;

pub(super) const D3DUSAGE_RENDERTARGET: u32 = 0x0000_0001;
pub(super) const D3DUSAGE_DEPTHSTENCIL: u32 = 0x0000_0002;

const D3D9_GET_ADAPTER_MODE_COUNT_INDEX: usize = 6;
const D3D9_ENUM_ADAPTER_MODES_INDEX: usize = 7;
const D3D9_GET_ADAPTER_MONITOR_INDEX: usize = 15;

const DEVICE_CREATE_RENDER_TARGET_INDEX: usize = 28;
const DEVICE_CREATE_DEPTH_STENCIL_SURFACE_INDEX: usize = 29;
const DEVICE_CLEAR_INDEX: usize = 43;
const DEVICE_SET_VIEWPORT_INDEX: usize = 47;
const DEVICE_GET_VIEWPORT_INDEX: usize = 48;
const DEVICE_SET_SCISSOR_RECT_INDEX: usize = 75;
const DEVICE_GET_SCISSOR_RECT_INDEX: usize = 76;

const SURFACE_GET_DESC_INDEX: usize = 12;

const GWL_STYLE: i32 = -16;
const WS_CHILD: u32 = 0x4000_0000;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_ASYNCWINDOWPOS: u32 = 0x4000;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct D3dViewport9 {
    pub(super) x: u32,
    pub(super) y: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) min_z: f32,
    pub(super) max_z: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct D3dWinRect {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct D3dRect {
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MonitorInfo {
    size: u32,
    rc_monitor: D3dWinRect,
    rc_work: D3dWinRect,
    flags: u32,
}

type GetAdapterDisplayModeFn =
    unsafe extern "system" fn(*mut c_void, u32, *mut D3dDisplayMode) -> i32;
type GetAdapterModeCountFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> u32;
type EnumAdapterModesFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, *mut D3dDisplayMode) -> i32;
type GetAdapterMonitorFn = unsafe extern "system" fn(*mut c_void, u32) -> usize;

type CreateRenderTargetFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    i32,
    *mut *mut c_void,
    *mut usize,
) -> i32;
type CreateDepthStencilSurfaceFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    i32,
    *mut *mut c_void,
    *mut usize,
) -> i32;
type ClearFn =
    unsafe extern "system" fn(*mut c_void, u32, *const D3dRect, u32, u32, f32, u32) -> i32;
type SetViewportFn = unsafe extern "system" fn(*mut c_void, *const D3dViewport9) -> i32;
type GetViewportFn = unsafe extern "system" fn(*mut c_void, *mut D3dViewport9) -> i32;
type SetScissorRectFn = unsafe extern "system" fn(*mut c_void, *const D3dWinRect) -> i32;
type GetScissorRectFn = unsafe extern "system" fn(*mut c_void, *mut D3dWinRect) -> i32;
type SurfaceGetDescFn = unsafe extern "system" fn(*mut c_void, *mut D3dSurfaceDesc) -> i32;

static ENABLED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static TARGET_WIDTH: AtomicU32 = AtomicU32::new(BASE_WIDTH);
static TARGET_HEIGHT: AtomicU32 = AtomicU32::new(BASE_HEIGHT);
static SCALED_RT0: AtomicBool = AtomicBool::new(false);

static ORIGINAL_CREATE_RENDER_TARGET: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_DEPTH_STENCIL_SURFACE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CLEAR: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_VIEWPORT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_VIEWPORT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_SCISSOR_RECT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_SCISSOR_RECT: AtomicUsize = AtomicUsize::new(0);

#[link(name = "user32")]
extern "system" {
    fn GetMonitorInfoW(hmonitor: usize, lpmi: *mut MonitorInfo) -> i32;
    fn GetWindowLongW(hwnd: usize, n_index: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: usize, lpdw_process_id: *mut u32) -> u32;
    fn SetWindowPos(
        hwnd: usize,
        hwnd_insert_after: usize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
}

pub(super) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::SeqCst);
}

pub(super) fn activate(width: u32, height: u32) {
    TARGET_WIDTH.store(width, Ordering::SeqCst);
    TARGET_HEIGHT.store(height, Ordering::SeqCst);
    ACTIVE.store(true, Ordering::SeqCst);
    SCALED_RT0.store(true, Ordering::SeqCst);
}

pub(super) fn deactivate() {
    ACTIVE.store(false, Ordering::SeqCst);
    SCALED_RT0.store(false, Ordering::SeqCst);
    TARGET_WIDTH.store(BASE_WIDTH, Ordering::SeqCst);
    TARGET_HEIGHT.store(BASE_HEIGHT, Ordering::SeqCst);
}

pub(super) fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

pub(super) fn target_size() -> (u32, u32) {
    (
        TARGET_WIDTH.load(Ordering::Acquire),
        TARGET_HEIGHT.load(Ordering::Acquire),
    )
}

pub(super) fn on_device_reset() {
    SCALED_RT0.store(is_active(), Ordering::Release);
}

pub(super) fn is_base_full_size(width: u32, height: u32) -> bool {
    width == BASE_WIDTH && height == BASE_HEIGHT
}

/// 在给定矩形内求最大的偶像素 32x18 单元 16:9 分辨率；不高于 1080p 时返回 `None`。
pub(super) fn fit_16_9_in(width: u32, height: u32) -> Option<(u32, u32)> {
    let unit = (width / 16).min(height / 9) & !1;
    let w = unit * 16;
    let h = unit * 9;
    (h > BASE_HEIGHT).then_some((w, h))
}

/// 从适配器枚举模式中选取不超过桌面尺寸且匹配目标刷新率的最大 16:9 高分模式。
pub(super) fn select_fullscreen_mode(
    desktop_w: u32,
    desktop_h: u32,
    requested_hz: u32,
    modes: &[D3dDisplayMode],
) -> Option<(u32, u32)> {
    modes
        .iter()
        .filter(|m| {
            m.width * 9 == m.height * 16
                && m.height > BASE_HEIGHT
                && m.width <= desktop_w
                && m.height <= desktop_h
                && (requested_hz == 0 || m.refresh_rate == requested_hz)
        })
        .max_by_key(|m| m.height)
        .map(|m| (m.width, m.height))
}

pub(super) unsafe fn resolve_target_for_device(
    d3d: *mut c_void,
    adapter: u32,
    params: &D3dPresentParameters,
) -> Option<(u32, u32)> {
    if !ENABLED.load(Ordering::SeqCst)
        || d3d.is_null()
        || !is_base_full_size(params.back_buffer_width, params.back_buffer_height)
    {
        return None;
    }

    let get_mode_slot = vtable_slot(d3d, D3D9_GET_ADAPTER_DISPLAY_MODE_INDEX);
    if get_mode_slot.is_null() || *get_mode_slot == 0 {
        return None;
    }
    let get_mode: GetAdapterDisplayModeFn = std::mem::transmute(*get_mode_slot);
    let mut desktop = D3dDisplayMode::default();
    if get_mode(d3d, adapter, &mut desktop) < 0 {
        return None;
    }

    if params.windowed != 0 {
        return fit_16_9_in(desktop.width, desktop.height);
    }

    let count_slot = vtable_slot(d3d, D3D9_GET_ADAPTER_MODE_COUNT_INDEX);
    let enum_slot = vtable_slot(d3d, D3D9_ENUM_ADAPTER_MODES_INDEX);
    if count_slot.is_null() || *count_slot == 0 || enum_slot.is_null() || *enum_slot == 0 {
        return None;
    }
    let get_mode_count: GetAdapterModeCountFn = std::mem::transmute(*count_slot);
    let enum_modes: EnumAdapterModesFn = std::mem::transmute(*enum_slot);

    let mode_count = get_mode_count(d3d, adapter, params.back_buffer_format);
    let mut modes = Vec::with_capacity(mode_count as usize);
    for idx in 0..mode_count {
        let mut mode = D3dDisplayMode::default();
        if enum_modes(d3d, adapter, params.back_buffer_format, idx, &mut mode) >= 0 {
            modes.push(mode);
        }
    }

    let requested_hz = if params.full_screen_refresh_rate_in_hz != 0 {
        params.full_screen_refresh_rate_in_hz
    } else {
        desktop.refresh_rate
    };
    select_fullscreen_mode(desktop.width, desktop.height, requested_hz, &modes)
}

pub(super) fn mul_div_round(value: i32, num: u32, den: u32) -> i32 {
    if den == 0 {
        return value;
    }
    let product = i64::from(value) * i64::from(num);
    let half = i64::from(den) / 2;
    let rounded = if product >= 0 {
        (product + half) / i64::from(den)
    } else {
        (product - half) / i64::from(den)
    };
    rounded.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[inline]
fn scale_up(value: i32, target_height: u32) -> i32 {
    mul_div_round(value, target_height, BASE_HEIGHT)
}

#[inline]
fn scale_down(value: i32, target_height: u32) -> i32 {
    mul_div_round(value, BASE_HEIGHT, target_height)
}

pub(super) fn scale_rect(rect: D3dWinRect, target_height: u32, reverse: bool) -> D3dWinRect {
    let f = if reverse { scale_down } else { scale_up };
    D3dWinRect {
        left: f(rect.left, target_height),
        top: f(rect.top, target_height),
        right: f(rect.right, target_height),
        bottom: f(rect.bottom, target_height),
    }
}

pub(super) fn scale_viewport_up(v: D3dViewport9, target_height: u32) -> D3dViewport9 {
    let x = scale_up(v.x as i32, target_height).max(0) as u32;
    let y = scale_up(v.y as i32, target_height).max(0) as u32;
    let right = scale_up(v.x.saturating_add(v.width) as i32, target_height).max(0) as u32;
    let bottom = scale_up(v.y.saturating_add(v.height) as i32, target_height).max(0) as u32;
    D3dViewport9 {
        x,
        y,
        width: right.saturating_sub(x),
        height: bottom.saturating_sub(y),
        min_z: v.min_z,
        max_z: v.max_z,
    }
}

pub(super) fn scale_viewport_down(v: D3dViewport9, target_height: u32) -> D3dViewport9 {
    D3dViewport9 {
        x: scale_down(v.x as i32, target_height).max(0) as u32,
        y: scale_down(v.y as i32, target_height).max(0) as u32,
        width: scale_down(v.width as i32, target_height).max(0) as u32,
        height: scale_down(v.height as i32, target_height).max(0) as u32,
        min_z: v.min_z,
        max_z: v.max_z,
    }
}

pub(super) fn scale_target_size(width: &mut u32, height: &mut u32) {
    if is_active() && is_base_full_size(*width, *height) {
        let (tw, th) = target_size();
        *width = tw;
        *height = th;
    }
}

pub(super) unsafe fn is_scaled_surface(surface: *mut c_void) -> bool {
    if !is_active() || surface.is_null() {
        return false;
    }
    let slot = vtable_slot(surface, SURFACE_GET_DESC_INDEX);
    if slot.is_null() || *slot == 0 {
        return false;
    }
    let get_desc: SurfaceGetDescFn = std::mem::transmute(*slot);
    let mut desc = D3dSurfaceDesc::default();
    if get_desc(surface, &mut desc) < 0 {
        return false;
    }
    let (tw, th) = target_size();
    desc.width == tw && desc.height == th
}

pub(super) unsafe fn on_set_render_target0(surface: *mut c_void) {
    SCALED_RT0.store(is_scaled_surface(surface), Ordering::Release);
}

pub(super) unsafe fn scale_rect_if_active(
    rect_ptr: *const c_void,
    storage: &mut D3dWinRect,
) -> *const c_void {
    if !is_active() || rect_ptr.is_null() {
        return rect_ptr;
    }
    let (_, th) = target_size();
    let rect = *(rect_ptr as *const D3dWinRect);
    *storage = scale_rect(rect, th, false);
    storage as *const D3dWinRect as *const c_void
}

pub(super) unsafe fn maybe_scale_surface_rect(
    surface: *mut c_void,
    rect_ptr: *const c_void,
    storage: &mut D3dWinRect,
) -> *const c_void {
    if rect_ptr.is_null() || !is_scaled_surface(surface) {
        return rect_ptr;
    }
    let (_, th) = target_size();
    let rect = *(rect_ptr as *const D3dWinRect);
    *storage = scale_rect(rect, th, false);
    storage as *const D3dWinRect as *const c_void
}

/// 读取设备真实物理 Viewport，绕过高分辨率缩放 hook 的反算逻辑（供内置 OSD 使用）。
pub unsafe fn raw_get_viewport(device: *mut c_void, viewport: *mut c_void) -> i32 {
    if device.is_null() || viewport.is_null() {
        return -1;
    }
    let addr = ORIGINAL_GET_VIEWPORT.load(Ordering::SeqCst);
    let func: GetViewportFn = if addr != 0 {
        std::mem::transmute(addr)
    } else {
        let slot = vtable_slot(device, DEVICE_GET_VIEWPORT_INDEX);
        if slot.is_null() || *slot == 0 {
            return -1;
        }
        std::mem::transmute(*slot)
    };
    func(device, viewport as *mut D3dViewport9)
}

/// 仅在无边框窗口模式下把当前进程窗口居中调整为目标显示器的 16:9 高分尺寸。
pub(super) unsafe fn fit_borderless_window(d3d: *mut c_void, adapter: u32, hwnd: usize) {
    if !WINDOWED_MODE.load(Ordering::SeqCst)
        || FRAMED_MODE.load(Ordering::SeqCst)
        || !is_active()
        || d3d.is_null()
        || hwnd == 0
    {
        return;
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != GetCurrentProcessId() {
        return;
    }
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    if (style & WS_CHILD) != 0 {
        return;
    }

    let mon_slot = vtable_slot(d3d, D3D9_GET_ADAPTER_MONITOR_INDEX);
    if mon_slot.is_null() || *mon_slot == 0 {
        return;
    }
    let get_monitor: GetAdapterMonitorFn = std::mem::transmute(*mon_slot);
    let monitor = get_monitor(d3d, adapter);
    if monitor == 0 {
        return;
    }
    let mut info = MonitorInfo {
        size: std::mem::size_of::<MonitorInfo>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return;
    }

    let mon_w = info.rc_monitor.right - info.rc_monitor.left;
    let mon_h = info.rc_monitor.bottom - info.rc_monitor.top;
    if mon_w <= 0 || mon_h <= 0 {
        return;
    }
    let Some((w, h)) = fit_16_9_in(mon_w as u32, mon_h as u32) else {
        return;
    };
    let x = info.rc_monitor.left + (mon_w - w as i32) / 2;
    let y = info.rc_monitor.top + (mon_h - h as i32) / 2;
    let _ = SetWindowPos(
        hwnd,
        0,
        x,
        y,
        w as i32,
        h as i32,
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS,
    );
    log_info(&format!(
        "NativeHighRes: borderless window fitted to {w}x{h} at ({x}, {y}) on adapter {adapter}"
    ));
}

pub(super) unsafe fn install_device_hooks(device: *mut c_void, installed: &mut Vec<&'static str>) {
    hook_slot_helper(
        device,
        DEVICE_CREATE_RENDER_TARGET_INDEX,
        hooked_create_render_target as *const () as usize,
        &ORIGINAL_CREATE_RENDER_TARGET,
        "CreateRenderTarget",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CREATE_DEPTH_STENCIL_SURFACE_INDEX,
        hooked_create_depth_stencil_surface as *const () as usize,
        &ORIGINAL_CREATE_DEPTH_STENCIL_SURFACE,
        "CreateDepthStencilSurface",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CLEAR_INDEX,
        hooked_clear as *const () as usize,
        &ORIGINAL_CLEAR,
        "Clear",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_SET_VIEWPORT_INDEX,
        hooked_set_viewport as *const () as usize,
        &ORIGINAL_SET_VIEWPORT,
        "SetViewport",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_GET_VIEWPORT_INDEX,
        hooked_get_viewport as *const () as usize,
        &ORIGINAL_GET_VIEWPORT,
        "GetViewport",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_SET_SCISSOR_RECT_INDEX,
        hooked_set_scissor_rect as *const () as usize,
        &ORIGINAL_SET_SCISSOR_RECT,
        "SetScissorRect",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_GET_SCISSOR_RECT_INDEX,
        hooked_get_scissor_rect as *const () as usize,
        &ORIGINAL_GET_SCISSOR_RECT,
        "GetScissorRect",
        installed,
    );
}

unsafe extern "system" fn hooked_create_render_target(
    this: *mut c_void,
    mut width: u32,
    mut height: u32,
    format: u32,
    multi_sample: u32,
    multi_sample_quality: u32,
    lockable: i32,
    surface: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_RENDER_TARGET.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    scale_target_size(&mut width, &mut height);
    let original: CreateRenderTargetFn = std::mem::transmute(addr);
    original(
        this,
        width,
        height,
        format,
        multi_sample,
        multi_sample_quality,
        lockable,
        surface,
        shared_handle,
    )
}

unsafe extern "system" fn hooked_create_depth_stencil_surface(
    this: *mut c_void,
    mut width: u32,
    mut height: u32,
    format: u32,
    multi_sample: u32,
    multi_sample_quality: u32,
    discard: i32,
    surface: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_DEPTH_STENCIL_SURFACE.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    scale_target_size(&mut width, &mut height);
    let original: CreateDepthStencilSurfaceFn = std::mem::transmute(addr);
    original(
        this,
        width,
        height,
        format,
        multi_sample,
        multi_sample_quality,
        discard,
        surface,
        shared_handle,
    )
}

unsafe extern "system" fn hooked_clear(
    this: *mut c_void,
    count: u32,
    rects: *const D3dRect,
    flags: u32,
    color: u32,
    z: f32,
    stencil: u32,
) -> i32 {
    let addr = ORIGINAL_CLEAR.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let original: ClearFn = std::mem::transmute(addr);
    if count == 0 || rects.is_null() || !SCALED_RT0.load(Ordering::Acquire) || !is_active() {
        return original(this, count, rects, flags, color, z, stencil);
    }

    let (_, th) = target_size();
    let n = count as usize;
    if n <= 128 {
        let mut buf = [D3dRect::default(); 128];
        for (dst, src) in buf[..n]
            .iter_mut()
            .zip(std::slice::from_raw_parts(rects, n))
        {
            *dst = D3dRect {
                x1: scale_up(src.x1, th),
                y1: scale_up(src.y1, th),
                x2: scale_up(src.x2, th),
                y2: scale_up(src.y2, th),
            };
        }
        original(this, count, buf.as_ptr(), flags, color, z, stencil)
    } else {
        let scaled: Vec<D3dRect> = std::slice::from_raw_parts(rects, n)
            .iter()
            .map(|src| D3dRect {
                x1: scale_up(src.x1, th),
                y1: scale_up(src.y1, th),
                x2: scale_up(src.x2, th),
                y2: scale_up(src.y2, th),
            })
            .collect();
        original(this, count, scaled.as_ptr(), flags, color, z, stencil)
    }
}

unsafe extern "system" fn hooked_set_viewport(
    this: *mut c_void,
    viewport: *const D3dViewport9,
) -> i32 {
    let addr = ORIGINAL_SET_VIEWPORT.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let original: SetViewportFn = std::mem::transmute(addr);
    if !SCALED_RT0.load(Ordering::Acquire) || !is_active() || viewport.is_null() {
        return original(this, viewport);
    }
    let v = *viewport;
    if v.width > BASE_WIDTH || v.height > BASE_HEIGHT {
        return original(this, viewport);
    }
    let (_, th) = target_size();
    let scaled = scale_viewport_up(v, th);
    original(this, &scaled)
}

unsafe extern "system" fn hooked_get_viewport(
    this: *mut c_void,
    viewport: *mut D3dViewport9,
) -> i32 {
    let addr = ORIGINAL_GET_VIEWPORT.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let original: GetViewportFn = std::mem::transmute(addr);
    let hr = original(this, viewport);
    if hr >= 0 && !viewport.is_null() && SCALED_RT0.load(Ordering::Acquire) && is_active() {
        let (_, th) = target_size();
        *viewport = scale_viewport_down(*viewport, th);
    }
    hr
}

unsafe extern "system" fn hooked_set_scissor_rect(
    this: *mut c_void,
    rect: *const D3dWinRect,
) -> i32 {
    let addr = ORIGINAL_SET_SCISSOR_RECT.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let original: SetScissorRectFn = std::mem::transmute(addr);
    if !SCALED_RT0.load(Ordering::Acquire) || !is_active() || rect.is_null() {
        return original(this, rect);
    }
    let (_, th) = target_size();
    let scaled = scale_rect(*rect, th, false);
    original(this, &scaled)
}

unsafe extern "system" fn hooked_get_scissor_rect(this: *mut c_void, rect: *mut D3dWinRect) -> i32 {
    let addr = ORIGINAL_GET_SCISSOR_RECT.load(Ordering::SeqCst);
    if addr == 0 {
        return -1;
    }
    let original: GetScissorRectFn = std::mem::transmute(addr);
    let hr = original(this, rect);
    if hr >= 0 && !rect.is_null() && SCALED_RT0.load(Ordering::Acquire) && is_active() {
        let (_, th) = target_size();
        *rect = scale_rect(*rect, th, true);
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(width: u32, height: u32, refresh_rate: u32) -> D3dDisplayMode {
        D3dDisplayMode {
            width,
            height,
            refresh_rate,
            format: 22,
        }
    }

    #[test]
    fn fit_16_9_in_handles_standard_ultrawide_and_1080p() {
        assert_eq!(fit_16_9_in(1920, 1080), None);
        assert_eq!(fit_16_9_in(1280, 720), None);
        assert_eq!(fit_16_9_in(2560, 1440), Some((2560, 1440)));
        assert_eq!(fit_16_9_in(3840, 2160), Some((3840, 2160)));
        // 16:10 与 21:9 显示器内取最大偶像素 32x18 单元 16:9 尺寸
        assert_eq!(fit_16_9_in(2560, 1600), Some((2560, 1440)));
        assert_eq!(fit_16_9_in(3440, 1440), Some((2560, 1440)));
        // 奇数单元会被向下对齐到偶数单元（32x18 的倍数）
        assert_eq!(fit_16_9_in(2576, 1449), Some((2560, 1440)));
    }

    #[test]
    fn select_fullscreen_mode_respects_aspect_refresh_and_desktop_bounds() {
        let modes = [
            mode(1920, 1080, 120),
            mode(2560, 1440, 120),
            mode(3840, 2160, 60),
            mode(3840, 2160, 120),
            mode(3440, 1440, 120), // 21:9 非 16:9
            mode(5120, 2880, 120), // 超出当前桌面
        ];
        assert_eq!(
            select_fullscreen_mode(3840, 2160, 120, &modes),
            Some((3840, 2160))
        );
        assert_eq!(
            select_fullscreen_mode(2560, 1440, 120, &modes),
            Some((2560, 1440))
        );
        assert_eq!(
            select_fullscreen_mode(3840, 2160, 60, &modes),
            Some((3840, 2160))
        );
        // 请求 120Hz 但只有 60Hz 4K 时，应退回 1440p@120Hz
        let mixed = [
            mode(1920, 1080, 120),
            mode(2560, 1440, 120),
            mode(3840, 2160, 60),
        ];
        assert_eq!(
            select_fullscreen_mode(3840, 2160, 120, &mixed),
            Some((2560, 1440))
        );
        // 无满足条件的模式时返回 None
        assert_eq!(select_fullscreen_mode(1920, 1080, 120, &modes), None);
        assert_eq!(select_fullscreen_mode(3840, 2160, 144, &modes), None);
        // requested_hz == 0 时不限制刷新率
        assert_eq!(
            select_fullscreen_mode(3840, 2160, 0, &mixed),
            Some((3840, 2160))
        );
    }

    #[test]
    fn mul_div_and_coordinate_scaling_match_render_hd_semantics() {
        assert_eq!(mul_div_round(1920, 1440, 1080), 2560);
        assert_eq!(mul_div_round(1080, 1440, 1080), 1440);
        assert_eq!(mul_div_round(1920, 2160, 1080), 3840);
        assert_eq!(mul_div_round(-15, 2, 2), -15);
        assert_eq!(mul_div_round(-1, 3, 2), -2);
        assert_eq!(mul_div_round(1, 3, 2), 2);

        let rect = D3dWinRect {
            left: 100,
            top: 200,
            right: 1920,
            bottom: 1080,
        };
        let up = scale_rect(rect, 2160, false);
        assert_eq!(
            up,
            D3dWinRect {
                left: 200,
                top: 400,
                right: 3840,
                bottom: 2160,
            }
        );
        assert_eq!(scale_rect(up, 2160, true), rect);

        let vp = D3dViewport9 {
            x: 1,
            y: 1,
            width: 1919,
            height: 1079,
            min_z: 0.0,
            max_z: 1.0,
        };
        let vp_up = scale_viewport_up(vp, 1440);
        assert_eq!(vp_up.x, 1);
        assert_eq!(vp_up.y, 1);
        assert_eq!(vp_up.x + vp_up.width, 2560);
        assert_eq!(vp_up.y + vp_up.height, 1440);

        let vp_down = scale_viewport_down(
            D3dViewport9 {
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
                min_z: 0.2,
                max_z: 0.8,
            },
            1440,
        );
        assert_eq!(vp_down.width, 1920);
        assert_eq!(vp_down.height, 1080);
        assert_eq!(vp_down.min_z, 0.2);
        assert_eq!(vp_down.max_z, 0.8);
    }
}
