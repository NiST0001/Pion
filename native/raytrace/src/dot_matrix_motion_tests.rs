//! Opt-in wallpaper regressions using only test-owned GPU resources.
use crate::dot_matrix::DotMatrix;
use pion_ui::color::{linear_to_srgb, srgb_to_linear};
use std::{fs::{self, File}, io::Write, ops::Range, path::{Path, PathBuf}, sync::mpsc};

const WIDTH: u32 = 1600;
const HEIGHT: u32 = 900;
const PIXEL_BYTES: usize = 8; // RGBA16Float
const ROW_BYTES: u32 = WIDTH * PIXEL_BYTES as u32;
const PHASE_PAIRS: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];
const VISIBLE_DELTA: f32 = 2.0 / 255.0;

fn lane_bits(lane: &[u8]) -> u16 {
    u16::from_le_bytes([lane[0], lane[1]])
}

fn rgb_peak_bits(pixel: &[u8]) -> u16 {
    pixel[..6].chunks_exact(2).map(lane_bits).max().unwrap()
}

fn vulkan_device() -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    })).expect("headless Vulkan adapter");
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    })).expect("headless Vulkan device")
}

fn offscreen_draw<'a>(device: &'a wgpu::Device, queue: &'a wgpu::Queue, (width, height): (u32, u32))
    -> impl Fn(&DotMatrix, f64) -> Vec<u8> + 'a {
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wallpaper target"), size,
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let row_bytes = width * PIXEL_BYTES as u32;
    let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_row_bytes = row_bytes.div_ceil(alignment) * alignment;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wallpaper readback"), size: u64::from(padded_row_bytes) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    move |dots: &DotMatrix, seconds| {
        let mut encoder = device.create_command_encoder(&Default::default());
        dots.encode(queue, &mut encoder, &view, (width, height), seconds, None);
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0, bytes_per_row: Some(padded_row_bytes), rows_per_image: Some(height),
            },
        }, size);
        queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
        device.poll(wgpu::PollType::wait_indefinitely()).expect("offscreen GPU completion");
        rx.try_recv().expect("readback callback").expect("map offscreen frame");
        let mut bytes = Vec::with_capacity((row_bytes * height) as usize);
        {
            let mapped = readback.get_mapped_range(..).expect("mapped offscreen frame");
            for row in mapped.chunks_exact(padded_row_bytes as usize) {
                bytes.extend_from_slice(&row[..row_bytes as usize]);
            }
        }
        readback.unmap();
        bytes
    }
}

fn sea_lattice((width, height): (u32, u32)) -> (usize, [usize; 2]) {
    let scale = (width as f32 / 1600.0).min(height as f32 / 900.0);
    let pitch = (6.0 * scale).round_ties_even().max(5.0) as usize;
    let origin = [0.670 * width as f32, 0.688 * height as f32]
        .map(|anchor| anchor.round_ties_even() as usize - pitch / 2);
    (pitch, origin)
}

fn tile_centers(pixels: Range<usize>, origin: usize, pitch: usize) -> impl Iterator<Item = usize> {
    let center_phase = (origin + pitch / 2) % pitch;
    let first = pixels.start + (center_phase + pitch - pixels.start % pitch) % pitch;
    (first..pixels.end).step_by(pitch)
}

fn frame_pixel(frame: &[u8], width: u32, x: usize, y: usize) -> &[u8] {
    let start = (y * width as usize + x) * PIXEL_BYTES;
    &frame[start..start + PIXEL_BYTES]
}

