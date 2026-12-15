//! Scopes and the tracking box refer to saved sequence pictures. Tracking is a
//! read; applying its displacement goes through the regular one-step sequence edit.
use super::*;
use gpui::{Bounds, DevicePixels, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    Pixels, Point, StyledImage, canvas, fill, img, point, retain_all, size};
use std::path::Path;

// The bins keep counts, not a screenshot. Plot upward; the same receipt can
// be inspected on different scales without another render or file read.
fn scope_pixels(map: &Value, chroma: bool, contrast: bool) -> image::RgbaImage {
    let cols = frame(&map["columns"]) as u32;
    let bins = rows(&map["counts"]);
    let height = bins.len() as u32 / cols;
    let peak = bins.iter().map(frame).max().unwrap_or(0).max(1) as f32;
    image::RgbaImage::from_fn(cols, height, |x, y| {
        let level = height - 1 - y;
        let count = frame(&bins[(level * cols + x) as usize]);
        let grid = if chroma { x == cols / 2 || level == height / 2 } else { level % 64 == 0 || level == 255 };
        let light = if count > 0 {
            if contrast { 255 } else { (80. + 175. * (count as f32).ln_1p() / peak.ln_1p()).round() as u8 }
        } else if grid { 54 } else { 0 };
        image::Rgba([light, light, light, 255])
    })
}

fn scope_view(result: &Value, channel: &str, p: NativePalette, window: &mut Window, cx: &mut App) -> Div {
    use gpui::RenderImage;
    use std::sync::Arc;
    let chroma = channel == "vectorscope";
    let contrast = p == NativePalette::Contrast;
    let key = format!("video-scope:{}", json!([result["projectId"],result["revision"],result["sequenceId"],
        result["frame"],channel,contrast]));
    let image = window.use_keyed_state(key, cx, |window, cx: &mut Context<Arc<RenderImage>>| {
        cx.on_release_in(window, |old, window, _| { let _ = window.drop_image(old.clone()); }).detach();
        let pixels = scope_pixels(&result["scopes"][channel], chroma, contrast);
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    }).read(cx).clone();
    let title = if chroma { "色度 · Cb 向右，Cr 向上，中心为中性灰" }
        else { "亮度 · 横向对齐画面，纵向 0–255，网格间隔 64" };
    div().flex().flex_col().items_center().w_full().min_w_0().flex_none().gap_1()
        .child(title).child(div().w_full().max_w(px(if chroma { 258. } else { 720. }))
            .when(chroma, |d| d.aspect_ratio(1.)).when(!chroma, |d| d.h(px(256.)))
            .child(img(image).size_full().object_fit(ObjectFit::Fill)))
}

fn histogram(hist: &Value, p: NativePalette) -> Div {
    let mut chart = div().flex().flex_col().gap_1().min_w_0().w_full().flex_none();
    for (channel, title, color) in [("luma", "亮度", p.colors().text), ("red", "红", 0xff7169),
        ("green", "绿", 0x68de91), ("blue", "蓝", 0x72adff)] {
        let color = if p == NativePalette::Contrast { p.colors().text } else { color };
        let bins: Vec<_> = rows(&hist[channel]).iter().map(frame).collect();
        let peak = bins.iter().copied().max().unwrap_or(0);
        let Some(low) = bins.iter().position(|n| *n > 0) else { continue };
        let high = bins.iter().rposition(|n| *n > 0).unwrap();
        let bars = canvas(|_, _, _| (), move |bounds, _, window, _| {
            let pitch = bounds.size.width / bins.len() as f32;
            for (i, count) in bins.iter().enumerate().filter(|(_, n)| **n > 0) {
                let height = bounds.size.height * ((*count as f32).ln_1p() / (peak as f32).ln_1p());
                let origin = point(bounds.left() + pitch * i as f32, bounds.bottom() - height);
                window.paint_quad(fill(Bounds::new(origin, size(pitch.max(px(1.)), height)), rgb(color)));
            }
        }).h(px(46.)).flex_1();
        chart = chart.child(div().flex().items_center().gap_2().min_w_0()
            .child(div().w(px(44.)).text_color(rgb(color)).child(title))
            .child(bars).child(div().w(px(85.)).child(format!("{low}–{high}"))));
    }
    chart
}

