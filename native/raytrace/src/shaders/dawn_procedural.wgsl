// SPDX-License-Identifier: MIT
// Full-viewport dawn wallpaper. Draw three vertices into a linear Rgba16Float target.
// The host supplies finite active wallpaper time in seconds; mode is reserved.
// All 32 seed bits come from the active preset, including an explicitly selected zero.
struct Params {
    size: vec2<u32>,
    time: f32,
    mode: u32,
    seed: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}
@group(0) @binding(0) var<uniform> p: Params;

@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let xy = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
}

const WATERLINE: f32 = 0.688;
const SILVER_X: f32 = 0.512;
const EMBER_X: f32 = 0.670;
const TAU: f32 = 6.283185307;
const SILVER: vec3f = vec3f(0.982, 1.0, 1.027);
// The body straddles the grid edge between columns -1 and 0, one row above sea level.
const SUN_ROW: i32 = -1;
const SUN_SEAM: f32 = -0.5; // In fine-cell-center coordinates.
const SUN_PRIMARY_LIGHT: vec3f = vec3f(1.0, 0.48, 0.18);
const SUN_SECONDARY_LIGHT: vec3f = vec3f(0.82, 0.32, 0.09);
// Artist-set source power; air, wet shoreline and wave facets have distinct responses.
const SUN_POWER: f32 = 4.0;
const SUN_AIR_RESPONSE: f32 = 0.048;
const SUN_RIM_RESPONSE: f32 = 0.152;
const SUN_WATER_RESPONSE: f32 = 0.84;
const SUN_WAKE_ROWS: f32 = 11.0;
const SUN_CUTOFF: i32 = 12; // In fine sea pitches.

struct View {
    size: vec2f,
    fine_pitch: f32,
    water_pitch: f32,
    seed: u32,
}

fn cell_hash(cell: vec2i, seed: u32, domain: u32) -> u32 {
    var h = (bitcast<u32>(cell.x) * 0x9e3779b9u) ^ (bitcast<u32>(cell.y) * 0x85ebca6bu)
        ^ (seed * 0xc2b2ae35u) ^ domain;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    return h ^ (h >> 16u);
}

fn unit_hash(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// Independent bit ranges for occupancy, shade and size/offset.
fn cell_pick(cell: vec2i, seed: u32, domain: u32) -> vec3f {
    let h = cell_hash(cell, seed, domain);
    return vec3f(f32(h & 1023u), f32((h >> 10u) & 1023u), f32(h >> 22u)) * (1.0 / 1024.0);
}

fn soft_grain(pt: vec2f, seed: u32) -> f32 {
    let cell = vec2i(floor(pt));
    let f = fract(pt);
    let t = f * f * (3.0 - 2.0 * f);
    let a = unit_hash(cell_hash(cell, seed, 11u));
    let b = unit_hash(cell_hash(cell + vec2i(1, 0), seed, 11u));
    let c = unit_hash(cell_hash(cell + vec2i(0, 1), seed, 11u));
    let d = unit_hash(cell_hash(cell + vec2i(1, 1), seed, 11u));
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y) - 0.5;
}

// Compact, smooth bell: no residual light outside its support.
fn lobe(x: f32) -> f32 {
    let w = max(0.0, 1.0 - x * x);
    return w * w * w;
}

fn light_lobe(q: vec2f, radius: vec2f) -> f32 {
    return lobe(q.x / radius.x) * lobe(q.y / radius.y);
}

// Snap both axes to the framebuffer grid. Light falls off across tiles,
// with uniform coverage through all four corners of each individual face.
fn square_coverage(pixel: vec2f, center: vec2f, side: f32) -> f32 {
    let extent = max(1.0, round(side));
    let lo = round(center - extent * 0.5);
    let hi = lo + extent;
    return select(0.0, 1.0, all(pixel >= lo) && all(pixel < hi));
}

fn tessera(pixel: vec2f, cell: vec2i, pitch: f32) -> f32 {
    let radius = 0.5 * (pitch - min(pitch * 0.34, clamp(pitch * 0.1, 1.4, 2.0)));
    return square_coverage(pixel, (vec2f(cell) + 0.5) * pitch, 2.0 * radius);
}

fn graphite(pixel: vec2f, uv: vec2f, view: View, scale: f32) -> vec3f {
    let cloud = soft_grain(pixel / max(24.0, 190.0 * scale), view.seed);
    let tooth = unit_hash(cell_hash(vec2i(pixel), view.seed, 13u)) - 0.5;
    let shade = 11.3 + 2.65 * cloud + 0.83 * tooth
        + 1.65 * lobe((uv.y - 0.39) / 0.71) - 1.38 * lobe((uv.y - 0.82) / 0.16);
    return shade * vec3f(1.028, 1.0, 0.975);
}

fn ribbon_slope(x: f32) -> f32 {
    // A stepped bend followed by a flattening shelf of fine silver fragments.
    return 0.145 + 0.51 * x + 0.104 * smoothstep(0.12, 0.32, x);
}

fn ribbon_axis(x: f32) -> f32 {
    return ribbon_slope(x) + 0.0045 * sin(91.0 * x + 0.8) + 0.0035 * sin(209.0 * x);
}

