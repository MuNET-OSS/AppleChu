//! D3D9Ex 下 `D3DPOOL_MANAGED` 资源的透明兼容层。
//! 不包壳 `IDirect3DDevice9`，仅 hook 资源创建/消费方法；对 `D3DPOOL_MANAGED`
//! 纹理与立方体纹理使用 `SYSTEMMEM` 影子 + `DEFAULT` 显存双份对象并在绑定前按需上传。

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::hooks::hook_slot_helper;
use super::iat_hook::vtable_slot;
use super::{log_info, log_warn, D3D_OK};

const D3DPOOL_DEFAULT: u32 = 0;
const D3DPOOL_MANAGED: u32 = 1;
const D3DPOOL_SYSTEMMEM: u32 = 2;

const D3DUSAGE_DYNAMIC: u32 = 0x0000_0200;
const D3DUSAGE_AUTOGENMIPMAP: u32 = 0x0000_0400;
const D3DLOCK_READONLY: u32 = 0x0000_0010;

const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const D3DERR_INVALIDCALL: i32 = 0x8876_086Cu32 as i32;

const DEVICE_EVICT_MANAGED_RESOURCES_INDEX: usize = 5;
const DEVICE_CREATE_TEXTURE_INDEX: usize = 23;
const DEVICE_CREATE_VOLUME_TEXTURE_INDEX: usize = 24;
const DEVICE_CREATE_CUBE_TEXTURE_INDEX: usize = 25;
const DEVICE_CREATE_VERTEX_BUFFER_INDEX: usize = 26;
const DEVICE_CREATE_INDEX_BUFFER_INDEX: usize = 27;
const DEVICE_UPDATE_SURFACE_INDEX: usize = 30;
const DEVICE_UPDATE_TEXTURE_INDEX: usize = 31;
const DEVICE_GET_RENDER_TARGET_DATA_INDEX: usize = 32;
const DEVICE_STRETCH_RECT_INDEX: usize = 34;
const DEVICE_COLOR_FILL_INDEX: usize = 35;
const DEVICE_CREATE_OFFSCREEN_PLAIN_SURFACE_INDEX: usize = 36;
const DEVICE_SET_RENDER_TARGET_INDEX: usize = 37;
const DEVICE_SET_DEPTH_STENCIL_SURFACE_INDEX: usize = 39;
const DEVICE_GET_TEXTURE_INDEX: usize = 64;
const DEVICE_SET_TEXTURE_INDEX: usize = 65;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    const fn from_u128(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

const IID_IUNKNOWN: Guid = Guid::from_u128(
    0x0000_0000,
    0x0000,
    0x0000,
    [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);
const IID_IDIRECT3D_RESOURCE9: Guid = Guid::from_u128(
    0x05EE_C05D,
    0x8F7D,
    0x4362,
    [0xB9, 0x99, 0xD1, 0xBA, 0xF3, 0x57, 0xC7, 0x04],
);
const IID_IDIRECT3D_BASE_TEXTURE9: Guid = Guid::from_u128(
    0x580C_A87E,
    0x1D3C,
    0x4D54,
    [0x99, 0x1D, 0xB7, 0xD3, 0xE3, 0xC2, 0x98, 0xCE],
);
const IID_IDIRECT3D_TEXTURE9: Guid = Guid::from_u128(
    0x85C3_1227,
    0x3DE5,
    0x4F00,
    [0x9B, 0x3A, 0xF1, 0x1A, 0xC3, 0x8C, 0x18, 0xB5],
);
const IID_IDIRECT3D_CUBE_TEXTURE9: Guid = Guid::from_u128(
    0xFFF3_2F81,
    0xD953,
    0x473A,
    [0x92, 0x23, 0x93, 0xD6, 0x52, 0xAB, 0xA9, 0x3F],
);
const IID_IDIRECT3D_SURFACE9: Guid = Guid::from_u128(
    0x0CFB_AF3A,
    0x9FF6,
    0x429A,
    [0x99, 0xB3, 0xA2, 0x79, 0x6A, 0xF8, 0xB8, 0x9B],
);

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct D3dSurfaceDesc {
    format: u32,
    resource_type: u32,
    usage: u32,
    pool: u32,
    multi_sample_type: u32,
    multi_sample_quality: u32,
    width: u32,
    height: u32,
}

type EvictManagedResourcesFn = unsafe extern "system" fn(*mut c_void) -> i32;
type CreateTextureFn = unsafe extern "system" fn(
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
type CreateVolumeTextureFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut *mut c_void,
    *mut usize,
) -> i32;
type CreateCubeTextureFn = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut *mut c_void,
    *mut usize,
) -> i32;
type CreateVertexBufferFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, *mut *mut c_void, *mut usize) -> i32;
type CreateIndexBufferFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, *mut *mut c_void, *mut usize) -> i32;
type CreateOffscreenPlainSurfaceFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, *mut *mut c_void, *mut usize) -> i32;
type UpdateSurfaceFn = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const c_void,
    *mut c_void,
    *const c_void,
) -> i32;
type UpdateTextureFn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;
type GetRenderTargetDataFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;
type StretchRectFn = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const c_void,
    *mut c_void,
    *const c_void,
    u32,
) -> i32;
type ColorFillFn = unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, u32) -> i32;
type SetRenderTargetFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32;
type SetDepthStencilSurfaceFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type GetTextureFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type SetTextureFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32;

static ORIGINAL_EVICT_MANAGED_RESOURCES: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_VOLUME_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_CUBE_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_VERTEX_BUFFER: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_INDEX_BUFFER: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_UPDATE_SURFACE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_UPDATE_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_RENDER_TARGET_DATA: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_STRETCH_RECT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_COLOR_FILL: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CREATE_OFFSCREEN_PLAIN_SURFACE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_RENDER_TARGET: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_DEPTH_STENCIL_SURFACE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_GET_TEXTURE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_SET_TEXTURE: AtomicUsize = AtomicUsize::new(0);

type LoggedKey = (u8, u32, u32, bool);

static GPU_TO_PROXY: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
static LOGGED_KEYS: OnceLock<Mutex<HashSet<LoggedKey>>> = OnceLock::new();
static LOGGED_UPDATE_FAIL: AtomicBool = AtomicBool::new(false);

const METHOD_TEXTURE: u8 = 1;
const METHOD_VOLUME_TEXTURE: u8 = 2;
const METHOD_CUBE_TEXTURE: u8 = 3;
const METHOD_VERTEX_BUFFER: u8 = 4;
const METHOD_INDEX_BUFFER: u8 = 5;
const METHOD_OFFSCREEN_SURFACE: u8 = 6;

macro_rules! fptr {
    ($f:expr) => {
        $f as *const () as usize
    };
}

static MANAGED_TEX_VTABLE: OnceLock<Box<[usize; 22]>> = OnceLock::new();
static MANAGED_CUBE_VTABLE: OnceLock<Box<[usize; 22]>> = OnceLock::new();
static MANAGED_SURF_VTABLE: OnceLock<Box<[usize; 17]>> = OnceLock::new();

#[repr(C)]
struct ManagedTextureProxy {
    vtable: *const usize,
    ref_count: AtomicU32,
    device: *mut c_void,
    gpu_tex: *mut c_void,
    sys_tex: *mut c_void,
    dirty: AtomicBool,
    lock_count: AtomicU32,
    is_autogen_mipmap: bool,
}

#[repr(C)]
struct ManagedCubeTextureProxy {
    vtable: *const usize,
    ref_count: AtomicU32,
    device: *mut c_void,
    gpu_cube: *mut c_void,
    sys_cube: *mut c_void,
    dirty: AtomicBool,
    lock_count: AtomicU32,
    is_autogen_mipmap: bool,
}

#[repr(C)]
struct ManagedSurfaceProxy {
    vtable: *const usize,
    ref_count: AtomicU32,
    parent: *mut c_void,
    parent_is_cube: bool,
    gpu_surf: *mut c_void,
    sys_surf: *mut c_void,
}

fn gpu_to_proxy_map() -> &'static Mutex<HashMap<usize, usize>> {
    GPU_TO_PROXY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_gpu_proxy(gpu: *mut c_void, proxy: *mut c_void) {
    if let Ok(mut map) = gpu_to_proxy_map().lock() {
        map.insert(gpu as usize, proxy as usize);
    }
}

fn unregister_gpu_proxy(gpu: *mut c_void) {
    if let Ok(mut map) = gpu_to_proxy_map().lock() {
        map.remove(&(gpu as usize));
    }
}

