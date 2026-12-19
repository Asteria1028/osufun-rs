# osu!fun

osu!fun 是一款面向 osu!lazer 玩家的第三方工具，使用 Rust 和 GPUI Kit 开发，支持 Windows 和 Linux。

**[下载 v0.9.1 · Windows x64 安装包](https://github.com/Asteria1028/osufun-rs/releases/download/v0.9.1/osufun-0.9.1-windows-x64-setup.exe)**　·　[免安装 ZIP](https://github.com/Asteria1028/osufun-rs/releases/download/v0.9.1/osufun-0.9.1-windows-x64.zip)　·　[Linux 构建与运行](docs/development.md#linux-x86_64)　·　[所有版本](https://github.com/Asteria1028/osufun-rs/releases)

![发现谱面，浏览热门曲目和 quaver 的各个难度][discover]

- **找图**　按曲名、歌手或谱师搜索，四种模式都能带 Mods 预览，对比开启前后的星级。
- **补图**　按模式和上架日期批量下载，跳过曲库里已有的谱面，支持自动导入。
- **清理曲库**　找出所有难度都低于指定星级的谱面集，按占用空间、游玩记录等条件筛选。默认保留有成绩、在合集里或已收藏的谱面。
- **复盘**　每局结束后自动刷新，离线成绩也能查看本局 PP、FC 预估和 SS 理论值。
- **测手速**　对照 KPS 和稳定度曲线，看看从哪一秒开始掉速或乱拍。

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

<sub>点击截图可查看原图。截图来自 v0.9.0 实际界面，曲库、队列、玩家资料和测试记录使用示例数据。</sub>

[玩家指南](https://github.com/Asteria1028/osufun-rs/blob/main/docs/guide.md)　·　[构建与测试](https://github.com/Asteria1028/osufun-rs/blob/main/docs/development.md)　·　[反馈问题](https://github.com/Asteria1028/osufun-rs/issues)

[discover]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/discover.jpg
[cleanup]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/cleanup.png
[advanced]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/advanced.png
[preview]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/preview.jpg
[favorites]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/favorites.jpg
[downloads]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/downloads.png
[profile]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/profile.jpg
[tapping]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/tapping.jpg
[settings]: https://raw.githubusercontent.com/Asteria1028/osufun-rs/main/docs/screenshots/settings.png
