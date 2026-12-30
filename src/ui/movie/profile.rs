//! 编码参数和画面方案。点数值可切换常用档位，左右按钮保留精确微调。
use super::*;
use crate::preview::export::{Settings, Speed};

#[derive(Clone, Copy)]
pub(super) enum Parameter {
    Fps,
    Quality,
    Rate,
    Zoom,
    Left,
    Down,
    Border,
    SliderWidth,
    SliderLight,
    TrailSize,
    TrailAlpha,
    TrailLength,
    TrailDensity,
    Shutter,
    AimDuration,
    Dim,
    IntroDim,
    BreakDim,
    Cursor,
    AimSize,
    TimingDuration,
    PpDecimals,
    UrDecimals,
    ResultTime,
}

impl Parameter {
    fn values(self, s: &Settings) -> (&'static str, i32, &'static str, i32, i32, &'static [i32]) {
        let look = s.style.look;
        match self {
            Self::ResultTime => (
                "判定停留",
                look.result_ms as i32,
                " ms",
                150,
                1500,
                &[150, 300, 480, 650, 800, 1000, 1100, 1200, 1500],
            ),
            Self::AimSize => (
                "落点大小",
                look.aim_size as i32,
                "%",
                25,
                250,
                &[25, 50, 75, 100, 125, 150, 200, 250],
            ),
            Self::TimingDuration => (
                "偏差保留",
                look.timing_seconds as i32,
                " 秒",
                1,
                30,
                &[1, 3, 5, 10, 15, 20, 30],
            ),
            Self::PpDecimals => ("PP 小数位", look.pp_decimals as i32, "", 0, 2, &[0, 1, 2]),
            Self::UrDecimals => ("UR 小数位", look.ur_decimals as i32, "", 0, 2, &[0, 1, 2]),
            Self::Fps => (
                "自定义帧率",
                s.fps as i32,
                "",
                1,
                360,
                &[
                    24, 25, 30, 48, 50, 60, 90, 120, 144, 160, 165, 180, 200, 240, 300, 320, 360,
                ],
            ),
            Self::AimDuration => (
                "落点保留",
                look.aim_seconds as i32,
                " 秒",
                1,
                30,
                &[1, 3, 5, 10, 15, 20, 30],
            ),
            Self::Quality => (
                "质量值",
                s.encoding.quality as i32,
                "",
                0,
                51,
                &[0, 14, 18, 20, 22, 24, 28, 32],
            ),
            Self::Rate => (
                "目标码率",
                s.encoding.mbps as i32,
                " Mb/s",
                0,
                300,
                &[0, 6, 10, 16, 24, 32, 50, 80, 120, 180, 240, 300],
            ),
            Self::Zoom => (
                "场地大小",
                look.zoom as i32,
                "%",
                50,
                150,
                &[75, 90, 100, 110, 125, 150],
            ),
            Self::Left => (
                "水平偏移",
                look.shift_x as i32,
                "",
                -128,
                128,
                &[-64, -32, -16, 0, 16, 32, 64],
            ),
            Self::Down => (
                "垂直偏移",
                look.shift_y as i32,
                "",
                -96,
                96,
                &[-48, -24, -12, 0, 12, 24, 48],
            ),
            Self::SliderWidth => (
                "滑条粗细",
                look.slider_width as i32,
                "%",
                60,
                140,
                &[60, 75, 90, 94, 100, 110, 125, 140],
            ),
            Self::SliderLight => (
                "滑条中心提亮",
                look.slider_light as i32,
                "%",
                0,
                100,
                &[0, 8, 16, 25, 35, 50, 75, 100],
            ),
            Self::Border => (
                "滑条描边",
                look.slider_border as i32,
                "%",
                0,
                200,
                &[0, 50, 75, 100, 125, 150, 200],
            ),
            Self::TrailSize => (
                "拖尾大小",
                look.trail_scale as i32,
                "%",
                25,
                200,
                &[50, 75, 100, 125, 150, 200],
            ),
            Self::TrailAlpha => (
                "拖尾不透明度",
                look.trail_opacity as i32,
                "%",
                0,
                100,
                &[25, 50, 75, 100],
            ),
            Self::TrailLength => (
                "长尾长度",
                look.long_length as i32,
                "",
                1,
                10_000,
                &[64, 256, 512, 1024, 2048, 4096, 8192, 10_000],
            ),
            Self::TrailDensity => (
                "长尾密度",
                look.long_density as i32,
                "%",
                10,
                300,
                &[10, 25, 50, 75, 100, 150, 200, 300],
            ),
            Self::Shutter => (
                "曝光长度",
                look.shutter as i32,
                "%",
                25,
                200,
                &[25, 50, 75, 100, 125, 150, 200],
            ),
            Self::IntroDim | Self::BreakDim => {
                let (name, value) = if matches!(self, Self::IntroDim) {
                    ("开场暗化", s.style.intro_dim)
                } else {
                    ("休息段暗化", s.style.break_dim)
                };
                (
                    name,
                    value.map_or(-1, i32::from),
                    "%",
                    -1,
                    100,
                    &[-1, 0, 25, 50, 75, 90, 100],
                )
            }
            Self::Dim => (
                "背景暗化",
                s.style.dim as i32,
                "%",
                0,
                100,
                &[0, 35, 50, 68, 80, 90, 95, 100],
            ),
            Self::Cursor => (
                "光标大小",
                (s.style.cursor_scale * 100.).round() as i32,
                "%",
                50,
                200,
                &[50, 75, 100, 125, 150, 175, 200],
            ),
        }
    }