fn assert_dawn_frame(frame: &[u8], (width, height): (u32, u32)) {
    assert_eq!(frame.len(), width as usize * height as usize * PIXEL_BYTES);
    for (i, pixel) in frame.chunks_exact(PIXEL_BYTES).enumerate() {
        // Positive half-floats in [2^-11, 1] keep the graphite floor above
        // black (including viewport edges) and reject NaNs and out-of-range RGB.
        assert!(lane_bits(&pixel[6..]) == 0x3c00
            && pixel[..6].chunks_exact(2).map(lane_bits).all(|v| (0x1000..=0x3c00).contains(&v)),
            "unexpected RGBA16F at pixel {i} of {width}x{height}: {pixel:?}");
    }
    let (pitch, [origin_x, origin_y]) = sea_lattice((width, height));
    // sea_side(pitch, 0.60) rounds to a symmetric whole-texel inset.
    let inset = (0.5 * (1.0 - 0.60) * pitch as f32).round_ties_even().max(1.0) as usize;
    let side = pitch - 2 * inset;
    // Both squares sit on sea row -1 and meet at the left edge of cell (0, 0).
    let top = origin_y - pitch + inset;
    let y = top + side / 2;
    let suns = [
        ("left", origin_x - side, [255u8, 249, 231]),
        ("right", origin_x, [255, 241, 211]),
    ].map(|(name, left, codes)| {
        let center = frame_pixel(frame, width, left + side / 2, y);
        (name, left, codes, center)
    });
    let [(_, _, _, left_core), (_, _, _, right_core)] = suns;
    assert_ne!(left_core, right_core, "sun colors match at {width}x{height}");
    for (name, left, codes, center) in suns {
        let x = left + side / 2;
        let rgb @ [r, g, b] = linear_rgb(center);
        assert!(r > g && g > b,
            "{name} sun expected R > G > B at ({x}, {y}) of {width}x{height}, got {rgb:?}");
        let expected = codes.map(|code| srgb_to_linear(f32::from(code) / 255.0));
        // All target channels lie in [0.5, 1], with one binary16 step below 1 of 2^-11.
        assert!(rgb.into_iter().zip(expected).all(|(actual, target)| (actual - target).abs() <= 1.0 / 2048.0),
            "{name} sun expected sRGB {codes:?} (linear {expected:?}) at ({x}, {y}) of {width}x{height}, got {rgb:?}");

        let (seam_col, other_core) = if left < origin_x {
            (origin_x, right_core)
        } else {
            (origin_x - 1, left_core)
        };
        for row in top - 1..=top + side {
            let body_row = (top..top + side).contains(&row);
            for col in left - 1..=left + side {
                let pixel = frame_pixel(frame, width, col, row);
                if body_row && (left..left + side).contains(&col) {
                    assert_eq!(pixel, center,
                        "{name} sun expected a uniform {side}×{side} square at ({col}, {row}) of {width}x{height}");
                } else if body_row && col == seam_col {
                    assert_eq!(pixel, other_core,
                        "{name} sun expected the other core across the seam at ({col}, {row}) of {width}x{height}");
                } else {
                    assert!(pixel != left_core && pixel != right_core,
                        "sun core color on {name} sun border at ({col}, {row}) of {width}x{height}");
                }
            }
        }
    }

    // First ring: the center of sea cell (0, -2) is lit but below either core.
    let ring_x = origin_x + pitch / 2;
    let ring_y = origin_y - 2 * pitch + pitch / 2;
    let ring_red = half_to_linear(lane_bits(frame_pixel(frame, width, ring_x, ring_y)));
    let core_red = half_to_linear(lane_bits(left_core).min(lane_bits(right_core)));
    assert!(ring_red > 0.12 && ring_red < core_red,
        "sun ring at ({ring_x}, {ring_y}) of {width}x{height} expected linear red in (0.12, {core_red}), got {ring_red}");

    let sea_level = (origin_x - pitch..origin_x + pitch, origin_y..origin_y + pitch);
    assert!(frame_pixels(frame, width as usize, sea_level).all(|pixel| pixel != left_core && pixel != right_core),
        "unexpected sun core on sea row 0 under the pair at {width}x{height}");
}

fn half_to_linear(bits: u16) -> f32 {
    // Frame validation admits positive finite binary16 only. Widen normals
    // by rebiasing the exponent, and scale subnormal significands by 2^-24.
    if bits < 0x0400 {
        f32::from(bits) * (1.0 / 16_777_216.0)
    } else {
        f32::from_bits((u32::from(bits) << 13) + ((127 - 15) << 23))
    }
}