fn lookup_gpu_proxy(gpu: *mut c_void) -> Option<*mut c_void> {
    gpu_to_proxy_map()
        .lock()
        .ok()
        .and_then(|map| map.get(&(gpu as usize)).copied())
        .map(|addr| addr as *mut c_void)
}

fn log_managed_once(
    method: u8,
    format_or_fvf: u32,
    usage: u32,
    levels_is_zero: bool,
    msg: impl FnOnce() -> String,
) {
    let set = LOGGED_KEYS.get_or_init(|| Mutex::new(HashSet::new()));
    let should_log = set
        .lock()
        .map(|mut s| s.insert((method, format_or_fvf, usage, levels_is_zero)))
        .unwrap_or(false);
    if should_log {
        log_info(&msg());
    }
}

pub(super) unsafe fn install_device_hooks(device: *mut c_void, installed: &mut Vec<&'static str>) {
    hook_slot_helper(
        device,
        DEVICE_EVICT_MANAGED_RESOURCES_INDEX,
        fptr!(hooked_evict_managed_resources),
        &ORIGINAL_EVICT_MANAGED_RESOURCES,
        "EvictManagedResources",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CREATE_TEXTURE_INDEX,
        fptr!(hooked_create_texture),
        &ORIGINAL_CREATE_TEXTURE,
        "CreateTexture",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CREATE_VOLUME_TEXTURE_INDEX,
        fptr!(hooked_create_volume_texture),
        &ORIGINAL_CREATE_VOLUME_TEXTURE,
        "CreateVolumeTexture",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CREATE_CUBE_TEXTURE_INDEX,
        fptr!(hooked_create_cube_texture),
        &ORIGINAL_CREATE_CUBE_TEXTURE,
        "CreateCubeTexture",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CREATE_VERTEX_BUFFER_INDEX,
        fptr!(hooked_create_vertex_buffer),
        &ORIGINAL_CREATE_VERTEX_BUFFER,
        "CreateVertexBuffer",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CREATE_INDEX_BUFFER_INDEX,
        fptr!(hooked_create_index_buffer),
        &ORIGINAL_CREATE_INDEX_BUFFER,
        "CreateIndexBuffer",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_UPDATE_SURFACE_INDEX,
        fptr!(hooked_update_surface),
        &ORIGINAL_UPDATE_SURFACE,
        "UpdateSurface",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_UPDATE_TEXTURE_INDEX,
        fptr!(hooked_update_texture),
        &ORIGINAL_UPDATE_TEXTURE,
        "UpdateTexture",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_GET_RENDER_TARGET_DATA_INDEX,
        fptr!(hooked_get_render_target_data),
        &ORIGINAL_GET_RENDER_TARGET_DATA,
        "GetRenderTargetData",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_STRETCH_RECT_INDEX,
        fptr!(hooked_stretch_rect),
        &ORIGINAL_STRETCH_RECT,
        "StretchRect",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_COLOR_FILL_INDEX,
        fptr!(hooked_color_fill),
        &ORIGINAL_COLOR_FILL,
        "ColorFill",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_CREATE_OFFSCREEN_PLAIN_SURFACE_INDEX,
        fptr!(hooked_create_offscreen_plain_surface),
        &ORIGINAL_CREATE_OFFSCREEN_PLAIN_SURFACE,
        "CreateOffscreenPlainSurface",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_SET_RENDER_TARGET_INDEX,
        fptr!(hooked_set_render_target),
        &ORIGINAL_SET_RENDER_TARGET,
        "SetRenderTarget",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_SET_DEPTH_STENCIL_SURFACE_INDEX,
        fptr!(hooked_set_depth_stencil_surface),
        &ORIGINAL_SET_DEPTH_STENCIL_SURFACE,
        "SetDepthStencilSurface",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_GET_TEXTURE_INDEX,
        fptr!(hooked_get_texture),
        &ORIGINAL_GET_TEXTURE,
        "GetTexture",
        installed,
    );
    hook_slot_helper(
        device,
        DEVICE_SET_TEXTURE_INDEX,
        fptr!(hooked_set_texture),
        &ORIGINAL_SET_TEXTURE,
        "SetTexture",
        installed,
    );
}

#[inline]
unsafe fn vtable_entry(instance: *mut c_void, index: usize) -> usize {
    let slot = vtable_slot(instance, index);
    if slot.is_null() {
        0
    } else {
        *slot
    }
}

#[inline]
unsafe fn com_add_ref(instance: *mut c_void) -> u32 {
    if instance.is_null() {
        return 0;
    }
    let f: unsafe extern "system" fn(*mut c_void) -> u32 =
        std::mem::transmute(vtable_entry(instance, 1));
    f(instance)
}

#[inline]
fn saturating_dec(counter: &AtomicU32) {
    let mut current = counter.load(Ordering::Acquire);
    while current > 0 {
        match counter.compare_exchange_weak(
            current,
            current - 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(next) => current = next,
        }
    }
}

#[inline]
unsafe fn com_release(instance: *mut c_void) -> u32 {
    if instance.is_null() {
        return 0;
    }
    let f: unsafe extern "system" fn(*mut c_void) -> u32 =
        std::mem::transmute(vtable_entry(instance, 2));
    f(instance)
}

#[inline]
unsafe fn is_managed_tex_proxy(ptr: *mut c_void) -> bool {
    if ptr.is_null() {
        return false;
    }
    let Some(vt) = MANAGED_TEX_VTABLE.get() else {
        return false;
    };
    *(ptr as *const *const usize) == vt.as_ptr()
}

#[inline]
unsafe fn is_managed_cube_proxy(ptr: *mut c_void) -> bool {
    if ptr.is_null() {
        return false;
    }
    let Some(vt) = MANAGED_CUBE_VTABLE.get() else {
        return false;
    };
    *(ptr as *const *const usize) == vt.as_ptr()
}

#[inline]
unsafe fn is_managed_surf_proxy(ptr: *mut c_void) -> bool {
    if ptr.is_null() {
        return false;
    }
    let Some(vt) = MANAGED_SURF_VTABLE.get() else {
        return false;
    };
    *(ptr as *const *const usize) == vt.as_ptr()
}

unsafe fn unwrap_gpu_texture_and_sync(tex: *mut c_void) -> *mut c_void {
    if is_managed_tex_proxy(tex) {
        let proxy = &*(tex as *const ManagedTextureProxy);
        proxy.sync_if_dirty();
        proxy.gpu_tex
    } else if is_managed_cube_proxy(tex) {
        let proxy = &*(tex as *const ManagedCubeTextureProxy);
        proxy.sync_if_dirty();
        proxy.gpu_cube
    } else {
        tex
    }
}

unsafe fn unwrap_sys_texture(tex: *mut c_void) -> *mut c_void {
    if is_managed_tex_proxy(tex) {
        (*(tex as *const ManagedTextureProxy)).sys_tex
    } else if is_managed_cube_proxy(tex) {
        (*(tex as *const ManagedCubeTextureProxy)).sys_cube
    } else {
        tex
    }
}

unsafe fn unwrap_gpu_texture_nosync(tex: *mut c_void) -> (*mut c_void, bool) {
    if is_managed_tex_proxy(tex) {
        let proxy = &*(tex as *const ManagedTextureProxy);
        proxy.dirty.store(false, Ordering::Release);
        (proxy.gpu_tex, true)
    } else if is_managed_cube_proxy(tex) {
        let proxy = &*(tex as *const ManagedCubeTextureProxy);
        proxy.dirty.store(false, Ordering::Release);
        (proxy.gpu_cube, true)
    } else {
        (tex, false)
    }
}

unsafe fn unwrap_gpu_surface(surf: *mut c_void, sync_parent: bool) -> *mut c_void {
    if is_managed_surf_proxy(surf) {
        let proxy = &*(surf as *const ManagedSurfaceProxy);
        if sync_parent {
            proxy.sync_parent();
        }
        proxy.gpu_surf
    } else {
        surf
    }
}

unsafe fn unwrap_sys_surface(surf: *mut c_void) -> (*mut c_void, Option<*mut ManagedSurfaceProxy>) {
    if is_managed_surf_proxy(surf) {
        let proxy = surf as *mut ManagedSurfaceProxy;
        ((*proxy).sys_surf, Some(proxy))
    } else {
        (surf, None)
    }
}

