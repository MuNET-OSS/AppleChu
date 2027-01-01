use std::collections::HashMap;

use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, GetGlyphOutlineW, GetTextFaceW,
    SelectObject, ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    FF_DONTCARE, FIXED, FW_BOLD, FW_NORMAL, GDI_ERROR, GGO_GRAY8_BITMAP, GGO_METRICS, GLYPHMETRICS,
    HDC, HFONT, MAT2, OUT_TT_PRECIS,
};

use super::abi::SlotMetrics;

struct FallbackFace {
    name: &'static str,
    localized_name: &'static str,
    weight: u32,
    em_percent: u32,
    stem_boost: f32,
}

// DengXian Bold 笔画略细于原版 SEGA Kaku Gothic DB 需配合亚像素笔画加粗补齐字重
const FALLBACK_FACES: &[FallbackFace] = &[
    FallbackFace {
        name: "DengXian",
        localized_name: "等线",
        weight: FW_BOLD,
        em_percent: 100,
        stem_boost: 1.0,
    },
    FallbackFace {
        name: "Microsoft YaHei",
        localized_name: "微软雅黑",
        weight: FW_NORMAL,
        em_percent: 96,
        stem_boost: 1.15,
    },
    FallbackFace {
        name: "SimHei",
        localized_name: "黑体",
        weight: FW_NORMAL,
        em_percent: 100,
        stem_boost: 1.0,
    },
    FallbackFace {
        name: "SimSun",
        localized_name: "宋体",
        weight: FW_NORMAL,
        em_percent: 100,
        stem_boost: 0.6,
    },
];

struct GdiFontEntry {
    font: HFONT,
    baseline_y: i32,
    em_px: i32,
    stem_boost: f32,
}

unsafe impl Send for GdiFontEntry {}

pub(super) struct RasterizedGlyph {
    pub width: u32,
    pub height: u32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub advance_x: u32,
    pub bitmap: Vec<u8>,
}

pub(super) enum RasterizeOutcome {
    Glyph(RasterizedGlyph),
    Missing,
    TransientError,
}

pub(super) struct GdiRasterizer {
    hdc: HDC,
    slot_fonts: HashMap<(u16, usize), Option<GdiFontEntry>>,
}

unsafe impl Send for GdiRasterizer {}

impl GdiRasterizer {
    pub fn new() -> Self {
        Self {
            hdc: std::ptr::null_mut(),
            slot_fonts: HashMap::new(),
        }
    }

    pub unsafe fn rasterize(
        &mut self,
        slot_id: u16,
        codepoint: u16,
        metrics: SlotMetrics,
    ) -> RasterizeOutcome {
        // U+3000 表意全角空格无墨迹位图 直接返回 1x1 透明字形保留全角前进宽度
        if codepoint == 0x3000 {
            return RasterizeOutcome::Glyph(ideographic_space_glyph(metrics));
        }

        let Some(hdc) = self.ensure_hdc() else {
            return RasterizeOutcome::TransientError;
        };
        let identity = identity_mat2();

        for face_idx in 0..FALLBACK_FACES.len() {
            let Some((font, baseline_y, em_px, stem_boost)) =
                self.ensure_font(slot_id, face_idx, metrics)
            else {
                continue;
            };
            let prev = SelectObject(hdc, font);
            let mut gm: GLYPHMETRICS = std::mem::zeroed();
            let size = GetGlyphOutlineW(
                hdc,
                codepoint as u32,
                GGO_GRAY8_BITMAP,
                &mut gm,
                0,
                std::ptr::null_mut(),
                &identity,
            );
            if size != GDI_ERROR as u32 && size > 0 {
                let mut bitmap = vec![0u8; size as usize];
                let got = GetGlyphOutlineW(
                    hdc,
                    codepoint as u32,
                    GGO_GRAY8_BITMAP,
                    &mut gm,
                    size,
                    bitmap.as_mut_ptr().cast(),
                    &identity,
                );
                SelectObject(hdc, prev);
                if got != GDI_ERROR as u32 && gm.gmBlackBoxX > 0 && gm.gmBlackBoxY > 0 {
                    let (width, height, bitmap) =
                        embolden_gray8(gm.gmBlackBoxX, gm.gmBlackBoxY, &bitmap, em_px, stem_boost);
                    let (origin_x, advance_x) =
                        compute_horizontal_metrics(codepoint, width, &gm, metrics);
                    return RasterizeOutcome::Glyph(RasterizedGlyph {
                        width,
                        height,
                        origin_x,
                        origin_y: baseline_y - gm.gmptGlyphOrigin.y,
                        advance_x,
                        bitmap,
                    });
                }
            } else {
                SelectObject(hdc, prev);
            }
        }
        RasterizeOutcome::Missing
    }

