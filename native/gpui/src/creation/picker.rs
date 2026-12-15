//! Project paths and asset imports share the window's file chooser and shutdown receipt.
use super::*;
use crate::system::file_picker::{Picker, PickerOutcome, wait_for_selection};
use std::path::PathBuf;

pub(super) struct CreationPicker(pub(super) Picker);
impl gpui::Global for CreationPicker {}

impl CreationPanel {
    pub(crate) fn install_asset_picker(picker: Picker, cx: &mut App) {
        cx.set_global(CreationPicker(picker));
    }

    pub(super) fn receive_paths(
        picker: Picker, id: u64, field: &'static str, editor: gpui::EntityId,
        window: &mut Window, cx: &mut Context<Self>,
        selected: impl FnOnce(&mut Self, &[PathBuf], &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let Some(outcome) = wait_for_selection(&picker, id).await else { return; };
            let _ = this.update_in(cx, |this, window, cx| {
                // The portal temporarily owns focus; match the original editor instead.
                let current = this.fields.get(field).map(|input| input.entity_id())
                    .or_else(|| this.bodies.get(field).map(|input| input.entity_id()));
                if current != Some(editor) { return; }
                match outcome {
                    PickerOutcome::Selected(paths) => selected(this, &paths, window, cx),
                    PickerOutcome::Unknown(message) => this.error = Some(message),
                    PickerOutcome::Cancelled => {}
                }
                cx.notify();
            });
        }).detach();
    }
}
