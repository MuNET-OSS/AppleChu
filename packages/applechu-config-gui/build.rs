use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    // 仅独立桌面程序嵌入双代理 DLL 与图标资源；作为库引用时不向宿主注入多余产物或 .res。
    if std::env::var_os("CARGO_FEATURE_STANDALONE").is_none() {
        return;
    }

    generate_embedded_dlls();

    // Windows 使用 rc.exe，Linux 交叉编译由 embed-resource 自动使用 llvm-rc 嵌入图标资源。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // 强制 PE 加载器仅从 System32 解析默认依赖 DLL，防止命中游戏 bin 目录里的代理 DLL
    println!("cargo:rustc-link-arg=/DEPENDENTLOADFLAG:0x800");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // 资源编译失败时中止构建，避免静默产出没有图标的 exe。
    if let Err(error) = embed_resource::compile("app.rc", embed_resource::NONE).manifest_required()
    {
        eprintln!("编译 Windows 资源失败: {error}");
        std::process::exit(1);
    }
}

fn generate_embedded_dlls() {
    const WINHTTP_ENV: &str = "APPLECHU_EMBED_WINHTTP_DLL";
    const WINMM_ENV: &str = "APPLECHU_EMBED_WINMM_DLL";

    println!("cargo:rerun-if-env-changed={WINHTTP_ENV}");
    println!("cargo:rerun-if-env-changed={WINMM_ENV}");

    let winhttp = read_nonempty_env_path(WINHTTP_ENV);
    let winmm = read_nonempty_env_path(WINMM_ENV);

    let content = match (winhttp, winmm) {
        (Some(http_path), Some(mm_path)) => {
            ensure_file_exists(WINHTTP_ENV, &http_path);
            ensure_file_exists(WINMM_ENV, &mm_path);
            println!("cargo:rerun-if-changed={}", http_path.display());
            println!("cargo:rerun-if-changed={}", mm_path.display());
            format!(
                "pub const EMBEDDED_WINHTTP_DLL: Option<&[u8]> = Some(include_bytes!({:?}));\n\
                 pub const EMBEDDED_WINMM_DLL: Option<&[u8]> = Some(include_bytes!({:?}));\n",
                http_path, mm_path
            )
        }
        (None, None) => "pub const EMBEDDED_WINHTTP_DLL: Option<&[u8]> = None;\n\
                         pub const EMBEDDED_WINMM_DLL: Option<&[u8]> = None;\n"
            .to_owned(),
        _ => panic!("嵌入 DLL 需要同时设置 {WINHTTP_ENV} 与 {WINMM_ENV}，禁止只嵌入单个文件"),
    };

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR must be set"));
    fs::write(out_dir.join("embedded_dlls.rs"), content)
        .expect("写入 OUT_DIR/embedded_dlls.rs 失败");
}

fn read_nonempty_env_path(name: &str) -> Option<PathBuf> {
    let raw = std::env::var_os(name)?;
    if raw.is_empty() {
        return None;
    }
    Some(PathBuf::from(raw))
}

fn ensure_file_exists(env_name: &str, path: &Path) {
    if !path.is_file() {
        panic!(
            "环境变量 {env_name} 指向的 DLL 文件不存在: {}",
            path.display()
        );
    }
}