    fn change(self, s: &mut Settings, step: i32) {
        let (_, old, _, lo, hi, presets) = self.values(s);
        let n = if step == 0 {
            presets
                .iter()
                .find(|&&v| v > old)
                .copied()
                .unwrap_or(presets[0])
        } else {
            (old + step).clamp(lo, hi)
        };
        let look = &mut s.style.look;
        match self {
            Self::Fps => s.fps = n as u32,
            Self::Quality => {
                s.encoding.quality = n as u8;
                if n > 0 {
                    s.encoding.mbps = 0;
                }
            }
            Self::Rate => {
                s.encoding.mbps = n as u16;
                if n > 0 {
                    s.encoding.quality = 0;
                }
            }
            Self::Zoom => look.zoom = n as u16,
            Self::Left => look.shift_x = n as i16,
            Self::Down => look.shift_y = n as i16,
            Self::Border => look.slider_border = n as u16,
            Self::SliderWidth => look.slider_width = n as u8,
            Self::SliderLight => look.slider_light = n as u8,
            Self::TrailSize => look.trail_scale = n as u16,
            Self::TrailAlpha => look.trail_opacity = n as u8,
            Self::TrailLength => look.long_length = n as u16,
            Self::TrailDensity => look.long_density = n as u16,
            Self::Shutter => look.shutter = n as u16,
            Self::AimDuration => look.aim_seconds = n as u8,
            Self::ResultTime => look.result_ms = n as u16,
            Self::TimingDuration => look.timing_seconds = n as u8,
            Self::AimSize => look.aim_size = n as u16,
            Self::PpDecimals => look.pp_decimals = n as u8,
            Self::UrDecimals => look.ur_decimals = n as u8,
            Self::Dim => s.style.dim = n as u8,
            Self::IntroDim => s.style.intro_dim = u8::try_from(n).ok(),
            Self::BreakDim => s.style.break_dim = u8::try_from(n).ok(),
            Self::Cursor => s.style.cursor_scale = n as f32 / 100.,
        }
    }

