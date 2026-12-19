//! Visible track headers, clips and markers on the same snapped row grid.
use super::*;

fn frame_preview_size(lane_height: f32) -> (f32, f32) {
    let height = lane_height - 7. - 4.;
    (height * 16. / 9., height)
}

#[derive(Clone, Copy)]
struct Lane {
    clip: Bounds<Pixels>,
    height: f32,
    rate: f64,
    scale: f64,
}

impl Lane {
    fn intersects(self, x: f32, y: f32, w: f32, h: f32) -> bool {
        px(x) < self.clip.right() && px(x + w) > self.clip.left()
            && px(y) < self.clip.bottom() && px(y + h) > self.clip.top()
    }
}

impl CreationPanel {
    fn video_block(&self, row: &Value, block: &Value, lane: Lane,
        window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let track = if ai(block) { block } else { row };
        let clip = (!ai(block)).then_some(block);
        let left = x_at(start(block), lane.scale);
        let width = x_at(duration(block), lane.scale).max(2.);
        let height = lane.height - 7.;
        if !lane.intersects(left, 3., width, height) { return None; }
        let key = id(block);
        let target = |edge| Target::Block { clip: clip.map(|c| id(c).to_owned()), edge };
        let selection = &self.form[CLIPS]["ids"];
        let selected = rows(selection).iter().any(|value| value == key);
        let active = selected || (!selection.is_array() && self.video.track == id(track) && contains(block, self.video.cursor));
        let ink = self.palette.colors();
        let color = if active { ink.accent } else if audio(track) { ink.warm } else { ink.text };
        let source = match clip {
            Some(c) => c["assetId"].as_str(),
            None if audio(track) && track["preview"] != true => track["selectedId"].as_str(),
            None => None,
        };
        let asset = source.and_then(|key| find(&self.data["project"]["assets"], key));
        let wave = asset.and_then(|a| self.audio_waveform(track, clip, a, lane.rate, height, color));
        let title_height = if ai(track) && wave.is_some() { 18. } else { 20. };
        let title_left = left.max(lane.clip.left().as_f32());
        let title_width = (left + width).min(lane.clip.right().as_f32()) - title_left;
        let name = asset.map_or_else(|| block["name"].as_str().unwrap_or_else(|| track_name(kind(track))), |a| label(&a["name"]));
        let paired = audio(row) && self.generated_sound(block);
        let link = if paired { "AI 原声 · " } else if block["link"].is_string() { "联 · " }
            else if ai(block) && asset.is_some() { "AI · " } else { "" };
        let timing = if ai(block) { format!("{} 秒", ai_seconds(duration(block), lane.rate, true)) }
            else { format!("{:.3} s · {} 帧", duration(block) as f64 / lane.rate, duration(block)) };
        let two_lines = height >= 40. && !ai(track) && wave.is_none();
        let mut title = format!("{link}{name}");
        if !two_lines { title.push_str(&format!(" · {timing}")); }
        let text = |size| div().ml(px(title_left - left)).w(px(title_width)).truncate().px(px(12.))
            .text_size(type_px(size)).line_height(px(title_height));
        let face = ElementId::from(format!("video-block-{}-{key}", id(track)));
        let enabled = self.ready() && row["locked"] != true && !row["linkedTrackId"].is_string();
        let mut content = div().relative().w_full().h(px(height)).flex().flex_col().justify_center().overflow_hidden();
        if ai(track) {
            if !audio(track) && rows(&track["frames"]).is_empty() && track["preview"] != true
                && let Some(asset) = find(&self.data["project"]["assets"], label(&track["selectedId"])) {
                let (w, h) = frame_preview_size(lane.height);
                content = content.child(self.thumb(label(&asset["thumbnail"]), w.min(width), h).absolute().left_0().top(px(2.)));
            }
            content = self.video_marks(content, track, lane, enabled, window, cx);
        }
        let body = self.time_grab(content,
            id(track), target(Edge::Body), cx).id(face.clone()).rounded(px(7.))
            .cursor(match self.video.desk.pointer {
                Pointer::Cut if enabled => gpui::CursorStyle::Crosshair,
                Pointer::Ripple if enabled && clip.is_some() => gpui::CursorStyle::ResizeLeftRight,
                _ => gpui::CursorStyle::PointingHand,
            })
            .when(self.palette == NativePalette::Contrast, |d| d.border_1().border_color(rgb(color)))
            .when(active, |d| d.child(div().absolute().top_0().left_0().w_full().h(px(2.)).bg(rgb(color))))
            .child(text(14.).text_color(rgb(color)).when(selected, |d| d.child("✓ ")).child(title)
                .when(ai(track) && wave.is_none(), |d| d.absolute().left_0().top(px(2.))))
            .when(two_lines, |d| d.child(text(13.).text_color(rgb(ink.muted)).child(timing)))
            .children(wave);
        let mut element = div().absolute().left(px(left)).top(px(3.)).w(px(width)).h(px(height))
            .child(style::selection_feedback(body, face, self.wire.scope().epoch, enabled, 7., self.palette, window, cx).with_images());
        // Keep both grips above the opening cut and any marks close to the edges.
        if !enabled || paired { return Some(element); }
        for (edge, side) in [(Edge::Head, "head"), (Edge::Tail, "tail")] {
            let grip_id = ElementId::from(format!("video-{side}-{}-{key}", id(track)));
            let grip = self.time_grab(div().absolute().top_0().h(px(height)).w(px((width * 0.25).min(12.)))
                .map(|d| if edge == Edge::Head { d.left_0() } else { d.right_0() })
                .flex().items_center().justify_center(), id(track), target(edge), cx)
                .id(grip_id.clone()).cursor(gpui::CursorStyle::ResizeLeftRight);
            let (grip, gain) = style::feedback(grip, grip_id, self.wire.scope().epoch, enabled, self.palette, window, cx);
            element = element.child(grip.child(div().w(px(3.)).h(gpui::relative(0.68)).rounded_full()
                .bg(rgb(color).opacity(if self.palette == NativePalette::Contrast { 1. } else { 0.62 + 0.38 * gain }))));
        }
        Some(element)
    }

