//! Slash command options inside the Composer's glass drawer.
//! InteractionPanel still owns the projection and emits the original workspace intents.
use super::{*, thinking_slider::SliderPaint};
use crate::controls::content_glass::{SurfaceLevel, surface};
use gpui::{AvailableSpace, Div, FontWeight, RenderOnce, Rgba, Role, Style, point, relative, size};
use std::ops::Range;

pub(crate) const RESUME_KEYS: &str = "PionResumeDrawer";
pub(crate) const MODEL_KEYS: &str = "PionModelDrawer";
pub(super) const MODEL_CARD_RADIUS: f32 = 10.;
const MODEL_CARD_HEIGHT: f32 = 50.;
const MODEL_CARD_GAP: f32 = 6.;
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
    rgb(if palette == NativePalette::Contrast { palette.colors().accent }
        else if palette.is_light() { 0x685548 } else { 0xe0cbb2 })
}

pub(super) fn model_card_layout<E: Styled>(element: E) -> E {
    element.w_full().min_w_0().h(px(MODEL_CARD_HEIGHT)).px(px(12.)).rounded(px(MODEL_CARD_RADIUS))
}

pub(super) fn model_action_layout<E: Styled>(element: E) -> E {
    element.h(px(28.)).px(px(10.)).rounded(px(8.)).text_size(px(12.)).line_height(px(12.))
}

pub(super) fn model_card_title(label: &str) -> &str {
    label.split_once('\0').map_or(label, |(title, _)| title)
}

pub(super) fn model_accessibility_label(label: &str) -> SharedString {
    label.replace('\0', " · ").into()
}

pub(super) fn model_card_content(label: &str, palette: NativePalette, current: bool) -> Div {
    div().w_full().min_w_0().flex().items_center().gap_2()
        .child(div().flex_1().min_w_0().text_left().truncate().text_size(px(15.)).line_height(px(18.))
            .font_weight(FontWeight::SEMIBOLD).child(model_card_title(label).to_owned()))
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
    let label = "海风 · Plus\0demo-provider/demo-id · api-a";
    assert!(matches_query(label, "demo-provider demo-id 海风 plus"));
    assert!(!matches_query(label, "demo-id missing"));
    assert_eq!(model_card_title(label), "海风 · Plus");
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
    clone_actions: Vec<AnyElement>,
    resume_rows: Vec<AnyElement>,
    resume_cancel: Option<AnyElement>,
    history_recovery: Vec<AnyElement>,
}

pub(super) type ModelCards = Rc<[(WorkspaceAction, SharedString)]>;

/// One full-height layout slot, like the sidebar row band. The native scroll
/// viewport clamps its offset before prepainting this slot; the picker aperture
/// has already applied the current page pose and inherited clip at that point.
pub(super) struct ModelBand<F> {
    cards: ModelCards,
    build: F,
}

impl<F> ModelBand<F>
where F: FnMut(&[(WorkspaceAction, SharedString)], &mut Window, &mut App) -> Vec<AnyElement> + 'static,
{
    pub(super) fn new(cards: ModelCards, build: F) -> Self { Self { cards, build } }
}

fn row_metrics(scale: f32) -> (f32, f32) {
    // GPUI snaps the explicit height and the flex gap independently.
    let snap = |logical: f32| (logical * scale - 0.5_f32).ceil();
    (snap(MODEL_CARD_HEIGHT), snap(MODEL_CARD_GAP))
}

fn visible_rows(count: usize, top: impl Fn(usize) -> Pixels, height: Pixels, clip: Bounds<Pixels>) -> Range<usize> {
    // Binary partition of the implicit slots; there is no per-row layout
    // placeholder and a clip covering only the gap admits no card.
    let partition = |before: &dyn Fn(usize) -> bool| {
        let (mut lo, mut hi) = (0, count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if before(mid) { lo = mid + 1; } else { hi = mid; }
        }
        lo
    };
    partition(&|i| top(i) + height <= clip.top())..partition(&|i| top(i) < clip.bottom())
}

