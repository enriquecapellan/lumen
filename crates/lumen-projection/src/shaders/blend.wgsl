// Crossfade: linear interpolation between two fully-composited slide textures.
// Because the slide textures are sRGB, the sampler returns linear values, so the
// blend happens in linear light (correct) and is re-encoded by the sRGB target.

// NB: scalar padding, not `vec3<f32>` — a vec3 aligns to 16 bytes and would
// inflate this struct to 32, mismatching the 16-byte Rust uniform. Classic
// WGSL std140-style alignment trap.
struct Mix {
    t: f32,
    _p0: f32,
    _p1: f32,
    _p2: f32,
};

@group(0) @binding(0) var tex_a: texture_2d<f32>;   // outgoing
@group(0) @binding(1) var tex_b: texture_2d<f32>;   // incoming
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> m: Mix;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var verts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    let xy = verts[vid];
    var out: VsOut;
    out.pos = vec4<f32>(xy, 0.0, 1.0);
    out.uv = vec2<f32>((xy.x + 1.0) * 0.5, (1.0 - xy.y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let a = textureSample(tex_a, samp, in.uv);
    let b = textureSample(tex_b, samp, in.uv);
    return mix(a, b, m.t);
}
