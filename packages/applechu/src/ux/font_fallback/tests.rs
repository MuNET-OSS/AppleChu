use std::mem::{offset_of, size_of};

use crate::gameplay::state_machine::GameImage;
use crate::util::memory::PatchMemory;

use super::abi::{GlyphData, SlotMetrics};
use super::discover::{discover_symbols_in_memory, INVALID_SLOT_STR};
use super::is_chinese_fallback_codepoint;
use super::rasterizer::{compute_cjk_horizontal_origin, embolden_gray8, ideographic_space_glyph};

struct ImagePatchMemory<'a> {
    image: &'a GameImage,
}

impl PatchMemory for ImagePatchMemory<'_> {
    fn game_base(&self) -> usize {
        self.image.game_base()
    }

    fn game_size(&self) -> u32 {
        self.image.image().len() as u32
    }

    fn aob_scan(&self, start: usize, size: u32, pat: &[u8], mask: &str) -> usize {
        let base = self.image.game_base();
        let bytes = self.image.image();
        let Some(off) = start.checked_sub(base) else {
            return 0;
        };
        let end = off.saturating_add(size as usize).min(bytes.len());
        if pat.is_empty() || off + pat.len() > end {
            return 0;
        }
        let mask_bytes = mask.as_bytes();
        for pos in off..=(end - pat.len()) {
            let mut matched = true;
            for i in 0..pat.len() {
                if mask_bytes.get(i) == Some(&b'x') && bytes[pos + i] != pat[i] {
                    matched = false;
                    break;
                }
            }
            if matched {
                return base + pos;
            }
        }
        0
    }

    fn mem_read(&self, addr: usize, buf: &mut [u8]) -> bool {
        let Some(off) = addr.checked_sub(self.image.game_base()) else {
            return false;
        };
        let bytes = self.image.image();
        if off + buf.len() > bytes.len() {
            return false;
        }
        buf.copy_from_slice(&bytes[off..off + buf.len()]);
        true
    }

    fn mem_write(&self, _addr: usize, _data: &[u8]) -> bool {
        false
    }

    fn log_info(&self, _message: &str) {}
    fn log_warn(&self, _message: &str) {}
}

fn load_local_pe(path: &str) -> Option<GameImage> {
    let pe = std::fs::read(path).ok()?;
    let pe_off = u32::from_le_bytes(pe[0x3C..0x40].try_into().unwrap()) as usize;
    let num_sec = u16::from_le_bytes(pe[pe_off + 6..pe_off + 8].try_into().unwrap()) as usize;
    let opt_sz = u16::from_le_bytes(pe[pe_off + 20..pe_off + 22].try_into().unwrap()) as usize;
    let img_base = u32::from_le_bytes(pe[pe_off + 52..pe_off + 56].try_into().unwrap()) as usize;
    let img_size = u32::from_le_bytes(pe[pe_off + 80..pe_off + 84].try_into().unwrap()) as usize;
    let sec_off = pe_off + 24 + opt_sz;

    let mut mapped = vec![0u8; img_size];
    let mut text_va = 0usize;
    let mut text_sz = 0usize;
    for i in 0..num_sec {
        let o = sec_off + i * 40;
        let name = &pe[o..o + 8];
        let vsz = u32::from_le_bytes(pe[o + 8..o + 12].try_into().unwrap()) as usize;
        let va = u32::from_le_bytes(pe[o + 12..o + 16].try_into().unwrap()) as usize;
        let rsz = u32::from_le_bytes(pe[o + 16..o + 20].try_into().unwrap()) as usize;
        let ra = u32::from_le_bytes(pe[o + 20..o + 24].try_into().unwrap()) as usize;
        let copy_len = rsz
            .min(img_size.saturating_sub(va))
            .min(pe.len().saturating_sub(ra));
        mapped[va..va + copy_len].copy_from_slice(&pe[ra..ra + copy_len]);
        if name.starts_with(b".text") {
            text_va = img_base + va;
            text_sz = vsz.max(rsz);
        }
    }
    Some(GameImage::from_parts(mapped, img_base, text_va, text_sz))
}

