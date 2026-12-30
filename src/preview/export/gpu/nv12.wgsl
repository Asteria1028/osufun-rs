// 一次写入两行各四个 Y 和两组交错 UV。宽必须是 4 的倍数，无行尾填充。
@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> packed: array<u32>;

fn luminance(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn chroma(c: vec3f) -> vec2f {
    return (c.br - vec2f(luminance(c))) * vec2f(0.5 / 0.9278, 0.5 / 0.7874);
}

fn row(p: vec2u) -> mat4x3f {
    return mat4x3f(
        textureLoad(frame, p, 0).rgb, textureLoad(frame, p + vec2u(1,0), 0).rgb,
        textureLoad(frame, p + vec2u(2,0), 0).rgb, textureLoad(frame, p + vec2u(3,0), 0).rgb
    );
}

fn y4(c: mat4x3f) -> u32 {
    let y = vec4f(luminance(c[0]), luminance(c[1]), luminance(c[2]), luminance(c[3]));
    return pack4x8unorm((y * 219.0 + 16.0) / 255.0);
}

@compute @workgroup_size(8, 8)
fn convert(@builtin(global_invocation_id) id: vec3u) {
    let p = id.xy * vec2u(4, 2);
    let size = textureDimensions(frame);
    if any(p >= size) { return; }
    let pitch = size.x / 4u;
    let a = row(p);
    let b = row(p + vec2u(0,1));
    let y = p.y * pitch + id.x;
    packed[y] = y4(a);
    packed[y + pitch] = y4(b);
    let left = (a[0] + a[1] + b[0] + b[1]) * 0.25;
    let right = (a[2] + a[3] + b[2] + b[3]) * 0.25;
    let uv = vec4f(chroma(left), chroma(right));
    packed[(size.y + id.y) * pitch + id.x] = pack4x8unorm((uv * 224.0 + 128.0) / 255.0);
}
