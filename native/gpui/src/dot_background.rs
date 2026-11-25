//! Local dot wallpaper content. Preparation is explicit and independent of frame rendering.
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::PathBuf};
use gpui::{App, DevicePixels, SvgSize, size};

pub(crate) mod ui;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DotSettings {
    pub text: String,
    pub svg_path: Option<PathBuf>,
    /// Stable preference value, shared with the renderer's animation choices.
    pub animation: String,
    /// Display intensity and local dot glow, expressed as integer percentages.
    pub brightness: u16,
    pub bloom: u16,
    /// Screen-space travel angle: 0 right, 90 down, 180 left, 270 up.
    pub gradient_direction: u16,
    pub gradient_animated: bool,
}

pub const ANIMATIONS: [(&str, &str); 6] = [
    ("cycle", "轮播"), ("wave", "波浪"), ("scan", "扫描"),
    ("ripple", "涟漪"), ("orbit", "环流"), ("static", "静态"),
];

impl Default for DotSettings {
    fn default() -> Self {
        Self {
            text: "Oneiron".into(), svg_path: None, animation: "cycle".into(),
            brightness: 220, bloom: 100, gradient_direction: 0, gradient_animated: true,
        }
    }
}

impl DotSettings {
    pub(crate) fn style(&self) -> pion_raytrace_lab::dot_matrix::DotStyle {
        pion_raytrace_lab::dot_matrix::DotStyle {
            brightness: f32::from(self.brightness) / 100.,
            bloom: f32::from(self.bloom) / 100.,
            gradient_direction: f32::from(self.gradient_direction),
            gradient_animated: self.gradient_animated,
        }
    }
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.text.len() > 4096 || self.text.chars().count() > 128 || self.text.chars().any(|c| c.is_control() && c != '\n') {
            return Err("文字请保持在 128 字符内，并使用可显示字符".into());
        }
        if !ANIMATIONS.iter().any(|(key, _)| *key == self.animation) {
            return Err("未知点阵动画".into());
        }
        if self.brightness > 400 || self.bloom > 300 || self.gradient_direction > 359 {
            return Err("亮度范围为 0–400%，Bloom 为 0–300%，方向为 0–359°".into());
        }
        if let Some(path) = &self.svg_path {
            if !path.is_absolute() || path.to_str().is_none() || path.extension().and_then(|s| s.to_str()).is_none_or(|s| !s.eq_ignore_ascii_case("svg")) {
                return Err("请填写本机 SVG 文件的完整 UTF-8 路径".into());
            }
        }
        Ok(())
    }
}

pub struct DotMask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

/// GPUI's SVG renderer shapes text with its system font database (including Unicode
/// fallback). The application uses an empty AssetSource, so no bundled fonts enter here.
/// Uploaded media and profile documents have no role in this path.
pub fn prepare_mask(settings: &DotSettings, cx: &App) -> Result<DotMask, String> {
    settings.validate()?;
    let source = if let Some(path) = &settings.svg_path {
        let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK)
            .open(path).map_err(|e| format!("读取 SVG：{e}"))?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        const LIMIT: u64 = 1024 * 1024;
        if !metadata.is_file() || metadata.len() > LIMIT { return Err("SVG 须为 1 MiB 内的普通文件".into()); }
        let mut bytes = Vec::new();
        file.by_ref().take(LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT { return Err("SVG 文件过大".into()); }
        let svg = String::from_utf8(bytes).map_err(|_| "SVG 须使用 UTF-8".to_owned())?;
        validate_svg(&svg)?;
        svg
    } else {
        if settings.text.trim().is_empty() { return Ok(DotMask { width: 1024, height: 256, alpha: vec![0; 1024 * 256] }); }
        // Large source canvas leaves room for long Unicode runs before the exact
        // visible glyph bounds are fitted into the central 70% of the mask.
        let escaped = escape_xml(&settings.text.replace('\n', " "));
        let width = settings.text.chars().count().max(8) * 192;
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"256\"><text x=\"16\" y=\"180\" font-family=\"sans-serif\" font-size=\"160\" font-weight=\"600\" font-style=\"italic\" fill=\"white\">{escaped}</text></svg>")
    };
    let renderer = cx.svg_renderer();
    let parsed = renderer.parse_svg(source.as_bytes()).map_err(|e| format!("解析 SVG：{e}"))?;
    let image = renderer.render_parsed(&parsed, SvgSize::Size(size(DevicePixels(2048), DevicePixels(512))))
        .map_err(|e| format!("栅格化 SVG：{e}"))?;
    let dimensions = image.size(0);
    let width = dimensions.width.0 as usize;
    let height = dimensions.height.0 as usize;
    let bytes = image.as_bytes(0).ok_or("SVG 栅格为空")?;
    fit_alpha(width, height, bytes)
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// GPUI exposes its parser with default usvg options, with no resolver override.
/// Accept standalone vector geometry, internal uses and paint servers. External
/// resources stay out of the SVG renderer's default filesystem resolver.
fn validate_svg(svg: &str) -> Result<(), String> {
    let lower = svg.to_ascii_lowercase();
    if ["<!doctype", "<!entity", "<image", "<svg:image", "<script", "<foreignobject", "@import", "@font-face", "\\"].iter().any(|token| lower.contains(token)) {
        return Err("SVG 请使用独立矢量与文字，移除外部资源与嵌入位图".into());
    }
    // XML attributes use quoted values. Allow local <use href='#shape'> and
    // gradient inheritance, while rejecting external resolver targets.
    for (offset, _) in lower.match_indices("href") {
        let tail = lower[offset + 4..].trim_start();
        let Some(value) = tail.strip_prefix('=').map(str::trim_start) else { continue; };
        let quote = value.chars().next().ok_or("SVG 引用为空")?;
        if quote != '\'' && quote != '"' { return Err("SVG 引用格式无效".into()); }
        let reference = value[1..].split(quote).next().unwrap_or_default().trim();
        if !reference.starts_with('#') || reference.contains('&') {
            return Err("SVG 引用请指向文档内部的 #id".into());
        }
    }
    for (offset, _) in lower.match_indices("url(") {
        let value = lower[offset + 4..].split_once(')').ok_or("SVG URL 格式无效")?.0.trim().trim_matches(['\'', '"']);
        if !value.starts_with('#') || value.len() < 2 || !value[1..].bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':')) {
            return Err("SVG 仅支持文档内的渐变、裁剪与遮罩引用".into());
        }
    }
    Ok(())
}