#[test]
fn embolden_gray8_increases_ink_weight_without_overflow() {
    // 2x2 实心块 按 4 字节对齐填充
    let src = [64, 64, 0, 0, 64, 64, 0, 0];
    let (w, h, out) = embolden_gray8(2, 2, &src, 32, 1.0);
    assert_eq!((w, h), (3, 3));
    let sum: u32 = out.iter().map(|&b| b as u32).sum();
    assert!(sum > 256);
    assert!(out.iter().all(|&b| b <= 64));
}

#[test]
fn cjk_horizontal_origin_preserves_slot_advance_and_native_ink_center() {
    let metrics = SlotMetrics {
        line_height: 36,
        advance_x: 32,
        advance_y: 32,
        probe_cp: 0x4E9C,
        probe_origin_x: 4,
        probe_origin_y: 9,
        probe_glyph_w: 32,
        probe_glyph_h: 29,
    };
    // 32pt RFZ 亜(ox=4, box_w=32, 右侧 2px 留白)真实墨迹中心为 4 + 15 = 19
    let (origin_x, advance_x) = compute_cjk_horizontal_origin(30, metrics);
    assert_eq!(advance_x, 32);
    assert_eq!(origin_x, 4);
}

#[test]
fn ideographic_space_preserves_fullwidth_advance() {
    let metrics = SlotMetrics {
        line_height: 28,
        advance_x: 28,
        advance_y: 28,
        probe_cp: 0x4E9C,
        probe_origin_x: 2,
        probe_origin_y: 4,
        probe_glyph_w: 26,
        probe_glyph_h: 24,
    };
    let g = ideographic_space_glyph(metrics);
    assert_eq!((g.width, g.height), (1, 1));
    assert_eq!(g.advance_x, 28);
    assert!(g.bitmap.iter().all(|&b| b == 0));
}

#[test]
fn glyph_data_layout_matches_engine_abi() {
    assert_eq!(size_of::<GlyphData>(), 0x80);
    assert_eq!(offset_of!(GlyphData, font_slot_id), 0x04);
    assert_eq!(offset_of!(GlyphData, codepoint), 0x06);
    assert_eq!(offset_of!(GlyphData, style_flags), 0x08);
    assert_eq!(offset_of!(GlyphData, atlas_x), 0x10);
    assert_eq!(offset_of!(GlyphData, atlas_y), 0x14);
    assert_eq!(offset_of!(GlyphData, sampler), 0x18);
    assert_eq!(offset_of!(GlyphData, inv_tex_w), 0x1C);
    assert_eq!(offset_of!(GlyphData, inv_tex_h), 0x20);
    assert_eq!(offset_of!(GlyphData, margin), 0x24);
    assert_eq!(offset_of!(GlyphData, origin_x), 0x28);
    assert_eq!(offset_of!(GlyphData, origin_y), 0x2C);
    assert_eq!(offset_of!(GlyphData, glyph_w), 0x30);
    assert_eq!(offset_of!(GlyphData, glyph_h), 0x34);
    assert_eq!(offset_of!(GlyphData, line_height), 0x38);
    assert_eq!(offset_of!(GlyphData, advance_x), 0x3C);
    assert_eq!(offset_of!(GlyphData, advance_y), 0x40);
    assert_eq!(offset_of!(GlyphData, uv_tl), 0x5C);
    assert_eq!(offset_of!(GlyphData, uv_tr), 0x64);
    assert_eq!(offset_of!(GlyphData, uv_bl), 0x6C);
    assert_eq!(offset_of!(GlyphData, uv_br), 0x74);
    assert_eq!(offset_of!(GlyphData, is_rotated), 0x7C);
}

#[test]
fn chinese_fallback_filter_accepts_cjk_and_rejects_gaiji_ascii_and_halfwidth_kana() {
    assert!(is_chinese_fallback_codepoint('铃' as u16));
    assert!(is_chinese_fallback_codepoint('关' as u16));
    assert!(is_chinese_fallback_codepoint('㐀' as u16));
    assert!(is_chinese_fallback_codepoint('！' as u16));
    assert!(is_chinese_fallback_codepoint('￥' as u16));
    assert!(is_chinese_fallback_codepoint('\u{3000}' as u16));
    assert!(!is_chinese_fallback_codepoint('ｱ' as u16));
    assert!(!is_chinese_fallback_codepoint('ﾝ' as u16));
    assert!(!is_chinese_fallback_codepoint('A' as u16));
    assert!(!is_chinese_fallback_codepoint(' ' as u16));
    assert!(!is_chinese_fallback_codepoint(0xE001));
}

