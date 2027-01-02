//! 内置 DLL 释放、安装目录探测、自我复制/移动与 `segatools.ini` 迁移备份。

use std::fs;
use std::path::{Path, PathBuf};

use applechu_config::{
    DllConsistencyReport, DllStatus, LoadedConfig, CONFIG_FILENAME, SEGATOOLS_FILENAME,
};

use crate::platform;

include!(concat!(env!("OUT_DIR"), "/embedded_dlls.rs"));

pub const CONFIG_EXE_NAME: &str = "AppleChuConfig.exe";
const GAME_EXE_NAME: &str = "chusanApp.exe";

#[derive(Clone, Copy, Debug)]
pub struct EmbeddedDlls {
    pub winhttp: Option<&'static [u8]>,
    pub winmm: Option<&'static [u8]>,
}

impl EmbeddedDlls {
    pub fn is_complete(self) -> bool {
        self.winhttp.is_some() && self.winmm.is_some()
    }
}

pub fn embedded_dlls() -> EmbeddedDlls {
    EmbeddedDlls {
        winhttp: EMBEDDED_WINHTTP_DLL,
        winmm: EMBEDDED_WINMM_DLL,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TargetDirInspection {
    pub has_chusan_app: bool,
    /// 当前目录未找到 `chusanApp.exe` 但子目录 `bin/` 下存在时给出修正建议。
    pub suggested_bin_dir: Option<PathBuf>,
    pub has_existing_applechu: bool,
    pub has_existing_config: bool,
    pub will_migrate_segatools: bool,
    pub has_non_ascii_path: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallOutcome {
    pub target_dir: PathBuf,
    pub migrated_segatools: bool,
    pub backup_dir_name: Option<String>,
}

pub(crate) fn has_chusan_app(dir: &Path) -> bool {
    find_child_ci(dir, GAME_EXE_NAME).is_some_and(|p| p.is_file())
}

pub(crate) fn has_applechu_toml(dir: &Path) -> bool {
    find_child_ci(dir, CONFIG_FILENAME).is_some_and(|p| p.is_file())
}

pub(crate) fn find_config_exe(dir: &Path) -> Option<PathBuf> {
    find_child_ci(dir, CONFIG_EXE_NAME).filter(|p| p.is_file())
}

/// 以当前 exe 目录为基准自动探测游戏目录：优先当前目录，其次 `bin/` 子目录，否则不选中。
pub fn detect_default_install_dir(exe_dir: &Path) -> Option<PathBuf> {
    if has_chusan_app(exe_dir) {
        return Some(exe_dir.to_path_buf());
    }
    if let Some(bin_dir) = find_child_ci(exe_dir, "bin").filter(|p| p.is_dir()) {
        if has_chusan_app(&bin_dir) {
            return Some(bin_dir);
        }
    }
    None
}

/// 检查用户选中目录中的游戏主程序、已有 AppleChu 文件以及待迁移的 `segatools.ini`。
pub fn inspect_target_dir(dir: &Path) -> TargetDirInspection {
    let has_chusan_app = has_chusan_app(dir);
    let suggested_bin_dir = if !has_chusan_app {
        find_child_ci(dir, "bin")
            .filter(|p| p.is_dir())
            .filter(|bin| self::has_chusan_app(bin))
    } else {
        None
    };
    let has_existing_config = has_applechu_toml(dir);
    let has_existing_applechu = has_existing_config
        || find_child_ci(dir, "winhttp.dll").is_some_and(|p| p.is_file())
        || find_child_ci(dir, "winmm.dll").is_some_and(|p| p.is_file())
        || find_child_ci(dir, CONFIG_EXE_NAME).is_some_and(|p| p.is_file());
    let has_segatools = find_child_ci(dir, SEGATOOLS_FILENAME).is_some_and(|p| p.is_file());
    let will_migrate_segatools = !has_existing_config && has_segatools;
    let has_non_ascii_path = applechu_config_gui::has_non_ascii_path(dir);

    TargetDirInspection {
        has_chusan_app,
        suggested_bin_dir,
        has_existing_applechu,
        has_existing_config,
        will_migrate_segatools,
        has_non_ascii_path,
    }
}

/// 释放内置 DLL 到目标目录。`only_needed` 为 `Some` 时仅替换缺失或不匹配的 DLL。
pub fn write_embedded_dlls(
    target_dir: &Path,
    embedded: EmbeddedDlls,
    only_needed: Option<&DllConsistencyReport>,
) -> Result<(), String> {
    let winhttp = embedded.winhttp.ok_or_else(|| {
        "当前构建未内置 winhttp.dll，请使用发布包中的 AppleChuConfig.exe".to_owned()
    })?;
    let winmm = embedded.winmm.ok_or_else(|| {
        "当前构建未内置 winmm.dll，请使用发布包中的 AppleChuConfig.exe".to_owned()
    })?;

    let write_http = only_needed.is_none_or(|r| {
        matches!(
            r.winhttp,
            DllStatus::Missing | DllStatus::Mismatch { .. } | DllStatus::ReadError(_)
        )
    });
    let write_mm = only_needed.is_none_or(|r| {
        matches!(
            r.winmm,
            DllStatus::Missing | DllStatus::Mismatch { .. } | DllStatus::ReadError(_)
        )
    });

    let winhttp_path = target_dir.join("winhttp.dll");
    let winmm_path = target_dir.join("winmm.dll");

    // 同时替换两份 DLL 时先暂存旧 winhttp.dll 内容，防止 winmm.dll 写入失败留下混搭双代理
    let prev_winhttp = if write_http && write_mm {
        fs::read(&winhttp_path).ok()
    } else {
        None
    };
    let winhttp_existed = write_http && write_mm && winhttp_path.exists();

    if write_http {
        platform::write_binary_replacing(&winhttp_path, winhttp)?;
    }
    if write_mm {
        if let Err(err) = platform::write_binary_replacing(&winmm_path, winmm) {
            if write_http {
                if let Some(old_bytes) = prev_winhttp {
                    let _ = platform::write_binary_replacing(&winhttp_path, &old_bytes);
                } else if !winhttp_existed {
                    let _ = fs::remove_file(&winhttp_path);
                }
            }
            return Err(err);
        }
    }
    Ok(())
}

/// 执行完整安装流程：释放双 DLL、按需迁移备份 `segatools.ini`、复制或移动自身到目标目录。
pub fn perform_install(
    exe_path: Option<&Path>,
    target_dir: &Path,
    embedded: EmbeddedDlls,
) -> Result<InstallOutcome, String> {
    if !embedded.is_complete() {
        return Err(
            "当前配置器未内置代理 DLL，无法执行安装，请使用完整发布包或 build.ps1 构建".to_owned(),
        );
    }

    // 先写 DLL，若游戏仍在运行导致文件占用可提前中止，避免破坏原有目录状态
    write_embedded_dlls(target_dir, embedded, None)?;

    let mut migrated_segatools = false;
    let mut backup_dir_name = None;

    if let Some(result) = load_segatools_with_raw_if_no_config(target_dir) {
        let (loaded, raw_segatools) = result?;
        // 即使缺少有效 Keychip 也要先安全落盘，避免随后移走 segatools.ini 导致配置丢失
        loaded
            .write_rendered_atomic()
            .map_err(|err| format!("写入 AppleChu.toml 失败：{err}"))?;

        let backup_name = backup_segatools_files(target_dir)?;
        applechu_config::sync_compat_segatools_ini(target_dir, &loaded, Some(&raw_segatools))
            .map_err(|err| format!("生成兼容 segatools.ini 失败：{err}"))?;
        migrated_segatools = true;
        backup_dir_name = Some(backup_name);
    }

    if let Some(src_exe) = exe_path {
        relocate_self(src_exe, target_dir)?;
    }

    Ok(InstallOutcome {
        target_dir: target_dir.to_path_buf(),
        migrated_segatools,
        backup_dir_name,
    })
}

fn relocate_self(src_exe: &Path, target_dir: &Path) -> Result<(), String> {
    let Some(exe_dir) = src_exe.parent() else {
        return Ok(());
    };
    if is_same_path(exe_dir, target_dir) {
        return Ok(());
    }

    let dst_exe = target_dir.join(CONFIG_EXE_NAME);
    // 安装目标正好是当前目录下的 bin 时直接移动自身，避免外层和 bin 内各留一份不同版本配置器
    if is_same_path(&exe_dir.join("bin"), target_dir) {
        platform::move_file_replacing(src_exe, &dst_exe)
            .map_err(|err| format!("移动配置器到 bin 目录失败：{err}"))?;
    } else {
        fs::copy(src_exe, &dst_exe).map_err(|err| format!("复制配置器到目标目录失败：{err}"))?;
    }
    Ok(())
}

/// 读取目录内 `segatools.ini` 原始文本（忽略文件名大小写）。
pub(crate) fn read_segatools_text(dir: &Path) -> Option<Result<String, String>> {
    let segatools_path = find_child_ci(dir, SEGATOOLS_FILENAME).filter(|p| p.is_file())?;
    let bytes = match fs::read(&segatools_path) {
        Ok(b) => b,
        Err(err) => return Some(Err(format!("读取 segatools.ini 失败：{err}"))),
    };
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    };
    Some(Ok(text))
}

fn load_segatools_with_raw_if_no_config(
    dir: &Path,
) -> Option<Result<(LoadedConfig, String), String>> {
    if find_child_ci(dir, CONFIG_FILENAME).is_some_and(|p| p.is_file()) {
        return None;
    }
    let text = match read_segatools_text(dir)? {
        Ok(text) => text,
        Err(err) => return Some(Err(err)),
    };
    Some(Ok((LoadedConfig::from_segatools_ini(dir, &text), text)))
}

/// 若目录内无 `AppleChu.toml` 但存在 `segatools.ini`，读取并返回差量迁移后的配置。
pub(crate) fn load_segatools_if_no_config(dir: &Path) -> Option<Result<LoadedConfig, String>> {
    load_segatools_with_raw_if_no_config(dir).map(|res| res.map(|(loaded, _)| loaded))
}

pub(crate) fn backup_segatools_files(target_dir: &Path) -> Result<String, String> {
    let (backup_dir, backup_name) = create_unique_backup_dir(target_dir)?;

    move_matching_files(target_dir, &backup_dir, is_segatools_legacy_file, false)?;

    // 若安装在 bin 目录内，同时检查外层目录中的旧启动脚本并一并移入备份
    let is_bin_dir = target_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("bin"));
    if is_bin_dir {
        if let Some(parent_dir) = target_dir.parent() {
            if !parent_dir.as_os_str().is_empty() && parent_dir.is_dir() {
                move_matching_files(parent_dir, &backup_dir, is_launcher_script, true)?;
            }
        }
    }

    Ok(backup_name)
}

fn create_unique_backup_dir(target_dir: &Path) -> Result<(PathBuf, String), String> {
    let first = target_dir.join("backup");
    if !first.exists() {
        fs::create_dir(&first).map_err(|err| format!("创建 backup 目录失败：{err}"))?;
        return Ok((first, "backup".to_owned()));
    }
    for index in 1..=999 {
        let name = format!("backup_{index}");
        let candidate = target_dir.join(&name);
        if !candidate.exists() {
            fs::create_dir(&candidate).map_err(|err| format!("创建 {name} 目录失败：{err}"))?;
            return Ok((candidate, name));
        }
    }
    Err("无法创建备份目录：backup 编号已用尽".to_owned())
}

fn move_matching_files(
    from_dir: &Path,
    backup_dir: &Path,
    predicate: fn(&str) -> bool,
    from_parent: bool,
) -> Result<(), String> {
    let entries = fs::read_dir(from_dir)
        .map_err(|err| format!("读取目录 {} 失败：{err}", from_dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !predicate(name) {
            continue;
        }
        let dst = unique_backup_file_path(backup_dir, name, from_parent);
        platform::move_file_replacing(&path, &dst)
            .map_err(|err| format!("备份旧文件 {name} 失败：{err}"))?;
    }
    Ok(())
}

fn unique_backup_file_path(backup_dir: &Path, name: &str, from_parent: bool) -> PathBuf {
    let direct = backup_dir.join(name);
    if !direct.exists() {
        return direct;
    }
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = path.extension().and_then(|e| e.to_str());
    let suffix = if from_parent { "_parent" } else { "" };

    if !suffix.is_empty() {
        let candidate_name = match ext {
            Some(ext) => format!("{stem}{suffix}.{ext}"),
            None => format!("{stem}{suffix}"),
        };
        let candidate = backup_dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }

    for idx in 1..=999 {
        let candidate_name = match ext {
            Some(ext) => format!("{stem}{suffix}_{idx}.{ext}"),
            None => format!("{stem}{suffix}_{idx}"),
        };
        let candidate = backup_dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    direct
}

fn is_segatools_legacy_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "segatools.ini" | "inject_x86.exe" | "inject_x64.exe"
    ) {
        return true;
    }
    if lower.ends_with(".dll")
        && (lower.starts_with("chusanhook") || lower.starts_with("chusanamhook"))
    {
        return true;
    }
    is_launcher_script(name)
}

fn is_launcher_script(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        "start.bat" | "start.cmd" | "launch.bat" | "launch.cmd" | "启动.bat" | "启动.cmd"
    )
}