fn ribbon_profile(x: f32, offset_y: f32) -> vec2f {
    let width = (0.054 + 0.029 * lobe((x - 0.192) / 0.19)
        - 0.030 * smoothstep(0.24, 0.58, x)) * (1.0 + 0.10 * sin(61.0 * x));
    let rise = 0.35 * smoothstep(0.028, 0.126, x) + 0.65 * smoothstep(0.115, 0.205, x);
    let taper = 1.0 - smoothstep(0.208, 0.586, x);
    let z = offset_y / width;
    return rise * taper * vec2f(lobe(z + 0.075), lobe(z * 0.56 - 0.04));
}

// Slow waves of light travel through tile centers while all geometry stays fixed.
fn ribbon_tile_light(coverage: f32, level: f32, center: vec2f) -> f32 {
    if coverage == 0.0 { return 0.0; }
    let phase = TAU * fract(vec2f(4.0, 2.0) * scene_turn());
    let drift = sin(TAU * dot(center, vec2f(1.95, 0.80)) - phase.x);
    let return_light = sin(TAU * (dot(center, vec2f(-0.95, 2.4)) + 0.21) - phase.y);
    return coverage * level * (1.0 + 0.19 * drift + 0.06 * return_light);
}

// At most one face owns a pixel. A missing parent is subdivided, preserving
// dark grout; the coarser tiers retire first on the trailing end of the shelf.
fn ribbon(pixel: vec2f, uv: vec2f, view: View) -> f32 {
    if uv.x < 0.028 - 2.0 * view.fine_pitch / view.size.x
        || uv.x > 0.586 + 2.0 * view.fine_pitch / view.size.x {
        return 0.0;
    }
    // Conservative over both the analytic shelf and the largest cell's reach.
    let guard = view.fine_pitch * (2.0 / view.size.y + 4.4 / view.size.x);
    if abs(uv.y - ribbon_slope(uv.x)) > 0.178 + guard { return 0.0; }
    let dy = uv.y - ribbon_axis(uv.x);
    let band_uv = ribbon_profile(uv.x, dy);
    let grit_pitch = round(view.fine_pitch * 1.7);
    let chip = vec2i(floor(pixel / grit_pitch));
    let pick = cell_pick(chip, view.seed, 89u);
    let spray = select(0.0, square_coverage(pixel, (vec2f(chip) + 0.5) * grit_pitch, grit_pitch * 0.38)
        * mix(14.0, 67.0, pick.y), pick.x < 0.022 * lobe((uv.x - 0.26) / 0.31) * lobe(dy / 0.17));
    let air = dot(vec2f(2.0, 1.1), band_uv) + spray;
    // Tiny silver faces share a narrow highlight running through the middle of the shelf.
    let vein = lobe((dy - 0.010) / 0.042) * lobe((uv.x - 0.22) / 0.20);
    let grain = vec2i(floor(pixel / view.fine_pitch));
    let sparkle = tessera(pixel, grain, view.fine_pitch) * vein
        * mix(3.0, 46.0, unit_hash(cell_hash(grain, view.seed, 91u)));
    let coarse = 4.0 * view.fine_pitch;
    let ci = vec2i(floor(pixel / coarse));
    let cp = (vec2f(ci) + 0.5) * coarse / view.size;
    let cg = smoothstep(0.080, 0.125, cp.x) * (1.0 - smoothstep(0.267, 0.337, cp.x));
    if cg > 0.0 {
        let band = ribbon_profile(cp.x, cp.y - ribbon_axis(cp.x));
        let r = cell_pick(ci, view.seed, 19u);
        if r.x < cg * (0.28 * band.x + 0.07 * band.y) {
            let level = (6.0 + 58.0 * band.x) * mix(0.33, 1.0, r.y) + sparkle;
            return air + ribbon_tile_light(tessera(pixel, ci, coarse), level, cp);
        }
    }
    let middle = 2.0 * view.fine_pitch;
    let mi = vec2i(floor(pixel / middle));
    let mp = (vec2f(mi) + 0.5) * middle / view.size;
    if mp.x < 0.49 {
        let band = ribbon_profile(mp.x, mp.y - ribbon_axis(mp.x));
        let r = cell_pick(mi, view.seed, 23u);
        let keep = (1.0 - smoothstep(0.302, 0.49, mp.x)) * (0.56 * band.x + 0.28 * band.y);
        if r.x < keep {
            let level = (4.0 + 55.0 * band.x + 7.0 * band.y) * mix(0.24, 1.04, r.y) + sparkle;
            return air + ribbon_tile_light(tessera(pixel, mi, middle), level, mp);
        }
    }
    let fi = vec2i(floor(pixel / view.fine_pitch));
    let fp = (vec2f(fi) + 0.5) * view.fine_pitch;
    let fu = fp / view.size;
    let band = ribbon_profile(fu.x, fu.y - ribbon_axis(fu.x));
    let r = cell_pick(fi, view.seed, 29u);
    if r.x >= 0.24 * band.x + 0.68 * band.y { return air; }
    let radius = view.fine_pitch * mix(0.19, 0.405, r.z) * (1.0 - 0.18 * smoothstep(0.32, 0.56, fu.x));
    let level = (3.0 + 36.0 * band.x + 16.0 * band.y) * mix(0.23, 1.10, r.y) + sparkle;
    return air + ribbon_tile_light(square_coverage(pixel, fp, 2.0 * radius), level, fu);
}