#[test]
fn discover_symbols_matches_synthetic_font_driver_layout() {
    const BASE: usize = 0x0040_0000;
    const TEXT_OFF: usize = 0x1000;
    const TEXT_SIZE: usize = 0x2000;
    const RDATA_OFF: usize = 0x3000;

    fn write_rel(buf: &mut [u8], disp_off: usize, target_off: usize) {
        let rel = (target_off as isize - (disp_off + 4) as isize) as i32;
        buf[disp_off..disp_off + 4].copy_from_slice(&rel.to_le_bytes());
    }

    let mut image = vec![0xCCu8; 0x4000];
    let text_base = BASE + TEXT_OFF;

    let str_off = RDATA_OFF + 0x20;
    image[str_off..str_off + INVALID_SLOT_STR.len()].copy_from_slice(INVALID_SLOT_STR);
    let str_va = (BASE + str_off) as u32;

    let get_glyph = TEXT_OFF + 0x100;
    let gg_bytes: [u8; 58] = [
        0x55, 0x8B, 0xEC, 0x56, 0x66, 0x8B, 0x75, 0x08, 0xB8, 0xAB, 0xAA, 0xAA, 0x2A, 0x57, 0x8B,
        0x79, 0x04, 0x8B, 0x4F, 0x30, 0x2B, 0x4F, 0x2C, 0xF7, 0xE9, 0xD1, 0xFA, 0x8B, 0xC2, 0xC1,
        0xE8, 0x1F, 0x03, 0xC2, 0x66, 0x3B, 0xF0, 0x72, 0x15, 0x68, 0x00, 0x00, 0x00, 0x00, 0xE8,
        0x00, 0x00, 0x00, 0x00, 0x83, 0xC4, 0x04, 0x5F, 0x33, 0xC0, 0x5E, 0x5D, 0xC2,
    ];
    image[get_glyph..get_glyph + gg_bytes.len()].copy_from_slice(&gg_bytes);
    image[get_glyph + 40..get_glyph + 44].copy_from_slice(&str_va.to_le_bytes());
    image[get_glyph + 58] = 0x08;
    image[get_glyph + 59] = 0x00;

    let targets = [
        TEXT_OFF + 0x600,
        TEXT_OFF + 0x620,
        TEXT_OFF + 0x640,
        TEXT_OFF + 0x660,
        TEXT_OFF + 0x680,
        TEXT_OFF + 0x6A0,
        TEXT_OFF + 0x6C0,
        TEXT_OFF + 0x6E0,
        TEXT_OFF + 0x700,
    ];
    for t in targets {
        image[t] = 0xC3;
    }

    let create_off = TEXT_OFF + 0x300;
    image[create_off] = 0xE8;
    write_rel(&mut image, create_off + 1, targets[0]);
    image[create_off + 5..create_off + 10].copy_from_slice(&[0x8B, 0xF0, 0x89, 0x75, 0xCC]);
    image[create_off + 10] = 0xE8;
    write_rel(&mut image, create_off + 11, targets[1]);

    let alloc_off = create_off + 0x20;
    let alloc_prefix = [
        0x6A, 0x00, 0x6A, 0x04, 0x6A, 0x01, 0x8B, 0x40, 0x04, 0x50, 0x50, 0xE8, 0x00, 0x00, 0x00,
        0x00, 0x6A, 0x00, 0x8D, 0x45, 0xE8, 0x8B, 0xCE, 0x50, 0xE8, 0x00, 0x00, 0x00, 0x00,
    ];
    image[alloc_off..alloc_off + alloc_prefix.len()].copy_from_slice(&alloc_prefix);
    write_rel(&mut image, alloc_off + 12, targets[2]);
    write_rel(&mut image, alloc_off + 25, targets[3]);

    let clear_off = alloc_off + alloc_prefix.len();
    let clear_seq = [
        0x8B, 0x10, 0x85, 0xFF, 0x74, 0x0E, 0x8B, 0xCF, 0xB8, 0xFF, 0x0F, 0xFF, 0x0F, 0x8B, 0xFA,
        0xF3, 0xAB, 0x8B, 0x7D, 0xF0, 0x8B, 0xCE, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x56, 0x8B, 0xCB,
        0xE8, 0x00, 0x00, 0x00, 0x00, 0x6A, 0x01, 0x8B, 0xCB, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x6A,
        0x01, 0x8B, 0xCB, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x6A, 0x01, 0x8B, 0xCB, 0xE8, 0x00, 0x00,
        0x00, 0x00,
    ];
    image[clear_off..clear_off + clear_seq.len()].copy_from_slice(&clear_seq);
    write_rel(&mut image, clear_off + 23, targets[4]);
    write_rel(&mut image, clear_off + 31, targets[5]);
    write_rel(&mut image, clear_off + 40, targets[6]);
    write_rel(&mut image, clear_off + 49, targets[7]);
    write_rel(&mut image, clear_off + 58, targets[8]);

    let game = GameImage::from_parts(image, BASE, text_base, TEXT_SIZE);
    let mem = ImagePatchMemory { image: &game };
    let sym = discover_symbols_in_memory(&mem, &game).unwrap();
    assert_eq!(sym.get_glyph_fn, BASE + get_glyph);
    assert_eq!(sym.tex_create_fn, BASE + targets[0]);
    assert_eq!(sym.sampler_create_fn, BASE + targets[1]);
    assert_eq!(sym.tex_allocate_fn, BASE + targets[2]);
    assert_eq!(sym.tex_lock_fn, BASE + targets[3]);
    assert_eq!(sym.tex_unlock_fn, BASE + targets[4]);
    assert_eq!(sym.sampler_set_tex_fn, BASE + targets[5]);
    assert_eq!(sym.sampler_set_param1_fn, BASE + targets[6]);
    assert_eq!(sym.sampler_set_param2_fn, BASE + targets[7]);
    assert_eq!(sym.sampler_set_param3_fn, BASE + targets[8]);
}

