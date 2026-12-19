//! Picture controls share the clip inspector's autosave. Bypassing keeps the settings in the project.
use super::*;
use gpui::{Bounds, DispatchPhase, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point, canvas, fill, linear_color_stop, linear_gradient, point, size};

const SECTIONS: &[(&str, &str)] = &[("grade", "调色"), ("mask", "蒙版"), ("key", "抠像")];
const TONES: &[(&str, &str)] = &[("shadows", "阴影"), ("midtones", "中间调"), ("highlights", "高光")];

fn tone(field: &str) -> bool { TONES.iter().any(|&(name, _)| name == field) }

fn hald_image(asset: &Value) -> bool {
    let side = frame(&asset["width"]);
    kind(asset) == "image" && side == frame(&asset["height"]) && (2_i64..=16).any(|n| n.pow(3) == side)
        && label(&asset["path"]).rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png"))
}

fn defaults(section: &str) -> Value {
    match section {
        "grade" => json!({}),
        "mask" => json!({"shape":"ellipse", "x":0.1, "y":0.1, "width":0.8, "height":0.8}),
        _ => json!({"color":"#00FF00", "similarity":0.1, "blend":0.05}),
    }
}

fn params(section: &str) -> &'static [(&'static str, &'static str)] {
    match section {
        "grade" => &[("lift", "黑位"), ("gamma", "伽马"), ("gain", "增益"), ("temperature", "色温"),
            ("tint", "色调"), ("curve", "RGB 曲线 · 输入/输出")],
        "mask" => &[("x", "左 X"), ("y", "上 Y"), ("width", "宽"), ("height", "高"), ("feather", "向内羽化")],
        _ => &[("color", "颜色 #RRGGBB"), ("similarity", "相似度"), ("blend", "边缘过渡")],
    }
}

fn initial(settings: &Value, field: &str) -> String {
    if field == "points" {
        return rows(&settings[field]).iter().map(|v| format!("{}/{}", v["x"], v["y"])).collect::<Vec<_>>().join(" ");
    }
    if tone(field) {
        return match rows(&settings[field]) { [r, g, b] => format!("{r} {g} {b}"), _ => "0 0 0".into() };
    }
    match &settings[field] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ if matches!(field, "gamma" | "gain") => "1".into(),
        _ if field == "curve" => String::new(),
        _ => "0".into(),
    }
}

fn offsets(text: &str) -> Result<[f64; 3], String> {
    let error = "色轮请用空格隔开三个 −1 至 1 的 RGB 偏移量";
    let mut parts = text.split_whitespace();
    let mut rgb = [0.; 3];
    for channel in &mut rgb {
        *channel = parts.next().and_then(|s| s.parse::<f64>().ok()).filter(|v| v.abs() <= 1.).ok_or(error)?;
    }
    if parts.next().is_some() { return Err(error.into()); }
    Ok(rgb)
}

fn vertices(text: &str) -> Result<Vec<[f64; 2]>, String> {
    let error = "顶点请按 0–1 的 X/Y 填写，例如 0/0 1/0 0.5/1";
    let unit = |s: &str| s.parse::<f64>().ok().filter(|n| (0.0..=1.).contains(n)).ok_or(error);
    text.split_whitespace().map(|s| {
        let (x, y) = s.split_once('/').ok_or(error)?;
        Ok([unit(x)?, unit(y)?])
    }).collect()
}

fn parameter(field: &str, text: &str) -> Result<Value, String> {
    if tone(field) { return Ok(json!(offsets(text)?)); }
    if field == "points" {
        return Ok(Value::Array(vertices(text)?.into_iter().map(|[x, y]| json!({"x":x,"y":y})).collect()));
    }
    if field == "color" {
        if !text.strip_prefix('#').is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit())) {
            return Err("抠像颜色请用 #RRGGBB，例如 #00FF00".into());
        }
        return Ok(json!(text));
    }
    if field == "curve" {
        let error = "曲线请按输入递增填写 0–1 控制点，例如 0/0 0.5/0.6 1/1";
        let mut previous = -1;
        let points = text.split_whitespace();
        if points.clone().nth(1).is_none() { return Err(error.into()); }
        let unit = |s: &str| s.parse::<f64>().ok().filter(|n| (0.0..=1.).contains(n)).ok_or(error);
        for point in points {
            let (x, y) = point.split_once('/').ok_or(error)?;
            let index = (unit(x)? * 255.) as i32;
            unit(y)?;
            if index <= previous { return Err(error.into()); }
            previous = index;
        }
        return Ok(json!(text));
    }
    let n = effects::number(field, text)?;
    match field {
        "gamma" if n <= 0. => Err("伽马须大于 0".into()),
        "gain" if n < 0. => Err("增益须大于等于 0".into()),
        "lift" | "temperature" | "tint" if n.abs() > 1. => Err("黑位、色温和色调范围为 -1 至 1".into()),
        "gamma" | "gain" | "lift" | "temperature" | "tint" => Ok(json!(n)),
        _ if !(0.0..=1.).contains(&n) => Err("蒙版与抠像参数范围为 0–1".into()),
        _ => Ok(json!(n)),
    }
}