fn far_cloud_density(uv: vec2f) -> f32 {
    let x = (uv.x - 0.748) / 0.104;
    let ridge = 0.334 + 0.013 * x + 0.008 * sin(3.2 * x + 0.42);
    let bank = lobe(x) * lobe((uv.y - ridge) / 0.039);
    let tail = light_lobe(uv - vec2f(0.820, 0.357), vec2f(0.062, 0.027));
    return max(bank, 0.60 * tail);
}

// A thinner bank balances the diagonal cloud, below the top navigation.
fn far_cloud(pixel: vec2f, uv: vec2f, view: View) -> f32 {
    if uv.x < 0.62 || uv.x > 0.89 || uv.y < 0.27 || uv.y > 0.43 { return 0.0; }
    let pitch = view.fine_pitch;
    let parent = vec2i(floor(pixel / (2.0 * pitch)));
    let parent_uv = (vec2f(parent) + 0.5) * (2.0 * pitch) / view.size;
    let bank = far_cloud_density(parent_uv);
    let slab = cell_pick(parent, view.seed, 139u);
    if slab.x < 0.49 * bank {
        let face = tessera(pixel, parent, 2.0 * pitch);
        return ribbon_tile_light(face, bank * mix(11.0, 26.0, slab.y), parent_uv);
    }
    let cell = vec2i(floor(pixel / pitch));
    let center = (vec2f(cell) + 0.5) * pitch;
    let tile_uv = center / view.size;
    let veil = far_cloud_density(tile_uv);
    let speck = cell_pick(cell, view.seed, 149u);
    if speck.x >= 0.81 * veil { return 0.0; }
    let face = square_coverage(pixel, center, pitch * mix(0.33, 0.84, speck.z));
    return ribbon_tile_light(face, veil * mix(9.0, 30.0, speck.y), tile_uv);
}

fn stars(pixel: vec2f, uv: vec2f, view: View) -> f32 {
    if uv.y < 0.076 || uv.y > 0.555 { return 0.0; }
    let grid = vec2f(23.0, 12.0);
    let cell = vec2i(floor(uv * grid));
    let pick = cell_pick(cell, view.seed, 151u);
    if pick.x > 0.33 { return 0.0; }
    let jitter = vec2f(0.19) + 0.62 * pick.yz;
    let point = (vec2f(cell) + jitter) / grid;
    if point.y < 0.076 || point.y > 0.555 { return 0.0; }
    let spark = unit_hash(cell_hash(cell, view.seed, 157u));
    let side = min(view.fine_pitch * mix(0.19, 0.50, spark * spark),
        0.30 * min(view.size.x / grid.x, view.size.y / grid.y));
    let face = square_coverage(pixel, point * view.size, side);
    if face == 0.0 { return 0.0; }
    let below = 1.0 - smoothstep(0.34, 0.555, point.y);
    let cloud = max(far_cloud_density(point), ribbon_profile(point.x, point.y - ribbon_axis(point.x)).x);
    return face * below * (1.0 - 0.88 * cloud) * mix(10.0, 91.0, spark * spark * spark);
}

struct SeaTile {
    cell: vec2i,
    center: vec2f,
}

// Fine cell (0, 0) anchors the warm shoreline. Both backing scales share these grid edges.
fn sea_tile(pixel: vec2f, grid_origin: vec2f, pitch: f32) -> SeaTile {
    let cell = vec2i(floor((pixel - grid_origin) / pitch));
    return SeaTile(cell, grid_origin + (vec2f(cell) + 0.5) * pitch);
}

// Whole-pixel insets preserve the pitch's parity and leave grout on every edge.
fn sea_side(pitch: f32, fraction: f32) -> f32 {
    let inset = clamp(round((1.0 - fraction) * pitch * 0.5), 1.0, floor((pitch - 1.0) * 0.5));
    return pitch - 2.0 * inset;
}

struct SeaBacking {
    tile: SeaTile,
    pitch: f32,
    keep_parent: bool,
}

fn sea_backing(pixel: vec2f, grid_origin: vec2f, fine: SeaTile, view: View) -> SeaBacking {
    let parent_pitch = 2.0 * view.water_pitch;
    let parent = sea_tile(pixel, grid_origin, parent_pitch);
    // Either keep the parent face or subdivide into four fine tiles for both kinds of light.
    if cell_pick(parent.cell, view.seed, 103u).x < 0.31 {
        return SeaBacking(parent, parent_pitch, true);
    }
    return SeaBacking(fine, view.water_pitch, false);
}

fn shore_relief(u: f32) -> f32 {
    return 0.023 * lobe((u - 0.230) / 0.067)
        + 0.014 * lobe((u - 0.420) / 0.046)
        + 0.025 * lobe((u - 0.870) / 0.074);
}

fn shore_row(relief: f32, view: View) -> i32 {
    return -i32(round(relief * view.size.y / view.water_pitch));
}

// Both components of the wet rim share a square face; vary light per cell
// and keep a dark seam rather than drawing a continuous rectangular strip.
fn shore_coverage(pixel: vec2f, center: vec2f, pitch: f32, pick: vec3f) -> vec2f {
    let seam = smoothstep(0.06, 0.25, pick.x);
    let side = sea_side(pitch, mix(0.49, 0.82, pick.z));
    let face = square_coverage(pixel, center, side);
    return face * vec2f(mix(0.13, 1.0, seam), seam);
}

