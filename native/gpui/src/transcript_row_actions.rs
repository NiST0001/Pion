//! Action identity comes from the persisted user receipt, never from layout,
//! a live locator, or the message text.
use gpui::{App, Context, Div, WeakEntity, Window, div, prelude::*, px, rgb};
use gpui_base::Button;
use crate::{backend_chat::Selection, composer_view::MainView, controls::primary_activation};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind { Fork, Revert }
impl Kind {
    fn button_key(self) -> &'static str {
        match self { Self::Fork => "fork", Self::Revert => "revert" }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub epoch: u64,
    pub selection: Selection,
    pub history_revision: String,
    pub leaf: String,
    pub entry: String,
}

#[derive(Clone)]
pub(crate) struct Request { pub source: Source, pub kind: Kind }
impl gpui::EventEmitter<Request> for MainView {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Confirm { pub token: u64, pub kind: Kind }

pub(super) fn controls(source: Source, owner: WeakEntity<MainView>, forced: bool,
    current: impl Fn() -> bool + 'static + Clone) -> Div {
    let mut row = div().flex().gap_2().mt_1().justify_end();
    for (kind, label) in [(Kind::Fork, "分叉…"), (Kind::Revert, "撤销…")] {
        let event = Request { source: source.clone(), kind };
        let current = current.clone();
        let owner = owner.clone();
        let id = gpui::SharedString::from(format!("transcript-{}-{}", kind.button_key(), source.entry));
        let border = if forced { 0xffffff } else { 0x8b9eac };
        row = row.child(Button::new(id).accessibility_label(label).child(label)
            .px_2().h(px(24.)).text_size(px(12.)).border_1().rounded(px(5.))
            .border_color(rgb(border)).focus_visible(|style| style.border_color(rgb(0xffffff)))
            .on_click(move |click, window: &mut Window, cx: &mut App| {
                if !primary_activation(click) || !current() || !window.is_visible() || !window.is_window_active() { return; }
                cx.stop_propagation();
                let _ = owner.update(cx, |_, cx: &mut Context<MainView>| cx.emit(event.clone()));
            }));
    }
    row
}

pub(super) fn wire_id(value: &str) -> bool {
    !value.is_empty() && !value.contains('\0') && value.encode_utf16().count() <= 200
}
