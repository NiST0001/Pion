//! Director fields, cast and manual references share the inspector's autosave.
use super::*;

fn basic_shot(subject: &Value) -> Option<Vec<Value>> {
    if audio(subject) || subject["text"].is_string() { return None; }
    Some(vec![
        json!(["景别", "中景"]), json!(["机位", "平视"]), json!(["运镜", "缓慢向前推进"]),
        json!(["光影", "柔和侧光"]), json!(["色调", "自然暖色"]),
    ])
}

fn field_slots(fields: &Value) -> Vec<Value> {
    fields.as_object().into_iter().flatten().map(|(name, value)| json!([name, value])).collect()
}

pub(super) fn settings(layer: &Value) -> Value {
    json!({"fields":layer["fields"], "entities":layer["entities"], "entity":layer["entity"],
        "assetIds":layer["assetIds"], "animaticAssetIds":layer["animaticAssetIds"]})
}

impl CreationPanel {
    fn clear_direction_inputs(&mut self, owner: &str) {
        for i in 0..rows(&self.form[owner]["slots"]).len() {
            self.fields.remove(&format!("{owner}name-{i}"));
            self.bodies.remove(&format!("{owner}value-{i}"));
        }
    }

    pub(super) fn direction(&mut self, subject: &Value, materials: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let owner = self.prop_prefix(subject);
        let layer = if ai(subject) { &subject["director"] } else { subject };
        let original = settings(layer);
        if self.form[&owner]["source"] != original {
            self.clear_direction_inputs(&owner);
            let slots = field_slots(&original["fields"]);
            self.form[&owner] = json!({"source":original, "draft":original, "slots":slots});
        }
        let mut body = div().flex().flex_col().flex_none().gap_1().min_w_0();
        // A field name is user text, including slashes and names like "start". Never use it as a property path.
        for (i, slot) in rows(&self.form[&owner]["slots"]).to_vec().iter().enumerate() {
            if slot.is_null() { continue; }
            let key = owner.clone();
            body = body.child(style::actions().items_end()
                .child(self.field(&format!("{owner}name-{i}"), "字段名", label(&slot[0]), window, cx).flex_1())
                .child(self.property_action(format!("{owner}remove-{i}"), "移除字段", window, cx,
                    move |this, _| this.form[&key]["slots"][i] = Value::Null).px_2()))
                .child(self.body_field(&format!("{owner}value-{i}"), "内容 · 可引用 @变体", label(&slot[1]), window, cx));
        }
        let key = owner.clone();
        let mut bar = style::actions().gap_1().child(self.action(format!("{owner}add"), "＋ 字段", window, cx,
            move |this, _| list(&mut this.form[&key], "slots").push(json!(["", ""]))).px_2());
        let open = self.form[&owner]["open"] == true;
        let key = owner.clone();
        bar = bar.child(self.action(format!("{owner}looks"), if open { "收起实体" } else { "@ 实体 / 变体" }, window, cx,
            move |this, _| this.form[&key]["open"] = json!(!open)).selected(open).px_2());
        let single = subject["text"].is_string();
        body = body.child(bar).child(self.director_looks(&owner, single, open, window, cx));
        if materials || subject["mode"] == "animatic" { body = body.child(self.director_assets(&owner, subject, window, cx)); }
        let body = body.child(self.template_actions(&owner, subject, window, cx));
        if subject["text"].is_string() { return body; }
        let (key, title) = if ai(subject) { ("clip-direction", "片段") }
            else if subject["at"].is_number() { ("frame-direction", "关键帧") }
            else { ("shot-direction", "镜头") };
        self.section(key, &format!("{title}导演 · 模板与引用"), false, body, window, cx)
    }

    fn director_looks(&mut self, owner: &str, single: bool, open: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap_1().min_w_0();
        let query = if open {
            let (search, query) = self.directory_search(&format!("{owner}search"), "搜索名称、变体或音色", window, cx);
            body = body.child(search);
            query
        } else { String::new() };
        body.child(self.look_picker(Some(owner), single, open, &query, window, cx))
    }

    fn director_assets(&self, owner: &str, subject: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let assets = &self.data["project"]["assets"];
        let extra = subject["mode"] == "animatic";
        let field = if extra { "animaticAssetIds" } else { "assetIds" };
        let ids = rows(&self.form[owner]["draft"][field]);
        let mut choices = style::actions().gap_1();
        if extra { choices = choices.child(format!("另附原件 · {} 项", ids.len())); }
        for asset_id in ids {
            let name = if let Some(a) = find(assets, label(asset_id)) {
                choices = choices.child(self.linked(self.asset_source(div().id(format!("{owner}ref-{asset_id}")).underline()
                    .child(label(&a["name"]).to_owned()), a, cx), crate::creation::links::asset_link(a), cx));
                "移除"
            } else { "移除失效素材" };
            let key = owner.to_owned();
            let item = asset_id.clone();
            choices = choices.child(self.property_action(format!("{owner}remove-asset-{asset_id}"), name, window, cx,
                move |this, _| images::toggle(&mut this.form[&key]["draft"][field], &item)).px_2().text_size(type_px(15.)));
        }
        if let Some(asset) = find(assets, &self.video.asset) {
            if !ids.contains(&asset["id"]) && subject["assetId"] != asset["id"] {
                let key = owner.to_owned();
                let item = asset["id"].clone();
                let title = format!("＋ {} · {}", if extra { "另附原件" } else { "参考" }, label(&asset["name"]));
                choices = choices.child(self.property_action(format!("{owner}add-asset-{item}"), &title, window, cx,
                    move |this, _| images::toggle(&mut this.form[&key]["draft"][field], &item)).px_2().text_size(type_px(15.)));
            }
        } else if ai(subject) {
            choices = choices.child(creation_hint("先在素材栏选一项，再添加到片段、镜头或关键帧。", self.palette).text_size(type_px(14.)));
        }
        choices
    }

