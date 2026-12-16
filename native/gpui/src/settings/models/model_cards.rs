//! Model and provider directories share measured square cards and feedback.
use super::*;
use crate::row_band::RowBand;
use gpui::{Div, ElementId, FontWeight};

pub(super) struct ModelCard {
    search: String,
    key: ElementId,
    name: String,
    identity: String,
    details: Vec<String>,
    selected: bool,
    args: Option<Value>,
}

fn model_cards(snapshot: &Snapshot) -> Rc<[ModelCard]> {
    let search = |provider: &str, id: &str, api: &str, name: &str|
        format!("{name} {provider}/{id} {api}").to_lowercase();
    let hidden: HashSet<_> = snapshot.providers.iter().filter(|p| !p.visible).map(|p| &p.id).collect();
    let runtime_by_key: std::collections::HashMap<_, _> = snapshot.models.iter().filter(|m| m.visible)
        .map(|m| ((&m.provider, &m.id, &m.transport), m)).collect();
    let catalog_keys: HashSet<_> = snapshot.catalog.iter().flat_map(|c| &c.models)
        .map(|m| (&m.provider, &m.id, &m.api)).collect();
    let selected = |provider: &str, id: &str, api: &str| snapshot.selected.as_ref()
        .is_some_and(|m| m.provider == provider && m.id == id && m.transport == api);
    let args = |model: &Model| json!({"backendId":snapshot.backend_id,
        "provider":model.provider,"id":model.id,"transport":model.transport});
    let catalog = snapshot.catalog.iter().flat_map(|catalog| catalog.models.iter().enumerate())
        .filter(|(_, model)| !hidden.contains(&model.provider))
        .map(|(index, model)| {
            let runtime = runtime_by_key.get(&(&model.provider, &model.id, &model.api)).copied();
            ModelCard {
                search: search(&model.provider, &model.id, &model.api, &model.name),
                key: ElementId::from(("p4-model-card", index)),
                name: model.name.clone(),
                identity: format!("{}/{} · {}", model.provider, model.id, model.api),
                details: vec![
                    format!("上下文 {} · 输出 {}{}", model.context_window, model.max_tokens,
                        if model.reasoning { " · 推理" } else { "" }),
                    format!("输入 ${}/M · 输出 ${}/M", model.cost.input, model.cost.output),
                    format!("缓存读 ${}/M · 写 ${}/M", model.cost.cache_read, model.cost.cache_write),
                ],
                selected: selected(&model.provider, &model.id, &model.api),
                args: runtime.map(&args),
            }
        });
    let runtime = snapshot.models.iter().enumerate().filter(|(_, model)| model.visible
        && !hidden.contains(&model.provider)
        && !catalog_keys.contains(&(&model.provider, &model.id, &model.transport)))
        .map(|(index, model)| ModelCard {
            search: search(&model.provider, &model.id, &model.transport, model.name.as_deref().unwrap_or(&model.id)),
            key: ElementId::from(("p4-runtime-card", index)),
            name: model.name.as_deref().unwrap_or(&model.id).to_owned(),
            identity: format!("{}/{} · {}", model.provider, model.id, model.transport),
            details: if model.reasoning { vec!["支持推理".into()] } else { Vec::new() },
            selected: selected(&model.provider, &model.id, &model.transport),
            args: Some(args(model)),
        });
    catalog.chain(runtime).collect()
}

impl ModelsPanel {
    pub(super) fn model_cards(&self, snapshot: &Snapshot, query: &str, editable: bool,
        cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let c = p.colors();
        let generation = Rc::as_ptr(&self.stamp) as usize as u64;
        let rows = snapshot.model_cards.get_or_init(|| model_cards(snapshot)).clone();
        let indices: Vec<_> = rows.iter().enumerate()
            .filter_map(|(i, row)| row.search.contains(query).then_some(i)).collect();
        let mut body = div().w_full().flex_none().flex().flex_col().gap_3()
            .child(div().text_size(px(18.)).child(format!("模型 · {} 项", indices.len())));
        if snapshot.catalog.is_none() {
            body = body.child(panel_style::settings_hint("本地模型目录读取失败，请刷新重试。", p));
        }
        let owner = cx.weak_entity();
        let enabled = editable && snapshot.availability == "available" && snapshot.backend_id.is_some();
        // The same visible-row band, selection semantics and glass feedback as providers.
        body.child(RowBand::squares(indices.len(), 208., 12., move |visible, _, window, cx| {
            owner.update(cx, |view, cx| {
                indices[visible].iter().map(|&index| {
                    let row = &rows[index];
                    let selected = view.state.pending_args("setModel").map_or(row.selected, |args| row.args.as_ref() == Some(args));
                    let gain = panel_style::selection_gain(row.key.clone(), selected, p, window, cx);
                    let status = if selected && !row.selected { "已选模型" } else if row.selected { "当前模型" }
                        else if row.args.is_some() { "选择模型" } else { "目录模型" };
                    let label = format!("{}，{}，{}，{status}", row.name, row.identity, row.details.join("，"));
                    let ink = rgb(p.selection_ink()).opacity(gain);
                    let enabled = enabled && row.args.is_some() && !row.selected;
                    let button = panel_style::selection_card(view.selection_button(row.key.clone(), label,
                        "setModel", row.args.clone().unwrap_or(Value::Null), enabled, cx), selected, p)
                        .child(div().text_size(px(14.)).text_color(rgb(c.muted).blend(ink)).child(status))
                        .child(div().w_full().text_left().whitespace_normal().line_clamp(2).text_size(px(19.))
                            .line_height(px(23.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(c.text).blend(ink)).child(row.name.clone()))
                        .child(div().w_full().text_left().whitespace_normal().line_clamp(2)
                            .text_size(px(14.)).line_height(px(18.)).text_color(rgb(c.muted)).child(row.identity.clone()))
                        .child(div().w_full().flex().flex_col().text_size(px(13.)).line_height(px(16.)).text_color(rgb(c.muted))
                            .children(row.details.iter().map(|detail| div().w_full().truncate().child(detail.clone()))));
                    panel_style::selection_feedback(button, row.key.clone(), generation, enabled, 15., p, window, cx).into_any_element()
                }).collect()
            }).unwrap_or_default()
        }))
    }
}

#[cfg(test)]
pub(super) fn card_identities(snapshot: &Snapshot, query: &str) -> Vec<(String, bool, Option<Value>)> {
    model_cards(snapshot).iter().filter(|row| row.search.contains(query))
        .map(|row| (row.identity.clone(), row.selected, row.args.clone())).collect()
}
