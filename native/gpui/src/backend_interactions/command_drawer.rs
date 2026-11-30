//! Slash command options inside the Composer's glass drawer.
//! InteractionPanel still owns the projection and emits the original workspace intents.
use super::*;
use gpui::{Div, FontWeight, RenderOnce, Role};

pub(crate) const RESUME_KEYS: &str = "PionResumeDrawer";

#[derive(IntoElement)]
pub(crate) struct CommandDrawer {
    pub panel: Entity<InteractionPanel>,
    pub interactive: bool,
}

impl CommandDrawer {
    pub(crate) fn present(panel: &Entity<InteractionPanel>, cx: &App) -> bool {
        panel.read(cx).controls.as_ref().is_some_and(|controls| controls.command_actions().next().is_some())
    }

    /// Call when the host retires the drawer's interaction (collapse, hide, or blocking overlay).
    pub(crate) fn retire(panel: &Entity<InteractionPanel>, cx: &mut App) {
        panel.update(cx, |panel, _| {
            panel.retire_clone_drawer();
            panel.retire_command_drawer();
        });
    }
}

impl RenderOnce for CommandDrawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.panel.update(cx, |panel, cx| panel.render_for(Surface::Command(self.interactive), window, cx))
    }
}

#[derive(Default)]
pub(super) struct Body {
    choices: Vec<AnyElement>,
    model_actions: Vec<AnyElement>,
    mode_actions: Vec<AnyElement>,
    clone_actions: Vec<AnyElement>,
    resume_rows: Vec<AnyElement>,
    resume_cancel: Option<AnyElement>,
    history_recovery: Vec<AnyElement>,
}

impl Body {
    pub(super) fn push(&mut self, action: WorkspaceAction, button: AnyElement) {
        match action {
            WorkspaceAction::RetryHistory | WorkspaceAction::EarlierHistory | WorkspaceAction::LaterHistory => self.history_recovery.push(button),
            WorkspaceAction::Model(_, ModelAction::Choose(_) | ModelAction::Current(_)) => self.choices.push(button),
            WorkspaceAction::Model(..) => self.model_actions.push(button),
            WorkspaceAction::CloneSession(..) => self.clone_actions.push(button),
            WorkspaceAction::ConfirmSlashMode(..) | WorkspaceAction::CancelSlashMode(..) => self.mode_actions.push(button),
            WorkspaceAction::Resume(_, ResumeAction::Choose(_)) => self.resume_rows.push(button),
            WorkspaceAction::Resume(_, ResumeAction::Cancel) => self.resume_cancel = Some(button),
            _ => unreachable!("only projected command actions belong in the command drawer"),
        }
    }

    pub(super) fn render(self, controls: &WorkspaceControls, clone_label: Option<&SharedString>, palette: NativePalette, interactive: bool, model_search: Option<AnyElement>) -> Div {
        let Self { choices, model_actions, mode_actions, clone_actions, resume_rows, resume_cancel, history_recovery } = self;
        if choices.is_empty() && model_actions.is_empty() && mode_actions.is_empty() && clone_actions.is_empty()
            && resume_cancel.is_none() && history_recovery.is_empty() { return div(); }
        let c = palette.colors();
        let heading = |label: String| div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(label);
        let row = |buttons: Vec<AnyElement>| div().min_w_0().flex().flex_wrap().gap_2().children(buttons);
        // The status disclosure supplies the glass, scroll aperture and motion.
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_2().p_2()
            .text_size(px(12.)).text_color(rgb(c.text));
        if !history_recovery.is_empty() {
            body = body.child(div().id("backend-history-recovery").min_w_0().flex().flex_col().gap_1()
                .child(div().child("历史读取失败 · 保留原页"))
                .child(row(history_recovery)));
        }
        if !choices.is_empty() || !model_actions.is_empty() {
            let mut lines = controls.model_label.as_deref().unwrap_or("模型与思考等级").lines();
            let picker = div().id("backend-model-picker").min_w_0().flex().flex_col().gap_1()
                .child(heading(lines.next().unwrap_or_default().to_owned()))
                .children(lines.map(|line| {
                    let ink = if line.starts_with("确认应用：") { c.warm }
                        else if line.starts_with("当前：") { c.text } else { c.muted };
                    div().min_w_0().text_color(rgb(ink)).child(line.to_owned())
                }))
                .children(model_search)
                .children((!choices.is_empty()).then(|| div().id("backend-model-search-results")
                    .min_w_0().max_h(px(144.)).overflow_y_scroll().flex().flex_col().gap_1().children(choices)))
                .children((!model_actions.is_empty()).then(|| row(model_actions)));
            body = body.child(picker);
        }
        if !mode_actions.is_empty() {
            body = body.child(div().id("backend-slash-mode-confirmation").min_w_0().flex().flex_col().gap_1()
                .child(heading("确认模式切换".into())).child(row(mode_actions)));
        }
        if let Some(label) = &controls.resume_label {
            body = body.child(div().id("backend-resume-picker").key_context(RESUME_KEYS)
                .min_w_0().flex().flex_col().gap_1()
                .child(div().flex().items_center().justify_between().gap_2()
                    .child(heading("打开已保存会话".into()).id("backend-resume-heading").role(Role::Heading))
                    .children(resume_cancel))
                .children(label.lines().map(|line| div().min_w_0().truncate().text_color(rgb(c.muted)).child(line.to_owned())))
                .children(resume_rows));
        }
        if !clone_actions.is_empty() {
            body = body.child(div().id("backend-slash-clone").min_w_0().flex().flex_col().gap_1()
                .child(heading("复制会话".into()))
                .children(clone_label.into_iter().flat_map(|label| label.lines()).map(|line| {
                    div().min_w_0().text_color(rgb(c.muted)).child(line.to_owned())
                }))
                .child(row(clone_actions)));
        }
        body.when(!interactive, |body| body.child(div().text_color(rgb(c.muted)).child("仅供查看")))
    }
}