fn shore(pixel: vec2f, view: View, tile: SeaTile, relief: f32, rim_row: i32) -> f32 {
    if tile.cell.y <= rim_row || tile.cell.y > 0 { return 0.0; }
    // The shoal body stays put beneath the animated bright edge.
    let pitch = view.water_pitch;
    let depth = f32(tile.cell.y - rim_row) * pitch;
    let stone = cell_pick(tile.cell, view.seed, 101u);
    let fall = 1.0 - smoothstep(0.0, relief * view.size.y + pitch, depth);
    return square_coverage(pixel, tile.center, sea_side(pitch, mix(0.48, 0.86, stone.x)))
        * fall * (16.0 + 61.0 * stone.y) * smoothstep(0.0, 0.016, relief);
}

fn shore_rim(pixel: vec2f, view: View, tile: SeaTile, u: f32, relief: f32, rim_row: i32) -> vec3f {
    let pitch = view.water_pitch;
    let pick = cell_pick(vec2i(tile.cell.x, rim_row), view.seed, 31u);
    let cover = shore_coverage(pixel, tile.center, pitch, pick);
    let run = smoothstep(-0.93, 0.98, sin(30.0 * u + 0.8 * sin(14.0 * u + 0.2))
        + 0.44 * sin(91.0 * u - 1.1));
    let ember = lobe((u - EMBER_X) / 0.037);
    let light = (18.0 + 45.0 * run + 63.0 * (relief / 0.025) + 59.0 * lobe((u - 0.50) / 0.33))
        * mix(0.68, 1.16, pick.y) * (1.0 - 0.32 * ember);
    let silver_x = u - (SILVER_X + 0.018);
    let crest = lobe(silver_x / 0.107);
    let core = lobe(silver_x / 0.049);
    let edge_light = crest * 43.0 + 27.0 * core;
    let face_light = crest * mix(51.0, 99.0, pick.y) + core * 58.0;
    return SILVER * (light * max(0.58 * cover.x, cover.y) + max(cover.x * edge_light, cover.y * face_light));
}

// Preserve the local silver shelf at the waterline and below it; the wider
// air layer uses its own grid.
const SILVER_POOL_EXTENT: vec3f = vec3f(0.156, 0.110, 0.063);

fn pool_field(q: vec2f) -> f32 {
    let sky = q.y < 0.0;
    let extent = SILVER_POOL_EXTENT;
    let depth = abs(q.y) / select(extent.z, extent.y, sky);
    if depth >= 1.0 { return 0.0; }

    let span = extent.x * select(mix(0.82, 0.34, depth), mix(1.0, 0.67, depth), sky);
    let x = q.x + 0.20 * max(0.0, -q.y);
    let shoulder = lobe(x / span) * lobe(depth);
    let inner = lobe(x / (0.53 * span)) * lobe(depth / 0.76);
    let hot = lobe(x / (0.28 * span)) * lobe(depth / 0.39);
    return 25.0 * shoulder + 21.0 * inner + 16.0 * hot;
}

fn pool_tiles(pixel: vec2f, grid_origin: vec2f, fine: SeaTile, lamp_origin: vec2f, view: View) -> f32 {
    let backing = sea_backing(pixel, grid_origin, fine, view);
    let tile = backing.tile;
    let field = pool_field((tile.center - lamp_origin) / view.size);
    if field <= 0.0 { return 0.0; }

    let face = mix(0.77, 1.0, square_coverage(pixel, tile.center, sea_side(backing.pitch, 0.74)));
    let bias = unit_hash(cell_hash(tile.cell, view.seed, select(60u, 59u, backing.keep_parent)));
    return field * face * mix(0.73, 1.19, bias);
}

struct Mist {
    silver_codes: f32,
    scatter: vec3f, // Linear sunlight scattered by this cell.
}

// Mist tiles fill the coarse cells edge to edge. Sample density and sunlight
// at the same center, so scattered light also reaches the full tile.
fn silver_mist(pixel: vec2f, grid_origin: vec2f, view: View) -> Mist {
    let pitch = view.water_pitch;
    let tile = sea_tile(pixel, grid_origin, 2.0 * pitch);
    let u = tile.center.x / view.size.x;
    if u < 0.06 || u > 0.96 { return Mist(0.0, vec3f(0.0)); }
    let rim_y = grid_origin.y + (f32(shore_row(shore_relief(u), view)) + 0.5) * pitch;
    let height = max(0.0, rim_y - tile.center.y) / view.size.y;
    if height >= 0.135 { return Mist(0.0, vec3f(0.0)); }
    let rise = smoothstep(0.06, 0.33, u);
    let fall = 1.0 - smoothstep(0.74, 0.96, u);
    let band = rise * fall * (0.87 + 0.13 * lobe((u - 0.56) / 0.32));
    // Correlated stable noise makes broad banks and smaller wisps; each sample
    // still fills its entire coarse square. Keep the warm source neighborhood quieter.
    let bank = soft_grain(vec2f(u * 10.0, height * 34.0) + vec2f(15.2, 4.7), view.seed ^ 0x61a3u);
    let wisp = soft_grain(vec2f(u * 22.0, height * 82.0) + vec2f(5.9, 12.4), view.seed ^ 0x3badu);
    let drift = mix(0.24, 1.0, smoothstep(0.028, 0.092, abs(u - EMBER_X)));
    let patches = clamp(1.0 + drift * (1.10 * bank + 0.52 * wisp), 0.69, 1.34);
    let top = mix(0.109, 0.135, clamp(0.57 + drift * bank, 0.0, 1.0));
    let depth = 0.62 * lobe(height / top) + 0.38 * lobe(height / 0.029);
    // Leave enough dark space around the nearest orange tiles to retain their color.
    let warm_gap = 1.0 - 0.55 * lobe((u - EMBER_X) / 0.046) * lobe(height / 0.047);
    let density = band * depth * patches;
    let silver = (22.0 + 7.0 * density) * density * warm_gap;
    let offset = (tile.center - grid_origin) / pitch - 0.5;
    let sun_y = offset.y - f32(SUN_ROW);
    var scatter = vec3f(0.0);
    if abs(offset.x - SUN_SEAM) <= f32(SUN_CUTOFF) + 0.5 && abs(sun_y) < f32(SUN_CUTOFF) {
        let irradiance = sun_irradiance(sun_x_offsets(offset.x, pitch), sun_y);
        // Separate the tint from intensity: remove blue and a little green,
        // then restore the same linear luminance before applying mist density.
        let luma = vec3f(0.2126, 0.7152, 0.0722);
        let amber = irradiance * vec3f(1.0, 0.71, 0.25);
        let tint = amber * (dot(irradiance, luma) / max(dot(amber, luma), 1.0e-8));
        scatter = (SUN_POWER * 0.073) * density * tint;
    }
    return Mist(silver, scatter);
}

