//! Direct placement is a local poster preview. Only release edits the saved clip;
//! neither pointer motion nor cancellation touches the inspector's input entities.
use super::*;
use gpui::{AnyElement, Bounds, CursorStyle, DevicePixels, Hitbox, HitboxBehavior, ImgResourceLoader,
    Modifiers, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    RenderImage, Size, Subscription, WeakEntity, canvas, fill, point, size};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Adjustment { Move, Scale, Rotate, Opacity }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    x: f64, y: f64, scale: f64, rotation: f64, opacity: f64,
    keyed_x: bool, keyed_y: bool, keyed_scale: bool, keyed_rotation: bool, keyed_opacity: bool,
}

// Same source clock and outgoing interpolation as the key editor and render.ts.
fn sample(keys: &[Value], at: f64) -> Option<f64> {
    let time = |key: &Value| frame(&key["at"]) as f64;
    let left = keys.iter().filter(|key| time(key) <= at).max_by_key(|key| frame(&key["at"]));
    let right = keys.iter().rev().filter(|key| time(key) > at).min_by_key(|key| frame(&key["at"]));
    let value = left.or(right)?["value"].as_f64()?;
    if let (Some(a), Some(b)) = (left, right) {
        let t = curve_weight(label(&a["ease"]), (at - time(a)) / (time(b) - time(a)));
        return Some(value + (b["value"].as_f64()? - value) * t);
    }
    Some(value)
}

impl Pose {
    fn read(clip: &Value, cursor: i64) -> Self {
        let at = (cursor - start(clip)) as f64 + animation_origin(clip);
        let key = |name: &str| sample(rows(&clip["animation"][name]), at);
        let (x, y, opacity) = (key("x"), key("y"), key("opacity"));
        let (scale, rotation) = (key("scale"), key("rotation"));
        Self {
            x: x.or_else(|| clip["x"].as_f64()).unwrap_or_default(),
            y: y.or_else(|| clip["y"].as_f64()).unwrap_or_default(),
            scale: scale.or_else(|| clip["scale"].as_f64()).unwrap_or(1.),
            rotation: rotation.or_else(|| clip["rotation"].as_f64()).unwrap_or_default(),
            keyed_scale: scale.is_some(), keyed_rotation: rotation.is_some(),
            opacity: opacity.or_else(|| clip["opacity"].as_f64()).unwrap_or(1.),
            keyed_x: x.is_some(), keyed_y: y.is_some(), keyed_opacity: opacity.is_some(),
        }
    }

    fn draft(mut self, read: impl Fn(&str) -> Option<f64>) -> Self {
        if !self.keyed_x { self.x = read("x").unwrap_or(self.x); }
        if !self.keyed_y { self.y = read("y").unwrap_or(self.y); }
        if !self.keyed_opacity { self.opacity = read("opacity").unwrap_or(self.opacity); }
        if !self.keyed_scale { self.scale = read("scale").unwrap_or(self.scale); }
        if !self.keyed_rotation { self.rotation = read("rotation").unwrap_or(self.rotation); }
        self
    }

    fn adjustment(self, keys: Modifiers) -> Option<Adjustment> {
        match (keys.control, keys.shift) {
            (false, false) => (!self.keyed_x || !self.keyed_y).then_some(Adjustment::Move),
            (false, true) => (!self.keyed_scale).then_some(Adjustment::Scale),
            (true, false) => (!self.keyed_rotation).then_some(Adjustment::Rotate),
            (true, true) => (!self.keyed_opacity).then_some(Adjustment::Opacity),
        }
    }

    // Compare against the press pose, not the saved clip: other inspector drafts stay unsaved.
    fn changes(self, base: Self) -> impl Iterator<Item = (&'static str, f64)> {
        [("x", self.x, base.x), ("y", self.y, base.y), ("scale", self.scale, base.scale),
         ("rotation", self.rotation, base.rotation), ("opacity", self.opacity, base.opacity)]
            .into_iter().filter_map(|(name, value, old)| (value != old).then_some((name, value)))
    }

