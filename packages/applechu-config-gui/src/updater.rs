//! 配置器自更新管理：拉取 COS 更新清单、按渠道比较版本、后台下载校验并安全自替换重启。

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use applechu_config::{build_timestamp, current_channel, is_remote_newer, ReleaseChannel, VERSION};
use serde::Deserialize;

use crate::http;
use crate::installer;

pub const DEFAULT_FEED_URL: &str =
    "https://munet-version-config-1251600285.cos.ap-shanghai.myqcloud.com/applechu.json";

const STAGING_NAME: &str = ".AppleChuConfig.update.exe";
const TEMP_NAME: &str = ".AppleChuConfig.update.download";
const PROGRESS_INTERVAL: Duration = Duration::from_millis(120);
const CLEANUP_ATTEMPTS: usize = 40;
const CLEANUP_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Feed {
    pub release: Option<FeedEntry>,
    pub ci: Option<FeedEntry>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FeedEntry {
    pub version: String,
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    pub url: String,
    #[serde(default)]
    pub published_at: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateTargets {
    pub primary_exe: PathBuf,
    pub also_replace_exe: Option<PathBuf>,
}

/// 根据当前运行程序与编辑目录解析需要替换的可执行文件。
/// 从其他目录启动并安装到游戏目录后，必须优先替换并重启游戏目录内的配置器。
pub fn resolve_update_targets(
    current_exe: Option<&Path>,
    editor_dir: Option<&Path>,
) -> Option<UpdateTargets> {
    if let (Some(exe), Some(dir)) = (current_exe, editor_dir) {
        if exe
            .parent()
            .is_some_and(|parent| installer::is_same_path(parent, dir))
        {
            return Some(UpdateTargets {
                primary_exe: exe.to_path_buf(),
                also_replace_exe: None,
            });
        }
    }

    if let Some(dir) = editor_dir {
        if let Some(game_exe) = installer::find_config_exe(dir) {
            let also_replace_exe = current_exe
                .filter(|exe| exe.is_file() && !installer::is_same_path(exe, &game_exe))
                .map(Path::to_path_buf);
            return Some(UpdateTargets {
                primary_exe: game_exe,
                also_replace_exe,
            });
        }
    }

    current_exe.map(|exe| UpdateTargets {
        primary_exe: exe.to_path_buf(),
        also_replace_exe: None,
    })
}

#[derive(Clone, Debug)]
pub struct RestartPayload {
    pub exe_path: PathBuf,
    pub cleanup_exe: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct UpdateSnapshot {
    pub checking: bool,
    pub last_check_manual: bool,
    pub check_done: bool,
    pub check_error: Option<String>,
    pub feed: Option<Feed>,
    pub available: Option<FeedEntry>,
    pub downloading: bool,
    pub download_version: Option<String>,
    pub downloaded: u64,
    pub total: u64,
    pub speed_bps: f64,
    pub download_error: Option<String>,
    pub ready_to_restart: Option<RestartPayload>,
    pub pending_switch_channel: Option<ReleaseChannel>,
}

impl UpdateSnapshot {
    pub fn progress_fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.downloaded as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }
}

pub struct UpdateManager {
    state: Arc<Mutex<UpdateSnapshot>>,
    cancel: Arc<AtomicBool>,
}

impl Default for UpdateManager {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdateManager {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(UpdateSnapshot::default())),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn snapshot(&self) -> UpdateSnapshot {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn take_ready_to_restart(&self) -> Option<RestartPayload> {
        self.state
            .lock()
            .ok()
            .and_then(|mut s| s.ready_to_restart.take())
    }

    pub fn take_pending_switch_entry(&self) -> Option<FeedEntry> {
        let mut guard = self.state.lock().ok()?;
        if guard.checking || guard.downloading {
            return None;
        }
        let target = guard.pending_switch_channel?;
        if let Some(entry) = guard
            .feed
            .as_ref()
            .and_then(|feed| entry_for_channel(feed, target))
            .cloned()
        {
            guard.pending_switch_channel = None;
            return Some(entry);
        }
        if guard.feed.is_some() {
            guard.pending_switch_channel = None;
            return None;
        }
        if guard.check_error.is_some() {
            guard.pending_switch_channel = None;
        }
        None
    }

    pub fn request_channel_switch(
        &self,
        target: ReleaseChannel,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Option<FeedEntry> {
        let existing = {
            let mut guard = self.state.lock().ok()?;
            if guard.downloading {
                return None;
            }
            if let Some(feed) = &guard.feed {
                if let Some(entry) = entry_for_channel(feed, target).cloned() {
                    guard.pending_switch_channel = None;
                    Some(entry)
                } else {
                    guard.pending_switch_channel = None;
                    guard.check_error = Some(format!("更新源中暂无 {} 版本", target.label()));
                    guard.last_check_manual = true;
                    return None;
                }
            } else {
                guard.pending_switch_channel = Some(target);
                None
            }
        };
        if existing.is_some() {
            return existing;
        }
        self.start_check(true, repaint);
        None
    }

    pub fn start_check(&self, manual: bool, repaint: Arc<dyn Fn() + Send + Sync>) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.checking || guard.downloading {
                return;
            }
            guard.checking = true;
            guard.last_check_manual = manual;
            guard.check_error = None;
            if manual {
                guard.download_error = None;
            }
        }
        repaint();

        let state = self.state.clone();
        let cancel = self.cancel.clone();
        cancel.store(false, Ordering::SeqCst);

        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                fetch_feed(&feed_url(), &cancel)
            }));

            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.checking = false;
            guard.check_done = true;
            match result {
                Ok(Ok(feed)) => {
                    let available =
                        evaluate_feed(&feed, current_channel(), VERSION, build_timestamp());
                    guard.available = available;
                    guard.feed = Some(feed);
                    guard.check_error = None;
                }
                Ok(Err(err)) => {
                    if !http::is_cancelled_error(&err) && guard.last_check_manual {
                        guard.check_error = Some(err);
                    }
                }
                Err(_) => {
                    if guard.last_check_manual {
                        guard.check_error = Some("检查更新时发生内部错误".to_owned());
                    }
                }
            }
            drop(guard);
            repaint();
        });
    }

    pub fn start_download(
        &self,
        entry: FeedEntry,
        editor_dir: Option<PathBuf>,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) {
        let Some(targets) =
            resolve_update_targets(std::env::current_exe().ok().as_deref(), editor_dir.as_deref())
        else {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.download_error = Some("无法获取当前程序路径".to_owned());
            return;
        };

        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.downloading {
                return;
            }
            guard.downloading = true;
            guard.download_version = Some(entry.version.clone());
            guard.downloaded = 0;
            guard.total = entry.size;
            guard.speed_bps = 0.0;
            guard.download_error = None;
            guard.ready_to_restart = None;
            guard.pending_switch_channel = None;
        }
        self.cancel.store(false, Ordering::SeqCst);
        repaint();

        let state = self.state.clone();
        let cancel = self.cancel.clone();

        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                download_and_replace(&targets, &entry, &state, &cancel, &repaint)
            }));

            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            guard.downloading = false;
            match result {
                Ok(Ok(cleanup_exe)) => {
                    guard.ready_to_restart = Some(RestartPayload {
                        exe_path: targets.primary_exe,
                        cleanup_exe,
                    });
                    guard.download_error = None;
                }
                Ok(Err(err)) => {
                    if !http::is_cancelled_error(&err) {
                        guard.download_error = Some(err);
                    }
                }
                Err(_) => {
                    guard.download_error = Some("下载更新时发生内部错误".to_owned());
                }
            }
            drop(guard);
            repaint();
        });
    }

    pub fn cancel_download(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub fn clean_leftovers() {
    self_replace_safe::clean_leftovers();
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    for name in [STAGING_NAME, TEMP_NAME] {
        let _ = fs::remove_file(exe.with_file_name(name));
    }
}

/// 清理另一份被同步替换的可执行文件留下的临时文件（与 self-replace-safe 命名保持一致）。
pub fn clean_leftovers_for(exe: &Path) {
    let targets = leftover_paths_for(exe);
    if targets.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..CLEANUP_ATTEMPTS {
            if !remove_files_once(&targets) {
                return;
            }
            std::thread::sleep(CLEANUP_INTERVAL);
        }
    });
}

