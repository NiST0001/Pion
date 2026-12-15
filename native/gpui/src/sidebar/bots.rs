//! The Bot rail borrows the workbench's directory and selection. Only the
//! diagnostic window uses ChatView's built-in sample routes.
use super::*;
use crate::{bots::{BotPanel, bot_card}, theme::NativePalette};
use gpui::{ElementId, Entity};
use gpui_base::input::{InputEvent, InputState};

#[cfg(all(test, target_os = "linux"))]
mod tests;

const SAMPLES: [(&str, &str); 4] = [
    ("tide", "观察卡"), ("amber", "夜景"), ("violet", "留白"), ("mint", "薄荷"),
];

#[derive(Default)]
pub(super) struct BotRail {
    directory: Option<(Entity<BotPanel>, Entity<InputState>)>,
    active: Option<String>,
    preview: usize,
    pub(super) scroll: SmoothScrollHandle,
}

impl BotRail {
    pub(super) fn search(&self) -> Option<&Entity<InputState>> {
        self.directory.as_ref().map(|(_, input)| input)
    }
    pub(super) fn preview_route(&self) -> &'static str { SAMPLES[self.preview].0 }
}

impl SidebarView {
    pub(crate) fn set_bot_panel(&mut self, panel: Entity<BotPanel>, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("搜索智能体");
            state.set_editor_style(project::search_editor_style(self.forced_colors, true));
            state
        });
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.bots.scroll.cancel();
                this.bots.scroll.native().set_offset(Default::default());
                cx.notify();
            }
        }).detach();
        cx.observe(&panel, |this, _, cx| {
            if this.bot_target() { cx.notify(); }
        }).detach();
        self.bots.directory = Some((panel, search));
    }

    pub(crate) fn set_active_bot(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        if self.bots.active.as_deref() != id {
            self.bots.active = id.map(str::to_owned);
            cx.notify();
        }
    }

    pub(super) fn bot_rail(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let enabled = self.running && !self.session_marks_blocked;
        let scroll = &self.bots.scroll;
        scroll.set_animation_enabled(enabled && !self.reduced);
        let body = if let Some((panel, search)) = &self.bots.directory {
            panel.update(cx, |panel, cx| panel.sidebar(self.bots.active.as_deref(), width, search, window, cx))
        } else {
            let p = if self.forced_colors { NativePalette::Contrast } else { NativePalette::default() };
            let mut list = div().w_full().flex().flex_col().gap_2()
                .child(div().text_color(rgb(p.colors().text)).text_size(px(18.)).child("智能体 · 本地预览"));
            for (i, (route, name)) in SAMPLES.into_iter().enumerate() {
                let id = ElementId::from(("sample-bot", i));
                let card = bot_card(id, name, "本地预览", self.bots.preview_route() == route, enabled, 0, p, window, cx)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.bots.preview = i;
                        cx.notify();
                        window.refresh();
                    }));
                list = list.child(div().w_full().flex_none().h(px(68.)).child(card));
            }
            list
        };
        let cancel = scroll.clone();
        scroll.vertical_viewport("bot-sidebar", !enabled).size_full()
            .capture_key_down(move |_: &KeyDownEvent, _, _| cancel.cancel())
            .child(body.flex_none().px(px(if width < 200. { 6. } else { 14. })).pt(px(20.)).pb(px(24.)))
    }
}
