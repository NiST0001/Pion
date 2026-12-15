//! One destination picker for the library selection, images, entities and movies.
use super::*;
use gpui::Focusable;

const TRANSFER: &str = "creation-transfer";
const TITLE: &str = "发送到其他工程";

fn destinations(entries: &[Value], current: &Value, query: &str) -> Vec<usize> {
    let mut matches: Vec<_> = (0..entries.len()).filter(|&i| {
        let entry = &entries[i];
        entry["id"] != *current && (query.is_empty() || ["name", "file"].iter()
            .any(|&key| label(&entry[key]).to_lowercase().contains(query)))
    }).collect();
    matches.sort_by_cached_key(|&i| (label(&entries[i]["name"]).to_lowercase(), label(&entries[i]["file"])));
    matches
}

impl CreationPanel {
    pub(super) fn close_transfer(&mut self) {
        self.fields.remove(TRANSFER);
        self.form[TRANSFER] = Value::Null;
    }

    pub(super) fn open_transfer(&mut self, args: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.close_transfer();
        let search = self.search_input(TRANSFER, "搜索工程名或路径", window, cx);
        let anchor = window.mouse_position();
        self.form[TRANSFER] = json!({"args":args, "x":anchor.x.as_f32(), "y":anchor.y.as_f32()});
        search.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(in crate::creation) fn transfer_row(&self, args: Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = self.ready() && self.form[TRANSFER]["args"] == args;
        let source = ["assetIds", "entityIds", "sequenceIds", "jobIds"].iter()
            .find_map(|&key| args[key][0].as_str()).unwrap_or_default();
        let button = style::action(format!("transfer-{source}"), TITLE, self.ready(), self.wire.scope().epoch,
            self.palette, window, cx).selected(open).on_click(cx.listener(move |this, event, window, cx| {
                if this.ready() && primary_activation(event) {
                    this.open_transfer(args.clone(), window, cx);
                    cx.stop_propagation();
                }
            }));
        style::actions().child(button).when(open, |row| row.child(self.transfer_picker(window, cx)))
    }

    fn transfer_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.palette;
        let forced = p == NativePalette::Contrast;
        let menu = &self.form[TRANSFER];
        let anchor = point(px(menu["x"].as_f64().unwrap_or_default() as f32), px(menu["y"].as_f64().unwrap_or_default() as f32));
        let search = &self.fields[TRANSFER];
        let editor = search.entity_id();
        let query = search.read(cx).value().trim().to_lowercase();
        let targets = destinations(rows(&self.data["entries"]), &self.data["project"]["id"], &query);
        let glass = cx.try_global::<style::PanelGlass>().filter(|_| !forced).and_then(|g| (g.picker)(window, cx, 16.));
        let option = glass.as_ref().map(|g| g.option.clone());
        let viewport = window.viewport_size();
        let count = rows(&menu["args"]["assetIds"]).len();
        let title = if count > 1 { format!("{TITLE} · {count} 项") } else { TITLE.to_owned() };
        let mut body = div().id(TRANSFER).relative().occlude().flex().flex_col().gap_2().p_3().rounded(px(16.))
            .w((viewport.width - px(24.)).clamp(px(1.), px(440.))).text_color(rgb(p.colors().text))
            .when(glass.is_none(), |d| d.bg(rgb(p.colors().panel)))
            .when(forced, |d| d.border_1().border_color(rgb(p.colors().border)))
            .children(glass.map(|g| g.plate)).child(title).child(style::input_with(search, p, None))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                if this.fields.get(TRANSFER).is_some_and(|s| s.entity_id() == editor) {
                    this.close_transfer();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !this.settings_composing(window, cx) {
                    this.close_transfer();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if targets.is_empty() {
            let hint = if query.is_empty() { "请先在创作首页添加其他工程。" } else { "没有匹配的工程。" };
            body = body.child(style::settings_hint(hint, p));
        } else {
            let height = px(66. * targets.len() as f32 - 4.).min((viewport.height - px(140.)).clamp(px(1.), px(326.)));
            let owner = cx.weak_entity();
            let choices = RowBand::new(targets.len(), 62., 4., move |range, _, window, cx| {
                owner.update(cx, |view, cx| {
                    let entries = rows(&view.data["entries"]);
                    targets[range].iter().map(|&i| {
                        let entry = &entries[i];
                        let target = entry["id"].clone();
                        let key = ElementId::from(format!("transfer-target-{target}"));
                        let name = label(&entry["name"]);
                        let file = label(&entry["file"]);
                        let hint = gpui::SharedString::from(format!("{name} · {file}"));
                        let button = style::selection_card(Button::new(key.clone()).cursor_pointer()
                            .accessibility_label(format!("发送到 {hint}")).focus_visible(|s| s.underline())
                            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into()), false, p)
                            .text_left().p_2().justify_center();
                        let (button, lift) = style::feedback(button, key, view.wire.scope().epoch, true, p, window, cx);
                        style::Projected(button.relative().children(option.as_ref().map(|layer| layer(15., lift))))
                            .child(div().w_full().truncate().text_size(px(18.)).line_height(px(24.)).child(name.to_owned()))
                            .child(div().w_full().truncate().text_size(px(15.)).line_height(px(20.))
                                .text_color(rgb(p.colors().muted)).child(file.to_owned()))
                            .on_click(cx.listener(move |this, event, _, cx| {
                                if !this.ready() || !primary_activation(event)
                                    || this.fields.get(TRANSFER).is_none_or(|s| s.entity_id() != editor) { return; }
                                let mut args = this.form[TRANSFER]["args"].take();
                                this.close_transfer();
                                args["targetId"] = target.clone();
                                this.send("transfer", args, cx);
                                cx.stop_propagation();
                            })).into_any_element()
                    }).collect()
                }).unwrap_or_default()
            });
            body = body.child(div().id(format!("transfer-list-{query}")).w_full().h(height).flex().flex_col()
                .overflow_y_scroll().child(choices));
        }
        gpui::deferred(gpui::anchored().position(anchor).snap_to_window().child(body)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_include_forgotten_projects_and_disambiguate_same_names_by_path() {
        let entries = json!([
            {"id":"here", "name":"灯塔", "file":"/A/灯塔.oneironproj"},
            {"id":"old", "name":"灯塔", "file":"/Archive/灯塔.oneironproj", "openedAt":0},
            {"id":"new", "name":"灯塔", "file":"/B/灯塔.oneironproj", "openedAt":123}
        ]);
        let current = json!("here");
        assert_eq!(destinations(rows(&entries), &current, ""), [1, 2]);
        assert_eq!(destinations(rows(&entries), &current, "灯塔"), [1, 2]);
        assert_eq!(destinations(rows(&entries), &current, "archive"), [1]);
    }
}