fn rectangle(bounds: Bounds<Pixels>, w: f32, h: f32, a: Point<Pixels>, b: Point<Pixels>) -> Value {
    let project = |v: Point<Pixels>| (
        (((v.x - bounds.left()) / bounds.size.width).clamp(0., 1.) * w).round() as i64,
        (((v.y - bounds.top()) / bounds.size.height).clamp(0., 1.) * h).round() as i64,
    );
    let ((x, y), (u, v)) = (project(a), project(b));
    if x == u || y == v { return Value::Null; }
    json!({"x":x.min(u), "y":y.min(v), "width":(x-u).abs(), "height":(y-v).abs()})
}

// Sample the existing position curves before inserting points. Preserve keys on
// either side and independent opacity/volume curves, including keys outside a trim.
fn apply_motion(clip: &mut Value, motion: &[Value], sign: f64) {
    let origin = animation_origin(clip).round() as i64 - start(clip);
    let at = |sample: &Value| frame(&sample["frame"]) + origin;
    for axis in ["x", "y"] {
        let base = clip[axis].as_f64().unwrap_or_default();
        let mut keys = rows(&clip["animation"][axis]).to_vec();
        let time = |key: &Value| frame(&key["at"]);
        let value = |key: &Value| key["value"].as_f64().unwrap_or(base);
        keys.sort_by_key(time);
        let mut updated = Vec::with_capacity(motion.len());
        for sample in motion {
            let position = at(sample);
            let i = keys.partition_point(|k| time(k) <= position);
            let original = match (keys[..i].last(), keys.get(i)) {
                (Some(a), Some(b)) => {
                    let t = curve_weight(label(&a["ease"]), (position - time(a)) as f64 / (time(b) - time(a)) as f64);
                    value(a) + (value(b) - value(a)) * t
                }
                (Some(a), _) => value(a), (None, Some(b)) => value(b), _ => base,
            };
            updated.push(json!({"at":position, "value":original + sign * frame(&sample[axis]) as f64, "ease":"linear"}));
        }
        let range = at(&motion[0])..=at(motion.last().unwrap());
        keys.retain(|key| !range.contains(&time(key)));
        keys.extend(updated);
        keys.sort_by_key(time);
        clip["animation"][axis] = Value::Array(keys);
    }
}

