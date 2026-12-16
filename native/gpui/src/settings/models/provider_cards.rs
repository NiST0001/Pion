//! Filtering changes the visible grid only. The captured provider offset and
//! the three presets always address the original global snapshot.
use super::*;
use crate::row_band::RowBand;
use gpui::{Div, ElementId, FontWeight};
use gpui_base::Button;


impl ModelsPanel {
    pub(super) fn selection_button(&self, key: ElementId, label: String, operation: &'static str,
        args: Value, enabled: bool, cx: &Context<Self>) -> Button {
        let stamp = self.stamp.clone();
        Button::new(key).disabled(!enabled).accessibility_label(label)
            .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline())
            .on_click(cx.listener(move |view, _, _, cx| {
                if Rc::ptr_eq(&stamp, &view.stamp) { view.request(operation, args.clone(), cx); }
            }))
    }

    pub(super) fn provider_shown(&self, row: &Provider) -> bool {
        let Some(args) = self.state.pending_args("setProviderVisible") else { return row.visible; };
        match args["preset"].as_str() {
            Some("all") => true,
            Some("none") => false,
            None if args["provider"] == row.id => args["visible"].as_bool().unwrap_or(row.visible),
            // The configured preset needs the host's fresh configuration.
            _ => row.visible,
        }
    }

    pub(super) fn provider_cards(&self, snapshot: &Snapshot, query: &str, editable: bool,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let c = p.colors();
        let generation = Rc::as_ptr(&self.stamp) as usize as u64;
        let mut body = div().w_full().flex_none().flex().flex_col().gap_3();
        if snapshot.providers_availability != "available" {
            return body.child(panel_style::settings_hint("提供商目录读取失败，请刷新重试。", p));
        }
        let shown = snapshot.providers.iter().filter(|row| self.provider_shown(row)).count();
        let mut bar = div().flex().flex_wrap().items_center().gap_2()
            .child(div().flex_grow(1.).text_size(px(18.)).child(format!("模型选择器中显示 {shown} / {} 家", snapshot.providers.len())));
        let enabled = editable && !snapshot.providers.is_empty();
        for (preset, label) in [("all", "全开"), ("none", "全关"), ("configured", "仅显示已配置模型")] {
            let key = ElementId::from(format!("providers-{preset}"));
            let args = json!({"preset":preset,"snapshotId":snapshot.pagination.snapshot_id});
            let applying = self.state.pending_args("setProviderVisible") == Some(&args);
            let button = self.selection_button(key.clone(), label.into(), "setProviderVisible", args, enabled, cx)
                .text_color(panel_style::selection_text(key.clone(), applying, p, window, cx))
                .h(px(36.)).rounded_full().px_4().text_size(px(16.)).child(label);
            bar = bar.child(panel_style::card_feedback(button, key, generation, enabled, 18., p, window, cx));
        }
        body = body.child(bar);
        let indices: Vec<_> = snapshot.providers.iter().enumerate()
            .filter(|(_, row)| query.is_empty() || row.name.to_lowercase().contains(query) || row.id.to_lowercase().contains(query))
            .map(|(index, _)| index).collect();
        let owner = cx.weak_entity();
        body.child(RowBand::squares(indices.len(), 156., 12., move |visible, _, window, cx| {
            owner.update(cx, |view, cx| {
                let Some(s) = &view.snapshot else { return Vec::new(); };
                indices[visible].iter().map(|&index| {
                    let row = &s.providers[index];
                    let key = ElementId::from(("p4-provider", index));
                    let shown = view.provider_shown(row);
                    let gain = panel_style::selection_gain(key.clone(), shown, p, window, cx);
                    let status = if shown { "已显示" } else { "已隐藏" };
                    let label = format!("{}，{}，{}，{status}", row.name, row.id, row.configuration_label());
                    let args = json!({"provider":row.id,"visible":!row.visible,
                        "snapshotId":s.pagination.snapshot_id,"providerOffset":index});
                    let ink = rgb(p.selection_ink()).opacity(gain);
                    let button = panel_style::selection_card(view.selection_button(key.clone(), label, "setProviderVisible", args, enabled, cx), shown, p)
                        .child(div().text_size(px(15.)).text_color(rgb(c.muted).blend(ink)).child(if shown { "✓ 已显示" } else { status }))
                        .child(div().w_full().text_left().whitespace_normal().line_clamp(3).text_size(px(19.)).line_height(px(23.))
                            .font_weight(FontWeight::SEMIBOLD).text_color(rgb(c.text).blend(ink)).child(row.name.clone()))
                        .child(div().w_full().truncate().text_size(px(14.)).text_color(rgb(c.muted))
                            .child(if row.configured.is_boolean() { row.configuration_label().to_owned() } else { row.id.clone() }));
                    panel_style::selection_feedback(button, key, generation, enabled, 15., p, window, cx).into_any_element()
                }).collect()
            }).unwrap_or_default()
        }))
    }
}
