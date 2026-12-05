//! Bounded, stateless sampling of inline SVG SMIL into static SVG frames.

use std::{collections::HashSet, fmt::Write as _, ops::Range};

use roxmltree::{Document, Node, ParsingOptions};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MAX_SOURCE_BYTES: usize = 1024 * 1024;
const MAX_NODES: u32 = 16_384;
const MAX_DEPTH: usize = 64;
const MAX_ATTRIBUTES: usize = 64;
const MAX_ANIMATION_ATTRIBUTE_BYTES: usize = 16_384;
const MAX_TRACKS: usize = 256;
const MAX_KEYS: usize = 128;
const MAX_NUMBER: f64 = 1e9;
const MAX_REPEAT: u32 = 1_000_000;

#[derive(Debug)]
pub(super) struct SvgAnimation {
    source: String,
    edits: Vec<Edit>,
    tracks: Vec<Track>,
    end: Option<f64>,
}

#[derive(Debug)]
struct Edit {
    range: Range<usize>,
    kind: EditKind,
}

#[derive(Debug, Clone, Copy)]
enum EditKind {
    RemoveAnimation,
    ReplaceValue(usize),
    InsertAttribute(usize),
}

#[derive(Debug)]
struct Track {
    attribute: &'static str,
    kind: ValueKind,
    keys: Vec<Key>,
    discrete: bool,
    begin: f64,
    duration: f64,
    end: Option<f64>,
    freeze: bool,
}

#[derive(Debug, Clone, Copy)]
enum ValueKind {
    Number,
    Translate,
    Scale,
    Rotate,
}

#[derive(Debug)]
struct Key {
    time: f64,
    value: [f64; 3],
}

impl SvgAnimation {
    pub(super) fn parse(source: &str) -> Result<Option<Self>, String> {
        if source.len() > MAX_SOURCE_BYTES {
            return Err("SVG 须在 1 MiB 以内".into());
        }
        check_tag_budget(source)?;
        // roxmltree 0.21.2 walks XML iteratively, with DTDs and entity resolution disabled.
        let doc = Document::parse_with_options(
            source,
            ParsingOptions { nodes_limit: MAX_NODES, ..Default::default() },
        )
        .map_err(|err| format!("解析 SVG XML：{err}"))?;
        let root = doc.root_element();
        if root.tag_name().name() != "svg" || !is_svg(root) {
            return Err("SVG 须以 <svg> 为根元素".into());
        }

        let mut tracks = Vec::new();
        let mut edits = Vec::new();
        let mut targets = HashSet::new();
        let mut end = Some(0.0_f64);
        let mut static_css = false;
        for node in doc.descendants() {
            if node.is_pi() {
                return Err("SVG XML 处理指令不受支持".into());
            }
            if !node.is_element() {
                continue;
            }
            if node.ancestors().take(MAX_DEPTH + 2).count() > MAX_DEPTH + 1 {
                return Err("SVG 元素嵌套过深".into());
            }
            let name = node.tag_name().name();
            static_css |= validate_element(node)?;
            match name {
                "animate" | "animateTransform" => {}
                "animateMotion" | "animateColor" | "set" | "discard" | "mpath" | "animation" | "audio" | "video" => {
                    return Err(format!("不支持 SVG 动画元素 <{name}>"));
                }
                _ => continue,
            }
            if tracks.len() == MAX_TRACKS {
                return Err("SVG 动画轨道过多".into());
            }
            let (target, track) = Track::parse(node).map_err(|err| format!("SVG <{name}>：{err}"))?;
            if !targets.insert((target.id(), track.attribute)) {
                return Err(format!("同一 SVG 元素重复动画属性 {}", track.attribute));
            }
            let index = tracks.len();
            if target.attributes().any(|attr| attr.name() == track.attribute && attr.namespace().is_some()) {
                return Err("SVG 动画目标属性须使用无前缀名称".into());
            }
            let edit = if let Some(attr) = target.attribute_node(track.attribute) {
                let range = attr.range_value();
                // roxmltree stores equals/whitespace length in a u8. A truncated
                // offset lands in the whitespace/equals, not the opening quote.
                let valid = source
                    .get(attr.range().start..range.start)
                    .and_then(|prefix| prefix.strip_prefix(track.attribute))
                    .is_some_and(|prefix| prefix.ends_with(['\'', '"']));
                if !valid || source.get(range.clone()).is_none() {
                    return Err("SVG 动画目标属性的 XML 范围无效".into());
                }
                Edit { range, kind: EditKind::ReplaceValue(index) }
            } else {
                let position = start_tag_end(source, target)?;
                Edit { range: position..position, kind: EditKind::InsertAttribute(index) }
            };
            end = end.zip(track.end).map(|(a, b)| a.max(b));
            edits.push(edit);
            edits.push(Edit { range: node.range(), kind: EditKind::RemoveAnimation });
            tracks.push(track);
        }
        if tracks.is_empty() {
            return Ok(None);
        }
        // Presentation attributes are the animation targets in this first
        // subset; CSS cascade can override those attributes on a static frame.
        if static_css { return Err("动画 SVG 请使用 SVG 呈现属性；CSS 样式仅用于静态 SVG".into()); }

        // Stable sort preserves document order for multiple insertions at one byte.
        edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
        if edits.windows(2).any(|pair| pair[0].range.end > pair[1].range.start) {
            return Err("SVG 动画的 XML 编辑范围重叠".into());
        }
        Ok(Some(Self { source: source.to_owned(), edits, tracks, end }))
    }