#[test]
fn discover_against_local_chusan_250_if_present() {
    let Some(game) = load_local_pe(r"D:\HDD\SDHD250applechu\bin\chusanApp.exe") else {
        return;
    };
    let mem = ImagePatchMemory { image: &game };
    let sym = discover_symbols_in_memory(&mem, &game)
        .expect("font_fallback discovery must succeed on 2.50 sample");
    assert_eq!(sym.get_glyph_fn, 0x00F3_23B0);
}

#[test]
#[ignore = "需要本地多版本 chusanApp.exe 样本"]
fn discover_against_local_multi_version_samples() {
    let samples = [
        (
            "sun",
            r"D:\Work\Chusan old\chusanApp sun.exe",
            0x00EC_3230usize,
        ),
        (
            "lmn",
            r"D:\Work\Chusan old\chusanApp lmn.exe",
            0x00F0_4E50usize,
        ),
        (
            "250",
            r"D:\HDD\SDHD250applechu\bin\chusanApp.exe",
            0x00F3_23B0usize,
        ),
        (
            "xvx",
            r"D:\Work\Chusan old\chusanApp xvx.exe",
            0x00F0_0450usize,
        ),
    ];
    for (label, path, expected_get_glyph) in samples {
        let game = load_local_pe(path).unwrap_or_else(|| panic!("missing sample {label}: {path}"));
        let mem = ImagePatchMemory { image: &game };
        let sym = discover_symbols_in_memory(&mem, &game)
            .unwrap_or_else(|e| panic!("font_fallback discovery failed on {label}: {e}"));
        assert_eq!(sym.get_glyph_fn, expected_get_glyph, "{label} get_glyph_fn");
        eprintln!(
            "[{label}] OK: getGlyph=0x{:08X} texCreate=0x{:08X} samplerCreate=0x{:08X} texAlloc=0x{:08X} texLock=0x{:08X} texUnlock=0x{:08X} setTex=0x{:08X}",
            sym.get_glyph_fn,
            sym.tex_create_fn,
            sym.sampler_create_fn,
            sym.tex_allocate_fn,
            sym.tex_lock_fn,
            sym.tex_unlock_fn,
            sym.sampler_set_tex_fn,
        );
    }
}