    fn video_marks(&self, mut lane: Div, t: &Value, view: Lane, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let scale = view.scale;
        for group in ["frames", "shots", "cues"] {
            let marks = rows(&t[group]);
            let cut = group == "shots";
            let pos = if cut { "start" } else { "at" };
            let (preview_width, preview_height) = frame_preview_size(view.height);
            let frame_mark = group == "frames";
            let max_width = if cut { 8. } else if frame_mark { preview_width } else { 100. };
            let height = if cut { (preview_height - 16.).max(12.) } else { 17. };
            let top = if cut { 3. } else { view.height - 4. - height };
            let x = |m: &Value| x_at(start(t) + frame(&m[pos]), scale);
            let first = marks.partition_point(|m| x(m) + max_width <= view.clip.left().as_f32());
            for (i, mark) in marks.iter().enumerate().skip(first) {
                let at = frame(&mark[pos]);
                let left = x(mark);
                if at >= duration(t) || left >= view.clip.right().as_f32() { break; }
                let next = marks.get(i + 1).map_or(duration(t), |m| frame(&m[pos])).min(duration(t));
                let width = x_at(next - at, scale).clamp(2., max_width);
                if !view.intersects(left, 3., width, view.height - 7.) { continue; }
                if frame_mark && let Some(asset) = find(&self.data["project"]["assets"], label(&mark["assetId"])) {
                    lane = lane.child(self.thumb(label(&asset["thumbnail"]), width, preview_height)
                        .absolute().top(px(2.)).left(px(x_at(at, scale)))
                        .when(mark["submit"] == false, |d| d.opacity(0.5)));
                }
                let width = if frame_mark { width.min(30.) } else { width };
                let lock = !enabled || (cut && at == 0);
                let target = if lock { Target::Seek } else { Target::Mark(group, id(mark).to_owned()) };
                let element_id = ElementId::from(format!("video-mark-{}", id(mark)));
                let base = div().absolute().left(px(x_at(at, scale))).top(px(top - 3.)).h(px(height)).w(px(width)).overflow_hidden();
                let base = self.time_grab(base, id(t), target, cx).id(element_id.clone())
                    .cursor(if lock { gpui::CursorStyle::Crosshair } else { gpui::CursorStyle::ResizeLeftRight });
                let (base, gain) = style::feedback(base, element_id, self.wire.scope().epoch, self.ready(), p, window, cx);
                let ink = rgb(if cut { p.colors().accent } else { p.colors().text });
                let mut mark_area = base.flex().items_center().gap_1().text_size(type_px(13.))
                    .child(div().h_full().flex_none().w(px(if cut { 3. } else { 1. }))
                        .bg(ink.opacity(if p == NativePalette::Contrast { 1. } else { 0.66 + 0.34 * gain })));
                if frame_mark {
                    mark_area = mark_area.child(div().flex_1().text_center().child("◆"));
                } else if group == "cues" {
                    mark_area = mark_area.child(div().truncate().child(format!("♪ {}", label(&mark["text"]))));
                }
                lane = lane.child(mark_area);
            }
        }
        lane
    }

