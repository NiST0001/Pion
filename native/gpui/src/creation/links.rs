use super::*;
use crate::controls::reference_link::{Link, overlay};
use studio::id;
use std::ops::Range;

fn unique<'a>(items: &'a Value, key: &str) -> Option<&'a Value> {
    if key.is_empty() { return None; }
    let mut found = rows(items).iter().filter(|a| id(a).starts_with(key));
    let item = found.next()?;
    found.next().is_none().then_some(item)
}

pub(super) fn asset_link(a: &Value) -> Link {
    let path = label(&a["thumbnail"]);
    Link { id: id(a).into(), title: assets::file_name(a).into(),
        image: (!path.is_empty()).then(|| std::path::PathBuf::from(path).into()) }
}

pub(super) fn look_link(project: &Value, entity: &Value, variant: Option<&Value>) -> Link {
    let look = variant.unwrap_or(entity);
    let assets = &project["assets"];
    let mut title = label(&entity["name"]).to_owned();
    if variant.is_some() { title.push('·'); title.push_str(label(&look["name"])); }
    let media = entities::featured_image(assets, entity, look).or_else(|| {
        rows(look.get("assetIds").unwrap_or(&entity["assetIds"])).iter()
            .chain([look, entity].into_iter().filter_map(|v| v["values"].as_object()).flat_map(|v| v.values()))
            .find_map(|key| studio::find(assets, key.as_str()?))
    });
    if let Some(a) = media { Link { title, ..asset_link(a) } } else {
        Link { title, id: format!("@{}/{}", id(entity), variant.map(id).unwrap_or_default()), image: None }
    }
}

fn resolve(project: &Value, tail: &str) -> Option<(usize, Link)> {
    let entities = &project["entities"];
    if let Some(open @ ('【' | '〔')) = tail.chars().next() {
        let close = if open == '【' { '】' } else { '〕' };
        let (token, _) = tail.split_once(close)?;
        let (_, key) = token.rsplit_once('#')?;
        if token[open.len_utf8()..].contains([open, '\n']) { return None; }
        let link = if open == '【' { asset_link(unique(&project["assets"], key)?) } else {
            let (key, variant) = key.split_once('/').map_or((key, None), |(k, v)| (k, Some(v)));
            let entity = unique(entities, key)?;
            let variant = match variant { Some(k) => Some(unique(&entity["variants"], k)?), None => None };
            look_link(project, entity, variant)
        };
        return Some((token.len() + close.len_utf8(), link));
    }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut best = 0;
    let mut found = None;
    for e in rows(entities) {
        let name = label(&e["name"]);
        if !tail.starts_with(name) { continue; }
        for v in std::iter::once(None).chain(rows(&e["variants"]).iter().map(Some)) {
            let n = v.map_or_else(|| name.to_owned(), |v| format!("{name}·{}", label(&v["name"])));
            let Some(rest) = tail.strip_prefix(&n) else { continue };
            if n.is_empty() || n.len() < best || rest.starts_with('·') || (n.ends_with(word) && rest.starts_with(word)) { continue; }
            found = (n.len() > best).then_some((e, v));
            best = n.len();
        }
    }
    found.map(|(e, v)| (best, look_link(project, e, v)))
}

fn links(project: &Value, text: &str) -> Vec<(Range<usize>, Link)> {
    let mut end = 0;
    let mut result = Vec::new();
    for (i, _) in text.match_indices('@') {
        if i < end || (!text[i+1..].starts_with('【') && text[..i].ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '@'))) { continue; }
        if let Some((len, link)) = resolve(project, &text[i+1..]) {
            end = i + 1 + len;
            result.push((i..end, link));
        }
    }
    result
}

impl CreationPanel {
    pub(super) fn mention_links(&self, input: &Entity<TextareaState>, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let owner = cx.weak_entity();
        overlay(input, links(&self.data["project"], &input.read(cx).value()), move |id, window, cx| {
            let _ = owner.update(cx, |this, cx| this.view_original(id, window, cx));
        })
    }

    pub(super) fn reference_text(&self, key: String, text: &str, cx: &Context<Self>) -> gpui::AnyElement {
        let hits = links(&self.data["project"], text);
        if hits.is_empty() { return text.to_owned().into_any_element(); }
        let owner = cx.weak_entity();
        let styled = gpui::StyledText::new(text.to_owned()).with_highlights(hits.iter().map(|(r, _)|
            (r.clone(), gpui::HighlightStyle { underline: Some(gpui::UnderlineStyle {
                thickness: px(1.), color: Some(rgb(0xff9148).into()), wavy: false }), ..Default::default() })));
        let ids: Vec<_> = hits.iter().map(|(_, l)| l.id.clone()).collect();
        gpui::InteractiveText::new(key, styled)
            .on_click(hits.iter().map(|(r, _)| r.clone()).collect(), move |i, window, cx| {
                let _ = owner.update(cx, |this, cx| this.view_original(&ids[i], window, cx));
            }).tooltip(move |i, _, cx| {
                let (_, link) = hits.iter().find(|(r, _)| r.contains(&i))?;
                Some(cx.new(|_| link.clone()).into())
            }).into_any_element()
    }

    pub(super) fn linked<E: StatefulInteractiveElement + Styled>(&self, element: E, link: Link, cx: &Context<Self>) -> E {
        link.decorate(element).on_click(cx.listener(move |this, event, window, cx| {
            if crate::controls::primary_activation(event) {
                cx.stop_propagation();
                this.view_original(&link.id, window, cx);
            }
        }))
    }
}

#[test]
fn markers_follow_ids_and_only_unambiguous_names() {
    let project = json!({"assets":[{"id":"abcdef1","kind":"image"},{"id":"abcdef2","kind":"image"}],
        "entities":[{"id":"cast","name":"月","coverId":"abcdef1","variants":[{"id":"blue","name":"蓝","coverId":"abcdef2"}]}]});
    let text = "😀 @【原名#abcdef1】 @〔旧名#cast/bl〕 @月·蓝 @月 @【歧义#abc】 @月·缺失";
    let hits = links(&project, text);
    assert_eq!(hits.iter().map(|(r,l)| (&text[r.clone()],l.id.as_str())).collect::<Vec<_>>(),
        [("@【原名#abcdef1】","abcdef1"),("@〔旧名#cast/bl〕","abcdef2"),("@月·蓝","abcdef2"),("@月","abcdef1")]);
}
