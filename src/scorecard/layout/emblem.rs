//! 评级与最佳成绩的主图形。采用独立矢量轮廓，不依赖玩家安装的字体或皮肤。
//! 外圈只编码该次游玩的准确率，日报改为当日通过率。
use super::{Canvas, GOLD, INK};
use std::fmt::Write;

const S: &str = "M87 6Q97 8 94 18L91 24Q89 29 82 27Q65 22 48 23Q34 23 34 30Q34 35 50 39L64 43Q91 50 91 70Q91 99 47 99Q25 99 10 92Q3 89 5 82L9 73Q11 68 18 71Q36 78 51 77Q65 77 65 70Q65 65 51 62L35 57Q9 50 9 31Q9 1 52 1Q73 1 87 6Z";

fn outline(rank: &str) -> Option<&'static str> {
    Some(match rank {
        "S" | "SS" => S,
        "A" => {
            "M3 89L34 11Q37 3 45 3H57Q65 3 68 11L98 89Q101 97 93 97H78Q73 97 71 91L67 80H33L29 91Q27 97 21 97H9Q0 97 3 89ZM39 60H61L50 28Z"
        }
        "B" => {
            "M10 11Q10 3 17 3H55Q90 3 90 28Q90 43 77 48Q94 53 94 71Q94 97 58 97H17Q10 97 10 90ZM36 23V40H54Q64 40 64 31Q64 23 54 23ZM36 59V77H56Q68 77 68 68Q68 59 56 59Z"
        }
        "C" => {
            "M92 18L85 28Q82 32 76 29Q68 24 56 24Q31 24 31 50Q31 76 54 76Q67 76 79 70Q85 67 88 73L93 83Q96 88 89 92Q77 99 53 99Q4 99 4 50Q4 1 55 1Q75 1 90 10Q96 13 92 18Z"
        }
        "D" => {
            "M9 10Q9 3 17 3H46Q96 3 96 50Q96 97 46 97H17Q9 97 9 90ZM35 25V75H45Q69 75 69 50Q69 25 45 25Z"
        }
        "F" => {
            "M14 10Q14 3 22 3H89Q96 3 96 10V19Q96 26 89 26H41V42H77Q84 42 84 49V57Q84 64 77 64H41V90Q41 97 34 97H21Q14 97 14 90Z"
        }
        _ => return None,
    })
}

impl Canvas {
    pub(super) fn emblem(
        &mut self,
        value: &str,
        label: &str,
        ink: &str,
        fraction: f64,
        large: bool,
    ) {
        let (x, y, scale) = if large {
            (1291u32, 347u32, 1.32)
        } else {
            (1303, 261, 1.)
        };
        let ratio = if fraction.is_finite() {
            fraction.clamp(0., 1.)
        } else {
            0.
        };
        let length = ratio * 116. * std::f64::consts::TAU;
        let flip = if self.mirrored { "scale(-1 1)" } else { "" };
        let accent = self.accent;
        write!(self.svg,r##"<defs>
<linearGradient id="grade" x1=".3" x2=".75" y1="0" y2="1">
<stop stop-color="white"/><stop offset=".38" stop-color="{ink}"/><stop offset="1" stop-color="{ink}" stop-opacity=".87"/>
</linearGradient>
<radialGradient id="orb" cx=".36" cy=".19" r=".95"><stop stop-color="#33354b"/><stop offset=".58" stop-color="#1c1b35"/><stop offset="1" stop-color="#0c1021"/></radialGradient>
<linearGradient id="comet" x2="1" y2="0"><stop stop-color="{accent}" stop-opacity="0"/><stop offset="1" stop-color="#ffffff"/></linearGradient>
</defs>
<g transform="translate({x} {y}) scale({scale})">
<path d="M-553 10l322-106m-220 196 208-69M-258-40l76-25m289 19 237-78" stroke="url(#comet)" opacity=".43" stroke-width="2.5" stroke-linecap="round"/>
<circle r="135" stroke="{ink}" stroke-opacity=".51" stroke-width="1.7" fill="#121325" fill-opacity=".13"/>
<circle r="126" fill="none" stroke="white" stroke-opacity=".76" stroke-width="3.5" stroke-dasharray="1.9 11.3"/>
<circle r="116" fill="url(#orb)" stroke="#555168" stroke-width="6"/>
<circle r="106" fill="none" stroke="{ink}" stroke-opacity=".16" stroke-width="2"/>
<path d="M-103-13A104 104 0 0 1 89-54Q55 17-103-13" fill="#fff" fill-opacity=".036"/>"##).unwrap();
        if length > 0. {
            write!(self.svg,r##"<circle r="116" fill="none" stroke="url(#grade)" stroke-width="7" stroke-linecap="round" stroke-dasharray="{length:.2} 740" transform="rotate(-90)"/>"##).unwrap();
        }
        self.svg.push_str(r##"<path d="M-135-57q18 0 18-18 0 18 18 18-18 0-18 18 0-18-18-18M93 81q23 0 23-23 0 23 23 23-23 0-23 23 0-23-23-23M155-72q10 0 10-10 0 10 10 10-10 0-10 10 0-10-10-10M-165 43q9 0 9-9 0 9 9 9-9 0-9 9 0-9-9-9" fill="#fff6ef"/>"##);
        if let Some(path) = outline(value) {
            let (size, positions): (f32, &[f32]) = if value == "SS" {
                (0.79, &[-41., 41.])
            } else {
                (1.15, &[0.])
            };
            write!(self.svg,r##"<g transform="{flip} translate(0 -16) skewX(-9) scale({size})" fill-rule="evenodd" stroke-linejoin="round">"##).unwrap();
            for &left in positions {
                let offset = left / size - 50.;
                write!(self.svg,r##"<g transform="translate({offset:.2} -50)">
                <path d="{path}" transform="translate(2 6)" fill="{ink}" fill-opacity=".32" stroke="#0e1122" stroke-width="6"/>
                <path d="{path}" fill="url(#grade)" stroke="#ffffff" stroke-opacity=".75" stroke-width="1.3"/></g>"##).unwrap();
            }
            self.svg.push_str("</g>");
        } else if value.starts_with('#') {
            // 金色饰线只用于实际拥有个人最好成绩名次的卡片。
            write!(self.svg,r##"<path d="M-25-74l14 9L0-81l11 16 14-9-5 21h-40z" fill="{GOLD}"/>
            <path d="M-102 122Q-163 83-154 1M102 122Q163 83 154 1" stroke="{GOLD}" stroke-width="2" fill="none"/>"##).unwrap();
            for side in [-1, 1] {
                for (n, (left, top)) in [
                    (154, 12),
                    (152, 32),
                    (147, 52),
                    (139, 72),
                    (127, 91),
                    (112, 108),
                ]
                .into_iter()
                .enumerate()
                {
                    write!(self.svg,r##"<path transform="scale({side} 1) translate({left} {top}) rotate({})" fill="{GOLD}" d="M0 9Q1-7 20-21Q22-4 0 9Z"/>"##,n*6).unwrap();
                }
            }
        }
        self.svg.push_str("</g>");
        if outline(value).is_none() {
            let size = if value.starts_with('#') {
                if value.len() < 4 { 92 } else { 74 }
            } else {
                48
            };
            let w = if large { 231 } else { 186 };
            self.center((x, y + size / 4), w, size, ink, value);
        }
        let (padding, w, font) = if large { (87, 196, 25) } else { (66, 155, 20) };
        self.center((x, y + padding), w, font, INK, label);
    }
}
