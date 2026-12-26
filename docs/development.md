# 构建与测试

[返回项目首页](../README.md)　·　[源码导读](./architecture.md)　·　[玩家指南](./guide.md)

## 从源码构建

在 Windows 上安装 Rust stable MSVC、Visual Studio C++ 构建工具和 Windows SDK。在项目根目录运行以下命令。

```powershell
cargo run --locked
cargo build --release --locked
```

发布版位于 `target\release\osufun.exe`，图标资源已嵌入。项目使用 [GPUI Kit](https://docs.rs/gpui-kit/) 的原生窗口、输入、图标和滚动组件。[预览视图](../src/ui/viewer.rs) 调用 [画布](../src/playfield.rs) 绘制物件，[音频线程](../src/preview/audio.rs) 负责设备和解码。下载相关代码分为 [队列调度](../src/studio/downloads.rs)、[文件传输](../src/download.rs) 和 [配置保存](../src/studio/persistence.rs)。

构建包含官方计算器和曲库清理组件的版本还需安装 .NET 10 SDK 和 osu!lazer。默认从 `%LOCALAPPDATA%\osulazer\current` 引用官方程序集，构建时可用 `OSUFUN_LAZER_ROOT` 指定包含 `osu.Game.dll` 的目录。构建脚本编译 `tools/LazerPerformance` 和 `tools/LazerLibrary`，仅嵌入自有适配程序和运行时配置。缺少这些构建依赖时会生成使用 Rust 估算的版本，曲库清理需要单独的 .NET 组件。

## Linux x86_64

发布包的最低运行基线为 glibc 2.35 和 OpenSSL 3。已用 Ubuntu 22.04 和 Debian 12 验证图形窗口，Ubuntu 20.04 的默认库版本不满足要求。版本号指用户空间库，发行版和内核的版本号不能代替这些依赖。实际运行还需要支持 Vulkan 的驱动和 Wayland 或 X11 会话。

使用稳定版 Rust 和 Cargo。[GPUI Kit 安装文档](https://github.com/longbridge/gpui-kit/blob/main/website/docs/installation.md)列出了图形后端的依赖。在 Ubuntu 22.04 及以上版本可执行以下命令。

```bash
sudo apt-get update
sudo apt-get install -y build-essential clang cmake pkg-config libfontconfig-dev \
  libwayland-dev libxkbcommon-x11-dev libx11-xcb-dev libssl-dev libzstd-dev \
  libasound2-dev libasound2-plugins libvulkan1 libudev-dev libdbus-1-dev fonts-noto-cjk squashfs-tools
cargo run --locked
```

默认构建支持 Rust 估算。编译官方 PP、Mods 星级和曲库管理适配器时请安装 .NET 10 SDK。构建脚本可读取本机 Flatpak 的 `files/bin` 或 `~/Applications/osu.AppImage`。也可以在构建前设置 `OSUFUN_LAZER_APPIMAGE` 指定可信的 AppImage，或设置 `OSUFUN_LAZER_ROOT` 指定解包后含 `osu.Game.dll` 的绝对目录。检查构建日志中的可选组件提示，运行时仍需本机游戏组件。

使用 `bash tools/package-linux.sh` 生成 `.tar.gz`。装有 `dpkg-dev` 时还会生成 DEB，装有 [appimagetool](https://github.com/AppImage/appimagetool) 时会生成 AppImage。离线打包可用 `APPIMAGE_RUNTIME_FILE` 指定本地的 x86_64 runtime。输出目录为 Cargo 的 `release` 目录，生成的文件不会自动上传。打包时应选用目标发行版中最早的兼容构建环境。例如在 Ubuntu 26.04 上生成的可执行文件可能需要 glibc 2.43。

`cargo test --locked --features ui-tests` 在内存窗口运行。测试真实导入时，仅在独立 Linux 测试账号或隔离的 HOME 下使用空曲库，将测试用游戏放到 `~/Applications/osu.AppImage`，运行 `OSUFUN_TEST_LINUX_IMPORT=873811,1,3 cargo test --locked linux_import_round_trip -- --ignored --nocapture`。该测试会下载三套谱面、启动客户端并轮询测试曲库，需有图形会话。另设 `OSUFUN_TEST_FLATPAK=1` 可在安装了用户级 Flatpak 的独立账号中验证沙箱导入。

## GitHub Actions 发布

[Desktop packages](https://github.com/Asteria1028/osufun-rs/actions/workflows/release.yml) 统一生成 Windows 和 Linux 的 x86_64 发布包。手动运行工作流，或将打包脚本改动推送到 `main`，只会生成用于验证的 Actions 产物。

1. 确定新版本后更新 `Cargo.toml`、`Cargo.lock` 和同版本的玩家使用说明，核对玩家指南里的链接。可在 `docs/releases/vX.Y.Z.md` 编写本次发布说明，工作流会读取标签对应的版本。提交并等待桌面检查通过。
2. 在确认发布的提交上创建并推送与清单一致的 `vX.Y.Z` 标签。仅标签推送会触发 GitHub Release。手动运行和普通分支推送均不会发布。
3. Windows 生成使用相同静态链接程序的安装包和 ZIP，并测试安装、升级和卸载。Linux 在 Ubuntu 22.04 容器生成 AppImage、DEB 和 tar.gz，检查 glibc 依赖、窗口启动和四模式官方计算。两个任务都要求编入官方计算及曲库管理适配器。
4. 汇总任务只接受五个预期文件，生成 `SHA256SUMS`。发布任务会重新验算，使用现有标签创建 Release，并附上五个文件与校验清单。没有对应说明文件时会使用简短的平台说明。失败时检查作业日志，避免覆盖已发布的同名版本。

更新游戏参考版本时，同步核对 `tools/ci/fetch.py` 中官方 Release 的资产名和 SHA-256。游戏文件仅用于编译和测试，发布包不携带这些程序集。

## 本地打包

在 Windows x64 上使用 PowerShell 7 运行 `./tools/package.ps1` 可生成发布 ZIP。脚本会重新映射编译路径、汇总依赖许可信息，并校验压缩包中的每个文件。打包输出位于 `target/release`。

生成单文件安装包还需 [NSIS 3](https://nsis.sourceforge.io/Download)（已用 3.13 验证）。若编译器不在标准位置，可为以下命令加上 `-NsisPath` 并指定 `makensis.exe`。安装版使用独立的 x64 构建目录，保留原 ZIP。

```powershell
./tools/package.ps1 -Installer
./tools/installer/test.ps1
```

测试脚本使用临时文件夹、模拟快捷方式目录和独立注册表测试项，覆盖安装、升级、重装、冲突检测与卸载。

## 测试

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --features ui-tests
cargo test --locked live_search -- --ignored
cargo test --locked live_preview -- --ignored
```

运行最后一条时设置 `OSUFUN_TEST_AUDIO=1` 可用静音输出检查音频流是否正常推进。最后两条会连接 Sayobot 做分页、模式筛选、实际下载、四模式解析及音频定位测试。测试文件写入临时目录，不会启动游戏或向曲库导入谱面。

在安装了官方规则集的本机运行 `cargo test --locked local_official_rulesets -- --ignored --nocapture` 可验证四种模式。运行 `cargo test --locked live_profile -- --ignored --nocapture` 会查询本机玩家的公开资料并计算最新成绩，需要官网或缓存里有可用记录。

UI 测试使用 GPUI Kit 的内存窗口，覆盖两种尺寸的首次引导、设置导航、快捷键和清理确认。无需访问桌面。`cargo test --locked local_environment -- --ignored --nocapture` 检查已安装的运行环境并计算内置样例。`cargo test --locked local_cache_inventory -- --ignored --nocapture` 只读统计现有缓存。

普通单元测试会在临时目录验证本机成绩保存、刷新、去重、离线计算和错误版本拒绝。运行 `cargo test --locked local_recent_scores -- --ignored --nocapture` 可只读验证实际成绩和本机 PP。运行 `cargo test --locked local_score_modes -- --ignored --nocapture` 可检查四个模式与官网缓存的合并结果。

在安装了 lazer 的本机，可执行 `cargo test --locked local_library -- --ignored --nocapture` 验证实际目录和有效 SID 数量。将 `OSUFUN_TEST_CONFIG` 环境变量指向含 `client_id` 和 `client_secret` 的 API v2 JSON 文件后，执行 `cargo test --locked live_check -- --ignored --nocapture` 可进行只读查缺测试。可通过 `OSUFUN_TEST_SINCE` 设置测试起始日期。无需真实凭据即可用 `cargo test --locked batch::` 验证模拟授权、令牌续期、游标分页和时间范围。

### 音乐播放测试

普通测试使用临时 Realm 验证歌曲去重、待删除过滤、文件关联和只读访问。以下集成测试需按条件单独执行。

- `cargo test --locked local_music_library -- --ignored --nocapture` 只读扫描当前账号的默认 lazer 曲库，抽样检查解码、跳转、续播和背景。可用环境变量 `OSUFUN_TEST_MUSIC_SIDS` 指定逗号分隔的谱面集 ID，逐首复查这些谱面集的音轨。
- `cargo test --locked --features ui-tests automatic_skip` 在内存窗口模拟连续切歌失败、旧事件迟到、设备错误、用户暂停和手动重试。
- `cargo test --locked local_music_output -- --ignored --nocapture` 需要可用的音频输出设备和至少三首本机歌曲。用临时配置保存和读取播放模式、歌曲及进度，以零音量测试续播、暂停、定位、快速切歌和自然结束。
- `cargo test --locked --features ui-tests resumed_song` 在内存窗口验证恢复暂停状态、首次切歌、曲库和队列的定位动画以及系统减少动态效果设置。
- `cargo test --locked live_music_sample -- --ignored --nocapture` 从 osu! 获取一首公开曲目的试听片段，检查解码与跳转，不打开音频设备。
- `cargo test --locked live_lyrics -- --ignored --nocapture` 使用固定的公开示例曲目验证网易云音乐、酷狗和 [LRCLIB](https://lrclib.net/docs) 的搜索、同步歌词与手动选版，不读取玩家曲库。常规测试使用模拟响应和临时 LRC 文件。
- `cargo test --locked live_kugou_translations -- --ignored --nocapture` 统计三首公开示例曲目从酷狗匹配到的译文行数。酷狗优先请求 KRC，使用 [kugou_sdk 的歌词模块](https://docs.rs/kugou_sdk/0.2.9/kugou_sdk/lyric/) 读取行时间与译文，忽略音译。逐字歌词为空或格式异常时，再按同一歌词 ID 请求 LRC。

播放器的分栏布局和歌词交互参考了 [SPlayer](https://github.com/SPlayer-Dev/SPlayer) 和 [Apple Music-like Lyrics](https://github.com/Steve-xmh/applemusic-like-lyrics)，由 Rust 和 GPUI 原生实现。

### 图片内存测试

运行 `cargo test --locked --features ui-tests studio::images` 可验证可见图片优先保留、预览与成绩背景复用、过期解码结果丢弃、动态头像逐帧统计、手动释放和最小化回收。测试使用临时文件和合成图片。

### 曲库清理测试

`cargo test --locked --features ui-tests cleanup` 覆盖严格星级边界、保护选项、组合过滤、勾选与取消确认、扫描数据完整性和离开页面后的快照释放。运行 `cargo test --locked library_filter_metadata -- --ignored --nocapture` 可只读检查本机曲库中能统计文件大小的谱面集数量。

安装了兼容的 lazer 并完全退出游戏后，运行 `cargo test --locked isolated_lazer_cleanup -- --ignored --nocapture` 可在临时目录用本机数据库的副本验证整套标记、过期快照、文件大小变更和数据库占用拦截，以及逐字节撤销。该测试需要至少三套符合条件的谱面，不会提交到实际曲库。

## 数据源与断点测试

- `cargo test --locked --features ui-tests` 使用临时 SQLite 数据库和本地 HTTP 服务，覆盖断点重开、游标重复、限流重试、镜像故障、无效压缩包和设置交互。
- `cargo test --locked live_official_source -- --ignored --nocapture` 使用应用已配置的 OAuth 凭据，只读验证搜索、分页、详情、模式筛选、公开玩家的 BP、谱面通过记录、常玩难度以及关闭临时索引后续扫第二页。使用系统凭据时需要可用的桌面会话。
- `cargo test --locked live_connections -- --ignored --nocapture` 与设置页使用相同的连接测试，不附带 OAuth 凭据。
- `cargo test --locked local_discovery_media -- --ignored` 只读验证本机曲库的音频、预览和 Mods 星级，无需播放声音。
- `cargo test --locked large_queue_roundtrip -- --ignored --nocapture` 在临时目录分 400 页添加 20,000 个任务，报告入队、保存和重新加载的耗时。比较时使用同一平台与编译配置，测试不下载文件。

上架索引位于应用配置目录，由内嵌 SQLite 管理。按模式、起始日期和上架范围分别保存分页进度。每次提交同时保存谱面元数据、当前阶段和下一页游标。下载规格、目标路径、已安装状态在恢复时重新判断。扫描使用官网上架时间，Sayobot 列表的更新时间不参与日期筛选。

## 接口与资源

- osu! API v2 的[客户端凭据授权](https://osu.ppy.sh/docs/index.html#client-credentials-grant)和[谱面集搜索](https://osu.ppy.sh/docs/index.html#search-beatmapset)。[官网日期筛选](https://github.com/ppy/osu-web/blob/master/app/Libraries/Search/BeatmapsetSearch.php)不包含 Qualified，批量补图会单独遍历该状态。
- [Sayobot 列表](https://www.showdoc.cc/SoulDee?page_id=3969517351482508)、[详情 V2](https://www.showdoc.cc/SoulDee?page_id=3969427612758520) 和 [静态资源与下载](https://www.showdoc.cc/SoulDee?page_id=3969242108165986)
- [osu!lazer 桌面端的文件导入入口](https://github.com/ppy/osu/blob/master/osu.Desktop/Program.cs)
- [官方难度计算器](https://github.com/ppy/osu/blob/master/osu.Game/Rulesets/Difficulty/DifficultyCalculator.cs) 与 [标准模式表现分计算器](https://github.com/ppy/osu/blob/master/osu.Game.Rulesets.Osu/Difficulty/OsuPerformanceCalculator.cs)
- [rosu-map](https://docs.rs/rosu-map/) 解析谱面， [Rodio](https://docs.rs/rodio/0.21.1/rodio/) 播放音频
- 界面图标使用 GPUI Kit 内置的 Lucide 资源，授权声明见 [LICENSE-LUCIDE](../LICENSE-LUCIDE)。应用不内置谱面、歌曲或封面。
