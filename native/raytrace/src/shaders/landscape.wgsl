// Procedural city plates. Channels are silver, emission, bounced amber and
// material number (landscape/mod.rs). Work in palette values until final SDR.
struct Params {
    size: vec2u,
    seconds: f32,
    scene: u32,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var plate: texture_2d<f32>;
const TRAIL = 1u;
const FOUNDRY = 2u;
const WATCH = 3u;
const SANCTUM = 4u;
// Material ids in the alpha lane of landscape::Canvas. Sky and masonry
// use the shared silver / amber response.
const CLOUD = 1u;
const FAR = 2u;
const DECK = 4u;
const FRONT = 5u;
const WATER = 6u;
const RING = 7u;
const CORE = 8u;
const SIGIL = 9u;
const LEAVES = 10u;
const LAMP = 11u;
const DISPLAY = 12u;
const STEADY_DISPLAY = 13u;

const TAU = 6.28318530718;
const FIRE = vec3f(1.0, 0.375, 0.072);
const SILVER = vec3f(1.01, 0.985, 1.02);
const STAGE = vec2f(1100.0, 620.0);

fn sample_plate(xy: vec2f) -> vec4f {
    return round(textureLoad(plate, vec2i(xy), 0) * 255.0);
}

fn hash(cell: vec2f) -> f32 {
    var h = fract(cell.xyx * vec3f(0.1031, 0.1030, 0.0973));
    h += dot(h, h.yzx + 33.33);
    return fract((h.x + h.y) * h.z);
}

// Tile horizontally: a complete transit within the host's 256-second cycle.
fn fog(q: vec2f) -> f32 {
    let cell = floor(q);
    let a = fract(q);
    let w = a*a*(3.0-2.0*a);
    let x = fract(cell.x / 32.0) * 32.0;
    let nx = fract((cell.x+1.0) / 32.0) * 32.0;
    return mix(mix(hash(vec2f(x,cell.y)), hash(vec2f(nx,cell.y)), w.x),
               mix(hash(vec2f(x,cell.y+1.0)), hash(vec2f(nx,cell.y+1.0)), w.x), w.y);
}

fn halo(d: vec2f, size: vec2f) -> f32 {
    let q = d / size;
    return 1.0 / (1.0 + dot(q,q));
}

fn spark(d: vec2f, r: f32) -> vec3f {
    let cross_light = halo(d, vec2f(r*4.0, 0.63)) + halo(d, vec2f(0.63, r*5.0));
    return (FIRE * 190.0 + vec3f(44.0)) * halo(d,vec2f(r)) + vec3f(127.0,97.0,68.0)*cross_light;
}

// All four scenes share the clock. One short, irregular burst per eight-second
// window, with separate timing for the display and its neighbouring work light.
fn fault_age(circuit: f32) -> f32 {
    let slot = floor(p.seconds / 8.0);
    let noise = hash(vec2f(slot + 1.0, 7.0 * f32(p.scene) + circuit));
    return p.seconds - slot * 8.0 - (1.0 + 5.4 * noise);
}

fn lamp_power(age: f32) -> f32 {
    let drop = smoothstep(0.0, 0.04, age) - smoothstep(0.10, 0.15, age);
    let sag = smoothstep(0.18, 0.22, age) - smoothstep(0.34, 0.55, age);
    return 1.0 - 0.91 * drop - 0.78 * sag;
}

struct Vertex {
    @builtin(position) position: vec4f,
    // Centre in device pixels, stage scale, whole-device-pixel base pitch.
    @location(0) @interpolate(flat) view: vec4f,
    @location(1) @interpolate(flat) circuit: vec2f,
    @location(2) leaf_uv: vec2f,
    @location(3) @interpolate(flat) turn: vec4f,
}

@vertex fn vs(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> Vertex {
    let xy = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    let size = vec2f(p.size);
    let scale = min(max(size.x / STAGE.x, size.y / STAGE.y), min(size.x / 752.0, size.y / 518.0));
    let unit = exp2(floor(log2(max(1.0, scale))));
    var out: Vertex;
    out.view = vec4f(round(size * 0.5), scale, unit);
    out.circuit = vec2f(lamp_power(fault_age(0.0)), fault_age(1.0));
    if instance == 0u {
        out.position = vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
        return out;
    }

    // Let each tuft shed its leaves on a different schedule. One flight
    // takes 13–21 s; both the launch point and the wind field change per lap.
    let id = f32(instance);
    let laps = 12.0 + floor(8.0 * hash(vec2f(id, 3.0)));
    let cycle = p.seconds * (laps / 256.0) + hash(vec2f(id, 11.0));
    let age = fract(cycle);
    let lap = select(floor(cycle), 0.0, cycle >= laps);
    let seed = hash(vec2f(id, lap));
    let gust = hash(vec2f(lap + 7.0, id));
    let start = sample_plate(vec2f(STAGE.x + id - 1.0, STAGE.y - 1.0)).xy * vec2f(4.0, 1.0)
              + vec2f(26.0 * seed - 13.0, 10.0 * gust - 5.0);
    // A broad front sweeps across adjacent branches. Slower local eddies
    // pull each leaf out of the front and occasionally lift it back up.
    let front = fog(vec2f(p.seconds / 8.0 + start.x / 462.0, 3.5 + start.y / 254.0)) - 0.5;
    let curl = fog(vec2f(age * (3.0 + 2.0 * seed) + id, 19.0 * gust)) - 0.5;
    let lift = fog(vec2f(age * 5.0 + 17.0 * gust, seed * 31.0)) - 0.5;
    let billow = smoothstep(0.0, 0.24, age);
    let eddy = TAU * (seed + age * (3.0 + 2.0 * gust)) + 2.7 * curl;
    let arc_width = (12.0 + 23.0 * seed) * (0.66 + lift);
    let drift = mix(-274.0, 418.0, gust) * age + billow * (270.0 * front + 181.0 * curl + arc_width * sin(eddy));
    let flutter = 117.0 * lift - 0.43 * arc_width * cos(eddy);
    let y = mix(start.y, 658.0, age) + flutter * billow * (1.0 - smoothstep(0.78, 1.0, age));
    let pos = vec2f(start.x + drift, y);
    let arc = TAU * (seed + age * (1.4 + 1.75 * gust));
    let tilt = sin(arc * 1.67 + 1.68 * curl);
    let angle = 0.58 * arc + 2.5 * front + 2.1 * curl + TAU * gust + 0.54 * cos(eddy);
    let shade = (0.62 + 0.23 * tilt + 0.17 * seed) * smoothstep(0.0, 0.048, age);
    out.turn = vec4f(cos(angle), sin(angle), 0.29 + 0.71 * abs(tilt), shade);
    out.leaf_uv = xy * 16.0 - 8.0;
    let pitch = unit * select(1.0, 2.0, seed > 0.78);
    let centre = out.view.xy + unit * round((pos - STAGE * 0.5) * scale / unit);
    let pixel = centre + (out.leaf_uv + 0.5) * pitch;
    out.position = vec4f(pixel / size * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    return out;
}

// Backlit, five-lobed maple with a central vein and a little hooked stem.
// Rotate the stencil inside the square pixel lattice, never the pixels.
fn maple_leaf(uv: vec2f, turn: vec4f) -> vec3f {
    let rows = array<u32, 11>(0x20u, 0x70u, 0x272u, 0x3feu, 0x1fcu, 0x7ffu,
                              0x1fcu, 0x3aeu, 0x20u, 0x20u, 0x40u);
    let local = floor(uv + 0.5);
    let cell = round(vec2f(dot(local, turn.xy) / turn.z, dot(local, vec2f(-turn.y, turn.x))));
    if any(abs(cell) > vec2f(5.0)) { discard; }
    if (rows[u32(cell.y + 5.0)] & (1u << u32(cell.x + 5.0))) == 0u { discard; }
    let edge = smoothstep(0.0, 5.0, -cell.x - cell.y * 0.8);
    let vein = select(0.0, 1.0, cell.x == 0.0 && cell.y > -3.0);
    let face = mix(vec3f(171.0, 51.0, 9.0), vec3f(255.0, 156.0, 43.0), edge);
    return vec3f(25.0, 11.0, 5.0) + (face + vein * vec3f(36.0, 31.0, 14.0)) * turn.w;
}

// The same two/four/eight-pixel squares carry rock grain and moving light.
// Split some parent cells and keep their neighbours intact; no grid overlay.
fn mosaic(grid: vec2f) -> vec2f {
    let parent = floor(grid / 8.0);
    var pitch = 8.0;
    if hash(parent) < 0.76 {
        pitch = select(4.0, 2.0, hash(floor(grid / 4.0) + 13.0) < 0.34);
    }
    return (floor(grid / pitch) + 0.5) * pitch;
}

// Corrupted scan lines can only fetch other texels from the display face.
fn display_ink(q: vec2f, ink: vec4f, age: f32) -> vec4f {
    if age < 0.0 || age >= 0.48 { return ink; }
    let tick = floor(age * 16.0);
    let row = floor(q.y / 4.0);
    let tear = hash(vec2f(row, tick + 3.0));
    let shift = select(-1.0, 1.0, tear > 0.5) * select(4.0, 8.0, tear > 0.78);
    let src = sample_plate(q + vec2f(shift, 0.0));
    let line = select(vec4f(12.0, 0.0, 0.0, ink.a), src, u32(src.a) == DISPLAY);
    let sweep = 1.0 - smoothstep(0.0, 0.15, abs(fract(row / 8.0 - age * 2.0) - 0.5));
    let strength = smoothstep(0.0, 0.045, age) * (1.0 - smoothstep(0.34, 0.48, age));
    let fault = line.rgb * select(0.16, 0.95, tear > 0.39) + vec3f(77.0, 134.0, 52.0) * sweep;
    return vec4f(mix(ink.rgb, fault, strength), ink.a);
}

// Keep whole turns per 256-second loop when slowing the Trail water.
fn wave_phase(t: f32, turns: f32) -> f32 {
    return t * select(turns, round(turns * (2.0 / 3.0)), p.scene == TRAIL);
}

// Keep the wave phase continuous, and reflect the piers and beacon in
// broad square facets. Ripples travel along a crest, never per-pixel noise.
fn ripples(q: vec2f, bank: vec3f, clock: f32, pulse: f32) -> vec3f {
    let shrine = p.scene == SANCTUM;
    let t = clock + select(0.0, 0.73, shrine);
    let axis = select(vec2f(834.0, 440.0), vec2f(699.0, 506.0), shrine);
    let pitch = select(4.0, 8.0, shrine);
    let cell = floor((q - axis) / pitch + 0.5);
    let face = cell * pitch;
    let uv = q - axis - face;
    let x = face.x;
    let swell_phase = wave_phase(t, 42.0);
    let lift = 1.56 * sin(0.021 * x - wave_phase(t, 31.0)) + 0.61 * sin(0.038 * x + swell_phase);
    let depth = q.y - axis.y - lift;
    if depth < 0.0 { return bank; }

    let near = smoothstep(0.0, 94.0, face.y);
    let swell = sin(0.014 * x - 0.064 * face.y - swell_phase);
    let shear = sin(0.023 * x + 0.058 * face.y + wave_phase(t, 26.0));
    let phase = (face.y + (2.0 + 3.1 * near) * swell + 2.2 * shear) * 0.237 - wave_phase(t, 45.0);
    let slope = 0.72 * cos(phase) + 0.28 * sin(phase * 2.0 - 0.029 * x + wave_phase(t, 24.0));
    let crest = smoothstep(-0.08, 0.94, slope);
    let mirror = vec2f(q.x - uv.x + 4.0 * shear, axis.y - 3.0 - abs(face.y + slope * 2.0));
    let stone = sample_plate(clamp(mirror, vec2f(0.0), STAGE - 1.0)).x;
    let graphite = mix(49.0, 29.0, near) + 0.23 * stone + slope * 6.0;
    let dx = x - (4.0 + 3.0 * near) * swell - 2.4 * shear;
    let core = halo(vec2f(dx, 0.0), vec2f(10.0 + 8.0 * crest, 1.0));
    let beams = halo(vec2f(dx + select(36.0, 64.0, shrine), 0.0), vec2f(6.0, 1.0))
              + halo(vec2f(dx - select(72.0, 96.0, shrine), 0.0), vec2f(7.0, 1.0));
    let line = smoothstep(0.34, 0.98, cos(phase * 2.0 + 0.011 * x - wave_phase(t, 12.0)));
    let streak = halo(vec2f(dx, 0.0), vec2f(63.0, 1.0)) * line;
    let strip = 1.0 - 0.80 * smoothstep(0.1, pitch * 0.38, abs(uv.y + swell));
    let path = core * (110.0 + 158.0 * crest) + beams * (27.0 + 100.0 * crest)
             + strip * (streak * 127.0 + 42.0 * beams);
    let seam = select(1.0, 0.83, min(uv.x, uv.y) == -0.5 * pitch);
    let shore = 1.0 - smoothstep(0.0, 2.4, depth);
    let shine = halo(vec2f(x, 0.0), vec2f(94.0, 1.0));
    let fire = path * select(0.89, 1.24, shrine) * mix(1.0, pulse, 0.32) + shine * 104.0 * shore;
    return SILVER * (graphite * mix(1.0, seam, 0.28) + shore * (41.0 + 82.0 * shine))
         + vec3f(1.0, 0.43, 0.12) * fire * seam + vec3f(1.0, 0.91, 0.80) * max(0.0, fire * seam - 138.0);
}

// The moving coat and the planted stance have separate source strips.
fn watcher(q: vec2f, t: f32) -> vec4f {
    var pose = vec3f(284.0, 401.0, 1.0);
    if p.scene == FOUNDRY { pose = vec3f(322.0, 464.0, 0.405); }
    if p.scene == WATCH { pose = vec3f(353.0, 418.0, 0.724); }
    if p.scene == SANCTUM { pose = vec3f(296.0, 467.0, 0.807); }
    let local = (q - pose.xy) / pose.z + vec2f(120.0, 170.0);
    if any(local < vec2f(0.0)) || any(local >= vec2f(175.0, 172.0)) { return vec4f(0.0); }
    // Trail's long locks move as whole pixel columns. A horizontal warp
    // can skip a column and separate the thin tips from their highlights.
    let long_hair = p.scene == TRAIL && local.y < 70.0;
    let wind_y = select(local.y, 36.0, long_hair);
    let wind = (0.73 * sin(t * 69.0 + local.x * 0.062) +
                0.27 * sin(t * 102.0 + local.x * 0.109 + wind_y * 0.024)) * (1.0 + 0.27 * sin(t * 32.0));
    let loose = smoothstep(8.0, 76.0, 111.0 - local.x);
    let cloth = smoothstep(68.0, 114.0, local.y) * (1.0 - smoothstep(85.0, 145.0, local.x));
    let dx = loose * 4.5 * wind + 3.8 * cloth * sin(local.y * 0.042 - t * 56.0);
    let dy = loose * (6.0 * wind + 3.2 * sin(t * 35.0 + local.x * 0.09));
    let pt = local + select(vec2f(dx, dy), vec2f(0.0, round(0.7 * dy)), long_hair);
    var ink = vec4f(0.0);
    if pt.x >= 0.0 && pt.y >= 0.0 && pt.y < 172.0 {
        ink = sample_plate(pt + vec2f(STAGE.x, 0.0));
    }
    if ink.a == 0.0 && local.y >= 101.0 {
        ink = sample_plate(local + vec2f(STAGE.x, 400.0));
    }
    let rim = vec3f(1.51, 0.72, 0.25) * ink.y;
    return vec4f(ink.x * SILVER + rim, ink.a);
}

fn banner(q: vec2f, t: f32) -> vec4f {
    var pos = q - select(vec2f(104.0,176.0),vec2f(135.0,66.0),p.scene==SANCTUM);
    if pos.x< -14.0 || pos.x>74.0 || pos.y<0.0 || pos.y>224.0 { return vec4f(0.0); }
    let phase = t*53.0-pos.y*0.032+0.51*sin(t*27.0);
    let fold = sin(phase+0.116*pos.x);
    pos.x += pos.y*0.025*(sin(phase)+0.42*fold);
    pos.y -= pos.x*0.26 + fold*pos.y*0.019;
    if pos.y<0.0 || pos.x<0.0 { return vec4f(0.0); }
    let ink = sample_plate(pos + vec2f(STAGE.x+5.0,190.0));
    return vec4f((ink.x+vec3f(1.22,0.59,0.1)*ink.y)*(1.0+fold*0.22),ink.a);
}

fn light_cone(q: vec2f, lamp: vec2f, slope: f32, spread: f32, reach: f32) -> f32 {
    let d = q-lamp;
    let side = abs(d.x-d.y*slope)/(18.0+max(0.0,d.y)*spread);
    return smoothstep(-4.0,12.0,d.y)*(1.0-smoothstep(0.36,1.0,side))*(1.0-smoothstep(0.0,reach,d.y));
}

fn city(q: vec2f, tile: vec2f, t: f32, circuit: vec2f) -> vec3f {
    var ink = sample_plate(q);
    let mat = u32(ink.a);
    if mat == DISPLAY { ink = display_ink(q, ink, circuit.y); }
    let display = mat == DISPLAY || mat == STEADY_DISPLAY;
    let near = mat == DECK || mat == FRONT || mat == LEAVES || display;
    let pulse = 1.0 + 0.17 * sin(49.0 * t) + 0.07 * sin(93.0 * t);
    let power = circuit.x;
    var lamp = vec2f(261.0, 110.0);
    if p.scene == FOUNDRY { lamp = vec2f(271.0, 94.0); }
    if p.scene == WATCH { lamp = vec2f(290.0, 269.0); }
    if p.scene == SANCTUM { lamp = vec2f(221.0, 324.0); }
    let pool = mix(power, 1.0, smoothstep(11.0, 72.0, length(q - lamp)));
    let grain = hash(tile);
    var silver = ink.x + select(0.0, 2.5, near);
    var fire = ink.y;
    var amber = ink.z * pool;
    var light = vec3f(0.0);
    if mat == RING {
        var centre = vec2f(819.0, 82.0);
        var ratio = 2.13;
        var tilt = -0.23;
        if p.scene == FOUNDRY { centre = vec2f(744.0, 115.0); ratio = 3.0; tilt = -0.038; }
        if p.scene == WATCH { centre = vec2f(874.0, 166.0); ratio = 1.41; tilt = 0.0; }
        if p.scene == SANCTUM { centre = vec2f(693.0, 177.0); ratio = 4.0; tilt = 0.0; }
        let d = q - centre;
        let a = atan2((d.y - tilt * d.x) * ratio, d.x);
        let sweep = pow(0.5 + 0.5 * cos(a * 2.0 - t * 46.0), 18.0);
        let rim = 0.67 + 0.41 * smoothstep(-0.55, 0.71, cos(7.0 * a + 58.0 * t));
        let chase = sweep * select(0.11, 1.0, fire > 33.0);
        fire = fire * rim + chase * 91.0;
        amber = amber * (0.34 + 0.42 * rim) + 31.0 * chase;
        silver += 43.0 * chase;
    } else if mat == CORE {
        let flow = sin(q.y * 0.062 + t * 102.0 + floor(q.x / 4.0) * 0.62);
        fire *= pulse + 0.32 * flow;
        silver += select(0.19, 0.10, p.scene == FOUNDRY) * fire;
    } else if mat == SIGIL {
        fire *= pulse;
    } else if mat == LEAVES {
        let breeze = sin(t * 83.0 + q.x * 0.028 + 1.1 * sin(t * 41.0 + q.y * 0.084));
        fire *= 0.94 + 0.25 * breeze;
        amber *= 0.22 + 0.09 * breeze;
    } else if mat == LAMP {
        fire *= power;
        silver *= 0.09 + 0.91 * power;
    } else if fire > 0.0 && !display {
        let lane = floor(q.y / 32.0);
        let runner = pow(0.5 + 0.5 * cos(q.x * 0.031 + t * 68.0 + lane), 15.0);
        fire *= 0.74 + 0.24 * sin(t * 35.0 + lane * 65.0) + 0.91 * runner;
    }
    if !near {
        // Advect two banks of mist at different speeds. A gust rolls through
        // the valley, passing behind the foreground rail and the watcher.
        let gust = sin(tile.x * 0.018 + t * 35.0);
        let bank = fog(tile / vec2f(132.0, 52.0) + vec2f(64.0 * t / TAU, 0.21 * gust));
        let wisp = fog(tile / vec2f(61.0, 19.0) + vec2f(128.0 * t / TAU, 0.30 * gust));
        let haze = 0.68 * bank + 0.32 * wisp;
        if mat == CLOUD {
            silver *= 0.78 + haze * 0.43;
        }
        silver += (haze - 0.48) * select(9.0, 32.0, mat == CLOUD || mat == FAR);
        let valley = smoothstep(202.0, 430.0, q.y);
        silver += smoothstep(0.44, 0.85, haze) * valley * select(10.0, 26.0, mat <= FAR);
        if p.scene == TRAIL {
            let beacon = q - vec2f(839.0, 130.0);
            light += spark(beacon, 3.0) * pulse + FIRE * halo(beacon, vec2f(24.0, 69.0)) * 33.0;
            light += spark(q - vec2f(798.0, 435.0), 4.0) * pulse;
            light += vec3f(33.0, 26.0, 21.0) * light_cone(q, lamp, 0.48, 0.51, 377.0) * (0.5 + haze) * power;
            light += vec3f(89.0, 56.0, 33.0) * halo(q - vec2f(274.0, 391.0), vec2f(73.0, 44.0));
        } else if p.scene == FOUNDRY {
            let shaft = q.x - 737.0;
            let run = 0.60 + 0.40 * sin(0.035 * q.y + t * 88.0);
            light += FIRE * (12.0 + run * 39.0) / (1.0 + shaft * shaft * 0.00056);
            light += spark(vec2f(shaft, q.y - 320.0), 5.0) * pulse;
            if mat == CORE {
                let rise = fract(q.y / 145.0 + 123.0 * t / TAU + floor(q.x / 8.0) * 0.31);
                light += vec3f(70.0, 42.0, 16.0) * smoothstep(0.42, 1.0, sin(TAU * rise));
            }
            let beam = light_cone(q, lamp, 0.33, 0.53, 420.0);
            light += (FIRE * 202.0 + vec3f(7.0)) * beam * (0.44 + haze) * power;
            light += FIRE * (79.0 + 48.0 * haze) * light_cone(q, vec2f(586.0, 181.0), -0.61, 0.18, 297.0);
            light += vec3f(158.0, 62.0, 0.0) * halo(q - vec2f(306.0, 451.0), vec2f(66.0, 32.0));
        } else if p.scene == WATCH {
            let star = vec2f(860.0, 136.0);
            light += spark(q - star, 1.7) * pulse + FIRE * halo(q - star, vec2f(15.0, 81.0)) * 49.0;
            light += FIRE * (66.0 + 32.0 * haze) * light_cone(q, lamp, -0.03, 0.30, 147.0) * power;
            light += FIRE * halo(q - lamp, vec2f(31.0, 28.0)) * 75.0 * power;
        } else {
            let delta = q - vec2f(699.0, 241.0);
            let front = 0.5 + 0.5 * cos(0.073 * length(delta) - t * 87.0);
            let echo = abs(tile.x - 699.0) + abs(tile.y - 241.0);
            let wave = fract(t * 19.0 / TAU);
            let band = 1.0 - smoothstep(0.0, 6.0, abs(echo - 34.0 - 92.0 * wave));
            light += FIRE * smoothstep(0.0, 0.12, wave) * (1.0 - wave) * band * 62.0;
            light += spark(delta, 3.0) * pulse + FIRE * halo(delta, vec2f(53.0)) * (19.0 + 64.0 * front);
            light += spark(delta + vec2f(0.0, 119.0), 5.0) * pulse;
            light += FIRE * halo(q - lamp, vec2f(30.0)) * 71.0 * power;
        }
    }
    // Locally etched squares on bright masonry, moon and clouds.
    let pitch = select(4.0, 8.0, p.scene == SANCTUM || near);
    let line = any((q % vec2f(pitch)) == vec2f(0.0));
    let relief = select(0.0, 0.10, line && (mat == CLOUD || mat == CORE || mat == RING || mat == FAR));
    let stone = 0.953 + 0.094 * grain - relief;
    let bounced = select(0.66, 0.51, p.scene == FOUNDRY);
    let reflected = FIRE * amber * (bounced + 0.052 * pulse);
    let grey = select(SILVER, vec3f(0.96, 0.97, 1.03), p.scene == SANCTUM);
    var color = (grey * silver * stone + vec3f(1.32, 0.60, 0.12) * fire) + reflected + light;
    if mat == WATER { color = ripples(q, color, t, pulse); }
    if p.scene == FOUNDRY { color *= vec3f(0.98, 0.97, 0.98); }
    if p.scene == WATCH { color = color * vec3f(0.97, 0.98, 0.99) + vec3f(1.5); }
    if p.scene == SANCTUM { color = color * vec3f(0.94, 0.97, 1.01) + vec3f(0.0, 0.5, 1.5); }
    if mat != FRONT {
        let figure = watcher(q, t);
        if figure.a > 0.0 { color = figure.rgb; }
    }
    if p.scene == FOUNDRY || p.scene == SANCTUM {
        let flag = banner(q, t);
        if flag.a > 0.0 { color = flag.rgb; }
    }
    let lens = (q - STAGE * 0.5) / STAGE;
    return color * (1.0 - 0.48 * dot(lens, lens));
}

@fragment fn fs(in: Vertex) -> @location(0) vec4f {
    let size = vec2f(p.size);
    let scale = in.view.z;
    // Measure the silhouette in device pixels, independently of the art grid.
    // Widen the feather inward as margins open; even the first exposed pixel
    // is pure graphite. Half a pixel leaves a flush edge fully visible.
    let margin = (size - STAGE * scale) * 0.5;
    let inside = min(in.position.xy, size - in.position.xy) - margin;
    let feather = max(vec2f(0.5), min(2.0 * margin, vec2f(105.0 * scale)));
    let fade = smoothstep(vec2f(0.0), feather, inside);
    let opacity = min(fade.x, fade.y);
    let graphite = vec3f(12.0);
    var color = graphite;
    if in.turn.z > 0.0 {
        if opacity == 0.0 { discard; }
        color = maple_leaf(in.leaf_uv, in.turn);
    } else if opacity > 0.0 {
        let grid = floor((in.position.xy - in.view.xy) / in.view.w);
        let pitch = in.view.w / scale;
        let xy = (grid + 0.5) * pitch + STAGE * 0.5;
        let q = floor(clamp(xy, vec2f(0.0), STAGE - 1.0));
        let tile = mosaic(grid) * pitch + STAGE * 0.5;
        color = city(q, tile, p.seconds * (TAU / 256.0), in.circuit);
    }
    let code = mix(graphite, clamp(color, vec3f(0.0), vec3f(255.0)), opacity) / 255.0;
    let linear = select(pow((code + 0.055) / 1.055, vec3f(2.4)), code / 12.92, code <= vec3f(0.04045));
    return vec4f(linear, 1.0);
}
