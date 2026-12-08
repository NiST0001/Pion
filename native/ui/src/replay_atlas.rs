//! Physical-pixel layout and local byte charge for the transcript replay atlas.

/// One 8 B/px linear crop and two 4 B/px display snapshots.
const BYTES_PER_PIXEL: u64 = 16;
/// Combined byte ceiling for the three local crops.
pub const MAX_LOCAL_BYTES: u64 = 16 * 1024 * 1024;

/// Checks just the local crop budget, independent of Frost and full-frame images.
pub const fn fits_local_budget(bytes: u64) -> bool {
    bytes != 0 && bytes <= MAX_LOCAL_BYTES
}

/// Charges a nonempty atlas extent, including any unused columns in its bands.
pub fn local_bytes([width, height]: [u32; 2]) -> Option<u64> {
    let bytes = (u64::from(width) * u64::from(height)).checked_mul(BYTES_PER_PIXEL)?;
    fits_local_budget(bytes).then_some(bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayAtlas {
    pub size: [u32; 2],
    pub lower_y: Option<u32>,
    pub topbar_y: Option<u32>,
    pub bytes: u64,
}

impl ReplayAtlas {
    /// Packs Lower first, then Topbar, both left-aligned. An absent band takes
    /// no rows; a present band must have positive width and height. An empty,
    /// overflowing or over-budget atlas has no layout.
    pub fn new(lower: Option<[u32; 2]>, topbar: Option<[u32; 2]>) -> Option<Self> {
        if lower.is_some_and(|size| size.contains(&0)) || topbar.is_some_and(|size| size.contains(&0)) {
            return None;
        }
        let [lower_w, lower_h] = lower.unwrap_or([0, 0]);
        let [topbar_w, topbar_h] = topbar.unwrap_or([0, 0]);
        let size = [lower_w.max(topbar_w), lower_h.checked_add(topbar_h)?];
        Some(Self {
            size,
            lower_y: lower.map(|_| 0),
            topbar_y: topbar.map(|_| lower_h),
            bytes: local_bytes(size)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_keep_lower_then_topbar_and_charge_padding() {
        let lower = Some([20, 5]);
        let topbar = Some([30, 8]);
        let dual = ReplayAtlas::new(lower, topbar).unwrap();
        assert_eq!(dual.size, [30, 13]);
        assert_eq!((dual.lower_y, dual.topbar_y), (Some(0), Some(5)));
        assert_eq!(dual.bytes, 30 * 13 * 16);

        let lower_only = ReplayAtlas::new(lower, None).unwrap();
        assert_eq!(
            (lower_only.size, lower_only.lower_y, lower_only.topbar_y),
            ([20, 5], Some(0), None)
        );
        let topbar_only = ReplayAtlas::new(None, topbar).unwrap();
        assert_eq!(
            (topbar_only.size, topbar_only.lower_y, topbar_only.topbar_y),
            ([30, 8], None, Some(0))
        );
    }

    #[test]
    fn local_budget_includes_limit_and_combined_width_padding() {
        assert_eq!(local_bytes([1024, 1024]), Some(16_777_216));
        assert_eq!(local_bytes([1_048_577, 1]), None);
        let lower = Some([1024, 1023]);
        assert_eq!(ReplayAtlas::new(lower, Some([1, 1])).unwrap().bytes, 16_777_216);
        assert!(ReplayAtlas::new(lower, Some([1, 2])).is_none());
        assert!(ReplayAtlas::new(lower, None).is_some());
    }

    #[test]
    fn empty_degenerate_and_overflowing_extents_are_rejected() {
        assert!(ReplayAtlas::new(None, None).is_none());
        assert!(ReplayAtlas::new(Some([0, 2]), Some([1, 1])).is_none());
        assert!(ReplayAtlas::new(Some([1, 1]), Some([2, 0])).is_none());
        assert!(ReplayAtlas::new(Some([1, u32::MAX]), Some([1, 1])).is_none());
        assert_eq!(local_bytes([0, 1]), None);
        assert_eq!(local_bytes([u32::MAX, u32::MAX]), None);
    }
}
