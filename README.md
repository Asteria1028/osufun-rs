# osu!fun

osu!fun 是一款面向 osu!lazer 玩家的第三方桌面工具。开打前试听、带 Mods 预览谱面，打完后复盘成绩、剪出高光。想听歌时，切到音乐模式就能播放本机曲库里的歌。

**[下载正式版](https://github.com/Asteria1028/osufun-rs/releases/latest)**　·　[v0.14.1 更新内容](https://github.com/Asteria1028/osufun-rs/blob/main/docs/releases/v0.14.1.md)　·　[玩家指南](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md)　·　[反馈问题](https://github.com/Asteria1028/osufun-rs/issues)

| 平台 | 下载格式 | 运行环境 |
| --- | --- | --- |
| Windows x64 | 推荐 EXE 安装包，免安装选 ZIP | 建议使用 Windows 10 或 11 |
| Linux x86_64 | 推荐 AppImage，另有 DEB 和 tar.gz | glibc 2.35+、OpenSSL 3 和 Vulkan（Wayland 或 X11） |

Linux 版已在 Ubuntu 22.04 和 Debian 12 上验证，支持将谱面自动导入 [AppImage 或 Flatpak 版 osu!lazer](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md#linux)。

![发现谱面页的已入库标记、下载状态和难度通过进度][discover-linux]

<sub>发现谱面 · 绿色「已入库」表示当前 osu!lazer 曲库已有这套谱面。</sub>

## 主要功能

本页展示 `main` 分支。v0.14.1 已支持从回放导出视频。独立的[录像制作](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md#录像制作)页面和[播放器动态背景](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md#歌曲试听与本机音乐)尚未发布。

- **找图与补图**　试听歌曲，带 Mods 对比星级。按模式和上架日期批量下载，跳过已有谱面，支持断点续扫和自动导入。
- **音乐播放器**　用本机曲库随机漫游、整理歌单。全屏看双语歌词和随节拍变化的流光、星轨或声波，也可以打开迷你播放器和桌面歌词。
- **个人数据**　用本机成绩离线估算 PP、FC 和 SS，查看最佳成绩，生成可匿名分享的成绩卡。
- **录像回放**　四种模式都能[慢放和对比两局][replay-wide]。标准模式还能逐物件检查落点和按键时机。
- **录像制作**　从本机标准模式录像或 `.osr` 选取高光，换皮肤、调整 HUD 和拖尾，预览后用 FFmpeg 导出 MP4。
- **练习与手速**　找出差一点 FC 的谱面，整理练习清单，用 KPS 和稳定度曲线观察掉速和乱拍。
- **曲库清理**　按整套难度、占用空间和游玩记录筛选，默认保护有成绩、在合集里或已收藏的谱面。

普通浏览、下载和本地播放无需登录。官方搜索、按日期补图、BP 100、通过进度和常玩歌单需要[配置 osu! API v2](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md#按上架日期补图)。使用游戏组件计算 PP、星级或回放分数，以及清理曲库，需要兼容的 osu!lazer 客户端和 .NET 10 运行时。缺少组件时仍可使用内置计算。

## 界面预览

| 录像制作 · 本机录像库 | 录像制作 · 实况预览 |
| :---: | :---: |
| ![按最近游玩、准确率、得分或星级查找本机录像][movie-library] | ![裁剪片段并预览实况 HUD、光标拖尾和落点图][replay-export] |
| **播放效果 · 流光** | **沉浸播放 · 星轨** |
| ![选择动态背景，调整强度、帧率、唱片频谱和星点][music-effects] | ![星轨背景下的唱片与逐行高亮歌词][lyrics] |
| **音乐探索 · 随机漫游** | **听歌统计 · 最近七天** |
| ![从本机曲库生成智能歌单，查看当前歌曲的谱面和成绩][music] | ![近期听歌时长和常听歌手排行][music-stats] |
| **最佳 BP · 满连增益** | **手速与稳定度** |
| ![最佳成绩的判定、PP 和满连后的加权增益估算][best] | ![双键交替测试的手速和稳定度曲线][tapping] |
| **成绩卡 · 单局详情** | **录像回放 · 逐物件复盘** |
| ![成绩卡模板、配色和匿名选项][scorecard] | ![检查某个物件的落点与按键时机][replay-review] |
| **谱面预览 · Hard Rock** | **批量下载 · 断点续扫** |
| ![本机谱面 quaver 开启 Hard Rock 后的星级变化][preview] | ![右侧显示已保存的查询页数和待续扫日期][downloads] |
| **网络与数据源** | **曲库清理** |
| ![选择数据源和代理，测试连接延迟][network] | ![筛选低星谱面并核对保护选项][cleanup] |

<sub>点击截图查看大图。部分截图由 GPUI 离屏渲染。录像制作和动态背景使用演示谱面，歌词为自写示例。听歌记录、成绩、回放和按键使用演示数据。</sub>

osu!fun 使用 Rust 和 GPUI Kit 开发。运行 `cargo run --locked` 可从源码启动。Windows 和 Linux 发行包由 [GitHub Actions](https://github.com/Asteria1028/osufun-rs/blob/main/.github/workflows/release.yml) 构建，默认使用官方 GPUI。

想试用 GPUI Fast，可运行 `cargo run --release --locked --no-default-features --features gpui-fast`。

[MITNC-1.1](LICENSE)　·　[第三方声明](NOTICE.md)

[discover-linux]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/discover-linux.png
[best]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/best.png
[scorecard]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/scorecard.png
[replay-review]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/replay-review.png
[replay-wide]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/replay-wide.png
[movie-library]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/movie-library.png
[replay-export]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/replay-export.png
[music]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/music.png
[music-effects]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/music-effects.png
[music-stats]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/music-stats.png
[preview]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/preview.png
[downloads]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/downloads.png
[network]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/network.png
[cleanup]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/cleanup.png
[tapping]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/tapping.png
[lyrics]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/lyrics.png