    /// Samples the document clock without mutating the source or any prior frame.
    pub(super) fn frame(&self, seconds: f64) -> String {
        let seconds = if seconds.is_finite() { seconds } else { 0.0 };
        let mut frame = String::with_capacity(self.source.len());
        let mut cursor = 0;
        for edit in &self.edits {
            frame.push_str(&self.source[cursor..edit.range.start]);
            cursor = edit.range.end;
            let (index, insert) = match edit.kind {
                EditKind::RemoveAnimation => continue,
                EditKind::ReplaceValue(index) => (index, false),
                EditKind::InsertAttribute(index) => (index, true),
            };
            let track = &self.tracks[index];
            if let Some(value) = track.sample(seconds) {
                if insert {
                    let _ = write!(frame, " {}=\"", track.attribute);
                }
                track.kind.write(&mut frame, value);
                if insert {
                    frame.push('"');
                }
            } else {
                frame.push_str(&self.source[edit.range.clone()]);
            }
        }
        frame.push_str(&self.source[cursor..]);
        frame
    }

    /// Latest finite end on the document clock; `None` if any track loops indefinitely.
    pub(super) fn end_seconds(&self) -> Option<f64> {
        self.end
    }
}

impl Track {
    fn parse<'a, 'input>(node: Node<'a, 'input>) -> Result<(Node<'a, 'input>, Self), String> {
        let transform = node.has_tag_name("animateTransform");
        let target = node.parent_element().ok_or("需要内联父元素目标")?;
        if !is_svg(node) || !is_svg(target) || matches!(target.tag_name().name(), "title" | "desc" | "metadata") {
            return Err("需要内联 SVG 父元素目标".into());
        }
        if node.children().any(|child| child.is_element() || (child.is_text() && child.text().is_some_and(|s| !s.trim().is_empty()))) {
            return Err("动画元素只支持空内容".into());
        }
        for attr in node.attributes() {
            if attr.value().len() > MAX_ANIMATION_ATTRIBUTE_BYTES {
                return Err("动画属性过长".into());
            }
            if attr.namespace().is_some()
                || !(matches!(attr.name(), "id" | "attributeName" | "attributeType" | "from" | "to"
                    | "values" | "keyTimes" | "calcMode" | "begin" | "dur" | "repeatCount" | "fill"
                    | "additive" | "accumulate") || transform && attr.name() == "type")
            {
                return Err(format!("不支持动画属性 {}", attr.name()));
            }
        }
        let attr = |name: &str| node.attribute(name).map(str::trim);
        if !matches!(attr("attributeType"), None | Some("auto" | "XML"))
            || !matches!(attr("additive"), None | Some("replace"))
            || !matches!(attr("accumulate"), None | Some("none"))
        {
            return Err("仅支持 XML 属性动画、替换模式及无累积重复".into());
        }
        let (attribute, kind) = if transform {
            if attr("attributeName") != Some("transform") {
                return Err("animateTransform 的 attributeName 须为 transform".into());
            }
            let kind = match attr("type") {
                Some("translate") => ValueKind::Translate,
                Some("scale") => ValueKind::Scale,
                Some("rotate") => ValueKind::Rotate,
                _ => return Err("仅支持 translate、scale、rotate 变换".into()),
            };
            ("transform", kind)
        } else {
            let attribute = match attr("attributeName") {
                Some("opacity") => "opacity",
                Some("fill-opacity") => "fill-opacity",
                Some("stroke-opacity") => "stroke-opacity",
                Some("x") => "x",
                Some("y") => "y",
                Some("cx") => "cx",
                Some("cy") => "cy",
                Some("width") => "width",
                Some("height") => "height",
                Some("r") => "r",
                _ => return Err("不支持的数值 attributeName".into()),
            };
            (attribute, ValueKind::Number)
        };
        let discrete = match attr("calcMode") {
            None | Some("linear") => false,
            Some("discrete") => true,
            _ => return Err("calcMode 仅支持 linear 或 discrete".into()),
        };
        let values = match (attr("values"), attr("from"), attr("to")) {
            (Some(list), None, None) => parse_list(list, |value| kind.parse(value), "values")?,
            (None, Some(from), Some(to)) => vec![kind.parse(from)?, kind.parse(to)?],
            _ => return Err("需要 values 或完整的 from/to".into()),
        };
        if matches!(attribute, "width" | "height" | "r") && values.iter().any(|v| v[0] < 0.0) {
            return Err("width、height 和 r 的动画值须为非负数".into());
        }
        let times = if let Some(list) = attr("keyTimes") {
            let times = parse_list(list, number, "keyTimes")?;
            if times.len() != values.len()
                || times[0] != 0.0
                || times[times.len() - 1] > 1.0
                || !discrete && times.len() > 1 && times[times.len() - 1] != 1.0
                || times.windows(2).any(|pair| pair[0] > pair[1])
            {
                return Err("keyTimes 须与值逐一对应，从 0 非递减排列；线性多关键值须以 1 结束".into());
            }
            times
        } else {
            // A discrete key owns an interval: with N values the starts are i/N.
            let divisions = if discrete { values.len() } else { values.len().saturating_sub(1) }.max(1);
            (0..values.len()).map(|i| i as f64 / divisions as f64).collect()
        };
        let keys = times.into_iter().zip(values).map(|(time, value)| Key { time, value }).collect();

        let begin = clock(attr("begin").unwrap_or("0")).ok_or("begin 须为数值时钟偏移")?;
        let duration = attr("dur").and_then(clock).filter(|&value| value > 0.0)
            .ok_or("dur 须为正数时钟值")?;
        // The first repeat must be representable on the same clock as begin.
        if begin + duration == begin || duration < f64::MIN_POSITIVE {
            return Err("dur 精度超出 SVG 动画时钟范围".into());
        }
        let end = match attr("repeatCount") {
            Some("indefinite") => None,
            value => {
                let repeat = value.unwrap_or("1").parse::<u32>().ok()
                    .filter(|&count| (1..=MAX_REPEAT).contains(&count))
                    .ok_or("repeatCount 须为正整数（至多 1000000）或 indefinite")?;
                Some(begin + duration * f64::from(repeat))
            }
        };
        let freeze = match attr("fill") {
            None | Some("remove") => false,
            Some("freeze") => true,
            _ => return Err("动画 fill 仅支持 freeze 或 remove".into()),
        };
        Ok((target, Self { attribute, kind, keys, discrete, begin, duration, end, freeze }))
    }

