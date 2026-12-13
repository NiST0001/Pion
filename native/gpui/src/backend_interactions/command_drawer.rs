//! Slash command options inside the Composer's glass drawer.
//! InteractionPanel still owns the projection and emits the original workspace intents.
use super::{*, thinking_slider::SliderPaint};
use crate::controls::content_glass::{SurfaceLevel, surface};
use gpui::{Div, FontWeight, RenderOnce, Rgba, Role};

pub(crate) const RESUME_KEYS: &str = "PionResumeDrawer";
pub(crate) const MODEL_KEYS: &str = "PionModelDrawer";
pub(super) const MODEL_CARD_RADIUS: f32 = 10.;
const MODEL_CARD_SIDE: f32 = 120.;
const MODEL_CARD_GAP: f32 = 8.;
const PICKER_HEADING_HEIGHT: f32 = 28.;
const PICKER_GAP: f32 = 6.;
const COMMAND_PADDING: f32 = 8.;

pub(super) fn picker_ink(palette: NativePalette) -> Rgba {
    rgb(if palette == NativePalette::Contrast { palette.colors().text }
        else if palette.is_light() { 0x302b26 } else { 0xf1e9df })
}

pub(super) fn picker_muted(palette: NativePalette) -> Rgba {
    rgb(if palette == NativePalette::Contrast { palette.colors().muted }
        else if palette.is_light() { 0x655d55 } else { 0xc6baac })
}

pub(super) fn picker_mark(palette: NativePalette) -> Rgba {
    rgb(palette.selection_ink())
}

pub(super) fn model_card_layout<E: Styled>(element: E) -> E {
    element.w_full().min_w_0().h_full().overflow_hidden().px(px(9.)).rounded(px(MODEL_CARD_RADIUS))
}

pub(super) fn model_action_layout<E: Styled>(element: E) -> E {
    element.h(px(28.)).px(px(12.)).rounded(px(8.)).text_size(px(14.)).line_height(px(18.))
}

fn model_card_lines(label: &str) -> (&str, Option<&str>) {
    label.split_once('\0').map_or((label, None), |(title, meta)| {
        (title, Some(crate::backend_models::model_identity(meta)))
    })
}

pub(super) fn model_accessibility_label(label: &str) -> SharedString {
    label.replace('\0', " · ").into()
}

pub(super) fn model_card_content(label: &str, palette: NativePalette, current: bool) -> Div {
    let (title, identity) = model_card_lines(label);
    let (provider, id) = identity.and_then(|s| s.split_once('/')).unwrap_or(("", identity.unwrap_or("")));
    let accent = if palette == NativePalette::Contrast || palette.is_light() { picker_mark(palette) }
        else { rgb(pion_native_dev::theme::SIGNAL_ORANGE) };
    let detail = || div().w_full().truncate().text_size(px(12.)).line_height(px(16.)).text_color(picker_muted(palette));
    div().size_full().min_w_0().flex().flex_col().justify_between().py(px(10.)).text_left().overflow_hidden()
        .child(div().w_full().flex().items_center().gap(px(4.))
            .child(detail().flex_1().min_w_0().child(provider.to_owned()))
            .when(current, |row| row.child(div().flex_none().text_size(px(12.)).line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD).text_color(accent).child("✓ 当前"))))
        .child(div().w_full().whitespace_normal().line_clamp(3).text_size(px(15.)).line_height(px(19.))
            .font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
        .child(detail().child(id.to_owned()))
}

pub(super) fn matches_query(label: &str, query: &str) -> bool {
    if query.is_empty() { return true; }
    let label = label.to_lowercase();
    query.split_whitespace().all(|term| label.contains(term))
}

#[cfg(test)]
#[test]
fn model_keywords_match_across_identity_and_display_name() {
    let label = "海风 · Plus\0demo-provider/demo-id · api-a";
    assert!(matches_query(label, "demo-provider demo-id 海风 plus"));
    assert!(!matches_query(label, "demo-id missing"));
    assert_eq!(model_card_lines(label), ("海风 · Plus", Some("demo-provider/demo-id")));
    assert_eq!(model_card_lines("Local"), ("Local", None));
    assert_eq!(model_accessibility_label(label).as_ref(), "海风 · Plus · demo-provider/demo-id · api-a");
    assert!(matches_query("xHigh", "high"));
}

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

/// Host layout for the model/thinking drawer only. The retained native handle
/// still measures and clips; the destination page owns the only wheel writer.
pub(crate) struct PickerSurface;

