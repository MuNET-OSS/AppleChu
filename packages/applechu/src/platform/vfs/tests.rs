use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    is_protected_option_pack, is_valid_pack_name, option_conflict_diagnostic,
    option_root_virtual_matches, register_virtual_option_pack, resolve_path, wildcard_match,
    VfsConfig, CONFIG,
};
use crate::config::Config;

fn make_config(bin_dir: &std::path::Path, extra_toml: &str) -> Config {
    let source =
        format!("ConfigVersion = 2\n[Server]\nKeychip = \"A69E-01A88888888\"\n{extra_toml}");
    Config::parse(bin_dir, &source).expect("测试配置必须可解析")
}

#[test]
fn option_conflict_diagnostic_checks_unspecified_and_vfs_flags() {
    let root = temporary_directory("conflict");
    let parent = root.parent().expect("临时目录必须有父目录");
    let opt_in_bin = root.join("option");
    let opt_in_parent = parent.join("option");
    fs::create_dir_all(&opt_in_bin).expect("必须能创建 bin/option");
    fs::create_dir_all(&opt_in_parent).expect("必须能创建 ../option");
    fs::write(opt_in_bin.join("a.dat"), b"1").expect("必须能写入测试文件");

    // 只有一个非空目录时不冲突
    let single = make_config(&root, "");
    assert!(option_conflict_diagnostic(&single).is_none());

    // 两个非空目录且未指定 Option -> 返回冲突错误诊断
    fs::write(opt_in_parent.join("b.dat"), b"2").expect("必须能写入测试文件");
    let conflict = option_conflict_diagnostic(&single).expect("双非空目录必须返回冲突诊断");
    assert_eq!(conflict.level, crate::config::DiagnosticLevel::Error);
    assert!(conflict.message.contains("检测到多个非空 Option 目录"));

    // 显式指定 Option -> 不冲突
    let explicit = make_config(&root, "[Advanced]\nOption = \"../option\"\n");
    assert!(option_conflict_diagnostic(&explicit).is_none());

    // 关闭 Vfs -> 不冲突
    let vfs_off = make_config(&root, "[Advanced]\nVfs = false\n");
    assert!(option_conflict_diagnostic(&vfs_off).is_none());

    remove_test_tree(&root);
}

fn temporary_directory(case: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("系统时间必须有效")
        .as_nanos();
    let parent = std::env::temp_dir().join(format!(
        "applechu-vfs-{case}-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&parent).expect("必须创建测试父目录");
    parent.join("bin")
}

fn remove_test_tree(root: &std::path::Path) {
    fs::remove_dir_all(root.parent().expect("测试目录必须有父目录")).expect("必须清理测试目录");
}

#[test]
fn wildcard_matching_covers_option_pack_patterns() {
    assert!(wildcard_match("a???", "a901"));
    assert!(!wildcard_match("a???", "a9012"));
    assert!(wildcard_match("*", "a901"));
    assert!(wildcard_match("*.*", "a901"));
    assert!(wildcard_match("a*", "a901"));
    assert!(!wildcard_match("b???", "a901"));
    assert!(is_valid_pack_name("A901"));
    assert!(!is_valid_pack_name(""));
    assert!(!is_valid_pack_name(".."));
    assert!(!is_valid_pack_name("A901\\sub"));
}

#[test]
fn virtual_option_pack_resolves_mount_and_real_option_paths() {
    let _ = CONFIG.set(VfsConfig {
        amfs: "D:\\Game\\amfs\\".to_owned(),
        option: "D:\\Game\\option\\".to_owned(),
        option_lower_no_slash: "d:\\game\\option".to_owned(),
        appdata: "D:\\Game\\appdata\\".to_owned(),
        nthome: "C:\\Users\\Test\\".to_owned(),
        allow_amfs_downloads: false,
    });

    let pack_dir = PathBuf::from("D:\\Game\\bin\\mods\\live2dmod\\models\\rei\\.pack");
    assert!(register_virtual_option_pack("A901", &pack_dir));

    assert_eq!(
        resolve_path("C:/mount/Option/A901/data.conf"),
        Some(pack_dir.join("data.conf"))
    );
    assert_eq!(
        resolve_path("C:\\Mount\\Option\\A901"),
        Some(pack_dir.clone())
    );
    assert_eq!(
        resolve_path("D:\\Game\\option\\A901\\chara\\chara500010\\Chara.xml"),
        Some(pack_dir.join("chara\\chara500010\\chara.xml"))
    );
    // 非虚拟包在真实 option 路径下不触发重定向，避免干扰原有磁盘包
    assert_eq!(resolve_path("D:\\Game\\option\\A001\\data.conf"), None);

    let wildcard = option_root_virtual_matches("C:/mount/Option/A???").expect("应匹配虚拟包");
    assert!(wildcard.0.iter().any(|name| name == "A901"));
    assert!(!wildcard.1);

    let exact = option_root_virtual_matches("D:\\Game\\option\\A901").expect("应精确匹配虚拟包");
    assert_eq!(exact, (vec!["A901".to_owned()], true));
    assert!(option_root_virtual_matches("C:/mount/Option/A901/chara/*").is_none());

    // A000 与 A001 必须始终被拒绝，避免覆盖核心资源包
    assert!(is_protected_option_pack("a000"));
    assert!(is_protected_option_pack("a001"));
    assert!(!is_protected_option_pack("a190"));
    assert!(!register_virtual_option_pack("A000", &pack_dir));
    assert!(!register_virtual_option_pack("a001", &pack_dir));
}
