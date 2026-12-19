use super::*;
use crate::controls::{RowBand, StatusHint};
use std::collections::HashSet;

fn identity(actor: &Value) -> (&str, &str) {
    (label(&actor["kind"]), label(&actor["id"]))
}

// Rebase only explicit edits onto the full grant list, independent of the visible directory.
fn updated_grants<'a>(grants: &'a [Value], people: &'a [Value], edits: &Value) -> Vec<&'a Value> {
    let mut seen = HashSet::new();
    grants.iter().map(|g| (g, true)).chain(people.iter().map(|p| (p, false))).filter_map(|(actor, granted)| {
        let (kind, id) = identity(actor);
        (seen.insert((kind, id)) && edits[kind][id].as_bool().unwrap_or(granted)).then_some(actor)
    }).collect()
}

impl CreationPanel {
    pub(super) fn permissions_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let (search, query) = self.directory_search("people-search", "搜索会话或智能体的名称、ID", window, cx);
        let filters = self.directory_kinds("peopleKind", &[("", "全部"), ("session", "普通会话"), ("bot", "智能体")], window, cx)
            .child(self.action("people-refresh", "刷新名单", window, cx, |this, cx| this.send("people", json!({}), cx)));
        let grants = rows(&self.data["grants"]);
        let granted: HashSet<_> = grants.iter().map(identity).collect();
        let mut summary = style::settings_card(&format!("工程授权 · {}", label(&self.data["project"]["name"])),
            "授权对象可使用此工程的创作工具。提交生成请求仍需你确认。", p, cx).child(search).child(filters);
        if let Some(edits) = self.form["grantEdits"].as_object_mut() {
            let listed: HashSet<_> = self.people.iter().map(identity).collect();
            let (mut add, mut remove) = (0, 0);
            for (kind, group) in edits {
                group.as_object_mut().unwrap().retain(|id, want| {
                    let key = (kind.as_str(), id.as_str());
                    match want.as_bool() {
                        Some(true) if listed.contains(&key) && !granted.contains(&key) => add += 1,
                        Some(false) if granted.contains(&key) => remove += 1,
                        _ => return false,
                    }
                    true
                });
            }
            if add + remove > 0 {
                summary = summary.child(style::actions().child(format!("待授权 {add} · 待撤回 {remove}"))
                    .child(self.action("grant-apply", "应用所选", window, cx, |this, cx| {
                        let next = updated_grants(rows(&this.data["grants"]), &this.people, &this.form["grantEdits"]);
                        this.send("grants.set", json!({"grants":next}), cx);
                    }))
                    .child(self.action("grant-reset", "清空选择", window, cx, |this, _| this.form["grantEdits"] = Value::Null)));
            }
        }
        let mut page = div().w_full().min_w_0().flex().flex_col().gap_3().child(summary);
        let kind = label(&self.form["peopleKind"]);
        // Revocation stays available even if the original actor has left the directory.
        for (revoke, title, actors) in [(true, "已授权", grants), (false, "可授权", self.people.as_slice())] {
            let indices: Vec<_> = actors.iter().enumerate().filter_map(|(i, actor)| {
                let key = identity(actor);
                ((kind.is_empty() || key.0 == kind) && (revoke || !granted.contains(&key))
                    && (query.is_empty() || label(&actor["name"]).to_lowercase().contains(&query)
                        || key.1.to_lowercase().contains(&query))).then_some(i)
            }).collect();
            let heading = format!("{title} · {}", indices.len());
            if indices.is_empty() {
                page = page.child(studio::caption(&heading, p));
                continue;
            }
            let mut card = style::settings_surface(p, cx);
            {
                let owner = cx.weak_entity();
                card = card.child(RowBand::new(indices.len(), 60., 8., move |visible, _, window, cx| {
                    owner.update(cx, |view, cx| {
                        let actors = if revoke { rows(&view.data["grants"]) } else { view.people.as_slice() };
                        indices[visible].iter().map(|&i| view.person_row(&actors[i], i, revoke, window, cx).into_any_element()).collect()
                    }).unwrap_or_default()
                }));
            }
            page = page.child(self.section(if revoke { "granted-people" } else { "available-people" },
                &heading, !revoke || !query.is_empty(), card, window, cx));
        }
        page
    }

    fn person_row(&self, actor: &Value, index: usize, revoke: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (kind, id) = identity(actor);
        let role = if kind == "bot" { "智能体" } else { "普通会话" };
        let title = format!("{role} #{} · {}", index + 1, label(&actor["name"]));
        let hint = gpui::SharedString::from(format!("{title}\n{id}"));
        let picked = self.form["grantEdits"][kind][id] == !revoke;
        let verb = match (revoke, picked) {
            (true, true) => "✓ 待撤回", (true, false) => "选择撤回",
            (false, true) => "✓ 待授权", (false, false) => "选择授权",
        };
        let forced = self.palette == NativePalette::Contrast;
        let (role_key, actor_id) = (kind.to_owned(), id.to_owned());
        let revoke_hint = hint.clone();
        let action = self.action(format!("grant-{kind}-{id}"), verb, window, cx, move |this, _| {
            this.form["grantEdits"][&role_key][&actor_id] = if picked { Value::Null } else { json!(!revoke) };
        }).selected(picked).accessibility_label(format!("{verb} {hint}"))
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into());
        div().size_full().min_w_0().flex().items_center().gap_3()
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().w_full().truncate().text_size(type_px(19.)).line_height(px(27.)).child(title))
                .child(div().w_full().truncate().text_color(rgb(self.palette.colors().muted))
                    .text_size(type_px(15.)).line_height(px(21.)).child(id.to_owned())))
            .child(action)
            .when(revoke, |row| {
                let person = actor.clone();
                row.child(self.action(format!("revoke-{kind}-{id}"), "立即撤回", window, cx, move |this, cx| {
                    let next: Vec<_> = rows(&this.data["grants"]).iter().filter(|g| identity(g) != identity(&person)).collect();
                    this.send("grants.set", json!({"grants":next}), cx);
                }).accessibility_label(format!("立即撤回 {revoke_hint}"))
                    .tooltip(move |_, cx| cx.new(|_| StatusHint(revoke_hint.clone(), forced)).into()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_edits_distinguish_actor_kind_and_preserve_unlisted_grants() {
        let bot = json!({"kind":"bot", "id":"shared", "name":"甲"});
        let session = json!({"kind":"session", "id":"shared", "name":"甲"});
        let old = json!({"kind":"session", "id":"unlisted", "name":"甲"});
        let other = json!({"kind":"bot", "id":"other", "name":"甲"});
        let edits = json!({"session":{"shared":true}, "bot":{"shared":false, "other":true}});
        let grants = [old.clone(), bot.clone()];
        let people = [bot, session.clone(), other.clone()];
        assert_eq!(updated_grants(&grants, &people, &edits), vec![&old, &session, &other]);
    }
}
