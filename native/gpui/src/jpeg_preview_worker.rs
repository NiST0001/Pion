//! Private bytes-only JPEG helper. Dispatch `--jpeg-preview-worker` before any
//! application/GPUI setup; caller exits silently on Err. No path, SDK or logger.
//!
//! stdin: BE u32 source length + exactly that many JPEG bytes, followed by EOF.
//! stdout success: `PJP1` + BE u32 source length/width/height/PNG length + PNG,
//! followed by EOF and exit(0). Failure: nonzero exit, no successful receipt.
//! Parent accepts only after input callbacks + child/stdio actual close.
//!
//! Source audit (cached registry, no execution): image 0.25.10 jpeg/decoder.rs
//! hardcodes strict_mode(false); its set_limits only forwards dimensions to
//! zune. We use zune-jpeg 0.5.15 directly with strict=true, bounded dimensions,
//! scans and output allocation, plus Linux RLIMIT_AS/CPU before input reading.
//! zune mcu.rs rejects `overread_by` in strict mode (around 204), propagates
//! block errors (around 560). However bitstream.rs refill (around 240) pads
//! after EOI even in strict mode. Cursor position also includes read-ahead, so
//! it supplies no entropy proof. Independently validate every sequential or
//! progressive scan, coefficient-presence/refinement syntax, EOBRUN, restarts,
//! padding and exact EOI before zune. Only presence bits are retained; no image
//! decoder, coefficient magnitudes, inverse transforms or color conversion live
//! in the validator. zune alone produces pixels. Subset: 8-bit Huffman frames,
//! all spectral bands introduced, <=256 scans, <=128M coefficient visits,
//! no DQT changes after the first SOS, unused progressive selectors zero,
//! AC magnitudes fitting signed i16. Arithmetic/lossless/hierarchical JPEG and
//! non-8-bit frames remain unsupported; other decoder limitations fail closed.
//! OS memory cap covers decoder scratch/metadata allocations as well as pixels.
//! These are source guarantees pending consolidated runtime validation.
use std::io::{Read, Write};
use image::{ImageEncoder, metadata::Orientation};
use zune_core::{colorspace::ColorSpace, options::DecoderOptions};

const SOURCE_BYTES: usize = 8 * 1024 * 1024;
const SOURCE_SIDE: usize = 4096;
const SOURCE_PIXELS: usize = 16_000_000;
const PNG_BYTES: usize = 96 * 1024;
const SIDE: u32 = 512;
const MAX_SCANS: usize = 256;
const MAX_COEFFICIENT_VISITS: usize = 128 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

