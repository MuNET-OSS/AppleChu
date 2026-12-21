use crate::config::Config;
use crate::patch_engine::{apply_patch, PatchVariant, VersionedPatch};
use crate::util::memory::PatchMemory;

pub(crate) fn apply_early<M: PatchMemory>(api: &M, config: &Config) {
    if !config.gameplay.free_play {
        return;
    }
    apply_patch(
        api,
        &VersionedPatch {
            name: "free play",
            variants: &[PatchVariant {
                pattern: Some("E8 ?? ?? ?? ?? 3C 01 75 ?? 6A 09"),
                pattern_offset: 5,
                known_offsets: &[],
                expected: &[0x3C, 0x01],
                patch: &[0x38, 0xC0],
            }],
        },
    );
}
