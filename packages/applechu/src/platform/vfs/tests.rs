use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{
    is_protected_option_pack, is_valid_pack_name, option_root_virtual_matches,
    register_virtual_option_pack, resolve_path, select_option_path, wildcard_match, VfsConfig,
    CONFIG,
};

#[test]
fn configured_option_directory_wins_when_non_empty() {
    let root = temporary_directory("configured");
    let configured = root.join("custom-option");
    let fallback = root.join("option");
    fs::create_dir_all(&configured).expect("必须能创建配置目录");
    fs::create_dir_all(&fallback).expect("必须能创建回退目录");
    fs::write(configured.join("present.dat"), b"configured").expect("必须能写入配置资源");
    fs::write(fallback.join("present.dat"), b"fallback").expect("必须能写入回退资源");

    assert_eq!(select_option_path(&root, &configured), configured);

    remove_test_tree(&root);
}

#[test]
fn empty_configured_directory_uses_candidates_in_order() {
    let root = temporary_directory("order");
    let parent = root.parent().expect("临时目录必须有父目录");
    let configured = root.join("custom-option");
    let candidates = [
        root.join("option"),
        parent.join("option"),
        root.join("options"),
        parent.join("options"),
    ];
    fs::create_dir_all(&configured).expect("必须能创建空配置目录");
    for candidate in &candidates {
        fs::create_dir_all(candidate).expect("必须能创建候选目录");
        fs::write(candidate.join("present.dat"), b"resource").expect("必须能写入候选资源");
    }

    assert_eq!(select_option_path(&root, &configured), candidates[0]);
    fs::remove_file(candidates[0].join("present.dat")).expect("必须能删除第一候选资源");
    assert_eq!(select_option_path(&root, &configured), candidates[1]);
    fs::remove_file(candidates[1].join("present.dat")).expect("必须能删除第二候选资源");
    assert_eq!(select_option_path(&root, &configured), candidates[2]);
    fs::remove_file(candidates[2].join("present.dat")).expect("必须能删除第三候选资源");
    assert_eq!(select_option_path(&root, &configured), candidates[3]);

    remove_test_tree(&root);
}

#[test]
fn missing_candidates_keep_configured_option_path() {
    let root = temporary_directory("fallback");
    let configured = root.join("custom-option");

    assert_eq!(select_option_path(&root, &configured), configured);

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