    fn direction_fields(&self, owner: &str, cx: &App) -> Result<serde_json::Map<String, Value>, String> {
        let state = &self.form[owner];
        let mut fields = serde_json::Map::new();
        for (i, slot) in rows(&state["slots"]).iter().enumerate() {
            if slot.is_null() { continue; }
            let name = self.value(&format!("{owner}name-{i}"), cx);
            let name = name.trim();
            let value = self.value(&format!("{owner}value-{i}"), cx);
            if name.is_empty() && value.is_empty() { continue; }
            if name.is_empty() { return Err("请填写自定义字段名".into()); }
            if fields.insert(name.to_owned(), json!(value)).is_some() { return Err(format!("字段重名：{name}")); }
        }
        Ok(fields)
    }

    fn template_actions(&mut self, owner: &str, subject: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let key = owner.to_owned();
        let open = self.form[owner]["templates"] == true;
        let mut body = div().flex().flex_col().gap_1().flex_none().child(style::actions().child(
            self.action(format!("{owner}templates"), "导演模板", window, cx,
                move |this, _| this.form[&key]["templates"] = json!(!open)).selected(open)));
        if !open { return body; }
        let basic = basic_shot(subject);
        let saved = self.sequence().map(|s| rows(&s["directorTemplates"])).unwrap_or_default();
        if let Some(slots) = &basic {
            let preview = slots.iter().map(|s| label(&s[1])).collect::<Vec<_>>().join(" · ");
            body = body.child(hint(&format!("基础镜头：{preview}"), self.palette));
        }
        if basic.is_some() || !saved.is_empty() {
            let mut choices = style::actions().gap_1();
            let preset = basic.map(|slots| ("基础镜头 · 内置", slots));
            let custom = saved.iter().map(|item| (label(&item["name"]), field_slots(&item["fields"])));
            for (i, (title, slots)) in preset.into_iter().chain(custom).enumerate() {
                let key = owner.to_owned();
                choices = choices.child(self.property_action(format!("{owner}template-{i}"), title, window, cx,
                    move |this, _| {
                        this.clear_direction_inputs(&key);
                        this.form[&key]["slots"] = Value::Array(slots.clone());
                    }));
            }
            body = body.child(choices).child(hint("点模板替换当前自定义字段，可逐项修改。", self.palette));
        }
        let key = owner.to_owned();
        body.child(style::actions().items_end()
            .child(self.field(&format!("{owner}templateName"), "保存当前自定义字段", "", window, cx).flex_1())
            .child(self.action(format!("{owner}templateSave"), "保存模板", window, cx, move |this, cx| {
                let name = this.value(&format!("{key}templateName"), cx);
                let name = name.trim();
                if name.is_empty() { this.error = Some("请填写模板名".into()); return; }
                let fields = match this.direction_fields(&key, cx) {
                    Ok(v) => v,
                    Err(error) => { this.error = Some(error); return; }
                };
                this.video_edit(cx, |seq| {
                    let templates = list(seq, "directorTemplates");
                    let next = json!({"name":name, "fields":fields});
                    if let Some(old) = templates.iter_mut().find(|item| item["name"] == name) { *old = next; }
                    else { templates.push(next); }
                    Ok(())
                });
            })))
    }

    pub(super) fn collect_direction(&self, owner: &str, subject: &mut Value, cx: &App) -> Result<(), String> {
        let state = &self.form[owner];
        if !state.is_object() { return Ok(()); }
        let layer = if ai(subject) { &mut subject["director"] } else { subject };
        // Scrubbing keeps editors mounted by ID. A later project revision may already have replaced their fields.
        if state["source"] != settings(layer) { return Ok(()); }
        for key in ["entity", "entities", "assetIds", "animaticAssetIds"] {
            let value = &state["draft"][key];
            if *value == layer[key] { continue; }
            if value.is_null() || value.as_array().is_some_and(Vec::is_empty) {
                if let Some(object) = layer.as_object_mut() { object.remove(key); }
            } else { layer[key] = value.clone(); }
        }
        let fields = self.direction_fields(owner, cx)?;
        if !fields.is_empty() || layer["fields"].is_object() { layer["fields"] = Value::Object(fields); }
        Ok(())
    }
}

#[test]
fn basic_shot_supplies_editable_fields_only_for_visual_layers() {
    for layer in [json!({"kind":"aiVideo"}), json!({"start":0,"prompt":"雨后"}), json!({"at":24})] {
        let slots = basic_shot(&layer).unwrap();
        assert_eq!(slots.len(), 5);
        assert!(slots.contains(&json!(["运镜","缓慢向前推进"])));
        assert!(slots.iter().all(|slot| !label(&slot[1]).is_empty()));
    }
    assert!(basic_shot(&json!({"kind":"aiAudio"})).is_none());
    assert!(basic_shot(&json!({"text":"台词"})).is_none());
}
