//! Standalone SVG source validation, shared by dot content and private previews.
/// GPUI exposes its parser with default usvg options, with no resolver override.
/// Accept standalone vector geometry, internal uses and paint servers. External
/// resources stay out of the SVG renderer's default filesystem resolver.
pub fn validate_svg(svg: &str) -> Result<(), String> {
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
