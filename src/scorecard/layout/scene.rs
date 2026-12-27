//! 卡面底图。选图时只盖遮光渐变，缺图时生成一幅矢量暮景，和成绩共用主题色。
//! 这些装饰不表示谱面数据，真实的物件密度和判定分布在前景层绘制。
use super::{Card, FLIP, Palette, Template};
use std::fmt::Write;

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub accent: &'static str,
    pub light: &'static str,
    pub panel: &'static str,
    dusk: &'static str,
    horizon: &'static str,
    sky: &'static str,
}

pub(super) fn theme(card: &Card<'_>) -> Theme {
    let [accent, light, panel, sky, dusk, horizon] = match (card.palette, card.template) {
        (Palette::Auto, Template::Best) => [
            "#ffcf73", "#fff1a7", "#453336", "#452864", "#f38252", "#ffdb82",
        ],
        (Palette::Auto, Template::Fc) => [
            "#55ebcd", "#b8ffdb", "#153d43", "#17486c", "#29aba7", "#a6faca",
        ],
        (Palette::Violet, _) | (Palette::Auto, Template::Compare) => [
            "#bb9aff", "#edd2ff", "#362961", "#48388e", "#aa74ed", "#ffb7dc",
        ],
        (Palette::Aqua, _) | (Palette::Auto, Template::Daily) => [
            "#62dcff", "#bcfaff", "#173a5a", "#194e94", "#419edb", "#b9eee5",
        ],
        (Palette::Rose, _) => [
            "#ff89aa", "#ffd1bc", "#4e233d", "#6a2f68", "#fa5e81", "#ffc792",
        ],
        (Palette::Auto, _) => [
            "#ff77ac", "#ffbfca", "#492140", "#423377", "#ce528e", "#ffa974",
        ],
    };
    Theme {
        accent,
        light,
        panel,
        dusk,
        horizon,
        sky,
    }
}

