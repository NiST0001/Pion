//! SVG XML parsing shared by backgrounds and private previews.
/// GPUI/usvg owns element, style and resource compatibility. Parsing XML here
/// adds no element whitelist and supplies no script or animation runtime.
pub fn validate_svg(svg: &str) -> Result<(), String> {
    let document = roxmltree::Document::parse_with_options(svg,
        roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() })
        .map_err(|error| format!("解析 SVG XML：{error}"))?;
    if document.root_element().tag_name().name() != "svg" {
        return Err("SVG 须以 <svg> 为根元素".into());
    }
    Ok(())
}
