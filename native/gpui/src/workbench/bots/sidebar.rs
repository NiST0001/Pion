//! Directory actions use Bot IDs. Only a confirmed SDK selection lights a card.
use super::*;
use crate::controls::{RowBand, StatusHint};
use gpui::{App, FontWeight, rgb};

pub(super) fn mode_label(bot: &Value) -> String {
    let mode = match label(&bot["mode"]) { "cognition" => "心智", "direct" => "普通", _ => "" };
    if bot["status"] == "archived" { format!("{mode} · 已归档") } else { mode.into() }
}

pub(crate) fn bot_card(id: ElementId, name: &str, mode: &str, selected: bool, enabled: bool, epoch: u64,
    p: NativePalette, window: &mut Window, cx: &mut App) -> style::Projected<Button> {
    let ink = if selected { p.selection_ink() } else { p.colors().text };
    let detail = if selected { format!("✓ {mode}") } else { mode.into() };
    let hint: gpui::SharedString = format!("{name} · {mode}").into();
    let card = style::selection_card(Button::new(id.clone()).disabled(!enabled)
        .accessibility_label(hint.clone()).when(enabled, |b| b.cursor_pointer())
        .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), p == NativePalette::Contrast)).into())
        .focus_visible(|s| s.underline()), selected, p)
        .overflow_hidden().py_2().px_2()
        .child(div().w_full().text_left().truncate().text_size(px(19.)).line_height(px(26.))
            .font_weight(FontWeight::SEMIBOLD).text_color(rgb(ink)).child(name.to_owned()))
        .child(div().w_full().text_left().truncate().text_size(px(15.)).line_height(px(20.))
            .text_color(rgb(if selected { ink } else { p.colors().muted })).child(detail));
    style::selection_feedback(card, id, epoch, enabled, 15., p, window, cx)
}

impl BotPanel {
    pub(crate) fn sidebar(&self, active: Option<&str>, width: f32, search: &Entity<InputState>,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let compact = width < 224.;
        let query = search.read(cx).value().trim().to_lowercase();
        let mut header = style::actions().justify_between()
            .child(div().text_size(px(18.)).child("智能体"))
            .child(self.action("bots-refresh", "刷新", window, cx, |p,cx| p.send("list", json!({}), cx)).px_2());
        if self.template.is_object() {
            header = header.child(self.action("bots-create", if compact { "新建" } else { "＋ 新建智能体" }, window, cx,
                |p,cx| p.edit_profile(p.template.clone(), cx)).px_2());
        }
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_2().text_color(rgb(p.colors().text))
            .child(header).child(style::input(search, p, cx));
        if let Some(error) = &self.error && self.page == Page::List {
            body = body.child(div().w_full().whitespace_normal().child(error.clone()));
        }

        let mut found = false;
        for archived in [false, true] {
            let indices: Vec<_> = self.bots.iter().enumerate().filter_map(|(i, bot)| {
                ((bot["status"] == "archived") == archived && (query.is_empty()
                    || label(&bot["name"]).to_lowercase().contains(&query) || mode_label(bot).contains(&query))).then_some(i)
            }).collect();
            if indices.is_empty() { continue; }
            found = true;
            if archived {
                body = body.child(div().pt_3().text_size(px(16.)).text_color(rgb(p.colors().muted))
                    .child(format!("已归档 · {}", indices.len())));
            }
            let owner = cx.weak_entity();
            let bots = self.bots.clone();
            let active = active.map(str::to_owned);
            body = body.child(RowBand::new(indices.len(), 68., 8., move |visible, _, window, cx| {
                owner.update(cx, |panel, cx| indices[visible].iter().map(|&i| {
                    let bot = &bots[i];
                    let current = !archived && bot["botId"].as_str() == active.as_deref();
                    panel.bot_row(bot, current, compact, window, cx).into_any_element()
                }).collect()).unwrap_or_default()
            }));
        }
        if !found && self.template.is_object() {
            body = body.child(style::settings_hint(if query.is_empty() { "暂无智能体" } else { "没有匹配的智能体" }, p));
        }
        body
    }

    fn bot_row(&self, bot: &Value, current: bool, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = label(&bot["botId"]);
        let name = label(&bot["name"]);
        let archived = bot["status"] == "archived";
        let selected = bot.clone();
        let key = ElementId::from(format!("bot-select-{id}"));
        let card = bot_card(key, name, &mode_label(bot), current, self.ready(), self.wire.scope().epoch,
            self.palette, window, cx).on_click(cx.listener(move |panel, _, _, cx| {
                if !panel.ready() { return; }
                panel.picker.retire();
                if archived {
                    panel.configure(label(&selected["botId"]), cx);
                } else if current {
                    panel.show(Page::List, Value::Null);
                    cx.emit(ShowBotPage);
                } else {
                    panel.selected = selected.clone();
                    panel.send("open", json!({"botId":selected["botId"]}), cx);
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let target = id.to_owned();
        let title = if archived { "恢复" } else { "配置" };
        let manage = self.action(format!("bot-manage-{id}"), title, window, cx, move |panel,cx| {
            if archived { panel.send("archive", json!({"botId":target,"archived":false}), cx); }
            else { panel.configure(&target, cx); }
        }).px_2().flex_none().when(compact, |b| b.px_1().text_size(px(14.)))
            .accessibility_label(format!("{title} · {name}"));
        div().size_full().flex().items_center().gap_1()
            .child(div().flex_1().min_w_0().h_full().child(card)).child(manage)
    }
}