fn linear_rgb(pixel: &[u8]) -> [f32; 3] {
    [0, 2, 4].map(|offset| half_to_linear(lane_bits(&pixel[offset..])))
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn luma_code(pixel: &[u8]) -> f32 {
    255.0 * linear_to_srgb(luma(linear_rgb(pixel)))
}

fn assert_ribbon_light_drift(frames: [&[u8]; 3]) {
    // Look for changing silver faces in the body of the diagonal ribbon, well
    // above the mist. The short phase window is only 1/32 of a 64 s cycle.
    let (mut changed, mut largest) = (0, 0.0_f32);
    for y in 180..405 {
        for x in 176..560 {
            let [a, b, c] = frames.map(|frame| luma_code(frame_pixel(frame, WIDTH, x, y)));
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            let drift = high - low;
            largest = largest.max(drift);
            // Fractional display codes exceed readback noise without relying
            // on the motion crossing an 8-bit quantization step in two seconds.
            changed += usize::from(low > 24.0 && drift > 0.15);
        }
    }
    assert!(changed >= 48 && largest < 6.0,
        "expected subtle drift on the silver ribbon: {changed} lit pixels changed, largest change {largest} sRGB codes");
}

fn assert_right_cloud_drift(frames: [&[u8]; 3], (cols, rows): (Range<usize>, Range<usize>)) {
    // Require motion beyond half-float rounding in both short intervals,
    // and keep it below the threshold used for visible water motion.
    let mut changed = [0_usize; 2];
    let mut largest = 0.0_f32;
    for y in rows {
        for x in cols.clone() {
            let pixels = frames.map(|frame| frame_pixel(frame, WIDTH, x, y));
            if pixels[0] == pixels[1] && pixels[1] == pixels[2] { continue; }
            let [a, b, c] = pixels.map(luma_code);
            changed[0] += usize::from((b - a).abs() > 0.02);
            changed[1] += usize::from((c - b).abs() > 0.02);
            largest = largest.max(a.max(b).max(c) - a.min(b).min(c));
        }
    }
    assert!(changed.into_iter().all(|count| count >= 16) && largest < 255.0 * VISIBLE_DELTA,
        "expected subtle right cloud drift in both intervals (0–0.75s, 0.75–2s): {changed:?} changed pixels, largest change {largest} sRGB codes");
}

fn assert_seeded_mist(initial: &[u8], reseeded: &[u8], pitch: usize, [origin_x, origin_y]: [usize; 2]) {
    // Compare the luma steps across adjacent coarse cells in the mist, clear
    // of the cloud and warm fog. Tiny across-edge distances reject the smooth
    // graphite backdrop; comparing the same edges across seeds removes the
    // mist envelope. Weight three steps to compare two neighboring 2-tile means.
    let mist_pitch = 2 * pitch;
    let mut uneven = 0;
    let mut largest = 0.0_f32;
    for y in [origin_y - 7 * pitch, origin_y - 5 * pitch] {
        let edge_step = |edge| {
            let step = |frame| {
                (y - 3..y + 3).map(|y| {
                    luma_code(frame_pixel(frame, WIDTH, edge, y))
                        - luma_code(frame_pixel(frame, WIDTH, edge - 1, y))
                }).sum::<f32>() / 6.0
            };
            step(reseeded) - step(initial)
        };
        for cols in [300..570, 1160..1280] {
            for x in tile_centers(cols.start + pitch..cols.end - 2 * mist_pitch, origin_x, mist_pitch) {
                let edge = x - pitch;
                let contrast = (0.5 * edge_step(edge) + edge_step(edge + mist_pitch)
                    + 0.5 * edge_step(edge + 2 * mist_pitch)).abs();
                largest = largest.max(contrast);
                uneven += usize::from(contrast > 1.4);
            }
        }
    }
    assert!(uneven >= 2,
        "expected reseeding to change the mist's patch contrasts: {uneven} patch pairs changed, largest change {largest} sRGB codes");
}

fn assert_horizon_crest_exchange(frames: [&[u8]; 3], pitch: usize, [origin_x, origin_y]: [usize; 2]) {
    let row_y = [origin_y - pitch / 2, origin_y + pitch / 2, origin_y + pitch + pitch / 2];
    let peak_row = |samples: [f32; 3]| {
        (0..samples.len()).find(|&row| (0..samples.len())
            .all(|other| row == other || samples[row] - samples[other] > VISIBLE_DELTA))
    };
    // Sample flat stretches of the shore, well clear of the protected sun.
    // Allow seeded gaps by counting across a neighborhood instead of pinning one tile.
    let shifted = [0.33_f32, 0.50, 0.77].map(|u| {
        let cols = ((u - 0.025) * WIDTH as f32) as usize..((u + 0.025) * WIDTH as f32) as usize;
        tile_centers(cols, origin_x, pitch).filter(|&x| {
            let samples = frames.map(|frame| row_y.map(|y| {
                linear_to_srgb(luma(linear_rgb(frame_pixel(frame, WIDTH, x, y))))
            }));
            let peaks = samples.map(peak_row);
            PHASE_PAIRS.into_iter().any(|(a, b)| {
                let (Some(from), Some(to)) = (peaks[a], peaks[b]) else { return false; };
                // The old peak must dim as its neighbor brightens. This excludes
                // near ties and an independently brightening breaker under a static rim.
                from.abs_diff(to) == 1
                    && samples[a][from] - samples[b][from] > VISIBLE_DELTA
                    && samples[b][to] - samples[a][to] > VISIBLE_DELTA
            })
        }).count()
    });
    assert!(shifted.iter().sum::<usize>() >= 3 && shifted.iter().filter(|&&count| count > 0).count() >= 2,
        "expected adjacent horizon rows to trade the luma peak across phases at x≈0.33, 0.50, 0.77: {shifted:?} shifted columns");
}

fn assert_dawn_light_profile(frames: [&[u8]; 3], pitch: usize, [origin_x, origin_y]: [usize; 2]) {
    let center = |frame: &[u8], col: isize, row: isize| {
        let coord = |origin: usize, cell: isize| {
            (origin + pitch / 2).checked_add_signed(cell * pitch as isize).unwrap()
        };
        linear_rgb(frame_pixel(frame, WIDTH, coord(origin_x, col), coord(origin_y, row)))
    };
    let still = frames[0]; // The temporal guard keeps the warm core and its rim fixed.

    // Average a 3×2 patch of tile centers near each x to ride out seeded variation.
    let mist_luma = |x: f32| {
        let col = ((x * WIDTH as f32 - (origin_x + pitch / 2) as f32) / pitch as f32).round() as isize;
        (-7..=-6).flat_map(|row| (col - 1..=col + 1).map(move |col| luma(center(still, col, row))))
            .sum::<f32>() / 6.0
    };
    let [left_mist, crest_mist, right_mist] = [0.34, 0.53, 0.76].map(mist_luma);
    const AIR_FLOOR: f32 = 0.004;
    let weaker_mist = left_mist.min(right_mist);
    assert!(weaker_mist > 1.5 * AIR_FLOOR && crest_mist - AIR_FLOOR < 2.5 * (weaker_mist - AIR_FLOOR),
        "expected upper silver mist with visible shoulders and a shallow crest: left {left_mist}, crest {crest_mist}, right {right_mist} (mean linear luma)");

    // At x≈0.34, the upper mist is clear of the wet-horizon pool and orange light.
    // Fine rows -7 and -6 fall in adjacent coarse tiles anchored to the sea origin.
    let mist_pitch = 2 * pitch;
    let x = (0.34 * WIDTH as f32) as usize;
    let left = origin_x - (origin_x - x).div_ceil(mist_pitch) * mist_pitch;
    let (near, far) = (pitch / 2, pitch + pitch / 2);
    for top in [origin_y - 4 * mist_pitch, origin_y - 3 * mist_pitch] {
        let sample = |(dx, dy)| linear_to_srgb(luma(linear_rgb(frame_pixel(still, WIDTH, left + dx, top + dy))));
        let centers = [(near, near), (far, near), (near, far), (far, far)].map(sample);
        // Sample both axes of the old fine grout, staying inside the coarse tile.
        for (dx, dy) in [(pitch - 1, near), (pitch, far), (near, pitch - 1), (far, pitch), (pitch, pitch)] {
            let seam = sample((dx, dy));
            assert!(centers.iter().all(|&center| (center - seam).abs() <= 3.0 / 255.0),
                "mist fine seam at ({}, {}) differs from centers: {seam} vs {centers:?} (sRGB luma)", left + dx, top + dy);
        }
    }

    let rim @ [r, g, b] = center(still, 0, 0);
    assert!((0.80..1.0).contains(&r) && r > g && g > 0.27 && g > b,
        "wet shoreline at (0, 0) should be bright warm gold with headroom: {rim:?}");
    let ring = center(still, 0, -2);
    let upper_red = (-3..=2).map(|col| center(still, col, -4)[0]).fold(0.0, f32::max);
    assert!(luma(rim) > 1.5 * luma(ring) && upper_red < 0.08,
        "expected a bright rim, dimmer first ring, and dark upper air: rim {rim:?}, ring {ring:?}, air red {upper_red}");

    // Probe both axes of the old fine grout in the two 2× fog tiles above
    // the suns, on fine row -3. The narrow orange faces leave these texels out.
    let sample = |x, y| linear_rgb(frame_pixel(still, WIDTH, x, y));
    let seam_y = origin_y - 3 * pitch;
    for (x, y) in [
        (origin_x - pitch, seam_y + pitch / 2),
        (origin_x - pitch / 2, seam_y),
        (origin_x + pitch / 2, seam_y),
        (origin_x + pitch, seam_y + pitch / 2),
    ] {
        // Shift by whole fog tiles so the comparison keeps the same seam phase.
        let away_x = if x < origin_x { x - 14 * pitch } else { x + 14 * pitch };
        let fog @ [r, g, b] = sample(x, y);
        let (near, away, above) = (luma(fog), luma(sample(away_x, y)), luma(sample(x, y - 2 * pitch)));
        assert!(r > g && g > b && b < 0.9 * r && near > 2.5 * away && near > above,
            "expected warm fog on fine grout at ({x}, {y}): RGB {fog:?}, luma {near}, away at x={away_x} {away}, one fog row above {above}");
    }

    let shoulder_cols = [-8, -6, 5, 8];
    let mean_luma = |row| {
        shoulder_cols.iter().map(|&col| luma(center(still, col, row))).sum::<f32>()
            / shoulder_cols.len() as f32
    };
    let (shoulder, low_air, upper_air) = (mean_luma(0), mean_luma(-1), mean_luma(-4));
    assert!(shoulder > 0.09 && shoulder > 2.0 * upper_air,
        "expected shoreline shoulders above 0.09 and twice the air directly above: row 0 {shoulder}, row -4 {upper_air} (mean linear luma)");
    assert!(low_air > 1.5 * upper_air,
        "expected a low veil along the horizon: row -1 {low_air}, row -4 {upper_air} (mean linear luma)");

    // Measure orange in display space and leave the pale sun cores out of the samples.
    let orange_red = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(linear_to_srgb);
        if (0.29 * r..=0.68 * r).contains(&g) && g > b && b < 0.31 * r { r } else { 0.0 }
    };
    for cols in [[-6, -5, -4, -3], [2, 3, 4, 5]] {
        let colors = cols.map(|col| center(still, col, 0));
        assert!(colors.into_iter().any(|rgb| orange_red(rgb) > 0.58),
            "expected a bright saturated orange shoulder on row 0 in columns {cols:?}: {colors:?} (linear RGB)");
    }

    // A seeded glint can carry the peak; sample several rows and existing phases.
    let peak = |cols: &[isize], rows: Range<isize>, score: fn([f32; 3]) -> f32| {
        let mut peak = 0.0_f32;
        for frame in frames {
            for row in rows.clone() {
                for &col in cols {
                    peak = peak.max(score(center(frame, col, row)));
                }
            }
        }
        peak
    };
    let warm_excess = |[r, _, b]: [f32; 3]| r - b;
    let lane = [-2, -1, 0, 1];
    let near = peak(&lane, 1..6, warm_excess);
    let flanks = peak(&[-5, -4, 3, 4], 1..6, warm_excess);
    let tail = peak(&lane, 8..11, warm_excess);
    assert!(near > 0.07 && near > 2.0 * flanks && near > 1.5 * tail,
        "expected a localized, tapering warm wave lane: near {near}, flanks {flanks}, tail {tail} (linear R−B)");
    let wake_red = peak(&lane, 1..6, orange_red);
    assert!(wake_red > 0.45,
        "expected a bright saturated orange reflection in the near wake: peak orange sRGB red {wake_red}");
}

