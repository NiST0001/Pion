//! Named queue slot in the ordinary Composer status drawer. The interaction
//! panel still owns every action and its current projection.
use super::*;
use gpui::{Div, RenderOnce};

#[derive(IntoElement)]
pub(crate) struct QueueDrawer {
    pub panel: Entity<InteractionPanel>,
    pub interactive: bool,
}

impl QueueDrawer {
    pub(crate) fn summary(panel: &Entity<InteractionPanel>, cx: &App) -> Option<SharedString> {
        panel.read(cx).controls.as_ref()?.queue_detail.as_ref()?.status.clone()
    }

    pub(crate) fn present(panel: &Entity<InteractionPanel>, cx: &App) -> bool {
        panel.read(cx).controls.as_ref().is_some_and(|controls| controls.queue_detail.is_some())
    }

    pub(crate) fn retire(panel: &Entity<InteractionPanel>, cx: &mut App) {
        panel.update(cx, |panel, _| {
            panel.queue_hover.clear();
            if panel.workspace_key_press.is_some_and(|(_, action, _)| action.is_queue()) {
                panel.workspace_key_press = None;
            }
        });
    }
}

impl RenderOnce for QueueDrawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.panel.update(cx, |panel, cx| panel.render_surface(Some(self.interactive), window, cx))
    }
}

pub(crate) fn status(count: Option<usize>) -> Option<SharedString> {
    count.filter(|count| *count > 0).map(|count| format!("队列 · {count} 条").into())
}

pub(super) fn body(detail: Option<&QueueDetail>, actions: Option<gpui::Stateful<Div>>,
    mut row_buttons: BTreeMap<u64, Vec<QueueRowButton>>, palette: NativePalette) -> Div {
    let mut slot = div().w_full().flex().flex_col().gap_1();
    if let Some(detail) = detail {
        let c = palette.colors();
        slot = slot.p_2().text_size(px(12.)).text_color(rgb(c.text))
            .children(detail.status.as_ref().map(|status| div().text_color(rgb(c.muted)).child(status.clone())))
            .children(detail.label.as_ref().map(|label| div().text_color(rgb(c.muted)).child(label.clone())))
            .children(detail.notice.map(|notice| div().child(notice)))
            .children(actions)
            .children(detail.rows.iter().enumerate().map(|(i, (line, tokens))| {
                let label = div().child(format!("{}. {}", detail.start + i + 1, line));
                let buttons: Vec<_> = tokens.iter().filter_map(|token| row_buttons.remove(token)).flatten().collect();
                if buttons.is_empty() { label } else {
                    div().flex().flex_wrap().items_center().gap_2()
                        .child(label.flex_1().min_w_0()).children(buttons)
                }
            }));
    }
    slot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_detail_stays_present_without_an_unknown_or_empty_summary() {
        gpui_platform::headless().run(|cx| {
            gpui_base::init(cx);
            cx.open_window(gpui::WindowOptions::default(), |window, cx| {
                let panel = cx.new(|cx| InteractionPanel::new(window, cx));
                for count in [None, Some(0)] {
                    panel.update(cx, |panel, cx| panel.set_controls(Some(WorkspaceControls {
                        revision: 1, auth_revision: 0, history_pending: false,
                        model_label: None, model_actions_enabled: false, model_choices_enabled: false,
                        resume_label: None, auth_label: None, auth_text: None,
                        queue_detail: Some(QueueDetail { status: status(count), label: None, start: 0,
                            notice: Some("取回失败"), rows: vec![] }),
                        actions: vec![(WorkspaceAction::RecoverQueueEdit(7), "取回编辑".into())],
                    }), cx));
                    assert!(QueueDrawer::present(&panel, cx));
                    assert!(QueueDrawer::summary(&panel, cx).is_none());
                    let controls = panel.read(cx).controls.as_ref().unwrap();
                    assert_eq!(controls.queue_detail.as_ref().unwrap().notice, Some("取回失败"));
                    assert_eq!(controls.actions[0].0, WorkspaceAction::RecoverQueueEdit(7));
                }
                panel.update(cx, |panel, cx| panel.set_controls(None, cx));
                assert!(!QueueDrawer::present(&panel, cx));
                cx.new(|cx| gpui_base::Root::new(panel, window, cx))
            }).unwrap();
            cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
        });
    }

    #[test]
    fn queue_summary_only_reports_known_nonempty_rows() {
        assert!(status(Some(0)).is_none());
        assert!(status(None).is_none());
        assert_eq!(status(Some(2)).as_deref(), Some("队列 · 2 条"));
    }
}
