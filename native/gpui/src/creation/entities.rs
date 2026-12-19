use super::*;
use gpui_base::input::InputEvent;
use pion_native_dev::{draft_persistence::new_local_id, row_band::RowBand};

const FIELD_KINDS: [(&str, &str); 8] = [
    ("text", "文字"), ("longText", "长文本"), ("number", "数字"), ("choice", "枚举"),
    ("color", "颜色"), ("image", "图片"), ("video", "视频"), ("audio", "音频"),
];

fn kind_name(kind: &str) -> &str {
    FIELD_KINDS.iter().find(|(key, _)| *key == kind).map_or(kind, |(_, title)| *title)
}

fn entity_type<'a>(project: &'a Value, id: &Value) -> Option<&'a Value> {
    rows(&project["types"]).iter().find(|t| &t["id"] == id)
}

fn matches_look(look: &Value, query: &str) -> bool {
    ["name", "description", "voice"].iter().any(|key| label(&look[*key]).to_lowercase().contains(query))
        || look["values"].as_object().is_some_and(|values| values.values().any(|v| {
            if v.is_number() { v.to_string().contains(query) } else { label(v).to_lowercase().contains(query) }
        }))
}

fn effective_text<'a>(entity: &'a Value, variant: Option<&'a Value>, key: &str) -> &'a str {
    variant.and_then(|v| v[key].as_str()).unwrap_or_else(|| label(&entity[key]))
}

pub(super) fn featured_image<'a>(assets: &'a Value, base: &Value, look: &Value) -> Option<&'a Value> {
    let cover = look.get("coverId").unwrap_or(&base["coverId"]);
    let refs = rows(look.get("assetIds").unwrap_or(&base["assetIds"]));
    std::iter::once(cover).chain(refs).find_map(|id| {
        studio::find(assets, id.as_str()?).filter(|a| a["kind"] == "image")
    })
}

fn current_look(form: &mut Value) -> &mut Value {
    match form["variant"].as_u64() {
        Some(index) => &mut form["entity"]["variants"][index as usize],
        None => &mut form["entity"],
    }
}

fn remove_key(object: &mut Value, key: &str) {
    if let Some(map) = object.as_object_mut() { map.remove(key); }
}

// Variants inherit references and cover independently. Fork the list only on the first edit.
fn edit_reference(form: &mut Value, id: &Value, add: bool) {
    let variant = form["variant"].is_number();
    let inherited = current_look(form)["assetIds"].is_null().then(|| form["entity"]["assetIds"].clone());
    let base_cover = form["entity"]["coverId"] == *id;
    let look = current_look(form);
    if let Some(ids) = inherited { look["assetIds"] = ids; }
    let refs = look["assetIds"].as_array_mut().unwrap();
    if add {
        if !refs.contains(id) { refs.push(id.clone()); }
        return;
    }
    refs.retain(|v| v != id);
    if look["coverId"] == *id || (base_cover && look["coverId"].is_null()) {
        if variant { look["coverId"] = json!(""); } else { remove_key(look, "coverId"); }
    }
}

impl CreationPanel {
    pub(super) fn look_summary(&self, entity: &Value, variant: Option<&Value>, title: &str, cx: &Context<Self>) -> Div {
        let text = |key| effective_text(entity, variant, key);
        let mut info = div().flex_1().min_w(px(160.)).flex().flex_col().gap_1().child(title.to_owned());
        let description = text("description");
        info = info.child(format!("描述：{}", if description.is_empty() { "未设置" } else { description }));
        let assets = &self.data["project"]["assets"];
        let refs = variant.and_then(|v| v.get("assetIds")).unwrap_or(&entity["assetIds"]);
        for id in rows(refs) {
            if let Some(audio) = studio::find(assets, label(id)).filter(|a| a["kind"] == "audio") {
                info = info.child(format!("参考音频：{}", label(&audio["name"])));
            }
        }
        if !text("voice").is_empty() { info = info.child(format!("原配音设置：{}", text("voice"))); }
        let mut row = style::actions();
        let cover = text("coverId");
        let image = if cover.is_empty() { "未设置".to_owned() }
        else if let Some(asset) = rows(&self.data["project"]["assets"]).iter().find(|a| a["id"] == cover) {
            row = row.child(self.thumb(label(&asset["thumbnail"]), 108., 92.));
            format!("{} · {}", label(&asset["name"]), label(&asset["path"]))
        } else { format!("素材缺失 · {cover}") };
        let link = links::look_link(&self.data["project"], entity, variant);
        div().child(self.linked(row.id(format!("summary-{title}")).child(info.child(creation_hint(&format!("主参考图：{image}"), self.palette))), link, cx))
    }

