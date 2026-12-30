// 512 × 288 的背景工作图。色彩、能量、节拍与 32 点短时音量包络由播放器提供。
@group(0) @binding(0) var<uniform> p: array<vec4f, 13>;
@group(0) @binding(1) var<storage, read_write> out_pixels: array<u32>;

fn hash(v: vec2f) -> f32 {
    var q = fract(vec3f(v.xyx) * vec3f(0.1031, 0.11369, 0.13787));
    q += dot(q, q.yzx + 19.19);
    return fract((q.x + q.y) * q.z);
}

fn fog(v: vec2f) -> f32 {
    let cell = floor(v);
    let frac = fract(v);
    let g = frac * frac * (3.0 - 2.0 * frac);
    return mix(mix(hash(cell), hash(cell + vec2f(1.0, 0.0)), g.x),
               mix(hash(cell + vec2f(0.0, 1.0)), hash(cell + 1.0), g.x), g.y);
}

// 星点固定在连续移动的格子中。亮度使用缓慢的周期函数，避免明暗突变。
fn stars(v: vec2f, time: f32, pulse: f32) -> f32 {
    let coord = v * 9.0 + vec2f(0.078, 0.17) * time;
    let cell = floor(coord);
    let seed = hash(cell);
    let spot = vec2f(seed, hash(cell + 3.78)) * 0.7 + 0.15;
    let r = length(fract(coord) - spot);
    let brightness = (0.62 + 0.32 * sin(seed * 37.0 + time * (0.6 + seed)) + pulse * 0.12);
    let d = r / (0.018 + seed * seed * 0.033);
    return brightness * (0.44 * exp(-d * d) + 0.075 * exp(-0.17 * d * d));
}

// 两层独立的光幕，褶皱沿局部切线移动。节拍只改变发光宽度，不驱动全屏闪光。
fn aurora(uv: vec2f, t: f32, a: vec3f, b: vec3f, energy: f32, beat: f32) -> vec3f {
    let x = uv.x;
    let f = sin(x * 5.6 - t * 0.61);
    let sway = 0.22 * sin(t * 0.28 + x * 4.3);
    let slope = 0.34 + 0.14 * sin(4.5 * x + t * 0.32);
    let bend = 0.11 * cos(x * 9.0 + f + t * 0.37);
    let y = uv.y - 0.58 + slope * (x - 0.46) - bend + sway;
    let r = sin(x * 8.2 + t * 0.56) + 0.42 * cos(x * 5.4 - t * 0.37);
    let fall = 0.075 + 0.042 * energy + 0.016 * beat;
    let edge = abs(y + 0.09 * r);
    let wave = mix(a, b, 0.5 + 0.48 * sin(x * 4.4 + t * 0.18));
    let veil = 0.29 * exp(-edge / fall) + 0.1 * exp(-edge * 160.0);
    let ridge = abs(y - 0.11 * r - 0.12);
    let shard = mix(b, a, 0.34 + f * 0.32);
    let streak = exp(-ridge * 23.0) + 0.36 * exp(-ridge * 105.);
    let folds = 0.5 + 0.5 * cos(36.0 * y + 12.0 * r + 0.22 * t);
    let high = smoothstep(0.3, 1.0, folds) * exp(-abs(y) * 8.0);
    return wave * (veil + 0.08 * high) + shard * streak * 0.20;
}

fn orbit(v: vec2f, t: f32, a: vec3f, b: vec3f, energy: f32, beat: f32) -> vec3f {
    let d = length(v);
    let theta = atan2(v.y, v.x + 0.00001);
    let halo = d - (0.415 + 0.024 * energy);
    var light = (a + 0.28 * b) * (0.38 + 0.06 * beat) * exp(-abs(halo) * 9.);
    for (var i = 0; i < 4; i++) {
        let n = f32(i);
        let w = t * (0.55 - 0.085 * n) + n * 1.72;
        let k = 0.44 + n * 0.064 + 0.012 * sin(theta * 3.0 + w);
        let dist = abs(d - k);
        let sweep = fract((theta - w) / 6.2831853 + 1.0);
        let body = sweep * sweep * sweep * (1.0 - smoothstep(0.98, 1.0, sweep));
        let head = length(v - k * vec2f(cos(w), sin(w)));
        let spec = exp(-dist * 270.0) + 0.33 * exp(-dist * 38.0);
        let tone = mix(a, b, 0.5 + 0.46 * cos(w - theta + n));
        light += tone * spec * (body * 0.72 + 0.05);
        light += (tone + vec3f(0.24)) * (0.9 * exp(-head * 132.) + 0.24 * exp(-head * 30.));
    }
    return light;
}