impl ManagedTextureProxy {
    unsafe fn sync_if_dirty(&self) {
        if self.lock_count.load(Ordering::Acquire) != 0 {
            return;
        }
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let add_dirty: unsafe extern "system" fn(*mut c_void, *const c_void) -> i32 =
            std::mem::transmute(vtable_entry(self.sys_tex, 21));
        let _ = add_dirty(self.sys_tex, ptr::null());

        let update_addr = ORIGINAL_UPDATE_TEXTURE.load(Ordering::SeqCst);
        if update_addr == 0 {
            return;
        }
        let update: UpdateTextureFn = std::mem::transmute(update_addr);
        let hr = update(self.device, self.sys_tex, self.gpu_tex);
        if hr < 0 {
            if !LOGGED_UPDATE_FAIL.swap(true, Ordering::AcqRel) {
                log_warn(&format!(
                    "D3D9Ex: UpdateTexture failed for managed texture (hr=0x{:08X})",
                    hr as u32
                ));
            }
            return;
        }
        if self.is_autogen_mipmap {
            let gen_mips: unsafe extern "system" fn(*mut c_void) =
                std::mem::transmute(vtable_entry(self.gpu_tex, 16));
            gen_mips(self.gpu_tex);
        }
    }
}

impl ManagedCubeTextureProxy {
    unsafe fn sync_if_dirty(&self) {
        if self.lock_count.load(Ordering::Acquire) != 0 {
            return;
        }
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return;
        }
        let add_dirty: unsafe extern "system" fn(*mut c_void, u32, *const c_void) -> i32 =
            std::mem::transmute(vtable_entry(self.sys_cube, 21));
        for face in 0..6u32 {
            let _ = add_dirty(self.sys_cube, face, ptr::null());
        }

        let update_addr = ORIGINAL_UPDATE_TEXTURE.load(Ordering::SeqCst);
        if update_addr == 0 {
            return;
        }
        let update: UpdateTextureFn = std::mem::transmute(update_addr);
        let hr = update(self.device, self.sys_cube, self.gpu_cube);
        if hr < 0 {
            if !LOGGED_UPDATE_FAIL.swap(true, Ordering::AcqRel) {
                log_warn(&format!(
                    "D3D9Ex: UpdateTexture failed for managed cube texture (hr=0x{:08X})",
                    hr as u32
                ));
            }
            return;
        }
        if self.is_autogen_mipmap {
            let gen_mips: unsafe extern "system" fn(*mut c_void) =
                std::mem::transmute(vtable_entry(self.gpu_cube, 16));
            gen_mips(self.gpu_cube);
        }
    }
}

impl ManagedSurfaceProxy {
    unsafe fn sync_parent(&self) {
        if self.parent_is_cube {
            (*(self.parent as *const ManagedCubeTextureProxy)).sync_if_dirty();
        } else {
            (*(self.parent as *const ManagedTextureProxy)).sync_if_dirty();
        }
    }

    unsafe fn parent_lock_inc(&self, writable: bool) {
        if self.parent_is_cube {
            let p = &*(self.parent as *const ManagedCubeTextureProxy);
            p.lock_count.fetch_add(1, Ordering::AcqRel);
            if writable {
                p.dirty.store(true, Ordering::Release);
            }
        } else {
            let p = &*(self.parent as *const ManagedTextureProxy);
            p.lock_count.fetch_add(1, Ordering::AcqRel);
            if writable {
                p.dirty.store(true, Ordering::Release);
            }
        }
    }

    unsafe fn parent_lock_dec(&self) {
        let counter = if self.parent_is_cube {
            &(*(self.parent as *const ManagedCubeTextureProxy)).lock_count
        } else {
            &(*(self.parent as *const ManagedTextureProxy)).lock_count
        };
        saturating_dec(counter);
    }

    unsafe fn parent_mark_dirty(&self) {
        if self.parent_is_cube {
            (*(self.parent as *const ManagedCubeTextureProxy))
                .dirty
                .store(true, Ordering::Release);
        } else {
            (*(self.parent as *const ManagedTextureProxy))
                .dirty
                .store(true, Ordering::Release);
        }
    }
}

// ============================================================================
// Device hooks
// ============================================================================

unsafe extern "system" fn hooked_evict_managed_resources(_this: *mut c_void) -> i32 {
    D3D_OK
}

unsafe extern "system" fn hooked_create_texture(
    this: *mut c_void,
    width: u32,
    height: u32,
    levels: u32,
    usage: u32,
    format: u32,
    pool: u32,
    texture: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_TEXTURE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: CreateTextureFn = std::mem::transmute(addr);
    if pool != D3DPOOL_MANAGED || texture.is_null() {
        return original(
            this,
            width,
            height,
            levels,
            usage,
            format,
            pool,
            texture,
            shared_handle,
        );
    }

    log_managed_once(METHOD_TEXTURE, format, usage, levels == 0, || {
        format!(
            "D3D9Ex: CreateTexture(MANAGED) {width}x{height} levels={levels} usage=0x{usage:X} fmt={format}"
        )
    });

    let mut gpu_tex = ptr::null_mut();
    let gpu_hr = original(
        this,
        width,
        height,
        levels,
        usage,
        format,
        D3DPOOL_DEFAULT,
        &mut gpu_tex,
        shared_handle,
    );
    if gpu_hr < 0 || gpu_tex.is_null() {
        log_warn(&format!(
            "D3D9Ex: CreateTexture DEFAULT fallback failed {width}x{height} levels={levels} usage=0x{usage:X} fmt={format} hr=0x{:08X}",
            gpu_hr as u32
        ));
        return gpu_hr;
    }

    let is_autogen = levels == 0 && (usage & D3DUSAGE_AUTOGENMIPMAP) != 0;
    let sys_levels = if is_autogen { 1 } else { levels };
    let mut sys_tex = ptr::null_mut();
    let sys_hr = original(
        this,
        width,
        height,
        sys_levels,
        0,
        format,
        D3DPOOL_SYSTEMMEM,
        &mut sys_tex,
        ptr::null_mut(),
    );
    if sys_hr < 0 || sys_tex.is_null() {
        log_warn(&format!(
            "D3D9Ex: CreateTexture SYSTEMMEM shadow failed {width}x{height} levels={sys_levels} fmt={format} hr=0x{:08X}; retrying DYNAMIC DEFAULT",
            sys_hr as u32
        ));
        com_release(gpu_tex);
        let mut dyn_tex = ptr::null_mut();
        let dyn_hr = original(
            this,
            width,
            height,
            levels,
            usage | D3DUSAGE_DYNAMIC,
            format,
            D3DPOOL_DEFAULT,
            &mut dyn_tex,
            shared_handle,
        );
        if dyn_hr >= 0 && !dyn_tex.is_null() {
            *texture = dyn_tex;
            return dyn_hr;
        }
        return original(
            this,
            width,
            height,
            levels,
            usage,
            format,
            D3DPOOL_DEFAULT,
            texture,
            shared_handle,
        );
    }

    let proxy = Box::into_raw(Box::new(ManagedTextureProxy {
        vtable: tex_vtable(),
        ref_count: AtomicU32::new(1),
        device: this,
        gpu_tex,
        sys_tex,
        dirty: AtomicBool::new(false),
        lock_count: AtomicU32::new(0),
        is_autogen_mipmap: is_autogen,
    }))
    .cast::<c_void>();
    register_gpu_proxy(gpu_tex, proxy);
    *texture = proxy;
    D3D_OK
}

unsafe extern "system" fn hooked_create_volume_texture(
    this: *mut c_void,
    width: u32,
    height: u32,
    depth: u32,
    levels: u32,
    usage: u32,
    format: u32,
    pool: u32,
    volume_texture: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_VOLUME_TEXTURE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: CreateVolumeTextureFn = std::mem::transmute(addr);
    if pool != D3DPOOL_MANAGED {
        return original(
            this,
            width,
            height,
            depth,
            levels,
            usage,
            format,
            pool,
            volume_texture,
            shared_handle,
        );
    }

    log_managed_once(METHOD_VOLUME_TEXTURE, format, usage, levels == 0, || {
        format!(
            "D3D9Ex: CreateVolumeTexture(MANAGED) {width}x{height}x{depth} levels={levels} usage=0x{usage:X} fmt={format} -> DEFAULT fallback"
        )
    });

    let hr = original(
        this,
        width,
        height,
        depth,
        levels,
        usage,
        format,
        D3DPOOL_DEFAULT,
        volume_texture,
        shared_handle,
    );
    if hr >= 0 {
        return hr;
    }
    original(
        this,
        width,
        height,
        depth,
        levels,
        usage | D3DUSAGE_DYNAMIC,
        format,
        D3DPOOL_DEFAULT,
        volume_texture,
        shared_handle,
    )
}