    pub unsafe fn cleanup(&mut self) {
        for (_, entry) in self.slot_fonts.drain() {
            if let Some(entry) = entry {
                if !entry.font.is_null() {
                    DeleteObject(entry.font);
                }
            }
        }
        if !self.hdc.is_null() {
            DeleteDC(self.hdc);
            self.hdc = std::ptr::null_mut();
        }
    }

    unsafe fn ensure_hdc(&mut self) -> Option<HDC> {
        if self.hdc.is_null() {
            self.hdc = CreateCompatibleDC(std::ptr::null_mut());
        }
        (!self.hdc.is_null()).then_some(self.hdc)
    }

    unsafe fn ensure_font(
        &mut self,
        slot_id: u16,
        face_idx: usize,
        metrics: SlotMetrics,
    ) -> Option<(HFONT, i32, i32, f32)> {
        if let Some(cached) = self.slot_fonts.get(&(slot_id, face_idx)) {
            return cached
                .as_ref()
                .map(|e| (e.font, e.baseline_y, e.em_px, e.stem_boost));
        }
        let hdc = self.ensure_hdc()?;
        let face = FALLBACK_FACES.get(face_idx)?;

        let em_px =
            ((metrics.advance_x.saturating_mul(face.em_percent) + 50) / 100).clamp(10, 256) as i32;
        let font = create_gdi_font(face.name, face.weight, em_px);
        if font.is_null() {
            self.slot_fonts.insert((slot_id, face_idx), None);
            return None;
        }

        // 未安装目标字体时 GDI 会静默替换为其他字体 仅末位兜底允许接受替换结果
        let allow_substitution = face_idx + 1 == FALLBACK_FACES.len();
        if !allow_substitution && !selected_face_matches(hdc, font, face) {
            DeleteObject(font);
            self.slot_fonts.insert((slot_id, face_idx), None);
            return None;
        }

        // 原版 RFZ 字形包围盒底部带 1~2px 空白填充 扣除 1px 得到真实墨迹中心
        let probe_gm = measure_probe_glyph(hdc, font, metrics.probe_cp);
        let baseline_y = match probe_gm {
            Some(gm) if metrics.probe_glyph_h > 0 && gm.gmBlackBoxY > 0 => {
                let tight_h = metrics.probe_glyph_h.saturating_sub(1) as i32;
                metrics.probe_origin_y
                    + (tight_h - gm.gmBlackBoxY as i32) / 2
                    + gm.gmptGlyphOrigin.y
            }
            _ => (metrics.line_height as i32 * 85) / 100,
        };

        self.slot_fonts.insert(
            (slot_id, face_idx),
            Some(GdiFontEntry {
                font,
                baseline_y,
                em_px,
                stem_boost: face.stem_boost,
            }),
        );
        Some((font, baseline_y, em_px, face.stem_boost))
    }
}

