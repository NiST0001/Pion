//! Slash command options inside the Composer's glass drawer.
//! InteractionPanel still owns the projection and emits the original workspace intents.
use super::{*, thinking_slider::SliderPaint};
use crate::controls::content_glass::{SurfaceLevel, surface};
use gpui::{Div, FontWeight, RenderOnce, Rgba, Role};

pub(crate) const RESUME_KEYS: &str = "PionResumeDrawer";
pub(crate) const MODEL_KEYS: &str = "PionModelDrawer";
const DISABLED_MODEL: &str = "暂不可切换：";
const SEPARATOR: &str = " · ";
const MATCH_HINT: &str = "匹配命令提示";
pub(super) const MODEL_CARD_RADIUS: f32 = 10.;

pub(super) fn picker_ink(palette: NativePalette) -> Rgba {
    rgb(if palette == NativePalette::Contrast { palette.colors().text }
        else if palette.is_light() { 0x302b26 } else { 0xf1e9df })
}

pub(super) fn picker_muted(palette: NativePalette) -> Rgba {
    rgb(if palette == NativePalette::Contrast { palette.colors().muted }
        else if palette.is_light() { 0x655d55 } else { 0xc6baac })
}

pub(super) fn picker_mark(palette: NativePalette) -> Rgba {
    rgb(if palette == NativePalette::Contrast { palette.colors().accent }
        else if palette.is_light() { 0x685548 } else { 0xe0cbb2 })
}

pub(super) fn model_card_layout<E: Styled>(element: E) -> E {
    element.w_full().min_w_0().h(px(50.)).px(px(12.)).rounded(px(MODEL_CARD_RADIUS))
}

pub(super) fn model_action_layout<E: Styled>(element: E) -> E {
    element.h(px(28.)).px(px(10.)).rounded(px(8.)).text_size(px(12.)).line_height(px(12.))
}

// The original label stays intact for search, a11y and action identity. This
// split is decorative; fall back to the full label if the fields are ambiguous.
fn model_card_lines(label: &str, current: bool) -> (&str, String) {
    let label = if current {
        label.strip_prefix("✓ ").and_then(|label| label.strip_suffix(" · 当前")).unwrap_or(label)
    } else { label };
    let fields = std::iter::once(("", label)).chain(label.match_indices(SEPARATOR).map(|(i, separator)| {
        (&label[..i], &label[i + separator.len()..])
    }));
    let token = |s: &str| !s.is_empty() && !s.chars().any(char::is_whitespace);
    let mut rows = fields.filter_map(|(name, fields)| {
        let (key, tail) = fields.split_once(SEPARATOR)?;
        let (provider, id) = key.split_once('/')?;
        let (transport, extra) = tail.split_once(SEPARATOR).unwrap_or((tail, ""));
        (token(provider) && token(id) && token(transport) && !transport.contains('/'))
            .then_some((if name.is_empty() { id } else { name }, key, transport, extra))
    });
    let Some((name, key, transport, extra)) = rows.next() else { return (label, String::new()); };
    if rows.next().is_some() { return (label, String::new()); }
    let (provider_name, matched) = if extra == MATCH_HINT { ("", true) }
        else { extra.strip_suffix(" · 匹配命令提示").map_or((extra, false), |name| (name, true)) };
    let suffix = if matched { " · 匹配命令提示" } else { "" };
    let detail = if provider_name.is_empty() { format!("{key} · {transport}{suffix}") }
        else { format!("{provider_name} · {key} · {transport}{suffix}") };
    (name, detail)
}

pub(super) fn model_card_content(label: &str, palette: NativePalette, current: bool) -> Div {
    let (title, detail) = model_card_lines(label, current);
    let muted = if palette == NativePalette::Contrast { picker_ink(palette) } else { picker_muted(palette) };
    div().w_full().min_w_0().flex().items_center().gap_2()
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).text_left()
            .child(div().truncate().text_size(px(15.)).line_height(px(18.)).font_weight(FontWeight::SEMIBOLD)
                .child(title.to_owned()))
            .when(!detail.is_empty(), |lines| lines.child(div().truncate().text_size(px(11.)).line_height(px(15.))
                .text_color(muted).child(detail))))
        .when(current, |row| row.child(div().flex_none().text_size(px(11.)).line_height(px(15.))
            .font_weight(FontWeight::SEMIBOLD).text_color(picker_mark(palette)).child("✓ 当前")))
}

