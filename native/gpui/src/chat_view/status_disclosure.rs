//! Route-owned disclosure pose. Only the host's admitted presentation time
//! advances it; the same sample sizes the glass, clips the detail and turns the arrow.
pub(super) use pion_ui::animation::Disclosure;

/// Measure once at full width; animate the visible height and the ink together.
pub(super) fn detail(id: impl Into<gpui::ElementId>, amount: f32, body: gpui::Div) -> gpui_base::MotionReveal {
    use gpui::{prelude::*, px};
    gpui_base::MotionReveal::new(id, amount, body.relative().top(px(-8. * (1. - amount)))
        .opacity(amount).into_any_element())
}

/// Available detail space after reserving the composer header and editor.
/// The flex minima remain authoritative across a same-frame editor resize.
#[derive(Clone, Copy)]
pub(crate) struct StatusSpace {
    pub(crate) header: f32,
    pub(crate) run_band: f32,
    pub(crate) detail: f32,
    /// Admission only: the space available if the picker replaces the draft row.
    pub(crate) picker_detail: f32,
}

impl StatusSpace {
    pub(crate) fn new(header: f32, spare: f32) -> Self {
        let detail = spare.clamp(0., 126.);
        Self { header, run_band: 0., detail, picker_detail: detail }
    }

    /// An ordinary session can show several rows or the selected run's fields.
    /// Like the Bot detail, it can only borrow space above the measured editor.
    pub(super) fn session(header: f32, spare: f32) -> Self {
        // One whole selectable row plus the glass cap clearance. Below this
        // size preserve the editor and expose the activity as a read-only header.
        let detail = if spare >= super::session_activity_view::ROW_HEIGHT + super::CAP_CLEARANCE {
            spare.min(288.)
        } else { 0. };
        Self { header, run_band: 0., detail, picker_detail: detail }
    }
}
