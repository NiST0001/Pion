//! Route-owned disclosure pose. Only the host's admitted presentation time
//! advances it; the same sample sizes the glass, clips the detail and turns the arrow.
pub(super) use pion_ui::animation::Disclosure;

/// Available detail space after reserving the measured composer and header.
/// The flex minima remain authoritative across a same-frame editor resize.
#[derive(Clone, Copy)]
pub(crate) struct StatusSpace {
    pub(super) header: f32,
    pub(crate) detail: f32,
}

impl StatusSpace {
    pub(crate) fn new(header: f32, spare: f32) -> Self {
        Self { header, detail: spare.clamp(0., 84.) }
    }

    /// An ordinary session can show several rows or the selected run's fields.
    /// Like the Bot detail, it can only borrow space above the measured editor.
    pub(super) fn session(header: f32, spare: f32) -> Self {
        // One whole selectable row plus the glass cap clearance. Below this
        // size preserve the editor and expose the activity as a read-only header.
        let detail = if spare >= super::session_activity_view::ROW_HEIGHT + super::CAP_CLEARANCE {
            spare.min(192.)
        } else { 0. };
        Self { header, detail }
    }
}
