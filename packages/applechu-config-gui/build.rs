fn main() {
    // 仅独立桌面程序嵌入图标资源；作为库引用时不向宿主链接器注入 .res，避免冲突。
    if std::env::var_os("CARGO_FEATURE_STANDALONE").is_none() {
        return;
    }
    // Windows 使用 rc.exe，Linux 交叉编译由 embed-resource 自动使用 llvm-rc 嵌入图标资源。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // 资源编译失败时中止构建，避免静默产出没有图标的 exe。
    if let Err(error) = embed_resource::compile("app.rc", embed_resource::NONE).manifest_required()
    {
        eprintln!("编译 Windows 资源失败: {error}");
        std::process::exit(1);
    }
}
