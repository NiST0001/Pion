//! Memory-only child surface: plain retained text, no agent/history/image ports.
use std::time::Instant;
use gpui::{div, prelude::*, px, rgb, Context, ScrollHandle, Window};
use crate::{business_wire::BusinessScope, theme::NativePalette};

#[derive(Clone)]
pub struct ChildRow { pub id: String, pub kind: String, pub text: String, pub tool_name: Option<String>, pub state: Option<String> }
#[derive(Clone)]
pub struct ChildProjection {
    pub scope: BusinessScope,
    pub backend: String,
    pub id: String,
    pub runtime: String,
    pub parent_tool_call: String,
    pub revision: u64,
    pub name: String,
    pub rows: Vec<ChildRow>,
    pub truncated: bool,
    pub deadline: Option<Instant>,
}
impl ChildProjection {
    pub fn same_source(&self, other: &Self) -> bool {
        self.scope.target == other.scope.target && self.scope.epoch == other.scope.epoch
            && self.scope.selection == other.scope.selection && self.id == other.id
            && self.runtime == other.runtime && self.backend == other.backend
            && self.parent_tool_call == other.parent_tool_call
    }
    pub fn accepts_update(&self, other: &Self) -> bool {
        self.same_source(other) && other.revision >= self.revision
            && self.deadline.is_none_or(|deadline| deadline > Instant::now())
            && other.deadline.is_none_or(|deadline| deadline > Instant::now())
    }
    pub fn current(&self, scope: &BusinessScope) -> bool {
        self.scope.target == scope.target && self.scope.epoch == scope.epoch
            && self.scope.selection == scope.selection && scope.active
            && self.deadline.is_none_or(|deadline| deadline > Instant::now())
    }
}
#[derive(Clone)]
pub enum ChildSurfaceEvent { Open(ChildProjection), Retired { epoch: u64, selection: u64 } }

pub struct ChildSessionView { projection: ChildProjection, palette: NativePalette, scroll: ScrollHandle }
impl ChildSessionView {
    pub fn new(projection: ChildProjection, palette: NativePalette, cx: &mut Context<Self>) -> Self {
        Self::arm_deadline(projection.deadline, cx);
        Self { projection, palette, scroll: ScrollHandle::new() }
    }
    fn arm_deadline(deadline: Option<Instant>, cx: &mut Context<Self>) {
        if let Some(deadline) = deadline {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(deadline.saturating_duration_since(Instant::now())).await;
                let _ = this.update(cx, |this, cx| {
                    if this.projection.deadline.is_some_and(|d| d <= Instant::now()) { this.projection.rows.clear(); }
                    cx.notify();
                });
            }).detach();
        }
    }
    pub fn update_projection(&mut self, mut projection: ChildProjection, cx: &mut Context<Self>) {
        projection.deadline = match (self.projection.deadline, projection.deadline) {
            (Some(old), Some(new)) => Some(old.min(new)), (Some(old), None) => Some(old), (None, new) => new,
        };
        Self::arm_deadline(projection.deadline, cx);
        self.projection = projection; cx.notify();
    }
    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) { self.palette = palette; cx.notify(); }
    pub fn projection(&self) -> &ChildProjection { &self.projection }
}
impl Render for ChildSessionView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let expired = self.projection.deadline.is_some_and(|deadline| deadline <= Instant::now());
        let mut rows = div().id("child-retained-text").flex().flex_col().gap_2();
        if expired { rows = rows.child("临时正文已到期，请选择父会话。"); }
        else {
            // Text nodes only: tool text stays inert; URLs and image markup are never decoded.
            for row in &self.projection.rows {
                let label = format!("{} {} {}", row.kind, row.tool_name.as_deref().unwrap_or(""), row.state.as_deref().unwrap_or(""));
                rows = rows.child(div().id(gpui::SharedString::from(row.id.clone())).flex().flex_col().gap_1()
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(label))
                    .child(row.text.clone()));
            }
            if self.projection.rows.is_empty() { rows = rows.child("该子任务尚无保留正文"); }
            if self.projection.truncated { rows = rows.child("保留正文已裁剪"); }
        }
        div().id("child-readonly-surface").size_full().min_h_0().flex().flex_col()
            .bg(rgb(c.background)).text_color(rgb(c.text))
            .child(div().p_3().flex_shrink_0().child(format!("{} · 临时只读", self.projection.name)))
            .child(div().id("child-body-scroll").flex_1().min_h_0().overflow_y_scroll()
                .track_scroll(&self.scroll).p_3().child(rows))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation_state::ConversationTarget;
    #[test]
    fn publication_requires_original_parent_incarnation_and_deadline() {
        let scope = BusinessScope { target: Some(ConversationTarget::new_session("/p".into())), epoch: 2, selection: 3, active: true };
        let mut p = ChildProjection { scope: scope.clone(), backend: "b".into(), id: "c".into(), runtime: "r".into(), parent_tool_call: "t".into(), revision: 4, name: "child".into(), rows: vec![], truncated: false, deadline: None };
        assert!(p.current(&scope));
        for changed in [BusinessScope { epoch: 9, ..scope.clone() }, BusinessScope { selection: 9, ..scope.clone() }, BusinessScope { active: false, ..scope.clone() }] { assert!(!p.current(&changed)); }
        let mut next = p.clone(); next.revision += 1; assert!(p.accepts_update(&next));
        next.revision = 1; assert!(!p.accepts_update(&next));
        next = p.clone(); next.parent_tool_call = "other-tool".into(); assert!(!p.accepts_update(&next));
        next = p.clone(); next.backend = "other-backend".into(); assert!(!p.accepts_update(&next));
        next = p.clone(); next.runtime = "other-runtime".into(); assert!(!p.accepts_update(&next));
        next = p.clone(); p.deadline = Some(Instant::now()); assert!(!p.current(&scope)); assert!(!p.accepts_update(&next));
    }
}
