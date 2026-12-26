//! 基于 git tag、构建时间戳与核心配置源码计算统一版本信息与构建指纹，
//! 供配置器与两份代理 DLL 共享版本展示、更新判定以及一致性校验。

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
    "src/segatools_compat.rs",
    "src/build_id.rs",
    "src/version.rs",
];

struct GitVersionInfo {
    version: String,
    semver: String,
    channel: &'static str,
    commits: u64,
    git_hash: String,
}

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set");
    let pkg_version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION must be set");
    let root = Path::new(&manifest_dir);

    for env_key in [
        "APPLECHU_BUILD_TIMESTAMP",
        "GITHUB_EVENT_NAME",
        "GITHUB_REF",
        "GITHUB_REF_NAME",
        "GITHUB_HEAD_REF",
        "GITHUB_ACTIONS",
        "CI",
    ] {
        println!("cargo:rerun-if-env-changed={env_key}");
    }

    watch_git_head_refs(root);

    let timestamp = resolve_build_timestamp(root);
    let version_info = resolve_git_version(root, &pkg_version);

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash = fnv1a_update(hash, version_info.semver.as_bytes());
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

    println!("cargo:rustc-env=APPLECHU_SEMVER={}", version_info.semver);
    println!("cargo:rustc-env=APPLECHU_VERSION={}", version_info.version);
    println!("cargo:rustc-env=APPLECHU_CHANNEL={}", version_info.channel);
    println!(
        "cargo:rustc-env=APPLECHU_GIT_COMMITS={}",
        version_info.commits
    );
    println!(
        "cargo:rustc-env=APPLECHU_GIT_HASH={}",
        version_info.git_hash
    );
    println!("cargo:rustc-env=APPLECHU_BUILD_TS={timestamp}");
    println!(
        "cargo:rustc-env=APPLECHU_BUILD_ID={}+{timestamp}+{hash:016x}",
        version_info.semver
    );
}

fn resolve_git_version(manifest_dir: &Path, pkg_version: &str) -> GitVersionInfo {
    let fallback_semver = normalize_semver(pkg_version).unwrap_or_else(|| "0.0.0".to_owned());
    let in_ci = is_env_set("CI") || is_env_set("GITHUB_ACTIONS");
    let event_name = std::env::var("GITHUB_EVENT_NAME").unwrap_or_default();
    let github_ref = std::env::var("GITHUB_REF").unwrap_or_default();
    let github_ref_name = std::env::var("GITHUB_REF_NAME").unwrap_or_default();
    let github_head_ref = std::env::var("GITHUB_HEAD_REF").unwrap_or_default();

    let Some(described) = run_git(
        manifest_dir,
        &["describe", "--tags", "--long", "--match", "v*"],
    ) else {
        // 无 git 或无 v* tag 时退回 Cargo.toml 静态版本并标记为 dev
        let git_hash =
            run_git(manifest_dir, &["rev-parse", "--short=7", "HEAD"]).unwrap_or_default();
        let is_dirty = !in_ci && is_git_dirty(manifest_dir);
        let mut version = format!("v{fallback_semver}");
        if !git_hash.is_empty() {
            version = format!("{version}-0-g{git_hash}");
        }
        if is_dirty {
            version.push_str("-dirty");
        }
        return GitVersionInfo {
            version,
            semver: fallback_semver,
            channel: "dev",
            commits: 0,
            git_hash,
        };
    };

    let Some((tag_raw, commits, git_hash)) = parse_git_describe_long(&described) else {
        return GitVersionInfo {
            version: format!("v{fallback_semver}"),
            semver: fallback_semver,
            channel: "dev",
            commits: 0,
            git_hash: String::new(),
        };
    };

    let stable_semver = parse_stable_semver(tag_raw);
    let semver = stable_semver
        .clone()
        .or_else(|| normalize_semver(tag_raw))
        .unwrap_or(fallback_semver);
    let is_stable_tag = stable_semver.is_some();
    let is_dirty = !in_ci && is_git_dirty(manifest_dir);

    let extra_suffix = resolve_branch_or_pr_suffix(
        manifest_dir,
        in_ci,
        &event_name,
        &github_ref,
        &github_ref_name,
        &github_head_ref,
    );

    let mut version = if !is_stable_tag {
        // 预发布或非法后缀 tag 保留原始标识，绝不截断成稳定版版本号
        if commits == 0 {
            tag_raw.to_owned()
        } else {
            format!("{tag_raw}-{commits}-g{git_hash}")
        }
    } else if commits == 0 {
        format!("v{semver}")
    } else {
        format!("v{semver}-{commits}-g{git_hash}")
    };
    if let Some(ref suffix) = extra_suffix {
        version.push('-');
        version.push_str(suffix);
    }
    if is_dirty {
        version.push_str("-dirty");
    }

    let channel = if !is_stable_tag || extra_suffix.is_some() || is_dirty {
        "dev"
    } else if commits == 0 {
        if in_ci && !github_ref.starts_with("refs/tags/v") {
            "dev"
        } else {
            "release"
        }
    } else if in_ci && (event_name == "pull_request" || github_ref != "refs/heads/main") {
        "dev"
    } else {
        "ci"
    };

    GitVersionInfo {
        version,
        semver,
        channel,
        commits,
        git_hash,
    }
}