unsafe extern "system" fn hooked_create_cube_texture(
    this: *mut c_void,
    edge_length: u32,
    levels: u32,
    usage: u32,
    format: u32,
    pool: u32,
    cube_texture: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_CUBE_TEXTURE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: CreateCubeTextureFn = std::mem::transmute(addr);
    if pool != D3DPOOL_MANAGED || cube_texture.is_null() {
        return original(
            this,
            edge_length,
            levels,
            usage,
            format,
            pool,
            cube_texture,
            shared_handle,
        );
    }

    log_managed_once(METHOD_CUBE_TEXTURE, format, usage, levels == 0, || {
        format!(
            "D3D9Ex: CreateCubeTexture(MANAGED) edge={edge_length} levels={levels} usage=0x{usage:X} fmt={format}"
        )
    });

    let mut gpu_cube = ptr::null_mut();
    let gpu_hr = original(
        this,
        edge_length,
        levels,
        usage,
        format,
        D3DPOOL_DEFAULT,
        &mut gpu_cube,
        shared_handle,
    );
    if gpu_hr < 0 || gpu_cube.is_null() {
        log_warn(&format!(
            "D3D9Ex: CreateCubeTexture DEFAULT fallback failed edge={edge_length} levels={levels} usage=0x{usage:X} fmt={format} hr=0x{:08X}",
            gpu_hr as u32
        ));
        return gpu_hr;
    }

    let is_autogen = levels == 0 && (usage & D3DUSAGE_AUTOGENMIPMAP) != 0;
    let sys_levels = if is_autogen { 1 } else { levels };
    let mut sys_cube = ptr::null_mut();
    let sys_hr = original(
        this,
        edge_length,
        sys_levels,
        0,
        format,
        D3DPOOL_SYSTEMMEM,
        &mut sys_cube,
        ptr::null_mut(),
    );
    if sys_hr < 0 || sys_cube.is_null() {
        log_warn(&format!(
            "D3D9Ex: CreateCubeTexture SYSTEMMEM shadow failed edge={edge_length} levels={sys_levels} fmt={format} hr=0x{:08X}; retrying DYNAMIC DEFAULT",
            sys_hr as u32
        ));
        com_release(gpu_cube);
        let mut dyn_cube = ptr::null_mut();
        let dyn_hr = original(
            this,
            edge_length,
            levels,
            usage | D3DUSAGE_DYNAMIC,
            format,
            D3DPOOL_DEFAULT,
            &mut dyn_cube,
            shared_handle,
        );
        if dyn_hr >= 0 && !dyn_cube.is_null() {
            *cube_texture = dyn_cube;
            return dyn_hr;
        }
        return original(
            this,
            edge_length,
            levels,
            usage,
            format,
            D3DPOOL_DEFAULT,
            cube_texture,
            shared_handle,
        );
    }

    let proxy = Box::into_raw(Box::new(ManagedCubeTextureProxy {
        vtable: cube_vtable(),
        ref_count: AtomicU32::new(1),
        device: this,
        gpu_cube,
        sys_cube,
        dirty: AtomicBool::new(false),
        lock_count: AtomicU32::new(0),
        is_autogen_mipmap: is_autogen,
    }))
    .cast::<c_void>();
    register_gpu_proxy(gpu_cube, proxy);
    *cube_texture = proxy;
    D3D_OK
}

unsafe extern "system" fn hooked_create_vertex_buffer(
    this: *mut c_void,
    length: u32,
    usage: u32,
    fvf: u32,
    pool: u32,
    buffer: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_VERTEX_BUFFER.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: CreateVertexBufferFn = std::mem::transmute(addr);
    if pool != D3DPOOL_MANAGED {
        return original(this, length, usage, fvf, pool, buffer, shared_handle);
    }

    log_managed_once(METHOD_VERTEX_BUFFER, fvf, usage, false, || {
        format!("D3D9Ex: CreateVertexBuffer(MANAGED) len={length} usage=0x{usage:X} fvf=0x{fvf:X} -> DEFAULT")
    });

    let hr = original(
        this,
        length,
        usage,
        fvf,
        D3DPOOL_DEFAULT,
        buffer,
        shared_handle,
    );
    if hr >= 0 {
        return hr;
    }
    original(
        this,
        length,
        usage | D3DUSAGE_DYNAMIC,
        fvf,
        D3DPOOL_DEFAULT,
        buffer,
        shared_handle,
    )
}

unsafe extern "system" fn hooked_create_index_buffer(
    this: *mut c_void,
    length: u32,
    usage: u32,
    format: u32,
    pool: u32,
    buffer: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_INDEX_BUFFER.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: CreateIndexBufferFn = std::mem::transmute(addr);
    if pool != D3DPOOL_MANAGED {
        return original(this, length, usage, format, pool, buffer, shared_handle);
    }

    log_managed_once(METHOD_INDEX_BUFFER, format, usage, false, || {
        format!("D3D9Ex: CreateIndexBuffer(MANAGED) len={length} usage=0x{usage:X} fmt={format} -> DEFAULT")
    });

    let hr = original(
        this,
        length,
        usage,
        format,
        D3DPOOL_DEFAULT,
        buffer,
        shared_handle,
    );
    if hr >= 0 {
        return hr;
    }
    original(
        this,
        length,
        usage | D3DUSAGE_DYNAMIC,
        format,
        D3DPOOL_DEFAULT,
        buffer,
        shared_handle,
    )
}

unsafe extern "system" fn hooked_create_offscreen_plain_surface(
    this: *mut c_void,
    width: u32,
    height: u32,
    format: u32,
    pool: u32,
    surface: *mut *mut c_void,
    shared_handle: *mut usize,
) -> i32 {
    let addr = ORIGINAL_CREATE_OFFSCREEN_PLAIN_SURFACE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: CreateOffscreenPlainSurfaceFn = std::mem::transmute(addr);
    if pool != D3DPOOL_MANAGED {
        return original(this, width, height, format, pool, surface, shared_handle);
    }

    log_managed_once(METHOD_OFFSCREEN_SURFACE, format, 0, false, || {
        format!(
            "D3D9Ex: CreateOffscreenPlainSurface(MANAGED) {width}x{height} fmt={format} -> SYSTEMMEM"
        )
    });

    original(
        this,
        width,
        height,
        format,
        D3DPOOL_SYSTEMMEM,
        surface,
        shared_handle,
    )
}

unsafe extern "system" fn hooked_update_surface(
    this: *mut c_void,
    source_surface: *mut c_void,
    source_rect: *const c_void,
    dest_surface: *mut c_void,
    dest_point: *const c_void,
) -> i32 {
    let addr = ORIGINAL_UPDATE_SURFACE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: UpdateSurfaceFn = std::mem::transmute(addr);
    let (src, _) = unwrap_sys_surface(source_surface);
    let dst = unwrap_gpu_surface(dest_surface, false);
    original(this, src, source_rect, dst, dest_point)
}

unsafe extern "system" fn hooked_update_texture(
    this: *mut c_void,
    source_texture: *mut c_void,
    dest_texture: *mut c_void,
) -> i32 {
    let addr = ORIGINAL_UPDATE_TEXTURE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: UpdateTextureFn = std::mem::transmute(addr);
    let src = unwrap_sys_texture(source_texture);
    let (dst, _was_proxy) = unwrap_gpu_texture_nosync(dest_texture);
    original(this, src, dst)
}

unsafe extern "system" fn hooked_get_render_target_data(
    this: *mut c_void,
    render_target: *mut c_void,
    dest_surface: *mut c_void,
) -> i32 {
    let addr = ORIGINAL_GET_RENDER_TARGET_DATA.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: GetRenderTargetDataFn = std::mem::transmute(addr);
    let rt = unwrap_gpu_surface(render_target, false);
    let (dst, dst_proxy) = unwrap_sys_surface(dest_surface);
    let hr = original(this, rt, dst);
    if hr >= 0 {
        if let Some(proxy) = dst_proxy {
            (*proxy).parent_mark_dirty();
        }
    }
    hr
}