// Reflected skylight brightens the shallow rim; the silver mist owns the air.
fn wet_horizon_light(pixel: vec2f, tile: SeaTile, view: View, u: f32, rim_row: i32) -> vec3f {
    if u < 0.46 || u > 0.787 { return vec3f(0.0); }
    let across = smoothstep(0.46, 0.528, u) * (1.0 - smoothstep(0.704, 0.787, u));
    let tint = vec3f(0.94, 0.97, 1.0);
    let pitch = view.water_pitch;
    let pick = cell_pick(vec2i(tile.cell.x, rim_row), view.seed, 109u);
    let local = abs(f32(tile.cell.x) - SUN_SEAM);
    let shoulder = mix(0.065, 1.0, smoothstep(5.0, 13.0, local));
    let silver_run = lobe((u - 0.525) / 0.091);
    let face = square_coverage(pixel, tile.center, sea_side(pitch, mix(0.66, 0.93, pick.z)));
    // Light bunches in long segments; a few dark cells break the run.
    let swell = 0.88 + 0.12 * cos((u - 0.581) * 114.0);
    let grit = mix(0.41, 1.0, smoothstep(0.035, 0.21, pick.x));
    return tint * (0.28 + 0.57 * silver_run) * across * shoulder * face
        * swell * grit * mix(0.80, 1.07, pick.y);
}

fn sun_side(pitch: f32) -> f32 {
    return sea_side(pitch, 0.60);
}

fn sun_x_offsets(x: f32, pitch: f32) -> vec2f {
    let half = 0.5 * sun_side(pitch) / pitch;
    return vec2f(x - SUN_SEAM) + vec2f(half, -half);
}

fn sun_attenuation(dx: vec2f, y: f32) -> vec2f {
    // Each lane is an independent r0^2 / max(r^2, r0^2) with a one-pitch core.
    let r2 = dx * dx + vec2f(y * y);
    let falloff = vec2f(1.0) / max(r2, vec2f(1.0));
    // Ease out from 8 to 12 pitches, when the energy is already at or below 1/64 of peak.
    let cutoff2 = f32(SUN_CUTOFF * SUN_CUTOFF);
    return falloff * (vec2f(1.0) - smoothstep(vec2f(64.0), vec2f(cutoff2), r2));
}

fn sun_irradiance(dx: vec2f, y: f32) -> vec3f {
    let weight = sun_attenuation(dx, y);
    return SUN_PRIMARY_LIGHT * weight.x + SUN_SECONDARY_LIGHT * weight.y;
}

fn sun_shore_light(pixel: vec2f, tile: SeaTile, view: View) -> vec3f {
    if tile.cell.y > 0 || tile.cell.y < -8 || abs(f32(tile.cell.x) - SUN_SEAM) > f32(SUN_CUTOFF) {
        return vec3f(0.0);
    }
    let pitch = view.water_pitch;
    let dx = sun_x_offsets(f32(tile.cell.x), pitch);
    let irradiance = sun_irradiance(dx, f32(tile.cell.y - SUN_ROW));
    let horizontal = abs(f32(tile.cell.x) - SUN_SEAM);
    if tile.cell.y == 0 {
        // Reserve pale gold for the core. The wet shoulders reflect a much
        // stronger orange while the neutral sky reflection stays outside it.
        let face = square_coverage(pixel, tile.center, sea_side(pitch, 0.78));
        let cream = 1.0 - smoothstep(0.55, 2.15, horizontal);
        let rim = mix(irradiance * vec3f(1.0, 0.44, 0.19), irradiance.r * vec3f(1.0, 0.83, 0.55), cream);
        let grazing = smoothstep(0.85, 2.9, horizontal) * (1.0 - smoothstep(4.8, 10.5, horizontal));
        return SUN_RIM_RESPONSE * rim * face * (1.0 + 3.65 * grazing);
    }

    // Skimming light spreads along the waterline and loses its reach quickly
    // above it. Sample at tile centers and keep the squares and grout crisp.
    let height = max(0.0, f32(SUN_ROW - tile.cell.y));
    let rise = 1.0 - smoothstep(0.45, 5.4, height);
    let across = lobe(horizontal / mix(10.5, 4.5, smoothstep(0.0, 4.0, height)));
    let lobe_x = lobe((horizontal - 3.6) / 4.7);
    let skim = 0.92 + 2.3 * lobe_x * (1.0 - smoothstep(0.0, 2.5, height));
    let side = sea_side(pitch, mix(0.31, 0.76, rise * across));
    let face = mix(0.14, 1.0, square_coverage(pixel, tile.center, side));
    return SUN_AIR_RESPONSE * irradiance * vec3f(1.0, 0.65, 0.24) * rise * across * skim * face;
}