fn leftover_paths_for(exe: &Path) -> Vec<PathBuf> {
    let resolved = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let mut targets = Vec::with_capacity(4);
    if let Some(stem) = resolved.file_stem().and_then(|value| value.to_str()) {
        let ext = if cfg!(windows) { ".exe" } else { "" };
        targets.push(resolved.with_file_name(format!(".{stem}.old{ext}")));
        targets.push(resolved.with_file_name(format!(".{stem}.new{ext}")));
    }
    targets.push(resolved.with_file_name(STAGING_NAME));
    targets.push(resolved.with_file_name(TEMP_NAME));
    targets
}

/// 返回是否仍有文件暂时无法删除（例如旧进程尚未完全退出）。
fn remove_files_once(targets: &[PathBuf]) -> bool {
    let mut pending = false;
    for target in targets {
        match fs::remove_file(target) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => pending = true,
        }
    }
    pending
}

pub fn relaunch(exe: &Path, args: &[OsString]) -> Result<(), String> {
    std::process::Command::new(exe)
        .args(args)
        .spawn()
        .map_err(|err| format!("启动新版本失败：{err}"))?;
    Ok(())
}

pub fn entry_for_channel(feed: &Feed, channel: ReleaseChannel) -> Option<&FeedEntry> {
    match channel {
        ReleaseChannel::Release => feed.release.as_ref(),
        ReleaseChannel::Ci => feed.ci.as_ref(),
        ReleaseChannel::Dev => None,
    }
}