fn frame_pixels(frame: &[u8], width: usize, (x, y): (Range<usize>, Range<usize>))
    -> impl Iterator<Item = &[u8]> {
    y.flat_map(move |y| {
        let start = (y * width + x.start) * PIXEL_BYTES;
        frame[start..start + x.len() * PIXEL_BYTES].chunks_exact(PIXEL_BYTES)
    })
}

fn landscape_peaks<'a>(a: &'a [u8], b: &'a [u8], x: Range<usize>, y: Range<usize>)
    -> impl Iterator<Item = (f32, f32)> + 'a {
    frame_pixels(a, WIDTH as usize, (x.clone(), y.clone()))
        .zip(frame_pixels(b, WIDTH as usize, (x, y)))
        .map(|(a, b)| (half_to_linear(rgb_peak_bits(a)), half_to_linear(rgb_peak_bits(b))))
}

fn assert_open_water_ripples(frames: [&[u8]; 3], (cols, rows): (Range<usize>, Range<usize>),
    pitch: usize, [origin_x, origin_y]: [usize; 2]) {
    let dark_limit = srgb_to_linear(24.0 / 255.0);
    let mut dark = 0;
    let mut strongest_rows = [0_usize; 4];
    for y in rows.clone() {
        let mut changed = 0;
        for x in cols.clone() {
            let [a, b, c] = frames.map(|frame| rgb_peak_bits(frame_pixel(frame, WIDTH, x, y)));
            let high = half_to_linear(a.max(b).max(c));
            dark += usize::from(high <= dark_limit);
            let low = half_to_linear(a.min(b).min(c));
            changed += usize::from(high > low && linear_to_srgb(high) - linear_to_srgb(low) > VISIBLE_DELTA);
        }
        let depth = (y - rows.start) * strongest_rows.len() / rows.len();
        strongest_rows[depth] = strongest_rows[depth].max(changed);
    }
    let pixels = cols.len() * rows.len();
    assert!(dark * 10 >= pixels * 9,
        "open water should stay mostly dark at all sampled phases: {dark}/{pixels} pixels at or below sRGB 24");
    // Look for horizontal spread at more than one depth without pinning individual tiles.
    assert!(strongest_rows.iter().filter(|&&changed| changed >= 16).count() >= 2,
        "expected open-water motion above 2 sRGB codes at multiple depths: strongest row counts {strongest_rows:?}");

    // A vertical exchange brightens one row and dims its neighbor at the same
    // column over the same phase pair. Count distinct columns per depth band.
    let mut exchanges = [0_usize; 4];
    for x in tile_centers(cols, origin_x, pitch) {
        let mut hit = [false; 4];
        let codes = |y| frames.map(|frame| {
            linear_to_srgb(half_to_linear(rgb_peak_bits(frame_pixel(frame, WIDTH, x, y))))
        });
        for y in tile_centers(rows.start..rows.end - pitch, origin_y, pitch) {
            let (upper, lower) = (codes(y), codes(y + pitch));
            if PHASE_PAIRS.into_iter().any(|(a, b)| {
                let (du, dl) = (upper[b] - upper[a], lower[b] - lower[a]);
                du.abs() > VISIBLE_DELTA && dl.abs() > VISIBLE_DELTA && du.signum() != dl.signum()
            }) {
                let depth = (y + pitch / 2 - rows.start) * hit.len() / rows.len();
                hit[depth] = true;
            }
        }
        for (count, hit) in exchanges.iter_mut().zip(hit) {
            *count += usize::from(hit);
        }
    }
    assert!(exchanges.iter().filter(|&&count| count >= 3).count() >= 2,
        "expected adjacent open-water rows to exchange light above 2 sRGB codes at multiple depths: column counts {exchanges:?}");
}