fn breaker_glint(slope: vec2f, aim: vec2f, sharpness: vec2f) -> f32 {
    let miss = (slope - aim) * sharpness;
    let alignment = max(0.0, 1.0 - dot(miss, miss));
    return alignment * alignment;
}

fn scene_turn() -> f32 {
    return p.time / 256.0;
}

// The existing silver shading is in display codes; the suns' reflection is linear energy.
fn breakers(pixel: vec2f, origin: vec2f, view: View, warm: bool, tile: SeaTile) -> vec3f {
    let pitch = view.water_pitch;
    let row = f32(tile.cell.y);
    let depth = row * pitch / view.size.y;
    let reach = select(0.080, 0.086, warm);
    if !warm && depth >= reach { return vec3f(0.0); }
    let taper = smoothstep(0.0, reach, depth);
    let uv = (tile.center - origin) / view.size;

    var sun_dx = vec2f(0.0);
    var sun_span = vec2f(0.0);
    var span = 0.0;
    if warm {
        sun_dx = sun_x_offsets(f32(tile.cell.x), pitch);
        // Irregular short crests fan out from the source and converge down
        // the wake. The fixed grid carries their moving light.
        let row_pick = cell_pick(vec2i(0, tile.cell.y), view.seed, 113u);
        let taper_wake = smoothstep(0.6, 10.6, row);
        let width = mix(8.4, 2.0, taper_wake) * mix(0.72, 1.11, row_pick.x);
        let shape_x = sun_dx - (row_pick.y - 0.5) * mix(2.1, 0.70, taper_wake);
        sun_span = vec2f(lobe(shape_x.x / width), lobe(shape_x.y / width));
        span = max(sun_span.x, sun_span.y);
    } else {
        let axis = -0.014 * taper;
        let width = mix(0.098, 0.036, taper);
        span = lobe((uv.x - axis) / width);
    }
    if span <= 0.0 { return vec3f(0.0); }
    let r = cell_pick(tile.cell, view.seed, select(47u, 53u, warm));
    let keep = select(0.18 + 0.70 * span, 0.16 + span * mix(0.99, 0.59, smoothstep(2.0, 9.0, row)), warm);
    if r.x >= keep { return vec3f(0.0); }
    let side = sea_side(pitch, mix(0.26, select(0.54, 0.72, warm), r.z) * mix(0.76, 1.0, span));
    let coverage = square_coverage(pixel, tile.center, side);
    if coverage <= 0.0 { return vec3f(0.0); }

    // Map both reflections onto the same water plane. Perspective compresses
    // the wave spacing near shore; both phases advance toward larger depth.
    let lamp_x = select(SILVER_X, EMBER_X, warm);
    let surface = vec2f(uv.x + lamp_x - 0.5, uv.y) / (1.0 + 6.0 * uv.y);
    let k_a = vec2f(38.0, 108.0);
    let k_b = vec2f(-95.0, 155.0);
    // Whole turns over 256 s match both brightness and its rate at the seam.
    let phase = TAU * fract(vec2f(47.0, 73.0) * scene_turn());
    let wave = cos(vec2f(dot(k_a, surface) - 0.35, dot(k_b, surface) + 0.70) - phase);
    let slope = k_a * (0.0070 * wave.x) + k_b * (0.0038 * wave.y)
        + (r.yz - 0.5) * vec2f(0.30, 0.22);
    // Smooth specular response to the fixed light, plus a low reflection floor.
    let aim_y = mix(0.62, 0.39, taper);
    if warm {
        let aim_x = sun_dx * (-3.0 * pitch / view.size.x);
        let sharpness = vec2f(1.70, 2.07);
        let glint = vec2f(breaker_glint(slope, vec2f(aim_x.x, aim_y), sharpness),
            breaker_glint(slope, vec2f(aim_x.y, aim_y), sharpness));
        let foot = 1.0 - smoothstep(3.5, SUN_WAKE_ROWS, row);
        let run = 0.67 + 0.33 * cos(row * 1.9 - 0.38 + 0.24 * sun_dx.x);
        let floor_light = mix(0.11, 0.31, foot) * mix(0.65, 1.13, r.z) * run;
        let peak = mix(0.23, 0.67, r.y);
        let light = sun_span * sun_attenuation(sun_dx, row - f32(SUN_ROW)) * (vec2f(floor_light) + 1.13 * peak * glint);
        let copper = SUN_PRIMARY_LIGHT * light.x + SUN_SECONDARY_LIGHT * light.y;
        return coverage * (0.46 + 0.54 * foot) * copper * vec3f(1.55, 0.70, 0.21);
    }

    let glint = breaker_glint(slope, vec2f(-3.0 * uv.x, aim_y), vec2f(1.38, 1.82));
    let fade = 1.0 - smoothstep(0.011, reach, depth);
    let peak = mix(76.0, 155.0, r.y);
    let floor_light = mix(12.0, 96.0, (1.0 - taper) * (1.0 - taper));
    let light = span * fade * (floor_light * mix(0.65, 1.0, r.z) + 1.13 * peak * glint);
    return SILVER * coverage * light;
}

