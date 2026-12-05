// The sky behind a zone: its weather's environment map, seen from the camera, hazed into the
// fog colour near the horizon.

struct Sky {
    to_world: mat4x4<f32>,
    eye: vec4<f32>,
    fog: vec4<f32>,
    // x: the weather's screen scale, y: how bright the map is drawn.
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> sky: Sky;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var env: texture_cube<f32>;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    var out: Out;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.ndc = p;
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let far = sky.to_world * vec4<f32>(in.ndc, 0.5, 1.0);
    let dir = normalize(far.xyz / far.w - sky.eye.xyz);
    let map = textureSampleLevel(env, smp, dir, 0.0).rgb * sky.params.y;
    let haze = sky.fog.w * (1.0 - smoothstep(0.0, 0.4, max(dir.y, 0.0)));
    return vec4<f32>(mix(map, sky.fog.rgb, haze) * sky.params.x, 1.0);
}
