# AGENTS.md — AppleChu

## 项目结构

AppleChu 是面向 CHUNITHM 的运行时 Mod（Rust nightly），workspace 包含以下包：

```text
packages/
├── applechu/            # 游戏进程代理 DLL（winhttp.dll，i686-pc-windows-msvc）
├── applechu-amdaemon/   # amdaemon 代理 DLL（winmm.dll，x86_64-pc-windows-msvc）
├── applechu-config/     # v2 配置模型、解析、渲染与迁移
├── applechu-config-gui/ # 图形配置工具（AppleChuConfig.exe）
└── chu-abi/             # 共享 ABI / 结构定义
```

## 逆向与实现规范

- **特征扫描统一使用 `crate::util::pattern`**：使用字符串模式（如 `"8B 0D ?? ?? ?? ??"`），禁止手写裸 `&[u8]` 与 `"xxx???xxx"` mask 数组
- **禁止硬编码版本相关地址与索引**：不要写死 RVA、状态机索引或易变结构体偏移，应从特征命中的指令操作数或目标函数内动态提取
- **多版本样本验证**：新增或改动特征码后，对可用的多版本 `chusanApp.exe` 或 `amdaemon.exe` 样本验证，确认各版本唯一命中且解析出的偏移/索引正确；禁止编造未实际验证过的版本号结论
- **Hook 共享与生命周期安全**：
  - 多个功能挂钩同一游戏函数时，必须抽象共享 Hook 分发层，避免重复挂钩冲突
  - 优先复用游戏内置状态流转与资源清理逻辑，避免粗暴跳过状态导致 UI 或背景残留

## 配置与 GUI 同步

- 新增或调整配置项时，必须同步更新并保持一致：
  1. `applechu-config`：`schema.rs`（字段与解析）、`render.rs`（配置模板与中文说明）、`tests/`（往返测试）
  2. `applechu-config-gui`：`model.rs`、`editor.rs`（控件、热键槽位与显式写入标记）
- `ExitConfirm` 和 `DeviceLostFix` 保持 `always_enabled`
- 高风险或默认不建议关闭的补丁归类到「不建议关闭」高级区域，并提供清晰的中文配置说明
- 配置及界面元数据在编译期从 `applechu-config` 与 `applechu-config-gui` 自动提取并嵌入 `winhttp.dll`，供下游工具（如 ChuChartManager）读取，无需另行手写清单

## 测试、CI 与提交流程

- **提交或推送前必须先通过测试与全套 CI 检查**（与 `.github/workflows/build.yml` 保持一致），未通过检查不得提交
- **Commit 拆分**：不同功能、重构或清理应拆分为独立 commit，确保每个 commit 均可独立编译并通过测试与 clippy
- **Commit 信息**：使用中文 Conventional Commits
- **Commit 签名**：优先使用 commit 签名，签名失败时可退回不签名
- **禁止改写已推送历史**：不要对已推送分支执行 `force push`
- 部署到游戏目录实测时，仅替换 `winhttp.dll`、`winmm.dll` 与 `AppleChu.toml`，尽量不要改动目录内其他游戏文件

## 构建与校验命令

> 注意：不要直接运行默认目标的 `cargo test --workspace`（`applechu` 为 i686，`applechu-amdaemon` 仅支持 x86_64）。跨平台与交叉编译细节另见 [AGENTS_QA.md](./AGENTS_QA.md)。

```powershell
# 1. 格式检查
cargo fmt --all -- --check

# 2. 单元测试
cargo test -p applechu-config --target x86_64-pc-windows-msvc
cargo test -p applechu-config-gui --no-default-features --lib --target x86_64-pc-windows-msvc
cargo test -p applechu --target i686-pc-windows-msvc -- --skip create_device_forces_windowed_without_d3d9ex

# 3. 编译与 Clippy 检查（对齐 CI）
cargo check -p applechu --tests --target i686-pc-windows-msvc
cargo check -p applechu-amdaemon --target x86_64-pc-windows-msvc
cargo check -p applechu-config-gui --target x86_64-pc-windows-msvc
cargo clippy -p applechu-config --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo clippy -p applechu --all-targets --target i686-pc-windows-msvc -- -D warnings
cargo clippy -p applechu-amdaemon --target x86_64-pc-windows-msvc -- -D warnings
cargo clippy -p applechu-config-gui --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo clippy -p applechu-config-gui --no-default-features --lib --target x86_64-pc-windows-msvc -- -D warnings

# 4. 跨架构检查（改动共享代码或代理层时补充）
cargo check -p applechu --target x86_64-pc-windows-msvc

# 5. 发布构建（产出 i686 winhttp.dll + x64 winmm.dll + AppleChuConfig.exe）
./build.ps1
```