fn find_child_ci(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let direct = dir.join(target_name);
    if direct.exists() {
        return Some(direct);
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(target_name))
        {
            return Some(path);
        }
    }
    None
}

pub(crate) fn is_same_path(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(l), Ok(r)) => l == r,
        _ => left == right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("applechu-installer-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const FAKE_DLLS: EmbeddedDlls = EmbeddedDlls {
        winhttp: Some(b"WINHTTP-FAKE-APPLECHU_BUILD_ID=2.1.0+1700000000+aaaa\0"),
        winmm: Some(b"WINMM-FAKE-APPLECHU_BUILD_ID=2.1.0+1700000000+aaaa\0"),
    };

    #[test]
    fn detects_default_install_dir_and_suggests_bin_fix() {
        let root = make_temp_dir("detect");
        assert_eq!(detect_default_install_dir(&root), None);

        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("chusanApp.exe"), b"").unwrap();
        assert_eq!(detect_default_install_dir(&root), Some(bin.clone()));

        let insp = inspect_target_dir(&root);
        assert!(!insp.has_chusan_app);
        assert_eq!(insp.suggested_bin_dir, Some(bin));

        fs::write(root.join("chusanApp.exe"), b"").unwrap();
        assert_eq!(detect_default_install_dir(&root), Some(root.clone()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_to_child_bin_moves_self_and_migrates_with_backup() {
        let root = make_temp_dir("bin-move");
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(bin.join("backup")).unwrap();

        let outer_exe = root.join(CONFIG_EXE_NAME);
        fs::write(&outer_exe, b"SELF-EXE").unwrap();
        fs::write(root.join("启动.bat"), b"@echo outer").unwrap();
        fs::write(root.join("launch.cmd"), b"@echo outer cmd").unwrap();

        fs::write(bin.join("chusanApp.exe"), b"").unwrap();
        fs::write(
            bin.join("segatools.ini"),
            "[dns]\ndefault=play.example.com\n[keychip]\nid=A69E-01A88888888\n",
        )
        .unwrap();
        fs::write(bin.join("inject_x86.exe"), b"").unwrap();
        fs::write(bin.join("inject_x64.exe"), b"").unwrap();
        fs::write(bin.join("chusanhook_x86.dll"), b"").unwrap();
        fs::write(bin.join("chusanhook_x64.dll"), b"").unwrap();
        fs::write(bin.join("chusanamhook.dll"), b"").unwrap();
        fs::write(bin.join("start.bat"), b"").unwrap();
        fs::write(bin.join("启动.bat"), b"@echo inner").unwrap();

        let outcome = perform_install(Some(&outer_exe), &bin, FAKE_DLLS).unwrap();
        assert!(outcome.migrated_segatools);
        assert_eq!(outcome.backup_dir_name.as_deref(), Some("backup_1"));

        // 外层 exe 已移动到 bin 内，不残留副本
        assert!(!outer_exe.exists());
        assert_eq!(fs::read(bin.join(CONFIG_EXE_NAME)).unwrap(), b"SELF-EXE");

        // 双 DLL 与配置均已写入
        assert_eq!(
            fs::read(bin.join("winhttp.dll")).unwrap(),
            FAKE_DLLS.winhttp.unwrap()
        );
        assert_eq!(
            fs::read(bin.join("winmm.dll")).unwrap(),
            FAKE_DLLS.winmm.unwrap()
        );
        let toml = fs::read_to_string(bin.join(CONFIG_FILENAME)).unwrap();
        assert!(toml.contains("Default = \"play.example.com\""));

        // 目标目录及外层脚本已移入 backup_1，重名外层启动.bat 自动加后缀
        let bdir = bin.join("backup_1");
        for moved in [
            "segatools.ini",
            "inject_x86.exe",
            "inject_x64.exe",
            "chusanhook_x86.dll",
            "chusanhook_x64.dll",
            "chusanamhook.dll",
            "start.bat",
            "启动.bat",
            "启动_parent.bat",
            "launch.cmd",
        ] {
            assert!(bdir.join(moved).exists(), "缺少备份文件: {moved}");
        }
        assert!(!bin.join("segatools.ini").exists());
        assert!(!bin.join("chusanamhook.dll").exists());
        assert!(!root.join("启动.bat").exists());
        assert!(!root.join("launch.cmd").exists());
        assert_eq!(fs::read(bdir.join("启动.bat")).unwrap(), b"@echo inner");
        assert_eq!(
            fs::read(bdir.join("启动_parent.bat")).unwrap(),
            b"@echo outer"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_with_external_chuniio_keeps_stripped_segatools_ini() {
        let root = make_temp_dir("ext-chuniio-migrate");
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let src_exe = root.join(CONFIG_EXE_NAME);
        fs::write(&src_exe, b"SELF-EXE").unwrap();

        fs::write(bin.join("chusanApp.exe"), b"").unwrap();
        fs::write(bin.join("custom_io.dll"), b"").unwrap();
        let original_ini = "\
[dns]
default=play.example.com
[keychip]
id=A69E-01A88888888
[chuniio]
path=custom_io.dll
[io3]
test=0x73
ir=0xAA
[nico]
port=COM9
";
        fs::write(bin.join("segatools.ini"), original_ini).unwrap();

        let outcome = perform_install(Some(&src_exe), &bin, FAKE_DLLS).unwrap();
        assert!(outcome.migrated_segatools);

        // 备份目录保留原始完整 segatools.ini
        assert_eq!(
            fs::read_to_string(bin.join("backup").join("segatools.ini")).unwrap(),
            original_ini
        );

        // 工作目录写入精简兼容 segatools.ini（剔除 dns/keychip/chuniio，保留 io3 与 nico）
        let compat = fs::read_to_string(bin.join("segatools.ini")).unwrap();
        assert!(compat.starts_with("; 此文件由 AppleChu 自动同步"));
        assert!(!compat.contains("[dns]"));
        assert!(!compat.contains("[keychip]"));
        assert!(!compat.contains("[chuniio]"));
        assert!(compat.contains("test=0x00"));
        assert!(compat.contains("service=0x00"));
        assert!(compat.contains("coin=0x00"));
        assert!(compat.contains("ir=0xAA"));
        assert!(compat.contains("[nico]\nport=COM9\n"));

        // 迁移出的 AppleChu.toml 保留原始 test=0x73 (F4)
        let migrated_toml = fs::read_to_string(bin.join(CONFIG_FILENAME)).unwrap();
        assert!(migrated_toml.contains("TestKey = \"F4\""));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_to_other_dir_copies_self_and_preserves_existing_toml() {
        let src_dir = make_temp_dir("copy-src");
        let dst_dir = make_temp_dir("copy-dst");
        let src_exe = src_dir.join(CONFIG_EXE_NAME);
        fs::write(&src_exe, b"SELF-EXE").unwrap();

        let existing_toml =
            "ConfigVersion = 2\n[Server]\nDefault = \"keep.me\"\nKeychip = \"A69E-01A88888888\"\n";
        fs::write(dst_dir.join(CONFIG_FILENAME), existing_toml).unwrap();
        fs::write(dst_dir.join("segatools.ini"), "[dns]\ndefault=ignore.me\n").unwrap();

        let outcome = perform_install(Some(&src_exe), &dst_dir, FAKE_DLLS).unwrap();
        assert!(!outcome.migrated_segatools);
        assert!(outcome.backup_dir_name.is_none());

        assert!(src_exe.exists());
        assert!(dst_dir.join(CONFIG_EXE_NAME).exists());
        assert_eq!(
            fs::read_to_string(dst_dir.join(CONFIG_FILENAME)).unwrap(),
            existing_toml
        );
        // 已有 AppleChu.toml 时不迁移也不移动 segatools.ini
        assert!(dst_dir.join("segatools.ini").exists());

        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn install_to_same_dir_keeps_self_in_place() {
        let dir = make_temp_dir("same-dir");
        let exe = dir.join(CONFIG_EXE_NAME);
        fs::write(&exe, b"SELF-EXE").unwrap();

        let outcome = perform_install(Some(&exe), &dir, FAKE_DLLS).unwrap();
        assert!(!outcome.migrated_segatools);
        assert_eq!(fs::read(&exe).unwrap(), b"SELF-EXE");
        assert!(dir.join("winhttp.dll").exists());
        assert!(dir.join("winmm.dll").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_embedded_dlls_rolls_back_winhttp_when_winmm_fails() {
        let dir = make_temp_dir("rollback-existing");
        let winhttp_path = dir.join("winhttp.dll");
        let winmm_path = dir.join("winmm.dll");
        fs::write(&winhttp_path, b"OLD-WINHTTP").unwrap();
        // 用同名目录制造 winmm.dll 写入失败
        fs::create_dir(&winmm_path).unwrap();

        let err = write_embedded_dlls(&dir, FAKE_DLLS, None);
        assert!(err.is_err());
        assert_eq!(fs::read(&winhttp_path).unwrap(), b"OLD-WINHTTP");
        let _ = fs::remove_dir_all(&dir);

        let dir_new = make_temp_dir("rollback-new");
        fs::create_dir(dir_new.join("winmm.dll")).unwrap();
        let err_new = write_embedded_dlls(&dir_new, FAKE_DLLS, None);
        assert!(err_new.is_err());
        assert!(!dir_new.join("winhttp.dll").exists());
        let _ = fs::remove_dir_all(&dir_new);
    }

    #[test]
    fn inspect_target_dir_flags_non_ascii_paths() {
        let temp_root = std::env::temp_dir();
        if temp_root.to_str().is_some_and(str::is_ascii) {
            let ascii_dir = make_temp_dir("ascii-check");
            assert!(!inspect_target_dir(&ascii_dir).has_non_ascii_path);
            let _ = fs::remove_dir_all(&ascii_dir);
        }

        let cn_root = make_temp_dir("中文目录");
        let cn_bin = cn_root.join("bin");
        fs::create_dir_all(&cn_bin).unwrap();
        assert!(inspect_target_dir(&cn_root).has_non_ascii_path);
        assert!(inspect_target_dir(&cn_bin).has_non_ascii_path);
        let _ = fs::remove_dir_all(&cn_root);
    }
}
