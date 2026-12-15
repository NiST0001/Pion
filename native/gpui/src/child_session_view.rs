//! Memory-only child projection and plain-text, read-only workbench surface.
use crate::{business_wire::BusinessScope, scroll::SmoothScrollHandle, theme::NativePalette};
use gpui::{App, Div, div, prelude::*, px, rgb};
use crate::p4_models::panel_style;
use std::time::Instant;

#[derive(Clone)]
pub struct ChildRow {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub tool_name: Option<String>,
    pub state: Option<String>,
}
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
        self.scope.target == other.scope.target
            && self.scope.epoch == other.scope.epoch
            && self.scope.selection == other.scope.selection
            && self.id == other.id
            && self.runtime == other.runtime
            && self.backend == other.backend
            && self.parent_tool_call == other.parent_tool_call
    }
    pub fn accepts_update(&self, other: &Self, now: Instant) -> bool {
        self.same_source(other)
            && other.revision >= self.revision
            && self.deadline.is_none_or(|deadline| deadline > now)
            && other.deadline.is_none_or(|deadline| deadline > now)
    }
    pub fn current(&self, scope: &BusinessScope, now: Instant) -> bool {
        self.scope.target == scope.target
            && self.scope.epoch == scope.epoch
            && self.scope.selection == scope.selection
            && scope.active
            && self.deadline.is_none_or(|deadline| deadline > now)
    }
    pub fn retain_deadline(&mut self, previous: &Self) {
        self.deadline = match (previous.deadline, self.deadline) {
            (Some(old), Some(new)) => Some(old.min(new)),
            (Some(old), None) => Some(old),
            (None, new) => new,
        };
    }
}
/// Workbench/root may mirror the viewer's lifecycle to gate parent inputs.
#[derive(Clone)]
pub enum ChildSurfaceEvent {
    Open(ChildProjection),
    Retired { epoch: u64, selection: u64 },
}

pub(super) fn read_only_body(
    p: &ChildProjection,
    scroll: &SmoothScrollHandle,
    palette: NativePalette,
    cx: &App,
) -> Div {
    let colors = palette.colors();
    let mut rows = panel_style::scroll_viewport("child-body-scroll", scroll, palette, cx)
        .flex_1()
        .min_h_0()
        .min_w_0()
        .p_3()
        .flex()
        .flex_col()
        .gap_2();
    // Keep tool text, URLs and image markup inert. No rich content or action ports.
    if p.rows.is_empty() {
        rows = rows.child("该子任务尚无保留正文");
    }
    for row in &p.rows {
        let label = match row.kind.as_str() {
            "thinking" => "思考",
            "tool" => "工具记录",
            _ => "回复",
        };
        let heading = [Some(label), row.tool_name.as_deref().map(crate::history_projection::display_tool_name), row.state.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .child(div().text_color(rgb(colors.muted)).child(heading))
                .child(div().child(row.text.clone())),
        );
    }
    if p.truncated {
        rows = rows.child(div().text_color(rgb(colors.warm)).child("保留正文已裁剪"));
    }
    panel_style::raised(div().flex_1().min_h_0().min_w_0().flex().flex_col(), palette, colors.background, 8., cx)
        .text_color(rgb(colors.text))
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .p_3()
                .text_size(px(14.))
                .truncate()
                .child(format!("{} · 临时只读", p.name)),
        )
        .child(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation_state::ConversationTarget;
    #[test]
    fn publication_requires_original_parent_incarnation_and_deadline() {
        let scope = BusinessScope {
            target: Some(ConversationTarget::new_session("/p".into())),
            epoch: 2,
            selection: 3,
            active: true,
        };
        let mut p = ChildProjection {
            scope: scope.clone(),
            backend: "b".into(),
            id: "c".into(),
            runtime: "r".into(),
            parent_tool_call: "t".into(),
            revision: 4,
            name: "child".into(),
            rows: vec![],
            truncated: false,
            deadline: None,
        };
        let now = Instant::now();
        assert!(p.current(&scope, now));
        for changed in [
            BusinessScope {
                epoch: 9,
                ..scope.clone()
            },
            BusinessScope {
                selection: 9,
                ..scope.clone()
            },
            BusinessScope {
                active: false,
                ..scope.clone()
            },
        ] {
            assert!(!p.current(&changed, now));
        }
        let mut next = p.clone();
        next.revision += 1;
        assert!(p.accepts_update(&next, now));
        next.revision = 1;
        assert!(!p.accepts_update(&next, now));
        next = p.clone();
        next.parent_tool_call = "other-tool".into();
        assert!(!p.accepts_update(&next, now));
        next = p.clone();
        next.backend = "other-backend".into();
        assert!(!p.accepts_update(&next, now));
        next = p.clone();
        next.runtime = "other-runtime".into();
        assert!(!p.accepts_update(&next, now));
        next = p.clone();
        p.deadline = Some(now);
        assert!(!p.current(&scope, now));
        assert!(!p.accepts_update(&next, now));
    }
}
