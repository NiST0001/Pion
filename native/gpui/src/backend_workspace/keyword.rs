//! Local command. Fill gaps in the selected transcript through its normal history owner.
use super::{DraftReceipt, HistoryAction, Rc, Workspace};

pub(super) struct Request {
    pub(super) selection: u64,
    pub(super) text: Rc<str>,
    pub(super) steps: isize,
    pub(super) ready: bool,
    page: Option<u64>,
}

fn query<'a>(argument: &'a str, draft: &DraftReceipt) -> Result<&'a str, &'static str> {
    if argument.is_empty() || draft.text.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
        || !draft.attachment_ids.is_empty() || !draft.reference_ids.is_empty() {
        return Err("用法：/keyword 关键词（单行，无附件）。草稿已保留。");
    }
    Ok(argument)
}

impl Workspace {
    pub(super) fn start_keyword(&mut self, argument: &str, draft: &DraftReceipt) -> Result<&'static str, &'static str> {
        let text = query(argument, draft)?;
        self.cancel_keyword();
        self.reading.cancel_restore(&mut self.chat);
        self.footer_latest = None;
        self.placement = None;
        self.keyword = Some(Request { selection: self.chat.selection_revision(), text: text.into(),
            steps: 0, ready: false, page: None });
        Ok("")
    }

    pub(crate) fn searching(&self) -> bool {
        self.keyword.as_ref().is_some_and(|q| q.selection == self.chat.selection_revision())
    }

    pub(crate) fn step_keyword(&mut self, previous: bool) {
        if let Some(request) = &mut self.keyword {
            request.steps += if previous { -1 } else { 1 };
            self.dirty = true;
        }
    }

    pub(crate) fn cancel_keyword(&mut self) -> bool {
        let Some(request) = self.keyword.take() else { return false; };
        if let Some(ticket) = request.page { self.chat.retire_history_page(ticket); }
        self.dirty = true;
        true
    }

    pub(super) fn finish_keyword_page(&mut self, ticket: u64, accepted: bool) {
        if let Some(request) = self.keyword.as_mut().filter(|q| q.page == Some(ticket)) {
            request.page = None;
            if !accepted { self.cancel_keyword(); }
        }
    }

    pub(super) fn advance_keyword(&mut self, visible: bool) -> bool {
        let Some(request) = &mut self.keyword else { return false; };
        if !visible || request.selection != self.chat.selection_revision() { return self.cancel_keyword(); }
        if request.page.is_some() { return false; }
        let action = match self.chat.history() {
            Some(h) if h.pending() => return false,
            Some(h) if h.error().is_some() || h.needs_source_refresh() || !h.loaded() => {
                self.command_notice = Some("会话历史尚未完整载入，请重试搜索。".into());
                return self.cancel_keyword();
            }
            // Windowed reads merge adjacent physical pages, including previously
            // visited disjoint runs. No user landmark is needed for a tool-only page.
            Some(h) if h.can_older() => HistoryAction::Older,
            Some(h) if h.can_newer() => HistoryAction::Newer,
            _ => return !std::mem::replace(&mut request.ready, true),
        };
        match self.chat.read_history(action, None) {
            Ok(ticket) => {
                request.page = Some(ticket);
                request.ready = false;
            }
            Err(_) => {
                self.command_notice = Some("会话历史读取失败，请重试搜索。".into());
                self.cancel_keyword();
            }
        }
        true
    }
}

#[test]
fn keyword_keeps_spaces_and_rejects_empty_multiline_or_media() {
    let mut draft = DraftReceipt { revision: 1, text: "/keyword A 中".into(), attachment_ids: vec![], reference_ids: vec![] };
    assert_eq!(query("A 中", &draft), Ok("A 中"));
    assert!(query("", &draft).is_err());
    draft.reference_ids.push("file".into());
    assert!(query("A 中", &draft).is_err());
    draft.reference_ids.clear();
    draft.text.push('\n');
    assert!(query("A 中", &draft).is_err());
}
