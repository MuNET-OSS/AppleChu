use crate::gameplay::state_machine::{find_bytes, GameImage};

use super::abi::FontFallbackSymbols;

pub(super) const INVALID_SLOT_STR: &[u8] = b"[teaFontRenderer] fontSlotID is invalid.\0";

type AtlasApiTuple = (
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
);

pub(super) fn discover_symbols_in_image(game: &GameImage) -> Result<FontFallbackSymbols, String> {
    let get_glyph_fn = discover_get_glyph_in_image(game)?;
    let (
        tex_create_fn,
        sampler_create_fn,
        tex_allocate_fn,
        tex_lock_fn,
        tex_unlock_fn,
        sampler_set_tex_fn,
        sampler_set_param1_fn,
        sampler_set_param2_fn,
        sampler_set_param3_fn,
    ) = discover_atlas_api_in_image(game)?;

    Ok(FontFallbackSymbols {
        get_glyph_fn,
        tex_create_fn,
        sampler_create_fn,
        tex_allocate_fn,
        tex_lock_fn,
        tex_unlock_fn,
        sampler_set_tex_fn,
        sampler_set_param1_fn,
        sampler_set_param2_fn,
        sampler_set_param3_fn,
    })
}

fn discover_get_glyph_in_image(game: &GameImage) -> Result<usize, String> {
    let str_off = find_bytes(game.image(), INVALID_SLOT_STR)
        .ok_or_else(|| "fontSlotID diagnostic string was not found".to_owned())?;
    let str_va = (game.game_base() + str_off) as u32;
    let mut push_pat = [0u8; 5];
    push_pat[0] = 0x68;
    push_pat[1..5].copy_from_slice(&str_va.to_le_bytes());

    let text = game.text();
    let mut matched = Vec::new();
    let mut search = 0usize;
    while let Some(rel) = find_bytes(&text[search..], &push_pat) {
        let push_off = search + rel;
        search = push_off + 1;

        let scan_start = push_off.saturating_sub(0x50);
        let mut fn_off = None;
        let mut k = push_off;
        while k >= scan_start + 3 {
            k -= 1;
            if text[k..k + 3] == [0x55, 0x8B, 0xEC] {
                fn_off = Some(k);
                break;
            }
        }
        let Some(fn_off) = fn_off else {
            continue;
        };
        let tail_end = (fn_off + 0xA0).min(text.len());
        if find_bytes(&text[push_off..tail_end], &[0xC2, 0x08, 0x00]).is_some() {
            let va = game.text_base() + fn_off;
            if !matched.contains(&va) {
                matched.push(va);
            }
        }
    }

    if matched.len() != 1 {
        return Err(format!(
            "fennel::FontManager::getGlyph matched {} candidates",
            matched.len()
        ));
    }
    Ok(matched[0])
}

fn discover_atlas_api_in_image(game: &GameImage) -> Result<AtlasApiTuple, String> {
    let text = game.text();
    // 锚定 FontDriverFiT::Impl::allocAtlasPages 中的 A4R4G4B4 分配与清零序列
    let clear_pat = [0xB8, 0xFF, 0x0F, 0xFF, 0x0F];
    let alloc_pat = [0x6A, 0x00, 0x6A, 0x04, 0x6A, 0x01];

    let mut matched = Vec::new();
    let mut search = 0usize;
    while let Some(rel) = find_bytes(&text[search..], &clear_pat) {
        let clear_off = search + rel;
        search = clear_off + 1;

        let pre_start = clear_off.saturating_sub(0x40);
        let Some(alloc_rel) = find_bytes(&text[pre_start..clear_off], &alloc_pat) else {
            continue;
        };
        let alloc_off = pre_start + alloc_rel;
        let create_start = alloc_off.saturating_sub(0x48);
        let create_calls = collect_e8_targets(game, create_start, alloc_off);
        let alloc_lock_calls = collect_e8_targets(game, alloc_off + alloc_pat.len(), clear_off);
        let post_end = (clear_off + 0x48).min(text.len());
        let post_calls = collect_e8_targets(game, clear_off + clear_pat.len(), post_end);

        if create_calls.len() >= 2 && alloc_lock_calls.len() == 2 && post_calls.len() >= 5 {
            let n = create_calls.len();
            matched.push((
                create_calls[n - 2],
                create_calls[n - 1],
                alloc_lock_calls[0],
                alloc_lock_calls[1],
                post_calls[0],
                post_calls[1],
                post_calls[2],
                post_calls[3],
                post_calls[4],
            ));
        }
    }

    if matched.len() != 1 {
        return Err(format!(
            "FontDriverFiT atlas texture API matched {} candidates",
            matched.len()
        ));
    }
    Ok(matched[0])
}

fn collect_e8_targets(game: &GameImage, start: usize, end: usize) -> Vec<usize> {
    let text = game.text();
    let body = &text[start..end.min(text.len())];
    let base_va = game.text_base() + start;
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 5 <= body.len() {
        if body[i] == 0xE8 {
            if let Some(target) = game.resolve_rel32_call_in(base_va, body, i + 1) {
                out.push(target);
                i += 5;
                continue;
            }
        }
        i += 1;
    }
    out
}