fn amplitude(i: u32) -> f32 {
    let index = min(i, 31u);
    return p[4u + index / 4u][index % 4u];
}

fn waves(uv: vec2f, t: f32, a: vec3f, b: vec3f, energy: f32, beat: f32) -> vec3f {
    let pos = uv.x * 31.;
    let sample_start = u32(pos);
    let w = smoothstep(0., 1., fract(pos));
    let envelope = mix(amplitude(sample_start), amplitude(sample_start + 1u), w);
    let x = uv.x * 10.;
    let height = 0.11 + 0.09 * energy + 0.016 * beat;
    let ribbon = 0.64 + height * sin(x * 0.65 + t * 0.45);
    let carrier = cos(x * 1.17 - t * 0.82) + 0.32 * sin(x * 2.1 + t * 0.72);
    let y = uv.y - ribbon + 0.047 * (envelope - energy);
    var light = vec3f(0.);
    for (var i = 0; i < 8; i++) {
        let f = f32(i) / 7.;
        let offset = (f - 0.5) * (0.032 + 0.165 * carrier);
        let gap = abs(y - offset - 0.075 * sin(x + t * 0.65 + 1.56 * f));
        let glow = 0.041 * exp(-gap * 24.) + 0.16 * exp(-gap * 204.);
        light += mix(a, b, f) * glow;
    }
    return light;
}

fn effect(mode: u32, uv: vec2f, v: vec2f, t: f32, a: vec3f, b: vec3f, energy: f32, beat: f32) -> vec3f {
    if mode == 1u { return aurora(uv, t, a, b, energy, beat); }
    if mode == 2u { return orbit(v, t, a, b, energy, beat); }
    if mode == 3u { return waves(uv, t, a, b, energy, beat); }
    return vec3f(0.);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let uv = (vec2f(id.xy) + 0.5) / vec2f(512., 288.);
    let t = p[0].x;
    let ratio = p[0].y;
    let mode = u32(p[0].z);
    let power = p[0].w;
    // 低频影响光带的厚度和半径，高频只影响星点。避免音量变化带来全屏闪光。
    let energy = 0.6 * p[1].w + 0.4 * p[12].z;
    let beat = p[2].w;
    let kiai = p[3].x;
    let a = mix(p[1].rgb, vec3f(1., 0.52, 0.32), 0.18 * kiai);
    let b = p[2].rgb;
    let space = vec2f(ratio, 1.);
    let v = (uv - p[3].zw) * space;
    let warp = fog(uv * vec2f(3.8, 2.2) + vec2f(0.07, -0.124) * t);
    let axis = uv.x + 0.2 * sin(2.4 * uv.y + 0.2 * t) + 0.16 * (warp - 0.5);
    let blend = smoothstep(0.03, 0.96, axis);
    let haze = mix(a, b, blend);
    var color = haze * (0.22 + 0.20 * warp) + a * 0.17 * exp(-dot(v, v) * 3.);
    var light = effect(mode, uv, v, t, a, b, energy, beat);
    if p[12].y > 0.0 {
        let prev = effect(u32(p[12].x), uv, v, t, a, b, energy, beat);
        light = mix(light, prev, p[12].y);
    }
    color += light * (0.90 + 0.24 * p[12].z);
    if p[3].y > 0.0 {
        let stardust = stars(uv * space, t, beat) + 0.63 * stars(uv * space * 1.6 + 4.2, t * 0.67, beat);
        color += (haze + vec3f(0.32)) * stardust * (0.74 + 0.60 * p[12].w);
    }
    // 右侧歌词和底部控制区保持对比度。低频颜色变化与唱片本身的转速独立。
    let mask = (1.0 - 0.42 * smoothstep(0.44, 0.61, uv.x))
             * (1.0 - 0.62 * smoothstep(0.69, 1.0, uv.y));
    color = vec3f(0.043, 0.039, 0.079) + color * (power * mask);
    out_pixels[id.y * 512u + id.x] = pack4x8unorm(vec4f(color.bgr, 1.));
}
