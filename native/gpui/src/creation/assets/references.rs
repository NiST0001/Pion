//! Group uses by the object the editor can open, keeping the individual locations visible.
use super::*;

struct Reference<'a> {
    page: CreationPage,
    object: &'a str,
    title: String,
    detail: String,
}

fn look_uses(entity: &Value, look: &Value, fields: &[Value], id: &Value) -> Vec<String> {
    let mut uses = Vec::new();
    let listed = rows(look.get("assetIds").unwrap_or(&entity["assetIds"])).contains(id);
    // A variant replacing the reference list also drops an omitted base cover outside that list.
    let cover = look.get("coverId").map_or_else(|| {
        entity["coverId"] == *id && (!look["assetIds"].is_array() || listed)
    }, |cover| cover == id);
    if cover { uses.push("封面".into()); }
    if listed { uses.push("参考素材".into()); }
    if mentions::referenced(label(look.get("description").unwrap_or(&entity["description"])), id) { uses.push("描述".into()); }
    for field in fields {
        let name = label(&field["name"]);
        if field["kind"] == "longText" && mentions::referenced(label(look["values"].get(name).unwrap_or(&entity["values"][name])), id) { uses.push(name.to_owned()); }
        if !matches!(label(&field["kind"]), "image" | "video" | "audio") { continue; }
        if look["values"].get(name).unwrap_or(&entity["values"][name]) == id { uses.push(name.to_owned()); }
    }
    uses
}

fn track_uses(track: &Value, id: &Value) -> Vec<String> {
    let mut uses = Vec::new();
    let inline = |item: &Value| mentions::referenced(label(&item["prompt"]), id) || mentions::referenced(label(&item["text"]), id)
        || item["fields"].as_object().is_some_and(|fields| fields.values().any(|v| mentions::referenced(label(v), id)));
    if inline(&track["director"]) || rows(&track["director"]["assetIds"]).contains(id) { uses.push("片段参考".into()); }
    if rows(&track["director"]["animaticAssetIds"]).contains(id) { uses.push("预演视频附加原件".into()); }
    for (owner, key, title) in [(track, "clips", "片段"), (track, "shots", "镜头"), (track, "frames", "关键帧"),
        (track, "cues", "音频提示"), (&track["headTrim"], "cues", "已裁音频提示"),
        (&track["headTrim"], "shots", "已裁镜头"), (&track["headTrim"], "frames", "已裁关键帧")] {
        for (i, item) in rows(&owner[key]).iter().enumerate() {
            if item["assetId"] == *id { uses.push(format!("{title} {}", i + 1)); }
            if item["grade"]["lutId"] == *id { uses.push(format!("{title} {} 调色表", i + 1)); }
            if inline(item) || rows(&item["assetIds"]).contains(id) { uses.push(format!("{title} {} 参考", i + 1)); }
        }
    }
    let active = track["selectedId"] == *id;
    if let Some(i) = rows(&track["versions"]).iter().position(|v| v == id) {
        uses.push(format!("生成版本 {}{}", i + 1, if active { "（当前）" } else { "" }));
    } else if active { uses.push("当前生成结果".into()); }
    uses
}

fn references<'a>(project: &'a Value, asset: &Value) -> Vec<Reference<'a>> {
    let id = &asset["id"];
    let mut result = Vec::new();
    let types: BTreeMap<_, _> = rows(&project["types"]).iter()
        .map(|t| (label(&t["id"]), rows(&t["fields"]))).collect();
    for entity in rows(&project["entities"]) {
        let fields = types.get(label(&entity["typeId"])).copied().unwrap_or_default();
        let mut places = look_uses(entity, entity, fields, id);
        for variant in rows(&entity["variants"]) {
            let uses = look_uses(entity, variant, fields, id);
            if !uses.is_empty() { places.push(format!("变体「{}」：{}", label(&variant["name"]), uses.join("、"))); }
        }
        if !places.is_empty() {
            result.push(Reference { page: CreationPage::Entities, object: label(&entity["id"]),
                title: format!("实体 · {}", label(&entity["name"])), detail: places.join("；") });
        }
    }
    for sequence in rows(&project["sequences"]) {
        let mut places = Vec::new();
        if sequence["coverId"] == *id { places.push("封面".to_owned()); }
        for track in rows(&sequence["tracks"]).iter().flat_map(|t| std::iter::once(t).chain(rows(&t["generations"]))) {
            let uses = track_uses(track, id);
            if !uses.is_empty() { places.push(format!("{}：{}", label(&track["name"]), uses.join("、"))); }
        }
        if !places.is_empty() {
            result.push(Reference { page: CreationPage::Video, object: label(&sequence["id"]),
                title: format!("视频 · {}", label(&sequence["name"])), detail: places.join("；") });
        }
    }
    for node in rows(&project["nodes"]).iter().filter(|n| n["assetId"] == *id || mentions::referenced(label(&n["prompt"]), id)) {
        result.push(Reference { page: CreationPage::Nodes, object: label(&node["id"]),
            title: format!("节点 · {}{}", images::media_title(label(&node["kind"])), if node["assetId"] == *id { "输出" } else { "引用" }), detail: label(&node["prompt"]).to_owned() });
    }
    for job in rows(&project["jobs"]) {
        let input = &job["input"];
        let source = rows(&input["assetIds"]).contains(id) || rows(&job["references"]).iter().any(|a| a["id"] == *id);
        let output = job["outputId"] == *id || rows(&job["outputIds"]).contains(id)
            || asset["jobId"].is_string() && asset["jobId"] == job["id"];
        let role = match (source, output) {
            (true, true) => "输入和结果", (true, false) => "输入", (false, true) => "结果", _ => continue,
        };
        let kind = match label(&input["kind"]) { "video" => "视频", "audio" => "音频", _ => "图像" };
        let (page, object) = input["sequenceId"].as_str()
            .filter(|&seq| rows(&project["sequences"]).iter().any(|s| s["id"] == seq))
            .map_or((CreationPage::Images, label(&job["id"])), |seq| (CreationPage::Video, seq));
        let (page, object) = job["nodeId"].as_str().filter(|&id| studio::find(&project["nodes"], id).is_some())
            .map_or((page, object), |id| (CreationPage::Nodes, id));
        result.push(Reference { page, object, title: format!("{kind}生成 · {role} · {}", label(&job["id"])),
            detail: label(&input["prompt"]).lines().next().unwrap_or_default().to_owned() });
    }
    result
}

