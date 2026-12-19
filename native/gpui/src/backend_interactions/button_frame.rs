//! Shared button styling and host-clock hover feedback for all panel surfaces.
use super::*;

pub(super) type HoverKey = (Key, Activation, &'static str, usize);

#[derive(Default)]
pub(super) struct Hover {
    pub(super) observed: Rc<Cell<bool>>,
    hovered: bool,
    pub(super) displayed: f32,
    fade: ScalarTransition,
}

impl Hover {
    pub(super) fn is_lit(&self) -> bool {
        self.hovered || self.observed.get() || self.displayed > 0.
    }

    pub(super) fn sample(&mut self, hovered: bool, now: f64, immediate: bool) -> bool {
        if immediate {
            self.hovered = hovered;
            self.displayed = if hovered { 1. } else { 0. };
            self.fade = ScalarTransition::new(self.displayed);
            return false;
        }
        if hovered != self.hovered {
            self.fade = ScalarTransition::new(self.displayed);
            self.fade.retarget(now, if hovered { 1. } else { 0. }, if hovered { 0.160 } else { 0.085 });
            self.hovered = hovered;
        }
        self.displayed = self.fade.sample(now);
        self.fade.active(now)
    }
}

pub(super) struct ButtonFrame<'a> {
    pub(super) previous: BTreeMap<HoverKey, Hover>,
    pub(super) current: &'a mut BTreeMap<HoverKey, Hover>,
    pub(super) palette: NativePalette,
    pub(super) now: f64,
    pub(super) immediate: bool,
    pub(super) active: bool,
    pub(super) surface: Surface,
    pub(super) command_generation: Option<u64>,
    pub(super) animating: bool,
    pub(super) panel: gpui::WeakEntity<InteractionPanel>,
}

impl ButtonFrame<'_> {
    // Share the host-clock transition with the model controls, which keep their
    // own foreground feedback and glass geometry.
    pub(super) fn button(&mut self, key: &Key, activation: Activation, id: &'static str, slot: usize,
        label: impl Into<SharedString>, disabled: bool) -> Button {
        let c = self.palette.colors();
        let high_contrast = self.palette == NativePalette::Contrast;
        let label = label.into();
        let queue = matches!(self.surface, Surface::Queue(_));
        let model_card = id == "backend-model-option";
        let model_action = id == "backend-model-action";
        let model_glass = (model_card || model_action) && !high_contrast;
        let ink = if model_glass {
            if model_card { command_drawer::picker_ink(self.palette) } else { command_drawer::picker_muted(self.palette) }
        } else { rgb(c.text) };
        let focus = if model_glass { command_drawer::picker_mark(self.palette) } else { rgb(c.accent) };
        let base = if high_contrast { rgb(c.panel) } else { gpui::rgba(0) };
        // Permission and question actions share the measured request panel.
        let card_control = matches!(id, "interaction-toggle" | "deny" | "allow-once" | "choose-option"
            | "return-options" | "confirm-yes" | "confirm-no" | "submit-answer" | "cancel-answer");
        let radius = if matches!(self.surface, Surface::Command(_)) { 16. } else { 8. };
        // The outer model row keeps its layout ID. Only the Button's input
        // state is renewed, so an old press cannot release into a new token.
        let input_id = self.command_generation.filter(|_| model_card || model_action)
            .map_or_else(|| ElementId::from(id), |generation| ElementId::from((id, generation)));
        let accessible_label = if model_card { command_drawer::model_accessibility_label(&label) } else { label.clone() };
        let mut button = Button::new(input_id).accessibility_label(accessible_label)
            .h(px(32.)).px_3().rounded(px(radius)).border_0()
            .when(high_contrast, |button| button.border_1().border_color(rgb(c.border)))
            .bg(base).text_color(ink)
            .text_size(px(12.)).focus_visible(move |style| style.border_1().border_color(focus).underline())
            // Pending model rows keep their base ink and geometry. Only their
            // interaction and hover feedback are retired.
            .styles(|styles| styles.disabled(|style| style.opacity(if high_contrast || model_glass { 1. } else { 0.45 })))
            .disabled(disabled);
        button = if id == "backend-resume-choice" {
            let (name, path) = label.split_once('\n').unwrap_or((&*label, ""));
            button.w_full().min_w_0().h(px(40.)).child(div().min_w_0().w_full().flex().flex_col().items_start()
                .child(div().w_full().truncate().child(name.to_owned()))
                .child(div().w_full().truncate().text_color(rgb(c.muted)).child(path.to_owned())))
        } else if card_control {
            let title = id == "interaction-toggle";
            let emphasized = matches!(id, "allow-once" | "submit-answer" | "confirm-yes")
                || id == "choose-option" && label.starts_with('●');
            button.w_full().min_w_0().h_auto().min_h(px(40.)).py(px(6.)).justify_start().whitespace_normal()
                .text_size(px(if title { 21. } else { 18. })).line_height(px(if title { 29. } else { 26. }))
                .when(!high_contrast && emphasized, |b| b.text_color(rgb(c.accent)))
                .child(div().w_full().min_w_0().whitespace_normal().child(label))
        } else if model_card {
            command_drawer::model_card_layout(button)
        } else if model_action {
            command_drawer::model_action_layout(button).child(label)
        } else {
            button.child(label)
        };
        let surface = |button: Button, lift: f32| {
            if high_contrast || model_card || (lift == 0. && (id == "interaction-toggle" || model_action)) { return button; }
            if card_control {
                button.relative().child(SurfaceLevel::RequestRaised.button(radius, lift))
            } else {
                // Queue actions sit above the Composer, outside its replayed body.
                button.relative().child(crate::controls::content_glass::selection_card(radius, lift, queue))
            }
        };
        if disabled || !self.active { return surface(button, 0.); }
        button = button.cursor_pointer();
        if self.immediate || high_contrast {
            return surface(button, 0.).hover(|style| style.underline());
        }
        let key = (key.clone(), activation, id, slot);
        let mut state = self.previous.remove(&key).unwrap_or_default();
        self.animating |= state.sample(state.observed.get(), self.now, false);
        let button = surface(button, state.displayed);
        let observed = state.observed.clone();
        let panel = self.panel.clone();
        self.current.insert(key, state);
        button.on_hover(move |hovered, _, cx| {
            if observed.replace(*hovered) != *hovered {
                let _ = panel.update(cx, |_, cx| cx.notify());
            }
        })
    }
}