unsafe extern "system" fn hooked_stretch_rect(
    this: *mut c_void,
    source_surface: *mut c_void,
    source_rect: *const c_void,
    dest_surface: *mut c_void,
    dest_rect: *const c_void,
    filter: u32,
) -> i32 {
    let addr = ORIGINAL_STRETCH_RECT.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: StretchRectFn = std::mem::transmute(addr);
    let src = unwrap_gpu_surface(source_surface, true);
    let dst = unwrap_gpu_surface(dest_surface, false);
    original(this, src, source_rect, dst, dest_rect, filter)
}

unsafe extern "system" fn hooked_color_fill(
    this: *mut c_void,
    surface: *mut c_void,
    rect: *const c_void,
    color: u32,
) -> i32 {
    let addr = ORIGINAL_COLOR_FILL.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: ColorFillFn = std::mem::transmute(addr);
    let dst = unwrap_gpu_surface(surface, false);
    original(this, dst, rect, color)
}

unsafe extern "system" fn hooked_set_render_target(
    this: *mut c_void,
    render_target_index: u32,
    render_target: *mut c_void,
) -> i32 {
    let addr = ORIGINAL_SET_RENDER_TARGET.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: SetRenderTargetFn = std::mem::transmute(addr);
    let rt = unwrap_gpu_surface(render_target, false);
    original(this, render_target_index, rt)
}

unsafe extern "system" fn hooked_set_depth_stencil_surface(
    this: *mut c_void,
    depth_stencil: *mut c_void,
) -> i32 {
    let addr = ORIGINAL_SET_DEPTH_STENCIL_SURFACE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: SetDepthStencilSurfaceFn = std::mem::transmute(addr);
    let ds = unwrap_gpu_surface(depth_stencil, false);
    original(this, ds)
}

unsafe extern "system" fn hooked_get_texture(
    this: *mut c_void,
    stage: u32,
    texture: *mut *mut c_void,
) -> i32 {
    let addr = ORIGINAL_GET_TEXTURE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: GetTextureFn = std::mem::transmute(addr);
    let hr = original(this, stage, texture);
    if hr >= 0 && !texture.is_null() && !(*texture).is_null() {
        let gpu = *texture;
        if let Some(proxy) = lookup_gpu_proxy(gpu) {
            com_add_ref(proxy);
            com_release(gpu);
            *texture = proxy;
        }
    }
    hr
}

unsafe extern "system" fn hooked_set_texture(
    this: *mut c_void,
    stage: u32,
    texture: *mut c_void,
) -> i32 {
    let addr = ORIGINAL_SET_TEXTURE.load(Ordering::SeqCst);
    if addr == 0 {
        return D3DERR_INVALIDCALL;
    }
    let original: SetTextureFn = std::mem::transmute(addr);
    let unwrapped = unwrap_gpu_texture_and_sync(texture);
    original(this, stage, unwrapped)
}

// ============================================================================
// Common forwarding helpers for IDirect3DResource9 / IDirect3DBaseTexture9
// ============================================================================

macro_rules! forward_tex_gpu_i32 {
    ($name:ident, $proxy:ty, $field:ident, $idx:expr $(, $arg:ident: $ty:ty)*) => {
        unsafe extern "system" fn $name(this: *mut $proxy $(, $arg: $ty)*) -> i32 {
            let gpu = (*this).$field;
            let f: unsafe extern "system" fn(*mut c_void $(, $ty)*) -> i32 =
                std::mem::transmute(vtable_entry(gpu, $idx));
            f(gpu $(, $arg)*)
        }
    };
}

macro_rules! forward_tex_gpu_u32 {
    ($name:ident, $proxy:ty, $field:ident, $idx:expr $(, $arg:ident: $ty:ty)*) => {
        unsafe extern "system" fn $name(this: *mut $proxy $(, $arg: $ty)*) -> u32 {
            let gpu = (*this).$field;
            let f: unsafe extern "system" fn(*mut c_void $(, $ty)*) -> u32 =
                std::mem::transmute(vtable_entry(gpu, $idx));
            f(gpu $(, $arg)*)
        }
    };
}

macro_rules! forward_tex_gpu_void {
    ($name:ident, $proxy:ty, $field:ident, $idx:expr) => {
        unsafe extern "system" fn $name(this: *mut $proxy) {
            let gpu = (*this).$field;
            let f: unsafe extern "system" fn(*mut c_void) =
                std::mem::transmute(vtable_entry(gpu, $idx));
            f(gpu)
        }
    };
}

// ============================================================================
// ManagedTextureProxy (IDirect3DTexture9, 22 slots)
// ============================================================================

fn tex_vtable() -> *const usize {
    MANAGED_TEX_VTABLE
        .get_or_init(|| {
            Box::new([
                fptr!(tex_query_interface),
                fptr!(tex_add_ref),
                fptr!(tex_release),
                fptr!(tex_get_device),
                fptr!(tex_set_private_data),
                fptr!(tex_get_private_data),
                fptr!(tex_free_private_data),
                fptr!(tex_set_priority),
                fptr!(tex_get_priority),
                fptr!(tex_preload),
                fptr!(tex_get_type),
                fptr!(tex_set_lod),
                fptr!(tex_get_lod),
                fptr!(tex_get_level_count),
                fptr!(tex_set_autogen_filter_type),
                fptr!(tex_get_autogen_filter_type),
                fptr!(tex_generate_mip_sub_levels),
                fptr!(tex_get_level_desc),
                fptr!(tex_get_surface_level),
                fptr!(tex_lock_rect),
                fptr!(tex_unlock_rect),
                fptr!(tex_add_dirty_rect),
            ])
        })
        .as_ptr()
}

unsafe extern "system" fn tex_query_interface(
    this: *mut ManagedTextureProxy,
    riid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = ptr::null_mut();
    if riid.is_null() {
        return E_NOINTERFACE;
    }
    let id = *riid;
    if id == IID_IUNKNOWN
        || id == IID_IDIRECT3D_RESOURCE9
        || id == IID_IDIRECT3D_BASE_TEXTURE9
        || id == IID_IDIRECT3D_TEXTURE9
    {
        tex_add_ref(this);
        *out = this.cast();
        return D3D_OK;
    }
    E_NOINTERFACE
}

unsafe extern "system" fn tex_add_ref(this: *mut ManagedTextureProxy) -> u32 {
    (*this).ref_count.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn tex_release(this: *mut ManagedTextureProxy) -> u32 {
    let prev = (*this).ref_count.fetch_sub(1, Ordering::AcqRel);
    let remaining = prev.saturating_sub(1);
    if remaining == 0 {
        let proxy = Box::from_raw(this);
        unregister_gpu_proxy(proxy.gpu_tex);
        com_release(proxy.sys_tex);
        com_release(proxy.gpu_tex);
    }
    remaining
}

forward_tex_gpu_i32!(tex_get_device, ManagedTextureProxy, gpu_tex, 3, pp_device: *mut *mut c_void);
forward_tex_gpu_i32!(tex_set_private_data, ManagedTextureProxy, gpu_tex, 4, refguid: *const Guid, data: *const c_void, size: u32, flags: u32);
forward_tex_gpu_i32!(tex_get_private_data, ManagedTextureProxy, gpu_tex, 5, refguid: *const Guid, data: *mut c_void, size: *mut u32);
forward_tex_gpu_i32!(tex_free_private_data, ManagedTextureProxy, gpu_tex, 6, refguid: *const Guid);
forward_tex_gpu_u32!(tex_set_priority, ManagedTextureProxy, gpu_tex, 7, priority: u32);
forward_tex_gpu_u32!(tex_get_priority, ManagedTextureProxy, gpu_tex, 8);
forward_tex_gpu_void!(tex_preload, ManagedTextureProxy, gpu_tex, 9);
forward_tex_gpu_u32!(tex_get_type, ManagedTextureProxy, gpu_tex, 10);
forward_tex_gpu_u32!(tex_set_lod, ManagedTextureProxy, gpu_tex, 11, lod: u32);
forward_tex_gpu_u32!(tex_get_lod, ManagedTextureProxy, gpu_tex, 12);
forward_tex_gpu_u32!(tex_get_level_count, ManagedTextureProxy, gpu_tex, 13);
forward_tex_gpu_i32!(tex_set_autogen_filter_type, ManagedTextureProxy, gpu_tex, 14, filter: u32);
forward_tex_gpu_u32!(
    tex_get_autogen_filter_type,
    ManagedTextureProxy,
    gpu_tex,
    15
);
forward_tex_gpu_void!(
    tex_generate_mip_sub_levels,
    ManagedTextureProxy,
    gpu_tex,
    16
);

unsafe extern "system" fn tex_get_level_desc(
    this: *mut ManagedTextureProxy,
    level: u32,
    desc: *mut D3dSurfaceDesc,
) -> i32 {
    let gpu = (*this).gpu_tex;
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut D3dSurfaceDesc) -> i32 =
        std::mem::transmute(vtable_entry(gpu, 17));
    let hr = f(gpu, level, desc);
    if hr >= 0 && !desc.is_null() {
        (*desc).pool = D3DPOOL_MANAGED;
    }
    hr
}

