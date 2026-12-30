const CONTOUR_LINE_TOP: f32 = 0.11;
const CONTOUR_LINE_SIDE: f32 = 0.20;
const CONTOUR_NEAR_TOP: f32 = 1.75;
const CONTOUR_NEAR_SIDE: f32 = 2.5;
const CONTOUR_NEAR_STRENGTH: f32 = 0.06;
struct Parameters {
    rect: vec4<f32>,
    extent: vec4<f32>,
    tint: vec4<f32>,
    optics: vec4<f32>,
    capture: vec4<f32>,
    kernel: array<vec4<f32>, 65>,
};
@group(0) @binding(0) var<uniform> p: Parameters;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

fn clip_position(position: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(position.x * 2.0 / p.extent.x - 1.0,
        1.0 - position.y * 2.0 / p.extent.y, 0.0, 1.0);
}
@vertex fn blur_vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corners = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
        vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    // The scissor keeps what is needed, whatever the size of the image.
    return vec4<f32>(corners[index] * 2.0 - 1.0, 0.0, 1.0);
}
@vertex fn glass_vertex(@location(0) position: vec4<f32>) -> @builtin(position) vec4<f32> {
    return clip_position(position.xy);
}
fn blur(position: vec2<f32>, axis: vec2<f32>) -> vec4<f32> {
    // Keep reciprocal work outside the tap loop on native shader backends.
    let inverse_extent = 1.0 / vec2<f32>(textureDimensions(source));
    var result = vec4<f32>(0.0);
    for (var i = 0u; i < u32(p.optics.w); i += 1u) {
        let sample_position = position + axis * p.kernel[i].x;
        result += textureSampleLevel(source, linear_sampler, sample_position * inverse_extent, 0.0) * p.kernel[i].y;
    }
    return result;
}
// The mean of the pixels that one of a smaller image stands for.
@fragment fn reduce(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let inverse_extent = 1.0 / vec2<f32>(textureDimensions(source));
    let reduction = p.optics.x;
    let middle = position.xy * reduction;
    let offset = reduction * 0.25;
    var result = vec4<f32>(0.0);
    for (var i = 0u; i < 4u; i += 1u) {
        let side = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
        result += textureSampleLevel(source, linear_sampler, (middle + side * offset) * inverse_extent, 0.0);
    }
    return result * 0.25;
}
@fragment fn horizontal(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return blur(position.xy, vec2(1.0, 0.0));
}
@fragment fn vertical(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return blur(position.xy, vec2(0.0, 1.0));
}
// Signed inward distance and inward normal, matching core::glass_edge.
fn edge(position: vec2<f32>) -> vec3<f32> {
    let half_size = p.rect.zw * 0.5;
    let radius = clamp(p.extent.w, 0.0, min(half_size.x, half_size.y));
    let local = position - p.rect.xy - half_size;
    let q = abs(local) - half_size + radius;
    let signs = select(vec2(-1.0), vec2(1.0), local >= vec2(0.0));
    if (q.x > 0.0 && q.y > 0.0) {
        return vec3(radius - length(q), -signs * normalize(q));
    }
    if (q.x > q.y) { return vec3(radius - q.x, -signs.x, 0.0); }
    return vec3(radius - q.y, 0.0, -signs.y);
}
fn coverage(position: vec2<f32>) -> f32 {
    return clamp(edge(position).x + 0.5, 0.0, 1.0) * p.optics.z;
}
@fragment fn erase(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4(0.0, 0.0, 0.0, coverage(position.xy));
}
fn specular_lobe(cosine: f32) -> f32 {
    let x = clamp(cosine, 0.0, 1.0);
    let x2 = x * x;
    let x4 = x2 * x2;
    let x8 = x4 * x4;
    return x8;
}
@fragment fn glass(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let e = edge(position.xy);
    let scale = p.extent.z;
    let bezel = max(0.0, min(clamp(p.extent.w * 1.5, 16.0 * scale, 24.0 * scale), min(p.rect.z, p.rect.w) * 0.35));
    var sample_position = position.xy;
    if (bezel > 0.0 && e.x >= 0.0 && e.x < bezel) {
        let t = clamp(1.0 - e.x / bezel, 0.0, 0.98);
        let sin_i = t * t;
        let cos_i = sqrt(1.0 - sin_i * sin_i);
        let sin_t = sin_i / 1.5;
        let cos_t = sqrt(1.0 - sin_t * sin_t);
        let tangent = (sin_i * cos_t - cos_i * sin_t) / (cos_i * cos_t + sin_i * sin_t);
        let thickness = min(bezel, 12.0 * scale);
        sample_position += e.yz * min(tangent * thickness * 1.65, thickness * 1.4) * p.optics.y;
    }
    let background = textureSampleLevel(source, linear_sampler, sample_position / (vec2<f32>(textureDimensions(source)) * p.optics.x), 0.0);
    // Match core::glass_material: more of the color shows than of the shape.
    let through = 1.0 - p.tint.a;
    let vivid = max(through, min(0.5, 3.0 * through));
    let gray = vec3(dot(background.rgb, vec3(0.2126, 0.7152, 0.0722)));
    let alpha = p.tint.a + background.a * through;
    let color = p.tint.rgb * p.tint.a + gray * through + (background.rgb - gray) * vivid;
    var material = vec4(clamp(color, vec3(0.0), vec3(alpha)), alpha);
    let reflection_t = clamp(1.0 - max(e.x, 0.0) / max(bezel, 0.0001), 0.0, 1.0);
    let normal_xy = reflection_t * reflection_t;
    let normal_z = sqrt(max(1.0 - normal_xy * normal_xy, 0.0));
    let direction = clamp(dot(e.yz, vec2(0.6, 0.8)), -1.0, 1.0);
    let key = specular_lobe(direction * normal_xy * 0.85 + normal_z * 0.5267827);
    let fill = specular_lobe(-direction * normal_xy * 0.94 + normal_z * 0.34117445);
    let grazing = 1.0 - normal_z;
    let grazing2 = grazing * grazing;
    let fresnel = grazing2 * grazing2 * grazing;
    // Match core::glass_surface_reflection: dark sides and finer bright horizontal rims.
    let surface = (0.012 * fresnel + (0.16 * key + 0.06 * fill) * normal_xy) * e.z * e.z;
    let side = e.y * e.y;
    let near_width = max(0.0001, min((CONTOUR_NEAR_TOP + (CONTOUR_NEAR_SIDE - CONTOUR_NEAR_TOP) * side) * scale, bezel));
    let opacity = CONTOUR_LINE_TOP + (CONTOUR_LINE_SIDE - CONTOUR_LINE_TOP) * side + 0.015 * max(-e.z, 0.0);
    let near = clamp(1.0 - max(e.x, 0.0) / near_width, 0.0, 1.0);
    let near_shadow = CONTOUR_NEAR_STRENGTH * near * near * (3.0 - 2.0 * near);
    let top_pixels = max(floor(scale * 0.5 + 0.5), 1.0);
    let side_pixels = max(max(floor(scale + 0.5), top_pixels + 1.0) - 1.0, 1.0);
    let line_width = min(top_pixels + (side_pixels - top_pixels) * side, bezel);
    let line = clamp(line_width - max(e.x, 0.0) + 0.5, 0.0, 1.0);
    // Same narrow light and strength, translated one device pixel inward.
    let rim_width = max(0.0001, min((1.25 + 0.50 * side) * scale, bezel * 0.10));
    let rim_distance = e.x - 1.0;
    let rim_entry = clamp(rim_distance + 0.5, 0.0, 1.0);
    let rim_fade = clamp(1.0 - max(rim_distance, 0.0) / rim_width, 0.0, 1.0);
    let rim_light = (0.34 - 0.06 * max(-e.z, 0.0)) * e.z * e.z
        * rim_fade * rim_fade * (3.0 - 2.0 * rim_fade) * rim_entry;
    let shadow = vec4(0.0, 0.0, 0.0, 1.0);
    material += (shadow - material) * near_shadow * p.optics.y;
    material += (vec4(1.0) - material) * (surface + rim_light) * p.optics.y;
    material += (shadow - material) * opacity * line * p.optics.y;
    return material * coverage(position.xy);
}