pub(super) fn matches_query(label: &str, query: &str) -> bool {
    if query.is_empty() { return true; }
    let label = label.to_lowercase();
    query.split_whitespace().all(|term| label.contains(term))
}

#[cfg(test)]
#[test]
fn model_keywords_match_across_identity_and_display_name() {
    assert!(matches_query("海风 Plus · demo-provider/demo-id · api-a", "demo-provider demo-id 海风 plus"));
    assert!(!matches_query("海风 Plus · demo-provider/demo-id · api-a", "demo-id missing"));
    assert!(matches_query("xHigh", "high"));
}

#[cfg(test)]
#[test]
fn model_card_separates_display_names_from_identity_and_selection() {
    assert_eq!(model_card_lines("✓ Wind · Plus · demo/family-id · api-a · Demo · Cloud · 匹配命令提示 · 当前", true),
        ("Wind · Plus", "Demo · Cloud · demo/family-id · api-a · 匹配命令提示".into()));
    assert_eq!(model_card_lines("demo/family/id · api-a", false),
        ("family/id", "demo/family/id · api-a".into()));
    assert_eq!(model_card_lines("demo/family-id · api-a · 当前", false),
        ("family-id", "当前 · demo/family-id · api-a".into()));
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
    choices: Vec<AnyElement>,
    model_actions: Vec<AnyElement>,
    mode_actions: Vec<AnyElement>,
    clone_actions: Vec<AnyElement>,
    resume_rows: Vec<AnyElement>,
    resume_cancel: Option<AnyElement>,
    history_recovery: Vec<AnyElement>,
}

#[derive(Default)]
pub(super) struct PickerCopy {
    label: SharedString,
    cards: Vec<(SharedString, bool)>,
    refresh: bool,
    query: String,
    scale: Option<ThinkingScale>,
}

impl PickerCopy {
    pub(super) fn capture(controls: &WorkspaceControls, query: &str, scale: Option<ThinkingScale>) -> Self {
        let cards = if scale.is_some() { Vec::new() } else {
            controls.actions.iter().filter_map(|(action, label)| match action {
                WorkspaceAction::Model(_, ModelAction::Choose(_) | ModelAction::Current(_))
                    if matches_query(label, query) => Some((label.clone(), matches!(action, WorkspaceAction::Model(_, ModelAction::Current(_))))),
                _ => None,
            }).collect()
        };
        Self { label: controls.model_label.clone().unwrap_or_default(), cards,
            refresh: controls.actions.iter().any(|(action, _)| matches!(action, WorkspaceAction::Model(_, ModelAction::Refresh))),
            query: query.to_owned(), scale }
    }

    pub(super) fn render(&self, palette: NativePalette) -> Div {
        // The outgoing pose keeps its finite glass but has no Button, focus,
        // SliderState or mutation handler. Only the destination delivers input.
        let choices = self.cards.iter().map(|(label, current)| model_card(label, palette, *current, false, true).into_any_element()).collect();
        let actions = self.refresh.then(|| model_action_layout(div()).flex().items_center()
            .when(palette == NativePalette::Contrast, |action| {
                let c = palette.colors();
                action.bg(rgb(c.panel)).border_1().border_color(rgb(c.border))
            })
            .text_color(if palette == NativePalette::Contrast { picker_ink(palette) } else { picker_muted(palette) })
            .child("刷新").into_any_element());
        picker(&self.label, palette, &self.query, choices, actions,
            self.scale.as_ref().map(|scale| ThinkingSlider::paint_copy(scale, palette)), true)
    }
}

fn model_card(label: &str, palette: NativePalette, current: bool, disabled: bool, raised: bool) -> Div {
    let c = palette.colors();
    let contrast = palette == NativePalette::Contrast;
    let face = model_card_layout(div()).flex().items_center()
        .when(contrast, |face| face.bg(rgb(if current { c.raised } else { c.panel })))
        .text_color(if disabled && !contrast { picker_muted(palette) } else { picker_ink(palette) })
        .child(model_card_content(label, palette, current));
    div().relative().w_full().min_w_0()
        .when(raised && !contrast, |row| row.child(surface(SurfaceLevel::Raised, MODEL_CARD_RADIUS)))
        .child(face)
}

