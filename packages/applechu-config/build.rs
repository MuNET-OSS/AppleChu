//! 基于包版本与核心配置源码计算构建指纹，用于配置器与两份代理 DLL 的一致性校验。

use std::fs;
use std::path::Path;

const INPUT_FILES: &[&str] = &[
    "Cargo.toml",
    "src/lib.rs",
    "src/schema.rs",
    "src/types.rs",
    "src/render.rs",
    "src/migrate.rs",
    "src/build_id.rs",
];

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set");
    let pkg_version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION must be set");
    let root = Path::new(&manifest_dir);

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

    println!("cargo:rustc-env=APPLECHU_BUILD_ID={pkg_version}+{hash:016x}");
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