fn apply_color(clip: &mut Value, state: &Value, read: impl Fn(&str, &str) -> Option<String>) -> Result<(), String> {
    for &(section, _) in SECTIONS {
        // An editor retained while scrubbing applies only to the settings it opened.
        if state["source"][section] != clip[section] { continue; }
        let mut settings = state[section].clone();
        if settings.is_null() {
            if clip[section].is_object() { clip.as_object_mut().unwrap().remove(section); }
            continue;
        }
        let extra = match section { "grade" => TONES, "mask" => &[("points", "顶点")][..], _ => &[] };
        for &(field, _) in params(section).iter().chain(extra) {
            let Some(value) = read(section, field) else { continue };
            let text = value.trim();
            if text == initial(&settings, field) { continue; }
            if text.is_empty() && (section == "grade" || field == "feather") {
                settings.as_object_mut().unwrap().remove(field);
            } else {
                settings[field] = parameter(field, text)?;
            }
        }
        if settings["shape"] == "polygon" && settings["enabled"] != false && rows(&settings["points"]).len() < 3 {
            return Err("路径蒙版至少需要三个顶点".into());
        }
        clip[section] = settings;
    }
    if state["source"]["blend"] == clip["blend"] && state["blend"].is_string() {
        clip["blend"] = state["blend"].clone();
    }
    Ok(())
}

// The geometry editor and keyboard field share one draft. A drawn line appends vertices;
// starting on a handle instead moves only that vertex, including after reopening a clip.
#[derive(Clone, Copy)]
enum Stroke { Draw, Vertex(usize), Erase(usize), Wheel }

pub(super) fn screen(bounds: Bounds<Pixels>, [x, y]: [f64; 2]) -> Point<Pixels> {
    point(bounds.left() + bounds.size.width * x as f32, bounds.top() + bounds.size.height * y as f32)
}

fn wheel(x: f64, y: f64) -> [f64; 3] {
    let scale = x.hypot(y).max(1.);
    let v = y * 3_f64.sqrt();
    [x / scale, (-x - v) / (2. * scale), (-x + v) / (2. * scale)]
}

fn hit_vertex(text: &str, bounds: Bounds<Pixels>, position: Point<Pixels>) -> Option<usize> {
    vertices(text).ok()?.iter().position(|&p| {
        let delta = screen(bounds, p) - position;
        delta.x.as_f32().hypot(delta.y.as_f32()) <= 6.
    })
}

fn draw_input(input: &Entity<InputState>, bounds: Bounds<Pixels>, position: Point<Pixels>,
    stroke: Stroke, window: &mut Window, cx: &mut App) -> Option<Stroke> {
    let unit = |t: f32| (t.clamp(0., 1.) as f64 * 100_000.).round() / 100_000.;
    let x = unit((position.x - bounds.left()) / bounds.size.width);
    let y = unit((position.y - bounds.top()) / bounds.size.height);
    let text = if matches!(stroke, Stroke::Wheel) {
        let [r, g, b] = wheel(2. * x - 1., 2. * y - 1.);
        format!("{r:.3} {g:.3} {b:.3}")
    } else {
        let mut points = vertices(&input.read(cx).value()).ok()?;
        match stroke {
            Stroke::Vertex(i) => *points.get_mut(i)? = [x, y],
            Stroke::Erase(i) => { points.remove(i); }
            _ => {
                if let Some(&last) = points.last() {
                    let delta = screen(bounds, last) - screen(bounds, [x, y]);
                    if delta.x.as_f32().hypot(delta.y.as_f32()) < 8. { return Some(stroke); }
                }
                points.push([x, y]);
            }
        }
        points.iter().map(|[x, y]| format!("{x}/{y}")).collect::<Vec<_>>().join(" ")
    };
    input.update(cx, |field, cx| {
        field.set_value(text, window, cx);
        cx.emit(gpui_base::input::InputEvent::Change);
    });
    window.refresh();
    Some(stroke)
}

