use std::ffi::c_void;

use super::abi::{
    CreateObjFn, FontFallbackSymbols, LockedRect, SamplerSetPtrFn, SamplerSetU32Fn, TexAllocateFn,
    TexLockFn, TexUnlockFn, ATLAS_CLEAR_A4R4G4B4, ATLAS_FORMAT_A4R4G4B4, ATLAS_SIZE,
};

struct AtlasPage {
    tex: *mut c_void,
    sampler: *mut c_void,
    cursor_x: u32,
    cursor_y: u32,
    row_h: u32,
}

// 引擎 Texture/Sampler 指针仅在持有全局互斥锁时访问
unsafe impl Send for AtlasPage {}

pub(super) struct AtlasUpload {
    pub sampler: *mut c_void,
    pub atlas_x: u32,
    pub atlas_y: u32,
}

pub(super) struct AtlasPool {
    pages: Vec<AtlasPage>,
}

impl AtlasPool {
    pub fn new() -> Self {
        Self { pages: Vec::new() }
    }

    pub unsafe fn upload_gray8(
        &mut self,
        sym: &FontFallbackSymbols,
        glyph_w: u32,
        glyph_h: u32,
        bitmap: &[u8],
    ) -> Option<AtlasUpload> {
        let prev_page_count = self.pages.len();
        let prev_cursor = self.pages.last().map(|p| (p.cursor_x, p.cursor_y, p.row_h));

        let (page_idx, atlas_x, atlas_y) = self.alloc_cell(sym, glyph_w, glyph_h)?;
        let page_tex = self.pages[page_idx].tex;
        let page_sampler = self.pages[page_idx].sampler;

        let tex_lock: TexLockFn = std::mem::transmute(sym.tex_lock_fn);
        let tex_unlock: TexUnlockFn = std::mem::transmute(sym.tex_unlock_fn);
        let mut rect = LockedRect {
            pixels: std::ptr::null_mut(),
            pitch_bytes: 0,
        };
        tex_lock(page_tex, &mut rect, 0);
        if rect.pixels.is_null() {
            // 锁定失败时回滚当前页已预留的单元格 避免重试持续消耗图集空间
            if page_idx + 1 == prev_page_count {
                if let Some((cx, cy, rh)) = prev_cursor {
                    let page = &mut self.pages[page_idx];
                    page.cursor_x = cx;
                    page.cursor_y = cy;
                    page.row_h = rh;
                }
            } else {
                let page = &mut self.pages[page_idx];
                page.cursor_x = 0;
                page.cursor_y = 0;
                page.row_h = 0;
            }
            return None;
        }

        // GGO_GRAY8_BITMAP 每行按 4 字节对齐且灰度范围为 0..=64
        let src_stride = ((glyph_w as usize) + 3) & !3;
        let dst_stride = (rect.pitch_bytes / 2).max(ATLAS_SIZE) as usize;
        for row in 0..glyph_h as usize {
            let src_row = &bitmap[row * src_stride..];
            let dst_row = rect
                .pixels
                .cast::<u16>()
                .add((atlas_y as usize + row) * dst_stride + atlas_x as usize);
            for col in 0..glyph_w as usize {
                let gray = src_row.get(col).copied().unwrap_or(0) as u32;
                let a4 = ((gray * 15 + 32) / 64).min(15) as u16;
                dst_row.add(col).write((a4 << 12) | ATLAS_CLEAR_A4R4G4B4);
            }
        }
        tex_unlock(page_tex);

        Some(AtlasUpload {
            sampler: page_sampler,
            atlas_x,
            atlas_y,
        })
    }

    unsafe fn create_page(&mut self, sym: &FontFallbackSymbols) -> Option<usize> {
        let tex_create: CreateObjFn = std::mem::transmute(sym.tex_create_fn);
        let sampler_create: CreateObjFn = std::mem::transmute(sym.sampler_create_fn);
        let tex = tex_create();
        if tex.is_null() {
            return None;
        }
        let sampler = sampler_create();
        if sampler.is_null() {
            return None;
        }

        let tex_allocate: TexAllocateFn = std::mem::transmute(sym.tex_allocate_fn);
        tex_allocate(tex, ATLAS_SIZE, ATLAS_SIZE, 1, ATLAS_FORMAT_A4R4G4B4, 0);

        let tex_lock: TexLockFn = std::mem::transmute(sym.tex_lock_fn);
        let tex_unlock: TexUnlockFn = std::mem::transmute(sym.tex_unlock_fn);
        let mut rect = LockedRect {
            pixels: std::ptr::null_mut(),
            pitch_bytes: 0,
        };
        tex_lock(tex, &mut rect, 0);
        if rect.pixels.is_null() {
            return None;
        }
        let stride = (rect.pitch_bytes / 2).max(ATLAS_SIZE) as usize;
        for y in 0..ATLAS_SIZE as usize {
            let row = rect.pixels.cast::<u16>().add(y * stride);
            for x in 0..ATLAS_SIZE as usize {
                row.add(x).write(ATLAS_CLEAR_A4R4G4B4);
            }
        }
        tex_unlock(tex);

        let set_tex: SamplerSetPtrFn = std::mem::transmute(sym.sampler_set_tex_fn);
        let set_p1: SamplerSetU32Fn = std::mem::transmute(sym.sampler_set_param1_fn);
        let set_p2: SamplerSetU32Fn = std::mem::transmute(sym.sampler_set_param2_fn);
        let set_p3: SamplerSetU32Fn = std::mem::transmute(sym.sampler_set_param3_fn);
        set_tex(sampler, tex);
        set_p1(sampler, 1);
        set_p2(sampler, 1);
        set_p3(sampler, 1);

        let idx = self.pages.len();
        self.pages.push(AtlasPage {
            tex,
            sampler,
            cursor_x: 0,
            cursor_y: 0,
            row_h: 0,
        });
        Some(idx)
    }

    unsafe fn alloc_cell(
        &mut self,
        sym: &FontFallbackSymbols,
        glyph_w: u32,
        glyph_h: u32,
    ) -> Option<(usize, u32, u32)> {
        let cell_w = glyph_w.checked_add(2)?;
        let cell_h = glyph_h.checked_add(2)?;
        if cell_w > ATLAS_SIZE || cell_h > ATLAS_SIZE {
            return None;
        }
        if let Some(last_idx) = self.pages.len().checked_sub(1) {
            let page = &mut self.pages[last_idx];
            if page.cursor_x + cell_w > ATLAS_SIZE {
                page.cursor_x = 0;
                page.cursor_y += page.row_h;
                page.row_h = 0;
            }
            if page.cursor_y + cell_h <= ATLAS_SIZE {
                let x = page.cursor_x + 1;
                let y = page.cursor_y + 1;
                page.cursor_x += cell_w;
                page.row_h = page.row_h.max(cell_h);
                return Some((last_idx, x, y));
            }
        }
        let idx = self.create_page(sym)?;
        let page = &mut self.pages[idx];
        page.cursor_x = cell_w;
        page.cursor_y = 0;
        page.row_h = cell_h;
        Some((idx, 1, 1))
    }
}