unsafe fn create_gdi_font(face: &str, weight: u32, em_px: i32) -> HFONT {
    let face_w: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
    CreateFontW(
        -em_px,
        0,
        0,
        0,
        weight as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_TT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32,
        (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face_w.as_ptr(),
    )
}

unsafe fn selected_face_matches(hdc: HDC, font: HFONT, face: &FallbackFace) -> bool {
    let prev = SelectObject(hdc, font);
    let mut buf = [0u16; 64];
    let len = GetTextFaceW(hdc, buf.len() as i32, buf.as_mut_ptr()) as usize;
    SelectObject(hdc, prev);
    if len == 0 {
        return false;
    }
    let slice = &buf[..len.min(buf.len())];
    let trimmed = slice
        .iter()
        .position(|&c| c == 0)
        .map(|i| &slice[..i])
        .unwrap_or(slice);
    let actual = String::from_utf16_lossy(trimmed);
    actual.eq_ignore_ascii_case(face.name) || actual == face.localized_name
}

unsafe fn measure_probe_glyph(hdc: HDC, font: HFONT, probe_cp: u16) -> Option<GLYPHMETRICS> {
    if probe_cp == 0 {
        return None;
    }
    let identity = identity_mat2();
    let prev = SelectObject(hdc, font);
    let mut gm: GLYPHMETRICS = std::mem::zeroed();
    let got = GetGlyphOutlineW(
        hdc,
        probe_cp as u32,
        GGO_METRICS,
        &mut gm,
        0,
        std::ptr::null_mut(),
        &identity,
    );
    SelectObject(hdc, prev);
    (got != GDI_ERROR as u32 && gm.gmBlackBoxY > 0).then_some(gm)
}

fn is_cjk_ideograph(cp: u16) -> bool {
    matches!(cp, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

pub(super) fn compute_cjk_horizontal_origin(glyph_w: u32, metrics: SlotMetrics) -> (i32, u32) {
    let advance_x = metrics.advance_x;
    // 原版 RFZ 字形包围盒右侧带 1~2px 空白填充 扣除 2px 对齐原版真实墨迹中心
    let origin_x = if metrics.probe_glyph_w > 2 {
        let native_ink_center_x =
            metrics.probe_origin_x + (metrics.probe_glyph_w.saturating_sub(2) as i32) / 2;
        native_ink_center_x - (glyph_w as i32) / 2
    } else {
        (advance_x as i32 - glyph_w as i32 + 1) / 2
    };
    (origin_x, advance_x)
}

pub(super) fn embolden_gray8(
    width: u32,
    height: u32,
    src: &[u8],
    em_px: i32,
    stem_boost: f32,
) -> (u32, u32, Vec<u8>) {
    let scale = (em_px as f32 / 28.0).clamp(0.45, 1.0);
    let kh = (0.33 * scale * stem_boost).min(0.55);
    let kv = (0.23 * scale * stem_boost).min(0.42);
    let passes = if em_px >= 52 { 2usize } else { 1usize };

    let mut cur_w = width as usize;
    let mut cur_h = height as usize;
    let src_stride = (cur_w + 3) & !3;
    let mut grid = vec![0.0_f32; cur_w * cur_h];
    for r in 0..cur_h {
        for c in 0..cur_w {
            let g = src.get(r * src_stride + c).copied().unwrap_or(0) as f32;
            grid[r * cur_w + c] = (g / 64.0).clamp(0.0, 1.0);
        }
    }

    // 亚像素右/下微膨胀加粗笔画 再通过 S 曲线收紧边缘半透明灰边 匹配原版 RFZ 64% 实心占比
    for _ in 0..passes {
        let next_w = cur_w + 1;
        let next_h = cur_h + 1;
        let mut h_pass = vec![0.0_f32; next_w * next_h];
        for r in 0..cur_h {
            for c in 0..next_w {
                let cur = if c < cur_w { grid[r * cur_w + c] } else { 0.0 };
                let left = if c > 0 {
                    grid[r * cur_w + (c - 1)]
                } else {
                    0.0
                };
                h_pass[r * next_w + c] = (cur + kh * left * (1.0 - cur)).min(1.0);
            }
        }
        let mut v_pass = vec![0.0_f32; next_w * next_h];
        for r in 0..next_h {
            for c in 0..next_w {
                let cur = h_pass[r * next_w + c];
                let up = if r > 0 {
                    h_pass[(r - 1) * next_w + c]
                } else {
                    0.0
                };
                v_pass[r * next_w + c] = (cur + kv * up * (1.0 - cur)).min(1.0);
            }
        }
        grid = v_pass;
        cur_w = next_w;
        cur_h = next_h;
    }

    let dst_stride = (cur_w + 3) & !3;
    let mut out = vec![0u8; dst_stride * cur_h];
    for r in 0..cur_h {
        for c in 0..cur_w {
            let a = grid[r * cur_w + c];
            let t = ((a - 0.08) / (0.76 - 0.08)).clamp(0.0, 1.0);
            let crisp = t * t * (3.0 - 2.0 * t);
            out[r * dst_stride + c] = (crisp * 64.0).round().clamp(0.0, 64.0) as u8;
        }
    }
    (cur_w as u32, cur_h as u32, out)
}

fn compute_horizontal_metrics(
    cp: u16,
    glyph_w: u32,
    gm: &GLYPHMETRICS,
    metrics: SlotMetrics,
) -> (i32, u32) {
    if is_cjk_ideograph(cp) {
        compute_cjk_horizontal_origin(glyph_w, metrics)
    } else {
        let advance_x = (gm.gmCellIncX as i32).max(glyph_w as i32) as u32;
        (gm.gmptGlyphOrigin.x, advance_x)
    }
}

pub(super) fn ideographic_space_glyph(metrics: SlotMetrics) -> RasterizedGlyph {
    RasterizedGlyph {
        width: 1,
        height: 1,
        origin_x: 0,
        origin_y: 0,
        advance_x: metrics.advance_x.max(metrics.line_height),
        bitmap: vec![0, 0, 0, 0],
    }
}

fn identity_mat2() -> MAT2 {
    MAT2 {
        eM11: FIXED { fract: 0, value: 1 },
        eM12: FIXED { fract: 0, value: 0 },
        eM21: FIXED { fract: 0, value: 0 },
        eM22: FIXED { fract: 0, value: 1 },
    }
}
