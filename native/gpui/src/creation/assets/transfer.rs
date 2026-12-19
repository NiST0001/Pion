//! Shared searchable destinations for project transfers and links within the library.
use pion_native_dev::scroll::SmoothViewport;
use super::*;
use gpui::Focusable;

const TRANSFER: &str = "creation-transfer";
const TITLE: &str = "发送到其他工程";
const LINKS: &str = "链接到目录…";

struct Target {
    id: String,
    name: String,
    detail: String,
    field: &'static str,
}

fn paths(data: &Value) -> impl Iterator<Item = (&str, String)> {
    folder_titles(data).map(|(id, title)| {
        let path = data["assetDirectories"][id].as_str().map(str::to_owned).unwrap_or(title);
        (id, path)
    })
}

fn link_targets(data: &Value, selection: &Value, query: &str) -> Vec<Target> {
    let counts = folder_counts(rows(&data["project"]["assets"]).iter().filter(|a| selection[studio::id(a)] == true));
    let mut targets = Vec::new();
    for (id, name) in paths(data) {
        if !name.to_lowercase().contains(query) && !id.to_lowercase().contains(query) { continue; }
        let (originals, linked) = counts.entries.get(id).copied().unwrap_or_default();
        let missing = counts.total - originals - linked;
        let mut add = |field, detail| targets.push(Target { id: id.to_owned(), name: name.clone(), detail, field });
        if missing > 0 && (!matches!(id, IMAGE_FOLDER | "output:image") || counts.images == counts.total) { add("link", format!("链接到这里 · {missing} 项")); }
        if linked > 0 { add("unlink", format!("移除链接 · {linked} 项")); }
    }
    targets
}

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
        self.open_destination(args, false, window, cx);
    }

    pub(super) fn open_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_destination(json!({"action":"move","assetIds":self.selected_assets(),"from":self.asset_folder()}), true, window, cx);
    }

    fn choose_destination(&mut self, field: &str, target: &str, cx: &mut Context<Self>) {
        let mut args = self.form[TRANSFER]["args"].take();
        self.close_transfer();
        match field {
            "move" => self.send("assets.move", json!({"ids":args["assetIds"],"from":args["from"],"folderId":target}), cx),
            "link" | "unlink" => self.send("assets.update", json!({"ids":args["assetIds"], (field):target}), cx),
            _ => {
                args[field] = json!(target);
                self.send(if field == "parent" { "folders.edit" } else { "transfer" }, args, cx);
            }
        }
    }

    pub(super) fn open_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_destination(json!({"assetIds": self.selected_assets()}), true, window, cx);
    }

    pub(super) fn folder_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        (self.ready() && self.form[TRANSFER]["args"]["action"].is_string()).then(|| self.transfer_picker(window, cx))
    }

    pub(super) fn open_destination(&mut self, args: Value, links: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_transfer();
        let hint = if links { "搜索或输入工程相对路径，如 assets/图像/素材" } else { "搜索工程名或路径" };
        let search = self.search_input(TRANSFER, hint, window, cx);
        let anchor = window.mouse_position();
        self.form[TRANSFER] = json!({"args":args, "links":links, "x":anchor.x.as_f32(), "y":anchor.y.as_f32()});
        search.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(in crate::creation) fn transfer_row(&self, args: Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let open = self.ready() && self.form[TRANSFER]["args"] == args;
        let source = ["assetIds", "entityIds", "sequenceIds", "jobIds"].iter()
            .find_map(|&key| args[key][0].as_str()).unwrap_or_default();
        let links = self.form[TRANSFER]["links"] == true;
        let mut row = style::actions();
        if self.page == CreationPage::Assets {
            row = row.child(style::action("asset-links", LINKS, self.ready(), self.wire.scope().epoch, self.palette, window, cx)
                .selected(open && links).on_click(cx.listener(|this, event, window, cx| {
                    if this.ready() && primary_activation(event) {
                        this.open_links(window, cx);
                        cx.stop_propagation();
                    }
                })));
        }
        let button = style::action(format!("transfer-{source}"), TITLE, self.ready(), self.wire.scope().epoch,
            self.palette, window, cx).selected(open && !links).on_click(cx.listener(move |this, event, window, cx| {
                if this.ready() && primary_activation(event) {
                    this.open_transfer(args.clone(), window, cx);
                    cx.stop_propagation();
                }
            }));
        row.child(button).when(open, |row| row.child(self.transfer_picker(window, cx)))
    }

    fn transfer_picker(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.palette;
        let forced = p == NativePalette::Contrast;
        let menu = &self.form[TRANSFER];
        let anchor = point(px(menu["x"].as_f64().unwrap_or_default() as f32), px(menu["y"].as_f64().unwrap_or_default() as f32));
        let search = &self.fields[TRANSFER];
        let editor = search.entity_id();
        let input = search.read(cx).value().trim().replace('\\', "/");
        let path = input.trim_start_matches("./").trim_end_matches('/');
        let query = path.to_lowercase();
        let links = menu["links"] == true;
        let folder = menu["args"]["id"].as_str();
        let moving = menu["args"]["action"] == "move";
        let targets = if let Some(id) = folder {
            let branch = folder_branch(&self.data, id);
            let current = self.form["assetFolder"].as_str().unwrap_or("folder:");
            paths(&self.data).filter(|(key, name)| !branch.contains(key) && *key != current
                && name.to_lowercase().contains(&query) && (moving || !rows(&self.data["project"]["folderLinks"]).iter()
                    .any(|l| l["id"] == id && l["parent"] == *key)))
                .map(|(key, name)| Target { id: key.to_owned(), name,
                    detail: if moving { "移到这里" } else { "在这里创建文件夹链接" }.into(), field: "parent" }).collect()
        } else if moving {
            let current = menu["args"]["from"].as_str();
            let assets = rows(&self.data["project"]["assets"]);
            let images = assets.iter().filter(|a| self.form["assetIds"][studio::id(a)] == true).all(|a| a["kind"] == "image");
            paths(&self.data).filter(|(id, name)| Some(*id) != current && name.to_lowercase().contains(&query)
                && (images || !matches!(*id, "image" | "output:image")))
                .map(|(id, name)| Target { id: id.to_owned(), name, detail: "移到这里".into(), field: "move" }).collect()
        } else if links {
            link_targets(&self.data, &self.form["assetIds"], &query)
        } else {
            let entries = rows(&self.data["entries"]);
            destinations(entries, &self.data["project"]["id"], &query).into_iter().map(|i| Target {
                id: studio::id(&entries[i]).to_owned(), name: label(&entries[i]["name"]).to_owned(),
                detail: label(&entries[i]["file"]).to_owned(), field: "targetId",
            }).collect()
        };
        let glass = cx.try_global::<style::PanelGlass>().filter(|_| !forced).and_then(|g| (g.picker)(window, cx, 16.));
        let option = glass.as_ref().map(|g| g.option.clone());
        let viewport = window.viewport_size();
        let count = rows(&menu["args"]["assetIds"]).len();
        let title = if folder.is_some() { if moving { "移动文件夹" } else { "链接文件夹" } }
            else if moving { "移动到目录" } else if links { "管理素材链接" } else { TITLE };
        let title = if count > 1 { format!("{title} · {count} 项") } else { title.to_owned() };
        let exact = targets.iter().find(|t| moving && t.name == path).map(|t| (t.field, t.id.clone()));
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
            .capture_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                if this.settings_composing(window, cx) { return; }
                if event.keystroke.key == "enter" && !event.is_held && this.ready()
                    && let Some((field, id)) = &exact
                    && this.fields.get(TRANSFER).is_some_and(|s| s.entity_id() == editor && s.focus_handle(cx).is_focused(window)) {
                    this.choose_destination(field, id, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                } else if event.keystroke.key == "escape" {
                    this.close_transfer();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if targets.is_empty() {
            let hint = if links { "没有可用的目标目录。" }
                else if query.is_empty() { "请先在创作首页添加其他工程。" } else { "没有匹配的工程。" };
            body = body.child(creation_hint(hint, p));
        } else {
            let height = px(66. * targets.len() as f32 - 4.).min((viewport.height - px(140.)).clamp(px(1.), px(326.)));
            let owner = cx.weak_entity();
            let choices = RowBand::new(targets.len(), 62., 4., move |range, _, window, cx| {
                owner.update(cx, |view, cx| {
                    targets[range].iter().map(|entry| {
                        let target = entry.id.clone();
                        let field = entry.field;
                        let key = ElementId::from(format!("transfer-{field}-{target}"));
                        let name = &entry.name;
                        let detail = &entry.detail;
                        let hint = gpui::SharedString::from(format!("{name} · {detail}"));
                        let button = style::selection_card(Button::new(key.clone()).cursor_pointer()
                            .accessibility_label(hint.clone()).focus_visible(|s| s.underline())
                            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into()), false, p)
                            .text_left().p_2().justify_center();
                        let (button, lift) = style::feedback(button, key, view.wire.scope().epoch, true, p, window, cx);
                        style::Projected(button.relative().children(option.as_ref().map(|layer| layer(15., lift))))
                            .child(div().w_full().truncate().text_size(type_px(18.)).line_height(px(24.)).child(name.to_owned()))
                            .child(div().w_full().truncate().text_size(type_px(15.)).line_height(px(20.))
                                .text_color(rgb(if field == "unlink" { p.selection_ink() } else { p.colors().muted })).child(detail.to_owned()))
                            .on_click(cx.listener(move |this, event, _, cx| {
                                if !this.ready() || !primary_activation(event)
                                    || this.fields.get(TRANSFER).is_none_or(|s| s.entity_id() != editor) { return; }
                                this.choose_destination(field, &target, cx);
                                cx.stop_propagation();
                            })).into_any_element()
                    }).collect()
                }).unwrap_or_default()
            });
            body = body.child(div().id(format!("transfer-list-{query}")).w_full().h(height).flex().flex_col()
                .smooth_y(window, cx, None).child(choices));
        }
        motion::popup(body, anchor, p, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_links_distinguish_equal_names_partial_batches_and_originals() {
        let data = json!({"assetFolders":[{"id":"image","name":"图像"},{"id":"video:a","name":"视频/海"},
            {"id":"video:b","name":"视频/海"},{"id":"folder:","name":""}],"project":{"assets":[
            {"id":"i","kind":"image","folderId":"video:a","links":["video:b","image"]},
            {"id":"v","kind":"video","folder":""}
        ]}});
        let selected = json!({"i":true,"v":true});
        let targets = link_targets(&data, &selected, "海");
        assert_eq!(targets.iter().map(|t| (t.id.as_str(), t.name.as_str(), t.field)).collect::<Vec<_>>(), [
            ("video:a", "视频/海 · #1", "link"), ("video:b", "视频/海 · #2", "link"), ("video:b", "视频/海 · #2", "unlink")
        ]);
        let image = link_targets(&data, &selected, "图像");
        assert_eq!(image.len(), 1);
        assert_eq!(image[0].field, "unlink");
        assert!(link_targets(&data, &json!({"i":true}), "video:a").is_empty());
    }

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
