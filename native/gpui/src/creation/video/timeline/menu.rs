//! The secondary button picks a lane and a frame without starting the current pointer tool.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::controls::primary_activation;
use gpui::{AnyElement, FocusHandle};

pub(in crate::creation::video) struct Menu {
    anchor: Point<Pixels>,
    focus: FocusHandle,
    timeline: FocusHandle,
}

impl CreationPanel {
    pub(super) fn open_lane_menu(&mut self, timeline: &FocusHandle, anchor: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() || self.video.drag.is_some() { return; }
        let Some(seq) = self.clip_sequence() else { return };
        let Some(index) = self.video.lanes.as_ref().and_then(|view| view.at(anchor)) else { return };
        let row = &seq["tracks"][index];
        if row["locked"] == true { return; }
        let scale = self.video.pixels_per_second() / fps(seq);
        let x = (anchor.x - self.video.timeline_origin()).as_f32();
        // Match paint order and the two-pixel minimum of very short cuts.
        let block = blocks(row).rev().find(|c| {
            let left = x_at(start(c), scale);
            x >= left && x < left + x_at(duration(c), scale).max(2.)
        });
        let mut at = self.video.time_at(anchor.x, fps(seq)).max(0);
        if let Some(c) = block { at = at.clamp(start(c), end(c) - 1); }
        let target = id(block.filter(|c| ai(c)).unwrap_or(row)).to_owned();
        let ids = block.map_or(Value::Null, |c| json!([id(c)]));
        self.video.seek(at);
        self.video.track = target;
        self.form[CLIPS]["ids"] = ids;
        let focus = cx.focus_handle();
        window.prevent_default();
        window.focus(&focus, cx);
        self.video.menu = Some(Menu { anchor, focus, timeline: timeline.clone() });
        cx.stop_propagation();
        cx.notify();
    }

    fn lane_item(&self, key: String, title: String, window: &mut Window, cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> style::Projected<Button> {
        let focus = self.video.menu.as_ref().unwrap().focus.clone();
        self.menu_item(format!("video-menu-{key}"), title, window, cx)
            .on_click(cx.listener(move |this, event, window, cx| {
                if !primary_activation(event) || !this.ready() { return; }
                let Some(menu) = this.video.menu.take_if(|m| m.focus == focus) else { return };
                window.focus(&menu.timeline, cx);
                run(this, cx);
                cx.stop_propagation();
                cx.notify();
            }))
    }

    pub(super) fn lane_menu(&self, seq: &Value, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.video.menu.as_ref()?;
        let lane = owner(seq, &self.video.track)?;
        let focus = menu.focus.clone();
        let timeline = menu.timeline.clone();
        let viewport = window.viewport_size();
        let body = style::context_menu("video-lane-menu", &focus, self.palette, window, cx)
            .w((viewport.width - px(16.)).clamp(px(1.), px(260.))).text_color(rgb(self.palette.colors().text))
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                if this.video.menu.as_ref().is_some_and(|m| m.focus == focus) { this.video.menu = None; cx.notify(); }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.video.menu = None;
                    window.focus(&timeline, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        let body = if let Some(block) = self.picked_block(lane) {
            let body = self.effect_menu(body, block, audio(lane), window, cx);
            if ai(block) {
                let body = body.when(!audio(block), |d| d.child(self.lane_item("shot".into(), "切镜".into(), window, cx,
                    |this, cx| this.cut_at_cursor(None, true, cx))));
                let title = if audio(block) { "转换为音频片段" } else { "转换为视频片段" };
                let convert = self.lane_item("convert".into(), title.into(), window, cx,
                    |this, cx| this.timeline_command("version.convert", json!({}), cx));
                body.child(if block["selectedId"].is_string() { convert } else {
                    let forced = self.palette == NativePalette::Contrast;
                    style::Projected(convert.0.disabled(true).tooltip(move |_, cx|
                        cx.new(|_| crate::controls::StatusHint("请先选择生成结果".into(), forced)).into()))
                })
            } else { body }
        } else {
            self.insert_menu(body, audio(lane), window, cx)
        };
        Some(motion::popup(body, menu.anchor, self.palette, window, cx))
    }

    fn effect_menu(&self, mut body: gpui::Stateful<Div>, block: &Value, sound: bool,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        use inspector::EffectAction::*;
        let title = if sound { "添加效果 · 声音" } else { "添加效果 · 画面" };
        body = body.child(studio::caption(title, self.palette).px_3().py_1());
        let mut item = |name: &str, title: &str, action| self.lane_item(name.to_owned(), title.to_owned(), window, cx,
            move |this, cx| {
                this.open_effects(action);
                if !matches!(action, Edit) { this.property_changed(cx); }
            });
        if sound {
            let state = &self.form[&format!("fx:{}", self.prop_prefix(block))];
            let active = if state["source"]["denoise"] == block["denoise"] {
                state["denoise"].as_bool().unwrap_or_default()
            } else { block["denoise"] == true };
            body.child(item("denoise", if active { "✓ 降噪" } else { "＋ 降噪" }, Denoise))
                .child(item("mix", "调整声像与高低音", Edit))
        } else {
            for &(name, title, value) in inspector::EFFECTS {
                body = body.child(item(name, &format!("＋ {title}"), Add(name, value)));
            }
            body.child(item("effects", "编辑效果链", Edit))
        }
    }

    fn insert_menu(&self, mut body: gpui::Stateful<Div>, sound: bool,
        window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let title = format!("添加片段 · 第 {} 帧", self.video.cursor);
        body = body.child(studio::caption(&title, self.palette).px_3().py_1());
        let modes = if sound { inspector::AUDIO_MODES } else { &[("aiVideo", "视频分镜")][..] };
        for &(mode, title) in modes {
            body = body.child(self.lane_item(mode.into(), format!("＋ {title}"), window, cx,
                move |this, cx| this.add_generation(mode, cx)));
        }
        let assets = rows(&self.data["project"]["assets"]);
        let mut choices: Vec<_> = self.page_assets().filter_map(|(i, a)| (audio(a) == sound).then_some(i)).collect();
        if let Some(i) = choices.iter().position(|&i| id(&assets[i]) == self.video.asset) { choices[..=i].rotate_right(1); }
        if !choices.is_empty() {
            let height = px(36. * choices.len() as f32).min((window.viewport_size().height - px(232.)).clamp(px(36.), px(216.)));
            let owner = cx.weak_entity();
            let entries = RowBand::new(choices.len(), 36., 0., move |visible, _, window, cx| {
                owner.update(cx, |view, cx| {
                    let assets = rows(&view.data["project"]["assets"]);
                    choices[visible].iter().map(|&i| {
                        let asset = &assets[i];
                        let key = id(asset).to_owned();
                        let title = format!("{} · {}", track_name(kind(asset)), label(&asset["name"]));
                        view.lane_item(format!("asset-{key}"), title, window, cx, move |this, cx| {
                            this.video.asset = key.clone();
                            this.place_asset(cx);
                        }).into_any_element()
                    }).collect()
                }).unwrap_or_default()
            });
            body = body.child(studio::caption("从本视频素材添加", self.palette).px_3().py_1())
                .child(div().id("video-menu-assets").w_full().h(height).flex().flex_col().smooth_y(window, cx, None).child(entries));
        }
        body
    }
}
