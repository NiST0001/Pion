use pion_native_dev::scroll::SmoothViewport;
use super::*;
use crate::{controls::{RowBand, StatusHint}, glass_window::project_picker::visible};
use gpui::{SharedString, rgb};

impl RootView {
    fn submit_project_removal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() { return; }
        let Some(SessionModal { body: Body::Remove { target, unlist }, .. }) = &self.session_modal else { return; };
        let Some(backend) = &mut self.backend else { return; };
        backend.confirm_project_removal(unlist.then_some(&target.cwd), &self.content, window, cx);
        cx.notify();
    }

    fn deletion_choice(&self, index: usize, palette: NativePalette, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = &self.backend.as_ref()?.project_picker;
        let review = picker.deletion.as_ref()?;
        let item = review.items.get(index)?;
        let checked = review.selected.contains(&index);
        let enabled = item.enabled() && !review.confirming && !picker.pending();
        let prefix = review.outcome(index).unwrap_or(if !item.enabled() { "保留" } else if checked { "☑" } else { "☐" });
        let kind = match item.kind.as_str() {
            "session" => "会话",
            "branch" => "分支与工作树",
            _ => "项目目录",
        };
        let name = visible(&item.name);
        let detail = visible(item.session_path.as_deref().unwrap_or(&item.cwd));
        let hint: SharedString = format!("{kind}：{name}\n{detail}").into();
        let forced = palette == NativePalette::Contrast;
        let id = review.review_id.clone();
        let label = format!("{prefix}  {kind} · {name}");
        Some(popup_button(format!("delete-choice-{id}-{index}"), "", enabled, palette, window, cx)
            .w_full().min_w_0().flex_none().justify_start().overflow_hidden().selected(checked)
            .accessibility_label(format!("{label}，{detail}"))
            .child(div().flex_1().min_w_0().truncate()
                .when(checked && !forced && !review.finished(), |d| d.text_color(rgb(crate::theme::SIGNAL_ORANGE))).child(label))
            .when_some(item.session_id.as_deref(), |button, session_id| button
                .child(div().flex_none().text_size(px(15.)).child(visible(session_id).chars().take(8).collect::<String>())))
            .tooltip(move |_, cx| cx.new(|_| StatusHint(hint.clone(), forced)).into())
            .on_click(cx.listener(move |this, click, _, cx| {
                if !enabled || !primary_activation(click) { return; }
                let Some(backend) = &mut this.backend else { return; };
                if backend.project_picker.pending() { return; }
                if let Some(plan) = backend.project_picker.deletion.as_mut().filter(|p| p.review_id == id) {
                    plan.toggle(index);
                    cx.notify();
                }
            })).into_any_element())
    }

    pub(super) fn project_removal_body(&self, target: &ProjectTarget, unlist: bool, palette: NativePalette,
        window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let picker = &self.backend.as_ref()?.project_picker;
        let pending = picker.pending();
        let mut body = div().flex().flex_col().min_h_0().gap_3();
        if unlist {
            return Some(body.child(div().whitespace_normal().child(visible(&target.cwd)))
                .child("仅移出项目列表，磁盘文件、分支和全部会话均保留。")
                .when_some(picker.notice, |d, message| d.child(message))
                .child(popup_button("project-unlist", "确认移出列表", !pending, palette, window, cx)
                    .on_click(cx.listener(|this, click, window, cx| {
                        if primary_activation(click) { this.submit_project_removal(window, cx); }
                    }))));
        }
        let reload = |window: &mut Window, cx: &mut Context<Self>| {
            popup_button("reload-deletion", "重新查看清单", true, palette, window, cx)
                .on_click(cx.listener(|this, click, _, cx| {
                    if primary_activation(click) && let Some(Body::Remove { target, .. }) = this.session_modal.as_ref().map(|m| &m.body)
                        && let Some(backend) = &mut this.backend {
                        backend.review_project_deletion(target);
                        cx.notify();
                    }
                }))
        };
        let Some(review) = &picker.deletion else {
            return Some(body.child(div().whitespace_normal().child(visible(&target.cwd)))
                .when_some(picker.notice, |d, message| d.child(message))
                .when(!pending, |d| d.child(reload(window, cx))));
        };
        let confirming = review.confirming;
        let selected = review.selected.len();
        let sessions = review.selected.iter().filter(|&&i| review.items[i].session()).count();
        let header = if review.finished() { "删除结果" }
            else if confirming { "以下内容将永久删除" } else { "勾选要删除的内容，未勾选项保留" };
        body = body.child(div().flex_none().whitespace_normal().child(format!("{header}。归档会话（{}）全部保留。", review.archived_count)));
        let mut list = div().id(format!("delete-list-{}-{confirming}", review.review_id)).flex().flex_col().gap_2().min_h_0().smooth_y(window, cx, None);
        let mut index = 0;
        while index < review.items.len() {
            let first = index;
            let directory = &review.items[first];
            index += 1;
            while index < review.items.len() && review.items[index].session() { index += 1; }
            let rows: Vec<_> = (first + 1..index).filter(|i| !confirming || review.selected.contains(i)).collect();
            let show_directory = !confirming || review.selected.contains(&first);
            if !show_directory && rows.is_empty() { continue; }
            list = list.child(div().flex_none().pt_1().whitespace_normal().child(visible(&directory.cwd)));
            if show_directory { list = list.child(self.deletion_choice(first, palette, window, cx)?); }
            if !rows.is_empty() {
                let owner = cx.weak_entity();
                list = list.child(div().pl_5().flex_none().child(RowBand::new(rows.len(), 38., 5., move |visible, _, window, cx| {
                    owner.update(cx, |this, cx| visible.filter_map(|i|
                        this.deletion_choice(rows[i], palette, window, cx)).collect()).unwrap_or_default()
                })));
            }
        }
        body = body.child(list);
        if review.finished() {
            return Some(body.when_some(picker.notice, |d, message| d.child(div().whitespace_normal().child(message)))
                .when(!review.removed(&target.cwd), |d| d.child(reload(window, cx))));
        }
        if review.selected.iter().any(|&i| review.items[i].kind == "project") {
            let effect = if review.keeps_worktree() {
                "所选项目的普通文件整组删除，含未提交改动。仅为保留的工作树留下 .git 和项目登记，其他所选项目的本地 Git 历史一并删除。"
            } else {
                "所选项目的普通文件整组删除，含未提交改动和本地 Git 历史。未选的子项目及其上级目录保留。"
            };
            body = body.child(div().flex_none().whitespace_normal().child(effect));
        }
        if review.selected.iter().any(|&i| review.items[i].kind == "branch") {
            body = body.child(div().flex_none().whitespace_normal().child("Git 将先移除工作树，再尝试删除本地分支。远端保持原状。"));
        }
        let mut actions = div().flex_none().flex().flex_wrap().items_center().justify_end().gap_2()
            .child(format!("目录 / 分支 {} · 会话 {sessions}", selected - sessions));
        if confirming || selected > 0 {
            actions = actions.child(popup_button("project-delete-step", if confirming { "返回选择" } else { "核对所选" }, !pending, palette, window, cx)
                .on_click(cx.listener(move |this, click, _, cx| {
                    if !primary_activation(click) { return; }
                    let Some(backend) = &mut this.backend else { return; };
                    if !backend.project_picker.pending() && let Some(review) = &mut backend.project_picker.deletion {
                        review.confirming = !confirming;
                        backend.project_picker.notice = None;
                        cx.notify();
                    }
                })));
        }
        if confirming {
            actions = actions.child(popup_button("project-delete-confirm", "确认删除", !pending, palette, window, cx)
                .on_click(cx.listener(|this, click, window, cx| {
                    if primary_activation(click) { this.submit_project_removal(window, cx); }
                })));
        }
        Some(body.when_some(picker.notice, |d, message| d.child(message)).child(actions))
    }
}