pub(super) fn atmosphere(card: &Card<'_>, photo: bool) -> String {
    let Theme {
        accent,
        sky,
        dusk,
        horizon,
        ..
    } = theme(card);
    let transform = if card.layout == super::Layout::Mirrored {
        FLIP
    } else {
        ""
    };
    let deep = matches!(card.template, Template::Simple | Template::Best);
    let floor = if deep { 1.40 } else { 1. };
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="225" viewBox="0 0 1600 900">
<defs>
  <linearGradient id="night" x2="0" y2="1">
    <stop stop-color="#101122"/><stop offset=".29" stop-color="{sky}"/>
    <stop offset=".64" stop-color="{dusk}"/><stop offset=".87" stop-color="{horizon}"/>
    <stop offset="1" stop-color="#f9d3b9"/>
  </linearGradient>
  <radialGradient id="mist"><stop stop-color="{horizon}"/><stop offset="1" stop-color="{dusk}" stop-opacity="0"/></radialGradient>
  <linearGradient id="water" x2="0" y2="1">
    <stop stop-color="{dusk}"/><stop offset=".17" stop-color="{sky}"/><stop offset=".57" stop-color="#17172b"/><stop offset="1" stop-color="#0c0e1a"/>
  </linearGradient>
  <linearGradient id="veil" x1="0" x2="1" y2=".06">
    <stop stop-color="#0b0d1b" stop-opacity=".97"/><stop offset=".28" stop-color="#0f1024" stop-opacity=".88"/><stop offset=".55" stop-color="#101326" stop-opacity=".67"/>
    <stop offset=".68" stop-color="#101022" stop-opacity=".42"/><stop offset=".80" stop-color="#101022" stop-opacity=".09"/><stop offset="1" stop-color="#101222" stop-opacity=".17"/>
  </linearGradient>
  <linearGradient id="foot" x2="0" y2="1">
    <stop stop-color="#0c0e19" stop-opacity="0"/><stop offset=".40" stop-color="#0c0e19" stop-opacity=".8"/><stop offset=".8" stop-color="#0d0e1b"/>
  </linearGradient>
  <radialGradient id="bloom"><stop stop-color="{accent}" stop-opacity=".43"/><stop offset="1" stop-color="{sky}" stop-opacity="0"/></radialGradient>
</defs>
<g{transform}>"##
    );
    if !photo {
        write!(svg,r##"<g transform="scale(1 {floor})">
<rect width="1600" height="431" fill="url(#night)"/>
<ellipse cx="1190" cy="324" rx="435" ry="289" fill="url(#mist)"/>
<path fill="{horizon}" opacity=".38" d="M544 260q75-13 111-10t123-18q87-1 235-22l-79 19-113 14-62 8zm793-70 72-24 116-11 75-21v24zM965 276l127-19 126-10-40 11z"/>
<path fill="#462b59" fill-opacity=".36" d="M0 310L395 193l57 11 88-45 47 7 69 30 96 49 60-5 50 14 53-16 92 29 40 16 67-7 69 30 70-12 89-38 41 9 82-50 58 4 77-28v217H0Z"/>
<path fill="#2c2351" opacity=".71" d="M0 310l484-64 130-36 111 34 87 40 28-8 116 29 28-5 61 14 43-7 50 18 160-10 60-20 50 4 57-23 47-5 88-47v175H0Z"/>
<path fill="#151a36" opacity=".84" d="M0 178l460-9 72 57 57 4 139 63 40-1 61 21 36 1 62 26 87-15 164 23 130-3 61-14 37 3 50-16 65-2 79-34v171H0Z"/>
<rect y="361" width="1600" height="540" fill="url(#water)"/>
<path stroke="{horizon}" stroke-opacity=".58" stroke-width="2.6" d="M950 361h478m-344 10h227m-244 6h96m36 10h178m-134 12h-114m-131 28h139m70 8h92"/>
<path fill="#0e1227" d="M0 258h654l74 57 82 24 95 8 90 22 98 10-174 7 77 14-187 14 128 36 188 83 79 82 396-35v320H0ZM1600 251l-44 14-57 32-24 2-37 26-57 22-25 8-86 16 138 2-65 12 186 12-82 13-92 39-100 58 142 8 203-9z"/>
</g>"##).unwrap();
    } else {
        // 照片和谱面背景保留主体，只在标题、顶栏和明细的局部降低明度。
        svg.push_str(r##"<rect width="1600" height="900" fill="#0d0e1b" opacity=".22"/>"##);
    }
    let bottom = if deep { 410 } else { 296 };
    write!(
        svg,
        r##"<rect width="1600" height="900" fill="url(#veil)"/>
<rect y="{bottom}" width="1600" height="{}" fill="url(#foot)"/>
<ellipse cx="94" cy="68" rx="700" ry="490" fill="url(#bloom)" opacity=".32"/>
<ellipse cx="1328" cy="840" rx="754" ry="376" fill="url(#bloom)" opacity=".14"/>
</g><rect width="1600" height="177" fill="url(#top)"/>"##,
        900 - bottom
    )
    .unwrap();
    // 顶栏固定，不随内容镜像，玩家名在白色背景上也应保持足够的对比度。
    svg.push_str(r##"<defs><linearGradient id="top" x2="0" y2="1"><stop stop-color="#0b0c1b" stop-opacity=".92"/><stop offset=".61" stop-color="#101226" stop-opacity=".70"/><stop offset="1" stop-color="#101226" stop-opacity="0"/></linearGradient></defs></svg>"##);
    svg
}

/// 渐变层降采样后叠加少量全分辨率细节。原图和用户自选背景不叠加插画。
pub(super) fn lights(svg: &mut String, card: &Card<'_>) {
    let Theme { horizon, light, .. } = theme(card);
    let y = if matches!(card.template, Template::Simple | Template::Best) {
        504
    } else {
        360
    };
    write!(svg, r##"<g id="harbour" fill="none" stroke-linecap="round">
<path d="M765 128h.5M806 193h.5M944 116h1M1186 140h1M975 212h.4M1116 160h.5M1028 134h1M867 173h1M1552 216h.5M1194 206h.5M1497 264h.5M1537 175h.5" stroke="#fff5eb" stroke-width="2.3" opacity=".73"/>
<path d="M1058 165l62-22m-48 20 19-6m415 59 56-20" opacity=".25" stroke="{light}"/>
<g transform="translate(0 {y})">
<path d="M1005 0l14-4h12v-5h7v-11h1v11h8v3h8v-5h8v-8h1v8h8v5h22v-14h11v3h6v17h8v-9h16v3h6v-14h8v20h63v-7h13v-4h8v-13h2v13h4v7h11v-2h10v-7h8v13h18v-5h22v5Z" fill="#171a33" opacity=".87"/>
<path d="M991 0h5m19-2h9m10-4h1m4 1h3m10 1h1m6-5h3m4 1h1m10 5h12m8-14h4m-3 5h2m5 6h3m14 2h2m3-2h3m14-10h1m-1 3h1m-1 4h1m0 4h2m22 3h5m6 0h9m7 0h4m8 0h14m5-4h1m5-2h2m-1-15h.5m13 20h12" stroke="{horizon}" stroke-width="2.2" opacity=".84"/>
<path d="M1007 3h111m-80 3h38m12 2h19m-15 4h9m-9 5h17m-12 3h4m36-16h18m-14 3h10m-17 5h25m-17 3h8m-10 4h11m-19 7h20m-9 5h4m-16 6h15m39-32h13m-9 6h19m18-6h15m-17 4h6m-172 28h33m12 5h75" stroke="{light}" stroke-width="1.8" opacity=".38"/>
</g></g>"##).unwrap();
}