    fn caption(self, mode: Option<Adjustment>) -> String {
        match mode {
            Some(Adjustment::Move) => format!("平移  X {:.1}  Y {:.1}", self.x, self.y),
            Some(Adjustment::Scale) => format!("缩放  ×{:.3}", self.scale),
            Some(Adjustment::Rotate) => format!("旋转  {:.1}°", self.rotation),
            Some(Adjustment::Opacity) => format!("不透明度  {:.1}%", self.opacity * 100.),
            None => format!("封面  X{:.0} Y{:.0} ×{:.2} {:.1}° {:.0}%", self.x, self.y, self.scale, self.rotation, self.opacity * 100.),
        }
    }
}

// GPUI's colour sprites are axis aligned. Rotate only the decoded poster, once
// per angle; both hit testing and resampling invert the same centre transform.
#[derive(Clone, Copy)]
struct Rotation { sin: f32, cos: f32 }

impl Rotation {
    fn new(degrees: f64) -> Self {
        let (sin, cos) = (degrees % 360.).to_radians().sin_cos();
        Self { sin: sin as f32, cos: cos as f32 }
    }

    fn extent(self, s: Size<f32>) -> Size<f32> {
        let (a, b) = (self.cos.abs(), self.sin.abs());
        size(s.width * a + s.height * b, s.height * a + s.width * b)
    }

    fn inverse(self, x: f32, y: f32) -> (f32, f32) {
        (x * self.cos + y * self.sin, y * self.cos - x * self.sin)
    }

    fn contains(self, picture: Bounds<Pixels>, p: Point<Pixels>) -> bool {
        let delta = p - picture.center();
        let (x, y) = self.inverse(delta.x.as_f32(), delta.y.as_f32());
        picture.contains(&(picture.center() + point(px(x), px(y))))
    }

    fn raster(self, image: &RenderImage, source: Size<DevicePixels>) -> RenderImage {
        let input = image.size(0).map(|n| n.0 as u32);
        let pixels = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(input.width, input.height, image.as_bytes(0).unwrap()).unwrap();
        let density = input.width.max(input.height) as f32 / source.width.0.max(source.height.0) as f32;
        let src = source.map(|n| n.0 as f32 * density);
        let dst = self.extent(src);
        let out = dst.map(|n| n.round().max(1.) as u32);
        let rotated = image::RgbaImage::from_fn(out.width, out.height, |x, y| {
            let (u, v) = self.inverse(((x as f32 + 0.5) / out.width as f32 - 0.5) * dst.width,
                ((y as f32 + 0.5) / out.height as f32 - 0.5) * dst.height);
            image::imageops::sample_bilinear(&pixels, u / src.width + 0.5, v / src.height + 0.5)
                .unwrap_or(image::Rgba([0; 4]))
        });
        RenderImage::new([image::Frame::new(rotated)])
    }

    fn poster(self, image: Arc<RenderImage>, source: Size<DevicePixels>, window: &mut Window, cx: &mut App) -> Arc<RenderImage> {
        if self.sin == 0. && self.cos == 1. { return image; }
        let key = format!("video-rotation:{:?}:{source:?}:{}:{}", image.id, self.sin, self.cos);
        window.use_keyed_state(key, cx, |window, cx: &mut Context<Arc<RenderImage>>| {
            cx.on_release_in(window, |old, window, _| { let _ = window.drop_image(old.clone()); }).detach();
            Arc::new(self.raster(&image, source))
        }).read(cx).clone()
    }
}

// The sequence fits the screen, then the source fits the sequence. Offsets are
// sequence pixels from the centre, independent of the source fit and clip scale.
#[derive(Clone, Copy, PartialEq)]
struct Frame {
    bounds: Bounds<Pixels>,
    unit: f32,
}

