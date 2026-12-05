//! Procedural Dawn and explicitly selected local SVG wallpaper.
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}, sync::Arc};
use gpui::{DevicePixels, SvgRenderer, SvgSize, size};
use pion_native_dev::svg_source::validate_svg;

mod svg_animation;
pub(crate) mod ui;
use svg_animation::SvgAnimation;

pub(crate) const DEFAULT_DAWN_SEED: u32 = 619;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WallpaperSource {
    DawnProcedural,
    Svg(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WallpaperSettings {
    pub source: WallpaperSource,
    pub dawn_seed: u32,
}

impl Default for WallpaperSettings {
    fn default() -> Self {
        Self { source: WallpaperSource::DawnProcedural, dawn_seed: DEFAULT_DAWN_SEED }
    }
}

impl WallpaperSettings {
    pub(crate) fn is_dawn_procedural(&self) -> bool { self.source == WallpaperSource::DawnProcedural }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if let WallpaperSource::Svg(path) = &self.source
            && (!path.is_absolute() || path.as_os_str().len() > 4096 || path.to_str().is_none()
                || path.as_os_str().as_encoded_bytes().contains(&0)
                || path.extension().and_then(|s| s.to_str()).is_none_or(|s| !s.eq_ignore_ascii_case("svg")))
        {
            return Err("请填写本机 SVG 文件的完整 UTF-8 路径".into());
        }
        Ok(())
    }
}

pub(crate) struct SvgRaster {
    pub width: u32,
    pub height: u32,
    /// Straight sRGB RGBA8, full color canvas.
    pub rgba: Vec<u8>,
}

pub(crate) struct SvgPlayback {
    timeline: SvgAnimation,
    renderer: SvgRenderer,
    width: u32,
    height: u32,
}

impl SvgPlayback {
    pub(crate) fn end_seconds(&self) -> Option<f64> { self.timeline.end_seconds() }

    pub(crate) fn rasterize(&self, seconds: f64) -> Result<SvgRaster, String> {
        let svg = self.timeline.frame(seconds);
        let parsed = self.renderer.parse_svg(svg.as_bytes()).map_err(|e| format!("解析 SVG 帧：{e}"))?;
        let size = SvgSize::ExactSize(size(DevicePixels(self.width as i32), DevicePixels(self.height as i32)));
        let image = self.renderer.render_parsed(&parsed, size).map_err(|e| format!("栅格化 SVG 帧：{e}"))?;
        let bytes = image.as_bytes(0).ok_or("SVG 帧栅格为空")?;
        color_raster(self.width as usize, self.height as usize, bytes)
    }
}

pub(crate) enum PreparedBackground {
    /// Shader-only: no host pixels or canvas binding.
    DawnProcedural,
    Svg { raster: SvgRaster, playback: Option<Arc<SvgPlayback>> },
}

impl PreparedBackground {
    pub(crate) fn take_playback(&mut self) -> Option<Arc<SvgPlayback>> {
        match self {
            Self::DawnProcedural => None,
            Self::Svg { playback, .. } => playback.take(),
        }
    }

    /// Keep the authored SVG path selected, with a black frame after a startup decode error.
    pub(crate) fn empty_svg() -> Self {
        Self::Svg { raster: SvgRaster { width: 1, height: 1, rgba: vec![0; 4] }, playback: None }
    }
}

pub(crate) fn prepare_background(settings: &WallpaperSettings, svg_renderer: impl FnOnce() -> SvgRenderer)
    -> Result<PreparedBackground, String> {
    settings.validate()?;
    match &settings.source {
        WallpaperSource::DawnProcedural => Ok(PreparedBackground::DawnProcedural),
        WallpaperSource::Svg(path) => prepare_svg(path, svg_renderer),
    }
}

fn prepare_svg(path: &Path, svg_renderer: impl FnOnce() -> SvgRenderer) -> Result<PreparedBackground, String> {
    let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK)
        .open(path).map_err(|e| format!("读取 SVG：{e}"))?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    const LIMIT: u64 = 1024 * 1024;
    if !metadata.is_file() || metadata.len() > LIMIT { return Err("SVG 须为 1 MiB 内的普通文件".into()); }
    let mut bytes = Vec::new();
    file.by_ref().take(LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT { return Err("SVG 文件过大".into()); }
    let source = String::from_utf8(bytes).map_err(|_| "SVG 须使用 UTF-8".to_owned())?;
    validate_svg(&source)?;
    let timeline = SvgAnimation::parse(&source)?;
    let first = timeline.as_ref().map(|timeline| timeline.frame(0.0));
    let renderer = svg_renderer();
    let parsed = renderer.parse_svg(first.as_deref().unwrap_or(&source).as_bytes()).map_err(|e| format!("解析 SVG：{e}"))?;
    // GPUI's proportional Size uses width only; a narrow probe avoids
    // allocating a large portrait canvas before fitting both axes.
    let probe = renderer.render_parsed(&parsed, SvgSize::Size(size(DevicePixels(128), DevicePixels(128))))
        .map_err(|e| format!("测量 SVG：{e}"))?;
    let dimensions = probe.size(0);
    let (w, h) = (f64::from(dimensions.width.0), f64::from(dimensions.height.0));
    let scale = (1600. / w).min(900. / h);
    let raster_size = SvgSize::ExactSize(size(DevicePixels((w * scale).round().clamp(1., 1600.) as i32),
        DevicePixels((h * scale).round().clamp(1., 900.) as i32)));
    let image = renderer.render_parsed(&parsed, raster_size).map_err(|e| format!("栅格化 SVG：{e}"))?;
    let dimensions = image.size(0);
    let bytes = image.as_bytes(0).ok_or("SVG 栅格为空")?;
    let raster = color_raster(dimensions.width.0 as usize, dimensions.height.0 as usize, bytes)?;
    let playback = timeline.map(|timeline| Arc::new(SvgPlayback { timeline, renderer, width: raster.width, height: raster.height }));
    Ok(PreparedBackground::Svg { raster, playback })
}

/// GPUI's render_parsed already unassociates alpha and returns BGRA8.
/// Swap channels here; the GPU applies coverage once, after sRGB decode.
fn color_raster(width: usize, height: usize, bgra: &[u8]) -> Result<SvgRaster, String> {
    let pixels = width.checked_mul(height).ok_or("SVG 栅格尺寸异常")?;
    if width == 0 || height == 0 || width > 1600 || height > 900
        || pixels.checked_mul(4) != Some(bgra.len()) {
        return Err("SVG 彩色栅格尺寸超出 1600×900 范围".into());
    }
    let mut rgba = Vec::with_capacity(bgra.len());
    for pixel in bgra.chunks_exact(4) {
        let a = pixel[3];
        rgba.extend_from_slice(&if a == 0 { [0; 4] } else { [pixel[2], pixel[1], pixel[0], a] });
    }
    Ok(SvgRaster { width: width as u32, height: height as u32, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_dawn_is_default_and_has_no_svg_input() {
        let defaults = WallpaperSettings::default();
        assert!(defaults.is_dawn_procedural());
        assert_eq!(defaults.dawn_seed, 619);
        let no_svg = || -> SvgRenderer { panic!("procedural Dawn must not acquire an SVG renderer") };
        for settings in [defaults.clone(), WallpaperSettings { dawn_seed: u32::MAX, ..defaults }] {
            let mut source = prepare_background(&settings, no_svg).unwrap();
            assert!(matches!(source, PreparedBackground::DawnProcedural));
            assert!(source.take_playback().is_none());
        }
    }

    #[test]
    fn authored_svg_requires_local_path_and_self_contained_xml() {
        let settings = |path| WallpaperSettings { source: WallpaperSource::Svg(path), ..Default::default() };
        assert!(settings("/local/wallpaper.SVG".into()).validate().is_ok());
        for path in ["", "relative.svg", "/local/bad\0.svg", "/local/wallpaper.png"] {
            assert!(settings(path.into()).validate().is_err());
        }
        assert!(settings(format!("/{}.svg", "a".repeat(4096)).into()).validate().is_err());
        assert!(validate_svg("<svg><path id=\"outline\" fill=\"url(#paint)\"/><use href=\"#outline\"/></svg>").is_ok());
        for svg in ["<svg><image href=\"/private.png\"/></svg>", "<!DOCTYPE svg><svg/>",
            "<svg><use href=\"https://example.org/a.svg\"/></svg>",
            "<svg><script/></svg>", "<svg><path fill=\"url(file:///private)\"/></svg>"] {
            assert!(validate_svg(svg).is_err());
        }
    }

    #[test]
    fn raster_preserves_straight_color_and_full_canvas() {
        let raster = color_raster(3, 1, &[10, 20, 40, 128, 255, 255, 255, 0, 3, 5, 7, 255]).unwrap();
        assert_eq!((raster.width, raster.height), (3, 1));
        assert_eq!(raster.rgba, [40, 20, 10, 128, 0, 0, 0, 0, 7, 5, 3, 255]);
        assert!(color_raster(1601, 1, &vec![0; 1601 * 4]).is_err());
        assert!(color_raster(0, 1, &[]).is_err());
        assert!(color_raster(2, 1, &[0; 4]).is_err());
    }
}