#[cfg(target_os = "linux")]
fn resource_limits() -> Result<()> {
    // Whole-process virtual address and CPU bounds, including native decoder
    // allocations; no global allocator, filesystem or external launcher needed.
    for (resource, value) in [
        (libc::RLIMIT_AS, 768 * 1024 * 1024u64),
        (libc::RLIMIT_CPU, 8), (libc::RLIMIT_CORE, 0),
        (libc::RLIMIT_FSIZE, 0),
    ] {
        let limit = libc::rlimit { rlim_cur: value as libc::rlim_t, rlim_max: value as libc::rlim_t };
        // SAFETY: points to an initialized rlimit; applies only to this helper.
        if unsafe { libc::setrlimit(resource, &limit) } != 0 { return Err("resource limit"); }
    }
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn resource_limits() -> Result<()> { Err("unsupported resource limits") }

struct Header { width: usize, height: usize, orientation: Orientation }
struct Component { id: u8, h: usize, v: usize, quant: usize }
// Latest complete definition per selector, matching zune's replacement semantics.
// Precision is enough here: values are checked, never used for pixel decoding.
fn parse_quantization(mut data: &[u8], tables: &mut [Option<u8>; 4], wide: &mut bool) -> Result<()> {
    if data.is_empty() { return Err("empty quantization segment"); }
    while !data.is_empty() {
        let precision = data[0] >> 4;
        let id = usize::from(data[0] & 15);
        if precision > 1 || id > 3 { return Err("quantization selector"); }
        let stride = usize::from(precision) + 1;
        let length = 1 + 64 * stride;
        let values = data.get(1..length).ok_or("truncated quantization table")?;
        for value in values.chunks_exact(stride) {
            let nonzero = if stride == 1 { value[0] != 0 }
                else { u16::from_be_bytes([value[0], value[1]]) != 0 };
            if !nonzero { return Err("zero quantization value"); }
        }
        tables[id] = Some(precision);
        *wide |= precision == 1;
        data = &data[length..];
    }
    Ok(())
}
struct Huffman { counts: [u8; 16], symbols: Vec<u8> }
fn parse_huffman(mut data: &[u8], tables: &mut [Option<Huffman>; 8]) -> Result<()> {
    while !data.is_empty() {
        if data.len() < 17 { return Err("truncated Huffman table"); }
        let selector = data[0];
        let class = selector >> 4; let id = selector & 15;
        if class > 1 || id > 3 { return Err("Huffman selector"); }
        let counts: [u8; 16] = data[1..17].try_into().map_err(|_| "Huffman counts")?;
        let count: usize = counts.iter().map(|&n| usize::from(n)).sum();
        if count == 0 || count > 256 || data.len() < 17 + count { return Err("Huffman budget"); }
        // JPEG reserves the all-ones code for marker alignment padding.
        let mut available = 1i32;
        for &n in &counts {
            available = available * 2 - i32::from(n);
            if available <= 0 { return Err("oversubscribed Huffman tree"); }
        }
        let symbols = &data[17..17 + count];
        for &symbol in symbols {
            if (class == 0 && symbol > 11)
                || (class == 1 && (symbol & 15) > 10) {
                return Err("8-bit Huffman symbol");
            }
        }
        tables[usize::from(class) * 4 + usize::from(id)] = Some(Huffman { counts, symbols: symbols.to_vec() });
        data = &data[17 + count..];
    }
    Ok(())
}
struct Entropy<'a> { bytes: &'a [u8], at: usize, byte: u8, remaining: u8 }
impl Entropy<'_> {
    fn bit(&mut self) -> Result<u32> {
        if self.remaining == 0 {
            self.byte = *self.bytes.get(self.at).ok_or("truncated entropy byte")?;
            self.at += 1;
            if self.byte == 0xff {
                if self.bytes.get(self.at) != Some(&0) { return Err("premature entropy marker"); }
                self.at += 1;
            }
            self.remaining = 8;
        }
        self.remaining -= 1;
        Ok(u32::from((self.byte >> self.remaining) & 1))
    }
    fn bits(&mut self, count: u8) -> Result<usize> {
        let mut value = 0;
        for _ in 0..count { value = (value << 1) | self.bit()? as usize; }
        Ok(value)
    }
    fn skip(&mut self, count: u8) -> Result<()> { self.bits(count).map(|_| ()) }
    fn symbol(&mut self, table: &Huffman) -> Result<u8> {
        let mut code = 0u32; let mut first = 0u32; let mut index = 0usize;
        for &count in &table.counts {
            code = (code << 1) | self.bit()?;
            let count = u32::from(count);
            if code >= first && code - first < count { return Ok(table.symbols[index + (code - first) as usize]); }
            first = (first + count) << 1;
            index += count as usize;
        }
        Err("invalid Huffman code")
    }
    fn align(&mut self) -> Result<()> {
        let mask = (1u16 << self.remaining) - 1;
        if u16::from(self.byte) & mask != mask { return Err("entropy padding"); }
        self.remaining = 0;
        Ok(())
    }
    fn marker(&mut self, expected: u8) -> Result<()> {
        self.align()?;
        if self.bytes.get(self.at) != Some(&0xff) { return Err("entropy suffix"); }
        while self.bytes.get(self.at) == Some(&0xff) { self.at += 1; }
        if self.bytes.get(self.at) != Some(&expected) { return Err("entropy marker"); }
        self.at += 1;
        Ok(())
    }
}
// One bit per spectral position per padded block. Refinement consumes a
// correction bit exactly for each previously nonzero AC coefficient, without
// storing or reconstructing its signed value. Legal AC values remain nonzero.
struct ScanState {
    levels: [Option<u8>; 64],
    present: Vec<u64>,
    stride: usize,
}
struct Scan { selected: Vec<(usize, usize, usize)>, start: usize, end: usize, high: u8, low: u8 }
impl Scan {
    fn parse(segment: &[u8], components: &[Component], progressive: bool,
        states: &mut [ScanState], tables: &[Option<Huffman>; 8]) -> Result<Self> {
        let count = usize::from(*segment.first().ok_or("empty scan")?);
        if count == 0 || count > components.len() || segment.len() != 4 + count * 2 { return Err("scan size"); }
        let tail = &segment[1 + count * 2..];
        let scan = Self { selected: Vec::new(), start: tail[0] as usize, end: tail[1] as usize,
            high: tail[2] >> 4, low: tail[2] & 15 };
        if progressive {
            if scan.start > scan.end || scan.end > 63 || scan.high > 13 || scan.low > 13
                || (scan.start == 0 && scan.end != 0) || (scan.start > 0 && count != 1)
                || (scan.high != 0 && scan.high != scan.low + 1) { return Err("progressive scan parameters"); }
        } else if tail != [0, 63, 0] { return Err("sequential scan parameters"); }
        let mut scan = scan;
        for pair in segment[1..1 + count * 2].chunks_exact(2) {
            let index = components.iter().position(|c| c.id == pair[0]).ok_or("scan component")?;
            if scan.selected.iter().any(|&(i, _, _)| i == index) { return Err("duplicate scan component"); }
            let dc = usize::from(pair[1] >> 4); let ac = usize::from(pair[1] & 15);
            if dc > 3 || ac > 3 { return Err("scan Huffman selector"); }
            if progressive && ((scan.start == 0 && ac != 0) || ((scan.start > 0 || scan.high > 0) && dc != 0)) {
                return Err("unused progressive selector");
            }
            if ((!progressive || (scan.start == 0 && scan.high == 0)) && tables[dc].is_none())
                || ((!progressive || scan.start > 0) && tables[4 + ac].is_none()) { return Err("scan Huffman tables"); }
            let state = &mut states[index];
            if progressive && scan.start > 0 && state.levels[0].is_none() { return Err("AC before DC"); }
            for level in &mut state.levels[scan.start..=scan.end] {
                if (scan.high == 0 && level.is_some()) || (scan.high != 0 && *level != Some(scan.high)) {
                    return Err("scan progression");
                }
                *level = Some(scan.low);
            }
            scan.selected.push((index, dc, ac));
        }
        Ok(scan)
    }
}