    fn sample(&self, seconds: f64) -> Option<[f64; 3]> {
        if seconds < self.begin {
            return None;
        }
        let elapsed = seconds - self.begin;
        // Small floating-point errors around a decimal cycle boundary should
        // select the new cycle, or the fill state at the final boundary.
        let tolerance = (4.0 * f64::EPSILON * seconds.abs().max(self.begin.abs()).max(self.duration))
            .min(self.duration * 1e-9);
        if self.end.is_some_and(|end| seconds >= end || end - seconds <= tolerance) {
            return self.freeze.then(|| self.keys[self.keys.len() - 1].value);
        }
        let remainder = elapsed % self.duration;
        let phase = if self.duration - remainder <= tolerance { 0.0 } else { remainder / self.duration };
        let key_phase = if self.discrete && phase > 0.0 { phase + tolerance / self.duration } else { phase };
        let left_index = self.keys.partition_point(|key| key.time <= key_phase) - 1;
        let left = &self.keys[left_index];
        if !self.discrete {
            if let Some(right) = self.keys.get(left_index + 1) {
                let mix = (phase - left.time) / (right.time - left.time);
                return Some(std::array::from_fn(|i| left.value[i] + (right.value[i] - left.value[i]) * mix));
            }
        }
        Some(left.value)
    }
}

