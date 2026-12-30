# vcatch 2.0

**免费 Chrome 视频下载扩展 | Rust 全面重构 1.0，更轻、更快 | MV3 + Rust WASM + 纯 Rust 原生桥接**

vcatch 2.0 使用 **Rust 全面重构了 1.0 版本**，彻底移除 1.0 的 FreeVDH 臃肿脚本与 Python 打包依赖，体积更轻、启动和嗅探更快、下载更稳：

- **更轻**：移除 1.0 中数 MB 的 FreeVDH 混淆包（`service/main.js`、`injected/`、`download_worker/`），扩展本体精简至不足 1 MB；本地桥接宿主机 `vcatch-host.exe` 仅 **~2.08 MB**，无需 `host.bat` 与 Python 环境。
- **更快**：站点规则、URL 归一化、媒体嗅探与去重状态机全部由 Rust 编译为单文件 `service/sniffer.wasm`（~504 KB），零进程通信延迟；原生桥接改为常驻长连接，支持默认 **10 路（最高 20 路）并发下载**。
- **更稳**：每个下载任务绑定 Windows **Job Object**，取消下载或关闭 Chrome 时自动清理整棵 `yt-dlp` / `ffmpeg` 进程树，不留后台残留；智能命名、历史与设置均原子写入本地。
- **更好用**：新增**跨标签多卡持久留存**——播放新视频时，被打断或暂停的视频卡片会继续挂在侧栏，支持 WebRTC 实时预览、随时展开续播或一键跳回原标签页，直到你主动删卡、刷新/跳转或关闭原标签页。

项目网站：[https://vcatchv1.netlify.app](https://vcatchv1.netlify.app)

## 核心功能

| 功能 | 说明 |
|---|---|
| 网页视频嗅探与去重 | Rust WASM 规则引擎，精准适配 YouTube、B 站、抖音、小红书、DPlayer 等站点，自动过滤分片与噪声 |
| 跨标签多卡留存与播放控制 | 支持多视频打断/暂停挂起、进度/倍速/音量/循环/截图、画中画与侧栏 WebRTC 实时预览 |
| 纯 Rust 原生桥接与并发下载 | 长连接调度内置 `yt-dlp` / `FFmpeg`，默认 10 路（可调 1–20 路）并发与实时进度 |
| 智能命名与历史管理 | 支持域名/正则命名模板、子目录归类、失效文件自动清理与一键定位文件夹 |
| 开箱即用离线安装 | 单文件离线安装包内置独立 `yt-dlp` 与 `FFmpeg`，无需手动配置命令行或 Python |

## 功能截图

![vcatch 侧栏视频嗅探与下载界面](img/侧栏视频截图.png)

## 下载与安装

**[点击前往 GitHub Releases 下载 vcatch 2.0](../../releases/latest)**

1. 在 **Releases** 页面下载 `vcatch-v2.0.0-win-x64.zip` 并解压。
2. 打开 Chrome 扩展管理页面（`chrome://extensions`），开启右上角**开发者模式**，点击**“加载已解压的扩展程序”**，选择解压后的 `vcatch` 文件夹。
3. 双击文件夹中的 **“安装 vcatch yt-dlp 桥接组件.exe”**，按弹窗确认安装（自动识别 Chrome / Edge / Brave 扩展 ID 并注册 Native Messaging 宿主机）。
4. 点击浏览器工具栏的 vcatch 图标打开侧栏即可使用。

> 提示：如果不使用 `yt-dlp` 离线下载，也可以直接克隆本仓库加载未打包扩展体验嗅探与播放控制（仓库已包含编译好的 `service/sniffer.wasm`）。

## 目录结构

| 路径 | 说明 |
|---|---|
| `manifest.json` | Chrome MV3 扩展清单（v2.0.0，含 `wasm-unsafe-eval` CSP） |
| `service/` | MV3 后台服务（`background.js`、`sniffer.js`、`sniffer.wasm`、`native-bridge.js`、`playback-session.js`） |
| `content/` | 侧栏 UI、WebRTC 实时预览、画中画窗口、页面探测与播放控制 |
| `bitmaps/` | 扩展图标与占位缩略图 |
| `rust-core/` | 纯 Rust 原生宿主机与离线安装器源码及测试 |
| `rust-core/sniffer-wasm/` | Rust WASM 站点规则与媒体/留存状态机源码 |
| `yt-dlp-plugins/` | 自定义 yt-dlp 插件（`bilibili_cdn.py`、`mrds.py`） |
| `scripts/` | WASM 编译脚本（`build-wasm.ps1`）与 Mode B 离线打包脚本（`pack-offline.ps1`） |
| `tests/ext_thin.test.mjs` | 扩展 WASM 集成测试、清单与语法校验 |

## 开发与构建

```powershell
# 首次构建 WASM 需安装 wasm32 目标
rustup target add wasm32-unknown-unknown

# 编译并同步 service/sniffer.wasm
powershell -ExecutionPolicy Bypass -File .\scripts\build-wasm.ps1

# 运行 Rust 测试（宿主机 + WASM 规则引擎）
cargo test --manifest-path .\rust-core\Cargo.toml
cargo test --manifest-path .\rust-core\sniffer-wasm\Cargo.toml

# 运行扩展单元测试与语法校验
node --test .\tests\ext_thin.test.mjs

# 打包 Mode B 离线安装包（-BinDir 指向含独立 yt-dlp.exe / ffmpeg.exe / ffprobe.exe 的目录）
powershell -ExecutionPolicy Bypass -File .\scripts\pack-offline.ps1 -BinDir "<bin-dir>"
```

## 许可证与致谢

- [yt-dlp](https://github.com/yt-dlp/yt-dlp)（见 `YT-DLP-LICENSE.txt`）
- [FFmpeg](https://ffmpeg.org/) / [Gyan FFmpeg full build](https://www.gyan.dev/ffmpeg/builds/)（见 `FFMPEG-LICENSE.txt`）
- 早期 1.0 版本曾参考 [CatCatch（猫抓）](https://github.com/xifangczy/cat-catch) 与 [FreeVDH](https://github.com/Atamol/FreeVDH) 的思路，2.0 已使用 Rust 与原生 MV3 全面重写。
- 本项目主许可证见 `LICENSE`。请仅下载自己有权访问的媒体内容，并遵守适用法律与网站条款。