impl CreationPanel {
    fn tracking_picture(&self, seq: &Value, file: &str, region: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let resolution = size(DevicePixels::from(frame(&seq["width"]) as u64), DevicePixels::from(frame(&seq["height"]) as u64));
        let (w, h) = (resolution.width.0 as f32, resolution.height.0 as f32);
        let measured = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let hit = measured.clone();
        let drag = window.use_keyed_state(format!("tracking-drag-{file}"), cx, |_, _|
            Rc::new(Cell::<Option<Point<Pixels>>>::new(None))).read(cx).clone();
        let live = self.ready() && window.is_window_active() && window.is_visible();
        if !live { drag.set(None); }
        let down = drag.clone();
        let area = div().relative().w_full().h(px(260.)).flex_none().overflow_hidden().bg(rgb(0))
            .image_cache(retain_all(format!("tracking-picture-{file}"))).id("tracking-canvas")
            .child(img(Path::new(file)).absolute().inset_0().size_full().object_fit(ObjectFit::Contain))
            .when(live, |a| a.cursor(gpui::CursorStyle::Crosshair).on_mouse_down(MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !this.ready() || !hit.get().contains(&event.position) { return; }
                    down.set(Some(event.position));
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                })));
        let (area, hover) = style::feedback(area, "tracking-canvas".into(), self.wire.scope().epoch, live, self.palette, window, cx);
        let color = if self.palette == NativePalette::Contrast { 0xffffff } else { self.palette.colors().accent };
        let owner = cx.weak_entity();
        let region = region.clone();
        let path = file.to_owned();
        let overlay = canvas(move |slot, _, _| {
            let bounds = ObjectFit::Contain.get_bounds(slot, resolution);
            measured.set(bounds);
            bounds
        }, move |_, bounds, window, _| {
            let region = drag.get().map(|a| rectangle(bounds, w, h, a, window.mouse_position())).unwrap_or(region);
            if region.is_object() {
                let x = bounds.size.width / w;
                let y = bounds.size.height / h;
                let at = point(bounds.left() + x * frame(&region["x"]) as f32, bounds.top() + y * frame(&region["y"]) as f32);
                let box_ = Bounds::new(at, size(x * frame(&region["width"]) as f32, y * frame(&region["height"]) as f32));
                window.paint_quad(fill(box_, gpui::rgba(0)).border_widths(px(3.)).border_color(rgb(0)));
                window.paint_quad(fill(box_, rgb(color).opacity(0.06 + 0.08 * hover)).border_widths(px(1.5)).border_color(rgb(color)));
            }
            let moving = drag.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Capture && moving.get().is_some() {
                    if event.pressed_button != Some(MouseButton::Left) { moving.set(None); }
                    window.refresh();
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left { return; }
                let Some(a) = drag.take() else { return };
                let selected = rectangle(bounds, w, h, a, event.position);
                let _ = owner.update(cx, |this, cx| {
                    if !this.ready() || this.data["preview"]["file"] != path { return; }
                    this.form["trackingBox"] = json!({"file":path, "region":selected});
                    this.data["analysisFrames"]["motion"] = Value::Null;
                    cx.notify();
                });
                cx.stop_propagation();
            });
        }).absolute().inset_0().size_full();
        div().child(area.child(overlay))
    }

    fn motion_actions(&self, seq: &Value, motion: &[Value], window: &mut Window, cx: &mut Context<Self>) -> Div {
        let first = frame(&motion[0]["frame"]);
        let last = motion.last().unwrap();
        let max_error = motion.iter().filter_map(|m| m["error"].as_f64()).fold(0., f64::max);
        let bar = style::actions().items_center().child(format!("{first}–{} 帧 · 末帧位移 ({}, {}) px · 最大平均色差 {max_error:.1}/255",
            last["frame"], last["x"], last["y"]));
        let Some((track, clip)) = find(&seq["tracks"], &self.video.track).filter(|t| !audio(t) && !ai(t))
            .and_then(|t| Some((t, clip_at(t, first)?))) else {
            return bar.child("请选择在跟踪起点有片段的图像或视频轨。");
        };
        if track["locked"] == true { return bar.child("请先解锁目标轨道。"); }
        let count = motion.partition_point(|m| frame(&m["frame"]) < end(clip));
        if count < 2 { return bar.child("目标片段与跟踪区间仅重合一帧。"); }
        let mut bar = bar.child(format!("目标：{} · 写入 {count} 帧", label(&track["name"])));
        for (sign, title) in [(1., "叠加跟随"), (-1., "反向补偿")] {
            let target = id(clip).to_owned();
            bar = bar.child(self.action(format!("tracking-apply-{sign}"), title, window, cx, move |this, cx| {
                let motion = rows(&this.data["analysisFrames"]["motion"])[..count].to_vec();
                this.track_edit(cx, |track| {
                    editable(track)?;
                    let clip = list(track, "clips").iter_mut().find(|c| id(c) == target).ok_or("请选择目标片段")?;
                    apply_motion(clip, &motion, sign);
                    Ok(())
                });
            }));
        }
        bar
    }

    pub(super) fn analysis_controls(&mut self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let expanded = self.form["analysisOpen"] == true;
        let title = if expanded { "▾ 画面示波与运动跟踪" } else { "▸ 画面示波与运动跟踪" };
        let mut bar = style::actions().items_center().child(self.action("analysis-toggle", title, window, cx,
            move |this, _| this.form["analysisOpen"] = json!(!expanded)).selected(expanded));
        if !expanded { return bar; }
        let at = self.video.cursor;
        bar = bar.child(self.action("analysis-still", "测当前帧示波", window, cx, |this, cx| {
            this.video.stop();
            this.send("frames.analyze", json!({"sequenceId":this.video.sequence, "frame":this.video.cursor, "scopes":true}), cx);
        })).child(self.action("analysis-box", "取当前帧框选", window, cx, |this, cx| {
            this.video.stop();
            this.video.preview_revision = this.data["project"]["revision"].as_u64();
            this.send("preview", json!({"sequenceId":this.video.sequence, "frame":this.video.cursor}), cx);
        }));
        let current = |v: &Value| v["projectId"] == self.video.project && v["sequenceId"] == id(seq)
            && v["revision"] == self.data["project"]["revision"];
        let mut panel = pane(self.palette, cx).child(bar);
        let preview = &self.data["preview"];
        if current(preview) && preview["frame"] == at && let Some(file) = preview["file"].as_str() {
            let stored = &self.form["trackingBox"];
            let region = if stored["file"] == file { &stored["region"] } else { &Value::Null };
            panel = panel.child(format!("第 {at} 帧 · 拖框选中有明显纹理的区域"))
                .child(self.tracking_picture(seq, file, region, window, cx));
            if region.is_object() {
                let last = self.monitor_marks()["out"].as_i64().unwrap_or(at + fps(seq).round() as i64).min(extent(seq) - 1);
                let mut run = style::actions().items_center().child(format!("左上 ({}, {}) · {}×{} px",
                    region["x"], region["y"], region["width"], region["height"]));
                if last > at {
                    let args = json!({"sequenceId":id(seq), "frame":at, "end":last + 1, "region":region, "scopes":true});
                    run = run.child(self.action("analysis-track", &format!("向前跟踪到第 {last} 帧"), window, cx, move |this, cx| {
                        this.video.stop();
                        this.send("frames.analyze", args.clone(), cx);
                    }));
                } else { run = run.child("请将出点设在当前帧之后。"); }
                panel = panel.child(run);
            }
        }
        let result = &self.data["analysisFrames"];
        if current(result) {
            let selected = self.form["scopeView"].as_str().unwrap_or("histogram");
            let mut views = style::actions().items_center().child(format!("第 {} 帧 · 对数像素数", result["frame"]));
            for (key, title) in [("histogram", "直方图"), ("waveform", "亮度波形"), ("vectorscope", "矢量图")] {
                views = views.child(self.action(format!("analysis-{key}"), title, window, cx,
                    move |this, _| this.form["scopeView"] = json!(key)).selected(selected == key));
            }
            panel = panel.child(views).child(if selected == "histogram" {
                histogram(&result["histogram"], self.palette)
            } else {
                scope_view(result, selected, self.palette, window, cx)
            });
            let motion = rows(&result["motion"]);
            if motion.len() > 1 { panel = panel.child(self.motion_actions(seq, motion, window, cx)); }
        }
        panel.child(style::settings_hint("按已保存合成画面跟踪到监视器出点，未设出点取约一秒。压缩小样仅跟踪平移，快速运动、遮挡与缩放会引起偏差。应用后可在动画关键帧修改 X/Y，或撤销。", self.palette))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charts_start_at_bottom_left_and_keep_neutral_axis_and_peak_visible() {
        let map = json!({"columns":3,"counts":[1,0,0, 0,0,0, 0,0,10]});
        let pixels = scope_pixels(&map, true, false);
        assert_eq!(pixels.get_pixel(0, 0)[0], 0);
        assert_eq!(pixels.get_pixel(1, 1)[0], 54);
        assert!(pixels.get_pixel(0, 2)[0] > 54);
        assert_eq!(pixels.get_pixel(2, 0)[0], 255);
        assert_eq!(scope_pixels(&map, true, true).get_pixel(0, 2)[0], 255);
    }

    #[test]
    fn motion_adds_to_trimmed_curves_and_keeps_other_keys() {
        let mut clip = json!({"start":10, "offset":3.25, "animationShift":4.75, "y":3, "animation":{
            "x":[{"at":8,"value":1,"ease":"smooth"},{"at":12,"value":33}], "opacity":[{"at":9,"value":0.5}]}});
        let motion = [json!({"frame":11,"x":0,"y":0}), json!({"frame":12,"x":3,"y":-1})];
        apply_motion(&mut clip, &motion, -1.);
        let curves = &clip["animation"];
        assert_eq!(curves["x"][0]["ease"], "smooth");
        assert_eq!(curves["x"][1], json!({"at":9,"value":6.0,"ease":"linear"}));
        assert_eq!(curves["x"][2]["value"], 14.);
        assert_eq!(curves["x"][3]["at"], 12);
        assert_eq!(curves["y"][1], json!({"at":10,"value":4.0,"ease":"linear"}));
        assert_eq!(curves["opacity"], json!([{"at":9,"value":0.5}]));
    }
}