impl Frame {
    fn fit(screen: Bounds<Pixels>, sequence: Size<DevicePixels>) -> Self {
        let bounds = ObjectFit::Contain.get_bounds(screen, sequence);
        Self { unit: bounds.size.width.as_f32() / sequence.width.0 as f32, bounds }
    }

    fn picture(self, source: Size<DevicePixels>, pose: Pose) -> Bounds<Pixels> {
        let image = ObjectFit::Contain.get_bounds(self.bounds, source);
        let offset = point(px(pose.x as f32 * self.unit), px(pose.y as f32 * self.unit));
        Bounds::centered_at(self.bounds.center() + offset, image.size.map(|n| n * pose.scale as f32))
    }

    fn shifted(self, mut pose: Pose, delta: Point<Pixels>, mode: Adjustment) -> Pose {
        let dy = (delta.y / self.bounds.size.height) as f64;
        let step = |base: f64, delta: f64, units: f64| {
            let amount = (delta * units).round();
            if amount == 0. { base } else { (base * units + amount).round() / units }
        };
        match mode {
            Adjustment::Move => {
                let pixels = |n: Pixels| (n.as_f32() / self.unit).round() as f64;
                if !pose.keyed_x { pose.x += pixels(delta.x); }
                if !pose.keyed_y { pose.y += pixels(delta.y); }
            }
            // One frame height up doubles the size; the same distance down halves it.
            Adjustment::Scale => pose.scale *= (1. + (-dy).max(0.)) / (1. + dy.max(0.)),
            Adjustment::Rotate => pose.rotation = step(pose.rotation, (delta.x / self.bounds.size.width) as f64 * 180., 10.),
            Adjustment::Opacity => pose.opacity = step(pose.opacity, -dy, 1000.).clamp(0., 1.),
        }
        pose
    }
}

struct Drag {
    frame: Frame,
    anchor: Point<Pixels>,
    mode: Adjustment,
    base: Pose,
    preview: Pose,
    _escape: Subscription,
    _activation: Subscription,
    _blur: Option<Subscription>,
}

type Gesture = Entity<Option<Drag>>;

fn cancel(slot: &mut Option<Drag>, cx: &mut Context<Option<Drag>>) {
    if slot.take().is_some() { cx.notify(); }
}

fn begin(state: &Gesture, frame: Frame, base: Pose, e: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    let Some(mode) = base.adjustment(e.modifiers) else { return };
    // Preserve the timeline/editor's keyboard focus. Only this press owns Escape.
    let host = window.window_handle();
    let weak = state.downgrade();
    let escape = cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle() != host || event.keystroke.key != "escape" { return; }
        let _ = weak.update(cx, |slot, cx| {
            if slot.is_some() {
                cancel(slot, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
        });
    });
    state.update(cx, |slot, cx| {
        let activation = cx.observe_window_activation(window, |slot, window, cx| {
            if !window.is_window_active() { cancel(slot, cx); }
        });
        let blur = window.focused(cx).map(|focus| cx.on_blur(&focus, window, |slot, _, cx| cancel(slot, cx)));
        *slot = Some(Drag { frame, anchor: e.position, mode, base, preview: base,
            _escape: escape, _activation: activation, _blur: blur });
        cx.notify();
    });
    window.prevent_default();
    cx.stop_propagation();
}

