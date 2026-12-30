# osu!fun

osu!fun 是一款面向 osu!lazer 玩家的第三方桌面工具。开打前可以试听、带 Mods 预览谱面，打完后可以用本机成绩复盘 PP。想听歌时，右上角一键切换到音乐模式。

**[下载正式版](https://github.com/Asteria1028/osufun-rs/releases/latest)**　·　[v0.14.1 更新内容](https://github.com/Asteria1028/osufun-rs/blob/main/docs/releases/v0.14.1.md)　·　[玩家指南](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md)　·　[反馈问题](https://github.com/Asteria1028/osufun-rs/issues)

| 平台 | 下载格式 | 运行环境 |
| --- | --- | --- |
| Windows x64 | 推荐 EXE 安装包，免安装选 ZIP | 建议使用 Windows 10 或 11 |
| Linux x86_64 | 推荐 AppImage，另有 DEB 和 tar.gz | glibc 2.35+、OpenSSL 3 和 Vulkan（Wayland 或 X11） |

Linux 版已在 Ubuntu 22.04 和 Debian 12 上验证，支持将谱面自动导入 [AppImage 或 Flatpak 版 osu!lazer](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md#linux)。

![发现谱面页的已入库标记、下载状态和难度通过进度][discover-linux]

<sub>发现谱面 · 绿色「已入库」表示当前 osu!lazer 曲库已有这套谱面。</sub>

## 主要功能

- **找图**　默认优先使用 Sayobot，也可接入 osu! 官方搜索。查看通过进度，带 Mods 预览难度，调整 CS、AR 等参数并对比星级。
- **听歌**　从本机曲库随机漫游，整理歌单，查看听歌统计。用迷你播放器和透明桌面歌词伴听，或全屏看双语歌词与谱面视频。遇到想练的歌，可以直接跳到练习室。
- **补图**　按模式和起始日期边查边下，中断后可以续扫。自动跳过已有谱面，支持自动导入。
- **清理曲库**　找出所有难度都低于指定星级的谱面集，按占用空间、游玩记录等条件筛选。默认保留有成绩、在合集里或已收藏的谱面。
- **练习室**　在本机历史里找差一点 FC 的谱面，按配置推荐练习曲，整理清单，查看游玩热力图。
- **个人数据**　用本机成绩离线计算 PP、FC 和 SS，按目标反推单曲所需 PP。用六种模板制作成绩卡，支持匿名分享。
- **回放**　从本机成绩或 `.osr` 打开录像。四种模式都能用[大画面][replay-wide]慢放、收藏片段和对比两局。标准模式还支持[逐物件复盘][replay-review]和 MP4 导出（需要 FFmpeg）。
- **测手速**　对照 KPS 和稳定度曲线，看看从哪一秒开始掉速或乱拍。

普通浏览、下载和本地播放无需登录。官方搜索、按日期补图、BP 100、通过进度和常玩歌单需要[配置 osu! API v2](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md#按上架日期补图)。使用游戏组件计算 PP、星级或回放分数，以及清理曲库，需要兼容的 osu!lazer 客户端和 .NET 10 运行时。缺少组件时仍可使用内置计算。

## 界面预览

| 音乐探索 · 随机漫游 | 沉浸播放 · 双语歌词 |
| :---: | :---: |
| ![从本机曲库生成智能歌单，查看当前歌曲的谱面和成绩][music] | ![沉浸模式高亮当前歌词、译文和行内进度][lyrics] |
| **播放队列 · 音效与定时** | **听歌统计 · 最近七天** |
| ![可拖动的播放队列、五段均衡器和定时暂停选项][music-effects] | ![近期听歌时长和常听歌手排行][music-stats] |
| **最佳 BP · 满连增益** | **手速与稳定度** |
| ![最佳成绩的判定、PP 和满连后的加权增益估算][best] | ![双键交替测试的手速和稳定度曲线][tapping] |
| **成绩卡 · 单局详情** | **录像导出 · 自选片段** |
| ![成绩卡模板、配色和匿名选项][scorecard] | ![拖动时间轴的起止点选择视频范围][replay-export] |
| **谱面预览 · Hard Rock** | **批量下载 · 断点续扫** |
| ![本机谱面 quaver 开启 Hard Rock 后的星级变化][preview] | ![右侧显示已保存的查询页数和待续扫日期][downloads] |
| **网络与数据源** | **曲库清理** |
| ![选择数据源和代理，测试连接延迟][network] | ![筛选低星谱面并核对保护选项][cleanup] |

<sub>点击截图查看大图。音乐界面由 GPUI 离屏渲染，曲目和封面来自本机曲库，歌词为自写示例。听歌记录、成绩、回放和按键使用演示数据。</sub>

osu!fun 使用 Rust 和 GPUI Kit 开发。运行 `cargo run --locked` 可从源码启动。Windows 和 Linux 发行包由 [GitHub Actions](https://github.com/Asteria1028/osufun-rs/blob/main/.github/workflows/release.yml) 构建，默认使用官方 GPUI。

想试用 GPUI Fast，可运行 `cargo run --release --locked --no-default-features --features gpui-fast`。

[MITNC-1.1](LICENSE)　·　[第三方声明](NOTICE.md)

[discover-linux]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/discover-linux.png
[best]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/best.png
[scorecard]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/scorecard.png
[replay-review]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/replay-review.png
[replay-wide]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/replay-wide.png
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
