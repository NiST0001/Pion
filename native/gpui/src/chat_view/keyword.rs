//! Match displayed UTF-8 text in the same order as the transcript selection leaves.
use super::{BackendHistory, ChatView, HistoryPlacement, Pixels, Rc, RefCell, TranscriptRows,
    history_rows::plain_user, native_markdown_blocks};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub order: u64,
    pub start: usize,
    pub end: usize,
}

#[derive(Default)]
pub(super) struct Marks {
    hits: Vec<Hit>,
    current: Option<usize>,
    pub line: Option<Pixels>,
}

impl Marks {
    pub fn active(&self) -> Option<Hit> { self.current.and_then(|i| self.hits.get(i).copied()) }

    pub fn leaf(&self, order: u64) -> &[Hit] {
        let start = self.hits.partition_point(|h| h.order < order);
        let end = self.hits.partition_point(|h| h.order <= order);
        &self.hits[start..end]
    }
}

pub(super) struct Search {
    query: Rc<str>,
    rows: TranscriptRows,
    scanned: usize,
    steps: isize,
    pub marks: Rc<RefCell<Marks>>,
}

impl Search {
    fn new(query: Rc<str>) -> Self {
        Self { query, rows: Default::default(), scanned: 0, steps: 0, marks: Default::default() }
    }

    pub fn caption(&self) -> Option<String> {
        if self.scanned < self.rows.len() { return None; }
        let marks = self.marks.borrow();
        Some(match marks.current {
            Some(i) => format!("{} / {}  ·  n ↓  Shift+N ↑", i + 1, marks.hits.len()),
            None => "未找到匹配项".into(),
        })
    }

    // Parsing is sliced across existing host frames. Reuse the unchanged prefix
    // (including its byte offsets) when a streamed answer replaces the tail.
    fn advance(&mut self, rows: &TranscriptRows) -> (bool, Option<usize>) {
        let mut marks = self.marks.borrow_mut();
        if !Rc::ptr_eq(&self.rows, rows) {
            let common = if Rc::ptr_eq(&self.rows.base, &rows.base) {
                self.scanned.min(rows.len().saturating_sub(1))
            } else {
                self.rows.iter().zip(rows.iter()).take(self.scanned)
                    .take_while(|(a, b)| a.same_body(b)).count()
            };
            let keep = marks.hits.partition_point(|h| (h.order >> 32) < common as u64);
            marks.hits.truncate(keep);
            self.scanned = common;
            self.rows = rows.clone();
        }
        let start = Instant::now();
        while self.scanned < rows.len() {
            let row = &rows[self.scanned];
            let mut order = (self.scanned as u64) << 32;
            let mut visit = |text: &str| {
                marks.hits.extend(text.match_indices(self.query.as_ref()).map(|(start, value)|
                    Hit { order, start, end: start + value.len() }));
                order += 1;
            };
            if plain_user(row) { visit(&row.text); }
            else if row.has_body() {
                native_markdown_blocks::visit_display_text(&row.text, row.tool_group.as_deref(), visit);
            }
            self.scanned += 1;
            if self.scanned < rows.len() && start.elapsed() >= Duration::from_millis(2) { return (true, None); }
        }
        if marks.hits.is_empty() {
            marks.current = None;
            self.steps = 0;
            return (false, None);
        }
        let seek = marks.current.is_none() || self.steps != 0;
        let current = marks.current.unwrap_or(0).min(marks.hits.len() - 1);
        let index = (current as isize + std::mem::take(&mut self.steps)).rem_euclid(marks.hits.len() as isize) as usize;
        if seek { marks.line = None; }
        marks.current = Some(index);
        (false, seek.then_some((marks.hits[index].order >> 32) as usize))
    }
}

impl ChatView {
    pub(crate) fn set_keyword(&mut self, query: Option<(Rc<str>, isize)>) -> bool {
        let Some((text, steps)) = query else {
            let Some(search) = self.keyword.take() else { return false; };
            // Cached off-screen entities can still own their last paint adapter.
            *search.marks.borrow_mut() = Marks::default();
            self.history_viewport.borrow_mut().placement.take_if(|p| matches!(p, HistoryPlacement::Keyword { .. }));
            return true;
        };
        if let Some(search) = &mut self.keyword && Rc::ptr_eq(&search.query, &text) {
            search.steps += steps;
            return steps != 0;
        }
        let mut search = Search::new(text);
        search.steps = steps;
        self.keyword = Some(search);
        true
    }

    pub(crate) fn advance_keyword(&mut self) -> bool {
        let Some(search) = &mut self.keyword else { return false; };
        let Some(backend) = self.backend.as_ref().filter(|b| b.history == BackendHistory::Ready) else { return false; };
        let (more, target) = search.advance(&backend.rows);
        if let Some(row) = target {
            self.queue_history_placement(&self.route.clone(), HistoryPlacement::Keyword { row, relative_y: None });
        }
        more
    }
}

#[test]
fn keyword_wraps_by_occurrence_and_tracks_visible_markdown() {
    use super::history_rows::content_row;
    let mut chat = ChatView::default();
    chat.set_route(false, "route");
    let user = content_row("🌱命中，命中", true);
    let mut reply = content_row("**命**中 [link](https://example.org/命中)\n\n```rs\n命中\n```", false);
    reply.render_key = Some(2);
    chat.set_backend_chat(false, "route", vec![user, reply], BackendHistory::Ready, String::new(), false);
    let query: Rc<str> = "命中".into();
    let step = |chat: &mut ChatView, steps| {
        chat.set_keyword(Some((query.clone(), steps)));
        while chat.advance_keyword() {}
        let marks = chat.keyword.as_ref().unwrap().marks.borrow();
        (marks.hits.len(), marks.active().map(|hit| (hit.order, hit.start)))
    };
    assert_eq!(step(&mut chat, 0), (4, Some((0, 4))));
    assert_eq!(step(&mut chat, 1), (4, Some((0, 13))));
    assert_eq!(step(&mut chat, 1), (4, Some((1 << 32, 0))));
    assert_eq!(step(&mut chat, 1), (4, Some(((1 << 32) + 1, 0))));
    assert_eq!(step(&mut chat, 1), (4, Some((0, 4))));
    assert_eq!(step(&mut chat, -1), (4, Some(((1 << 32) + 1, 0))));
    assert!(chat.patch_assistant_tail(2, "new 命中"));
    assert_eq!(step(&mut chat, 0), (3, Some((1 << 32, 4))));
    let marks = chat.keyword.as_ref().unwrap().marks.clone();
    assert!(chat.set_keyword(None));
    assert!(chat.history_viewport.borrow().placement.is_none());
    assert!(marks.borrow().hits.is_empty());
    assert!(chat.set_keyword(Some(("不存在".into(), 0))));
    while chat.advance_keyword() {}
    assert_eq!(chat.keyword.as_ref().unwrap().caption().as_deref(), Some("未找到匹配项"));
}