fn sequential_block(entropy: &mut Entropy<'_>, dc: &Huffman, ac: &Huffman) -> Result<()> {
    let category = entropy.symbol(dc)?;
    entropy.skip(category)?;
    let mut k = 1;
    while k < 64 {
        let symbol = entropy.symbol(ac)?;
        let run = usize::from(symbol >> 4); let size = symbol & 15;
        if size == 0 {
            if run == 0 { break; }
            if run != 15 { return Err("sequential EOBRUN"); }
            k += 16;
        } else {
            k += run;
            if k >= 64 { return Err("AC coefficient run"); }
            entropy.skip(size)?;
            k += 1;
        }
        if k > 64 { return Err("AC coefficient run"); }
    }
    Ok(())
}
fn progressive_ac(entropy: &mut Entropy<'_>, table: &Huffman, scan: &Scan,
    present: &mut u64, eob: &mut usize) -> Result<()> {
    let mut k = scan.start;
    if *eob == 0 {
        while k <= scan.end {
            let symbol = entropy.symbol(table)?;
            let run = usize::from(symbol >> 4);
            let size = symbol & 15;
            if size == 0 && run != 15 {
                *eob = (1usize << run) + entropy.bits(run as u8)?;
                break;
            }
            if scan.high == 0 {
                if size == 0 {
                    k += 16;
                    if k > scan.end + 1 { return Err("progressive ZRL range"); }
                } else {
                    k += run;
                    // zune stores i16. Avoid wrapping a nonzero initial value
                    // to zero, which would invalidate later correction-bit proof.
                    if k > scan.end || size + scan.low > 15 { return Err("progressive AC range"); }
                    entropy.skip(size)?;
                    *present |= 1u64 << k;
                    k += 1;
                }
            } else {
                if size > 1 { return Err("AC refinement size"); }
                if size == 1 { entropy.skip(1)?; } // new coefficient sign precedes corrections
                // ZRL skips exactly sixteen zero positions; existing nonzero
                // positions consume correction bits but never count as zeros.
                let mut zeros = if size == 0 { 16 } else { run };
                while k <= scan.end {
                    if *present & (1u64 << k) != 0 { entropy.skip(1)?; }
                    else {
                        if zeros == 0 { break; }
                        zeros -= 1;
                        if size == 0 && zeros == 0 { k += 1; break; }
                    }
                    k += 1;
                }
                if zeros != 0 { return Err("AC refinement run"); }
                if size == 1 {
                    if k > scan.end { return Err("AC refinement insertion"); }
                    *present |= 1u64 << k;
                    k += 1;
                }
            }
        }
    }
    if *eob > 0 {
        if scan.high != 0 {
            while k <= scan.end {
                if *present & (1u64 << k) != 0 { entropy.skip(1)?; }
                k += 1;
            }
        }
        *eob -= 1;
    }
    Ok(())
}

