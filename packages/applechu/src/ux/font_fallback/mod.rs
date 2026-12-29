mod abi;
mod atlas;
mod discover;
mod rasterizer;
#[cfg(test)]
mod tests;

use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::gameplay::state_machine::GameImage;
use crate::util::api::Api;

use abi::{
    FontFallbackSymbols, GetGlyphFn, GlyphData, GlyphKey, SlotMetrics, ATLAS_SIZE, GLYPH_MARGIN,
};
use atlas::AtlasPool;
use discover::discover_symbols_in_image;
use rasterizer::GdiRasterizer;

const PROBE_CODEPOINTS: &[u16] = &[0x4E9C, 0x56FD, 0x4E00, 0x3042, 0x0030];

struct CachedGlyph {
    data: Box<UnsafeCell<GlyphData>>,
}

unsafe impl Send for CachedGlyph {}

struct FallbackState {
    rasterizer: GdiRasterizer,
    atlas: AtlasPool,
    slot_metrics: HashMap<u16, SlotMetrics>,
    glyphs: HashMap<(u16, u16), Option<CachedGlyph>>,
}

impl FallbackState {
    fn new() -> Self {
        Self {
            rasterizer: GdiRasterizer::new(),
            atlas: AtlasPool::new(),
            slot_metrics: HashMap::new(),
            glyphs: HashMap::new(),
        }
    }

    unsafe fn build_and_cache(
        &mut self,
        sym: &FontFallbackSymbols,
        slot_id: u16,
        codepoint: u16,
        metrics: SlotMetrics,
    ) -> *mut GlyphData {
        let Some(raster) = self.rasterizer.rasterize(slot_id, codepoint, metrics) else {
            self.glyphs.insert((slot_id, codepoint), None);
            return std::ptr::null_mut();
        };
        let Some(uploaded) =
            self.atlas
                .upload_gray8(sym, raster.width, raster.height, &raster.bitmap)
        else {
            return std::ptr::null_mut();
        };

        let inv = 1.0_f32 / ATLAS_SIZE as f32;
        let u0 = (uploaded.atlas_x - 1) as f32 * inv;
        let v0 = (uploaded.atlas_y - 1) as f32 * inv;
        let u1 = (uploaded.atlas_x + raster.width + 1) as f32 * inv;
        let v1 = (uploaded.atlas_y + raster.height + 1) as f32 * inv;

        let data = Box::new(UnsafeCell::new(GlyphData {
            _reserved0: 0,
            font_slot_id: slot_id,
            codepoint,
            style_flags: 0,
            _reserved1: 0,
            atlas_x: uploaded.atlas_x,
            atlas_y: uploaded.atlas_y,
            sampler: uploaded.sampler,
            inv_tex_w: inv,
            inv_tex_h: inv,
            margin: GLYPH_MARGIN,
            origin_x: raster.origin_x,
            origin_y: raster.origin_y,
            glyph_w: raster.width,
            glyph_h: raster.height,
            line_height: metrics.line_height,
            advance_x: raster.advance_x,
            advance_y: metrics.advance_y,
            _pad: [0; 6],
            uv_tl: [u0, v0],
            uv_tr: [u1, v0],
            uv_bl: [u0, v1],
            uv_br: [u1, v1],
            is_rotated: 0,
            _tail_pad: 0,
        }));
        let raw = data.get();
        self.glyphs
            .insert((slot_id, codepoint), Some(CachedGlyph { data }));
        raw
    }
}

static API: OnceLock<Api> = OnceLock::new();
static SYMBOLS: OnceLock<FontFallbackSymbols> = OnceLock::new();
static STATE: OnceLock<Mutex<FallbackState>> = OnceLock::new();
static GET_GLYPH_TARGET: AtomicUsize = AtomicUsize::new(0);
static GET_GLYPH_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub fn init(api: &Api) -> Result<(), String> {
    let _ = API.set(*api);
    let game = GameImage::read(api)?;
    let sym = discover_symbols_in_image(&game)?;
    let _ = SYMBOLS.set(sym);
    let _ = STATE.set(Mutex::new(FallbackState::new()));

    let Some(trampoline) =
        api.hook_create(sym.get_glyph_fn, hooked_get_glyph as *const () as usize)
    else {
        return Err("fennel::FontManager::getGlyph hook could not be created".to_owned());
    };
    GET_GLYPH_ORIGINAL.store(trampoline, Ordering::Release);
    GET_GLYPH_TARGET.store(sym.get_glyph_fn, Ordering::Release);
    if !api.hook_enable(sym.get_glyph_fn) {
        api.hook_remove(sym.get_glyph_fn);
        GET_GLYPH_TARGET.store(0, Ordering::Release);
        GET_GLYPH_ORIGINAL.store(0, Ordering::Release);
        return Err("fennel::FontManager::getGlyph hook could not be enabled".to_owned());
    }

    api.log_info(&format!(
        "Chinese glyph fallback enabled: getGlyph @ 0x{:08X}, tex_create @ 0x{:08X}, sampler_create @ 0x{:08X}",
        sym.get_glyph_fn, sym.tex_create_fn, sym.sampler_create_fn
    ));
    Ok(())
}