impl ValueKind {
    fn parse(self, text: &str) -> Result<[f64; 3], String> {
        if matches!(self, Self::Number) {
            return Ok([number(text)?, 0.0, 0.0]);
        }
        let mut parts = [0.0; 3];
        let mut len = 0;
        for group in text.split(',') {
            if group.trim().is_empty() {
                return Err("SVG 变换参数缺失".into());
            }
            for token in group.split_ascii_whitespace() {
                if len == parts.len() {
                    return Err("SVG 变换参数过多".into());
                }
                parts[len] = number(token)?;
                len += 1;
            }
        }
        match (self, len) {
            (Self::Translate, 1 | 2) | (Self::Scale, 2) | (Self::Rotate, 1 | 3) => Ok(parts),
            (Self::Scale, 1) => Ok([parts[0], parts[0], 0.0]),
            _ => Err("SVG 变换参数数量无效".into()),
        }
    }

    fn write(self, frame: &mut String, value: [f64; 3]) {
        let (prefix, n) = match self {
            Self::Number => ("", 1),
            Self::Translate => ("translate(", 2),
            Self::Scale => ("scale(", 2),
            Self::Rotate => ("rotate(", 3),
        };
        frame.push_str(prefix);
        for (i, &number) in value[..n].iter().enumerate() {
            if i != 0 {
                frame.push(' ');
            }
            if number != 0.0 && number.abs() < 1e-6 {
                let _ = write!(frame, "{number:e}");
            } else {
                let _ = write!(frame, "{number}");
            }
        }
        if n > 1 {
            frame.push(')');
        }
    }
}

fn parse_list<T>(text: &str, parse: impl Fn(&str) -> Result<T, String>, field: &str) -> Result<Vec<T>, String> {
    let mut values = Vec::new();
    for token in text.strip_suffix(';').unwrap_or(text).split(';') {
        if values.len() == MAX_KEYS {
            return Err(format!("{field} 的 SVG 动画关键值过多"));
        }
        values.push(parse(token.trim())?);
    }
    Ok(values)
}

fn number(text: &str) -> Result<f64, String> {
    text.parse::<f64>().ok().filter(|v| v.abs() <= MAX_NUMBER)
        .ok_or_else(|| "SVG 动画值须为有限的无单位数值".into())
}

fn clock(text: &str) -> Option<f64> {
    let (sign, text) = if let Some(value) = text.strip_prefix('-') {
        (-1.0, value)
    } else {
        (1.0, text.strip_prefix('+').unwrap_or(text))
    };
    // A clock magnitude is unsigned; signs are permitted only on the offset itself.
    let component = |s: &str| {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
            .then(|| number(s).ok()).flatten()
    };
    let total = if let Some((head, seconds)) = text.rsplit_once(':') {
        let (hours, minutes) = head.split_once(':').unwrap_or(("0", head));
        let integer = |s: &str| -> Option<f64> {
            if s.bytes().all(|b| b.is_ascii_digit()) { component(s) } else { None }
        };
        let minutes = integer(minutes)?;
        let seconds = component(seconds)?;
        if minutes >= 60.0 || seconds >= 60.0 {
            return None;
        }
        integer(hours)? * 3600.0 + minutes * 60.0 + seconds
    } else {
        let (value, scale) = [("ms", 0.001), ("min", 60.0), ("h", 3600.0), ("s", 1.0)]
            .into_iter().find_map(|(unit, scale)| text.strip_suffix(unit).map(|v| (v, scale)))
            .unwrap_or((text, 1.0));
        component(value)? * scale
    };
    (total <= MAX_NUMBER).then_some(sign * total)
}

fn is_svg(node: Node<'_, '_>) -> bool {
    matches!(node.tag_name().namespace(), None | Some(SVG_NS))
}

