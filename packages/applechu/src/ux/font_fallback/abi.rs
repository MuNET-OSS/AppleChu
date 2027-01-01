use std::ffi::c_void;

pub(super) const ATLAS_SIZE: u32 = 1024;
pub(super) const ATLAS_FORMAT_A4R4G4B4: u32 = 4;
pub(super) const ATLAS_CLEAR_A4R4G4B4: u16 = 0x0FFF;
pub(super) const GLYPH_MARGIN: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct GlyphKey {
    pub codepoint: u16,
    pub _pad0: u16,
    pub _unknown4: u32,
    pub style_flags: u32,
}

#[repr(C)]
pub(super) struct GlyphData {
    pub _reserved0: u32,
    pub font_slot_id: u16,
    pub codepoint: u16,
    pub style_flags: u32,
    pub _reserved1: u32,
    pub atlas_x: u32,
    pub atlas_y: u32,
    pub sampler: *mut c_void,
    pub inv_tex_w: f32,
    pub inv_tex_h: f32,
    pub margin: i32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub glyph_w: u32,
    pub glyph_h: u32,
    pub line_height: u32,
    pub advance_x: u32,
    pub advance_y: u32,
    pub _pad: [u32; 6],
    pub uv_tl: [f32; 2],
    pub uv_tr: [f32; 2],
    pub uv_bl: [f32; 2],
    pub uv_br: [f32; 2],
    pub is_rotated: u16,
    pub _tail_pad: u16,
}

// SEGA fennel::Texture::lock 输出结构 (+0x00 像素指针 +0x04 行字节步长 非 D3D9 D3DLOCKED_RECT)
#[repr(C)]
pub(super) struct LockedRect {
    pub pixels: *mut u8,
    pub pitch_bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FontFallbackSymbols {
    pub get_glyph_fn: usize,
    pub tex_create_fn: usize,
    pub sampler_create_fn: usize,
    pub tex_allocate_fn: usize,
    pub tex_lock_fn: usize,
    pub tex_unlock_fn: usize,
    pub sampler_set_tex_fn: usize,
    pub sampler_set_param1_fn: usize,
    pub sampler_set_param2_fn: usize,
    pub sampler_set_param3_fn: usize,
}

#[derive(Clone, Copy)]
pub(super) struct SlotMetrics {
    pub line_height: u32,
    pub advance_x: u32,
    pub advance_y: u32,
    pub probe_cp: u16,
    pub probe_origin_x: i32,
    pub probe_origin_y: i32,
    pub probe_glyph_w: u32,
    pub probe_glyph_h: u32,
}

pub(super) type GetGlyphFn =
    unsafe extern "thiscall" fn(*mut c_void, u32, *const GlyphKey) -> *mut GlyphData;
pub(super) type CreateObjFn = unsafe extern "C" fn() -> *mut c_void;
pub(super) type TexAllocateFn = unsafe extern "thiscall" fn(*mut c_void, u32, u32, u32, u32, u32);
pub(super) type TexLockFn =
    unsafe extern "thiscall" fn(*mut c_void, *mut LockedRect, u32) -> *mut LockedRect;
pub(super) type TexUnlockFn = unsafe extern "thiscall" fn(*mut c_void);
pub(super) type SamplerSetPtrFn = unsafe extern "thiscall" fn(*mut c_void, *mut c_void);
pub(super) type SamplerSetU32Fn = unsafe extern "thiscall" fn(*mut c_void, u32);
