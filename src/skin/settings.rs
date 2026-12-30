use super::files::normalized;

pub(super) struct Font {
    pub prefix: String,
    pub overlap: f32,
}

impl Font {
    fn new(prefix: &str, overlap: f32) -> Self {
        Self {
            prefix: prefix.to_owned(),
            overlap,
        }
    }
}

pub(crate) struct Settings {
    pub(super) name: String,
    pub(super) fonts: [Font; 4],
    pub(super) colors: Vec<u32>,
    pub(super) fps: Option<f32>,
    pub(super) layered_hitsounds: bool,
    pub(super) random_burst: bool,
    pub overlay_above: bool,
    pub cursor_center: bool,
    pub cursor_expand: bool,
    pub cursor_rotate: bool,
    pub trail_rotate: bool,
    pub ball_flip: bool,
    pub ball_tint: bool,
    pub slider_ball: Option<u32>,
    pub slider_border: Option<u32>,
    pub slider_track: Option<u32>,
    pub spinner_bg: Option<u32>,
    pub(crate) input_text: Option<u32>,
    pub spinner_fade: bool,
    pub legacy: bool,
}

impl Settings {
    pub(super) fn parse(bytes: &[u8]) -> Self {
        let mut ini = Self {
            name: String::new(),
            fonts: [
                Font::new("default", -2.),
                Font::new("score", 0.),
                Font::new("score", 0.),
                Font::new("scoreentry", 1.),
            ],
            colors: Vec::new(),
            fps: None,
            layered_hitsounds: true,
            random_burst: false,
            overlay_above: true,
            cursor_center: true,
            cursor_expand: true,
            cursor_rotate: true,
            trail_rotate: true,
            ball_flip: true,
            ball_tint: false,
            slider_ball: None,
            slider_border: None,
            slider_track: None,
            spinner_bg: None,
            input_text: None,
            spinner_fade: false,
            legacy: !bytes.is_empty(),
        };
        let text = if let Some(body) = bytes.strip_prefix(&[0xff, 0xfe]) {
            let chars = body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect::<Vec<_>>();
            String::from_utf16_lossy(&chars).into()
        } else {
            String::from_utf8_lossy(bytes)
        };
        let mut colors = [None; 8];
        let mut section = String::new();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.split("//").next().unwrap_or("").trim();
            if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = s.trim().to_ascii_lowercase();
                continue;
            }
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            let enabled = || value != "0" && !value.eq_ignore_ascii_case("false");
            match section.as_str() {
                "general" | "" => match key.as_str() {
                    "name" => {
                        ini.name = value.chars().filter(|c| !c.is_control()).take(80).collect()
                    }
                    "version" => ini.legacy = value.parse::<f32>().is_ok_and(|v| v < 2.),
                    "animationframerate" => {
                        ini.fps = value
                            .parse::<f32>()
                            .ok()
                            .filter(|v| v.is_finite() && *v > 0.)
                            .map(|v| v.min(240.))
                    }
                    "layeredhitsounds" => ini.layered_hitsounds = enabled(),
                    "comboburstrandom" => ini.random_burst = enabled(),
                    "hitcircleoverlayabovenumber" | "hitcircleoverlayabovenumer" => {
                        ini.overlay_above = enabled()
                    }
                    "cursorcentre" | "cursorcenter" => ini.cursor_center = enabled(),
                    "cursorexpand" => ini.cursor_expand = enabled(),
                    "cursorrotate" => ini.cursor_rotate = enabled(),
                    "cursortrailrotate" => ini.trail_rotate = enabled(),
                    "sliderballflip" => ini.ball_flip = enabled(),
                    "allowsliderballtint" | "sliderballtint" => ini.ball_tint = enabled(),
                    "spinnerfadeplayfield" => ini.spinner_fade = enabled(),
                    _ => {}
                },
                "colours" | "colors" => match key.as_str() {
                    "sliderball" => ini.slider_ball = color(value),
                    "sliderborder" => ini.slider_border = color(value),
                    "slidertrackoverride" => ini.slider_track = color(value),
                    "spinnerbackground" => ini.spinner_bg = color(value),
                    "inputoverlaytext" => ini.input_text = color(value),
                    _ => {
                        if let Some(index @ 1..=8) = key
                            .strip_prefix("combo")
                            .and_then(|n| n.parse::<usize>().ok())
                        {
                            colors[index - 1] = color(value);
                        }
                    }
                },
                "fonts" => {
                    let Some((index, field)) = ["hitcircle", "score", "combo"]
                        .iter()
                        .enumerate()
                        .find_map(|(i, prefix)| key.strip_prefix(prefix).map(|field| (i, field)))
                    else {
                        continue;
                    };
                    let font = &mut ini.fonts[index];
                    match field {
                        "prefix" => {
                            if let Some(name) = normalized(value) {
                                font.prefix = name
                            }
                        }
                        "overlap" => {
                            if let Ok(pixels) = value.parse::<i32>() {
                                font.overlap = pixels.clamp(-256, 256) as f32
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        ini.colors = colors.into_iter().flatten().collect();
        ini
    }
}

fn color(value: &str) -> Option<u32> {
    let mut parts = value.split(',');
    let mut channel = || parts.next()?.trim().parse::<u8>().ok().map(u32::from);
    Some(channel()? << 16 | channel()? << 8 | channel()?)
}
