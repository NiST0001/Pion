//! `/resume` lists saved routes inside the status drawer; choosing a row uses sidebar navigation.
use gpui::SharedString;

use super::*;
use crate::backend_interactions::ResumeAction;

const LIMIT: usize = 64;
const BLOCKED: &str = "当前会话状态已变化 · 草稿已保留";

struct Origin {
    cwd: String,
    epoch: u64,
    editor: MediaContext,
}

impl Origin {
    fn matches(&self, cwd: &str, epoch: u64, revision: u64, selected: Option<&Selection>) -> bool {
        self.cwd == cwd && self.epoch == epoch && self.editor.selection.revision == revision
            && selected == Some(&self.editor.selection)
    }
}

struct Row {
    route: String,
    path: String,
    label: String,
}

struct Opening {
    origin: Origin,
    rows: Vec<Row>,
    truncated: bool,
}

#[derive(Default)]
pub(super) struct Picker {
    token: u64,
    opening: Option<Opening>,
}

fn saved_in(project: &str, cwd: &str, route: &str) -> bool {
    cwd == project && !route.starts_with("pending:")
}

impl Workspace {
    fn resume_origin_current(&self, origin: &Origin) -> bool {
        origin.matches(self.chat.cwd(), self.chat.epoch(), self.chat.selection_revision(), self.media_selection())
    }

    fn resume_navigation_clear(&self) -> bool {
        !self.slash_modes.busy() && !self.commands.pending() && !self.models.pending() && !self.chat.mutation_pending()
            && !self.media.is_busy() && !self.reference_preparing() && self.removed.is_none()
            && self.pending_jump.is_none() && !self.workbench_destination_pending()
    }