fn validate_element(node: Node<'_, '_>) -> Result<bool, String> {
    let tag = node.tag_name().name();
    if matches!(tag, "script" | "link" | "foreignObject" | "image" | "feImage" | "handler" | "listener") {
        return Err(format!("不支持 SVG 元素 <{tag}>；仅支持独立的矢量内容"));
    }
    let mut css = tag == "style";
    if css {
        let style: String = node.children().filter_map(|child| child.text()).collect();
        validate_css(&style)?;
    }
    for attr in node.attributes() {
        let name = attr.name();
        let value = attr.value().trim();
        if name.starts_with("on") || matches!(name, "base" | "src") {
            return Err(format!("不支持 SVG 属性 {name}"));
        }
        if name == "href" && !local_fragment(value) {
            return Err("SVG href 仅支持文档内片段引用".into());
        }
        if name == "style" { css = true; validate_css(value)?; }
        else if value.as_bytes().windows(4).any(|v| v.eq_ignore_ascii_case(b"url(")) { validate_urls(value)?; }
    }
    Ok(css)
}

fn validate_css(value: &str) -> Result<(), String> {
    let lower = value.to_ascii_lowercase();
    if ['\\', '@'].into_iter().any(|c| lower.contains(c))
        || lower.contains("animation") || lower.contains("transition") {
        return Err("SVG CSS 仅支持本地静态样式".into());
    }
    validate_urls(&lower)
}

fn validate_urls(value: &str) -> Result<(), String> {
    for (at, token) in value.to_ascii_lowercase().match_indices("url(") {
        let Some((url, _)) = value[at + token.len()..].split_once(')') else {
            return Err("SVG url() 缺少右括号".into());
        };
        let url = url.trim();
        let url = url.strip_prefix('\'').and_then(|v| v.strip_suffix('\''))
            .or_else(|| url.strip_prefix('"').and_then(|v| v.strip_suffix('"'))).unwrap_or(url);
        if !local_fragment(url) { return Err("SVG url() 仅支持文档内片段引用".into()); }
    }
    Ok(())
}

fn local_fragment(value: &str) -> bool {
    value.strip_prefix('#').is_some_and(|id| {
        !id.is_empty() && !id.contains(|c: char| c.is_whitespace() || matches!(c, '#' | '\'' | '"' | '(' | ')'))
    })
}

// Bound raw attributes (including xmlns declarations) before roxmltree's
// duplicate-attribute and namespace checks. XML syntax remains roxmltree's job.
fn check_tag_budget(mut source: &str) -> Result<(), String> {
    while let Some(start) = source.find('<') {
        let tag = &source[start..];
        if let Some((body, end)) = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")]
            .into_iter().find_map(|(start, end)| tag.strip_prefix(start).map(|body| (body, end)))
        {
            source = body.split_once(end).ok_or("SVG XML 标记未闭合")?.1;
        } else if tag.starts_with("<!") {
            return Err("SVG XML 声明或 DTD 不受支持".into());
        } else {
            source = &tag[tag_end(tag)? + 1..];
        }
    }
    Ok(())
}

fn start_tag_end(source: &str, target: Node<'_, '_>) -> Result<usize, String> {
    let range = target.range();
    Ok(range.start + tag_end(&source[range.clone()])?)
}