fn fit_alpha(width: usize, height: usize, bgra: &[u8]) -> Result<DotMask, String> {
    if width == 0 || height == 0 || width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(bgra.len()) {
        return Err("SVG 栅格尺寸异常".into());
    }
    let mut left = width;
    let mut top = height;
    let mut right = 0;
    let mut bottom = 0;
    for y in 0..height { for x in 0..width {
        if bgra[(y * width + x) * 4 + 3] > 0 {
            left = left.min(x); top = top.min(y); right = right.max(x + 1); bottom = bottom.max(y + 1);
        }
    } }
    let mut mask = DotMask { width: 1024, height: 256, alpha: vec![0; 1024 * 256] };
    if left == width { return Ok(mask); }
    let source_w = right - left;
    let source_h = bottom - top;
    let scale = (716. / source_w as f32).min(192. / source_h as f32);
    let target_w = (source_w as f32 * scale).round().max(1.) as usize;
    let target_h = (source_h as f32 * scale).round().max(1.) as usize;
    let offset_x = (1024 - target_w) / 2;
    let offset_y = (256 - target_h) / 2;
    for y in 0..target_h { for x in 0..target_w {
        let sx = left + (x as f32 / scale).floor() as usize;
        let sy = top + (y as f32 / scale).floor() as usize;
        mask.alpha[(offset_y + y) * 1024 + offset_x + x] = bgra[(sy.min(bottom - 1) * width + sx.min(right - 1)) * 4 + 3];
    } }
    Ok(mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_svg_resource_boundary() {
        let defaults = DotSettings::default();
        assert_eq!(defaults.text, "Oneiron");
        assert!(defaults.validate().is_ok());
        assert!(validate_svg("<svg><path id=\"image-outline\" fill=\"url(#paint)\"/><use href=\"#image-outline\"/></svg>").is_ok());
        for svg in ["<svg><image href=\"/private.png\"/></svg>", "<!DOCTYPE svg><svg/>",
            "<svg><use href=\"https://example.org/a.svg\"/></svg>",
            "<svg><script/></svg>", "<svg><path fill=\"url(file:///private)\"/></svg>"] {
            assert!(validate_svg(svg).is_err());
        }
    }

    #[test]
    fn style_preserves_control_values_and_default_energy() {
        let defaults = DotSettings::default();
        assert_eq!((defaults.brightness, defaults.bloom), (220, 100));
        assert_eq!(defaults.style(), pion_raytrace_lab::dot_matrix::DotStyle::default());
        let settings = DotSettings {
            brightness: 400, bloom: 300, gradient_direction: 315,
            gradient_animated: false, ..defaults
        };
        let style = settings.style();
        assert_eq!((style.brightness, style.bloom, style.gradient_direction), (4., 3., 315.));
        assert!(!style.gradient_animated);
        assert!(settings.validate().is_ok());
        for invalid in [DotSettings { brightness: 401, ..settings.clone() },
            DotSettings { bloom: 301, ..settings.clone() },
            DotSettings { gradient_direction: 360, ..settings }] {
            assert!(invalid.validate().is_err());
        }
    }

    #[test]
    fn alpha_fit_is_centered_and_retains_aspect() {
        let pixels = vec![255; 4 * 2 * 4];
        let mask = fit_alpha(4, 2, &pixels).unwrap();
        assert_eq!((mask.width, mask.height, mask.alpha.len()), (1024, 256, 1024 * 256));
        // A 2:1 source fits to 384 x 192, centered in the fixed mask.
        assert_eq!(mask.alpha[32 * 1024 + 320], 255);
        assert_eq!(mask.alpha[31 * 1024 + 320], 0);
        assert_eq!(mask.alpha[32 * 1024 + 319], 0);
        assert_eq!(mask.alpha[223 * 1024 + 703], 255);
        assert_eq!(mask.alpha[224 * 1024 + 703], 0);
    }
}