unsafe extern "system" fn tex_get_surface_level(
    this: *mut ManagedTextureProxy,
    level: u32,
    surface_out: *mut *mut c_void,
) -> i32 {
    if surface_out.is_null() {
        return E_POINTER;
    }
    *surface_out = ptr::null_mut();

    let mut gpu_surf = ptr::null_mut();
    let get_gpu: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_entry((*this).gpu_tex, 18));
    let hr = get_gpu((*this).gpu_tex, level, &mut gpu_surf);
    if hr < 0 || gpu_surf.is_null() {
        return hr;
    }

    let mut sys_surf = ptr::null_mut();
    let get_sys: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_entry((*this).sys_tex, 18));
    let sys_hr = get_sys((*this).sys_tex, level, &mut sys_surf);
    if sys_hr < 0 || sys_surf.is_null() {
        com_release(gpu_surf);
        return sys_hr;
    }

    tex_add_ref(this);
    *surface_out = Box::into_raw(Box::new(ManagedSurfaceProxy {
        vtable: surf_vtable(),
        ref_count: AtomicU32::new(1),
        parent: this.cast(),
        parent_is_cube: false,
        gpu_surf,
        sys_surf,
    }))
    .cast();
    D3D_OK
}

unsafe extern "system" fn tex_lock_rect(
    this: *mut ManagedTextureProxy,
    level: u32,
    locked_rect: *mut c_void,
    rect: *const c_void,
    flags: u32,
) -> i32 {
    let sys = (*this).sys_tex;
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *const c_void, u32) -> i32 =
        std::mem::transmute(vtable_entry(sys, 19));
    let hr = f(sys, level, locked_rect, rect, flags);
    if hr >= 0 {
        (*this).lock_count.fetch_add(1, Ordering::AcqRel);
        if (flags & D3DLOCK_READONLY) == 0 {
            (*this).dirty.store(true, Ordering::Release);
        }
    }
    hr
}

unsafe extern "system" fn tex_unlock_rect(this: *mut ManagedTextureProxy, level: u32) -> i32 {
    let sys = (*this).sys_tex;
    let f: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
        std::mem::transmute(vtable_entry(sys, 20));
    let hr = f(sys, level);
    saturating_dec(&(*this).lock_count);
    hr
}

unsafe extern "system" fn tex_add_dirty_rect(
    this: *mut ManagedTextureProxy,
    dirty_rect: *const c_void,
) -> i32 {
    (*this).dirty.store(true, Ordering::Release);
    let sys = (*this).sys_tex;
    let f: unsafe extern "system" fn(*mut c_void, *const c_void) -> i32 =
        std::mem::transmute(vtable_entry(sys, 21));
    f(sys, dirty_rect)
}

// ============================================================================
// ManagedCubeTextureProxy (IDirect3DCubeTexture9, 22 slots)
// ============================================================================

fn cube_vtable() -> *const usize {
    MANAGED_CUBE_VTABLE
        .get_or_init(|| {
            Box::new([
                fptr!(cube_query_interface),
                fptr!(cube_add_ref),
                fptr!(cube_release),
                fptr!(cube_get_device),
                fptr!(cube_set_private_data),
                fptr!(cube_get_private_data),
                fptr!(cube_free_private_data),
                fptr!(cube_set_priority),
                fptr!(cube_get_priority),
                fptr!(cube_preload),
                fptr!(cube_get_type),
                fptr!(cube_set_lod),
                fptr!(cube_get_lod),
                fptr!(cube_get_level_count),
                fptr!(cube_set_autogen_filter_type),
                fptr!(cube_get_autogen_filter_type),
                fptr!(cube_generate_mip_sub_levels),
                fptr!(cube_get_level_desc),
                fptr!(cube_get_cube_map_surface),
                fptr!(cube_lock_rect),
                fptr!(cube_unlock_rect),
                fptr!(cube_add_dirty_rect),
            ])
        })
        .as_ptr()
}

unsafe extern "system" fn cube_query_interface(
    this: *mut ManagedCubeTextureProxy,
    riid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = ptr::null_mut();
    if riid.is_null() {
        return E_NOINTERFACE;
    }
    let id = *riid;
    if id == IID_IUNKNOWN
        || id == IID_IDIRECT3D_RESOURCE9
        || id == IID_IDIRECT3D_BASE_TEXTURE9
        || id == IID_IDIRECT3D_CUBE_TEXTURE9
    {
        cube_add_ref(this);
        *out = this.cast();
        return D3D_OK;
    }
    E_NOINTERFACE
}

unsafe extern "system" fn cube_add_ref(this: *mut ManagedCubeTextureProxy) -> u32 {
    (*this).ref_count.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn cube_release(this: *mut ManagedCubeTextureProxy) -> u32 {
    let prev = (*this).ref_count.fetch_sub(1, Ordering::AcqRel);
    let remaining = prev.saturating_sub(1);
    if remaining == 0 {
        let proxy = Box::from_raw(this);
        unregister_gpu_proxy(proxy.gpu_cube);
        com_release(proxy.sys_cube);
        com_release(proxy.gpu_cube);
    }
    remaining
}

forward_tex_gpu_i32!(cube_get_device, ManagedCubeTextureProxy, gpu_cube, 3, pp_device: *mut *mut c_void);
forward_tex_gpu_i32!(cube_set_private_data, ManagedCubeTextureProxy, gpu_cube, 4, refguid: *const Guid, data: *const c_void, size: u32, flags: u32);
forward_tex_gpu_i32!(cube_get_private_data, ManagedCubeTextureProxy, gpu_cube, 5, refguid: *const Guid, data: *mut c_void, size: *mut u32);
forward_tex_gpu_i32!(cube_free_private_data, ManagedCubeTextureProxy, gpu_cube, 6, refguid: *const Guid);
forward_tex_gpu_u32!(cube_set_priority, ManagedCubeTextureProxy, gpu_cube, 7, priority: u32);
forward_tex_gpu_u32!(cube_get_priority, ManagedCubeTextureProxy, gpu_cube, 8);
forward_tex_gpu_void!(cube_preload, ManagedCubeTextureProxy, gpu_cube, 9);
forward_tex_gpu_u32!(cube_get_type, ManagedCubeTextureProxy, gpu_cube, 10);
forward_tex_gpu_u32!(cube_set_lod, ManagedCubeTextureProxy, gpu_cube, 11, lod: u32);
forward_tex_gpu_u32!(cube_get_lod, ManagedCubeTextureProxy, gpu_cube, 12);
forward_tex_gpu_u32!(cube_get_level_count, ManagedCubeTextureProxy, gpu_cube, 13);
forward_tex_gpu_i32!(cube_set_autogen_filter_type, ManagedCubeTextureProxy, gpu_cube, 14, filter: u32);
forward_tex_gpu_u32!(
    cube_get_autogen_filter_type,
    ManagedCubeTextureProxy,
    gpu_cube,
    15
);
forward_tex_gpu_void!(
    cube_generate_mip_sub_levels,
    ManagedCubeTextureProxy,
    gpu_cube,
    16
);

unsafe extern "system" fn cube_get_level_desc(
    this: *mut ManagedCubeTextureProxy,
    level: u32,
    desc: *mut D3dSurfaceDesc,
) -> i32 {
    let gpu = (*this).gpu_cube;
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut D3dSurfaceDesc) -> i32 =
        std::mem::transmute(vtable_entry(gpu, 17));
    let hr = f(gpu, level, desc);
    if hr >= 0 && !desc.is_null() {
        (*desc).pool = D3DPOOL_MANAGED;
    }
    hr
}

