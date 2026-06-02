// Full-screen background image, "cover"-fit (fill the frame, center-crop the
// overflow) — never stretched. No vertex buffer: we emit one oversized triangle
// from the vertex index and read UVs in the fragment stage.

struct CoverFit {
    // Visible fraction of the texture per axis (<= 1.0). The cropped axis gets a
    // value < 1 so we sample a centered sub-rectangle that fills the screen.
    scale: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> cover: CoverFit;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    // One triangle large enough to cover the whole clip volume.
    var verts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    let xy = verts[vid];
    var out: VsOut;
    out.pos = vec4<f32>(xy, 0.0, 1.0);
    // NDC -> texture UV (origin top-left), so screen top-left = uv (0,0).
    out.uv = vec2<f32>((xy.x + 1.0) * 0.5, (1.0 - xy.y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Zoom toward the center by the cover scale, then clamp at the edges.
    let uv = vec2<f32>(0.5, 0.5) + (in.uv - vec2<f32>(0.5, 0.5)) * cover.scale;
    return textureSample(tex, samp, uv);
}
