// Explicit 4x MSAA resolve. Averages the four samples in fixed index order instead of
// relying on a render-pass hardware resolve target, avoiding intermittent few-pixel drift
// observed on Metal `Rgba16Float` multisample resolves along dense silhouette edges.

@group(0) @binding(0) var msaa: texture_multisampled_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_resolve(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let p = vec2i(position.xy);
    return (textureLoad(msaa, p, 0)
        + textureLoad(msaa, p, 1)
        + textureLoad(msaa, p, 2)
        + textureLoad(msaa, p, 3))
        * 0.25;
}