unsafe extern "system" fn cube_get_cube_map_surface(
    this: *mut ManagedCubeTextureProxy,
    face_type: u32,
    level: u32,
    surface_out: *mut *mut c_void,
) -> i32 {
    if surface_out.is_null() {
        return E_POINTER;
    }
    *surface_out = ptr::null_mut();

    let mut gpu_surf = ptr::null_mut();
    let get_gpu: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_entry((*this).gpu_cube, 18));
    let hr = get_gpu((*this).gpu_cube, face_type, level, &mut gpu_surf);
    if hr < 0 || gpu_surf.is_null() {
        return hr;
    }

    let mut sys_surf = ptr::null_mut();
    let get_sys: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_entry((*this).sys_cube, 18));
    let sys_hr = get_sys((*this).sys_cube, face_type, level, &mut sys_surf);
    if sys_hr < 0 || sys_surf.is_null() {
        com_release(gpu_surf);
        return sys_hr;
    }

    cube_add_ref(this);
    *surface_out = Box::into_raw(Box::new(ManagedSurfaceProxy {
        vtable: surf_vtable(),
        ref_count: AtomicU32::new(1),
        parent: this.cast(),
        parent_is_cube: true,
        gpu_surf,
        sys_surf,
    }))
    .cast();
    D3D_OK
}

unsafe extern "system" fn cube_lock_rect(
    this: *mut ManagedCubeTextureProxy,
    face_type: u32,
    level: u32,
    locked_rect: *mut c_void,
    rect: *const c_void,
    flags: u32,
) -> i32 {
    let sys = (*this).sys_cube;
    let f: unsafe extern "system" fn(
        *mut c_void,
        u32,
        u32,
        *mut c_void,
        *const c_void,
        u32,
    ) -> i32 = std::mem::transmute(vtable_entry(sys, 19));
    let hr = f(sys, face_type, level, locked_rect, rect, flags);
    if hr >= 0 {
        (*this).lock_count.fetch_add(1, Ordering::AcqRel);
        if (flags & D3DLOCK_READONLY) == 0 {
            (*this).dirty.store(true, Ordering::Release);
        }
    }
    hr
}

unsafe extern "system" fn cube_unlock_rect(
    this: *mut ManagedCubeTextureProxy,
    face_type: u32,
    level: u32,
) -> i32 {
    let sys = (*this).sys_cube;
    let f: unsafe extern "system" fn(*mut c_void, u32, u32) -> i32 =
        std::mem::transmute(vtable_entry(sys, 20));
    let hr = f(sys, face_type, level);
    saturating_dec(&(*this).lock_count);
    hr
}

unsafe extern "system" fn cube_add_dirty_rect(
    this: *mut ManagedCubeTextureProxy,
    face_type: u32,
    dirty_rect: *const c_void,
) -> i32 {
    (*this).dirty.store(true, Ordering::Release);
    let sys = (*this).sys_cube;
    let f: unsafe extern "system" fn(*mut c_void, u32, *const c_void) -> i32 =
        std::mem::transmute(vtable_entry(sys, 21));
    f(sys, face_type, dirty_rect)
}

// ============================================================================
// ManagedSurfaceProxy (IDirect3DSurface9, 17 slots)
// ============================================================================

fn surf_vtable() -> *const usize {
    MANAGED_SURF_VTABLE
        .get_or_init(|| {
            Box::new([
                fptr!(surf_query_interface),
                fptr!(surf_add_ref),
                fptr!(surf_release),
                fptr!(surf_get_device),
                fptr!(surf_set_private_data),
                fptr!(surf_get_private_data),
                fptr!(surf_free_private_data),
                fptr!(surf_set_priority),
                fptr!(surf_get_priority),
                fptr!(surf_preload),
                fptr!(surf_get_type),
                fptr!(surf_get_container),
                fptr!(surf_get_desc),
                fptr!(surf_lock_rect),
                fptr!(surf_unlock_rect),
                fptr!(surf_get_dc),
                fptr!(surf_release_dc),
            ])
        })
        .as_ptr()
}

unsafe extern "system" fn surf_query_interface(
    this: *mut ManagedSurfaceProxy,
    riid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = ptr::null_mut();
    if riid.is_null() {
        return E_NOINTERFACE;
    }
    let id = *riid;
    if id == IID_IUNKNOWN || id == IID_IDIRECT3D_RESOURCE9 || id == IID_IDIRECT3D_SURFACE9 {
        surf_add_ref(this);
        *out = this.cast();
        return D3D_OK;
    }
    E_NOINTERFACE
}

unsafe extern "system" fn surf_add_ref(this: *mut ManagedSurfaceProxy) -> u32 {
    (*this).ref_count.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn surf_release(this: *mut ManagedSurfaceProxy) -> u32 {
    let prev = (*this).ref_count.fetch_sub(1, Ordering::AcqRel);
    let remaining = prev.saturating_sub(1);
    if remaining == 0 {
        let proxy = Box::from_raw(this);
        com_release(proxy.sys_surf);
        com_release(proxy.gpu_surf);
        com_release(proxy.parent);
    }
    remaining
}

forward_tex_gpu_i32!(surf_get_device, ManagedSurfaceProxy, gpu_surf, 3, pp_device: *mut *mut c_void);
forward_tex_gpu_i32!(surf_set_private_data, ManagedSurfaceProxy, gpu_surf, 4, refguid: *const Guid, data: *const c_void, size: u32, flags: u32);
forward_tex_gpu_i32!(surf_get_private_data, ManagedSurfaceProxy, gpu_surf, 5, refguid: *const Guid, data: *mut c_void, size: *mut u32);
forward_tex_gpu_i32!(surf_free_private_data, ManagedSurfaceProxy, gpu_surf, 6, refguid: *const Guid);
forward_tex_gpu_u32!(surf_set_priority, ManagedSurfaceProxy, gpu_surf, 7, priority: u32);
forward_tex_gpu_u32!(surf_get_priority, ManagedSurfaceProxy, gpu_surf, 8);
forward_tex_gpu_void!(surf_preload, ManagedSurfaceProxy, gpu_surf, 9);
forward_tex_gpu_u32!(surf_get_type, ManagedSurfaceProxy, gpu_surf, 10);

unsafe extern "system" fn surf_get_container(
    this: *mut ManagedSurfaceProxy,
    riid: *const Guid,
    container: *mut *mut c_void,
) -> i32 {
    if container.is_null() {
        return E_POINTER;
    }
    *container = ptr::null_mut();
    if !riid.is_null() {
        let id = *riid;
        let matches_parent = id == IID_IUNKNOWN
            || id == IID_IDIRECT3D_RESOURCE9
            || id == IID_IDIRECT3D_BASE_TEXTURE9
            || if (*this).parent_is_cube {
                id == IID_IDIRECT3D_CUBE_TEXTURE9
            } else {
                id == IID_IDIRECT3D_TEXTURE9
            };
        if matches_parent {
            com_add_ref((*this).parent);
            *container = (*this).parent;
            return D3D_OK;
        }
    }
    let gpu = (*this).gpu_surf;
    let f: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
        std::mem::transmute(vtable_entry(gpu, 11));
    f(gpu, riid, container)
}

unsafe extern "system" fn surf_get_desc(
    this: *mut ManagedSurfaceProxy,
    desc: *mut D3dSurfaceDesc,
) -> i32 {
    let gpu = (*this).gpu_surf;
    let f: unsafe extern "system" fn(*mut c_void, *mut D3dSurfaceDesc) -> i32 =
        std::mem::transmute(vtable_entry(gpu, 12));
    let hr = f(gpu, desc);
    if hr >= 0 && !desc.is_null() {
        (*desc).pool = D3DPOOL_MANAGED;
    }
    hr
}

unsafe extern "system" fn surf_lock_rect(
    this: *mut ManagedSurfaceProxy,
    locked_rect: *mut c_void,
    rect: *const c_void,
    flags: u32,
) -> i32 {
    let sys = (*this).sys_surf;
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, u32) -> i32 =
        std::mem::transmute(vtable_entry(sys, 13));
    let hr = f(sys, locked_rect, rect, flags);
    if hr >= 0 {
        (*this).parent_lock_inc((flags & D3DLOCK_READONLY) == 0);
    }
    hr
}

unsafe extern "system" fn surf_unlock_rect(this: *mut ManagedSurfaceProxy) -> i32 {
    let sys = (*this).sys_surf;
    let f: unsafe extern "system" fn(*mut c_void) -> i32 =
        std::mem::transmute(vtable_entry(sys, 14));
    let hr = f(sys);
    (*this).parent_lock_dec();
    hr
}