fn tag_end(tag: &str) -> Result<usize, String> {
    let mut quote = None;
    let mut attributes = 0;
    for (i, byte) in tag.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), close) if open == close => quote = None,
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'>') => return Ok(i),
            (None, b'=') => {
                attributes += 1;
                if attributes > MAX_ATTRIBUTES {
                    return Err("SVG 元素属性过多".into());
                }
            }
            _ => {}
        }
    }
    Err("SVG XML 标签未闭合".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_one_parent_without_mutating_source_or_other_attributes() {
        let source = "<svg><rect id='海>面' x = '2' opacity=''><animate attributeName='x' from='2' to='10' begin='500ms' dur='1s' repeatCount='2'/><animate attributeName='width' from='2' to='10' dur='1s' fill='freeze'/><animate attributeName='opacity' from='0' to='1' dur='1s'/><animateTransform attributeName='transform' type='translate' values='0;4, 2;8' keyTimes='0;.5;1' dur='1s' fill='freeze'/></rect></svg>";
        let timeline = SvgAnimation::parse(source).unwrap().unwrap();
        assert_eq!(timeline.end_seconds(), Some(2.5));
        assert_eq!(timeline.frame(0.5), "<svg><rect id='海>面' x = '2' opacity='0.5' width=\"6\" transform=\"translate(4 2)\"></rect></svg>");
        assert_eq!(timeline.frame(2.0), "<svg><rect id='海>面' x = '6' opacity='' width=\"10\" transform=\"translate(8 0)\"></rect></svg>");
        assert_eq!(timeline.frame(2.5), "<svg><rect id='海>面' x = '2' opacity='' width=\"10\" transform=\"translate(8 0)\"></rect></svg>");
        assert_eq!(timeline.source, source);
    }

    #[test]
    fn discrete_defaults_and_decimal_repeat_boundaries() {
        let source = "<svg><g><animate attributeName='opacity' values='0;.5;1' calcMode='discrete' dur='100ms' repeatCount='indefinite'/></g></svg>";
        let timeline = SvgAnimation::parse(source).unwrap().unwrap();
        assert_eq!(timeline.end_seconds(), None);
        for (time, opacity) in [(0.03, "0"), (0.04, "0.5"), (0.07, "1"), (0.3, "0")] {
            assert_eq!(timeline.frame(time), format!("<svg><g opacity=\"{opacity}\"></g></svg>"));
        }
    }

    #[test]
    fn transform_defaults_and_negative_begin() {
        let source = "<svg><g><animateTransform attributeName='transform' type='rotate' from='0' to='90 10 20' begin='-500ms' dur='00:01' fill='freeze'/></g><g><animateTransform attributeName='transform' type='scale' from='2' to='4,6' dur='1s'/></g></svg>";
        let timeline = SvgAnimation::parse(source).unwrap().unwrap();
        assert_eq!(timeline.end_seconds(), Some(1.0));
        assert!(timeline.frame(0.0).contains("rotate(45 5 10)"));
        assert!(timeline.frame(0.5).contains("rotate(90 10 20)"));
        assert!(timeline.frame(0.5).contains("scale(3 4)"));
    }

    #[test]
    fn looping_svg_and_static_documents_use_only_authored_animation() {
        let source = "<svg><!-- <animate/> --><desc><![CDATA[<animate/>]]></desc><path d='M0 0H10V10Z'/></svg>";
        assert!(SvgAnimation::parse(source).unwrap().is_none());
        let styled = "<svg><style>.g { fill: #ff7520 }</style><rect class='g' style='opacity: .7'/></svg>";
        assert!(SvgAnimation::parse(styled).unwrap().is_none());
        let source = "<svg><rect fill='#ff7520'><animate attributeName='opacity' from='0' to='1' dur='4s' repeatCount='indefinite'/></rect></svg>";
        let timeline = SvgAnimation::parse(source).unwrap().unwrap();
        assert_eq!(timeline.end_seconds(), None);
        let first = timeline.frame(0.0);
        assert!(first.contains("#ff7520"));
        assert!(!first.contains("<animate"));
        assert_ne!(first, timeline.frame(2.0));
        assert_eq!(first, timeline.frame(4.0));
    }

    #[test]
    fn rejects_unsupported_semantics_and_unbounded_xml_depth() {
        for body in [
            "<animateMotion dur='1s'/>",
            "<animate href='#other' attributeName='x' from='0' to='1' dur='1s'/>",
            "<animate attributeName='x' from='0' to='1' dur='1s' begin='click'/>",
            "<animate attributeName='x' from='0' to='1' dur='1s' keyTimes='0;.7'/>",
            "<animate attributeName='x' from='0' to='1' dur='1s' additive='sum'/>",
            "<animate attributeName='x' from='0' to='1' dur='1s'/><animate attributeName='x' from='1' to='2' dur='1s'/>",
            "<style>rect { opacity: 1 }</style><animate attributeName='x' from='0' to='1' dur='1s'/>",
            "<style>rect { animation: move 1s }</style>",
            "<rect style='fill: URL(&#39;external.svg#paint&#39;)'/>",
            "<rect fill='url(&#39;external.svg#paint&#39;)'/>",
        ] {
            assert!(SvgAnimation::parse(&format!("<svg><rect>{body}</rect></svg>")).is_err(), "{body}");
        }
        let deep = format!("<svg>{}{}</svg>", "<g>".repeat(MAX_DEPTH), "</g>".repeat(MAX_DEPTH));
        assert!(SvgAnimation::parse(&deep).is_err());
        let attrs: String = (0..=MAX_ATTRIBUTES).map(|i| format!(" a{i}='x' ")).collect();
        assert!(SvgAnimation::parse(&format!("<svg{attrs}/>")).is_err());
    }
}