/// 从右向左解析 `git describe --tags --long` 输出，兼容 tag 本身包含 `-` 的情况。
fn parse_git_describe_long(raw: &str) -> Option<(&str, u64, String)> {
    let (prefix, hash_part) = raw.rsplit_once('-')?;
    let hash = hash_part.strip_prefix('g')?;
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let (tag, commits_str) = prefix.rsplit_once('-')?;
    let commits = commits_str.parse::<u64>().ok()?;
    Some((tag, commits, hash.to_owned()))
}

/// 仅接受严格稳定版 tag（例如 `v2.2`、`v2.2.0`）；预发布或非法后缀返回 `None`。
fn parse_stable_semver(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))?;
    if without_v.contains('-') {
        return None;
    }
    parse_numeric_semver_core(without_v)
}

fn normalize_semver(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = without_v.split('-').next()?;
    parse_numeric_semver_core(core)
}

fn parse_numeric_semver_core(core: &str) -> Option<String> {
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = match parts.next() {
        None => 0,
        Some(s) => s.parse::<u64>().ok()?,
    };
    let patch = match parts.next() {
        None => 0,
        Some(s) => s.parse::<u64>().ok()?,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(format!("{major}.{minor}.{patch}"))
}

fn resolve_branch_or_pr_suffix(
    manifest_dir: &Path,
    in_ci: bool,
    event_name: &str,
    github_ref: &str,
    github_ref_name: &str,
    github_head_ref: &str,
) -> Option<String> {
    if in_ci {
        if event_name == "pull_request" {
            if let Some(pr_num) = github_ref
                .strip_prefix("refs/pull/")
                .and_then(|s| s.split('/').next())
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            {
                return Some(format!("pr{pr_num}"));
            }
            let sanitized = sanitize_ref_name(github_head_ref);
            return (!sanitized.is_empty()).then_some(sanitized);
        }

        if github_ref.starts_with("refs/tags/v") || github_ref == "refs/heads/main" {
            return None;
        }

        if let Some(branch) = github_ref.strip_prefix("refs/heads/") {
            let sanitized = sanitize_ref_name(branch);
            return (!sanitized.is_empty()).then_some(sanitized);
        }
        if !github_ref_name.is_empty() && github_ref_name != "main" {
            let sanitized = sanitize_ref_name(github_ref_name);
            return (!sanitized.is_empty()).then_some(sanitized);
        }
    }

    // 本地构建：main 分支或 detached HEAD（如直接检出 tag/commit）不附加分支后缀
    let branch = run_git(manifest_dir, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if branch == "main" || branch == "HEAD" {
        return None;
    }
    let sanitized = sanitize_ref_name(&branch);
    (!sanitized.is_empty()).then_some(sanitized)
}

fn sanitize_ref_name(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        let valid = ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-');
        let mapped = if valid { ch } else { '-' };
        if mapped == '-' {
            if !out.is_empty() && !last_dash {
                out.push('-');
                last_dash = true;
            }
        } else {
            out.push(mapped);
            last_dash = false;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn is_env_set(name: &str) -> bool {
    std::env::var(name)
        .map(|v| {
            let t = v.trim();
            !t.is_empty() && t != "0" && !t.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

fn is_git_dirty(manifest_dir: &Path) -> bool {
    run_git(manifest_dir, &["status", "--porcelain"])
        .is_some_and(|output| !output.trim().is_empty())
}

fn run_git(manifest_dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(manifest_dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    Some(trimmed.to_owned())
}

fn resolve_build_timestamp(manifest_dir: &Path) -> u64 {
    if let Ok(raw) = std::env::var("APPLECHU_BUILD_TIMESTAMP") {
        if let Ok(ts) = raw.trim().parse::<u64>() {
            if ts > 0 {
                return ts;
            }
        }
    }

    if let Some(text) = run_git(manifest_dir, &["log", "-1", "--format=%ct"]) {
        if let Ok(ts) = text.parse::<u64>() {
            return ts;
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

    let tags_dir = git_dir.join("refs/tags");
    if tags_dir.is_dir() {
        println!("cargo:rerun-if-changed={}", tags_dir.display());
    }
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
