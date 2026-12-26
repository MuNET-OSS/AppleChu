# QA 记录

## Rust 构建目标

- 不要使用默认目标直接运行 `cargo test --workspace`：`applechu` 游戏 DLL 使用 `i686-pc-windows-msvc`，`applechu-amdaemon` 只支持 `x86_64-pc-windows-msvc`。
- 发布构建以 `build.ps1` 为准；它会分别构建 i686 `winhttp.dll` 和 x64 `winmm.dll`。
- 跨架构改动至少运行 `cargo check -p applechu --target x86_64-pc-windows-msvc` 和 `cargo check -p applechu-amdaemon --target x86_64-pc-windows-msvc`，避免默认 i686 构建遗漏 x64 条件代码。

## 构建产物检查

- Cargo build script 的 `OUT_DIR` 目录层级会随目标与 profile 改变；定位 profile 目录时应查找固定的 `build` 目录边界，不能依赖 `ancestors().nth(...)`。
- Windows PowerShell 不保证提供 `ConvertFrom-Toml`；配置 TOML 校验应优先使用项目自身的 Rust 解析测试。
- `applechu-config` 在 Linux 宿主上运行测试或 clippy 时必须显式传递 `--target x86_64-unknown-linux-gnu`（`.cargo/config.toml` 默认目标为 Windows MSVC）。

## Linux 交叉构建

- `xwin splat` 默认会移动 `unpack` 缓存，不能并行给多个架构复用同一个 cache；应加 `--copy`，并给每个架构使用独立的输出目录。
- MSVC 目标还需要显式设置 `CARGO_TARGET_<TRIPLE>_LINKER=lld-link`，只配 `RUSTFLAGS` 会报找不到 `link.exe`。
- build script 需要真实 PE 转发 DLL；构建 i686 时设置 `APPLECHU_WINHTTP_DEV_DLL`，构建 x86_64 时设置 `APPLECHU_WINMM_DEV_DLL`，可分别指向 Wine 对应架构的 DLL。
- `cargo xwin build` 默认只展开 `x86_64,aarch64`，构建 i686 需传 `--xwin-arch x86,x86_64`（若只展开 x86_64 会报 `lld-link: error: could not open 'dbghelp.lib'`）；`./build.ps1` 在 Linux 上已自动使用 `cargo xwin`、配置 `--xwin-arch x86,x86_64` 并自动探测转发 DLL。
- Windows 测试可先 `cargo test --no-run`，再用项目内独立的 `WINEPREFIX` 直接执行 test exe；完整 `applechu` 套件会在 Wine 的 D3D9/内存补丁测试里 abort，配置相关定向测试可以正常执行。

## 提交前检查

- 启用仓库钩子：`git config core.hooksPath .githooks`（`pre-commit` 在包含 Rust 或 rustfmt 配置变更时自动运行 `cargo fmt --all -- --check`）。
- 提交前应通过与 CI 一致的 `cargo fmt --all -- --check` 及对应包的 `clippy -- -D warnings` 检查。