pub fn shutdown() {
    if let Some(api) = API.get() {
        let target = GET_GLYPH_TARGET.swap(0, Ordering::AcqRel);
        if target != 0 {
            api.hook_disable(target);
            api.hook_remove(target);
        }
    }
    GET_GLYPH_ORIGINAL.store(0, Ordering::Release);
    if let Some(state) = STATE.get() {
        if let Ok(mut guard) = state.lock() {
            unsafe {
                guard.rasterizer.cleanup();
            }
        }
    }
}

pub(super) fn is_chinese_fallback_codepoint(cp: u16) -> bool {
    matches!(
        cp,
        0x3000..=0x303F
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE1F
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFFEF
    )
}

unsafe fn probe_slot_metrics(original: GetGlyphFn, this: *mut c_void, slot_id: u32) -> SlotMetrics {
    for &cp in PROBE_CODEPOINTS {
        let key = GlyphKey {
            codepoint: cp,
            _pad0: 0,
            _unknown4: 0,
            style_flags: 0,
        };
        let glyph = original(this, slot_id, &key);
        if !glyph.is_null() {
            let line_height = (*glyph).line_height;
            if line_height > 0 {
                let raw_adv = (*glyph).advance_x;
                let advance_x = if cp >= 0x3000 && raw_adv > 0 {
                    raw_adv
                } else {
                    raw_adv.max(line_height)
                };
                let advance_y = (*glyph).advance_y.max(line_height);
                return SlotMetrics {
                    line_height,
                    advance_x,
                    advance_y,
                    probe_cp: cp,
                    probe_origin_x: (*glyph).origin_x,
                    probe_origin_y: (*glyph).origin_y,
                    probe_glyph_w: (*glyph).glyph_w,
                    probe_glyph_h: (*glyph).glyph_h,
                };
            }
        }
    }
    SlotMetrics {
        line_height: 24,
        advance_x: 24,
        advance_y: 24,
        probe_cp: 0,
        probe_origin_x: 0,
        probe_origin_y: 0,
        probe_glyph_w: 0,
        probe_glyph_h: 0,
    }
}

unsafe fn lookup_cached(
    state: &FallbackState,
    slot_id: u16,
    cp: u16,
    style_flags: u32,
) -> Option<*mut GlyphData> {
    state.glyphs.get(&(slot_id, cp)).map(|entry| match entry {
        Some(cached) => {
            let ptr = cached.data.get();
            (*ptr).font_slot_id = slot_id;
            (*ptr).style_flags = style_flags;
            ptr
        }
        None => std::ptr::null_mut(),
    })
}

unsafe extern "fastcall" fn hooked_get_glyph(
    this: *mut c_void,
    _edx: *mut c_void,
    font_slot_id: u32,
    key: *const GlyphKey,
) -> *mut GlyphData {
    let original_addr = GET_GLYPH_ORIGINAL.load(Ordering::Acquire);
    if original_addr == 0 {
        return std::ptr::null_mut();
    }
    let original: GetGlyphFn = std::mem::transmute(original_addr);
    let native = original(this, font_slot_id, key);
    if !native.is_null() || key.is_null() || this.is_null() {
        return native;
    }

    let key_val = *key;
    let cp = key_val.codepoint;
    if !is_chinese_fallback_codepoint(cp) {
        return std::ptr::null_mut();
    }

    let (Some(sym), Some(state_lock)) = (SYMBOLS.get(), STATE.get()) else {
        return std::ptr::null_mut();
    };
    let slot_id = font_slot_id as u16;

    let cached_metrics = {
        let Ok(guard) = state_lock.lock() else {
            return std::ptr::null_mut();
        };
        if let Some(ptr) = lookup_cached(&guard, slot_id, cp, key_val.style_flags) {
            return ptr;
        }
        guard.slot_metrics.get(&slot_id).copied()
    };

    // 锁外探测原版参考字号 避免回调原函数时发生重入死锁
    let metrics = match cached_metrics {
        Some(m) => m,
        None => probe_slot_metrics(original, this, font_slot_id),
    };

    let Ok(mut guard) = state_lock.lock() else {
        return std::ptr::null_mut();
    };
    guard.slot_metrics.entry(slot_id).or_insert(metrics);
    if let Some(ptr) = lookup_cached(&guard, slot_id, cp, key_val.style_flags) {
        return ptr;
    }

    let ptr = guard.build_and_cache(sym, slot_id, cp, metrics);
    if !ptr.is_null() {
        (*ptr).font_slot_id = slot_id;
        (*ptr).style_flags = key_val.style_flags;
    }
    ptr
}