pub(super) fn handle(window: &mut Window, center: Point<Pixels>, color: u32) {
    for (radius, ink) in [(5., 0), (4., 0xffffff), (2.5, color)] {
        window.paint_quad(fill(Bounds::centered_at(center, size(px(radius * 2.), px(radius * 2.))), rgb(ink)).corner_radii(px(radius)));
    }
}

fn paint_pad(bounds: Bounds<Pixels>, text: &str, polygon: bool, ink: u32, window: &mut Window) {
    if polygon {
        let Ok(points) = vertices(text) else { return };
        let Some(&first) = points.first() else { return };
        if points.len() > 1 {
            for (width, color) in [(3., 0), (1.5, ink)] {
                let mut path = PathBuilder::stroke(px(width));
                path.move_to(screen(bounds, first));
                for &p in &points[1..] { path.line_to(screen(bounds, p)); }
                if points.len() > 2 { path.close(); }
                if let Ok(path) = path.build() { window.paint_path(path, rgb(color)); }
            }
        }
        for p in points { handle(window, screen(bounds, p), ink); }
    } else {
        let step = std::f64::consts::TAU / 36.;
        let edge = |a: f64| screen(bounds, [0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]);
        for i in 0..36 {
            let a = i as f64 * step;
            let [r, g, b] = wheel(a.cos(), a.sin()).map(|c| ((1. + c) * 127.5).round() as u32);
            let mut path = PathBuilder::fill();
            path.move_to(bounds.center());
            path.line_to(edge(a - step * 0.5));
            path.line_to(edge(a + step * 0.5));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, linear_gradient(90. + a.to_degrees() as f32,
                    linear_color_stop(rgb(0x808080), 0.), linear_color_stop(rgb(r << 16 | g << 8 | b), 1.)));
            }
        }
        let [r, g, b] = offsets(text).unwrap_or_default();
        let (x, y) = ((2. * r - g - b) / 3., (b - g) / 3_f64.sqrt());
        let diameter = 2. * x.hypot(y).max(1.);
        handle(window, screen(bounds, [0.5 + x / diameter, 0.5 + y / diameter]), 0);
    }
}