// Register capture on the press frame too: release can precede the next paint.
fn capture(state: Gesture, owner: WeakEntity<CreationPanel>, key: String, base: Pose, frame: Frame,
    picture: Bounds<Pixels>, hit: Option<Hitbox>, window: &mut Window, cx: &App) {
    let press = state.clone();
    let panel = owner.clone();
    if let Some(hit) = &hit {
        let hand = if state.read(cx).is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand };
        window.set_cursor_style(hand, hit);
    }
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase.capture() && e.button == MouseButton::Right && press.read(cx).is_some() {
            press.update(cx, cancel);
            cx.stop_propagation();
        } else if phase.bubble() && e.button == MouseButton::Left && hit.as_ref().is_some_and(|h| h.is_hovered_at(e.position, window))
            && Rotation::new(base.rotation).contains(picture, e.position)
            && panel.update(cx, |view, cx| view.can_place(window) && !view.settings_composing(window, cx)).unwrap_or(false) {
            begin(&press, frame, base, e, window, cx);
        }
    });
    let motion = state.clone();
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if !phase.capture() || motion.read(cx).is_none() { return; }
        motion.update(cx, |slot, cx| {
            if !e.dragging() || !window.is_window_active() { cancel(slot, cx); return; }
            if let Some(drag) = slot {
                drag.preview = drag.frame.shifted(drag.base, e.position - drag.anchor, drag.mode);
                cx.notify();
            }
        });
        cx.stop_propagation();
    });
    let exit = state.clone();
    window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
        if phase.capture() { exit.update(cx, cancel); }
    });
    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
        if !phase.capture() || e.button != MouseButton::Left { return; }
        let Some(drag) = state.update(cx, |slot, _| slot.take()) else { return };
        cx.stop_propagation();
        let pose = drag.frame.shifted(drag.base, e.position - drag.anchor, drag.mode);
        let _ = owner.update(cx, |view, cx| {
            cx.notify();
            if pose == drag.base || !view.can_place(window) { return; }
            let Some((track, clip)) = view.sequence().and_then(|s| visual(s, &view.video.track, view.video.cursor)) else { return };
            if view.placement_key(clip) != key || track["locked"] == true { return; }
            let target = id(clip).to_owned();
            let prefix = view.prop_prefix(clip);
            let saved = Pose::read(clip, view.video.cursor);
            let mut edits = Vec::new();
            for (name, value) in pose.changes(drag.base) {
                if let Some(input) = view.fields.get(&format!("{prefix}{name}")) {
                    input.update(cx, |input, cx| input.set_value(value.to_string(), window, cx));
                }
                if pose.changes(saved).any(|(field, _)| field == name) { edits.push((name, value)); }
            }
            if edits.is_empty() { return; }
            view.track_edit(cx, |track| {
                editable(track)?;
                let clip = list(track, "clips").iter_mut().find(|c| id(c) == target).ok_or("请选择片段")?;
                for (name, value) in edits { clip[name] = json!(value); }
                Ok(())
            });
        });
    });
}

fn visual<'a>(seq: &'a Value, track: &str, cursor: i64) -> Option<(&'a Value, &'a Value)> {
    let t = find(&seq["tracks"], track)?;
    if !matches!(kind(t), "image" | "video") || t["hidden"] == true { return None; }
    Some((t, clip_at(t, cursor)?))
}

impl CreationPanel {
    fn still_poster(&self) -> bool {
        self.video.drag.is_none() && self.video.scrub.is_none() && self.video.playing.is_none() && !self.video.playback.playing()
    }

    fn can_place(&self, window: &Window) -> bool {
        self.page == CreationPage::Video && self.ready() && window.is_window_active() && window.is_visible() && self.still_poster()
    }

    fn placement_key(&self, clip: &Value) -> String {
        let project = &self.data["project"];
        format!("video-place:{}", json!([self.wire.scope().epoch, id(project), project["revision"],
            self.video.sequence, self.video.track, id(clip), self.video.cursor]))
    }

    pub(in crate::creation::video) fn placement_readout(&self, clip: &Value, path: &str, window: &mut Window, cx: &mut App) -> Option<String> {
        if !self.can_place(window) { return None; }
        let state: Gesture = window.use_keyed_state(self.placement_key(clip), cx, |_, _| None);
        let drag = state.read(cx).as_ref()?;
        drag.preview.changes(drag.base).find(|(name, _)| *name == path).map(|(_, n)| n.to_string())
    }