// Returns the exact next marker offset, without reading/scanning past any
// entropy byte. The outer parser then validates its full segment or final EOI.
fn validate_scan(bytes: &[u8], at: usize, width: usize, height: usize,
    components: &[Component], scan: &Scan, tables: &[Option<Huffman>; 8], restart: usize,
    progressive: bool, states: &mut [ScanState], visits: &mut usize) -> Result<usize> {
    let hmax = components.iter().map(|c| c.h).max().ok_or("components")?;
    let vmax = components.iter().map(|c| c.v).max().ok_or("components")?;
    let interleaved = scan.selected.len() > 1;
    let first = &components[scan.selected[0].0];
    let columns = if interleaved { width.div_ceil(8 * hmax) }
        else { (width * first.h).div_ceil(8 * hmax) };
    let rows = if interleaved { height.div_ceil(8 * vmax) }
        else { (height * first.v).div_ceil(8 * vmax) };
    let mcus = columns * rows;
    let blocks: usize = if interleaved { scan.selected.iter().map(|&(i, _, _)| components[i].h * components[i].v).sum() } else { 1 };
    let work = mcus * blocks * (scan.end - scan.start + 1);
    *visits = (*visits).checked_add(work).ok_or("entropy work budget")?;
    if *visits > MAX_COEFFICIENT_VISITS { return Err("entropy work budget"); }
    let mut entropy = Entropy { bytes, at, byte: 0, remaining: 0 };
    let mut rst = 0u8;
    let mut eob = 0;
    for mcu in 0..mcus {
        if mcu > 0 && restart > 0 && mcu % restart == 0 {
            if eob != 0 { return Err("EOBRUN crosses restart"); }
            entropy.marker(0xd0 + rst)?;
            rst = (rst + 1) & 7;
        }
        for &(index, dc, ac) in &scan.selected {
            let c = &components[index];
            let (hs, vs) = if interleaved { (c.h, c.v) } else { (1, 1) };
            for y in 0..vs { for x in 0..hs {
                if !progressive {
                    sequential_block(&mut entropy, tables[dc].as_ref().ok_or("DC table")?,
                        tables[4 + ac].as_ref().ok_or("AC table")?)?;
                } else if scan.start == 0 {
                    if scan.high == 0 {
                        let category = entropy.symbol(tables[dc].as_ref().ok_or("DC table")?)?;
                        entropy.skip(category)?;
                    } else { entropy.skip(1)?; }
                } else {
                    let state = &mut states[index];
                    let block = (mcu / columns * vs + y) * state.stride + mcu % columns * hs + x;
                    let present = state.present.get_mut(block).ok_or("block grid")?;
                    progressive_ac(&mut entropy, tables[4 + ac].as_ref().ok_or("AC table")?, scan, present, &mut eob)?;
                }
            } }
        }
    }
    if eob != 0 { return Err("EOBRUN crosses scan"); }
    entropy.align()?;
    if bytes.get(entropy.at) != Some(&0xff) { return Err("entropy suffix"); }
    Ok(entropy.at)
}
fn preflight(bytes: &[u8]) -> Result<Header> {
    if bytes.len() > SOURCE_BYTES || bytes.get(..2) != Some(&[0xff, 0xd8]) { return Err("source"); }
    let mut at = 2;
    let mut dimensions = None;
    let mut scans = 0;
    let mut states: Vec<ScanState> = Vec::new();
    let mut visits = 0;
    let mut orientation = Orientation::NoTransforms;
    let mut exif_seen = false;
    let mut tables: [Option<Huffman>; 8] = std::array::from_fn(|_| None);
    let mut components = Vec::new();
    let mut quantization = [None; 4];
    let mut wide_quantization = false;
    let mut frame_marker = None;
    let mut restart = 0;
    loop {
        if bytes.get(at) != Some(&0xff) { return Err("marker"); }
        while bytes.get(at) == Some(&0xff) { at += 1; }
        let marker = *bytes.get(at).ok_or("truncated marker")?;
        at += 1;
        if marker == 0xd9 {
            if at != bytes.len() || scans == 0 || states.iter().any(|s| s.levels.iter().any(Option::is_none)) {
                return Err("incomplete image or suffix");
            }
            let (width, height) = dimensions.ok_or("missing dimensions")?;
            return Ok(Header { width, height, orientation });
        }
        if !matches!(marker, 0xc0 | 0xc1 | 0xc2 | 0xc4 | 0xdb | 0xdd | 0xda | 0xe0..=0xef | 0xfe) {
            return Err("unsupported marker");
        }
        let length_bytes = bytes.get(at..at + 2).ok_or("truncated length")?;
        let length = u16::from_be_bytes([length_bytes[0], length_bytes[1]]) as usize;
        if length < 2 { return Err("segment length"); }
        let segment = bytes.get(at + 2..at + length).ok_or("truncated segment")?;
        at += length;
        if matches!(marker, 0xc0 | 0xc1 | 0xc2) {
            if dimensions.is_some() || scans != 0 || segment.len() < 6 || segment[0] != 8 { return Err("frame"); }
            let height = u16::from_be_bytes([segment[1], segment[2]]) as usize;
            let width = u16::from_be_bytes([segment[3], segment[4]]) as usize;
            let count = segment[5] as usize;
            if !matches!(count, 1 | 3 | 4) || segment.len() != 6 + count * 3
                || width == 0 || height == 0 || width > SOURCE_SIDE || height > SOURCE_SIDE
                || width * height > SOURCE_PIXELS { return Err("dimensions"); }
            let mut sampling = 0;
            for c in segment[6..].chunks_exact(3) {
                let h = c[1] >> 4; let v = c[1] & 15;
                if !(1..=4).contains(&h) || !(1..=4).contains(&v) { return Err("sampling"); }
                if components.iter().any(|component: &Component| component.id == c[0]) { return Err("duplicate component"); }
                sampling += usize::from(h) * usize::from(v);
                let quant = usize::from(c[2]);
                if quant > 3 { return Err("frame quantization selector"); }
                components.push(Component { id: c[0], h: usize::from(h), v: usize::from(v), quant });
            }
            if sampling > 10 || (count == 1 && sampling != 1) { return Err("sampling budget"); }
            let hmax = components.iter().map(|c| c.h).max().ok_or("sampling")?;
            let vmax = components.iter().map(|c| c.v).max().ok_or("sampling")?;
            for c in &components {
                let stride = width.div_ceil(8 * hmax) * c.h;
                let blocks = stride * height.div_ceil(8 * vmax) * c.v;
                let mut present = Vec::new();
                if marker == 0xc2 {
                    present.try_reserve_exact(blocks).map_err(|_| "presence allocation")?;
                    present.resize(blocks, 0);
                }
                states.push(ScanState { levels: [None; 64], present, stride });
            }
            dimensions = Some((width, height));
            frame_marker = Some(marker);
        } else if marker == 0xda {
            if dimensions.is_none() || segment.is_empty() { return Err("scan before frame"); }
            // DQT may precede or follow SOF, including legal redefinitions.
            // Check the complete header at SOS and use only each latest whole
            // table; never combine entries/precision across definitions.
            // Baseline admits only 8-bit DQT declarations. SOF1 retains 8-bit
            // samples but permits 16-bit DQT: cached zune 0.5.15 headers.rs
            // parse_dqt reads u16 BE values into i32 tables; misc.rs binds the
            // latest table to each component before sequential MCU decoding.
            if frame_marker == Some(0xc0) && wide_quantization { return Err("baseline quantization precision"); }
            if components.iter().any(|c| quantization[c.quant].is_none()) { return Err("missing quantization table"); }
            scans += 1;
            if scans > MAX_SCANS { return Err("scan budget"); }
            let (width, height) = dimensions.ok_or("frame")?;
            let progressive = frame_marker == Some(0xc2);
            let scan = Scan::parse(segment, &components, progressive, &mut states, &tables)?;
            at = validate_scan(bytes, at, width, height, &components, &scan, &tables, restart,
                progressive, &mut states, &mut visits)?;
        } else if marker == 0xdb {
            // zune binds quantization to components during initial setup. Keep
            // subsequent scans on that same definition (explicit subset).
            if scans != 0 { return Err("inter-scan quantization unsupported"); }
            parse_quantization(segment, &mut quantization, &mut wide_quantization)?;
        } else if marker == 0xc4 {
            parse_huffman(segment, &mut tables)?;
        } else if marker == 0xdd {
            if segment.len() != 2 { return Err("restart interval"); }
            restart = u16::from_be_bytes([segment[0], segment[1]]) as usize;
        } else if marker == 0xe1 && segment.starts_with(b"Exif\0\0") {
            if exif_seen { return Err("ambiguous orientation"); }
            exif_seen = true;
            orientation = Orientation::from_exif_chunk(&segment[6..]).unwrap_or(Orientation::NoTransforms);
        }
    }
}

