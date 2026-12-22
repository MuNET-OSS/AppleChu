//! 基于包版本、构建时间戳与核心配置源码计算构建指纹，用于配置器与两份代理 DLL 的一致性与新旧校验。

use std::fs;
use std::path::Path;
use std::process::Command;

const INPUT_FILES: &[&str] = &[
    "Cargo.toml",
    "src/lib.rs",
    "src/schema.rs",
    "src/types.rs",
    "src/render.rs",
    "src/migrate.rs",
    "src/segatools.rs",
    "src/build_id.rs",
];

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set");
    let pkg_version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION must be set");
    let root = Path::new(&manifest_dir);

    println!("cargo:rerun-if-env-changed=APPLECHU_BUILD_TIMESTAMP");
    let timestamp = resolve_build_timestamp(root);

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash = fnv1a_update(hash, pkg_version.as_bytes());
    hash = fnv1a_update(hash, &[0]);

    for rel in INPUT_FILES {
        let path = root.join(rel);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("读取 {} 失败: {e}", path.display()));
        hash = fnv1a_update(hash, rel.as_bytes());
        hash = fnv1a_update(hash, &[0]);
        // 统一 CRLF/LF，避免 Windows 与 Linux 交叉构建算出不同指纹
        for &byte in &bytes {
            if byte != b'\r' {
                hash = fnv1a_update(hash, &[byte]);
            }
        }
        hash = fnv1a_update(hash, &[0]);
    }

    println!("cargo:rustc-env=APPLECHU_BUILD_ID={pkg_version}+{timestamp}+{hash:016x}");
}

fn resolve_build_timestamp(manifest_dir: &Path) -> u64 {
    if let Ok(raw) = std::env::var("APPLECHU_BUILD_TIMESTAMP") {
        if let Ok(ts) = raw.trim().parse::<u64>() {
            if ts > 0 {
                return ts;
            }
        }
    }

    watch_git_head_refs(manifest_dir);

    if let Ok(output) = Command::new("git")
        .args(["log", "-1", "--format=%ct"])
        .current_dir(manifest_dir)
        .output()
    {
        if output.status.success() {
            if let Ok(text) = std::str::from_utf8(&output.stdout) {
                if let Ok(ts) = text.trim().parse::<u64>() {
                    return ts;
                }
            }
        }
    }

    0
}

fn watch_git_head_refs(manifest_dir: &Path) {
    let dot_git = manifest_dir.join("../../.git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else if dot_git.is_file() {
        let Ok(content) = fs::read_to_string(&dot_git) else {
            return;
        };
        let Some(rel) = content.trim().strip_prefix("gitdir:") else {
            return;
        };
        let raw = Path::new(rel.trim());
        if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            dot_git.parent().unwrap_or(manifest_dir).join(raw)
        }
    } else {
        return;
    };

    let head = git_dir.join("HEAD");
    if head.is_file() {
        println!("cargo:rerun-if-changed={}", head.display());
        if let Ok(content) = fs::read_to_string(&head) {
            if let Some(ref_rel) = content.trim().strip_prefix("ref:") {
                let ref_path = git_dir.join(ref_rel.trim());
                if ref_path.is_file() {
                    println!("cargo:rerun-if-changed={}", ref_path.display());
                }
            }
        }
    }

    let packed_refs = git_dir.join("packed-refs");
    if packed_refs.is_file() {
        println!("cargo:rerun-if-changed={}", packed_refs.display());
    }
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