impl CreationPanel {
    pub(in crate::creation) fn update_missing_media(&mut self) {
        let project = &self.data["project"];
        let missing = rows(&project["deletedAssets"]).iter().filter_map(|asset| {
            if studio::find(&project["assets"], studio::id(asset)).is_some() { return None; }
            let uses = references(project, asset);
            let first = uses.first()?;
            Some(format!("{}（{}）", file_name(asset), first.title))
        }).collect::<Vec<_>>();
        self.data["missingMedia"] = if missing.is_empty() { Value::Null }
            else { json!(format!("素材缺失：{}", missing.join("、"))) };
    }

    pub(super) fn asset_references(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let project = &self.data["project"];
        let Some(asset) = rows(&project["assets"]).iter().find(|a| a["id"] == id) else { return div(); };
        let mut card = style::settings_card(&format!("{} · 引用位置", file_name(asset)), "", self.palette, cx);
        let usages = references(project, asset);
        if usages.is_empty() { return card.child(style::settings_hint("当前工程暂无引用。", self.palette)); }
        for (i, usage) in usages.into_iter().enumerate() {
            let project_id = label(&project["id"]).to_owned();
            let object = usage.object.to_owned();
            let page = usage.page;
            card = card.child(self.action(format!("asset-use-{id}-{i}-{object}"), &usage.title, window, cx, move |this, cx| {
                this.open_project(&project_id, page, &object, cx);
            }).w_full().h_auto().py_2().flex_col().items_start().text_left().whitespace_normal()
                .accessibility_label(format!("{}，{}", usage.title, usage.detail))
                .child(style::settings_hint(&usage.detail, self.palette).w_full().text_size(px(16.))));
        }
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_real_media_slots_and_generation_snapshots_by_destination() {
        let project = json!({
            "types":[{"id":"type","fields":[{"kind":"image","name":"立绘"},{"kind":"text","name":"别名"}]}],
            "entities":[{"id":"hero","typeId":"type","coverId":"a","assetIds":["a"],"values":{"别名":"a"},
                "variants":[{"name":"夜","assetIds":[],"values":{"立绘":"a"}},{"name":"空","assetIds":[]},{"name":"春"}]}],
            "sequences":[{"id":"movie","coverId":"a","tracks":[{"name":"轨道","director":{"assetIds":["a"]},
                "clips":[{"assetId":"a"},{"assetId":"a"}],"frames":[{"assetId":"a","assetIds":["a"]}],
                "shots":[{"assetIds":["a"]}],"versions":["x","a"],"selectedId":"a"}]}],
            "jobs":[{"id":"old","references":[{"id":"a"}],"input":{"assetIds":["a"]}},
                {"id":"source"},{"id":"result","outputId":"a"},{"id":"other","input":{"prompt":"a"}}]
        });
        let uses = references(&project, &json!({"id":"a","jobId":"source"}));
        assert_eq!(uses.iter().map(|u| (u.page, u.object)).collect::<Vec<_>>(), [
            (CreationPage::Entities, "hero"), (CreationPage::Video, "movie"), (CreationPage::Images, "old"),
            (CreationPage::Images, "source"), (CreationPage::Images, "result")]);
        assert_eq!(uses[0].detail, "封面；参考素材；变体「夜」：立绘；变体「春」：封面、参考素材");
        for place in ["封面", "片段参考", "片段 2", "镜头 1 参考", "关键帧 1、关键帧 1 参考", "生成版本 2（当前）"] {
            assert!(uses[1].detail.contains(place));
        }
    }
}