fn picker(label: &str, palette: NativePalette, model_query: &str, choices: Vec<AnyElement>,
    actions: impl IntoIterator<Item = AnyElement>, slider: Option<SliderPaint>, raised: bool,
) -> Div {
    let mut lines = label.lines();
    let heading = lines.next().unwrap_or_default();
    let (title, command_hint) = heading.split_once(" · 命令提示：")
        .map_or((heading, None), |(title, hint)| (title, Some(hint)));
    let confirmed = slider.as_ref().and_then(|slider| slider.confirmed_level.as_deref());
    let (disabled, mut notices): (Vec<_>, Vec<_>) = lines.partition(|line| line.starts_with(DISABLED_MODEL));
    // The slider has its own confirmed readout. Keep any separate runtime
    // report, e.g. if that value is absent from the adjustable scale.
    notices.retain(|line| !line.strip_prefix("当前：").is_some_and(|level| Some(level) == confirmed));
    let disabled = disabled.into_iter().filter_map(|line| {
        let label = line.strip_prefix(DISABLED_MODEL)?;
        matches_query(label, model_query).then_some(label)
    }).collect::<Vec<_>>();
    let empty = choices.is_empty() && disabled.is_empty() && !model_query.is_empty();
    let muted = picker_muted(palette);
    div().min_w_0().w_full().flex().flex_col().gap(px(6.)).text_color(picker_ink(palette))
        .child(div().min_w_0().flex().items_center().justify_between().flex_wrap().gap_2()
            .child(div().min_w_0().text_size(px(16.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(title.to_owned()))
            .children(actions))
        .children(command_hint.map(|hint| div().min_w_0().truncate().text_color(muted)
            .child(format!("命令提示：{hint}"))))
        .children(notices.into_iter().map(|line| div().min_w_0().text_size(px(12.)).line_height(px(16.))
            .text_color(muted).child(line.to_owned())))
        .children(slider.map(|slider| slider.element))
        .child(div().min_w_0().flex().flex_col().gap(px(6.)).children(choices)
            .children(disabled.into_iter().map(|label| model_card(label, palette, false, true, raised)))
            .when(empty, |list| list.child(div().px_3().py_1().text_color(muted).child("暂无匹配项"))))
}

impl Body {
    pub(super) fn push(&mut self, action: WorkspaceAction, button: AnyElement) {
        match action {
            WorkspaceAction::Model(_, ModelAction::Close) => unreachable!("lifetime marker is not a drawer row"),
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

    pub(super) fn render(self, controls: &WorkspaceControls, clone_label: Option<&SharedString>, palette: NativePalette,
        interactive: bool, model_query: &str, slider: Option<SliderPaint>, presentation: &super::picker_motion::Presentation,
    ) -> Div {
        let Self { choices, model_actions, mode_actions, clone_actions, resume_rows, resume_cancel, history_recovery } = self;
        if !controls.picker_open() && mode_actions.is_empty() && clone_actions.is_empty()
            && resume_cancel.is_none() && history_recovery.is_empty() { return div(); }
        let c = palette.colors();
        let heading = |label: String| div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(label);
        let row = |buttons: Vec<AnyElement>| div().min_w_0().flex().flex_wrap().gap_2().children(buttons);
        // The host supplies the glass and the native scroll viewport.
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_2().p_2()
            .text_size(px(12.)).text_color(rgb(c.text));
        if !history_recovery.is_empty() {
            body = body.child(div().id("backend-history-recovery").min_w_0().flex().flex_col().gap_1()
                .child(div().child("历史读取失败 · 保留原页"))
                .child(row(history_recovery)));
        }
        if controls.picker_open() {
            let active = picker(controls.model_label.as_deref().unwrap_or("模型与思考等级"), palette,
                model_query, choices, model_actions, slider, true).id("backend-model-picker").key_context(MODEL_KEYS);
            body = body.child(presentation.render(active.into_any_element(), palette, !interactive));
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
