// SPDX-License-Identifier: MIT
// Backdrop pyramid for transmission (also used for wallpaper-only rear W).
// Neither optics nor foreground light output feeds these passes.
// The host explicitly selects wallpaper-only or admitted replay seeding.
override FROST_REPLAY_SOURCE: bool = false;
struct FrostUniforms {
    viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u,
    reserved0: array<vec4u,2>, quality: vec4f, reserved1: vec4u,
    post: vec4f, glass_optics: vec4f, reserved2: vec4f,
}
struct LensInput { base: vec4u, crop: vec4u, topbar_crop: vec4u, foreground_crop: vec4u, composer_clip: vec4f }
@group(0) @binding(0) var<uniform> u: FrostUniforms;
@group(0) @binding(1) var<uniform> lens_source: LensInput;
@group(0) @binding(2) var raster_background: texture_2d<f32>;
@group(0) @binding(3) var out_scene: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(4) var composer_crop: texture_2d<f32>;
@group(0) @binding(5) var in_scene: texture_2d_array<f32>;
@group(0) @binding(7) var frost_linear: sampler;

fn frost_media_texel(p: vec2i) -> vec3f {
    // The sRGB texture decodes RGB to linear before premultiplication.
    let rgba = textureLoad(raster_background, p, 0);
    return rgba.rgb * rgba.a;
}

const FROST_COVER_TAPS = 33u;
struct CoverAxis { lo: f32, hi: f32, inv_width: f32, first: i32, count: u32, exact: bool }
struct CoverTap { index: i32, weight: f32 }

fn frost_cover_axis(lo: f32, hi: f32) -> CoverAxis {
    let first = i32(floor(lo));
    let cells = u32(i32(ceil(hi)) - first);
    return CoverAxis(lo, hi, 1.0 / (hi - lo), first, min(cells, FROST_COVER_TAPS), cells <= FROST_COVER_TAPS);
}

fn frost_cover_tap(axis: CoverAxis, tap: u32) -> CoverTap {
    if (axis.exact) {
        let i = axis.first + i32(tap);
        let overlap = min(axis.hi, f32(i + 1)) - max(axis.lo, f32(i));
        return CoverTap(i, max(0.0, overlap) * axis.inv_width);
    }
    // Extreme covers: one point per equal-width stratum, including the full
    // footprint's extent. The cap preserves DC but sub-stratum detail can alias.
    let w = 1.0 / f32(FROST_COVER_TAPS);
    let p = mix(axis.lo, axis.hi, (f32(tap) + 0.5) * w);
    return CoverTap(i32(floor(p)), w);
}

fn frost_cover_box(pixel: vec2i, view: vec2f, source: vec2f, span: f32) -> vec3f {
    // Texel-boundary coordinates. Adjacent raster footprints share their border;
    // clamp only to guard float rounding at the finite centered cover boundary.
    let p = vec2f(pixel) - view * 0.5;
    let lo = clamp(p * span + source * 0.5, vec2f(0.0), source);
    let hi = clamp((p + 1.0) * span + source * 0.5, vec2f(0.0), source);
    let x = frost_cover_axis(lo.x, hi.x);
    let y = frost_cover_axis(lo.y, hi.y);
    let last = vec2i(source) - 1;
    var rgb = vec3f(0.0);
    // Exact area overlap through 32 source px/raster px at any phase, and
    // wherever <=33 cells overlap an axis. At most 33x33 loads per raster site.
    for (var j = 0u; j < y.count; j++) {
        let b = frost_cover_tap(y, j);
        for (var i = 0u; i < x.count; i++) {
            let a = frost_cover_tap(x, i);
            let rgb_texel = frost_media_texel(min(vec2i(a.index, b.index), last));
            rgb += rgb_texel * (a.weight * b.weight);
        }
    }
    return rgb;
}