fn write_preview(path: &Path, frame: &[u8], (width, height): (u32, u32),
    crop: Option<(Range<usize>, Range<usize>)>) {
    let (x, y) = crop.unwrap_or((0..width as usize, 0..height as usize));
    let (out_w, out_h) = (x.len(), y.len());
    let mut rgb = Vec::with_capacity(out_w * out_h * 3);
    for pixel in frame_pixels(frame, width as usize, (x, y)) {
        rgb.extend(pixel[..6].chunks_exact(2).map(|lane| {
            (255.0 * linear_to_srgb(half_to_linear(lane_bits(lane)))).round() as u8
        }));
    }
    let mut file = File::create_new(path)
        .unwrap_or_else(|err| panic!("create new wallpaper PPM {}: {err}", path.display()));
    writeln!(file, "P6\n{out_w} {out_h}\n255").expect("write wallpaper PPM header");
    file.write_all(&rgb).expect("write wallpaper PPM pixels");
}

fn capture_dir(env: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os(env)?);
    assert!(fs::read_dir(&dir).unwrap_or_else(|err| panic!("read {env} {}: {err}", dir.display())).next().is_none(),
        "{env} must be empty");
    Some(dir)
}

#[test]
#[ignore = "offscreen Vulkan readback; run explicitly"]
fn wallpaper_gallery_matches_the_five_live_shaders() {
    use crate::{dot_matrix::WallpaperGallery, landscape::Landscape};
    let dir = capture_dir("PION_GALLERY_TEST_DIR");
    let (device, queue) = vulkan_device();
    let gpu = device.clone();
    let read = WallpaperGallery::prepare(&device, 42).submit(&queue, move |index| {
        gpu.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None }).map(|_| ()).map_err(|e| e.to_string())
    });
    let frames = read().unwrap();
    let draw = offscreen_draw(&device, &queue, WallpaperGallery::SIZE);
    assert_eq!(frames.len(), WallpaperGallery::FRAME_BYTES * (1 + Landscape::ALL.len()));
    for (scene, bgra) in std::iter::once(None).chain(Landscape::ALL.map(Some)).zip(frames.chunks_exact(WallpaperGallery::FRAME_BYTES)) {
        let dots = match scene {
            None => DotMatrix::new_dawn_procedural(&device, 42),
            Some(scene) => DotMatrix::new_landscape(&device, &queue, scene),
        };
        let source = draw(&dots, 0.);
        for (a, b) in source.chunks_exact(PIXEL_BYTES).zip(bgra.chunks_exact(4)) {
            assert_eq!(b[3], 255);
            for (linear, code) in linear_rgb(a).into_iter().zip(b[..3].iter().rev()) {
                let expected = (255. * linear_to_srgb(linear)).round() as u8;
                assert!(expected.abs_diff(*code) <= 2, "{scene:?} {expected} vs {code}");
            }
        }
        if let Some(dir) = &dir {
            let (w, h) = WallpaperGallery::SIZE;
            let mut file = File::create_new(dir.join(format!("{}.ppm", scene.map_or("dawn", Landscape::key)))).unwrap();
            writeln!(file, "P6\n{w} {h}\n255").unwrap();
            file.write_all(&bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect::<Vec<_>>()).unwrap();
        }
    }
}