impl PickerSurface {
    /// In the fully expanded viewport, the heading precedes the first card
    /// (or slider). The card itself takes input only inside its prepaint clip.
    pub(crate) fn first_control_top(window: &Window) -> f32 {
        [COMMAND_PADDING, PICKER_HEADING_HEIGHT, PICKER_GAP].into_iter()
            .map(|part| window.pixel_snap(px(part)).as_f32()).sum()
    }

    pub(crate) fn present(panel: &Entity<InteractionPanel>, cx: &App) -> bool {
        panel.read(cx).controls.as_ref().is_some_and(WorkspaceControls::picker_open)
    }

    /// The host also occludes the enclosing clipped drawer (including its
    /// spacers) so packets outside the destination cannot reach the transcript.
    pub(crate) fn viewport(id: &'static str, scroll: &gpui::ScrollHandle, content: impl IntoElement, interactive: bool) -> Div {
        let viewport = div().id(id).w_full().flex_1().min_h(px(0.))
            .overflow_hidden().track_scroll(scroll).child(content);
        div().relative().w_full().flex_1().min_h(px(0.)).overflow_hidden().flex().flex_col()
            .child(viewport).when(interactive, |view| view.child(gpui_base::Scrollbar::vertical(scroll).viewport_from_layout()))
    }
}

impl RenderOnce for CommandDrawer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.panel.update(cx, |panel, cx| panel.render_for(Surface::Command(self.interactive), window, cx))
    }
}

#[derive(Default)]
pub(super) struct Body {
    model_actions: Vec<AnyElement>,
    mode_actions: Vec<AnyElement>,
    warning: Option<&'static str>,
    clone_actions: Vec<AnyElement>,
    resume_rows: Vec<AnyElement>,
    resume_cancel: Option<AnyElement>,
    history_recovery: Vec<AnyElement>,
}

pub(super) type ModelCards = Rc<[(WorkspaceAction, SharedString)]>;