fn frost_source_pixel(pixel: vec2i, view: vec2f, dimensions: vec2u, cover_scale: f32) -> vec3f {
    if (lens_source.base.w == 0u || lens_source.base.y != 0u) {
        return textureLoad(raster_background, pixel, 0).rgb;
    }
    if (all(dimensions == vec2u(view))) {
        return frost_media_texel(pixel);
    }
    let source = vec2f(dimensions);
    if (cover_scale < 1.0) {
        let span = source / view;
        return frost_cover_box(pixel, view, source, min(span.x, span.y));
    }
    // Preserve straight-alpha interpolation for 1:1 and magnified cover.
    let hi = vec2i(dimensions) - 1;
    let p = clamp((vec2f(pixel) + 0.5 - view * 0.5) / cover_scale + source * 0.5 - 0.5,
        vec2f(0.0), vec2f(hi));
    let i = vec2i(floor(p));
    let f = fract(p);
    let a = textureLoad(raster_background, i, 0);
    let b = textureLoad(raster_background, min(i + vec2i(1, 0), hi), 0);
    let c = textureLoad(raster_background, min(i + vec2i(0, 1), hi), 0);
    let d = textureLoad(raster_background, min(i + 1, hi), 0);
    let rgba = mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    return rgba.rgb * rgba.a;
}

struct BinomialTaps { low: vec2f, high: vec2f }

fn frost_binomial(p: vec2f, src: vec2u, dst: vec2u) -> BinomialTaps {
    // Interpolate [1,2,1]/4 at p. Group its four positive weights
    // [(1-f), (2-f), (1+f), f]/4 into two bilinear taps with group sums
    // (3-2f)/4 and (1+2f)/4. The binomial has fixed variance 0.5, plus
    // f*(1-f) from interpolation. The half phase recovers p ± 0.75 exactly.
    let reduced = src > dst;
    let odd = select(vec2u(0u), src % 2u, reduced) != vec2u(0u);
    if (!any(odd)) {
        let off = select(vec2f(0.0), vec2f(0.75), reduced);
        return BinomialTaps(p - off, p + off);
    }
    let i = floor(p);
    let f = p - i;
    let a = i - (1.0 - f) / (3.0 - 2.0 * f);
    let b = i + 1.0 + f / (1.0 + 2.0 * f);
    // Reflect the halo at an odd-size reduction boundary so an alternating
    // signal stays alternating through the halo. Keep even 2:1 clamp intact.
    let last = vec2f(src - 1u);
    let low = select(a, abs(a), odd);
    let high = select(b, min(b, 2.0 * last - b), odd);
    return BinomialTaps(select(p, low, reduced), select(p, high, reduced));
}