    fn video_track_name(&self, track: &Value, number: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = id(track).to_owned();
        let active = self.video.drag.as_ref().and_then(|d| d.destination.as_ref().map(Destination::key))
            .map_or_else(|| owns(track, &self.video.track), |to| key == to);
        let at = start(track);
        let ink = self.palette.colors();
        let color = if active { ink.accent } else if audio(track) { ink.warm } else { ink.text };
        let code = format!("{}{number}", if audio(track) { "A" } else { "V" });
        let name = track["name"].as_str().unwrap_or_else(|| track_name(kind(track)));
        let mut detail = [("locked", "锁定"), ("hidden", "隐藏"), ("muted", "静音"), ("solo", "独奏")]
            .into_iter().filter_map(|(flag, title)| (track[flag] == true).then_some(title)).collect::<Vec<_>>().join(" · ");
        if detail.is_empty() {
            detail = format!("{} 段", blocks(track).count());
        }
        let title: gpui::SharedString = format!("{code} · {name} · {detail}").into();
        let contrast = self.palette == NativePalette::Contrast;
        let height = self.video.desk.lane_height();
        let manage = key.clone();
        let button = self.action(format!("video-track-{key}"), "", window, cx, move |this, _| {
            this.video.track = key.clone();
            this.timeline_seek(at);
        }).w_full().h(px((height - 12.).clamp(32., 56.))).min_w_0().overflow_hidden().px_2().gap_2().selected(active)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .accessibility_label(title.clone())
            .tooltip(move |_, cx| cx.new(|_| crate::controls::StatusHint(title.clone(), contrast)).into())
            .child(style::CodeText(div().flex_none().text_size(type_px(15.)).text_color(rgb(color))
                .font_weight(gpui::FontWeight::SEMIBOLD).when(active, |d| d.underline()).child(code)))
            .child(div().flex_1().min_w_0().text_left().line_height(px(19.))
                .child(div().text_size(type_px(15.)).truncate().text_color(rgb(if active { color } else { ink.text })).child(name.to_owned()))
                .when(height >= 56., |d| d.child(div().text_size(type_px(13.)).truncate().text_color(rgb(ink.muted)).child(detail))));
        div().size_full().min_w_0().flex().items_center().child(button)
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| {
                if !this.ready() || this.video.drag.is_some() { return; }
                this.video.stop();
                this.video.track = manage.clone();
                this.clear_clip_selection();
                this.video.desk.timeline = Some(Controls::Tracks);
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
    }

    fn video_lane(&self, track: &Value, view: Lane, landing: Option<(i64, Placement)>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = self.palette.colors();
        let mut lane = self.time_grab(div().relative().size_full().cursor(gpui::CursorStyle::Crosshair)
            .child(div().absolute().bottom_0().w_full().h(px(1.)).bg(rgb(colors.border))), id(track), Target::Seek, cx);
        // Both sorted lists use the same row, time origin and visible bounds.
        for group in ["clips", "generations"] {
            let items = rows(&track[group]);
            let stop = items.partition_point(|c| x_at(start(c), view.scale) < view.clip.right().as_f32());
            lane = lane.children(items[..stop].iter().filter_map(|c|
                self.video_block(track, c, view, window, cx)));
        }
        if let Some((at, action)) = landing {
            let title = match action { Placement::Clip => "插入片段", Placement::Frame => "放入本镜头", Placement::CutFrame => "切镜放图" };
            lane = lane.child(div().absolute().left(px(x_at(at, view.scale))).h_full().px_1()
                .border_l_2().border_color(rgb(colors.accent)).text_size(type_px(14.)).child(format!("{title} · 第 {at} 帧")));
        }
        lane
    }

    pub(super) fn video_lanes(&self, mut seq: Value, focus: gpui::FocusHandle, track_space: f32, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let rate = fps(&seq);
        let pps = self.video.pixels_per_second();
        let scale = pps / rate;
        let rate_label = if frame(&seq["fpsDen"]) > 1 { format!("{}/{} fps", seq["fps"], seq["fpsDen"]) }
            else { format!("{rate} fps") };
        let length = extent(&seq);
        let width = self.video.width(length, rate);
        let ruler = self.video_ruler(&seq, length, scale, cx);
        // Project the new lane as an insertion line, keeping all hit rows stationary.
        let insertion = self.video.drag.as_ref().and_then(|drag| {
            let Destination::Insert { index, lane } = drag.destination.as_ref()? else { return None };
            (id(&seq["tracks"][*index]) == id(lane)).then(|| (*index, list(&mut seq, "tracks").remove(*index)))
        });
        let count = rows(&seq["tracks"]).len();
        let mut counts = [0; 2];
        let mut active = None;
        let numbers: Vec<_> = rows(&seq["tracks"]).iter().enumerate().map(|(i, t)| {
            if owns(t, &self.video.track) { active = Some(i); }
            let n = &mut counts[audio(t) as usize];
            *n += 1;
            *n
        }).collect();
        let seq = Rc::new(seq);
        let labels = seq.clone();
        let owner = cx.weak_entity();
        let gutter = || div().flex().flex_col().w(px(146.)).max_w(gpui::relative(0.35)).min_w_0().flex_none();
        let height = self.video.desk.lane_height();
        let names = gutter()
            .child(RowBand::new(count, height, 0., move |visible, _, window, cx| {
                owner.update(cx, |view, cx| visible.map(|i| view.video_track_name(&labels["tracks"][i], numbers[i], window, cx)
                    .into_any_element()).collect()).unwrap_or_default()
            }));
        let owner = cx.weak_entity();
        let tracks = RowBand::new(count, height, 0., move |visible, grid, window, cx| {
            let clip = window.content_mask().bounds;
            owner.update(cx, |view, cx| {
                // Reveal a newly selected off-screen track once, then let manual scrolling win.
                let desk = &mut view.video.desk;
                if desk.active_row != active {
                    desk.active_row = active;
                    if let Some(i) = active && !visible.contains(&i) && !visible.is_empty() {
                        let delta = desk.tracks.bounds().center().y - grid.bounds(i).center().y;
                        desk.tracks.set_offset(desk.tracks.offset() + point(px(0.), delta));
                        window.request_animation_frame();
                    }
                }
                view.video.lanes = Some(LaneViewport { visible: visible.clone(), grid, clip });
                let landing = view.asset_drop(&seq, window.mouse_position());
                let last = visible.end;
                visible.map(|i| {
                    let row = grid.bounds(i);
                    let clip = Bounds::new(clip.origin - row.origin, clip.size);
                    let lane = Lane { clip, height: row.size.height.as_f32(), rate, scale };
                    let drop = landing.filter(|&(row, _, _)| row == i).map(|(_, at, action)| (at, action));
                    let mut body = view.video_lane(&seq["tracks"][i], lane, drop, window, cx);
                    if let Some((at, track)) = &insertion && (*at == i || (*at == last && i + 1 == last)) {
                        let top = if *at == i { clip.top().max(px(0.)) }
                            else { row.size.height.min(clip.bottom()) - px(24.) };
                        let left = px(x_at(start(track), scale));
                        let color = rgb(p.colors().accent);
                        body = body.child(div().absolute().top(top).w_full().h(px(24.)).text_color(color)
                            .child(div().absolute().w_full().h(px(2.)).bg(color).when(*at != i, |d| d.bottom_0()))
                            .child(div().absolute().left(left).w(px(x_at(duration(track), scale))).h_full().bg(color.opacity(0.22)))
                            .child(div().ml(left.max(clip.left()).min(clip.right() - px(170.))).px_1().text_size(type_px(15.))
                                .child(format!("＋ {}轨 · 第 {} 帧", track_name(kind(track)), start(track)))));
                    }
                    body.into_any_element()
                }).collect()
            }).unwrap_or_default()
        });
        let timeline = focus.clone();
        let lanes = div().relative().w(px(width)).min_w(gpui::relative(1.)).min_h(gpui::relative(1.))
            .flex_none().flex().flex_col().child(tracks)
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.open_lane_menu(&timeline, event.position, window, cx);
            }))
            .on_scroll(cx.listener(Self::timeline_wheel));
        let needle = div().absolute().left(px(x_at(self.video.cursor, scale))).top_0().bottom_0()
            .w(px(2.)).bg(rgb(p.colors().accent));
        let key_focus = focus.clone();
        let lines = div().id("video-scroll-x").min_w_0().flex_1().overflow_x_scroll()
            .restrict_scroll_to_axis().track_scroll(&self.video.timeline)
            .child(lanes.child(needle));
        let tracks = div().id("video-scroll-y").w_full().flex_1().min_h_0().flex().flex_col()
            .overflow_y_scroll().restrict_scroll_to_axis().track_scroll(&self.video.desk.tracks)
            .child(div().w_full().min_h(gpui::relative(1.)).flex_shrink_0().flex().gap_2()
                .on_scroll(cx.listener(Self::timeline_wheel)).child(names).child(lines));
        // Prepaint the lanes first. The fixed ruler reads this frame's snapped
        // horizontal origin after GPUI has clamped the scroll range.
        let fixed = div().absolute().top_0().left_0().h(px(RULER)).w_full().flex().gap_2()
            .on_scroll(cx.listener(Self::timeline_wheel))
            .child(gutter().justify_center().truncate().text_size(type_px(14.)).child(rate_label))
            .child(div().flex_1().min_w_0().overflow_hidden().child(ruler));
        let surface = div().id("video-timeline-surface").relative().size_full().flex().flex_col().pt(px(RULER))
            .role(gpui::Role::Group).aria_label(shortcuts::FINE_HINT)
            .track_focus(&focus)
            .capture_any_mouse_down(move |e, window, cx| {
                if e.button == MouseButton::Left { window.focus(&focus, cx); }
            })
            .on_key_down(cx.listener(move |this, event, window, cx| {
                if key_focus.is_focused(window) { this.timeline_key(event, window, cx); }
            })).child(tracks).child(fixed);
        div().w_full().min_w_0().h(px(RULER + track_space)).flex_grow(1.).flex_shrink_0().child(surface)
    }
}

#[cfg(test)]
#[test]
fn frame_preview_uses_the_clip_height_at_every_zoom() {
    for height in [40., LANE, 160.] {
        let (w, h) = frame_preview_size(height);
        assert_eq!(h + 4., height - 7.);
        assert!((w / h - 16. / 9.).abs() < 0.001);
    }
    assert!(frame_preview_size(LANE).0 > 90.);
}

#[cfg(test)]
#[test]
fn lane_clip_keeps_crossing_blocks_and_skips_invisible_marker_rows() {
    let clip = Bounds::new(point(px(400.), px(28.)), gpui::size(px(200.), px(20.)));
    let lane = Lane { clip, height: LANE, rate: 30., scale: 1. };
    assert!(lane.intersects(0., 3., 800., 57.));
    assert!(lane.intersects(599., 28., 2., 34.));
    assert!(!lane.intersects(0., 28., 400., 34.));
    assert!(!lane.intersects(600., 28., 2., 34.));
    assert!(!lane.intersects(430., 3., 8., 23.));
}
