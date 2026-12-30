// 两个通道分别记录轮廓与填充的覆盖率。圆角线段通过 Max 合并，
// 折返、重叠段和急弯不会二次叠色或在接缝处出现亮线。
struct Varying {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) line: vec4f,
    @location(1) @interpolate(flat) radius: vec2f,
}

@vertex fn vertex(
    @builtin(vertex_index) id:u32,
    @location(0) line:vec4f,
    @location(1) size:vec4f,
) -> Varying {
    let delta=line.zw-line.xy;
    let along=select(vec2f(1.0,0.0),normalize(delta),dot(delta,delta)>1e-6);
    let across=vec2f(-along.y,along.x);
    let signs=vec2f(f32(id & 1u),f32(id >> 1u))*2.0-1.0;
    let edge=select(line.xy,line.zw,signs.x>0.0);
    let p=edge+(along*signs.x+across*signs.y)*(size.z+1.0);
    let clip=p*size.xy+vec2f(-1.0,1.0);
    return Varying(vec4f(clip,0.0,1.0),line,size.zw);
}

@fragment fn fragment(v:Varying)->@location(0) vec2f {
    let delta=v.line.zw-v.line.xy;
    let local=v.position.xy-v.line.xy;
    let t=clamp(dot(local,delta)/max(dot(delta,delta),1e-6),0.0,1.0);
    let d=length(local-t*delta);
    let aa = clamp(v.radius + vec2f(0.5 - d), vec2f(0.0), vec2f(1.0));
    // 绿色通道的下半段编码内边缘覆盖率，上半段编码到中轴的距离。
    // 两者沿法线单调变化，交叉段仍可用 Max 合并，不增加纹理开销。
    let center = clamp(1.0 - d / max(v.radius.y, 0.001), 0.0, 1.0);
    return vec2f(aa.x, (aa.y + center) * 0.5);
}