fn frost_filter(a: vec3f, b: vec3f, c: vec3f, d: vec3f,
        p: vec2f, reduced: vec2<bool>) -> vec3f {
    let w = select(vec2f(0.5), (1.0 + 2.0 * fract(p)) * 0.25, reduced);
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

// 8x4 outputs at <=2:1 seed scale. floor(p) advances by at most 14x6
// within a group. Its support is [floor(p)-1, floor(p)+2], hence 18x10.
// Decode and integrate cover once per staged raster site. Across
// 32 lanes this caps minified loads at 6*33*33 per lane even for a tiny view.
var<workgroup> frost_tile: array<vec3f, 180>;

fn frost_tile_sample(p: vec2f, lo: vec2i, hi: vec2i) -> vec3f {
    let local = clamp(p, vec2f(lo), vec2f(hi)) - vec2f(lo);
    let i = vec2u(floor(local));
    let j = min(i + 1u, vec2u(hi - lo));
    let f = fract(local);
    return mix(
        mix(frost_tile[i.y * 18u + i.x], frost_tile[i.y * 18u + j.x], f.x),
        mix(frost_tile[j.y * 18u + i.x], frost_tile[j.y * 18u + j.x], f.x), f.y);
}

@compute @workgroup_size(8, 4)
fn frost_seed(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) group: vec3u,
        @builtin(local_invocation_index) lane: u32) {
    let dst = textureDimensions(out_scene);
    let src = u.viewport.xy;
    let view = vec2f(src);
    let dimensions = textureDimensions(raster_background);
    let ratio = view / vec2f(dst);
    let cover = view / vec2f(dimensions);
    let cover_scale = max(cover.x, cover.y);
    let reduced = src > dst;
    let halo = select(vec2i(0), vec2i(1), reduced);
    let origin = group.xy * vec2u(8u, 4u);
    let last = min(origin + vec2u(7u, 3u), dst - 1u);
    let lo = max(vec2i(0), vec2i(floor((vec2f(origin) + 0.5) * ratio - 0.5)) - halo);
    let hi = min(vec2i(src) - 1, vec2i(floor((vec2f(last) + 0.5) * ratio - 0.5)) + 2 * halo);
    let extent = vec2u(hi - lo + 1);
    // Host admission supplies viewport-matched opaque replay bands.
    // Wallpaper seeding ignores the dummy atlas at every size.
    let lower = lens_source.crop;
    let bar = lens_source.topbar_crop;
    let foreground = lens_source.foreground_crop;
    let atlas_size = vec2u(max(max(lower.z, bar.z), foreground.z), lower.w + bar.w + foreground.w);
    let use_atlas = FROST_REPLAY_SOURCE && lens_source.base.w != 0u && all(dimensions == src) &&
        all(textureDimensions(composer_crop) == atlas_size);
    // Array layers follow the mask's set bits: Lower=1, Topbar=2, Foreground=4.
    let mask = u32(u.glass_optics.w);
    var remaining = mask;
    for (var layer = 0u; layer < group.z; layer++) { remaining &= remaining - 1u; }
    let band = remaining & (0u - remaining);
    var crop = lower;
    var rows = 0u;
    if (band == 2u) { crop = bar; rows = lower.w; }
    if (band == 4u) { crop = foreground; rows = lower.w + bar.w; }
    let offset = vec2i(0, i32(rows));
    let use_crop = use_atlas && (mask & band) != 0u && all(crop.zw > vec2u(0u)) &&
        all(crop.xy <= src) && all(crop.zw <= src - crop.xy) &&
        all(vec2u(hi) >= crop.xy) && all(vec2u(lo) < crop.xy + crop.zw);
    for (var n = lane; n < extent.x * extent.y; n += 32u) {
        let xy = vec2u(n % extent.x, n / extent.x);
        let p = lo + vec2i(xy);
        let site = xy.y * 18u + xy.x;
        if (use_crop) {
            let q = p - vec2i(crop.xy);
            if (all(q >= vec2i(0)) && all(q < vec2i(crop.zw))) {
                frost_tile[site] = textureLoad(composer_crop, q + offset, 0).rgb;
                continue;
            }
        }
        frost_tile[site] = frost_source_pixel(p, view, dimensions, cover_scale);
    }
    workgroupBarrier();
    if (any(gid.xy >= dst)) { return; }
    let p = (vec2f(gid.xy) + 0.5) * ratio - 0.5;
    let taps = frost_binomial(p, src, dst);
    let a = frost_tile_sample(taps.low, lo, hi);
    let b = frost_tile_sample(vec2f(taps.high.x, taps.low.y), lo, hi);
    let c = frost_tile_sample(vec2f(taps.low.x, taps.high.y), lo, hi);
    let d = frost_tile_sample(taps.high, lo, hi);
    textureStore(out_scene, gid.xy, gid.z, vec4f(frost_filter(a, b, c, d, p, reduced), 1.0));
}

fn frost_input(uv: vec2f, layer: u32) -> vec3f {
    return textureSampleLevel(in_scene, frost_linear, uv, layer, 0.0).rgb;
}

@compute @workgroup_size(8, 8)
fn frost_reduce(@builtin(global_invocation_id) gid: vec3u) {
    let dst = textureDimensions(out_scene);
    if (any(gid.xy >= dst)) { return; }
    let src = textureDimensions(in_scene);
    let uv = (vec2f(gid.xy) + 0.5) / vec2f(dst);
    let p = (vec2f(gid.xy) + 0.5) * (vec2f(src) / vec2f(dst)) - 0.5;
    let taps = frost_binomial(p, src, dst);
    let low = uv + (taps.low - p) / vec2f(src);
    let high = uv + (taps.high - p) / vec2f(src);
    let a = frost_input(low, gid.z);
    let b = frost_input(vec2f(high.x, low.y), gid.z);
    let c = frost_input(vec2f(low.x, high.y), gid.z);
    let d = frost_input(high, gid.z);
    textureStore(out_scene, gid.xy, gid.z, vec4f(frost_filter(a, b, c, d, p, src > dst), 1.0));
}