impl CreationPanel {
    fn color_pad(&mut self, scope: &str, clip: &Value, section: &'static str, settings: &Value,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let polygon = section == "mask";
        let mut bar = style::actions().gap_1();
        let mut field = "points";
        if !polygon {
            field = TONES.iter().find(|(k, _)| self.form[scope]["tone"] == *k).map_or("midtones", |t| t.0);
            for &(name, label) in TONES {
                let owner = scope.to_owned();
                bar = bar.child(self.property_action(format!("{scope}{name}"), label, window, cx,
                    move |this, _| this.form[&owner]["tone"] = json!(name)).px_1().selected(name == field)
                    .when(name == field, |b| b.underline()));
            }
        }
        let key = format!("{scope}{section}/{field}");
        let title = if polygon { "顶点 X/Y · 空格分隔" } else { "色轮 RGB 偏移 · −1 至 1" };
        let editor = self.live_field(&key, title, &initial(settings, field), window, cx).flex_none();
        let input = self.fields[&key].clone();
        let owner = scope.to_owned();
        bar = bar.child(self.property_action(format!("{key}-clear"), if polygon { "重绘" } else { "归零" }, window, cx, move |this, _| {
            this.fields.remove(&key);
            this.form[&owner][section].as_object_mut().unwrap().remove(field);
        }).px_1());
        let pad = if polygon {
            let asset = find(&self.data["project"]["assets"], label(&clip["assetId"])).unwrap_or(&Value::Null);
            let ratio = asset["width"].as_f64().zip(asset["height"].as_f64()).map_or(16. / 9., |(w, h)| (w / h) as f32);
            div().w_full().max_w(px(180. * ratio)).aspect_ratio(ratio).bg(rgb(0))
                .child(self.thumb(label(&asset["thumbnail"]), 180., 180.).absolute().inset_0().size_full())
        } else { div().size(px(110.)) };
        let measured = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let capture = measured.clone();
        let drag = window.use_keyed_state(format!("picture-drag-{:?}", input.entity_id()), cx, |_, _| Cell::new(None::<Stroke>));
        let press = drag.clone();
        let source = input.clone();
        let erase = input.clone();
        let erase_bounds = measured.clone();
        let enabled = self.ready();
        let ink = self.palette.colors().accent;
        let pad = pad.relative().flex_none().when(enabled, |d| d.cursor(gpui::CursorStyle::Crosshair)
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if !this.ready() { return; }
                window.prevent_default();
                let bounds = measured.get();
                let hit = if polygon { hit_vertex(&source.read(cx).value(), bounds, e.position) } else { None };
                let gesture = hit.map(Stroke::Vertex).or_else(|| draw_input(&source, bounds, e.position,
                    if polygon { Stroke::Draw } else { Stroke::Wheel }, window, cx));
                press.read(cx).set(gesture);
                cx.stop_propagation();
            })))
            .when(enabled && polygon, |d| d.on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                let bounds = erase_bounds.get();
                if this.ready() && let Some(i) = hit_vertex(&erase.read(cx).value(), bounds, e.position) {
                    let _ = draw_input(&erase, bounds, e.position, Stroke::Erase(i), window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            })))
            .child(canvas(move |bounds, _, _| capture.set(bounds), move |bounds, _, window, cx| {
                paint_pad(bounds, &input.read(cx).value(), polygon, ink, window);
                if !enabled { drag.read(cx).set(None); return; }
                let motion = drag.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture { return; }
                    let Some(stroke) = motion.read(cx).take() else { return };
                    if e.pressed_button == Some(MouseButton::Left) {
                        let gesture = draw_input(&input, bounds, e.position, stroke, window, cx);
                        motion.read(cx).set(gesture);
                    }
                });
                let release = drag.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left { release.read(cx).set(None); }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| drag.read(cx).set(None));
            }).absolute().inset_0().size_full());
        div().flex().flex_col().gap_1().flex_none().child(bar)
            .child(div().flex().justify_center().flex_none().child(pad)).child(editor)
    }

    fn grade_lut(&self, scope: &str, settings: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let project = &self.data["project"];
        let assets = &project["assets"];
        let open = self.form[scope]["lutRevision"] == project["revision"];
        let owner = scope.to_owned();
        let title = if open { "收起 LUT" } else { "选择 LUT" };
        let mut bar = style::actions().gap_1().child(self.property_action(format!("{scope}lut"), title, window, cx, move |this, cx| {
            this.form[&owner]["lutRevision"] = if open { Value::Null } else { this.data["project"]["revision"].clone() };
            if !open { this.send("proxies.list", json!({}), cx); }
        }).px_2().selected(open));
        if let Some(key) = settings["lutId"].as_str() {
            let owner = scope.to_owned();
            let name = find(assets, key).filter(|a| hald_image(a)).map_or("失效素材", |a| label(&a["name"]));
            bar = bar.child(self.property_action(format!("{scope}clear-lut"), "清除 LUT", window, cx, move |this, _| {
                this.form[&owner]["grade"].as_object_mut().unwrap().remove("lutId");
            }).px_2()).child(hint(name, self.palette));
        }
        let mut body = div().flex().flex_col().flex_none().gap_1().child(bar)
            .child(hint("标准 Hald CLUT 方形 PNG，边长 n³（n 为 2–16 的整数），如 512×512。", self.palette));
        let status = &self.data["proxies"];
        if !open || status["projectId"] != project["id"] || status["revision"] != project["revision"] { return body; }
        let online: std::collections::BTreeSet<_> = rows(&status["items"]).iter()
            .filter(|item| item["offline"] == false).map(id).collect();
        let mut choices = self.page_assets().map(|(_, a)| a).filter(|a| hald_image(a) && online.contains(id(a))).peekable();
        if choices.peek().is_none() { return body.child(hint("请先为本视频导入、链接或重连 Hald 图。", self.palette)); }
        for image in choices {
            let owner = scope.to_owned();
            let key = image["id"].clone();
            let selected = settings["lutId"] == key;
            let name = format!("{} · {} px", label(&image["name"]), image["width"]);
            body = body.child(self.property_action(format!("{scope}lut-{key}"), &name, window, cx, move |this, _| {
                this.form[&owner]["grade"]["lutId"] = key.clone();
                this.form[&owner]["lutRevision"] = Value::Null;
            }).w_full().justify_start().truncate().text_size(type_px(15.)).selected(selected).when(selected, |b| b.underline()));
        }
        body
    }

    pub(super) fn collect_color(&self, clip: &mut Value, cx: &App) -> Result<(), String> {
        let scope = format!("color:{}", self.prop_prefix(clip));
        let Some(state) = self.form.get(&scope) else { return Ok(()) };
        apply_color(clip, state, |section, field| {
            self.fields.get(&format!("{scope}{section}/{field}")).map(|input| input.read(cx).value().to_string())
        })
    }

    pub(super) fn clip_color(&mut self, clip: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scope = format!("color:{}", self.prop_prefix(clip));
        let mut tabs = style::actions().gap_1().flex_none();
        for &(section, title) in SECTIONS {
            let state = &mut self.form[&scope];
            if state["source"][section] != clip[section] {
                let prefix = format!("{scope}{section}/");
                self.fields.retain(|k, _| !k.starts_with(&prefix));
                state["source"][section] = clip[section].clone();
                state[section] = clip[section].clone();
            }
            let add = state[section].is_null();
            let open = !add && state["open"] == section;
            let symbol = if add { "＋" } else if open { "▾" } else { "▸" };
            let status = if state[section]["enabled"] == false { " · 旁路" } else { "" };
            let owner = scope.clone();
            tabs = tabs.child(self.property_action(format!("{scope}{section}"), &format!("{symbol}{title}{status}"), window, cx, move |this, _| {
                let state = &mut this.form[&owner];
                if add { state[section] = defaults(section); }
                state["open"] = json!(if open { "" } else { section });
            }).px_2().text_size(type_px(15.)).selected(open));
        }
        let state = &mut self.form[&scope];
        if state["source"]["blend"] != clip["blend"] {
            state["source"]["blend"] = clip["blend"].clone();
            state["blend"] = clip["blend"].clone();
        }
        let current = state["blend"].as_str().unwrap_or("normal").to_owned();
        let mut blend = style::actions().gap_1().items_center().child("混合");
        for (name, title) in [("normal", "普通"), ("screen", "滤色"), ("multiply", "正片叠底")] {
            let owner = scope.clone();
            blend = blend.child(self.property_action(format!("{scope}blend-{name}"), title, window, cx,
                move |this, _| this.form[&owner]["blend"] = json!(name)).px_1().text_size(type_px(15.))
                .selected(current == name).when(current == name, |b| b.underline()));
        }
        let body = div().flex().flex_col().gap_1().flex_none().child(blend).child(tabs);
        let state = &self.form[&scope];
        let Some(&(section, _)) = SECTIONS.iter().find(|(s, _)| state["open"] == *s && state[*s].is_object()) else { return body };
        let settings = state[section].clone();
        let mut controls = style::actions().gap_1();
        if section == "mask" {
            for (shape, title) in [("ellipse", "椭圆"), ("box", "矩形"), ("polygon", "手绘路径")] {
                let owner = scope.clone();
                let on = settings["shape"] == shape;
                controls = controls.child(self.property_action(format!("{scope}{shape}"), title, window, cx,
                    move |this, _| this.form[&owner]["mask"]["shape"] = json!(shape))
                    .px_2().selected(on).when(on, |b| b.underline()));
            }
            let owner = scope.clone();
            let invert = settings["invert"] == true;
            controls = controls.child(self.property_action(format!("{scope}invert"), if invert { "✓ 反选" } else { "反选" }, window, cx,
                move |this, _| this.form[&owner]["mask"]["invert"] = json!(!invert)).px_2().selected(invert));
        }
        let bypass = settings["enabled"] == false;
        let owner = scope.clone();
        controls = controls.child(self.property_action(format!("{scope}{section}-bypass"), if bypass { "启用" } else { "旁路" }, window, cx,
            move |this, _| this.form[&owner][section]["enabled"] = json!(bypass)).px_2());
        let owner = scope.clone();
        controls = controls.child(self.property_action(format!("{scope}{section}-remove"), "移除", window, cx, move |this, _| {
            let prefix = format!("{owner}{section}/");
            this.fields.retain(|k, _| !k.starts_with(&prefix));
            this.form[&owner][section] = Value::Null;
            this.form[&owner]["open"] = Value::Null;
        }).px_2());
        let polygon = section == "mask" && settings["shape"] == "polygon";
        let mut body = body.child(controls);
        if section == "grade" { body = body.child(self.grade_lut(&scope, &settings, window, cx)); }
        if polygon || section == "grade" { body = body.child(self.color_pad(&scope, clip, section, &settings, window, cx)); }
        let mut fields = style::actions().flex_none();
        for &(field, title) in params(section) {
            if polygon && field != "feather" { continue; }
            let width = match field { "curve" => 240., "color" => 148., _ => 96. };
            fields = fields.child(self.field(&format!("{scope}{section}/{field}"), title, &initial(&settings, field), window, cx)
                .w(px(width)).flex_grow(1.));
        }
        let detail = match section {
            "grade" => "黑位、色温、色调 −1 至 1。色温越高越暖，色调越高越偏洋红。曲线示例：0/0 0.5/0.6 1/1",
            "mask" if polygon => "在素材缩略图上点按添点、拖动描线。拖动顶点微调，右键删点。三点起自动闭合，坐标 0–1，羽化 1 为短边的一半。",
            "mask" => "相对片段左上角，位置和尺寸为 0–1。羽化为半径的比例。",
            _ => "按原色抠像。相似度和过渡为 0–1，过渡为 0 时保留硬边。",
        };
        body.child(fields).child(hint(detail, self.palette))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hald_uses_project_png_dimensions_and_keeps_the_choice_while_bypassed() {
        let mut image = json!({"kind":"image", "path":"assets/lut.PNG", "width":512, "height":512});
        assert!(hald_image(&image));
        for (field, value) in [("kind", json!("video")), ("path", json!("assets/lut.jpg")), ("width", json!(256))] {
            let mut other = image.clone();
            other[field] = value;
            assert!(!hald_image(&other));
        }
        image["width"] = json!(256);
        image["height"] = json!(256);
        assert!(!hald_image(&image));
        let mut clip = json!({"grade":{"gain":0.7}});
        let state = json!({"source":clip, "grade":{"gain":0.7,"lutId":"table","enabled":false}});
        apply_color(&mut clip, &state, |_, _| None).unwrap();
        assert_eq!(clip["grade"], state["grade"]);
    }

    #[test]
    fn wheel_and_path_survive_one_save_and_reopen() {
        let mut clip = json!({"blend":"screen", "grade":{"gain":0.8}, "mask":defaults("mask")});
        let mut draft = json!({"source":clip, "blend":"multiply", "grade":clip["grade"], "mask":clip["mask"]});
        draft["mask"]["shape"] = json!("polygon");
        apply_color(&mut clip, &draft, |_, field| match field {
            "points" => Some("0/0 1/0 0.5/1".into()), "midtones" => Some("0.2 -0.1 -0.1".into()), _ => None,
        }).unwrap();
        assert_eq!(clip["blend"], "multiply");
        assert_eq!(clip["grade"], json!({"gain":0.8, "midtones":[0.2, -0.1, -0.1]}));
        assert_eq!(clip["mask"]["width"], 0.8);
        for (section, field) in [("mask", "points"), ("grade", "midtones")] {
            assert_eq!(parameter(field, &initial(&clip[section], field)).unwrap(), clip[section][field]);
        }
        assert_eq!(wheel(1., 0.), [1., -0.5, -0.5]);
        assert!(offsets("1 0 2").is_err());
        assert!(vertices("0/0 -0.5/1").is_err());
    }

    #[test]
    fn save_preserves_bypassed_settings_and_newer_clip_edits() {
        let mut clip = json!({"x":42, "grade":{"gamma":2}, "mask":defaults("mask"), "key":defaults("key")});
        let draft = json!({"source":clip, "grade":{"gamma":2, "enabled":false}, "mask":null, "key":defaults("key")});
        clip["key"]["color"] = json!("#0000FF");
        apply_color(&mut clip, &draft, |_, field| match field {
            "curve" => Some("0/0 0.5/0.6 1/1".into()), "color" => Some("#FFFFFF".into()), _ => None,
        }).unwrap();
        assert_eq!(clip["grade"], json!({"gamma":2, "enabled":false, "curve":"0/0 0.5/0.6 1/1"}));
        assert!(clip.get("mask").is_none());
        assert_eq!(clip["key"]["color"], "#0000FF");
        assert_eq!(clip["x"], 42);
    }
}
