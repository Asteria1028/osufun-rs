// 全屏三角形。累加缓冲采用半精度，最后一次才舍入到视频的 8 位颜色。
@vertex fn vertex(@builtin(vertex_index) id:u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((id << 1u) & 2u), f32(id & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var glow: texture_2d<f32>;
@group(0) @binding(2) var filtered: sampler;
override strength: f32 = 0.0;

@fragment fn copy(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return textureLoad(source, vec2i(pos.xy), 0);
}

@fragment fn highlights(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let p = vec2i(pos.xy) * 4;
    var c = vec3f(0.0);
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            c += textureLoad(source, p + vec2i(x,y), 0).rgb;
        }
    }
    c /= 16.0;
    let peak = max(c.r, max(c.g,c.b));
    return vec4f(c * clamp((peak - 0.55) / 0.45, 0.0, 1.0), 1.0);
}

fn soften(p:vec2i, step:vec2i) -> vec4f {
    let end = vec2i(textureDimensions(source)) - vec2i(1);
    var rgb = vec3f(0.0);
    let weights = array<f32,5>(1.0,4.0,6.0,4.0,1.0);
    for (var i=0; i<5; i++) {
        let loc = clamp(p + step*(i-2), vec2i(0), end);
        rgb += textureLoad(source, loc, 0).rgb * weights[i];
    }
    return vec4f(rgb / 16.0,1.0);
}

@fragment fn horizontal(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return soften(vec2i(pos.xy),vec2i(1,0));
}

@fragment fn vertical(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return soften(vec2i(pos.xy),vec2i(0,1));
}

@fragment fn composite(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let rgb = textureLoad(source, vec2i(pos.xy), 0).rgb;
    let halo = textureSampleLevel(glow, filtered, pos.xy / vec2f(textureDimensions(source)), 0.0).rgb;
    return vec4f(rgb + (vec3f(1.0) - rgb) * halo * strength, 1.0);
}