fn thumbnail(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    // Complete structural and dimensions budget before invoking decode_headers.
    let header = preflight(bytes)?;
    let options = DecoderOptions::default().set_strict_mode(true)
        .set_max_width(SOURCE_SIDE).set_max_height(SOURCE_SIDE)
        .jpeg_set_max_scans(MAX_SCANS).jpeg_set_out_colorspace(ColorSpace::RGB);
    // Additional source-position check, independent of the entropy proof.
    // Read-ahead position alone never proves that every entropy bit was used.
    let mut cursor = std::io::Cursor::new(bytes);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(&mut cursor, options);
    decoder.decode_headers().map_err(|_| "headers")?;
    let info = decoder.info().ok_or("header info")?;
    if usize::from(info.width) != header.width || usize::from(info.height) != header.height { return Err("dimensions changed"); }
    let size = header.width.checked_mul(header.height).and_then(|x| x.checked_mul(3)).ok_or("allocation")?;
    if decoder.output_buffer_size() != Some(size) { return Err("output budget"); }
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(size).map_err(|_| "allocation")?;
    pixels.resize(size, 0);
    decoder.decode_into(&mut pixels).map_err(|_| "decode")?;
    drop(decoder);
    if cursor.position() != bytes.len() as u64 { return Err("incomplete decoder consumption"); }
    let rgb = image::RgbImage::from_raw(header.width as u32, header.height as u32, pixels).ok_or("raster")?;
    let mut image = image::DynamicImage::ImageRgb8(rgb);
    image.apply_orientation(header.orientation);
    let width = image.width(); let height = image.height();
    let largest = width.max(height);
    let (w, h) = if largest <= SIDE { (width, height) }
        else { ((width * SIDE / largest).max(1), (height * SIDE / largest).max(1)) };
    // Independent RGBA8 projection contains no source metadata. Same nearest
    // sample policy as the Node PNG codec, with exactly one encode attempt.
    let rgb = image.as_rgb8().ok_or("RGB")?;
    let mut rgba = vec![0; w as usize * h as usize * 4];
    for y in 0..h { for x in 0..w {
        let pixel = rgb.get_pixel(x * width / w, y * height / h);
        let offset = ((y * w + x) * 4) as usize;
        rgba[offset..offset + 3].copy_from_slice(&pixel.0);
        rgba[offset + 3] = 255;
    } }
    // Bound the encoder's output as it writes rather than after unbounded growth.
    struct Bounded(Vec<u8>);
    impl Write for Bounded {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if b.len() > PNG_BYTES.saturating_sub(self.0.len()) { return Err(std::io::ErrorKind::OutOfMemory.into()); }
            self.0.extend_from_slice(b); Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut png = Bounded(Vec::new());
    image::codecs::png::PngEncoder::new(&mut png).write_image(&rgba, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|_| "PNG encode or budget")?;
    // PngEncoder's inner writer finishes on Drop; require the complete terminal
    // chunk as well, so a bounded writer error during finalization fails closed.
    if !png.0.ends_with(&[0,0,0,0,b'I',b'E',b'N',b'D',0xae,0x42,0x60,0x82]) { return Err("PNG finalization"); }
    Ok((w, h, png.0))
}

pub fn run_stdio() -> Result<()> {
    resource_limits()?;
    let mut input = std::io::stdin().lock();
    let mut size = [0; 4];
    input.read_exact(&mut size).map_err(|_| "input length")?;
    let size = u32::from_be_bytes(size) as usize;
    if size == 0 || size > SOURCE_BYTES { return Err("input budget"); }
    let mut bytes = vec![0; size];
    input.read_exact(&mut bytes).map_err(|_| "input")?;
    let mut suffix = [0];
    if input.read(&mut suffix).map_err(|_| "input EOF")? != 0 { return Err("input suffix"); }
    let (width, height, png) = thumbnail(&bytes)?;
    let mut output = std::io::stdout().lock();
    output.write_all(b"PJP1").map_err(|_| "output")?;
    for field in [size as u32, width, height, png.len() as u32] {
        output.write_all(&field.to_be_bytes()).map_err(|_| "output")?;
    }
    output.write_all(&png).map_err(|_| "output")?;
    output.flush().map_err(|_| "output")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tiny_jpeg(orientation: u8) -> Vec<u8> {
        fn segment(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
            out.extend_from_slice(&[0xff, marker]);
            out.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(data);
        }
        let mut bytes = vec![0xff,0xd8];
        let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        exif.extend_from_slice(&[orientation,0,0,0,0,0,0,0]);
        segment(&mut bytes, 0xe1, &exif);
        let mut quant = vec![0]; quant.extend_from_slice(&[1;64]);
        segment(&mut bytes, 0xdb, &quant);
        segment(&mut bytes, 0xc0, &[8,0,8,0,16,1,1,0x11,0]);
        let mut tables = Vec::new();
        for selector in [0,0x10] {
            tables.push(selector);
            tables.extend_from_slice(&[1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]);
            tables.push(0);
        }
        segment(&mut bytes, 0xc4, &tables);
        segment(&mut bytes, 0xda, &[1,1,0,0,63,0]);
        bytes.extend_from_slice(&[0x0f,0xff,0xd9]);
        bytes
    }
    fn segment_range(bytes: &[u8], marker: u8) -> std::ops::Range<usize> {
        let start = bytes.windows(2).position(|w| w == [0xff, marker]).expect("fixture marker");
        let length = u16::from_be_bytes([bytes[start + 2], bytes[start + 3]]) as usize;
        start..start + 2 + length
    }
    fn replace_quant(bytes: &mut Vec<u8>, data: &[u8]) {
        let range = segment_range(bytes, 0xdb);
        let mut segment = vec![0xff, 0xdb];
        segment.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
        segment.extend_from_slice(data);
        bytes.splice(range, segment);
    }
    fn quant_table(precision: u8, id: u8) -> Vec<u8> {
        let mut data = vec![(precision << 4) | id];
        for _ in 0..64 {
            if precision == 1 { data.extend_from_slice(&[1, 0]); }
            else { data.push(1); }
        }
        data
    }
    #[test]
    fn quantization_rejects_zero_invalid_selectors_and_partial_tables() {
        let mut zero8 = quant_table(0, 0); zero8[32] = 0;
        let mut zero16 = quant_table(1, 0); zero16[63..65].fill(0);
        let mut bad_precision = quant_table(0, 0); bad_precision[0] = 0x20;
        let mut truncated8 = quant_table(0, 0); truncated8.pop();
        let mut truncated16 = quant_table(1, 0); truncated16.pop();
        let mut trailing = quant_table(0, 0); trailing.push(1);
        for data in [vec![], zero8, zero16, bad_precision, quant_table(0, 4),
            truncated8, truncated16, trailing] {
            let mut bytes = tiny_jpeg(1);
            replace_quant(&mut bytes, &data);
            assert!(preflight(&bytes).is_err(), "malformed DQT accepted");
        }
    }
    #[test]
    fn quantization_requires_declared_frame_table_and_baseline_precision() {
        let mut missing = tiny_jpeg(1);
        let range = segment_range(&missing, 0xdb);
        missing.drain(range);
        assert!(matches!(preflight(&missing), Err("missing quantization table")));
        let mut wrong_table = tiny_jpeg(1);
        replace_quant(&mut wrong_table, &quant_table(0, 1));
        assert!(matches!(preflight(&wrong_table), Err("missing quantization table")));
        let mut wrong_frame = tiny_jpeg(1);
        let frame = segment_range(&wrong_frame, 0xc0);
        wrong_frame[frame.end - 1] = 4;
        assert!(matches!(preflight(&wrong_frame), Err("frame quantization selector")));
        let mut baseline16 = tiny_jpeg(1);
        replace_quant(&mut baseline16, &quant_table(1, 0));
        assert!(matches!(preflight(&baseline16), Err("baseline quantization precision")));
        // The same 8-bit sample frame is sequential extended when marked SOF1.
        let frame = segment_range(&baseline16, 0xc0);
        baseline16[frame.start + 1] = 0xc1;
        assert!(preflight(&baseline16).is_ok());
    }
    #[test]
    fn quantization_accepts_header_order_and_whole_table_redefinitions() {
        for extended in [false, true] {
            let mut bytes = tiny_jpeg(1);
            if extended {
                let frame = segment_range(&bytes, 0xc0);
                bytes[frame.start + 1] = 0xc1;
            }
            let range = segment_range(&bytes, 0xdb);
            let original: Vec<_> = bytes.drain(range).collect();
            let scan = segment_range(&bytes, 0xda).start;
            // DQT after SOF, before SOS is legal.
            bytes.splice(scan..scan, original.clone());
            assert!(preflight(&bytes).is_ok());
            // Same selector can be replaced both within and between segments.
            let mut definitions = quant_table(0, 0);
            definitions.extend_from_slice(&quant_table(u8::from(extended), 0));
            replace_quant(&mut bytes, &definitions);
            let scan = segment_range(&bytes, 0xda).start;
            bytes.splice(scan..scan, original);
            assert!(preflight(&bytes).is_ok());
            // A valid older definition never masks a malformed replacement.
            let range = segment_range(&bytes, 0xdb);
            bytes[range.start + 5] = 0;
            assert!(preflight(&bytes).is_err());
        }
    }
    #[test]
    fn derived_png_applies_exif_and_omits_original_metadata() {
        let bytes = tiny_jpeg(6);
        let (w,h,png) = thumbnail(&bytes).expect("bounded baseline JPEG");
        assert_eq!((w,h), (8,16));
        assert!(!png.windows(4).any(|v| v == b"Exif"));
        assert!(png.len() <= PNG_BYTES);
        let mut truncated = bytes;
        let length = truncated.len(); truncated.remove(length - 3);
        assert!(thumbnail(&truncated).is_err());
    }
    #[test]
    fn preflight_rejects_truncated_and_trailing_inputs() {
        for bytes in [&b""[..], &b"\xff\xd8\xff\xe1\0\x08Exif"[..], &b"\xff\xd8\xff\xd9tail"[..]] {
            assert!(preflight(bytes).is_err());
        }
    }
    #[test]
    fn entropy_requires_every_block_and_exact_terminal_eoi() {
        let counts = [1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0];
        let mut tables = std::array::from_fn(|_| None);
        tables[0] = Some(Huffman { counts, symbols: vec![0] });
        tables[4] = Some(Huffman { counts, symbols: vec![0] });
        let components = [Component { id: 1, h: 1, v: 1, quant: 0 }];
        let validate = |bytes: &[u8], width: usize| -> Result<()> {
            let mut states = vec![ScanState { levels: [None; 64], present: vec![], stride: width.div_ceil(8) }];
            let scan = Scan::parse(&[1,1,0,0,63,0], &components, false, &mut states, &tables)?;
            let at = validate_scan(bytes, 0, width, 8, &components, &scan, &tables, 0, false, &mut states, &mut 0)?;
            let mut entropy = Entropy { bytes, at, byte: 0, remaining: 0 };
            entropy.marker(0xd9)?;
            if entropy.at != bytes.len() { return Err("entropy trailing bytes"); }
            Ok(())
        };
        assert!(validate(&[0x3f,0xff,0xd9], 8).is_ok());
        assert!(validate(&[0x0f,0xff,0xd9], 16).is_ok());
        // zune strict mode alone pads after early EOI; our validator rejects it.
        assert!(validate(&[0xff,0xd9], 8).is_err());
        assert!(validate(&[0x3f,0xff,0xd9], 16).is_err());
        assert!(validate(&[0x3f,0xff], 8).is_err());
        assert!(validate(&[0x3f,0xff,0xd9,0], 8).is_err());
        assert!(validate(&[0,0xff,0xd9], 8).is_err());
    }
    fn append_segment(bytes: &mut Vec<u8>, marker: u8, data: &[u8]) {
        bytes.extend_from_slice(&[0xff, marker]);
        bytes.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(data);
    }
    fn progressive_header() -> Vec<u8> {
        let mut bytes = tiny_jpeg(1);
        let frame = segment_range(&bytes, 0xc0);
        bytes[frame.start + 1] = 0xc2;
        let scan = segment_range(&bytes, 0xda);
        bytes.truncate(scan.start);
        bytes
    }
    fn append_scan(bytes: &mut Vec<u8>, parameters: &[u8], entropy: &[u8]) {
        append_segment(bytes, 0xda, parameters);
        bytes.extend_from_slice(entropy);
    }
    #[test]
    fn progressive_zero_bands_refinement_and_truncation() {
        let mut bytes = progressive_header();
        // Two DC blocks at Al=1, then their single-bit refinement.
        append_scan(&mut bytes, &[1,1,0,0,0,1], &[0x3f]);
        append_scan(&mut bytes, &[1,1,0,0,0,0x10], &[0x3f]);
        append_scan(&mut bytes, &[1,1,0,1,63,1], &[0x3f]);
        append_scan(&mut bytes, &[1,1,0,1,63,0x10], &[0x3f]);
        bytes.extend_from_slice(&[0xff,0xd9]);
        assert!(preflight(&bytes).is_ok());
        let (width, height, png) = thumbnail(&bytes).expect("mature progressive pixel decode");
        assert_eq!((width, height), (16, 8));
        assert!(png.len() <= PNG_BYTES);
        for at in 0..bytes.len() {
            assert!(preflight(&bytes[..at]).is_err(), "truncation at {at}");
        }
        // An EOI marker alone never supplies missing DC/refinement/AC bits.
        let mut early = progressive_header();
        append_scan(&mut early, &[1,1,0,0,0,0], &[]);
        early.extend_from_slice(&[0xff,0xd9]);
        assert!(preflight(&early).is_err());
        let mut missing_band = progressive_header();
        append_scan(&mut missing_band, &[1,1,0,0,0,0], &[0x3f]);
        missing_band.extend_from_slice(&[0xff,0xd9]);
        assert!(preflight(&missing_band).is_err());
    }
    #[test]
    fn progressive_scan_order_and_table_selection_are_strict() {
        let counts = [1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0];
        let mut tables = std::array::from_fn(|_| None);
        tables[0] = Some(Huffman { counts, symbols: vec![0] });
        tables[4] = Some(Huffman { counts, symbols: vec![0] });
        let components = [Component { id: 1, h: 1, v: 1, quant: 0 }];
        let fresh = || vec![ScanState { levels: [None;64], present: vec![0;2], stride: 2 }];
        for parameters in [
            [1,1,0,1,63,0], // AC before DC
            [1,1,0,0,1,0], // merged DC/AC
            [1,1,0,0,0,0x21], // missing preceding approximation
            [1,1,0,0,0,0x20], // skipped approximation
            [1,1,1,0,0,0], // unused AC selector
            [1,1,0x40,0,0,0], // invalid selector
            [1,2,0,0,0,0], // unknown component
        ] {
            assert!(Scan::parse(&parameters, &components, true, &mut fresh(), &tables).is_err());
        }
        let mut states = fresh();
        assert!(Scan::parse(&[1,1,0,0,0,1], &components, true, &mut states, &tables).is_ok());
        assert!(Scan::parse(&[1,1,0,0,0,0], &components, true, &mut states, &tables).is_err());
        assert!(Scan::parse(&[1,1,0,0,0,0x10], &components, true, &mut states, &tables).is_ok());
    }
    #[test]
    fn progressive_eobrun_restart_and_exact_scan_end() {
        let mut bytes = progressive_header();
        append_scan(&mut bytes, &[1,1,0,0,0,0], &[0x3f]);
        // AC Huffman 0 -> EOBRUN of 2 (r=1 plus one zero bit).
        let mut table = vec![0x10,1]; table.extend_from_slice(&[0;15]); table.push(0x10);
        append_segment(&mut bytes, 0xc4, &table);
        append_scan(&mut bytes, &[1,1,0,1,63,0], &[0x3f]);
        bytes.extend_from_slice(&[0xff,0xd9]);
        assert!(preflight(&bytes).is_ok());
        let scan = bytes.windows(2).rposition(|w| w == [0xff,0xda]).unwrap();
        let mut overrun = bytes.clone();
        overrun[scan + 10] = 0x7f; // EOBRUN 3 exceeds the two-block scan
        assert!(preflight(&overrun).is_err());
        let mut restart_crossing = bytes.clone();
        let mut dri = Vec::new(); append_segment(&mut dri, 0xdd, &[0,1]);
        restart_crossing.splice(scan..scan, dri);
        assert!(preflight(&restart_crossing).is_err());
        let mut restart_ok = progressive_header();
        append_segment(&mut restart_ok, 0xdd, &[0,1]);
        append_scan(&mut restart_ok, &[1,1,0,0,0,0], &[0x7f,0xff,0xd0,0x7f]);
        append_scan(&mut restart_ok, &[1,1,0,1,63,0], &[0x7f,0xff,0xd0,0x7f]);
        restart_ok.extend_from_slice(&[0xff,0xd9]);
        assert!(preflight(&restart_ok).is_ok());
        let rst = restart_ok.windows(2).position(|w| w == [0xff,0xd0]).unwrap();
        restart_ok[rst + 1] = 0xd1;
        assert!(preflight(&restart_ok).is_err());
    }
    #[test]
    fn progressive_refinement_consumes_existing_and_new_coefficient_bits() {
        // Codes: 0 -> EOB, 10 -> (run=0,size=1), 110 -> ZRL.
        let table = Huffman { counts: [1,1,1,0,0,0,0,0,0,0,0,0,0,0,0,0], symbols: vec![0,1,0xf0] };
        let scan = |high| Scan { selected: vec![(0,0,0)], start: 1, end: 3, high, low: 0 };
        let mut present = 0;
        // Initial scan: +1 at k1, EOB => 10 1 0 + padding.
        let mut entropy = Entropy { bytes: &[0xaf], at: 0, byte: 0, remaining: 0 };
        progressive_ac(&mut entropy, &table, &scan(0), &mut present, &mut 0).unwrap();
        entropy.align().unwrap();
        assert_eq!(present, 1 << 1);
        // New +1 at first zero k2: 10/sign1/correction0, then EOB0.
        let mut entropy = Entropy { bytes: &[0xa7], at: 0, byte: 0, remaining: 0 };
        progressive_ac(&mut entropy, &table, &scan(1), &mut present, &mut 0).unwrap();
        entropy.align().unwrap();
        assert_eq!(present, (1 << 1) | (1 << 2));
        // EOB followed by two mandatory correction bits. Early marker fails.
        let mut entropy = Entropy { bytes: &[0xff,0xd9], at: 0, byte: 0, remaining: 0 };
        assert!(progressive_ac(&mut entropy, &table, &scan(1), &mut present, &mut 0).is_err());
        // ZRL has sixteen zero positions, exceeding this spectral band.
        let mut entropy = Entropy { bytes: &[0xdf], at: 0, byte: 0, remaining: 0 };
        assert!(progressive_ac(&mut entropy, &table, &scan(1), &mut 0, &mut 0).is_err());
    }
    #[test]
    fn sequential_multiscan_requires_each_component_once() {
        let mut bytes = tiny_jpeg(1);
        let frame = segment_range(&bytes, 0xc0);
        let mut replacement = Vec::new();
        append_segment(&mut replacement, 0xc0, &[8,0,8,0,16,3,1,0x11,0,2,0x11,0,3,0x11,0]);
        bytes.splice(frame, replacement);
        let scan = segment_range(&bytes, 0xda);
        bytes.truncate(scan.start);
        for id in [1,2,3] { append_scan(&mut bytes, &[1,id,0,0,63,0], &[0x0f]); }
        bytes.extend_from_slice(&[0xff,0xd9]);
        assert!(preflight(&bytes).is_ok());
        assert!(thumbnail(&bytes).is_ok(), "mature multiscan pixel decode");
        let scan = bytes.windows(2).rposition(|w| w == [0xff,0xda]).unwrap();
        bytes[scan + 5] = 2;
        assert!(preflight(&bytes).is_err());
    }
    #[test]
    fn progressive_eob_refinement_carries_corrections_across_blocks() {
        let table = Huffman { counts: [1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0], symbols: vec![0x10] };
        let scan = Scan { selected: vec![(0,0,0)], start: 1, end: 3, high: 1, low: 0 };
        let mut entropy = Entropy { bytes: &[0x2f], at: 0, byte: 0, remaining: 0 };
        let mut eob = 0;
        for expected in [1,0] {
            progressive_ac(&mut entropy, &table, &scan, &mut 6, &mut eob).unwrap();
            assert_eq!(eob, expected);
        }
        entropy.align().unwrap();
        // The second block still requires its correction bits during an EOBRUN.
        let scan = Scan { end: 7, ..scan };
        let mut entropy = Entropy { bytes: &[0,0xff,0xd9], at: 0, byte: 0, remaining: 0 };
        assert!(progressive_ac(&mut entropy, &table, &scan, &mut 0xfe, &mut 0).is_err());
    }
    #[test]
    fn noninterleaved_sampling_uses_actual_not_padded_component_grid() {
        for progressive in [false, true] {
            let mut bytes = tiny_jpeg(1);
            let frame = segment_range(&bytes, 0xc0);
            let mut replacement = Vec::new();
            append_segment(&mut replacement, if progressive { 0xc2 } else { 0xc0 },
                &[8,0,9,0,17,3,1,0x22,0,2,0x11,0,3,0x11,0]);
            bytes.splice(frame, replacement);
            let scan = segment_range(&bytes, 0xda);
            bytes.truncate(scan.start);
            if progressive {
                // Interleaved DC includes padded Y blocks: 2*(4+1+1)=12.
                append_scan(&mut bytes, &[3,1,0,2,0,3,0,0,0,0], &[0,0x0f]);
                // Actual Y grid is 3x2, chroma grids are each 2x1.
                append_scan(&mut bytes, &[1,1,0,1,63,0], &[0x03]);
                for id in [2,3] { append_scan(&mut bytes, &[1,id,0,1,63,0], &[0x3f]); }
            } else {
                append_scan(&mut bytes, &[1,1,0,0,63,0], &[0,0x0f]);
                for id in [2,3] { append_scan(&mut bytes, &[1,id,0,0,63,0], &[0x0f]); }
            }
            bytes.extend_from_slice(&[0xff,0xd9]);
            assert!(preflight(&bytes).is_ok());
            let first = segment_range(&bytes, 0xda);
            bytes.remove(first.end); // drop entropy, preserving real EOI and later scans
            assert!(preflight(&bytes).is_err());
        }
    }
    #[test]
    fn entropy_total_work_and_inter_scan_quantization_are_bounded() {
        let mut bytes = progressive_header();
        append_scan(&mut bytes, &[1,1,0,0,0,0], &[0x3f]);
        append_segment(&mut bytes, 0xdb, &quant_table(0,0));
        append_scan(&mut bytes, &[1,1,0,1,63,0], &[0x3f]);
        bytes.extend_from_slice(&[0xff,0xd9]);
        assert!(matches!(preflight(&bytes), Err("inter-scan quantization unsupported")));
        let components = [Component { id: 1, h: 1, v: 1, quant: 0 }];
        let scan = Scan { selected: vec![(0,0,0)], start: 0, end: 0, high: 1, low: 0 };
        let tables = std::array::from_fn(|_| None);
        let mut states = vec![ScanState { levels: [None;64], present: vec![], stride: 1 }];
        let mut visits = MAX_COEFFICIENT_VISITS;
        assert!(matches!(validate_scan(&[0x7f,0xff,0xd9], 0, 8, 8, &components, &scan,
            &tables, 0, true, &mut states, &mut visits), Err("entropy work budget")));
    }
    #[test]
    fn preflight_rejects_dimensions_before_decoder() {
        let bytes = [0xff,0xd8,0xff,0xc0,0,11,8,0x10,1,0x10,1,1,1,0x11,0,0xff,0xd9];
        assert!(matches!(preflight(&bytes), Err("dimensions")));
    }
}