#[test]
#[ignore = "offscreen Vulkan readback; run explicitly"]
fn landscape_fades_inside_the_plate_without_stretching_the_margins() {
    let (device, queue) = vulkan_device();
    let dots = DotMatrix::new_landscape(&device, &queue, crate::landscape::Landscape::Watch);
    // At height 518 the view stops zooming at 1:1, so widening only adds margins.
    let draw = |width| offscreen_draw(&device, &queue, (width, 518))(&dots, 0.0);
    let original = draw(1100);
    let contrast = |frame: &[u8], width, x| frame_pixels(frame, width, (x..x + 1, 0..518))
        .map(|pixel| (luma_code(pixel) - 12.0).abs()).sum::<f32>();
    for pad in [1, 24, 128] {
        let width = 1100 + 2 * pad;
        let wide = draw(width as u32);
        let graphite = &wide[..PIXEL_BYTES];
        assert!((luma_code(graphite) - 12.0).abs() < 0.1);
        for side in [0..pad, width - pad..width] {
            assert!(frame_pixels(&wide, width, (side, 0..518)).all(|pixel| pixel == graphite),
                "stretched artwork in {pad}px margin");
        }
        let center = frame_pixels(&original, 1100, (110..990, 0..518));
        assert!(center.eq(frame_pixels(&wide, width, (pad + 110..pad + 990, 0..518))));
        for x in [24, 1075] {
            let gain = contrast(&wide, width, pad + x) / contrast(&original, 1100, x);
            let expected = match pad { 1 => 0.99..1.01, 24 => 0.3..0.7, _ => 0.0..0.25 };
            assert!(expected.contains(&gain), "{pad}px margin, column {x}: {gain}");
        }
    }
}

#[test]
#[ignore = "offscreen Vulkan readback; run explicitly"]
fn four_landscapes_animate_and_loop() {
    use crate::landscape::Landscape;
    let dir = capture_dir("PION_LANDSCAPE_TEST_DIR");
    let (device, queue) = vulkan_device();
    let size = (1100, 620);
    let draw = offscreen_draw(&device, &queue, size);
    for scene in Landscape::ALL {
        let mut dots = DotMatrix::new_landscape(&device, &queue, scene);
        let first = draw(&dots, 0.0);
        dots.accept(size, 0.0);
        assert!(!dots.dirty(size, 0.0) && dots.dirty(size, 1.0));
        assert!(first == draw(&dots, 256.0), "{scene:?} loop");
        let next = draw(&dots, 1.0);
        let mut moving = 0;
        for (a, b) in first.chunks_exact(PIXEL_BYTES).zip(next.chunks_exact(PIXEL_BYTES)) {
            assert!(lane_bits(&a[6..]) == 0x3c00 && a[..6].chunks_exact(2).all(|c| lane_bits(c) <= 0x3c00));
            moving += usize::from((luma_code(a) - luma_code(b)).abs() > 4.0);
        }
        assert!(moving > 5000, "{scene:?}: {moving} pixels changed");
        // Also require localized motion in the water, furnace, canopy or sigil.
        let region = match scene {
            Landscape::Trail => (630..918, 453..497),
            Landscape::Foundry => (706..768, 210..312),
            Landscape::Watch => (240..471, 41..145),
            Landscape::Sanctum => (648..752, 178..306),
        };
        let changed = |frame: &[u8], area: (Range<usize>, Range<usize>), threshold: f32| {
            frame_pixels(&first, size.0 as usize, area.clone()).zip(frame_pixels(frame, size.0 as usize, area))
                .filter(|(a, b)| (luma_code(a) - luma_code(b)).abs() > threshold).count()
        };
        assert!(changed(&next, region, 12.0) > 100, "{scene:?} focal motion");
        // Sample both shins through to the soles, below the free hem.
        let (legs, rows) = match scene {
            Landscape::Trail => ([275, 290], 350..401),
            Landscape::Foundry => ([317, 324], 445..464),
            Landscape::Watch => ([346, 357], 409..418),
            Landscape::Sanctum => ([289, 301], 433..467),
        };
        for x in legs {
            assert_eq!(changed(&next, (x..x + 1, rows.clone()), 0.0), 0, "{scene:?} stance at {x}");
        }
        // Sample the left limit too: a wrapped clock alone can hide a jump in a path seed.
        let seam = changed(&draw(&dots, 255.9999), (0..1100, 0..620), 12.0);
        assert!(seam < 128, "{scene:?} loop discontinuity: {seam} pixels");
        match scene {
            Landscape::Trail | Landscape::Sanctum => {
                if scene == Landscape::Trail {
                    // Both strokes stay bright throughout a full display fault interval.
                    for tick in 1..32 {
                        let sample = draw(&dots, f64::from(tick) * 0.25);
                        for arm in [(189..205, 343..347), (195..199, 337..353)] {
                            assert!(frame_pixels(&sample, size.0 as usize, arm.clone()).all(|p| luma_code(p) > 180.0),
                                "unlit cross at tick {tick}: {arm:?}");
                            assert_eq!(changed(&sample, arm, 8.0), 0, "cross at tick {tick}");
                        }
                    }
                }
                let (axis, bank) = if scene == Landscape::Trail { (834, 440) } else { (699, 506) };
                assert!(changed(&next, (545..902, bank - 4..bank + 4), 42.0) > 200, "{scene:?} waterline");
                // Moving bands: fewer than 5% of horizontal neighbors break sharply.
                let rows = bank + 7..bank + 56;
                let cols = axis - 112..axis + 112;
                let left = frame_pixels(&next, size.0 as usize, (cols.start..cols.end - 1, rows.clone()));
                let right = frame_pixels(&next, size.0 as usize, (cols.start + 1..cols.end, rows.clone()));
                let breaks = left.zip(right).filter(|(a, b)| (luma_code(a) - luma_code(b)).abs() > 24.0).count();
                assert!(breaks * 20 < cols.len() * rows.len(), "{scene:?} fragmented reflection: {breaks}");
                assert!(changed(&next, (axis - 48..axis + 48, rows), 32.0) > 250, "{scene:?} still reflection");
            }
            Landscape::Watch => {
                // Leaves cross the dark wall well below the canopy. Both the leaf
                // stencils and the scenery must double in whole square cells.
                assert!(changed(&next, (0..235, 310..548), 40.0) > 24, "no falling leaves");
                let large = offscreen_draw(&device, &queue, (2200, 1240))(&dots, 0.0);
                for (i, pixel) in large.chunks_exact(PIXEL_BYTES).enumerate() {
                    assert_eq!(pixel, frame_pixel(&first, size.0, i % 2200 / 2, i / 4400), "2x cell at {i}");
                }
            }
            Landscape::Foundry => {
                // Sample an entire interval without pinning a particular flicker time.
                let (mut dim, mut torn) = (0, 0);
                for tick in 1..32 {
                    let sample = draw(&dots, f64::from(tick) * 0.25);
                    dim += usize::from(changed(&sample, (263..281, 90..100), 47.0) > 90);
                    torn += usize::from(changed(&sample, (885..905, 510..518), 47.0) > 20);
                    // Allow the soft ambient bounce, but no scan-line jumps on either foreground panel.
                    assert_eq!(changed(&sample, (176..270, 305..371), 8.0), 0, "A-07 at tick {tick}");
                    assert_eq!(changed(&sample, (180..207, 412..432), 8.0), 0, "document at tick {tick}");
                }
                assert!((1..=3).contains(&dim) && (1..=2).contains(&torn), "lamp: {dim}, right display: {torn}");
            }
        }
        if let Some(path) = &dir {
            for (i, frame) in [&first, &next].into_iter().enumerate() {
                write_preview(&path.join(format!("{}-{i}.ppm", scene.key())), frame, size, None);
            }
        }
    }
}