    pub(super) fn open_resume(&mut self, editor: MediaContext, content: &Entity<MainView>, cx: &mut App) -> Result<(), &'static str> {
        let origin = Origin { cwd: self.chat.cwd().to_owned(), epoch: self.chat.epoch(), editor };
        if !self.resume_origin_current(&origin) || !self.resume_navigation_clear() { return Err(BLOCKED); }
        if !self.chat.listed() { return Err("会话列表尚未就绪 · 草稿已保留"); }
        // Catalog rows have a persisted path, including drafts with an allocated route.
        let mut rows: Vec<_> = self.chat.pending_routes()
            .filter(|(cwd, _, route, _)| saved_in(&origin.cwd, cwd, route))
            .take(LIMIT + 1).map(|(_, path, route, label)| Row {
                route: route.to_owned(), path: path.to_owned(), label: label.to_owned(),
            }).collect();
        let truncated = rows.len() > LIMIT;
        rows.truncate(LIMIT);
        let token = self.resume_picker.token.checked_add(1).ok_or(BLOCKED)?;
        if !content.update(cx, |view, cx| view.open_command_drawer(&origin.editor.selection.route, cx)) {
            return Err(BLOCKED);
        }
        self.retire_inline_references(cx);
        self.retire_model_display();
        self.retire_slash_mode_display();
        self.resume_picker = Picker { token, opening: Some(Opening { origin, rows, truncated }) };
        Ok(())
    }

    pub(crate) fn retire_resume_drawer(&mut self) {
        self.dirty |= self.resume_picker.opening.take().is_some();
    }

    pub(super) fn project_resume_drawer(&self, route: &str, actions: &mut Vec<(WorkspaceAction, SharedString)>) -> Option<SharedString> {
        let opening = self.resume_picker.opening.as_ref().filter(|opening| self.active
            && opening.origin.editor.selection.route == route && self.resume_origin_current(&opening.origin))?;
        let token = self.resume_picker.token;
        actions.push((WorkspaceAction::Resume(token, ResumeAction::Cancel), "取消".into()));
        actions.extend(opening.rows.iter().enumerate().map(|(index, row)| {
            let current = if row.route == route { " · 当前会话" } else { "" };
            (WorkspaceAction::Resume(token, ResumeAction::Choose(index)),
                format!("{}{}\n{}", display_text(&row.label), current, display_text(&row.path)).into())
        }));
        let hint = if opening.rows.is_empty() { "当前项目暂无已保存会话".into() }
            else if opening.truncated { format!("仅显示前 {LIMIT} 条 · 其他会话可从侧栏选择") }
            else { "选择要打开的会话".into() };
        Some(format!("当前项目：{}\n{hint}", display_text(&opening.origin.cwd)).into())
    }

    pub(crate) fn cancel_resume_drawer(&mut self, content: &Entity<MainView>, window: &mut Window, cx: &mut App) -> bool {
        self.resume_drawer_action(self.resume_picker.token, ResumeAction::Cancel, content, window, cx)
    }

    pub(super) fn resume_drawer_action(&mut self, token: u64, action: ResumeAction, content: &Entity<MainView>,
        window: &mut Window, cx: &mut App,
    ) -> bool {
        if self.resume_picker.token != token || !self.active || !window.is_visible()
            || !content.read(cx).command_drawer_current(window, cx) { return false; }
        let Some(opening) = self.resume_picker.opening.as_ref() else { return false; };
        // An index belongs to the immutable opening, never the live catalog.
        if matches!(action, ResumeAction::Choose(index) if index >= opening.rows.len()) { return false; }
        let Some(opening) = self.resume_picker.opening.take() else { return false; };
        self.dirty = true; // Consume before navigating; duplicate actions are inert.
        let origin = opening.origin;
        let current = self.resume_origin_current(&origin);
        if let ResumeAction::Choose(index) = action {
            let row = &opening.rows[index];
            let admitted = current && self.resume_navigation_clear()
                && self.chat.pending_routes().any(|(cwd, path, route, _)|
                    saved_in(&origin.cwd, cwd, route) && route == row.route && path == row.path)
                && self.media_context(content, window, cx).as_ref() == Some(&origin.editor);
            if current { content.update(cx, |view, cx| view.focus_slash_mode_editor(&origin.editor.selection.route, window, cx)); }
            if admitted {
                // Same validated registration/history path as an ordinary sidebar click.
                // The original draft remains parked on its original route.
                self.select(Some(&row.route), cx);
            } else {
                self.command_notice = Some(BLOCKED.into());
            }
        } else if current {
            content.update(cx, |view, cx| view.focus_slash_mode_editor(&origin.editor.selection.route, window, cx));
        }
        true
    }
}

fn display_text(text: &str) -> String {
    // Display only. Admission always uses the original exact identity.
    text.chars().rev().take(160).collect::<Vec<_>>().into_iter().rev()
        .map(|ch| if ch.is_control() { ' ' } else { ch }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_rejects_a_return_to_the_same_route() {
        let selection = Selection { route: "local-draft:a".into(), revision: 1,
            target: pion_native_dev::conversation_state::ConversationTarget::new_session("/a".into()) };
        let draft = DraftReceipt { revision: 3, text: "/resume".into(), attachment_ids: Vec::new(), reference_ids: Vec::new() };
        let origin = Origin { cwd: "/a".into(), epoch: 1, editor: MediaContext { selection: selection.clone(), draft } };
        assert!(origin.matches("/a", 1, 1, Some(&selection)));
        let returned = Selection { revision: 3, ..selection };
        assert!(!origin.matches("/a", 1, 3, Some(&returned)));
    }

    #[test]
    fn saved_picker_excludes_foreign_and_pending_only_rows() {
        assert!(saved_in("/a", "/a", "session:/saved.jsonl\0id"));
        assert!(saved_in("/a", "/a", "local-draft:allocated")); // persisted-path input only
        assert!(!saved_in("/a", "/b", "session:/saved.jsonl\0id"));
        assert!(!saved_in("/a", "/a", "pending:/a\0/saved.jsonl\0id"));
    }
}