    pub(super) fn control(self, e: &Editor, cx: &Context<Studio>) -> Div {
        let (label, value, unit, lo, hi, _) = self.values(&e.config);
        let auto = matches!(self, Self::Quality | Self::Rate) && value == 0;
        let display = if value < 0 && matches!(self, Self::IntroDim | Self::BreakDim) {
            "跟随背景".into()
        } else if auto {
            "自动".into()
        } else {
            format!("{value}{unit}")
        };
        row()
            .gap(px(4.))
            .flex_shrink_0()
            .child(text(label, 12., MUTED))
            .child(space())
            .children([-1, 0, 1].map(|step| {
                let blocked = (step == -1 && value <= lo) || (step == 1 && value >= hi);
                let id = match step {
                    -1 => "movie-minus",
                    0 => "movie-value",
                    _ => "movie-plus",
                };
                let caption = match step {
                    -1 => "−".to_owned(),
                    0 => display.clone(),
                    _ => "+".into(),
                };
                button((id, self as usize))
                    .h(px(28.))
                    .w(px(if step == 0 { 78. } else { 27. }))
                    .bg(rgb(CARD))
                    .child(strong(caption, 12., if step == 0 { MINT } else { INK }))
                    .when(blocked, |b| b.opacity(0.35).cursor_default())
                    .when(step == 0, |b| {
                        b.tooltip(move |w, cx| {
                            Tooltip::new(match self {
                                Self::Quality => "数值越小画质越高。指定质量值后不限制目标码率",
                                Self::Rate => "指定码率后由编码器分配画质。设为自动可改用质量值",
                                Self::Shutter => "相对单帧时长，曝光越长拖影越明显",
                                Self::Fps => "点击切换常用帧率，或按 − / + 微调到 1–360 FPS",
                                _ => "点击切换常用档位，或按 − / + 微调",
                            })
                            .build(w, cx)
                        })
                    })
                    .when(!blocked, |b| {
                        b.on_click(cx.listener(move |s, _, _, cx| {
                            let Some(e) = &mut s.preview.editor else {
                                return;
                            };
                            self.change(&mut e.config, step);
                            if matches!(self, Self::Quality | Self::Rate)
                                || matches!(self, Self::Fps) && e.config.style.effects.samples == 1
                            {
                                cx.notify();
                            } else {
                                s.refresh_movie(cx);
                            }
                        }))
                    })
                    .test_support()
            }))
    }
}

impl Studio {
    pub(super) fn movie_encoding(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let o = e.config.encoding;
        let modes = [
            (Speed::Fast, "快速"),
            (Speed::Balanced, "均衡"),
            (Speed::Quality, "高质量"),
        ];
        group("编码预设")
            .child(
                row()
                    .gap(px(4.))
                    .children(modes.into_iter().enumerate().map(|(i, (mode, label))| {
                        option(("movie-speed", i), label, mode == o.speed)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(e) = &mut s.preview.editor {
                                    e.config.encoding.speed = mode;
                                    cx.notify()
                                }
                            }))
                            .test_support()
                    })),
            )
            .child(Parameter::Quality.control(e, cx))
            .child(Parameter::Rate.control(e, cx))
            .child(
                button("movie-memory")
                    .w_full()
                    .h(px(30.))
                    .px(px(9.))
                    .bg(rgb(CARD))
                    .child(text("显存预算", 12., MUTED))
                    .child(space())
                    .child(strong(
                        if o.memory_mib == 0 {
                            "自动".to_owned()
                        } else {
                            format!("{} MiB", o.memory_mib)
                        },
                        12.,
                        INK,
                    ))
                    .child(icon(I::ChevronRight, 14., FAINT))
                    .tooltip(|w, cx| {
                        Tooltip::new("调整绘图缓冲数量，预算不足时自动模式会改用 CPU。编码器另计。")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(e) = &mut s.preview.editor {
                            e.config.encoding.memory_mib =
                                cycle(&[0, 128, 256, 512, 1024], o.memory_mib);
                            cx.notify();
                        }
                    }))
                    .test_support(),
            )
    }
}
