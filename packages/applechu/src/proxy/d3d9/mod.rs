mod high_res;
mod hooks;
mod iat_hook;
mod managed;
mod runtime;

pub use high_res::raw_get_viewport;
pub use hooks::install_early;
pub use runtime::{
    api_get_d3d9_device, api_get_game_hwnd, api_register_present_callback,
    api_register_reset_callback, api_set_frame_lock,
};

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use chu_abi::{ChuModPresentCallback, ChuModResetCallback};

use crate::d3d9::D3dPresentParameters;
use crate::proxy::loader::log::{log_error, log_info, log_warn};

use self::iat_hook::{hook_iat, patch_slot, vtable_slot};

const D3D9_DLL_NAME: &str = "d3d9.dll";
const DIRECT3D_CREATE9_NAME: &str = "Direct3DCreate9";

const D3D9_GET_ADAPTER_COUNT_INDEX: usize = 4;
const D3D9_GET_ADAPTER_DISPLAY_MODE_INDEX: usize = 8;
const D3D9_CREATE_DEVICE_INDEX: usize = 16;
const D3D9EX_CREATE_DEVICE_EX_INDEX: usize = 20;

const DEVICE_TEST_COOPERATIVE_LEVEL_INDEX: usize = 3;
const DEVICE_RESET_INDEX: usize = 16;
const DEVICE_PRESENT_INDEX: usize = 17;
const DEVICE_CREATE_TEXTURE_INDEX: usize = 23;
const DEVICE_STRETCH_RECT_INDEX: usize = 34;
const DEVICE_COLOR_FILL_INDEX: usize = 35;
const DEVICE_SET_RENDER_TARGET_INDEX: usize = 37;
const DEVICE_END_SCENE_INDEX: usize = 42;
const DEVICE_PRESENT_EX_INDEX: usize = 121;
const DEVICE_CHECK_DEVICE_STATE_INDEX: usize = 128;
const DEVICE_RESET_EX_INDEX: usize = 132;

const D3DERR_DEVICELOST: i32 = 0x8876_0868u32 as i32;
const D3DERR_DEVICENOTRESET: i32 = 0x8876_0869u32 as i32;
const D3DERR_DEVICEHUNG: i32 = 0x8876_086Cu32 as i32;
const D3DERR_DEVICEREMOVED: i32 = 0x8876_0870u32 as i32;
const S_PRESENT_MODE_CHANGED: i32 = 0x0876_0877;
const S_PRESENT_OCCLUDED: i32 = 0x0876_0878;
const D3D_OK: i32 = 0;
const D3DSCANLINEORDERING_PROGRESSIVE: u32 = 1;

const MAX_RECOVERY_ATTEMPTS: usize = 600;
const RECOVERY_WAIT_MS: u64 = 50;

const MAX_PRESENT_CALLBACKS: usize = 8;
const MAX_RESET_CALLBACKS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct D3dDisplayMode {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) refresh_rate: u32,
    pub(super) format: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct D3dDisplayModeEx {
    pub(super) size: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) refresh_rate: u32,
    pub(super) format: u32,
    pub(super) scan_line_ordering: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct D3dSurfaceDesc {
    pub(super) format: u32,
    pub(super) resource_type: u32,
    pub(super) usage: u32,
    pub(super) pool: u32,
    pub(super) multi_sample_type: u32,
    pub(super) multi_sample_quality: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

type Direct3DCreate9Fn = unsafe extern "system" fn(u32) -> *mut c_void;
type Direct3DCreate9ExFn = unsafe extern "system" fn(u32, *mut *mut c_void) -> i32;
type GetAdapterCountFn = unsafe extern "system" fn(*mut c_void) -> u32;
type GetAdapterDisplayModeFn =
    unsafe extern "system" fn(*mut c_void, u32, *mut D3dDisplayMode) -> i32;
type CreateDeviceFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    usize,
    u32,
    *mut D3dPresentParameters,
    *mut *mut c_void,
) -> i32;
type CreateDeviceExFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    usize,
    u32,
    *mut D3dPresentParameters,
    *mut D3dDisplayModeEx,
    *mut *mut c_void,
) -> i32;
pub(super) type CreateTextureFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut *mut c_void,
    *mut usize,
) -> i32;
pub(super) type StretchRectFn = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const c_void,
    *mut c_void,
    *const c_void,
    u32,
) -> i32;
pub(super) type ColorFillFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, u32) -> i32;
pub(super) type SetRenderTargetFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32;
type PresentFn = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    *const c_void,
    usize,
    *const c_void,
) -> i32;
type PresentExFn = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    *const c_void,
    usize,
    *const c_void,
    u32,
) -> i32;
type ResetFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type ResetExFn =
    unsafe extern "system" fn(*mut c_void, *mut D3dPresentParameters, *mut D3dDisplayModeEx) -> i32;
type CheckDeviceStateFn = unsafe extern "system" fn(*mut c_void, usize) -> i32;
type EndSceneFn = unsafe extern "system" fn(*mut c_void) -> i32;
type TestCooperativeLevelFn = unsafe extern "system" fn(*mut c_void) -> i32;

static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static ORIGINAL_DIRECT3D_CREATE9: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);
static DEVICE_HOOKED: AtomicBool = AtomicBool::new(false);
static WINDOWED_MODE: AtomicBool = AtomicBool::new(false);
static FRAMED_MODE: AtomicBool = AtomicBool::new(true);
static D3D9EX_ENABLED: AtomicBool = AtomicBool::new(false);
static D3D9EX_ACTIVE: AtomicBool = AtomicBool::new(false);
static SELECTED_ADAPTER: AtomicU32 = AtomicU32::new(0);

static ORIGINAL_PRESENT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_PRESENT_EX: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_RESET: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_RESET_EX: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CHECK_DEVICE_STATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_END_SCENE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_TEST_COOPERATIVE_LEVEL: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_STRETCH_RECT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_COLOR_FILL: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_RENDER_TARGET: AtomicUsize = AtomicUsize::new(0);

static DEVICE_PTR: AtomicUsize = AtomicUsize::new(0);
static GAME_HWND: AtomicUsize = AtomicUsize::new(0);
static PRESENTATION_PARAMETERS: AtomicUsize = AtomicUsize::new(0);
static SAVED_PRESENT_PARAMS: Mutex<Option<D3dPresentParameters>> = Mutex::new(None);
static SAVED_DISPLAY_MODE_EX: Mutex<Option<D3dDisplayModeEx>> = Mutex::new(None);
static RECOVERING: AtomicBool = AtomicBool::new(false);

static FRAME_LOCK_FPS: AtomicU32 = AtomicU32::new(0);
static QPC_FREQ: AtomicUsize = AtomicUsize::new(0);
static LAST_FRAME_QPC: AtomicUsize = AtomicUsize::new(0);

static PRESENT_CALLBACKS: [AtomicUsize; MAX_PRESENT_CALLBACKS] = [
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
];
static RESET_CALLBACKS: [AtomicUsize; MAX_RESET_CALLBACKS] = [
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
    AtomicUsize::new(0),
];

pub(crate) fn set_windowed_mode(enabled: bool) {
    WINDOWED_MODE.store(enabled, Ordering::SeqCst);
}

pub(crate) fn set_framed_mode(enabled: bool) {
    FRAMED_MODE.store(enabled, Ordering::SeqCst);
}

pub(crate) fn set_d3d9ex_mode(enabled: bool) {
    D3D9EX_ENABLED.store(enabled, Ordering::SeqCst);
}

pub(crate) fn set_native_high_res_mode(enabled: bool) {
    high_res::set_enabled(enabled);
}

#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
}