impl<F> IntoElement for ModelBand<F>
where F: FnMut(&[(WorkspaceAction, SharedString)], &mut Window, &mut App) -> Vec<AnyElement> + 'static,
{
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl<F> Element for ModelBand<F>
where F: FnMut(&[(WorkspaceAction, SharedString)], &mut Window, &mut App) -> Vec<AnyElement> + 'static,
{
    type RequestLayoutState = LayoutId;
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, LayoutId) {
        let scale = window.scale_factor();
        let (card, gap) = row_metrics(scale);
        let count = self.cards.len();
        let height = (card * count as f32 + gap * count.saturating_sub(1) as f32) / scale;
        let layout = window.request_layout(Style {
            size: size(relative(1.).into(), px(height).into()), flex_shrink: 0., ..Style::default()
        }, [], cx);
        (layout, layout)
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, layout: &mut LayoutId, window: &mut Window, cx: &mut App) -> Self::PrepaintState {
        let scale = window.scale_factor();
        let (card, gap) = row_metrics(scale);
        let offset = window.pixel_snap(window.element_offset().y);
        // Start from the unscrolled device origin to avoid losing precision
        // from subtracting a large translated scroll coordinate.
        let origin = window.with_absolute_element_offset(point(px(0.), px(0.)), |window| window.layout_bounds(*layout));
        let device_top = (origin.top().as_f32() * scale).round();
        let row_y = |i| px((device_top + i as f32 * (card + gap)) / scale) + offset;
        let clip = window.content_mask().bounds;
        let height = px(card / scale);
        let visible = if height > px(0.) && clip.size.height.as_f32().is_finite()
            && clip.size.width.as_f32().is_finite() && !bounds.intersect(&clip).is_empty() {
            visible_rows(self.cards.len(), row_y, height, clip)
        } else { 0..0 };
        let mut children = (self.build)(&self.cards[visible.clone()], window, cx);
        for (i, child) in visible.zip(&mut children) {
            let position = point(bounds.left(), row_y(i));
            let dimensions = size(bounds.size.width, height);
            child.prepaint_as_root(position, dimensions.map(AvailableSpace::Definite), window, cx);
            #[cfg(all(test, target_os = "linux"))]
            super::picker_motion::headless_tests::record_model_layout(self.cards[i].0, Bounds::new(position, dimensions), cx);
        }
        children
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut LayoutId, children: &mut Self::PrepaintState, window: &mut Window, cx: &mut App) {
        for child in children { child.paint(window, cx); }
    }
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
        let choices = ModelBand::new(self.cards.clone(), move |rows, _, _| {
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
    div().relative().w_full().min_w_0()
        .when(!contrast, |row| row.child(surface(SurfaceLevel::Raised, MODEL_CARD_RADIUS)))
        .child(face)
}

fn picker(label: &str, palette: NativePalette, choices: AnyElement,
    actions: impl IntoIterator<Item = AnyElement>, slider: Option<SliderPaint>,
) -> Div {
    let (title, error) = label.split_once('\n').map_or((label, None), |(title, error)| (title, Some(error)));
    div().min_w_0().w_full().flex().flex_col().gap(px(PICKER_GAP)).text_color(picker_ink(palette))
        .child(div().min_w_0().h(px(PICKER_HEADING_HEIGHT)).flex_none().flex().items_center().gap_2()
            .child(div().min_w_0().truncate().text_size(px(16.)).line_height(px(22.))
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
            WorkspaceAction::ConfirmSlashMode(..) | WorkspaceAction::CancelSlashMode(..) => self.mode_actions.push(button),
            WorkspaceAction::Resume(_, ResumeAction::Choose(_)) => self.resume_rows.push(button),
            WorkspaceAction::Resume(_, ResumeAction::Cancel) => self.resume_cancel = Some(button),
            _ => unreachable!("only projected command actions belong in the command drawer"),
        }
    }

    pub(super) fn render(self, controls: &WorkspaceControls, clone_label: Option<&SharedString>, palette: NativePalette,
        interactive: bool, choices: Option<AnyElement>, slider: Option<SliderPaint>, presentation: &super::picker_motion::Presentation,
    ) -> Div {
        let Self { model_actions, mode_actions, clone_actions, resume_rows, resume_cancel, history_recovery } = self;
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
        body
    }
}