#[test]
#[ignore = "offscreen Vulkan readback; run explicitly"]
fn dawn_procedural_moves_light_and_preserves_composition() {
    let motion_dir = capture_dir("PION_DAWN_TEST_MOTION_DIR");
    let cloud_dir = capture_dir("PION_DAWN_TEST_CLOUD_DIR");
    let (device, queue) = vulkan_device();
    let mut dots = DotMatrix::new_dawn_procedural(&device, 619);
    let landscape = (WIDTH, HEIGHT);
    let draw = offscreen_draw(&device, &queue, landscape);
    let initial = draw(&dots, 0.0);
    assert_dawn_frame(&initial, landscape);
    assert!(initial == draw(&dots, 256.0), "256 s loop failed to return to t=0");

    let row = |y: usize| y * ROW_BYTES as usize;
    let (pitch, [origin_x, origin_y]) = sea_lattice(landscape);
    // Relief can raise the rim by four rows here; the crest can light either neighbor.
    let horizon_rows = origin_y - 5 * pitch..origin_y + 2 * pitch;
    let breaker_rows = horizon_rows.end..700;
    // Pixel centers at 1600×900 for x in [0.06, 0.96], y in [0.792, 0.933].
    let ripple_cols = 96..1536;
    let ripple_rows = 713..840;
    let sun_x = origin_x + pitch / 2;
    let sun_margin = WIDTH as usize / 50;
    let sun_cols = sun_x - sun_margin..sun_x + sun_margin;
    let on_seam = |i: usize, origin: usize| i % pitch == origin % pitch || (i + 1) % pitch == origin % pitch;
    let (width, height) = (WIDTH as usize, HEIGHT as usize);
    let sky_right = width * 3 / 5;
    // Allow drift only within x=.62–.89, y=.27–.43 of the previously static
    // right sky. Keep the existing guards above and below the left ribbon.
    let cloud_cols = width * 62 / 100..width * 89 / 100;
    let cloud_rows = height * 27 / 100..height * 43 / 100;
    let still_sky = [
        (sky_right..width, 0..cloud_rows.start),
        (sky_right..cloud_cols.start, cloud_rows.clone()),
        (cloud_cols.end..width, cloud_rows.clone()),
        (sky_right..width, cloud_rows.end..horizon_rows.start),
        (0..sky_right, 0..50),
        (0..480, 530..horizon_rows.start),
    ];
    let mut previous = initial.as_slice();
    let first_wave = draw(&dots, 0.75);
    let second_wave = draw(&dots, 2.0);
    for (seconds, current) in [(0.75, first_wave.as_slice()), (2.0, second_wave.as_slice())] {
        assert_dawn_frame(current, landscape);
        for region in still_sky.iter().cloned() {
            assert!(frame_pixels(&initial, width, region.clone())
                .eq(frame_pixels(current, width, region.clone())),
                "sky outside the cloud motion regions changed in {region:?} at {seconds}s");
        }
        // The warm wake begins on row 1; keep the sun, its glow and the rim above it static.
        let sun_region = (sun_cols.clone(), horizon_rows.start..origin_y + pitch);
        assert!(frame_pixels(&initial, WIDTH as usize, sun_region.clone())
            .eq(frame_pixels(current, WIDTH as usize, sun_region)),
            "sun or horizon glow changed at {seconds}s");
        let gap = row(breaker_rows.end)..row(ripple_rows.start);
        assert!(initial[gap.clone()] == current[gap],
            "gap between breakers and open-water ripples changed at {seconds}s");
        assert!(initial[row(ripple_rows.end)..] == current[row(ripple_rows.end)..],
            "deep water changed at {seconds}s");
        // Each cell leaves at least one static texel on both sides of each seam.
        for y in horizon_rows.clone().chain(breaker_rows.clone()).chain(ripple_rows.clone()) {
            let row_seam = on_seam(y, origin_y);
            let open_water = ripple_rows.contains(&y);
            for x in 0..WIDTH as usize {
                let margin = open_water && !ripple_cols.contains(&x);
                if margin || row_seam || on_seam(x, origin_x) {
                    assert_eq!(frame_pixel(&initial, WIDTH, x, y), frame_pixel(current, WIDTH, x, y),
                        "motion changed lattice grout or open-water margin ({x}, {y}) at {seconds}s");
                }
            }
        }
        assert!(landscape_peaks(&initial, current, 944..968, 675..686).all(|(a, b)| a.max(b) < 0.009),
            "dark gap below the shared horizon filled in at {seconds}s");

        // Opposite changes rule out a single gain applied to all water facets.
        // Require tile-sized changes: a single 2×2 warm glint can dominate
        // at a given phase, while the broader silver wake changes across rows.
        for (name, x, minimum) in [
            ("silver", 704..944, 24),
            ("warm", origin_x - 3 * pitch..origin_x + 4 * pitch, 4),
        ] {
            let (mut brighter, mut dimmer) = (0, 0);
            for (a, b) in landscape_peaks(previous, current, x, 626..700) {
                let delta = linear_to_srgb(b) - linear_to_srgb(a);
                brighter += usize::from(delta > 6.0 / 255.0);
                dimmer += usize::from(delta < -6.0 / 255.0);
            }
            assert!(brighter >= minimum && dimmer >= minimum,
                "{name} water light barely changed by {seconds}s: {brighter} brighter, {dimmer} dimmer");
        }
        previous = current;
    }
    let phases = [initial.as_slice(), first_wave.as_slice(), second_wave.as_slice()];
    assert_ribbon_light_drift(phases);
    assert_right_cloud_drift(phases, (cloud_cols, cloud_rows));
    assert_horizon_crest_exchange(phases, pitch, [origin_x, origin_y]);
    assert_open_water_ripples(phases, (ripple_cols, ripple_rows), pitch, [origin_x, origin_y]);
    assert_dawn_light_profile(phases, pitch, [origin_x, origin_y]);

    assert!(dots.set_dawn_procedural_seed(620).expect("change procedural seed"));
    let reseeded = draw(&dots, 0.0);
    assert_dawn_frame(&reseeded, landscape);
    let changed = landscape_peaks(&initial, &reseeded, 176..560, 180..405)
        .filter(|(a, b)| (a - b).abs() > 0.0125).count();
    assert!(changed > 256, "seed barely changed the sky ribbon: {changed} pixels");
    assert_seeded_mist(&initial, &reseeded, pitch, [origin_x, origin_y]);
    for (env, frame) in [("PION_DAWN_TEST_PPM", &initial), ("PION_DAWN_TEST_VARIANT_PPM", &reseeded)] {
        if let Some(path) = std::env::var_os(env) {
            write_preview(Path::new(&path), frame, landscape, None);
        }
    }
    assert!(dots.set_dawn_procedural_seed(0).expect("select seed zero"));
    let zero = draw(&dots, 0.0);
    assert!(zero != initial && zero != reseeded, "explicit seed zero should have its own arrangement");
    assert!(dots.set_dawn_procedural_seed(619).expect("restore default procedural seed"));
    assert!(initial == draw(&dots, 0.0), "restoring the same seed and time should reproduce the view");

    // Resize the same DotMatrix and uniform; the frame check also rejects bars.
    let portrait = (384, 640);
    let draw_portrait = offscreen_draw(&device, &queue, portrait);
    assert_dawn_frame(&draw_portrait(&dots, 0.0), portrait);

    // Capture 42 frames per requested strip, cropped without resampling.
    for (dir, fps, crop) in [
        (motion_dir, 12.0, (40..1560, 570..870)),
        (cloud_dir, 10.0, (0..970, 50..530)),
    ] {
        if let Some(dir) = dir {
            for i in 0..42 {
                let frame = draw(&dots, f64::from(i) / fps);
                write_preview(&dir.join(format!("frame-{i:03}.ppm")), &frame, landscape, Some(crop.clone()));
            }
        }
    }
    if let Some(path) = std::env::var_os("PION_DAWN_TEST_ULTRAWIDE_PPM") {
        let ultrawide = (3440, 1440);
        let frame = offscreen_draw(&device, &queue, ultrawide)(&dots, 0.0);
        assert_dawn_frame(&frame, ultrawide);
        write_preview(Path::new(&path), &frame, ultrawide, None);
    }
}
