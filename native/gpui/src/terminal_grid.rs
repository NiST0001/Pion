//! Snapshot of an alacritty terminal grid, independent of any UI or PTY.
use alacritty_terminal::{index::Point, term::cell::Cell};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplayGrid {
    pub(crate) columns: usize,
    pub(crate) rows: Vec<Vec<Cell>>,
    pub(crate) cursor: Point,
}