pub fn evaluate_feed(
    feed: &Feed,
    channel: ReleaseChannel,
    local_version: &str,
    local_built_at: u64,
) -> Option<FeedEntry> {
    let entry = entry_for_channel(feed, channel)?;
    if !is_valid_sha256(&entry.sha256) {
        return None;
    }
    if is_remote_newer(
        channel,
        local_version,
        local_built_at,
        &entry.version,
        entry.published_at,
    ) {
        Some(entry.clone())
    } else {
        None
    }
}

fn fetch_feed(base_url: &str, cancel: &AtomicBool) -> Result<Feed, String> {
    let sep = if base_url.contains('?') { '&' } else { '?' };
    let url = format!("{base_url}{sep}t={}", now_epoch());
    let body = http::get_text(&url, cancel)?;
    serde_json::from_str::<Feed>(&body).map_err(|err| format!("解析更新清单失败：{err}"))
}

fn download_and_replace(
    targets: &UpdateTargets,
    entry: &FeedEntry,
    state: &Arc<Mutex<UpdateSnapshot>>,
    cancel: &Arc<AtomicBool>,
    repaint: &Arc<dyn Fn() + Send + Sync>,
) -> Result<Option<PathBuf>, String> {
    let expected_sha = entry.sha256.trim().to_ascii_lowercase();
    if !is_valid_sha256(&expected_sha) {
        return Err("更新清单中的 SHA256 无效".to_owned());
    }

    let temp_path = targets.primary_exe.with_file_name(TEMP_NAME);
    let staging_path = targets.primary_exe.with_file_name(STAGING_NAME);
    let _ = fs::remove_file(&temp_path);
    let mut cleanup = Cleanup(temp_path.clone());

    let start = Instant::now();
    let mut last_report = Instant::now();
    let result = http::download_to_file(&entry.url, &temp_path, cancel, |done, total_opt| {
        if last_report.elapsed() >= PROGRESS_INTERVAL {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            let speed = done as f64 / elapsed;
            if let Ok(mut guard) = state.lock() {
                guard.downloaded = done;
                if let Some(t) = total_opt {
                    if guard.total == 0 {
                        guard.total = t;
                    }
                }
                guard.speed_bps = speed;
            }
            repaint();
            last_report = Instant::now();
        }
    })?;

    if cancel.load(Ordering::SeqCst) {
        return Err(http::CANCELLED_ERROR.to_owned());
    }
    if entry.size > 0 && result.bytes_written != entry.size {
        return Err(format!(
            "更新包大小不一致（期望 {} 字节，实际 {} 字节）",
            entry.size, result.bytes_written
        ));
    }
    if !result.sha256.eq_ignore_ascii_case(&expected_sha) {
        return Err("更新包 SHA256 校验失败，已丢弃".to_owned());
    }

    fs::rename(&temp_path, &staging_path).map_err(|err| format!("保存更新包失败：{err}"))?;
    cleanup.0 = staging_path.clone();

    if cancel.load(Ordering::SeqCst) {
        return Err(http::CANCELLED_ERROR.to_owned());
    }

    self_replace_safe::replace_exe(&targets.primary_exe, &staging_path)
        .map_err(|err| format!("替换配置器失败：{err}"))?;

    // 在删除暂存包前尽力同步替换原启动处的副本；失败不阻塞主目标更新与重启
    let cleanup_exe = targets.also_replace_exe.as_ref().and_then(|extra_exe| {
        self_replace_safe::replace_exe(extra_exe, &staging_path)
            .ok()
            .map(|()| extra_exe.clone())
    });

    Ok(cleanup_exe)
}

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn is_valid_sha256(sha: &str) -> bool {
    let trimmed = sha.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

fn feed_url() -> String {
    match std::env::var("APPLECHU_UPDATE_FEED") {
        Ok(val) if !val.trim().is_empty() => val.trim().to_owned(),
        _ => DEFAULT_FEED_URL.to_owned(),
    }
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(windows))]
    use sha2::{Digest, Sha256};

    const VALID_SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn entry(version: &str, published_at: u64) -> FeedEntry {
        FeedEntry {
            version: version.to_owned(),
            sha256: VALID_SHA.to_owned(),
            size: 100,
            url: "https://example.com/app.exe".to_owned(),
            published_at,
        }
    }

    #[test]
    fn parses_feed_json_and_evaluates_per_channel() {
        let raw = r#"{
            "release": {
                "version": "v2.3.0",
                "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "size": 42,
                "url": "https://example.com/release.exe",
                "publishedAt": 200
            },
            "ci": {
                "version": "v2.2.0-8-gabcdef1",
                "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "url": "https://example.com/ci.exe",
                "publishedAt": 150
            }
        }"#;
        let feed: Feed = serde_json::from_str(raw).unwrap();
        assert_eq!(feed.release.as_ref().unwrap().size, 42);
        assert_eq!(feed.ci.as_ref().unwrap().size, 0);

        // 正式版能发现 v2.3.0
        assert_eq!(
            evaluate_feed(&feed, ReleaseChannel::Release, "v2.2.0", 100)
                .unwrap()
                .version,
            "v2.3.0"
        );
        // CI 版不会被新的正式版 v2.3.0 提示，仅看 ci 节点
        let ci_feed = Feed {
            release: Some(entry("v2.3.0", 300)),
            ci: Some(entry("v2.2.0-5-g1111111", 100)),
        };
        assert!(evaluate_feed(&ci_feed, ReleaseChannel::Ci, "v2.2.0-6-g2222222", 120).is_none());
        // Dev 渠道不自动提示
        assert!(evaluate_feed(&feed, ReleaseChannel::Dev, "v1.0.0", 0).is_none());
    }

    #[test]
    fn resolves_update_targets_for_installer_and_installed_game_dir() {
        let root = std::env::temp_dir().join(format!(
            "applechu-updater-targets-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let download_dir = root.join("downloads");
        let game_dir = root.join("game");
        let empty_dir = root.join("empty");
        fs::create_dir_all(&download_dir).unwrap();
        fs::create_dir_all(&game_dir).unwrap();
        fs::create_dir_all(&empty_dir).unwrap();

        let download_exe = download_dir.join(installer::CONFIG_EXE_NAME);
        let game_exe = game_dir.join(installer::CONFIG_EXE_NAME);
        let renamed_game_exe = game_dir.join("CustomName.exe");
        fs::write(&download_exe, b"DOWNLOAD").unwrap();
        fs::write(&game_exe, b"GAME").unwrap();
        fs::write(&renamed_game_exe, b"RENAMED").unwrap();

        // 1. 安装器模式只替换当前 exe
        assert_eq!(
            resolve_update_targets(Some(&download_exe), None),
            Some(UpdateTargets {
                primary_exe: download_exe.clone(),
                also_replace_exe: None,
            })
        );

        // 2. 已在游戏目录内运行（即使重命名）只替换当前 exe
        assert_eq!(
            resolve_update_targets(Some(&renamed_game_exe), Some(&game_dir)),
            Some(UpdateTargets {
                primary_exe: renamed_game_exe,
                also_replace_exe: None,
            })
        );

        // 3. 从外部目录运行且游戏目录存在 AppleChuConfig.exe -> 双目标替换
        assert_eq!(
            resolve_update_targets(Some(&download_exe), Some(&game_dir)),
            Some(UpdateTargets {
                primary_exe: game_exe.clone(),
                also_replace_exe: Some(download_exe.clone()),
            })
        );

        // 4. 外部原 exe 已被移动不存在（如从外层移动到 bin/）-> 仅替换游戏目录 exe
        let moved_away = root.join("outer").join(installer::CONFIG_EXE_NAME);
        assert_eq!(
            resolve_update_targets(Some(&moved_away), Some(&game_dir)),
            Some(UpdateTargets {
                primary_exe: game_exe,
                also_replace_exe: None,
            })
        );

        // 5. 编辑器打开无 AppleChuConfig.exe 的目录 -> 回退只替换当前 exe
        assert_eq!(
            resolve_update_targets(Some(&download_exe), Some(&empty_dir)),
            Some(UpdateTargets {
                primary_exe: download_exe,
                also_replace_exe: None,
            })
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn leftover_paths_and_remove_files_once_clean_expected_files() {
        let dir = std::env::temp_dir().join(format!(
            "applechu-updater-cleanup-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("AppleChuConfig.exe");
        fs::write(&exe, b"EXE").unwrap();

        let targets = leftover_paths_for(&exe);
        assert_eq!(targets.len(), 4);
        for target in &targets {
            fs::write(target, b"TMP").unwrap();
        }
        assert!(!remove_files_once(&targets));
        for target in &targets {
            assert!(!target.exists(), "应已删除 {}", target.display());
        }
        assert!(exe.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(not(windows))]
    #[test]
    fn download_and_replace_validates_size_sha_and_cancel() {
        let dir =
            std::env::temp_dir().join(format!("applechu-updater-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("new.exe");
        let exe = dir.join("AppleChuConfig.exe");
        let targets = UpdateTargets {
            primary_exe: exe.clone(),
            also_replace_exe: None,
        };
        let payload = b"HELLO-NEW-BINARY";
        fs::write(&src, payload).unwrap();
        fs::write(&exe, b"OLD-BINARY").unwrap();

        let mut hasher = Sha256::new();
        hasher.update(payload);
        let good_sha = http::hex_lower(&hasher.finalize());

        let state = Arc::new(Mutex::new(UpdateSnapshot::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});

        // 1. 大小不符
        let bad_size = FeedEntry {
            version: "v2.3.0".to_owned(),
            sha256: good_sha.clone(),
            size: 999,
            url: format!("file://{}", src.display()),
            published_at: 1,
        };
        assert!(
            download_and_replace(&targets, &bad_size, &state, &cancel, &repaint)
                .unwrap_err()
                .contains("大小不一致")
        );
        assert_eq!(fs::read(&exe).unwrap(), b"OLD-BINARY");

        // 2. SHA 不符
        let bad_sha = FeedEntry {
            version: "v2.3.0".to_owned(),
            sha256: VALID_SHA.to_owned(),
            size: payload.len() as u64,
            url: format!("file://{}", src.display()),
            published_at: 1,
        };
        assert!(
            download_and_replace(&targets, &bad_sha, &state, &cancel, &repaint)
                .unwrap_err()
                .contains("SHA256 校验失败")
        );
        assert_eq!(fs::read(&exe).unwrap(), b"OLD-BINARY");

        // 3. 取消下载
        cancel.store(true, Ordering::SeqCst);
        let good_entry = FeedEntry {
            version: "v2.3.0".to_owned(),
            sha256: good_sha,
            size: payload.len() as u64,
            url: format!("file://{}", src.display()),
            published_at: 1,
        };
        assert!(http::is_cancelled_error(
            &download_and_replace(&targets, &good_entry, &state, &cancel, &repaint).unwrap_err()
        ));
        assert_eq!(fs::read(&exe).unwrap(), b"OLD-BINARY");

        // 4. 正常下载校验并替换
        cancel.store(false, Ordering::SeqCst);
        assert_eq!(
            download_and_replace(&targets, &good_entry, &state, &cancel, &repaint).unwrap(),
            None
        );
        assert_eq!(fs::read(&exe).unwrap(), payload);
        assert!(!dir.join(TEMP_NAME).exists());
        assert!(!dir.join(STAGING_NAME).exists());

        // 5. 双目标替换：主目标与原启动副本同时更新并返回 cleanup_exe
        let extra_dir = dir.join("extra");
        fs::create_dir_all(&extra_dir).unwrap();
        let extra_exe = extra_dir.join("AppleChuConfig.exe");
        fs::write(&exe, b"OLD-PRIMARY").unwrap();
        fs::write(&extra_exe, b"OLD-EXTRA").unwrap();
        let dual_targets = UpdateTargets {
            primary_exe: exe.clone(),
            also_replace_exe: Some(extra_exe.clone()),
        };
        assert_eq!(
            download_and_replace(&dual_targets, &good_entry, &state, &cancel, &repaint).unwrap(),
            Some(extra_exe.clone())
        );
        assert_eq!(fs::read(&exe).unwrap(), payload);
        assert_eq!(fs::read(&extra_exe).unwrap(), payload);

        // 6. 副本替换失败时不影响主目标替换并返回 None
        fs::write(&exe, b"OLD-PRIMARY-2").unwrap();
        let missing_extra = dir.join("missing").join("AppleChuConfig.exe");
        let partial_targets = UpdateTargets {
            primary_exe: exe.clone(),
            also_replace_exe: Some(missing_extra),
        };
        assert_eq!(
            download_and_replace(&partial_targets, &good_entry, &state, &cancel, &repaint).unwrap(),
            None
        );
        assert_eq!(fs::read(&exe).unwrap(), payload);

        let _ = fs::remove_dir_all(&dir);
    }
}
