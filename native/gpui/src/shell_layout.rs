pub const RAIL_WIDTH: f32 = 56.;
pub const SIDEBAR_WIDTH: f32 = 224.;
pub const INSPECTOR_WIDTH: f32 = 248.;
pub const MIN_CONTENT_WIDTH: f32 = 420.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellLayout {
    pub sidebar: bool,
    pub inspector: bool,
}

/// Prefer an explicitly opened inspector when only one side panel fits.
pub fn resolve(width: f32, sidebar: bool, inspector: bool) -> ShellLayout {
    let width = if width.is_finite() { width.max(0.) } else { 0. };
    let inspector = inspector && width >= RAIL_WIDTH + MIN_CONTENT_WIDTH + INSPECTOR_WIDTH;
    let available = width - if inspector { INSPECTOR_WIDTH } else { 0. };
    let sidebar = sidebar && available >= RAIL_WIDTH + MIN_CONTENT_WIDTH + SIDEBAR_WIDTH;
    ShellLayout { sidebar, inspector }
}

/// Keep the same editor entity while short windows yield space to the reading pane.
pub fn compact_composer(height: f32) -> bool { height.is_finite() && height < 700. }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_windows_compact_the_editor_without_changing_width_policy() {
        assert!(compact_composer(540.));
        assert!(!compact_composer(800.));
        assert!(!compact_composer(f32::NAN));
    }

    #[test]
    fn panels_yield_to_the_editor_before_overflowing() {
        assert_eq!(resolve(1240., true, true), ShellLayout { sidebar: true, inspector: true });
        assert_eq!(resolve(900., true, true), ShellLayout { sidebar: false, inspector: true });
        assert_eq!(resolve(720., true, true), ShellLayout { sidebar: true, inspector: false });
        assert_eq!(resolve(f32::NAN, true, true), ShellLayout { sidebar: false, inspector: false });
    }
}