fn light_on_water(rgb: vec3f, pixel: vec2f, view: View, grid_origin: vec2f, tile: SeaTile) -> vec3f {
    let origin = vec2f(SILVER_X, WATERLINE) * view.size;
    // The silver crest leans to the right of its reflection on the shared grid.
    let lamp_x = SILVER_X + 0.018;
    let lamp_origin = vec2f(lamp_x, WATERLINE) * view.size;
    let d = (pixel - lamp_origin) / view.size;
    let pitch = view.water_pitch;
    let extent = SILVER_POOL_EXTENT;
    let guard = pitch / view.size;
    var color = rgb;
    if abs(d.x) < extent.x + guard.x && d.y > -extent.y - guard.y && d.y < extent.z + guard.y {
        color += SILVER * pool_tiles(pixel, grid_origin, tile, lamp_origin, view);
    }

    // Reflections own their bounds independently of the static light shelves.
    if tile.cell.y > 0 { return color + breakers(pixel, origin, view, false, tile); }

    return color;
}

// Two traveling phases give each part of the water a different swell.
fn water_lift(x: f32, depth_phase: f32) -> f32 {
    let phase = TAU * fract(vec2f(57.0, 31.0) * scene_turn());
    let long_wave = cos(TAU * (4.55 * x + depth_phase) - phase.x);
    let short_wave = sin(TAU * (9.3 * x - 1.3 * depth_phase + 0.18) - phase.y);
    return 0.77 * long_wave + 0.23 * short_wave;
}

// Color crossfades between a fixed rim row and its two adjacent tile rows.
fn horizon_light(rgb: vec3f, pixel: vec2f, tile: SeaTile, view: View, u: f32, relief: f32, rim_row: i32) -> vec3f {
    let base = srgb_to_linear(rgb);
    let row = tile.cell.y - rim_row;
    if abs(row) > 1 { return base; }
    let rim = shore_rim(pixel, view, tile, u, relief, rim_row);
    let skylight = wet_horizon_light(pixel, tile, view, u, rim_row);
    let crest = max(srgb_to_linear(rgb + rim), skylight);
    let clearance = smoothstep(0.024, 0.063, abs(u - EMBER_X));
    let height = 0.985 * clearance * water_lift(u, 0.0);
    let weight = max(0.0, 1.0 - abs(f32(row) - height));
    return mix(base, crest, weight);
}

// A light envelope is sampled on the fixed sea grid, with soft ends.
fn ripple_crest(uv: vec2f, anchor: vec2f, half_span: f32, bend: f32, height: f32, lift: f32) -> f32 {
    let x = (uv.x - anchor.x) / half_span;
    if abs(x) >= 1.0 { return 0.0; }
    let y = anchor.y + bend * x + 0.006 * x * x + lift;
    let end = 1.0 - smoothstep(0.30, 1.0, abs(x));
    return end * lobe((uv.y - y) / height);
}

fn open_water_ripples(pixel: vec2f, view: View, tile: SeaTile) -> f32 {
    let u = pixel / view.size;
    if u.y < 0.792 || u.y > 0.933 || u.x < 0.06 || u.x > 0.96 { return 0.0; }
    let uv = tile.center / view.size;
    let height = view.water_pitch / view.size.y;
    let fleck = cell_pick(tile.cell, view.seed, 137u);
    let sections = 0.62 + 0.38 * cos(TAU * (uv.x * 9.0 + uv.y * 16.0));
    if fleck.x > 0.34 + 0.59 * sections { return 0.0; }
    let side = sea_side(view.water_pitch, mix(0.27, 0.70, fleck.z));
    let face = square_coverage(pixel, tile.center, side);
    if face == 0.0 { return 0.0; }

    // Vary light vertically and along the crest, after computing the square mask.
    let lift = 1.20 * height * water_lift(uv.x, (uv.y - WATERLINE) * 3.0);
    var crest = ripple_crest(uv, vec2f(0.267, 0.808), 0.149, 0.0035, 1.38 * height, lift);
    crest = max(crest, 0.84 * ripple_crest(uv, vec2f(0.723, 0.829), 0.161, -0.004, 1.41 * height, lift));
    crest = max(crest, 0.96 * ripple_crest(uv, vec2f(0.395, 0.858), 0.208, 0.007, 1.51 * height, lift));
    crest = max(crest, 0.83 * ripple_crest(uv, vec2f(0.765, 0.885), 0.181, 0.006, 1.55 * height, lift));
    crest = max(crest, 0.84 * ripple_crest(uv, vec2f(0.289, 0.913), 0.205, -0.007, 1.53 * height, lift));
    let phase = TAU * fract(31.0 * scene_turn());
    let glint = 0.5 + 0.5 * cos(TAU * (uv.x * 3.5 + uv.y * 8.0) - phase);
    return face * crest * mix(0.43, 1.0, fleck.y) * (16.0 + 18.0 * glint);
}