    pub(super) fn entities_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.form["type"].is_object() { return self.entity_type_editor(window, cx); }
        if self.form["entity"].is_null() && !self.selected.is_empty()
            && let Some(entity) = rows(&self.data["project"]["entities"]).iter().find(|e| label(&e["id"]) == self.selected)
        {
            self.form["entity"] = entity.clone();
        }
        if self.form["entity"].is_object() { return self.entity_editor(window, cx); }

        let (query, keyword) = self.directory_search("entity-search", "搜索实体、变体或设定", window, cx);
        let project = &self.data["project"];
        let filter = &self.form["category"];
        let mut types = style::actions().child(self.action("entity-all", "全部", window, cx,
            |this, _| this.form["category"] = Value::Null).selected(filter.is_null()).when(filter.is_null(), |b| b.underline()));
        for ty in rows(&project["types"]) {
            let id = ty["id"].clone();
            let active = filter == &id;
            types = types.child(self.action(format!("entity-type-{id}"), label(&ty["name"]), window, cx,
                move |this, _| this.form["category"] = id.clone()).selected(active).when(active, |b| b.underline()));
        }
        let mut actions = style::actions();
        if !rows(&project["types"]).is_empty() {
            actions = actions.child(self.action("entity-new", "新建实体", window, cx, |this, _| {
                let type_id = this.form["category"].clone();
                this.browse_entity("");
                this.form["entity"] = json!({"typeId":type_id,"description":"","values":{},"assetIds":[],"variants":[]});
            }));
        }
        actions = actions.child(self.action("entity-type-new", "新建类型", window, cx, |this, _| {
            this.browse_entity("");
            this.form["type"] = json!({"fields":[]});
        }));
        if let Some(ty) = entity_type(project, filter) {
            let ty = ty.clone();
            actions = actions.child(self.action("entity-type-edit", "编辑类型", window, cx, move |this, _| {
                this.browse_entity("");
                this.form["type"] = ty.clone();
            }));
        }
        actions = actions.child(self.action("entity-assets", "管理素材", window, cx, |this, cx| this.show(CreationPage::Assets, cx)));
        let mut page = div().w_full().min_w_0().flex().flex_col().gap_3().child(actions).child(query);
        if !rows(&project["types"]).is_empty() {
            let name = entity_type(project, filter).map_or("全部", |t| label(&t["name"]));
            page = page.child(self.section("entity-filter", &format!("实体类型 · {name}"), true, types, window, cx));
        }
        let mut matches = Vec::new();
        for (i, entity) in rows(&project["entities"]).iter().enumerate() {
            if !filter.is_null() && entity["typeId"] != *filter { continue; }
            if keyword.is_empty() || matches_look(entity, &keyword)
                || entity_type(project, &entity["typeId"]).is_some_and(|t| label(&t["name"]).to_lowercase().contains(&keyword))
                || rows(&entity["variants"]).iter().any(|v| matches_look(v, &keyword)) { matches.push(i); }
        }
        if matches.is_empty() {
            let empty = if keyword.is_empty() { "此分类暂无实体。" } else { "没有匹配的实体。" };
            return page.child(creation_hint(empty, self.palette));
        }
        page.child(self.entity_grid(matches, None, cx))
    }

    fn browse_entity(&mut self, id: &str) {
        let query = self.fields.remove("entity-search");
        let category = self.form["category"].take();
        self.select(id);
        if let Some(query) = query { self.fields.insert("entity-search".into(), query); }
        self.form["category"] = category;
        self.error = None;
        self.scroll.set_offset(Default::default());
    }

    // The library and the media chooser share the parent viewport and visible card layout.
    fn entity_grid(&self, indices: Vec<usize>, property: Option<String>, cx: &Context<Self>) -> Div {
        let owner = cx.weak_entity();
        let p = self.palette;
        div().w_full().flex().flex_col().child(RowBand::squares(indices.len(), 170., 12., move |visible, grid, window, cx| {
            owner.update(cx, |view, cx| {
                let project = &view.data["project"];
                let enabled = view.ready();
                visible.map(|i| {
                    let (item, path, detail) = if property.is_some() {
                        let asset = &project["assets"][indices[i]];
                        let detail = format!("{} · {}", kind_name(label(&asset["kind"])), label(&asset["path"]));
                        (asset, label(&asset["thumbnail"]), detail)
                    } else {
                        let entity = &project["entities"][indices[i]];
                        let count = rows(&entity["variants"]).len();
                        let ty = entity_type(project, &entity["typeId"]).map_or("", |t| label(&t["name"]));
                        let mut detail = if count == 0 { ty.to_owned() } else { format!("{ty} · {count} 个变体") };
                        let links = rows(&entity["links"]).len();
                        if links > 0 { detail.push_str(&format!(" · ↗ {links} 个目录")); }
                        let path = featured_image(&project["assets"], entity, entity)
                            .map_or("", |a| label(&a["thumbnail"]));
                        (entity, path, detail)
                    };
                    let id = item["id"].clone();
                    let name = label(&item["name"]);
                    let title = format!("#{} · {name}", indices[i] + 1);
                    let field = property.clone();
                    let key = ElementId::from(format!("entity-tile-{field:?}-{id}"));
                    let w = (grid.bounds(i).size.width.as_f32() - 20.).max(1.);
                    let h = (w - 56.).max(1.);
                    let audio = field.is_some() && item["kind"] == "audio";
                    let cover = if audio {
                        let peaks = rows(&item["waveform"]);
                        div().w(px(w)).h(px(h)).flex().flex_col().items_center().justify_center().pb_8()
                            .when(peaks.is_empty(), |d| d.child("♫"))
                            .when(!peaks.is_empty(), |d| d.child(assets::waveform(peaks, p.selection_ink(), (h - 36.).max(1.))))
                    } else if path.is_empty() {
                        div().w(px(w)).h(px(h)).flex().items_center().justify_center().text_size(px(32.))
                            .text_color(rgb(p.selection_ink())).child(name.chars().take(1).collect::<String>())
                    } else { view.thumb(path, w, h) };
                    let card = style::selection_card(Button::new(key.clone()).disabled(!enabled).accessibility_label(format!("{title}，{detail}，{id}"))
                        .when(enabled, |b| b.cursor_pointer()).focus_visible(|s| s.underline()), false, p)
                        .p(px(10.)).text_left().child(cover)
                        .child(div().w_full().truncate().text_size(type_px(18.)).text_color(rgb(p.colors().text)).child(title))
                        .child(div().w_full().truncate().text_size(type_px(15.)).text_color(rgb(p.colors().muted)).child(detail));
                    let card = if field.is_some() { view.asset_source(card, item, cx) } else { card };
                    let card = style::selection_feedback(card, key, view.wire.scope().epoch, enabled, 15., p, window, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.ready() { return; }
                            match field.as_deref() {
                                None => this.browse_entity(label(&id)),
                                Some("") => edit_reference(&mut this.form, &id, true),
                                Some(name) => {
                                    current_look(&mut this.form)["values"][name] = id.clone();
                                    this.form["media"] = Value::Null;
                                }
                            }
                            cx.stop_propagation();
                            cx.notify();
                        })).with_images();
                    if !audio { return card.into_any_element(); }
                    div().relative().size_full().child(card)
                        .child(div().absolute().bottom(px(66.)).right_3().occlude()
                            .child(view.audition_button(item, "candidate", window, cx))).into_any_element()
                }).collect()
            }).unwrap_or_default()
        }))
    }

    fn entity_live_input(&mut self, key: &str, title: &str, initial: &str, multiline: bool,
        window: &mut Window, cx: &mut Context<Self>) -> Div {
        let fresh = !self.fields.contains_key(key);
        let input = if multiline { self.body_field(key, title, initial, window, cx) }
            else { self.field(key, title, initial, window, cx) };
        if fresh && let Some(input) = self.fields.get(key) {
            cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }).detach();
        }
        input
    }

    fn entity_back(&self, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        self.action("entity-back", "返回列表", window, cx, |this, _| this.browse_entity(""))
    }

    fn entity_type_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let ty = self.form["type"].clone();
        let mut page = style::settings_surface(self.palette, cx).child(style::actions().child(self.entity_back(window, cx)))
            .child(self.field("entity-type-name", "类型名称", label(&ty["name"]), window, cx));
        // Keep each input at its original slot until save, including after another field is removed.
        for (index, field) in rows(&ty["fields"]).iter().enumerate().filter(|(_, f)| !f.is_null()) {
            let kind = label(&field["kind"]);
            page = page.child(style::actions().child(self.field(&format!("field-{index}"),
                &format!("{}字段名", kind_name(kind)), label(&field["name"]), window, cx).flex_1())
                .child(self.action(("remove-field", index), "移除字段", window, cx, move |this, _| {
                    this.form["type"]["fields"][index] = Value::Null;
                })));
            if kind == "choice" {
                let options = rows(&field["options"]).iter().map(label).collect::<Vec<_>>().join("\n");
                page = page.child(self.body_field(&format!("options-{index}"), "枚举选项（每行一项）", &options, window, cx));
            }
        }
        let mut add = style::actions().child("添加字段");
        for (kind, title) in FIELD_KINDS {
            add = add.child(self.action(format!("add-field-{kind}"), title, window, cx, move |this, _| {
                this.form["type"]["fields"].as_array_mut().unwrap().push(json!({"kind":kind}));
            }));
        }
        page.child(add).child(style::actions().child(self.action("entity-type-save", "保存类型", window, cx, |this, cx| {
            let mut ty = this.form["type"].clone();
            ty["name"] = json!(this.value("entity-type-name", cx).trim());
            let fields = ty["fields"].as_array_mut().unwrap();
            for (i, field) in fields.iter_mut().enumerate().filter(|(_, f)| !f.is_null()) {
                field["name"] = json!(this.value(&format!("field-{i}"), cx).trim());
                if field["kind"] == "choice" {
                    let input = this.value(&format!("options-{i}"), cx);
                    field["options"] = json!(input.lines().map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>());
                }
            }
            fields.retain(|f| !f.is_null());
            this.send("types.save", json!({"type":ty}), cx);
        })))
    }

    fn entity_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let entity = self.form["entity"].clone();
        let p = self.palette;
        let page = div().w_full().max_w(px(1100.)).min_w_0().self_center().flex().flex_col().gap_4();
        let back = self.entity_back(window, cx);
        let Some(ty) = entity_type(&self.data["project"], &entity["typeId"]) else {
            let mut choices = style::actions().gap_3();
            for item in rows(&self.data["project"]["types"]) {
                let id = item["id"].clone();
                let name = label(&item["name"]);
                let fields = rows(&item["fields"]);
                let sample = fields.iter().take(3).map(|f| label(&f["name"])).collect::<Vec<_>>().join(" · ");
                let key = ElementId::from(format!("entity-choose-{id}"));
                let card = style::selection_card(Button::new(key.clone()).disabled(!self.ready())
                    .accessibility_label(format!("{name}，{sample}")).cursor_pointer().focus_visible(|s| s.underline()), false, p)
                    .min_w_0().max_w_full().flex_basis(px(230.)).flex_grow(1.).h(px(116.)).p_4().gap_3().text_left()
                    .child(div().w_full().flex().items_center().justify_between()
                        .child(studio::heading(name).text_size(type_px(22.)).truncate())
                        .child(div().text_color(rgb(p.selection_ink())).child("›")))
                    .child(studio::caption(&sample, p).w_full().truncate());
                choices = choices.child(style::selection_feedback(card, key, self.wire.scope().epoch, self.ready(), 16., p, window, cx)
                    .on_click(cx.listener(move |this, event, _, cx| {
                        if this.ready() && crate::controls::primary_activation(event) {
                            this.form["entity"]["typeId"] = id.clone();
                            cx.notify();
                        }
                    })));
            }
            return page.child(style::settings_header("选择实体类型", "", p).child(back)).child(choices);
        };
        let fields = rows(&ty["fields"]).to_vec();
        let title = format!("{}{}", if entity["id"].is_string() { "编辑" } else { "新建" }, label(&ty["name"]));
        let save = self.action("entity-save", "保存实体", window, cx, |this, cx| {
            match this.entity_payload(cx) {
                Ok(entity) => this.send("entities.save", json!({"entity":entity}), cx),
                Err(error) => this.error = Some(error),
            }
        });
        let header = style::settings_header(&title, "", p)
            .child(style::actions().child(back).child(studio::primary(save, p)));
        let variant = self.form["variant"].as_u64().map(|v| v as usize);
        let base = self.action("entity-base", "基础设定", window, cx, |this, _| this.switch_look(Value::Null));
        let mut tabs = style::actions().child(studio::active(base, variant.is_none(), p, window, cx));
        for (i, v) in rows(&entity["variants"]).iter().enumerate() {
            let id = label(&v["id"]);
            let key = format!("{id}:name");
            let name = self.fields.get(&key).map(|_| self.value(&key, cx)).unwrap_or_else(|| label(&v["name"]).to_owned());
            let title = if name.is_empty() { format!("变体 {}", i + 1) } else { format!("{} · {name}", i + 1) };
            let tab = self.action(format!("variant-{id}"), &title, window, cx,
                move |this, _| this.switch_look(json!(i))).max_w(px(220.)).truncate();
            tabs = tabs.child(studio::active(tab, variant == Some(i), p, window, cx));
        }
        tabs = tabs.child(self.action("variant-new", "＋ 添加变体", window, cx, |this, _| {
            let Some(id) = new_local_id() else { this.error = Some("生成变体编号失败".into()); return; };
            let variants = this.form["entity"]["variants"].as_array_mut().unwrap();
            let i = variants.len();
            variants.push(json!({"id":id,"name":""}));
            this.switch_look(json!(i));
        }));
        if let Some(i) = variant {
            tabs = tabs.child(self.action("variant-remove", "移除当前变体", window, cx, move |this, _| {
                this.form["entity"]["variants"].as_array_mut().unwrap().remove(i);
                this.switch_look(Value::Null);
            }));
        }
        let look = variant.map_or(&entity, |i| &entity["variants"][i]);
        let key = label(&look["id"]);
        let name_title = if variant.is_some() { "变体名称" } else { "实体名称" };
        let preview = match featured_image(&self.data["project"]["assets"], &entity, look) {
            Some(asset) => {
                let role = if look.get("coverId").unwrap_or(&entity["coverId"]) == &asset["id"] {
                    "主参考图"
                } else { "参考图预览" };
                div().child(self.linked(self.asset_source(self.image_preview(asset, self.original_path(asset).as_deref(), role, Some(292.)).id("entity-cover-preview"), asset, cx), links::asset_link(asset), cx))
            }
            None => div().w_full().h(px(232.)).flex().flex_col().items_center().justify_center().gap_3()
                .child(studio::pixel_mark(false, p, 4))
                .child(studio::heading("主参考图"))
                .child(studio::caption("拖入图片，或在下方添加参考素材", p)),
        };
        let preview = self.asset_receiver(preview, cx, |this, ids, _, _, cx| {
            for id in ids {
                if studio::find(&this.data["project"]["assets"], id).is_some_and(|a| a["kind"] == "image") {
                    edit_reference(&mut this.form, &json!(id), true);
                }
            }
            cx.notify();
        });
        let details = style::settings_surface(p, cx).gap_4().flex_basis(px(350.)).flex_grow(3.)
            .child(self.entity_live_input(&format!("{key}:name"), name_title, label(&look["name"]), false, window, cx))
            .child(self.entity_live_input(&format!("{key}:description"), "描述", label(&look["description"]), true, window, cx))
            .when(variant.is_some(), |d| d.child(creation_hint("留空的变体字段沿用基础设定。", self.palette)));
        let summary = div().w_full().flex().flex_wrap().gap_4()
            .child(style::settings_surface(p, cx).p_3().justify_center().flex_basis(px(320.)).flex_grow(2.).child(preview))
            .child(details);
        let links = rows(&entity["links"]);
        let mut destinations = style::actions();
        for (id, name) in assets::folder_titles(&self.data) {
            if id.starts_with("folder:") || id.starts_with("output:") { continue; }
            let target = json!(id);
            let active = links.contains(&target);
            let title = if active { format!("✓ {name}") } else { name };
            let button = self.action(format!("entity-link-{id}"), &title, window, cx, move |this, _| {
                images::toggle(&mut this.form["entity"]["links"], &target);
            }).max_w_full().truncate();
            destinations = destinations.child(studio::active(button, active, p, window, cx));
        }
        let link_title = format!("链接到目录 · {}", links.len());
        let mut page = page.child(header)
            .child(self.section("entity-links", &link_title, true, destinations, window, cx))
            .child(tabs).child(summary)
            .child(style::settings_surface(p, cx).child(self.entity_media(look, "", "", window, cx)));
        if !fields.is_empty() {
            let mut traits = div().w_full().flex().flex_wrap().gap_4();
            for field in &fields {
                let wide = matches!(label(&field["kind"]), "longText" | "image" | "audio" | "video");
                traits = traits.child(self.entity_property(look, field, window, cx).min_w_0()
                    .when(wide, |d| d.w_full())
                    .when(!wide, |d| d.flex_basis(px(270.)).flex_grow(1.)));
            }
            let title = format!("自定义属性 · {}", fields.len());
            page = page.child(style::settings_surface(p, cx)
                .child(self.section("entity-fields", &title, true, traits, window, cx)));
        }
        if let Some(id) = entity["id"].as_str() {
            let manage = div().flex().flex_col().gap_2().child(self.transfer_row(json!({"entityIds":[id]}), window, cx))
                .child(style::actions().child(self.action("entity-remove", "删除实体", window, cx, |this, cx| {
                    this.send("entities.remove", json!({"id":this.selected}), cx);
                })));
            page = page.child(self.section("entity-manage", "发送与删除", false, manage, window, cx));
        }
        page
    }

    pub(super) fn accept_entity_import(&mut self, project: &Value) {
        // A single-file import appends its original to the project asset list.
        let target = self.form["entityImport"].take();
        if self.form["entity"].is_object() && let Some(name) = target["name"].as_str()
            && let Some(asset) = rows(&project["assets"]).last()
        {
            if name.is_empty() { edit_reference(&mut self.form, &asset["id"], true); }
            else { current_look(&mut self.form)["values"][name] = asset["id"].clone(); }
            self.form["media"] = Value::Null;
        }
    }

    fn switch_look(&mut self, variant: Value) {
        self.audition.stop();
        self.form["variant"] = variant;
        self.form["media"] = Value::Null;
    }

    fn entity_property(&mut self, look: &Value, field: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let name = label(&field["name"]);
        let kind = label(&field["kind"]);
        let value = &look["values"][name];
        let key = format!("{}:value:{name}", label(&look["id"]));
        match kind {
            "choice" => {
                let mut choices = style::actions().child(name.to_owned());
                for (i, option) in rows(&field["options"]).iter().enumerate() {
                    let selected = value == option;
                    let (name, choice) = (name.to_owned(), option.clone());
                    choices = choices.child(self.action(format!("{key}-{i}"), label(option), window, cx, move |this, _| {
                        let values = &mut current_look(&mut this.form)["values"];
                        if values[&name] == choice { remove_key(values, &name); } else { values[&name] = choice.clone(); }
                    }).selected(selected).when(selected, |b| b.underline()));
                }
                choices
            }
            "image" | "video" | "audio" => self.entity_media(look, name, kind, window, cx),
            "longText" => self.body_field(&key, name, label(value), window, cx),
            "number" => {
                let initial = if value.is_number() { value.to_string() } else { label(value).to_owned() };
                self.field(&key, &format!("{name} · 数字"), &initial, window, cx)
            }
            "color" => {
                let input = self.entity_live_input(&key, &format!("{name} · #RRGGBB"), label(value), false, window, cx);
                let color = self.value(&key, cx);
                let swatch = color.trim().strip_prefix('#').filter(|s| s.len() == 6).and_then(|s| u32::from_str_radix(s, 16).ok());
                style::actions().child(input.flex_1()).when_some(swatch, |row, c| row.child(div().size(px(32.)).rounded(px(6.)).bg(rgb(c))))
            }
            _ => self.field(&key, name, label(value), window, cx),
        }
    }

    // A media property picks one asset of its declared kind. Reference media are ordered and multi-select.
    fn entity_media(&mut self, look: &Value, name: &str, kind: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let multi = kind.is_empty();
        let open = self.form["media"] == name;
        let count = rows(look.get("assetIds").unwrap_or(&self.form["entity"]["assetIds"])).len();
        let title = if multi { format!("参考素材 · {count}") } else { format!("{name} · {}", kind_name(kind)) };
        let target = name.to_owned();
        let library = self.action(format!("media-select-{name}"), if open { "收起素材库" } else { "从素材库选择" },
            window, cx, move |this, _| {
                this.audition.stop();
                this.form["media"] = if open { Value::Null } else { json!(target) };
                this.fields.remove("entity-media-search");
            }).h(px(34.)).px(px(11.)).text_size(type_px(16.));
        let sources = style::actions()
            .child(studio::active(library, open, self.palette, window, cx))
            .child(self.path_button(Choose::EntityMedia(name.into(), kind.into()), window, cx));
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_3()
            .child(style::actions().justify_between().child(studio::heading(&title)).child(sources));
        if multi && self.form["variant"].is_number() && (look.get("assetIds").is_some() || look.get("coverId").is_some()) {
            body = body.child(style::actions().child(self.action("entity-inherit-media", "恢复基础参考素材", window, cx, |this, _| {
                let look = current_look(&mut this.form);
                remove_key(look, "assetIds");
                remove_key(look, "coverId");
            })));
        }
        let query = if open {
            let (search, query) = self.directory_search("entity-media-search", "搜索素材", window, cx);
            body = body.child(search);
            query
        } else { String::new() };
        let base = &self.form["entity"];
        let refs = rows(look.get("assetIds").unwrap_or(&base["assetIds"]));
        let cover = look.get("coverId").unwrap_or(&base["coverId"]);
        let mut choices = Vec::new();
        for (i, asset) in rows(&self.data["project"]["assets"]).iter().enumerate() {
            if !multi && asset["kind"] != kind { continue; }
            let id = &asset["id"];
            let selected = if multi { refs.contains(id) || cover == id } else { &look["values"][name] == id };
            let asset_name = assets::file_name(asset);
            if !selected {
                if open && asset_name.to_lowercase().contains(&query) { choices.push(i); }
                continue;
            }
            let peaks = rows(&asset["waveform"]);
            let thumb = if asset["kind"] == "audio" {
                div().w(px(76.)).h(px(40.)).flex_none().flex().items_center().justify_center()
                    .when(peaks.is_empty(), |d| d.child("♫"))
                    .when(!peaks.is_empty(), |d| d.child(assets::waveform(peaks, self.palette.selection_ink(), 32.)))
            } else { self.thumb(label(&asset["thumbnail"]), 76., 60.) };
            let thumb = thumb.id(format!("entity-ref-{name}-{id}"));
            let meta = format!("{} · #{}", kind_name(label(&asset["kind"])), i + 1);
            let mut row = style::actions().w_full().gap_3().child(self.linked(self.asset_source(thumb, asset, cx), links::asset_link(asset), cx))
                .child(div().min_w_0().flex_basis(px(160.)).flex_grow(1.).flex().flex_col().gap_1()
                    .child(self.linked(div().id(format!("entity-name-{name}-{id}")).truncate().underline().child(asset_name.to_owned()), links::asset_link(asset), cx))
                    .child(studio::caption(&meta, self.palette)));
            if asset["kind"] == "audio" {
                row = row.child(self.audition_button(asset, name, window, cx));
            }
            if multi && asset["kind"] == "image" {
                let primary = cover == id;
                let image = id.clone();
                let set_cover = self.action(format!("cover-{id}"), if primary { "✓ 主参考图" } else { "设为主参考图" }, window, cx,
                    move |this, _| {
                        let variant = this.form["variant"].is_number();
                        let look = current_look(&mut this.form);
                        if !primary { look["coverId"] = image.clone(); }
                        else if variant { look["coverId"] = json!(""); }
                        else { remove_key(look, "coverId"); }
                    });
                row = row.child(studio::active(set_cover, primary, self.palette, window, cx));
            }
            let (property, id) = (name.to_owned(), id.clone());
            body = body.child(row.child(self.action(format!("media-{name}-{id}"), "移除", window, cx, move |this, _| {
                if id.as_str() == this.audition.id.as_deref() { this.audition.stop(); }
                if multi { edit_reference(&mut this.form, &id, false); }
                else { remove_key(&mut current_look(&mut this.form)["values"], &property); }
            })));
        }
        let field = name.to_owned();
        let media_kind = kind.to_owned();
        let body = self.asset_receiver(body, cx, move |this, ids, _, _, cx| {
            if multi {
                for key in ids { edit_reference(&mut this.form, &json!(key), true); }
            } else if let [key] = ids && studio::find(&this.data["project"]["assets"], key).is_some_and(|a| a["kind"] == media_kind) {
                current_look(&mut this.form)["values"][&field] = json!(key);
            }
            cx.notify();
        });
        if !open { return body; }
        if choices.is_empty() { return body.child(creation_hint("暂无其他匹配素材。", self.palette)); }
        body.child(self.entity_grid(choices, Some(name.to_owned()), cx))
    }

    fn read_look_text(&self, look: &mut Value, base: bool, cx: &App) -> Option<String> {
        let id = label(&look["id"]).to_owned();
        self.fields.get(&format!("{id}:name"))?;
        look["name"] = json!(self.value(&format!("{id}:name"), cx).trim());
        let input = self.value(&format!("{id}:description"), cx);
        if input != label(&look["description"]) {
            if base || !input.is_empty() { look["description"] = json!(input); }
            else { remove_key(look, "description"); }
        }
        Some(id)
    }

    fn entity_payload(&self, cx: &App) -> Result<Value, String> {
        let mut entity = self.form["entity"].clone();
        let fields = entity_type(&self.data["project"], &entity["typeId"]).map_or(&[][..], |ty| rows(&ty["fields"]));
        // Switches keep native editors alive by look ID; untouched partial variants stay sparse.
        let read = |look: &mut Value, base: bool| -> Result<(), String> {
            let Some(id) = self.read_look_text(look, base, cx) else { return Ok(()); };
            for field in fields {
                let name = label(&field["name"]);
                let kind = label(&field["kind"]);
                if matches!(kind, "choice" | "image" | "video" | "audio") { continue; }
                let input = self.value(&format!("{id}:value:{name}"), cx);
                if look["values"][name] == input { continue; }
                if input.trim().is_empty() { remove_key(&mut look["values"], name); }
                else if kind == "number" {
                    let number = input.trim().parse::<f64>().ok().and_then(serde_json::Number::from_f64)
                        .ok_or_else(|| format!("「{}」的「{name}」请填写数字", label(&look["name"])))?;
                    look["values"][name] = Value::Number(number);
                } else { look["values"][name] = json!(input); }
            }
            if !base && look["values"].as_object().is_none_or(|map| map.is_empty()) { remove_key(look, "values"); }
            Ok(())
        };
        read(&mut entity, true)?;
        for variant in entity["variants"].as_array_mut().unwrap() { read(variant, false)?; }
        Ok(entity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_prefers_the_cover_then_the_first_image_in_reference_order() {
        let assets = json!([{"id":"a","kind":"image"},{"id":"b","kind":"image"},{"id":"c","kind":"audio"}]);
        let base = json!({"coverId":"a","assetIds":["c","b","a"]});
        assert_eq!(featured_image(&assets, &base, &json!({})).unwrap()["id"], "a");
        assert_eq!(featured_image(&assets, &base, &json!({"coverId":""})).unwrap()["id"], "b");
    }

    #[test]
    fn audio_import_attaches_to_the_edited_variant_and_preserves_legacy_voice() {
        let mut panel = CreationPanel::new(Default::default());
        panel.form = json!({"variant":0, "entityImport":{"name":"","kind":"audio"}, "entity":{
            "assetIds":["portrait"], "voice":"legacy", "variants":[{"id":"night"}]
        }});
        panel.accept_entity_import(&json!({"assets":[{"id":"portrait"},{"id":"sample","kind":"audio"}]}));
        let entity = &panel.form["entity"];
        assert_eq!(entity["variants"][0]["assetIds"], json!(["portrait","sample"]));
        assert_eq!(entity["assetIds"], json!(["portrait"]));
        assert_eq!(entity["voice"], "legacy");
    }

    #[test]
    fn file_choice_fills_only_its_media_property() {
        let mut panel = CreationPanel::new(Default::default());
        panel.form = json!({"variant":0, "entityImport":{"name":"运镜参考","kind":"video"},
            "entity":{"assetIds":["portrait"],"variants":[{"id":"night"}]}});
        panel.accept_entity_import(&json!({"assets":[{"id":"take","kind":"video"}]}));
        assert_eq!(panel.form["entity"]["variants"][0]["values"]["运镜参考"], "take");
        assert_eq!(panel.form["entity"]["assetIds"], json!(["portrait"]));
        assert!(panel.form["entityImport"].is_null());
    }

    #[test]
    fn variant_summary_inherits_each_setting_and_respects_a_cleared_cover() {
        let base = json!({"description":"基础", "voice":"A", "coverId":"portrait"});
        let variant = json!({"description":"夜景", "coverId":""});
        assert_eq!(effective_text(&base, Some(&variant), "description"), "夜景");
        assert_eq!(effective_text(&base, Some(&variant), "voice"), "A");
        assert_eq!(effective_text(&base, Some(&variant), "coverId"), "");
    }

    #[test]
    fn variant_reference_edits_keep_the_base_and_other_variants_intact() {
        let mut form = json!({"variant":0, "entity":{
            "assetIds":["portrait","voice"], "coverId":"portrait", "variants":[{"id":"night"},{"id":"summer"}]
        }});
        edit_reference(&mut form, &json!("coat"), true);
        edit_reference(&mut form, &json!("portrait"), false);
        assert_eq!(form["entity"]["variants"][0], json!({"id":"night","assetIds":["voice","coat"],"coverId":""}));
        assert_eq!(form["entity"]["variants"][1], json!({"id":"summer"}));
        assert_eq!(form["entity"]["assetIds"], json!(["portrait","voice"]));
        assert_eq!(form["entity"]["coverId"], "portrait");
    }
}
