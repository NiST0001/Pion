// SPDX-License-Identifier: MIT
// Shared current-frame Wall / Lower / Topbar / Foreground atlas coordinates.
alias LensSourceBand = u32;
const SOURCE_WALL: LensSourceBand = 0u;
const SOURCE_LOWER: LensSourceBand = 1u;
const SOURCE_TOPBAR: LensSourceBand = 2u;
const SOURCE_FOREGROUND: LensSourceBand = 4u;

fn lens_band_crop(band: LensSourceBand) -> vec4u {
    if (band == SOURCE_FOREGROUND) { return lens_source.foreground_crop; }
    return select(lens_source.crop, lens_source.topbar_crop, band == SOURCE_TOPBAR);
}
fn lens_band_offset(band: LensSourceBand) -> i32 {
    if (band == SOURCE_FOREGROUND) { return i32(lens_source.crop.w + lens_source.topbar_crop.w); }
    return select(0, i32(lens_source.crop.w), band == SOURCE_TOPBAR);
}
fn lens_band_layer(mask: u32, band: LensSourceBand) -> i32 {
    return i32(countOneBits(mask & (band - 1u)));
}

fn lens_background_texel(p: vec2i, band: LensSourceBand) -> vec3f {
    if (band != SOURCE_WALL) {
        let crop = lens_band_crop(band);
        let q = p - vec2i(crop.xy);
        if (all(q >= vec2i(0)) && all(q < vec2i(crop.zw))) {
            let offset = lens_band_offset(band);
            return textureLoad(composer_crop, q + vec2i(0, offset), 0).rgb;
        }
    }
    return textureLoad(raster_background, p, 0).rgb;
}

// Raster positions use integer pixel centers. Clamp at the viewport, never at
// the crop boundary: each texel chooses independently before interpolation.
fn lens_raster_background(p: vec2f, band: LensSourceBand) -> vec3f {
    let hi = vec2i(textureDimensions(raster_background)) - vec2i(1);
    let base = vec2i(floor(p));
    let f = fract(p);
    let a = lens_background_texel(base, band);
    if (all(f == vec2f(0.0))) { return a; }
    let b = lens_background_texel(min(base + vec2i(1, 0), hi), band);
    let c = lens_background_texel(min(base + vec2i(0, 1), hi), band);
    let d = lens_background_texel(min(base + vec2i(1, 1), hi), band);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Wallpaper-only lookup for direct/rear paths and T taps without replay.
fn lens_background(p: vec2f) -> vec3f {
    let lens_input = lens_source.base;
    if (lens_input.y != 0u && lens_input.y != 7u) { return lens_raster_background(p,SOURCE_WALL); }
    if (lens_input.w != 0u) { return media_sample_position(p); }
    return lens_raster_background(p, SOURCE_WALL);
}

fn lens_transmission_background(p: vec2f, size: vec2f, band: LensSourceBand) -> vec3f {
    if (band != SOURCE_WALL) { return lens_raster_background(clamp(p, vec2f(0.0), size - 1.0), band); }
    return lens_background(p);
}
