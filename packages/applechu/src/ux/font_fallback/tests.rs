use std::mem::{offset_of, size_of};

use crate::gameplay::state_machine::GameImage;

use super::abi::{GlyphData, SlotMetrics};
use super::discover::{discover_symbols_in_image, INVALID_SLOT_STR};
use super::is_chinese_fallback_codepoint;
use super::rasterizer::{compute_cjk_horizontal_origin, embolden_gray8};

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
fn chinese_fallback_filter_accepts_cjk_and_rejects_gaiji_and_ascii() {
    assert!(is_chinese_fallback_codepoint('铃' as u16));
    assert!(is_chinese_fallback_codepoint('关' as u16));
    assert!(is_chinese_fallback_codepoint('㐀' as u16));
    assert!(is_chinese_fallback_codepoint('！' as u16));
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
    let mut p = get_glyph;
    image[p..p + 3].copy_from_slice(&[0x55, 0x8B, 0xEC]);
    p += 16;
    image[p] = 0x68;
    image[p + 1..p + 5].copy_from_slice(&str_va.to_le_bytes());
    p += 12;
    image[p..p + 3].copy_from_slice(&[0xC2, 0x08, 0x00]);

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

    let alloc_fn = TEXT_OFF + 0x300;
    let mut p = alloc_fn;
    image[p] = 0xE8;
    write_rel(&mut image, p + 1, targets[0]);
    p += 8;
    image[p] = 0xE8;
    write_rel(&mut image, p + 1, targets[1]);
    p += 16;
    image[p..p + 6].copy_from_slice(&[0x6A, 0x00, 0x6A, 0x04, 0x6A, 0x01]);
    p += 10;
    image[p] = 0xE8;
    write_rel(&mut image, p + 1, targets[2]);
    p += 10;
    image[p] = 0xE8;
    write_rel(&mut image, p + 1, targets[3]);
    p += 10;
    image[p..p + 5].copy_from_slice(&[0xB8, 0xFF, 0x0F, 0xFF, 0x0F]);
    p += 8;
    for t in &targets[4..] {
        image[p] = 0xE8;
        write_rel(&mut image, p + 1, *t);
        p += 8;
    }

    let game = GameImage::from_parts(image, BASE, text_base, TEXT_SIZE);
    let sym = discover_symbols_in_image(&game).unwrap();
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
