// 每个实例携带中心、两个半轴、纹理子区域与颜色。像素坐标沿用 GPUI 左上角原点。
struct Varying {
    @builtin(position) position: vec4f,
    @location(0) offset: vec2f,
    @location(1) texel: vec2f,
    @location(2) @interpolate(flat) region: vec4f,
    @location(3) @interpolate(flat) color: vec4f,
    @location(4) @interpolate(flat) shape: vec4f,
}

@vertex fn vertex(
    @builtin(vertex_index) id: u32,
    @location(0) center: vec4f,
    @location(1) axes: vec4f,
    @location(2) region: vec4f,
    @location(3) color: vec4f,
    @location(4) shape: vec4f,
) -> Varying {
    let uv = vec2f(f32(id & 1u), f32(id >> 1u));
    let v = uv * 2.0 - 1.0;
    let offset = v.x * axes.xy + v.y * axes.zw;
    let pos = center.xy + offset * center.zw;
    return Varying(vec4f(pos, 0.0, 1.0), offset, region.xy + uv * region.zw, region, color, shape);
}

@group(0) @binding(0) var sheet: texture_2d<f32>;
@group(0) @binding(1) var linear_clamp: sampler;

@fragment fn fragment(v: Varying) -> @location(0) vec4f {
    var src = vec4f(1.0);
    if v.shape.x > 0.0 {
        // 一像素的覆盖率过渡，与 CPU 圆环采用相同的内外半径。
        let d = length(v.offset);
        let outside = v.shape.x - d + 0.5;
        let inside = select(1.0, d - v.shape.y + 0.5, v.shape.y > 0.0);
        src = vec4f(clamp(min(outside, inside), 0.0, 1.0));
    } else if v.shape.x <= -2.0 {
        let uv = v.texel / vec2f(textureDimensions(sheet));
        let mask = textureSampleLevel(sheet, linear_clamp, uv, 0.0).rg;
        let bits = u32(v.shape.y);
        let border = vec3f(f32(bits >> 16u),f32((bits >> 8u) & 255u),f32(bits & 255u))/255.0;
        let inside = min(2.0 * mask.g, 1.0);
        let highlight = max(2.0 * mask.g - 1.0, 0.0) * (-v.shape.x - 2.0);
        let track = mix(v.color.rgb, vec3f(1.0), highlight);
        let rim = (1.0 - inside) * mask.r * (207.0/255.0);
        return vec4f(track * inside + border * rim, inside + rim) * v.color.a;
    } else if v.shape.x == 0.0 {
        // 半像素内缩防止双线性采样到图集里相邻的图块。
        let p = clamp(v.texel, v.region.xy + 0.5, v.region.xy + v.region.zw - 0.5);
        src = textureSampleLevel(sheet, linear_clamp, p / vec2f(textureDimensions(sheet)), 0.0);
        if v.shape.w > 0.0 { src.a = 1.0; }
    }
    // 底图总是不透明。加色精灵只叠加 RGB，保留目标 alpha，无需打乱层次切换管线。
    return vec4f(src.rgb * v.color.rgb, src.a * (1.0 - v.shape.z)) * v.color.a;
}
