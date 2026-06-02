// A rounded-rectangle fill drawn behind a text box (the box's background color).
// Antialiased via a signed-distance field so corners and edges stay crisp at any
// size. Drawn with standard alpha blending over the background.

struct BoxFill {
    color: vec4<f32>,   // straight rgba
    rect: vec4<f32>,    // x, y, w, h in framebuffer pixels
    frame: vec2<f32>,   // framebuffer size in pixels
    radius: f32,        // corner radius in pixels
    _pad: f32,
};

@group(0) @binding(0) var<uniform> u: BoxFill;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) frag_px: vec2<f32>,   // pixel coordinate of this fragment
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    // Quad covering the rect, expanded a couple pixels so the AA has room.
    let m = 2.0;
    let x0 = u.rect.x - m;
    let y0 = u.rect.y - m;
    let x1 = u.rect.x + u.rect.z + m;
    let y1 = u.rect.y + u.rect.w + m;
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(x0, y0), vec2<f32>(x1, y0), vec2<f32>(x0, y1),
        vec2<f32>(x0, y1), vec2<f32>(x1, y0), vec2<f32>(x1, y1),
    );
    let p = corners[vid];
    var out: VsOut;
    // Pixel -> NDC (y down in pixels, up in clip space).
    out.pos = vec4<f32>((p.x / u.frame.x) * 2.0 - 1.0, 1.0 - (p.y / u.frame.y) * 2.0, 0.0, 1.0);
    out.frag_px = p;
    return out;
}

fn sd_round_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let center = u.rect.xy + u.rect.zw * 0.5;
    let half = u.rect.zw * 0.5;
    let r = min(u.radius, min(half.x, half.y));
    let d = sd_round_box(in.frag_px - center, half, r);
    let a = u.color.a * (1.0 - smoothstep(0.0, 1.5, d));
    return vec4<f32>(u.color.rgb, a);
}
