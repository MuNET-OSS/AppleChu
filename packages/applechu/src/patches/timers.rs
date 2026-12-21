use crate::config::Config;
use crate::patch_engine::{apply_patch, PatchVariant, VersionedPatch};
use crate::util::memory::PatchMemory;
use crate::util::pattern;

const DISABLE_TIMER_PATTERN: &str = concat!(
    "85 C0 74 ?? 83 F8 08 74 ?? E8 ?? ?? ?? ?? 3C 01 74 ?? ",
    "8B 0D ?? ?? ?? ?? E8 ?? ?? ?? ?? 8B C8 E8 ?? ?? ?? ?? ",
    "8D 48 78 E8 ?? ?? ?? ?? 3C 01 74 ?? 56 8D 8F A8 00 00 00 E8"
);
const DISABLE_TIMER_PATTERN_OFFSET: isize = 46;

struct TimerSite {
    name: &'static str,
    pattern: &'static str,
    pattern_offset: isize,
}

pub(crate) fn apply_early<M: PatchMemory>(api: &M, config: &Config) {
    apply_disable_timer(api, config);
    apply_custom_timers(api, config);
}

fn apply_disable_timer<M: PatchMemory>(api: &M, config: &Config) {
    if !config.gameplay.disable_song_timer {
        return;
    }
    apply_patch(
        api,
        &VersionedPatch {
            name: "disable song timer",
            variants: &[PatchVariant {
                pattern: Some(DISABLE_TIMER_PATTERN),
                pattern_offset: DISABLE_TIMER_PATTERN_OFFSET,
                known_offsets: &[0x9BE10D, 0x9DCEED, 0x9DD9BD],
                expected: &[0x74],
                patch: &[0xEB],
            }],
        },
    );
}

fn apply_custom_timers<M: PatchMemory>(api: &M, config: &Config) {
    if let Some(value) = config.advanced.map_select_timer {
        apply_timer(
            api,
            value,
            &TimerSite {
                name: "map select timer",
                pattern: "6A 01 8B CF E8 ?? ?? ?? ?? 68 84 03 00 00 6A 0A 6A ?? 8B CF E8",
                pattern_offset: 17,
            },
        );
    }
    if let Some(value) = config.advanced.ticket_select_timer {
        apply_timer(
            api,
            value,
            &TimerSite {
                name: "ticket select timer",
                pattern: "6A 01 8B CE E8 ?? ?? ?? ?? 68 84 03 00 00 6A 0A 6A ?? 8B CE E8",
                pattern_offset: 17,
            },
        );
    }
    if let Some(value) = config.advanced.course_select_timer {
        apply_timer(
            api,
            value,
            &TimerSite {
                name: "course select timer",
                pattern: "E8 ?? ?? ?? ?? 6A ?? E8 ?? ?? ?? ?? 83 C4 04 8D 4E 08 05 84 03 00 00",
                pattern_offset: 6,
            },
        );
    }
}

fn apply_timer<M: PatchMemory>(api: &M, value: i8, site: &TimerSite) {
    let found = pattern::scan(api, site.pattern);
    let addr = if found == 0 {
        None
    } else {
        found.checked_add_signed(site.pattern_offset)
    };
    let Some(addr) = addr else {
        api.log_warn(&format!("{}: not found", site.name));
        return;
    };
    if api.mem_write(addr, &value.to_le_bytes()) {
        api.log_info(&format!("patch applied: {} = {}", site.name, value));
    } else {
        api.log_warn(&format!("patch write failed: {}", site.name));
    }
}