pub(super) fn model_band(cards: ModelCards,
    mut build: impl FnMut(&[(WorkspaceAction, SharedString)], &mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> impl IntoElement {
    crate::controls::RowBand::squares(cards.len(), MODEL_CARD_SIDE, MODEL_CARD_GAP, move |visible, _row, window, cx| {
        let children = build(&cards[visible.clone()], window, cx);
        #[cfg(all(test, target_os = "linux"))]
        for i in visible.take(children.len()) {
            super::picker_motion::headless_tests::record_model_layout(cards[i].0, _row(i), cx);
        }
        children
    })
}

#[derive(Default)]
pub(super) struct PickerCopy {
    label: SharedString,
    pub(super) cards: ModelCards,
    refresh: bool,
    scale: Option<ThinkingScale>,
}

impl PickerCopy {
    pub(super) fn capture(controls: &WorkspaceControls, query: &str, scale: Option<ThinkingScale>, model_page: bool) -> Self {
        let cards = if model_page {
            controls.actions.iter().filter(|(action, label)| action.is_model_row() && matches_query(label, query))
                .cloned().collect()
        } else { ModelCards::default() };
        Self { label: controls.model_label.clone().unwrap_or_default(), cards,
            refresh: controls.actions.iter().any(|(action, _)| matches!(action, WorkspaceAction::Model(_, ModelAction::Refresh))),
            scale }
    }

    pub(super) fn render(&self, palette: NativePalette) -> Div {
        // The outgoing pose keeps its finite glass but has no Button, focus,
        // SliderState or mutation handler. Only the destination delivers input.
        let choices = model_band(self.cards.clone(), move |rows, _, _| {
            rows.iter().map(|(action, label)| model_card(label, palette,
                matches!(action, WorkspaceAction::Model(_, ModelAction::Current(_)))).into_any_element()).collect()
        }).into_any_element();
        let actions = self.refresh.then(|| model_action_layout(div()).flex().items_center()
            .when(palette == NativePalette::Contrast, |action| {
                let c = palette.colors();
                action.bg(rgb(c.panel)).border_1().border_color(rgb(c.border))
            })
            .text_color(if palette == NativePalette::Contrast { picker_ink(palette) } else { picker_muted(palette) })
            .child("刷新").into_any_element());
        picker(&self.label, palette, choices, actions,
            self.scale.as_ref().map(|scale| ThinkingSlider::paint_copy(scale, palette)))
    }
}

fn model_card(label: &str, palette: NativePalette, current: bool) -> Div {
    let c = palette.colors();
    let contrast = palette == NativePalette::Contrast;
    let face = model_card_layout(div()).flex().items_center()
        .when(contrast, |face| face.bg(rgb(if current { c.raised } else { c.panel })))
        .text_color(picker_ink(palette))
        .child(model_card_content(label, palette, current));
    div().relative().size_full().min_w_0()
        .when(!contrast, |row| row.child(surface(SurfaceLevel::Raised, MODEL_CARD_RADIUS)))
        .child(face)
}

fn picker(label: &str, palette: NativePalette, choices: AnyElement,
    actions: impl IntoIterator<Item = AnyElement>, slider: Option<SliderPaint>,
) -> Div {
    let (title, error) = label.split_once('\n').map_or((label, None), |(title, error)| (title, Some(error)));
    div().min_w_0().w_full().flex().flex_col().gap(px(PICKER_GAP)).text_color(picker_ink(palette))
        .child(div().min_w_0().h(px(PICKER_HEADING_HEIGHT)).pl(px(12.)).flex_none().flex().items_center().gap_2()
            .child(div().min_w_0().truncate().text_size(px(17.)).line_height(px(22.))
                .font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
            // An invalid explicit parameter uses the spare header width.
            .child(div().min_w_0().flex_1().truncate().text_size(px(12.)).text_color(picker_muted(palette))
                .children(error.map(str::to_owned)))
            .children(actions))
        .children(slider.map(|slider| slider.element))
        .child(choices)
}

impl Body {
    pub(super) fn push(&mut self, action: WorkspaceAction, button: AnyElement) {
        match action {
            WorkspaceAction::Model(_, ModelAction::Close) => unreachable!("lifetime marker is not a drawer row"),
            WorkspaceAction::RetryHistory | WorkspaceAction::EarlierHistory | WorkspaceAction::LaterHistory => self.history_recovery.push(button),
            action if action.is_model_row() => unreachable!("model rows are laid out by the picker band"),
            WorkspaceAction::Model(..) => self.model_actions.push(button),
            WorkspaceAction::CloneSession(..) => self.clone_actions.push(button),
            WorkspaceAction::DesktopDecision(_, _, warning) => {
                self.warning = Some(warning);
                self.mode_actions.push(button);
            }
            WorkspaceAction::ConfirmSlashMode(..) | WorkspaceAction::CancelSlashMode(..) => self.mode_actions.push(button),
            WorkspaceAction::Resume(_, ResumeAction::Choose(_)) => self.resume_rows.push(button),
            WorkspaceAction::Resume(_, ResumeAction::Cancel) => self.resume_cancel = Some(button),
            _ => unreachable!("only projected command actions belong in the command drawer"),
        }
    }

    pub(super) fn render(self, controls: &WorkspaceControls, clone_label: Option<&SharedString>, palette: NativePalette,
        interactive: bool, choices: Option<AnyElement>, slider: Option<SliderPaint>, presentation: &super::picker_motion::Presentation,
    ) -> Div {
        let Self { model_actions, mode_actions, warning, clone_actions, resume_rows, resume_cancel, history_recovery } = self;
        if choices.is_none() && mode_actions.is_empty() && clone_actions.is_empty()
            && resume_cancel.is_none() && history_recovery.is_empty() { return div(); }
        let c = palette.colors();
        let heading = |label: String| div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(label);
        let row = |buttons: Vec<AnyElement>| div().min_w_0().flex().flex_wrap().gap_2().children(buttons);
        // The host supplies the glass and the native scroll viewport.
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_2().p(px(COMMAND_PADDING))
            .text_size(px(12.)).text_color(rgb(c.text));
        if !history_recovery.is_empty() {
            body = body.child(div().id("backend-history-recovery").min_w_0().flex().flex_col().gap_1()
                .child(div().child("历史读取失败"))
                .child(row(history_recovery)));
        }
        if let Some(choices) = choices {
            let active = picker(controls.model_label.as_deref().unwrap_or("模型与思考等级"), palette,
                choices, model_actions, slider).id("backend-model-picker").key_context(MODEL_KEYS);
            body = body.child(presentation.render(active.into_any_element(), palette, !interactive));
        }
        if !mode_actions.is_empty() {
            body = body.child(div().id("backend-slash-mode-confirmation").min_w_0().flex().flex_col().gap_1()
                .child(heading(warning.unwrap_or("确认模式切换").into()).whitespace_normal()).child(row(mode_actions)));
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
        body
    }
}
