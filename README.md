# osu!fun

osu!fun 是一款面向 osu!lazer 玩家的第三方桌面工具。开打前可以带 Mods 预览谱面，打完后可以用本机成绩分析 PP，离线游玩也能复盘。

**[下载正式版](https://github.com/Asteria1028/osufun-rs/releases/latest)**　·　[双平台测试包](https://github.com/Asteria1028/osufun-rs/actions/workflows/release.yml)　·　[玩家指南](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md)　·　[反馈问题](https://github.com/Asteria1028/osufun-rs/issues)

| 平台 | 下载格式 | 运行环境 |
| --- | --- | --- |
| Windows x64 | 推荐 EXE 安装包，免安装选 ZIP | 建议使用 Windows 10 或 11 |
| Linux x86_64 | 推荐 AppImage，另有 DEB 和 tar.gz | glibc 2.35+、OpenSSL 3 和 Vulkan（Wayland 或 X11） |

v0.9.1 仅提供 Windows 版。试用 Linux 版请登录 GitHub，从「双平台测试包」进入最近一次成功的构建，在 **Artifacts** 下下载 `linux`。

Linux 版已在 Ubuntu 22.04 和 Debian 12 上验证，支持将谱面自动导入 [AppImage 或 Flatpak 版 osu!lazer](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md#linux)。

![Linux 版发现谱面，浏览热门曲目和 quaver 的各个难度][discover-linux]

<sub>「发现谱面」在 Linux 下的实际界面 · [查看 Windows 版截图][discover]</sub>

## 主要功能

- **找图**　按曲名、歌手或谱师搜索。四种模式都能带 Mods 预览，对比开启前后的星级。
- **补图**　按模式和起始日期批量下载，自动跳过曲库里已有的谱面。单张和批量下载都支持自动导入。
- **清理曲库**　找出所有难度都低于指定星级的谱面集，按占用空间、游玩记录等条件筛选。默认保留有成绩、在合集里或已收藏的谱面。
- **复盘**　每局结束后自动刷新，离线成绩也能查看本局 PP、FC 预估和 SS 理论值。
- **测手速**　对照 KPS 和稳定度曲线，看看从哪一秒开始掉速或乱拍。

官方 PP 计算和曲库清理需要兼容的 osu!lazer 客户端和 .NET 10 运行时。

## 界面预览

| 曲库清理 · 整套星级筛选 | 更多筛选 · 按占用大小排序 |
| :---: | :---: |
| ![筛选整套低于 3 星的谱面并核对保护选项][cleanup] | ![筛选占用至少 20 MiB 的谱面集，查看视频、故事板、BPM 和键数选项][advanced] |
| **谱面预览 · Hard Rock** | **收藏与批量选择** |
| ![quaver 开启 Hard Rock 后的预览和星级变化][preview] | ![从收藏中选中三张谱面一起下载][favorites] |
| **批量下载** | **个人数据与 PP 分析** |
| ![下载队列进度和按上架日期下载的选项][downloads] | ![最近游玩的成绩、判定分布和 FC、SS 预估][profile] |
| **手速与稳定度** | **设置中心** |
| ![双键交替测试的手速和稳定度曲线][tapping] | ![主题配色、强调色和启动选项][settings] |

<sub>点击截图可查看原图。上表展示 Windows 版 v0.9.0 的实际界面，曲库、队列、玩家资料和测试记录使用示例数据。</sub>

osu!fun 使用 Rust 和 GPUI Kit 开发，由 GitHub Actions 构建 Windows 和 Linux 发行包。[构建与测试](https://github.com/Asteria1028/osufun-rs/blob/main/docs/development.md)　·　[发布流程](https://github.com/Asteria1028/osufun-rs/blob/main/docs/development.md#github-actions-发布)

[discover-linux]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/discover-linux.png
[discover]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/discover.jpg
[cleanup]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/cleanup.png
[advanced]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/advanced.png
[preview]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/preview.jpg
[favorites]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/favorites.jpg
[downloads]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/downloads.png
[profile]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/profile.jpg
[tapping]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/tapping.jpg
[settings]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/settings.png