unsafe extern "system" fn surf_get_dc(this: *mut ManagedSurfaceProxy, phdc: *mut usize) -> i32 {
    let sys = (*this).sys_surf;
    let f: unsafe extern "system" fn(*mut c_void, *mut usize) -> i32 =
        std::mem::transmute(vtable_entry(sys, 15));
    f(sys, phdc)
}

unsafe extern "system" fn surf_release_dc(this: *mut ManagedSurfaceProxy, hdc: usize) -> i32 {
    let sys = (*this).sys_surf;
    let f: unsafe extern "system" fn(*mut c_void, usize) -> i32 =
        std::mem::transmute(vtable_entry(sys, 16));
    let hr = f(sys, hdc);
    if hr >= 0 {
        (*this).parent_mark_dirty();
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::d3d9::{D3dDisplayMode, D3dDisplayModeEx};

    #[test]
    fn d3d_struct_sizes_and_guid_layout_match_abi() {
        assert_eq!(std::mem::size_of::<D3dDisplayMode>(), 16);
        assert_eq!(std::mem::size_of::<D3dDisplayModeEx>(), 24);
        assert_eq!(std::mem::size_of::<D3dSurfaceDesc>(), 32);
        assert_eq!(std::mem::size_of::<Guid>(), 16);
        assert_eq!(IID_IUNKNOWN.data4[7], 0x46);
        assert_eq!(IID_IDIRECT3D_TEXTURE9.data1, 0x85C3_1227);
    }

    #[repr(C)]
    struct MockCom {
        vtable: *const usize,
    }

    static ADD_DIRTY_CALLS: AtomicU32 = AtomicU32::new(0);
    static UPDATE_TEX_CALLS: AtomicU32 = AtomicU32::new(0);
    static RELEASE_CALLS: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn mock_release(_this: *mut c_void) -> u32 {
        RELEASE_CALLS.fetch_add(1, Ordering::SeqCst);
        0
    }
    unsafe extern "system" fn mock_ok_lock(
        _this: *mut c_void,
        _level: u32,
        _locked: *mut c_void,
        _rect: *const c_void,
        _flags: u32,
    ) -> i32 {
        D3D_OK
    }
    unsafe extern "system" fn mock_ok_unlock(_this: *mut c_void, _level: u32) -> i32 {
        D3D_OK
    }
    unsafe extern "system" fn mock_add_dirty(_this: *mut c_void, _rect: *const c_void) -> i32 {
        ADD_DIRTY_CALLS.fetch_add(1, Ordering::SeqCst);
        D3D_OK
    }
    unsafe extern "system" fn mock_update_texture(
        _dev: *mut c_void,
        _src: *mut c_void,
        _dst: *mut c_void,
    ) -> i32 {
        UPDATE_TEX_CALLS.fetch_add(1, Ordering::SeqCst);
        D3D_OK
    }
    unsafe extern "system" fn mock_get_desc(_this: *mut c_void, desc: *mut D3dSurfaceDesc) -> i32 {
        (*desc).pool = D3DPOOL_DEFAULT;
        D3D_OK
    }
    unsafe extern "system" fn mock_surf_lock(
        _this: *mut c_void,
        _locked: *mut c_void,
        _rect: *const c_void,
        _flags: u32,
    ) -> i32 {
        D3D_OK
    }
    unsafe extern "system" fn mock_surf_unlock(_this: *mut c_void) -> i32 {
        D3D_OK
    }

    #[test]
    fn managed_texture_sync_state_machine_and_surface_propagation() {
        let mut tex_vt = [0usize; 22];
        tex_vt[2] = fptr!(mock_release);
        tex_vt[19] = fptr!(mock_ok_lock);
        tex_vt[20] = fptr!(mock_ok_unlock);
        tex_vt[21] = fptr!(mock_add_dirty);

        let mut surf_vt = [0usize; 17];
        surf_vt[2] = fptr!(mock_release);
        surf_vt[12] = fptr!(mock_get_desc);
        surf_vt[13] = fptr!(mock_surf_lock);
        surf_vt[14] = fptr!(mock_surf_unlock);

        let mut gpu_tex = MockCom {
            vtable: tex_vt.as_ptr(),
        };
        let mut sys_tex = MockCom {
            vtable: tex_vt.as_ptr(),
        };
        let mut gpu_surf = MockCom {
            vtable: surf_vt.as_ptr(),
        };
        let mut sys_surf = MockCom {
            vtable: surf_vt.as_ptr(),
        };

        let prev_update =
            ORIGINAL_UPDATE_TEXTURE.swap(fptr!(mock_update_texture), Ordering::SeqCst);
        ADD_DIRTY_CALLS.store(0, Ordering::SeqCst);
        UPDATE_TEX_CALLS.store(0, Ordering::SeqCst);
        RELEASE_CALLS.store(0, Ordering::SeqCst);

        unsafe {
            let tex_proxy = Box::into_raw(Box::new(ManagedTextureProxy {
                vtable: tex_vtable(),
                ref_count: AtomicU32::new(1),
                device: ptr::null_mut(),
                gpu_tex: (&mut gpu_tex as *mut MockCom).cast(),
                sys_tex: (&mut sys_tex as *mut MockCom).cast(),
                dirty: AtomicBool::new(false),
                lock_count: AtomicU32::new(0),
                is_autogen_mipmap: false,
            }));

            // 1. READONLY 锁不会触发上传
            assert_eq!(
                tex_lock_rect(tex_proxy, 0, ptr::null_mut(), ptr::null(), D3DLOCK_READONLY),
                D3D_OK
            );
            assert_eq!(tex_unlock_rect(tex_proxy, 0), D3D_OK);
            assert_eq!(
                unwrap_gpu_texture_and_sync(tex_proxy.cast()),
                (&mut gpu_tex as *mut MockCom).cast()
            );
            assert_eq!(UPDATE_TEX_CALLS.load(Ordering::SeqCst), 0);

            // 2. 写锁未释放前不上传，解锁后只上传一次
            assert_eq!(
                tex_lock_rect(tex_proxy, 0, ptr::null_mut(), ptr::null(), 0),
                D3D_OK
            );
            (*tex_proxy).sync_if_dirty();
            assert_eq!(UPDATE_TEX_CALLS.load(Ordering::SeqCst), 0);
            assert_eq!(tex_unlock_rect(tex_proxy, 0), D3D_OK);
            (*tex_proxy).sync_if_dirty();
            assert_eq!(ADD_DIRTY_CALLS.load(Ordering::SeqCst), 1);
            assert_eq!(UPDATE_TEX_CALLS.load(Ordering::SeqCst), 1);
            (*tex_proxy).sync_if_dirty();
            assert_eq!(UPDATE_TEX_CALLS.load(Ordering::SeqCst), 1);

            // 3. Surface GetDesc 还原 D3DPOOL_MANAGED，写锁传播 dirty 到父纹理
            tex_add_ref(tex_proxy);
            let surf_proxy = Box::into_raw(Box::new(ManagedSurfaceProxy {
                vtable: surf_vtable(),
                ref_count: AtomicU32::new(1),
                parent: tex_proxy.cast(),
                parent_is_cube: false,
                gpu_surf: (&mut gpu_surf as *mut MockCom).cast(),
                sys_surf: (&mut sys_surf as *mut MockCom).cast(),
            }));
            let mut desc = D3dSurfaceDesc::default();
            assert_eq!(surf_get_desc(surf_proxy, &mut desc), D3D_OK);
            assert_eq!(desc.pool, D3DPOOL_MANAGED);
            assert_eq!(
                surf_lock_rect(surf_proxy, ptr::null_mut(), ptr::null(), 0),
                D3D_OK
            );
            assert_eq!(surf_unlock_rect(surf_proxy), D3D_OK);
            (*tex_proxy).sync_if_dirty();
            assert_eq!(UPDATE_TEX_CALLS.load(Ordering::SeqCst), 2);

            // 4. 原生对象直通拆包
            assert_eq!(
                unwrap_gpu_texture_and_sync((&mut gpu_tex as *mut MockCom).cast()),
                (&mut gpu_tex as *mut MockCom).cast()
            );

            assert_eq!(surf_release(surf_proxy), 0);
            assert_eq!(tex_release(tex_proxy), 0);
            assert_eq!(RELEASE_CALLS.load(Ordering::SeqCst), 4);
        }

        ORIGINAL_UPDATE_TEXTURE.store(prev_update, Ordering::SeqCst);
    }
}