    pub(super) fn positioned_cover(&self, seq: &Value, composite: bool, window: &mut Window,
        cx: &mut Context<Self>) -> Option<(AnyElement, Option<String>)> {
        let (track, clip) = visual(seq, &self.video.track, self.video.cursor)?;
        let enabled = track["locked"] != true && self.can_place(window);
        if composite && !enabled { return None; }
        let asset = find(&self.data["project"]["assets"], label(&clip["assetId"]))?;
        let path = asset["thumbnail"].as_str()?;
        let image = window.use_asset::<ImgResourceLoader>(&Path::new(path).to_path_buf().into(), cx)?.ok()?;
        let resolution = |v: &Value| Some(size(DevicePixels::from(v["width"].as_u64()?), DevicePixels::from(v["height"].as_u64()?)));
        let sequence = resolution(seq)?;
        let source = resolution(asset).unwrap_or_else(|| image.size(0));
        let saved = Pose::read(clip, self.video.cursor);
        let base = if self.still_poster() && track["locked"] != true && self.video.preview_file(&self.data).is_none() {
            let prefix = self.prop_prefix(clip);
            saved.draft(|name| self.placement_number(&prefix, clip, name, cx))
        } else { saved };
        let owner = cx.weak_entity();
        let gesture = enabled.then(|| {
            let key = self.placement_key(clip);
            let state: Gesture = window.use_keyed_state(key.clone(), cx, |_, _| None);
            (key, state)
        });
        let drag = gesture.as_ref().and_then(|(_, state)| state.read(cx).as_ref());
        let pose = drag.map_or(base, |drag| drag.preview);
        let mode = drag.map(|drag| drag.mode);
        let local = !composite || pose != saved || mode.is_some();
        let hint = (enabled && local).then(|| pose.caption(mode));
        let measure = gesture.as_ref().map(|(_, state)| state.clone());
        let cover = canvas(move |bounds, window, cx| {
            let frame = Frame::fit(bounds, sequence);
            let visible = frame.bounds.intersect(&window.content_mask().bounds);
            let pose = measure.as_ref().and_then(|state| state.update(cx, |slot, cx| {
                if slot.as_ref().is_some_and(|drag| drag.frame != frame || visible.is_empty()) { cancel(slot, cx); }
                slot.as_ref().map(|d| d.preview)
            })).unwrap_or(base);
            let picture = frame.picture(source, pose);
            let turn = Rotation::new(pose.rotation);
            let outer = Bounds::centered_at(picture.center(), turn.extent(picture.size.map(|n| n.as_f32())).map(px));
            let area = outer.intersect(&visible);
            let hit = (enabled && !area.is_empty()).then(|| window.insert_hitbox(area, HitboxBehavior::Normal));
            (frame, picture, outer, turn, hit, pose, !area.is_empty())
        }, move |_, (frame, picture, outer, turn, hit, pose, visible), window, cx| {
            if local && visible && pose.opacity > 0. {
                let image = turn.poster(image, source, window, cx);
                window.with_content_mask(Some(gpui::ContentMask { bounds: frame.bounds }), |window| {
                    let _ = window.paint_image(outer, outer, Default::default(), image, 0, false);
                });
            }
            if let Some((key, state)) = gesture { capture(state, owner, key, base, frame, picture, hit, window, cx); }
        }).size_full();
        // Keep the matte and readout opaque. Even a transparent poster keeps its placement slot.
        let layer = div().absolute().inset_0().size_full().when(local, |layer| layer.bg(rgb(0x191919))
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                window.paint_quad(fill(Frame::fit(bounds, sequence).bounds, rgb(0)));
            }).absolute().inset_0().size_full()))
            .child(div().absolute().inset_0().size_full().opacity(pose.opacity as f32).child(cover));
        if !enabled { return Some((layer.into_any_element(), hint)); }
        let key = ElementId::from(format!("video-placement:{}:{}", self.video.track, id(clip)));
        let (mut layer, gain) = style::feedback(layer.id(key.clone()), key, self.wire.scope().epoch, true, self.palette, window, cx);
        let gain = if self.palette == NativePalette::Contrast || cx.reduce_motion() || mode.is_some() { 1. } else { gain };
        if gain > 0. {
            let movement = match (pose.keyed_x, pose.keyed_y) {
                (false, false) => "拖动平移", (false, true) => "横移 · Y 关键帧",
                (true, false) => "纵移 · X 关键帧", (true, true) => "位置关键帧",
            };
            let scale = if pose.keyed_scale { "缩放关键帧" } else { "Shift ↕ 缩放" };
            let rotation = if pose.keyed_rotation { "旋转关键帧" } else { "Ctrl ↔ 旋转" };
            let opacity = if pose.keyed_opacity { "不透明度关键帧" } else { "Ctrl+Shift ↕ 不透明度" };
            let text = if mode.is_some() { format!("{} · 松开保存 · Esc 取消", pose.caption(mode)) }
                else { format!("{movement}　{scale}　{rotation}　{opacity}") };
            layer = layer.child(div().absolute().top(px(4.)).left(px(4.)).right(px(4.)).opacity(gain).text_size(type_px(13.))
                .line_height(px(18.)).text_color(rgb(0xffffff)).child(text));
        }
        Some((layer.into_any_element(), hint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_uses_the_sequence_inside_both_letterboxes() {
        let screen = Bounds::new(point(px(30.), px(50.)), size(px(640.), px(480.)));
        let film = Frame::fit(screen, size(DevicePixels(1920), DevicePixels(1080)));
        assert_eq!(film.bounds.origin, point(px(30.), px(110.)));
        let base = Pose::read(&json!({"x":60, "scale":0.5}), 0);
        let picture = film.picture(size(DevicePixels(1000), DevicePixels(1000)), base);
        assert_eq!(picture.size, size(px(180.), px(180.)));
        assert_eq!(picture.center(), point(px(370.), px(290.)));
        let moved = film.shifted(base, point(px(-30.), px(12.)), Adjustment::Move);
        assert_eq!(moved, Pose { x: -30., y: 36., ..base });
        let portrait = Frame::fit(screen, size(DevicePixels(1080), DevicePixels(1920)));
        assert_eq!(portrait.bounds.origin, point(px(215.), px(50.)));
        assert_eq!(portrait.shifted(base, point(px(90.), px(-480.)), Adjustment::Scale), Pose { scale: 1., ..base });
    }

    #[test]
    fn monitor_uses_the_numeric_draft_and_commits_only_the_chosen_control() {
        let saved = Pose::read(&json!({"scale":2, "rotation":-30, "opacity":0.9}), 0);
        let base = saved.draft(|name| match name { "rotation" => Some(15.), "opacity" => Some(0.75), _ => None });
        let film = Frame::fit(Bounds::new(point(px(0.), px(0.)), size(px(640.), px(480.))),
            size(DevicePixels(1920), DevicePixels(1080)));
        let ctrl = Modifiers { control: true, ..Default::default() };
        let turn = base.adjustment(ctrl).unwrap();
        let fade = base.adjustment(Modifiers { shift: true, ..ctrl }).unwrap();
        let rotated = film.shifted(base, point(px(320.), px(90.)), turn);
        assert_eq!(rotated.changes(base).collect::<Vec<_>>(), [("rotation", 105.)]);
        let faded = film.shifted(base, point(px(320.), px(90.)), fade);
        assert_eq!(faded.changes(base).collect::<Vec<_>>(), [("opacity", 0.5)]);
        assert_eq!(film.shifted(base, point(px(0.), px(500.)), fade).opacity, 0.);
        assert_eq!(film.shifted(base, point(px(0.), px(-500.)), fade).opacity, 1.);
        assert_eq!(film.shifted(base, Point::default(), fade), base);
    }

    #[test]
    fn keys_own_only_their_axes_and_use_the_trimmed_source_clock() {
        let clip = json!({"start":100, "offset":2.5, "animationShift":1.5, "x":9, "opacity":1,
            "animation":{"x":[{"at":8,"value":24},{"at":4,"value":8,"ease":"smooth"}],
                "scale":[{"at":4,"value":0.5},{"at":6,"value":1.5}],
                "rotation":[{"at":4,"value":-90},{"at":8,"value":90}],
                "opacity":[{"at":4,"value":0.2,"ease":"hold"},{"at":7,"value":1}]}});
        let pose = Pose::read(&clip, 101).draft(|_| Some(30.));
        assert_eq!((pose.x, pose.y, pose.opacity), (10.5, 30., 0.2));
        assert_eq!(Pose::read(&clip, 103).opacity, 1.);
        assert_eq!((pose.scale, pose.rotation), (1., -45.));
        assert_eq!(pose.adjustment(Modifiers { shift: true, ..Default::default() }), None);
        assert_eq!(pose.adjustment(Modifiers { control: true, ..Default::default() }), None);
        assert_eq!(pose.adjustment(Modifiers { control: true, shift: true, ..Default::default() }), None);
        let film = Frame::fit(Bounds::new(Point::default(), size(px(320.), px(180.))),
            size(DevicePixels(320), DevicePixels(180)));
        let moved = film.shifted(pose, point(px(16.), px(-2.)), pose.adjustment(Modifiers::default()).unwrap());
        assert_eq!(moved.changes(pose).collect::<Vec<_>>(), [("y", 28.)]);
    }

    #[test]
    fn rotated_poster_pixels_and_hit_test_share_the_clockwise_centre() {
        let input = image::RgbaImage::from_fn(2, 1, |x, _| image::Rgba([10 + x as u8, 20, 30, 255]));
        let poster = RenderImage::new([image::Frame::new(input)]);
        let turn = Rotation::new(90.);
        let result = turn.raster(&poster, size(DevicePixels(1920), DevicePixels(960)));
        assert_eq!(result.size(0), size(DevicePixels(1), DevicePixels(2)));
        assert_eq!(result.as_bytes(0), poster.as_bytes(0));
        let bounds = Bounds::centered_at(point(px(120.), px(60.)), size(px(100.), px(40.)));
        assert!(turn.contains(bounds, point(px(120.), px(100.))));
        assert!(!turn.contains(bounds, point(px(160.), px(60.))));
        assert!(!Rotation::new(45.).contains(bounds, point(px(75.), px(15.))));
    }

    #[test]
    fn poster_motion_only_changes_the_target_fields_on_release() {
        let mut clip = json!({"id":"v", "link":"audio", "rotation":15, "x":2.5, "duration":5, "start":1});
        let original = clip.clone();
        let base = Pose::read(&clip, 1).draft(|name| (name == "rotation").then_some(40.));
        assert!(base.changes(base).next().is_none());
        let moved = Pose { y: -20., ..base };
        for (name, value) in moved.changes(base) { clip[name] = json!(value); }
        assert_eq!(clip["y"], -20.);
        clip.as_object_mut().unwrap().remove("y");
        assert_eq!(clip, original);
        let mut seq = json!({"tracks":[{"id":"t","kind":"image","clips":[clip]}]});
        assert!(visual(&seq, "t", 5).is_some());
        assert!(visual(&seq, "t", 6).is_none());
        seq["tracks"][0]["hidden"] = json!(true);
        assert!(visual(&seq, "t", 5).is_none());
        seq["tracks"][0]["hidden"] = json!(false);
        seq["tracks"][0]["kind"] = json!("aiVideo");
        assert!(visual(&seq, "t", 5).is_none());
    }
}
