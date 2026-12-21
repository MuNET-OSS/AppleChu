# AppleChu

集成 Mod 加载器的 CHUNITHM 启动代理与功能补丁。

<p align="center">
  <a href="#许可证"><img src="https://img.shields.io/badge/license-Apache--2.0-blue.svg" alt="License"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20x86-lightgrey.svg" alt="Platform">
  <img src="https://img.shields.io/badge/rust-nightly-orange.svg" alt="Rust">
</p>

## 目录

- [AppleChu](#applechu)
  - [目录](#目录)
  - [安装](#安装)
  - [配置](#配置)
  - [使用](#使用)
  - [功能](#功能)
  - [IO 仿真](#io-仿真)
  - [构建](#构建)
  - [许可证](#许可证)

## 安装

1. 将 `winhttp.dll` 放到 `chusanApp.exe` 旁边，将 `winmm.dll` 放到 `amdaemon.exe` 旁边（可选一并放入同包内的 `AppleChuConfig.exe`），通常都在 `bin/` 目录下
2. 启动 `chusanApp.exe` 和 `AM Daemon.exe` ，`AppleChu.toml` 会在游戏目录自动生成
3. 直接双击 `AppleChuConfig.exe` 图形化编辑配置，或手动编辑 `AppleChu.toml` 启用功能

其他兼容 ChuMod API 的 DLL 仍可放入 `mods/` 目录自动加载。（包括原本依靠注入进 `chusanApp.exe` 的 DLL 也可以自动加载）

> [!TIP]
> 预编译的 `AppleChu.zip` 可在 [Releases](https://github.com/MuNET-OSS/AppleChu/releases) 页面下载

## 配置

所有功能通过游戏目录下的 `AppleChu.toml`（`ConfigVersion = 2`）控制。常用配置分为 5 个顶层段：`[Server]`、`[Cabinet]`、`[Display]`、`[Gameplay]`、`[Unlocker]`，底层选项与覆盖项位于 `[Advanced]`（默认自动推导，可按需覆盖）。

首次启动会在游戏目录生成 `AppleChu.toml`。检测到旧版 v1 配置时，程序会自动将其备份为 `AppleChu.toml.v1.bak` 并差量迁移到 v2，保留默认与可自动推导的精简结构。

部分可选项删除或注释即可关闭；文本和热键字段（例如 `FreePlayText`、`CustomVersion`、`AutoplayKey`、`RestartSongKey`）也可设置为空字符串，`MaxTracks` 及计时器必须填写整数。

> [!NOTE]
> 发行包内置 `AppleChuConfig.exe` 图形化配置器（支持按键录制、串口与显示器枚举、DLL/卡号文件拖放，并自动校验与同目录 DLL 的版本一致性）。

## 使用

直接运行 `AM Daemon.exe` 和 `chusanApp.exe` 即可，AM Daemon的 Json 配置可以在 AppleChu.toml 里自动开启补全

## 功能

| 分类 | 功能 | 说明 |
| --- | --- | --- |
| 常用 | 跳过启动画面 | 跳过开机动画直接进入游戏 |
| 常用 | 免费游玩 | 强制 FREE PLAY，可自定义显示文本 |
| 常用 | 禁用选歌计时器 | 选歌界面不再倒计时 |
| 常用 | 跳过地图动画 | 跳过地图过场动画 |
| 游戏 | 解锁曲数上限 | 自定义单局最大游玩曲数 |
| 游戏 | 解锁游戏内容 | 社区贡献功能，内存改写 XML 解锁角色 / 乐曲 / 铭牌 / 语音 / 活动 / 小人 / 称号，不改动磁盘文件 |
| 游戏 | 自定义计时器 | 单独调整各场景计时器 |
| 游戏 | 自动游玩 | Autoplay，默认 `Home` 键切换，可配置键位 |
| 显示 | FPS 显示 | 屏幕内显示实时帧率 |
| 显示 | 绕过 1080P / 120Hz | 跳过分辨率与刷新率检测 |
| 显示 | DPI 感知 | 启用高 DPI 适配 |
| 音频 | 强制共享音频 | 使用共享模式输出 |
| 音频 | 强制双声道 | 强制 2ch 输出 |
| 网络 | 关闭加密 | 禁用网络加密 |
| 网络 | 关闭 TLS | 禁用 TLS |
| 兼容 | 绕过 AppUser | 跳过 AppUser 检测 |
| 兼容 | 修复自定义 ReleaseTag 映射 | 修复新版本 Achievement 系统对自定义 ReleaseTag ID闪退问题（内置） |
| 体验 | 退出确认 | 关闭游戏前弹出确认框 |
| 通用 | 自定义版本号 | 覆盖屏幕上显示的版本文本 |

## IO 仿真

AppleChu 内置与 segatools API 兼容的游戏侧 IO 仿真，在 `[Cabinet]` 中通过 `Controller` 和 `Aime` 指定模式，程序会自动推导 IO4、触摸条、LED15093 与 VFD 的启用状态，无需逐项开关。需要单独覆盖时，可在 `[Advanced]` 中显式设置。

| 配置项 | 取值 | 说明 |
| --- | --- | --- |
| `Controller` | `"keyboard"` / `"native"` / `"split"` / `"*.dll"` | 选择键盘仿真、原装串口、官拆或加载外部 `chuniio` DLL |
| `Aime` | `"com"` / `"com<N>"` / `"file"` / `"*.txt"` / `"*.dll"` | 选择真实串口读卡器（支持 COM 端口重定向）、本地卡号文件或加载外部 `aimeio` DLL |

> [!IMPORTANT]
> 键位配置支持可读按键名（如 `"F1"`、`"Home"`）以及十六进制 Windows 虚拟键码（如 `"0xE2"`）。

## 构建

需要 Rust nightly 工具链与 `i686-pc-windows-msvc` 和 `x86_64-pc-windows-msvc` 目标：

配置模板由 `applechu-config`（`applechu-config-gen`）在构建时直接生成，无需维护独立 schema 文件。构建同时输出常用配置 `AppleChu.example.toml` 和包含高级子项的 `AppleChu.full.toml`。

```powershell
rustup target add i686-pc-windows-msvc
rustup target add x86_64-pc-windows-msvc
./build.ps1
```

本地构建产物位于：

```text
target/winhttp.dll
target/winmm.dll
target/AppleChuConfig.exe
target/AppleChu.example.toml
target/AppleChu.full.toml
```

## 许可证

[Apache-2.0](LICENSE)