fn foreground(pixel: vec2f, uv: vec2f, view: View, grid_origin: vec2f) -> f32 {
    if uv.y > 0.928 && uv.x > 0.58 {
        let coarse = 4.0 * view.fine_pitch;
        let ci = vec2i(floor(pixel / coarse));
        let big = cell_pick(ci, view.seed, 71u);
        let pitch = select(2.0 * view.fine_pitch, coarse, big.x < 0.31);
        let cell = vec2i(floor(pixel / pitch));
        let u = (vec2f(cell) + 0.5) * pitch / view.size;
        let reach = smoothstep(0.57, 1.0, u.x);
        let lip = 1.006 - 0.052 * reach + 0.005 * sin(114.0 * u.x);
        let weight = reach * smoothstep(lip, lip + 0.039, u.y);
        let r = cell_pick(cell, view.seed, select(73u, 79u, big.x < 0.31));
        if r.x < 0.88 * weight {
            return tessera(pixel, cell, pitch) * mix(1.8, 13.0, r.y) * weight;
        }
    }
    let pitch = 2.0 * view.water_pitch;
    let tile = sea_tile(pixel, grid_origin, pitch);
    let y = tile.center.y / view.size.y;
    if y > 0.749 && y < 0.939 {
        let r = cell_pick(tile.cell, view.seed, 83u);
        let coast = lobe((y - 0.796) / 0.109);
        if r.x < 0.028 * coast {
            let side = sea_side(pitch, mix(0.104, 0.26, r.z));
            return square_coverage(pixel, tile.center, side) * mix(2.5, 9.0, r.y) * coast;
        }
    }
    return 0.0;
}

fn srgb_to_linear(codes: vec3f) -> vec3f {
    let s = codes / 255.0;
    return select(s / 12.92, pow((s + 0.055) / 1.055, vec3f(2.4)), s > vec3f(0.04045));
}

@fragment fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let size = max(vec2f(p.size), vec2f(1.0));
    let scale = min(size.x / 1600.0, size.y / 900.0);
    let view = View(size, max(1.0, round(6.0 * scale)), max(5.0, round(6.0 * scale)), p.seed);
    let pixel = position.xy;
    let uv = pixel / size;
    let pitch = view.water_pitch;
    let grid_origin = round(vec2f(EMBER_X, WATERLINE) * view.size) - floor(0.5 * pitch);
    let tile = sea_tile(pixel, grid_origin, pitch);
    if tile.cell.y == SUN_ROW && (tile.cell.x == -1 || tile.cell.x == 0) {
        let side = sun_side(pitch);
        let primary = tile.cell.x == -1;
        let center = vec2f(grid_origin.x + select(0.5, -0.5, primary) * side, tile.center.y);
        if square_coverage(pixel, center, side) > 0.0 {
            let codes = select(vec3f(255.0, 241.0, 211.0), vec3f(255.0, 249.0, 231.0), primary);
            return vec4f(srgb_to_linear(codes), 1.0);
        }
    }
    var rgb = graphite(pixel, uv, view, scale);
    if uv.y < WATERLINE {
        rgb += SILVER * (ribbon(pixel, uv, view) + far_cloud(pixel, uv, view));
        rgb += vec3f(0.96, 1.0, 1.07) * stars(pixel, uv, view);
    }
    let shore_u = tile.center.x / size.x;
    let relief = shore_relief(shore_u);
    let rim_row = shore_row(relief, view);
    if tile.cell.y <= 0 {
        rgb += SILVER * shore(pixel, view, tile, relief, rim_row);
    }
    var mist_scatter = vec3f(0.0);
    if tile.cell.y < rim_row {
        let mist = silver_mist(pixel, grid_origin, view);
        rgb += SILVER * mist.silver_codes;
        mist_scatter = mist.scatter;
    } else {
        rgb = light_on_water(rgb, pixel, view, grid_origin, tile);
    }
    if uv.y > 0.749 - pitch / size.y {
        rgb += SILVER * foreground(pixel, uv, view, grid_origin);
    }

    var sunlight = SUN_POWER * sun_shore_light(pixel, tile, view) + mist_scatter;
    if tile.cell.y > 0 && f32(tile.cell.y) <= SUN_WAKE_ROWS && abs(f32(tile.cell.x) - SUN_SEAM) < 10.5 {
        let origin = vec2f(EMBER_X, WATERLINE) * view.size;
        sunlight += (SUN_POWER * SUN_WATER_RESPONSE) * breakers(pixel, origin, view, true, tile);
    }
    var color = horizon_light(rgb, pixel, tile, view, shore_u, relief, rim_row);
    if tile.cell.y == 0 {
        // On the orange shoulders, a warm wet facet replaces part of the
        // neutral response rather than letting gray skylight wash it out.
        let shoulder = smoothstep(1.0, 2.8, abs(f32(tile.cell.x) - SUN_SEAM));
        let warm_face = shoulder * smoothstep(0.02, 0.24, sunlight.r);
        color *= mix(vec3f(1.0), vec3f(1.0, 0.72, 0.39), warm_face);
    }
    let ripple = open_water_ripples(pixel, view, tile);
    // Treat dim water glints as background display codes, like the silver shelf.
    let lit = color + sunlight + srgb_to_linear(SILVER * ripple);
    return vec4f(clamp(lit, vec3f(0.0), vec3f(1.0)), 1.0);
}
