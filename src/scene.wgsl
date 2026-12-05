struct Globals {
  view_proj: mat4x4<f32>,
  eye: vec4<f32>,
  light: vec4<f32>,
  height: vec4<f32>,   // lowest and highest ground
  viewport: vec4<f32>, // width, height in pixels
}

@group(0) @binding(0) var<uniform> g: Globals;

const CLEAR = vec3<f32>(0.043, 0.047, 0.063);

// ---- Collision mesh ----

struct TerrainOut {
  @builtin(position) clip: vec4<f32>,
  @location(0) world: vec3<f32>,
}

@vertex
fn terrain_vs(@location(0) pos: vec3<f32>) -> TerrainOut {
  return TerrainOut(g.view_proj * vec4<f32>(pos, 1.0), pos);
}

fn terrain_color(world: vec3<f32>) -> vec3<f32> {
  var n = normalize(cross(dpdx(world), dpdy(world)));
  // Screen y runs down, so the derivative normal comes out flipped.
  n = -n;
  if (n.y < 0.0) { n = -n; }
  let h = clamp((world.y - g.height.x) / max(g.height.y - g.height.x, 1.0), 0.0, 1.0);
  let ground = mix(vec3<f32>(0.30, 0.38, 0.27), vec3<f32>(0.62, 0.58, 0.48), h);
  let base = mix(vec3<f32>(0.45, 0.45, 0.48), ground, smoothstep(0.55, 0.8, n.y));
  // A wall's normal flips sign from pixel to pixel; abs keeps its shade steady.
  let diff = abs(dot(n, normalize(g.light.xyz)));
  var col = base * (0.45 + 0.65 * diff);
  // A contour every 10 units helps read height from above.
  let c = abs(fract(world.y / 10.0 + 0.5) - 0.5) / fwidth(world.y / 10.0);
  // Steep faces cross many contours per pixel and turn to noise, so they get none.
  let line = (1.0 - clamp(c, 0.0, 1.0)) * smoothstep(0.35, 0.7, n.y);
  return col * (1.0 - 0.14 * line);
}

fn fogged(col: vec3<f32>, world: vec3<f32>, far: f32, to: vec3<f32>, amount: f32) -> vec3<f32> {
  let fog = clamp(distance(g.eye.xyz, world) / far, 0.0, 1.0);
  return mix(col, to, fog * fog * amount);
}

@fragment
fn terrain_fs(in: TerrainOut) -> @location(0) vec4<f32> {
  let col = terrain_color(in.world);
  return vec4<f32>(fogged(col, in.world, 2500.0, CLEAR, 1.0), 1.0);
}

// Regions are laid on the collision mesh, which the drawn ground follows only roughly. Moving a
// point straight towards the eye keeps it where it is on screen and lets it win against ground
// that pokes a little above it.
const PULL = 1.5;

fn nearer(pos: vec3<f32>) -> vec4<f32> {
  let to_eye = g.eye.xyz - pos;
  let far = length(to_eye);
  return vec4<f32>(pos + to_eye / max(far, 1e-4) * min(PULL, far * 0.5), 1.0);
}

// ---- Region fill: ground triangles cut to the region ----

struct FillOut {
  @builtin(position) clip: vec4<f32>,
  @location(0) color: vec4<f32>,
  @location(1) height: f32,
}

@vertex
fn fill_vs(@location(0) pos: vec3<f32>, @location(1) color: vec4<f32>) -> FillOut {
  return FillOut(g.view_proj * nearer(pos), color, pos.y);
}

@fragment
fn fill_fs(in: FillOut) -> @location(0) vec4<f32> {
  return in.color;
}

// ---- Navmesh: where monsters can walk, coloured by area ----

@vertex
fn navmesh_vs(
  @location(0) pos: vec3<f32>,
  @location(1) color: vec4<f32>,
  @location(2) shown: vec4<f32>,
) -> FillOut {
  return FillOut(g.view_proj * nearer(pos), vec4<f32>(color.rgb, color.a * shown.x), pos.y);
}

// ---- Lines of a fixed width on screen, one quad per segment ----

struct SegmentOut {
  @builtin(position) clip: vec4<f32>,
  @location(0) color: vec4<f32>,
  @location(1) @interpolate(linear) across: f32, // pixels from the centre line
  @location(2) along: f32,                        // metres from the start of the path
  @location(3) @interpolate(flat) shape: vec3<f32>, // half width, dash on, dash off
}

@vertex
fn segment_vs(
  @builtin(vertex_index) vi: u32,
  @location(0) a_width: vec4<f32>,
  @location(1) b_along: vec4<f32>,
  @location(2) color: vec4<f32>,
  @location(3) dash: vec4<f32>, // on, off, length
) -> SegmentOut {
  let end = f32(vi & 1u);
  let side = f32((vi >> 1u) & 1u) * 2.0 - 1.0;
  var ca = g.view_proj * nearer(a_width.xyz);
  var cb = g.view_proj * nearer(b_along.xyz);
  let near = 0.05;
  var out: SegmentOut;
  out.color = color;
  out.shape = vec3<f32>(a_width.w * 0.5, dash.x, dash.y);
  out.along = b_along.w + end * dash.z;
  if (ca.w < near && cb.w < near) {
    out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    return out;
  }
  // Pull an end that is behind the camera up to just in front of it.
  if (ca.w < near) { ca = mix(cb, ca, (cb.w - near) / (cb.w - ca.w)); }
  if (cb.w < near) { cb = mix(ca, cb, (ca.w - near) / (ca.w - cb.w)); }
  let half_view = g.viewport.xy * 0.5;
  let sa = ca.xy / ca.w * half_view;
  let sb = cb.xy / cb.w * half_view;
  var dir = sb - sa;
  let len = length(dir);
  if (len > 1e-4) { dir = dir / len; } else { dir = vec2<f32>(1.0, 0.0); }
  let reach = a_width.w * 0.5 + 1.0;
  let c = mix(ca, cb, end);
  let s = mix(sa, sb, end) + vec2<f32>(-dir.y, dir.x) * side * reach;
  out.clip = vec4<f32>(s / half_view * c.w, c.z, c.w);
  out.across = side * reach;
  return out;
}

@fragment
fn segment_fs(in: SegmentOut) -> @location(0) vec4<f32> {
  let period = in.shape.y + in.shape.z;
  if (in.shape.z > 0.0 && (in.along - floor(in.along / period) * period) > in.shape.y) { discard; }
  let cover = clamp(in.shape.x + 0.5 - abs(in.across), 0.0, 1.0);
  return vec4<f32>(in.color.rgb, in.color.a * cover);
}

// ---- Round points of a fixed size on screen ----

struct PointOut {
  @builtin(position) clip: vec4<f32>,
  @location(0) color: vec4<f32>,
  @location(1) uv: vec2<f32>,
}

@vertex
fn point_vs(@builtin(vertex_index) vi: u32, @location(0) pos_size: vec4<f32>, @location(1) color: vec4<f32>) -> PointOut {
  let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u)) * 2.0 - 1.0;
  var clip = g.view_proj * nearer(pos_size.xyz);
  clip = vec4<f32>(clip.xy + corner * pos_size.w / g.viewport.xy * clip.w, clip.zw);
  return PointOut(clip, color, corner);
}

@fragment
fn point_fs(in: PointOut) -> @location(0) vec4<f32> {
  let d = length(in.uv);
  if (d > 1.0) { discard; }
  return vec4<f32>(in.color.rgb, in.color.a * smoothstep(1.0, 0.8, d));
}
