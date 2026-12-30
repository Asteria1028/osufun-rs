# osu!fun 许可与致谢

osu!fun 的自有源码采用 [MITNC-1.1（MIT + No Capture）](LICENSE)。第三方代码、图标、字体及其他独立素材保留各自的权利和许可。

## 软件与资源

- 发行包中的 `THIRD-PARTY-NOTICES.txt` 列出所用 Rust 依赖、版本、许可和对应源码下载地址，包括采用 MPL-2.0 的 Symphonia 与 option-ext。使用随包列出的版本即可获取对应组件的源代码。
- [Lucide](https://lucide.dev/) 与源自 Feather 的图标使用 ISC 和 MIT 许可，详见 [LICENSE-LUCIDE](LICENSE-LUCIDE)。
- 录像实况 HUD 使用 Quicksand Bold（SIL Open Font License 1.1）与 Ubuntu Regular（Ubuntu Font Licence 1.0）。原文见源码目录 `assets/fonts/` 中的 `Quicksand-OFL.txt` 和 `Ubuntu-UFL.txt`，发行包将两份原文收录在第三方声明中。
- Windows 安装器使用 NSIS，随安装附带 `LICENSE-NSIS.txt`。FFmpeg 由用户另行提供。
- 谱面、音乐、录像、皮肤、封面、头像、游戏资源及截图中包含的第三方内容由各自权利人授权。发布相关图片和视频前，请确认相应使用权限。

## 回放与兼容性

回放、计分和测试参考了 [osu!](https://github.com/ppy/osu) 与 [osu!framework](https://github.com/ppy/osu-framework)。程序可在用户本机调用游戏组件。游戏程序集和 [osu! 游戏资源](https://github.com/ppy/osu-resources) 不随本程序分发。

感谢 [danser-go](https://github.com/Wieku/danser-go) 对录像制作功能的启发。开发中曾查阅其源码，并对照录像表现和配置格式。程序可读取部分 danser JSON 选项。danser-go 的代码和资源受其[许可证](https://github.com/Wieku/danser-go/blob/0.12.1/LICENSE)和[素材说明](https://github.com/Wieku/danser-go/blob/0.12.1/CREDITS.md)约束。发行包不包含该程序、动态库或资源包。

## osu! / osu!framework · MIT

```text
Copyright (c) 2025 ppy Pty Ltd <contact@ppy.sh>.
Copyright (c) 2024 ppy Pty Ltd <contact@ppy.sh>.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```
