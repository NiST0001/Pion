//! Private G1 Git review projection. Conflict previews bind the selected file
//! to the exact status source; only the shared confirmation emits a write.
//! The editor is local: confirmation freezes its bytes, and pending retains
//! the draft without retaining the retired review's write authority.
use crate::scroll::SmoothViewport;
use super::{Diff, DiffLine, FileRow, GitPanel, Source, Status, panel_style, relative};
use crate::{activation::primary_activation,
    agent_wire::git_conflict_path, theme::NativePalette};
use gpui::{ClickEvent, Context, Div, ElementId, Entity, EntityInputHandler, Focusable, FontWeight,
    Rgba, ScrollHandle, Subscription, Window, div, prelude::*, px, relative as fraction, rgb, rgba};
use gpui_base::{Button, input::{InputAccessibility, InputBase, InputEditorStyle, InputEvent, Textarea, TextareaState}};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group { Conflict, Unstaged, Staged }

impl Group {
    const ALL: [Self; 3] = [Self::Conflict, Self::Unstaged, Self::Staged];
    fn label(self) -> &'static str {
        match self { Self::Conflict => "冲突", Self::Unstaged => "未暂存", Self::Staged => "已暂存" }
    }
    fn includes(self, f: &FileRow) -> bool {
        match self { Self::Conflict => f.conflicted, Self::Unstaged => !f.conflicted && f.unstaged,
            Self::Staged => !f.conflicted && f.staged }
    }
    fn scope(self) -> Option<&'static str> {
        match self { Self::Conflict => None, Self::Unstaged => Some("unstaged"), Self::Staged => Some("staged") }
    }
}

#[derive(PartialEq, Eq)]
struct SelectedFile { group: Group, path: String, side: Option<&'static str> }

#[derive(Deserialize)]
struct ConflictStages { base: bool, ours: bool, theirs: bool }

#[derive(Clone, Copy, Deserialize)]
enum StageMode {
    #[serde(rename = "100644")] Regular,
    #[serde(rename = "100755")] Executable,
    #[serde(rename = "120000")] Symlink,
    #[serde(rename = "160000")] Gitlink,
    #[serde(rename = "unsupported")] Unsupported,
}

#[derive(Deserialize)]
struct StageModes { base: Option<StageMode>, ours: Option<StageMode>, theirs: Option<StageMode> }

#[derive(Deserialize)]
struct ConflictContent {
    path: String,
    binary: bool,
    base: Option<String>,
    ours: Option<String>,
    theirs: Option<String>,
    working: Option<String>,
    truncated: bool,
    stages: ConflictStages,
    #[serde(rename = "stageModes")]
    stage_modes: StageModes,
    #[serde(rename = "reviewReceipt")]
    review_receipt: Option<String>,
}
impl ConflictContent {
    fn parse(value: Value) -> Option<Self> {
        // Distinguish protocol nulls (no text for this side) from omitted or malformed fields.
        if !["base", "ours", "theirs", "working", "reviewReceipt"].iter().all(|key| value.get(*key).is_some())
            || !["base", "ours", "theirs"].iter().all(|key| value.get("stageModes").and_then(|modes| modes.get(*key)).is_some()) {
            return None;
        }
        let conflict = serde_json::from_value::<Self>(value).ok()?;
        let stages = &conflict.stages;
        let modes = &conflict.stage_modes;
        if !(stages.base || stages.ours || stages.theirs)
            || stages.base != modes.base.is_some() || stages.ours != modes.ours.is_some() || stages.theirs != modes.theirs.is_some()
            || (!conflict.can_choose_side() && !conflict.binary)
            || [(stages.base, &conflict.base), (stages.ours, &conflict.ours), (stages.theirs, &conflict.theirs)]
                .into_iter().any(|(present, body)| (!present && body.is_some())
                    || (present && body.is_none() && !conflict.binary && !conflict.truncated))
            || conflict.review_receipt.is_some() && (!conflict.can_choose_side() || conflict.binary || conflict.truncated || conflict.working.is_none()) {
            return None;
        }
        let fields = [&conflict.base, &conflict.ours, &conflict.theirs, &conflict.working];
        let valid = fields.into_iter().all(|field| field.is_none() || !conflict.binary);
        valid.then_some(conflict)
    }
    fn can_choose_side(&self) -> bool {
        [self.stage_modes.base, self.stage_modes.ours, self.stage_modes.theirs].into_iter().flatten()
            .all(|mode| matches!(mode, StageMode::Regular | StageMode::Executable))
    }
    fn can_edit(&self) -> bool { self.can_choose_side() && self.review_receipt.is_some() }
}

struct ViewedConflict { source: Source, content: ConflictContent }
// Display only while a preview is reread. Write actions still use the current receipt.
enum RetainedPreview { Diff(Diff), Conflict(ViewedConflict) }

pub(super) struct ConflictEditor {
    path: String,
    input: Entity<TextareaState>,
    _subscription: Subscription,
}

fn conflict_editor_style(palette: NativePalette) -> InputEditorStyle {
    InputEditorStyle {
        foreground: review_ink(palette, false).into(),
        muted_foreground: review_ink(palette, true).into(),
        selection: panel_style::highlight(palette, 0.35),
        caret: review_ink(palette, false).into(),
        ..Default::default()
    }
}

#[derive(Clone, Copy)]
enum Resolution { Ours, Theirs, Content }
impl Resolution {
    fn wire(self) -> &'static str {
        match self { Self::Ours => "ours", Self::Theirs => "theirs", Self::Content => "content" }
    }
}

fn confirm_args(mut args: Value) -> Value {
    args["confirmed"] = json!(true);
    args["sideEffectsConfirmed"] = json!(true);
    args
}

fn conflict_receipt(value: &Value) -> Option<Option<bool>> {
    if value["refreshRequired"] != true { return None; }
    match value["outcome"].as_str()? {
        "completed" => value["changed"].as_bool().map(Some),
        "completed-review-unavailable" if value.get("changed").is_some_and(Value::is_null) => Some(None),
        _ => None,
    }
}

pub(super) fn conflict_write(operation: &str) -> bool {
    matches!(operation, "resolveConflict" | "continueOperation" | "abortOperation")
}

fn conflict_operation(status: &Status) -> Option<&str> {
    status.operation.as_deref().filter(|op| matches!(*op, "merge" | "rebase" | "cherry-pick" | "revert"))
}

fn operation_allowed(status: &Status, operation: &str) -> bool {
    // Status.mutations_enabled is for ordinary stage/commit, which are disabled
    // during conflict operations. The host checks live write policy on admission.
    !status.truncated && conflict_operation(status).is_some()
        && match operation {
            "continueOperation" => !status.files.iter().any(|file| file.conflicted),
            "abortOperation" => true,
            _ => false,
        }
}

#[derive(Default)]
pub(super) struct ReviewView {
    feedback_incarnation: u64,
    file: Option<SelectedFile>,
    conflict: Option<ViewedConflict>,
    editor: Option<ConflictEditor>,
    pub(super) pending_edit: Option<ConflictEditor>,
    retained_preview: Option<RetainedPreview>,
    collapsed: BTreeSet<(Group, String)>,
    tree_scroll: ScrollHandle,
    diff_scroll: ScrollHandle,
    pub(super) scroll: ScrollHandle,
    confirm_focus: Option<gpui::FocusHandle>,
    pub(super) worktrees_open: bool,
    pub(super) creating_branch: bool,
}

impl ReviewView {
    pub(super) fn editing(&self) -> bool { self.editor.is_some() }

    pub(super) fn clear(&mut self) {
        self.feedback_incarnation = self.feedback_incarnation.wrapping_add(1);
        self.file = None;
        self.clear_conflict();
        self.retained_preview = None;
        self.pending_edit = None;
        self.collapsed.clear();
        self.tree_scroll.set_offset(Default::default());
        self.diff_scroll.set_offset(Default::default());
        self.confirm_focus = None;
    }
    fn clear_conflict(&mut self) {
        self.conflict = None;
        self.editor = None;
    }
    fn select_file(&mut self, file: SelectedFile) {
        self.feedback_incarnation = self.feedback_incarnation.wrapping_add(1);
        self.clear_conflict();
        self.file = Some(file);
    }
    pub(super) fn take_conflict_editor(&mut self, cx: &mut Context<GitPanel>) -> Option<ConflictEditor> {
        let editor = self.editor.take()?;
        editor.input.update(cx, |input, cx| input.set_readonly(true, cx));
        Some(editor)
    }
    pub(super) fn style_editor(&self, palette: NativePalette, cx: &mut Context<GitPanel>) {
        if let Some(editor) = &self.editor {
            editor.input.update(cx, |input, _| input.set_editor_style(conflict_editor_style(palette)));
        }
    }
    fn expects_conflict(&self, status: &Status, path: &str) -> bool {
        git_conflict_path(path)
            && self.file.as_ref().is_some_and(|file| file.group == Group::Conflict && file.side.is_none() && file.path == path)
            && status.files.iter().any(|file| file.conflicted && file.path == path)
    }
    fn accepts_conflict(&self, status: &Status, args: &Value, source: &Source, path: &str) -> bool {
        source.matches_status(status) && source.matches_args(args) && args["path"] == path
            && self.expects_conflict(status, path)
    }
    fn matching_conflict(&self, status: &Status, path: &str) -> Option<&ConflictContent> {
        self.conflict_for(self.conflict.as_ref()?, status, path)
    }
    fn displayed_conflict(&self, status: &Status, path: &str) -> Option<&ConflictContent> {
        self.matching_conflict(status, path).or_else(|| match &self.retained_preview {
            Some(RetainedPreview::Conflict(view)) => self.conflict_for(view, status, path),
            _ => None,
        })
    }
    fn conflict_for<'a>(&self, view: &'a ViewedConflict, status: &Status, path: &str) -> Option<&'a ConflictContent> {
        (view.source.matches_status(status) && view.content.path == path && self.expects_conflict(status, path))
            .then_some(&view.content)
    }
    fn retained_diff(&self) -> Option<&Diff> {
        match &self.retained_preview {
            Some(RetainedPreview::Diff(diff)) if self.expects(diff) => Some(diff),
            _ => None,
        }
    }
    pub(super) fn finish_preview_read(&mut self) {
        if matches!(self.retained_preview.take(), Some(RetainedPreview::Diff(_))) {
            self.diff_scroll.set_offset(Default::default());
        }
    }
    pub(super) fn reset_scope(&mut self) {
        self.worktrees_open = false;
        self.creating_branch = false;
        self.scroll.set_offset(Default::default());
    }
    pub(super) fn expects(&self, d: &Diff) -> bool {
        self.file.as_ref().is_some_and(|f| f.path == d.path && f.side == Some(d.scope.as_str()))
    }
}

enum TreeRow<'a> {
    Directory { depth: usize, path: &'a str, name: &'a str, open: bool },
    File { depth: usize, name: &'a str, file: &'a FileRow },
}

// The projected tree is display only. Compact deep tails keep indentation bounded;
// the leaf always retains the exact repository path supplied by the host.
fn tree_rows<'a>(files: &[&'a FileRow], group: Group, collapsed: &BTreeSet<(Group, String)>) -> Vec<TreeRow<'a>> {
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    'files: for &file in files {
        let mut start = 0;
        let mut depth = 0;
        if relative(&file.path) {
            for (level, (slash, _)) in file.path.match_indices('/').take(7).enumerate() {
                let path = &file.path[..slash];
                let open = !collapsed.contains(&(group, path.to_owned()));
                if seen.insert(path) {
                    rows.push(TreeRow::Directory { depth, path, name: &file.path[start..slash], open });
                }
                if !open { continue 'files; }
                depth = level + 1;
                start = slash + 1;
            }
        }
        rows.push(TreeRow::File { depth, name: &file.path[start..], file });
    }
    rows
}

fn kind_label(kind: &str) -> &str {
    match kind {
        "modified" => "修改", "added" => "新增", "deleted" => "删除", "renamed" => "重命名",
        "untracked" => "未跟踪", "conflicted" => "冲突", "type-changed" => "类型变更", _ => kind,
    }
}

fn operation_label(operation: &str) -> &str {
    match operation { "merge" => "合并", "rebase" => "变基", "cherry-pick" => "拣选", "revert" => "反做", _ => operation }
}

pub(super) fn review_ink(palette: NativePalette, muted: bool) -> Rgba {
    rgb(match (palette == NativePalette::Contrast, palette.is_light(), muted) {
        (true, _, false) => palette.colors().text,
        (true, _, true) => palette.colors().muted,
        (false, true, false) => 0x302b26,
        (false, true, true) => 0x655d55,
        (false, false, false) => 0xf1e9df,
        (false, false, true) => 0xc6baac,
    })
}

pub(super) fn actions() -> Div {
    div().flex().flex_wrap().flex_none().items_center().gap(px(8.)).min_w_0()
}

pub(super) fn stack() -> Div {
    div().p(px(14.)).min_w_0().flex().flex_col().gap(px(10.)).flex_shrink_0().text_size(px(16.))
}

fn title(label: impl Into<gpui::SharedString>) -> Div {
    let label: gpui::SharedString = label.into();
    div().min_w_0().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(label)
}

pub(super) fn write_label(operation: &str) -> &str {
    match operation { "stage" => "暂存", "unstage" => "取消暂存", "discard" => "丢弃未暂存更改", _ => operation }
}

fn change_line(line: &DiffLine) -> bool { matches!(line.kind.as_str(), "add" | "delete") }

fn hunk_header(d: &Diff, index: usize) -> bool {
    let line = &d.lines[index];
    line.kind == "meta" && (index == 0 || d.lines[index - 1].hunk_id != line.hunk_id)
}

pub(super) fn unique_line_keys(d: &Diff) -> bool {
    let mut ids = BTreeSet::new();
    let mut hunks = BTreeSet::new();
    d.lines.iter().enumerate().all(|(i, line)| {
        ids.insert(&line.id) && (!hunk_header(d, i) || hunks.insert(&line.hunk_id))
    })
}

pub(super) fn valid_selection(d: &Diff, hunk: Option<&str>, lines: &BTreeSet<String>) -> bool {
    if let Some(hunk) = hunk {
        d.lines.iter().any(|line| line.hunk_id == hunk && change_line(line))
    } else {
        !lines.is_empty() && lines.iter().all(|id| d.lines.iter().any(|line| line.id == *id && change_line(line)))
    }
}

impl GitPanel {
    pub(super) fn review_ready(&self) -> bool {
        self.ready() && self.dock.is_none_or(|(review, _)| review)
    }

    pub(super) fn review_rule(&self) -> Div {
        div().w_full().h(px(1.)).flex_none().bg(if self.palette == NativePalette::Contrast {
            rgb(self.palette.colors().border)
        } else if self.palette.is_light() { rgba(0x53473c38) } else { rgba(0xe9e2d93a) })
    }

    pub(super) fn review_card(&self, cx: &mut Context<Self>) -> Div {
        panel_style::raised(stack(), self.palette, self.palette.colors().surface, 15., cx)
    }

    pub(super) fn review_button(
        &self, id: impl Into<ElementId>, label: impl Into<gpui::SharedString>, disabled: bool,
        selected: bool, window: &mut Window, cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> panel_style::Projected<Button> {
        let label: gpui::SharedString = label.into();
        self.review_control(id, label.clone(), disabled, selected, window, cx, action).child(label)
    }

    fn review_control(
        &self, id: impl Into<ElementId>, label: impl Into<gpui::SharedString>, disabled: bool,
        selected: bool, window: &mut Window, cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> panel_style::Projected<Button> {
        let id: ElementId = id.into();
        let label: gpui::SharedString = label.into();
        let generation = self.generation;
        let palette = self.palette;
        let contrast = palette == NativePalette::Contrast;
        let disabled = disabled || !self.review_ready();
        let focus = review_ink(palette, false);
        let b = Button::new(id.clone()).accessibility_label(label)
            .disabled(disabled).tab_stop(!disabled).selected(selected)
            .h(px(34.)).min_w_0().px_2().rounded(px(10.)).border_0()
            .text_size(px(15.)).text_color(review_ink(palette, disabled))
            .focus_visible(move |s| s.border_1().border_color(focus).underline())
            .when(contrast, |b| b.border_1().border_color(rgb(palette.colors().border)))
            .when(selected, |b| b.font_weight(FontWeight::SEMIBOLD))
            .styles(move |styles| styles.disabled(|s| s.opacity(if contrast { 1. } else { 0.62 })))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if !disabled && primary_activation(event) && window.is_window_active() && window.is_visible()
                    && !cx.has_active_drag() && this.review_ready() && this.generation == generation
                    && !this.conflict_edit_composing(window, cx)
                { action(this, window, cx); }
            }));
        panel_style::panel_feedback(b, id, self.review.feedback_incarnation, !disabled, selected, palette, window, cx)
    }

    pub(super) fn publish_status(&mut self, status: Status, cx: &mut Context<Self>) {
        // A new status replaces the host's review receipts, even for the same path.
        // Retain the navigation, then acquire that file's new preview.
        let selected = self.review.file.take().filter(|f|
            status.files.iter().any(|row| row.path == f.path && f.group.includes(row)));
        let collapsed = std::mem::take(&mut self.review.collapsed);
        let offset = self.review.tree_scroll.offset();
        self.clear_review();
        self.review.collapsed = collapsed;
        self.review.tree_scroll.set_offset(offset);
        self.status = Some(status);
        self.notice = None;
        if self.review.worktrees_open {
            self.refresh.read_worktrees();
        }
        if let Some(file) = selected {
            self.select_review_file(file.group, &file.path, file.side, cx);
        }
    }

    fn select_review_file(&mut self, group: Group, path: &str, side: Option<&'static str>, cx: &mut Context<Self>) {
        let valid_path = if group == Group::Conflict { git_conflict_path(path) } else { relative(path) };
        if self.confirmation.is_some() || self.switch_proposal.is_some() || !self.review_ready() || !valid_path {
            return;
        }
        let Some(s) = &self.status else { return; };
        let Some(file) = s.files.iter().find(|f| f.path == path && group.includes(f)) else { return; };
        let next = SelectedFile { group, path: path.to_owned(), side };
        if self.review.file.as_ref() == Some(&next) { return; }
        match side {
            Some(scope) if (scope == "staged" && file.staged || scope == "unstaged" && file.unstaged)
                && (Some(scope) == group.scope() || group == Group::Conflict) => {},
            None if group == Group::Conflict => {},
            _ => return,
        }
        self.review.select_file(next);
        self.diff = None;
        self.selected_lines.clear();
        self.review.diff_scroll.set_offset(Default::default());
        self.changed(cx);
        if side.is_some() { self.read_review_diff(cx); }
        else { self.read_review_conflict(cx); }
    }

    fn read_review_diff(&mut self, cx: &mut Context<Self>) {
        let (Some(status), Some(file)) = (&self.status, &self.review.file) else { return; };
        let Some(scope) = file.side else { return; };
        let args = json!({"snapshotId":status.snapshot_id,"stamp":status.stamp,"revision":status.revision,
            "path":file.path,"scope":scope});
        if self.request("diff", args, cx) {
            self.review.retained_preview = self.diff.take().map(RetainedPreview::Diff);
            self.selected_lines.clear();
        }
    }

    fn read_review_conflict(&mut self, cx: &mut Context<Self>) {
        let (Some(status), Some(file)) = (&self.status, &self.review.file) else { return; };
        if !self.review.expects_conflict(status, &file.path) || self.review.editor.is_some() { return; }
        let mut args = status.source_args();
        args["path"] = json!(file.path);
        if self.request("readConflict", args, cx) {
            self.review.retained_preview = self.review.conflict.take().map(RetainedPreview::Conflict);
        }
    }

    pub(super) fn publish_conflict(&mut self, value: Value, args: &Value, source: Source) -> bool {
        let (Some(status), Some(content)) = (&self.status, ConflictContent::parse(value)) else { return false; };
        if !self.review.accepts_conflict(status, args, &source, &content.path) {
            return false;
        }
        self.review.conflict = Some(ViewedConflict { source, content });
        true
    }

    pub(super) fn conflict_edit_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.review.editor.as_ref().is_some_and(|editor|
            editor.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
    }

    fn open_conflict_editor(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.review_ready() || self.review.editor.is_some() { return; }
        let Some(conflict) = self.resolvable_conflict(path).filter(|conflict| conflict.can_edit()) else { return; };
        let seed = conflict.working.clone().unwrap_or_default();
        let palette = self.palette;
        let input = cx.new(|cx| {
            let mut input = crate::scroll::textarea(window, cx).default_value(seed).rows(7).submit_on_enter(false);
            input.set_editor_style(conflict_editor_style(palette));
            input.set_accessibility(InputAccessibility::new(Some(gpui::Role::TextInput))
                .with_label(Some("手动解决冲突内容".into())));
            input
        });
        let subscription = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && this.review.editor.as_ref().is_some_and(|e| e.input == input) {
                cx.notify();
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.refresh.invalidate();
        self.review.editor = Some(ConflictEditor { path: path.to_owned(), input, _subscription: subscription });
        self.changed(cx);
    }

    fn resolvable_conflict(&self, path: &str) -> Option<&ConflictContent> {
        let status = self.status.as_ref()?;
        if status.truncated { return None; }
        self.review.matching_conflict(status, path)
    }

    fn resolve_args(&self, path: &str, resolution: Resolution, content: Option<&str>) -> Option<Value> {
        let conflict = self.resolvable_conflict(path)?;
        match resolution {
            Resolution::Content if conflict.can_edit() && content.is_some() => {},
            Resolution::Ours | Resolution::Theirs if conflict.can_choose_side() && content.is_none() => {},
            _ => return None,
        }
        let mut args = self.status.as_ref()?.source_args();
        args["path"] = json!(path);
        args["strategy"] = json!(resolution.wire());
        args["content"] = json!(content);
        if matches!(resolution, Resolution::Content) {
            args["reviewReceipt"] = json!(conflict.review_receipt.as_deref()?);
        }
        Some(confirm_args(args))
    }

    fn conflict_editor_text(&self, path: &str, cx: &Context<Self>) -> Option<gpui::SharedString> {
        let editor = self.review.editor.as_ref().filter(|e| e.path == path)?;
        Some(editor.input.read(cx).value())
    }

    fn propose_resolve(&mut self, path: &str, resolution: Resolution, cx: &mut Context<Self>) {
        let content = matches!(resolution, Resolution::Content).then(|| self.conflict_editor_text(path, cx)).flatten();
        let Some(args) = self.resolve_args(path, resolution, content.as_deref()) else { return; };
        self.propose_conflict_write("resolveConflict", args, cx);
    }

    fn propose_operation(&mut self, operation: &str, cx: &mut Context<Self>) {
        let Some(status) = self.status.as_ref().filter(|s| operation_allowed(s, operation)) else { return; };
        self.propose_conflict_write(operation, confirm_args(status.source_args()), cx);
    }

    fn propose_conflict_write(&mut self, operation: &str, args: Value, cx: &mut Context<Self>) {
        if !self.review_ready() || self.confirmation.is_some() || self.switch_proposal.is_some() { return; }
        self.confirmation = Some((operation.into(), args));
        self.changed(cx);
    }

    pub(super) fn recheck_conflict_intent(&self, operation: &str, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(status) = &self.status else { return false; };
        if !self.review_ready() || self.selected_root() != Some(status.root.as_str()) || self.conflict_edit_composing(window, cx) {
            return false;
        }
        if operation != "resolveConflict" {
            return operation_allowed(status, operation) && *args == confirm_args(status.source_args());
        }
        let Some(path) = args["path"].as_str() else { return false; };
        let (strategy, content) = match args["strategy"].as_str() {
            Some("ours") => (Resolution::Ours, None),
            Some("theirs") => (Resolution::Theirs, None),
            Some("content") => (Resolution::Content, self.conflict_editor_text(path, cx)),
            _ => return false,
        };
        self.resolve_args(path, strategy, content.as_deref()).as_ref() == Some(args)
    }

    pub(super) fn receive_conflict_write(&mut self, operation: &str, value: &Value, error: bool) {
        if !error && operation == "resolveConflict"
            && value["outcome"] == "temporary-cleanup-unconfirmed"
            && value.get("changed").is_some_and(Value::is_null) && value["refreshRequired"] == true {
            self.notice = Some("未执行暂存，临时文件清理未确认。请检查冲突文件所在目录的 .pion-merge-* 条目并刷新，勿直接重试。");
            return;
        }
        let Some(changed) = (!error).then(|| conflict_receipt(value)).flatten() else {
            self.notice = Some("冲突操作失败或效果未知；请刷新核对，勿重复提交。");
            return;
        };
        self.review.pending_edit = None;
        self.effect_receipt = Some(match (operation, changed) {
            (_, None) => "Git 操作已完成，审查状态暂不可用；请显式刷新，勿重复提交。",
            ("resolveConflict", Some(true)) => "已应用冲突解决方案。",
            ("continueOperation", Some(true)) => "已执行继续；请查看刷新后的 Git 状态。",
            ("abortOperation", Some(true)) => "已执行中止；请查看刷新后的 Git 状态。",
            (_, Some(false)) => "Git 操作已完成，未观察到状态变化。",
            _ => "Git 操作已完成，请查看刷新后的状态。",
        }.into());
    }

    pub(super) fn review_workspace(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let s = self.status.as_ref()?;
        let muted = review_ink(self.palette, true);
        let mut body = div().w_full().flex().flex_col().flex_grow(1.).flex_shrink_0().gap(px(9.)).min_w_0();
        let conflict = s.files.iter().any(|file| file.conflicted);
        let operation = s.operation.as_deref().filter(|op| *op != "none");
        let branch = match (s.branch.as_deref(), s.head.as_deref()) {
            (Some(b), Some(_)) => format!("{b} · {} 个变更文件", s.total_files),
            (Some(b), None) => format!("{b} · 尚无提交 · {} 个变更文件", s.total_files),
            (None, Some(h)) => format!("游离 HEAD {h} · {} 个变更文件", s.total_files),
            (None, None) => format!("HEAD 尚无提交 · {} 个变更文件", s.total_files),
        };
        let mut summary = actions().justify_between().child(title(branch));
        if !s.files.is_empty() && let Some((added, deleted)) = s.files.iter().try_fold((0, 0), |(a, d), file|
            Some((a + file.additions?, d + file.deletions?)))
        {
            summary = summary.child(line_totals(self.palette, added, deleted));
        }
        body = body.child(self.review_card(cx).child(summary)
            .child(div().min_w_0().truncate().text_color(muted).child(s.root.clone())));
        if s.truncated {
            body = body.child(format!("文件列表已截断 · 显示 {} / {} · 只读", s.files.len(), s.total_files));
        } else if !s.mutations_enabled && operation.is_none() && !conflict {
            body = body.child("当前仓库为只读模式。");
        }
        if operation.is_some() || conflict {
            body = body.child(self.review_operation(s, conflict, window, cx));
        }
        if s.files.is_empty() {
            return Some(body.child(self.review_card(cx).child("当前工作树没有变更文件。")));
        }
        let tree = self.review_tree(s, window, cx);
        let detail = self.review_detail(s, window, cx);
        // Stretch both panes to the remaining height. Wrapped panes keep their own
        // minimum reading area; the page handles overflow on short docks.
        body = body.child(div().w_full().flex().flex_wrap().flex_grow(1.).flex_shrink_0().gap(px(8.)).min_w_0()
            .child(tree.w(px(218.)).max_w(fraction(1.)).flex_grow(1.))
            .children(detail.map(|detail| detail.w(px(320.)).max_w(fraction(1.)).flex_grow(3.))));
        let staged = s.files.iter().filter(|file| file.staged && !file.conflicted).count();
        if staged > 0 && s.mutations_enabled && !s.truncated {
            body = body.child(self.review_rule()).child(actions()
                .child(title(format!("提交 · {staged} 个暂存文件")))
                .child(panel_style::input(&self.message, self.palette, cx).w(px(220.)).max_w(fraction(1.)).flex_grow(1.))
                .child(self.review_button("review-propose-commit", "提交暂存区…", false, false,
                    window, cx, |this, window, cx| this.review_proposal(window, cx, |this, cx| this.propose("commit", None, cx)))));
        }
        Some(body)
    }

    fn review_tree(&self, s: &Status, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let muted = review_ink(self.palette, true);
        let mut list = div().id("review-file-tree").flex().flex_col().min_w_0().h(px(120.)).flex_shrink_0().flex_grow(1.)
            .smooth_y(window, cx, Some(&self.review.tree_scroll));
        for group in Group::ALL {
            let mut files: Vec<_> = s.files.iter().filter(|file| group.includes(file)).collect();
            if files.is_empty() { continue; }
            files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            list = list.child(div().flex_none().px_2().py_1().text_color(muted).font_weight(FontWeight::SEMIBOLD)
                .child(format!("{} · {}", group.label(), files.len())));
            for row in tree_rows(&files, group, &self.review.collapsed) {
                let (depth, item) = match row {
                    TreeRow::Directory { depth, path, name, open } => {
                        let key = (group, path.to_owned());
                        let b = self.review_control(format!("review-folder-{group:?}/{path}"),
                            format!("{}目录 {path}", if open { "收起" } else { "展开" }), false, false, window, cx,
                            move |this, _, cx| { if !this.review.collapsed.remove(&key) { this.review.collapsed.insert(key.clone()); } this.changed(cx); })
                            .aria_expanded(open).child(if open { "▾" } else { "▸" })
                            .child(div().flex_1().min_w_0().truncate().child(name.to_owned()));
                        (depth, b)
                    }
                    TreeRow::File { depth, name, file } => {
                        let path = file.path.clone();
                        let selected = self.review.file.as_ref().is_some_and(|f| f.group == group && f.path == path);
                        let b = self.review_control(format!("review-file-{group:?}/{path}"),
                            format!("{} · {} · {path}", group.label(), kind_label(&file.kind)),
                            if file.conflicted { !git_conflict_path(&path) } else { !relative(&path) }, selected, window, cx,
                            move |this, _, cx| this.select_review_file(group, &path, group.scope(), cx))
                            .aria_selected(selected).child(div().flex_1().min_w_0().truncate().child(name.escape_debug().to_string()))
                            .child(div().flex_none().text_color(muted).child(kind_label(&file.kind).to_owned()));
                        (depth, b)
                    }
                };
                list = list.child(div().pl(px(7. * depth as f32)).min_w_0().w_full().flex_none()
                    .child(item.w_full().justify_start().gap(px(6.)).overflow_hidden()));
            }
        }
        self.review_card(cx).child(title("变更文件")).child(self.review_rule()).child(list)
    }

    fn review_detail(&self, s: &Status, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let muted = review_ink(self.palette, true);
        let choice = self.review.file.as_ref()?;
        let file = s.files.iter().find(|row| row.path == choice.path && choice.group.includes(row))?;
        let mut card = self.review_card(cx).child(title(format!("{} · {}", choice.group.label(), kind_label(&file.kind))))
            .child(div().text_color(muted).child(file.path.escape_debug().to_string()));
        let mut file_bar = actions();
        if file.conflicted && choice.side.is_some() {
            let path = file.path.clone();
            file_bar = file_bar.child(self.review_button("review-side-conflict", "冲突各侧", false, false, window, cx,
                move |this, _, cx| this.select_review_file(Group::Conflict, &path, None, cx)));
        }
        for side in [Group::Unstaged, Group::Staged] {
            let enabled = if side == Group::Unstaged { file.unstaged } else { file.staged };
            if !enabled || (choice.group != Group::Conflict && !(file.staged && file.unstaged)) { continue; }
            let path = file.path.clone();
            let group = if file.conflicted { Group::Conflict } else { side };
            let active = choice.side == side.scope();
            file_bar = file_bar.child(self.review_button(format!("review-side-{side:?}"), side.label(), active,
                active, window, cx, move |this, _, cx| this.select_review_file(group, &path, side.scope(), cx))
                .aria_selected(active));
        }
        if file.conflicted && choice.side.is_none() {
            return Some(card.child(file_bar).child(self.review_rule()).child(self.review_conflict(s, &file.path, window, cx)));
        }
        for (op, enabled, label) in [
            ("stage", choice.side == Some("unstaged"), "暂存文件…"),
            ("discard", choice.side == Some("unstaged"), "丢弃文件更改…"),
            ("unstage", choice.side == Some("staged"), "取消暂存文件…"),
        ] {
            if !enabled || file.conflicted { continue; }
            let path = file.path.clone();
            file_bar = file_bar.child(self.review_button(format!("review-file-action-{op}"), label, !s.mutations_enabled || s.truncated,
                false, window, cx, move |this, window, cx| this.review_proposal(window, cx,
                    |this, cx| this.propose(op, Some(path.clone()), cx))));
        }
        let diff = self.diff.as_ref().or_else(|| self.review.retained_diff());
        if choice.side.is_some() {
            file_bar = file_bar.child(self.review_button("review-read-diff",
                "刷新差异", false, false,
                window, cx, |this, _, cx| this.read_review_diff(cx)));
        }
        card = card.child(file_bar);
        if let Some(d) = diff {
            let added = d.lines.iter().filter(|l| l.kind == "add").count();
            let deleted = d.lines.iter().filter(|l| l.kind == "delete").count();
            card = card.child(self.review_rule())
                .when(!d.binary && !d.truncated, |card| card.child(line_totals(self.palette, added as u64, deleted as u64)))
                .child(self.review_diff(s, d, window, cx));
        }
        Some(card)
    }

    fn review_operation(&self, status: &Status, has_conflicts: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut card = self.review_card(cx).child(title(match status.operation.as_deref() {
            Some(op) if op != "none" => format!("正在进行：{}", operation_label(op)),
            _ => "工作树有冲突".to_owned(),
        }));
        if has_conflicts {
            card = card.child("请先解决冲突。读取和检查各侧内容不会修改工作树。");
        }
        if conflict_operation(status).is_none() { return card; }
        if status.truncated { return card.child("状态未完整显示，继续和中止均停用。"); }
        card.child(actions()
            .child(self.review_button("review-continue-operation", "继续当前操作…", !operation_allowed(status, "continueOperation"),
                false, window, cx, |this, window, cx| this.review_proposal(window, cx,
                    |this, cx| this.propose_operation("continueOperation", cx))))
            .child(self.review_button("review-abort-operation", "中止当前操作…", !operation_allowed(status, "abortOperation"),
                false, window, cx, |this, window, cx| this.review_proposal(window, cx,
                    |this, cx| this.propose_operation("abortOperation", cx)))))
    }

    fn review_conflict(&self, status: &Status, path: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let muted = review_ink(self.palette, true);
        let current = self.review.displayed_conflict(status, path);
        let editor = self.review.editor.as_ref().filter(|editor| editor.path == path);
        let mut body = div().min_w_0().flex().flex_col().gap(px(7.));
        if editor.is_none() {
            body = body.child(actions().child(self.review_button("review-read-conflict",
                "刷新冲突", false, false, window, cx, |this, _, cx| this.read_review_conflict(cx))));
        }
        let Some(conflict) = current else { return body; };
        if !conflict.can_choose_side() {
            return body.child("此冲突包含子模块、符号链接或其他不支持的 Git 阶段类型。选边和手动编辑已停用，请在外部处理后刷新。");
        }
        if conflict.binary {
            body = body.child("二进制或特殊工作文件 · 无文本预览，可按 Git 原有阶段选择一侧。");
        } else {
            if conflict.truncated {
                body = body.child("预览不完整（单侧上限 32 KiB，另有总预算）；手动编辑已停用。");
            }
            body = body.child(div().min_w_0().flex().flex_wrap().items_start().gap(px(6.)).children([
                ("base", "共同基础", &conflict.base, conflict.stages.base),
                ("ours", "当前侧 (ours)", &conflict.ours, conflict.stages.ours),
                ("theirs", "传入侧 (theirs)", &conflict.theirs, conflict.stages.theirs),
                ("working", "当前工作文件", &conflict.working, conflict.truncated),
            ].map(|(id, label, value, unavailable)| stack().w(px(180.)).max_w(fraction(1.)).flex_grow(1.)
                .child(title(label)).child(self.review_rule())
                .child(self.conflict_preview(window, cx, id, value.as_deref(), if unavailable { "正文未提供" } else { "此侧缺失" })))));
        }
        body = body.child(div().text_color(muted).child("ours / theirs 按 Git 索引阶段标识；变基时请以预览内容为准。"));
        let mut bar = actions();
        for (strategy, label) in [(Resolution::Ours, "采用当前侧 (ours)…"), (Resolution::Theirs, "采用传入侧 (theirs)…")] {
            let path = path.to_owned();
            bar = bar.child(self.review_button(format!("review-use-side-{}", strategy.wire()), label, status.truncated,
                false, window, cx, move |this, window, cx| this.review_proposal(window, cx,
                    |this, cx| this.propose_resolve(&path, strategy, cx))));
        }
        if conflict.can_edit() && editor.is_none() {
            let path = path.to_owned();
            bar = bar.child(self.review_button("review-edit-conflict", "手动编辑", status.truncated,
                false, window, cx, move |this, window, cx| this.open_conflict_editor(&path, window, cx)));
        }
        body = body.child(bar);
        if let Some(editor) = editor {
            body = body.child(self.review_conflict_editor(editor, window, cx));
        }
        body
    }

    fn review_conflict_editor(&self, editor: &ConflictEditor, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let input = &editor.input;
        let text = input.read(cx).value();
        let ready = self.resolve_args(&editor.path, Resolution::Content, Some(&text)).is_some();
        let focused = input.focus_handle(cx).is_focused(window);
        let colors = self.palette.colors();
        let contrast = self.palette == NativePalette::Contrast;
        let editor_path = editor.path.clone();
        let mut body = div().min_w_0().flex().flex_col().gap(px(5.))
            .child(title("手动解决内容"));
        body = if self.pending.as_ref().is_some_and(|r| !super::history_request(r)) {
            body.child(self.conflict_preview(window, cx, "review-waiting-draft", Some(&text), "空文件"))
        } else {
            body.child(panel_style::raised(InputBase::new("review-conflict-editor").w_full().p_2(), self.palette, colors.surface, 8., cx)
                .focused(focused).when(contrast, |d| d.border_1().border_color(rgb(colors.border)))
                .when(focused && window.is_window_active() && window.last_input_was_keyboard(), |d|
                    d.border_1().border_color(review_ink(self.palette, false)).when(contrast, |d| d.border_2()))
                .accessibility_label("手动解决冲突内容").child(Textarea::new(input)))
        };
        body.child(actions().child(self.review_button("review-confirm-content", "核对并应用编辑…", !ready,
            false, window, cx, move |this, window, cx| this.review_proposal(window, cx,
                |this, cx| this.propose_resolve(&editor_path, Resolution::Content, cx))))
            .child(self.review_button("review-cancel-content", "放弃本地编辑", false, false, window, cx,
                |this, _, cx| { this.review.editor = None; this.refresh.invalidate(); this.changed(cx); })))
    }

    fn conflict_preview(&self, window: &mut Window, cx: &mut Context<Self>, id: &'static str, value: Option<&str>, missing: &'static str) -> Div {
        div().child(div().id(id).w_full().min_w_0().max_h(px(160.)).smooth_xy(window, cx)
            .text_size(px(15.)).line_height(px(22.))
            .child(panel_style::CodeText(div().child(match value {
                None => missing.to_owned(),
                Some("") => "空内容（0 字节）".to_owned(),
                Some(text) => text.to_owned(),
            }))))
    }

    pub(super) fn pending_conflict_draft(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let editor = self.review.pending_edit.as_ref()?;
        let text = editor.input.read(cx).value();
        Some(self.review_card(cx).child(title("保留的本地编辑 · 只读"))
            .child(format!("{:?}", editor.path))
            .child(self.conflict_preview(window, cx, "review-pending-conflict", Some(&text), "空文件")))
    }

    pub(super) fn frozen_conflict_content(&self, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.conflict_preview(window, cx, "review-frozen-content", args["content"].as_str(), "无内容")
    }

    pub(super) fn conflict_confirmation_detail(&self, operation: &str, args: &Value) -> String {
        let active = self.status.as_ref().and_then(conflict_operation).map(operation_label).unwrap_or("当前操作");
        match operation {
            "resolveConflict" => {
                let strategy = match args["strategy"].as_str() {
                    Some("ours") => "采用 Git 当前侧 (ours)", Some("theirs") => "采用 Git 传入侧 (theirs)", _ => "写入下方冻结的手动编辑",
                };
                let side_missing = args["path"].as_str().and_then(|path| self.resolvable_conflict(path))
                    .is_some_and(|conflict| match args["strategy"].as_str() {
                        Some("ours") => !conflict.stages.ours, Some("theirs") => !conflict.stages.theirs, _ => false,
                    });
                format!("{} · {strategy}。{}", args["path"], if side_missing {
                    "该侧缺失：将删除工作文件并暂存删除。"
                } else if args["strategy"] == "content" {
                    "将覆盖工作文件并暂存结果。"
                } else {
                    "将替换工作文件；如果该侧缺失则删除，并暂存结果。"
                })
            }
            "abortOperation" => format!("中止{active}：Git 将尝试恢复操作前的状态，本次冲突解决、工作区和暂存区的改动可能丢失，分支位置也可能变化。"),
            _ => format!("继续{active}：Git 可能提交、重写提交或进入下一步，也可能再次遇到冲突。"),
        }
    }

    fn review_diff(&self, s: &Status, d: &Diff, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let muted = review_ink(self.palette, true);
        let pick = self.review_selection_enabled(s, d);
        let mut body = div().flex().flex_col().flex_grow(1.).min_w_0().gap(px(5.));
        if d.binary { return body.child("二进制文件 · 无文本预览"); }
        if d.truncated { body = body.child("差异预览已截断 · 预览只读"); }
        if d.lines.is_empty() {
            return body.child(div().text_color(muted).child("当前预览没有文本差异块。"));
        }
        let changes: &[(&str, &str, &str)] = if d.scope == "staged" {
            &[("unstage", "取消暂存选区…", "取消暂存整块…")]
        } else {
            &[("stage", "暂存选区…", "暂存整块…"), ("discard", "丢弃选区…", "丢弃整块…")]
        };
        if pick {
            let empty = self.selected_lines.is_empty();
            let mut bar = actions().child(div().text_color(muted).child(format!("已选 {} 行", self.selected_lines.len())));
            for &(action, selected, _) in changes {
                bar = bar.child(self.review_button(format!("review-selection-{action}"), selected, empty, false, window, cx,
                    move |this, window, cx| this.review_proposal(window, cx, |this, cx| this.propose_selection(action, None, cx))));
            }
            bar = bar.child(self.review_button("review-clear-lines", "清除选区", empty, false, window, cx,
                |this, _, cx| { this.selected_lines.clear(); this.changed(cx); }));
            body = body.child(bar);
        } else if !d.truncated {
            body = body.child(div().text_color(muted).child("此差异仅供查看；整块和行操作未启用。"));
        }
        // Size the viewport from the pane, independent of wrapped source line heights.
        let mut list = div().id("review-diff-rows").w_full().h(px(144.)).flex_shrink_0().flex_grow(1.).min_w_0().flex().flex_col().gap(px(1.));
        list = list.child(div().flex_none().text_color(muted).text_size(px(14.)).child("旧行 / 新行"));
        let largest = d.lines.iter().filter_map(|line| line.old_line.max(line.new_line)).max().unwrap_or(0);
        let gutter_width = px((number(Some(largest)).len() as f32 * 9.5 + 5.).max(44.));
        let family = panel_style::CodeFont::family(cx);
        let code = |line| self.review_code(line, gutter_width).font_family(family.clone());
        for (index, line) in d.lines.iter().enumerate() {
            if hunk_header(d, index) {
                let mut header = div().w_full().flex_none().flex().flex_col().child(self.review_rule()).child(code(line));
                if pick && d.lines[index + 1..].iter().take_while(|l| l.hunk_id == line.hunk_id).any(change_line) {
                    let mut bar = actions();
                    for &(action, _, whole) in changes {
                        let hunk = line.hunk_id.clone();
                        bar = bar.child(self.review_button(format!("review-hunk-{action}/{hunk}"), whole, false, false,
                            window, cx, move |this, window, cx| this.review_proposal(window, cx,
                                |this, cx| this.propose_selection(action, Some(hunk.clone()), cx))));
                    }
                    header = header.child(bar);
                }
                list = list.child(header);
            } else if pick && change_line(line) {
                let id = line.id.clone();
                let selected = self.selected_lines.contains(&id);
                let label = format!("{}{}行 · 旧行 {} · 新行 {}", if selected { "取消选择" } else { "选择" },
                    if line.kind == "add" { "新增" } else { "删除" }, number(line.old_line), number(line.new_line));
                list = list.child(self.review_control(format!("review-line/{id}"), label, false, selected, window, cx,
                    move |this, _, cx| { if !this.selected_lines.remove(&id) { this.selected_lines.insert(id.clone()); } this.changed(cx); })
                    .aria_selected(selected).w_full().h_auto().flex_none().min_h(px(28.)).p(px(0.)).justify_start().whitespace_normal()
                    .child(code(line)));
            } else {
                list = list.child(code(line));
            }
        }
        body.child(list.smooth_y(window, cx, Some(&self.review.diff_scroll)))
    }

    fn review_code(&self, line: &DiffLine, gutter_width: gpui::Pixels) -> Div {
        let muted = review_ink(self.palette, true);
        let (color, sign) = match line.kind.as_str() {
            "add" => (diff_color(self.palette, true), "+"),
            "delete" => (diff_color(self.palette, false), "−"),
            "meta" => (muted, ""),
            _ => (review_ink(self.palette, false), " "),
        };
        let gutter = |n| div().flex_none().w(gutter_width).text_right().pr(px(4.)).text_color(muted).child(number(n));
        div().w_full().min_w_0().flex_none().flex().items_start().px(px(4.)).py(px(2.))
            .text_size(px(15.)).line_height(px(23.))
            .child(gutter(line.old_line)).child(gutter(line.new_line))
            .child(div().w(px(14.)).flex_none().text_color(color).child(sign))
            .child(div().min_w_0().flex_1().whitespace_normal().text_color(color).child(line.text.clone()))
    }

    pub(super) fn review_selection_enabled(&self, s: &Status, d: &Diff) -> bool {
        s.mutations_enabled && !s.truncated && self.review.expects(d) && d.selectable
            && !d.truncated && !d.binary && d.review_receipt.is_some()
    }

    pub(super) fn review_proposal(&mut self, window: &mut Window, cx: &mut Context<Self>,
        propose: impl FnOnce(&mut Self, &mut Context<Self>)) {
        propose(self, cx);
        if self.confirmation.is_some() || self.switch_proposal.is_some() {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            self.review.confirm_focus = Some(focus);
        }
    }

    pub(super) fn review_cancel(&self, label: &'static str, window: &mut Window, cx: &mut Context<Self>) -> panel_style::Projected<Button> {
        let b = self.review_button("review-cancel", label, false, false, window, cx, |this, window, cx| {
            this.confirmation = None;
            this.switch_proposal = None;
            this.review.confirm_focus = None;
            if let Some(editor) = &this.review.editor { editor.input.focus_handle(cx).focus(window, cx); }
            this.changed(cx);
        });
        if let Some(focus) = &self.review.confirm_focus { b.track_focus(focus).tab_stop(true) } else { b }
    }
}

fn line_totals(palette: NativePalette, added: u64, deleted: u64) -> Div {
    actions().font_family("monospace").font_weight(FontWeight::SEMIBOLD)
        .child(div().text_color(diff_color(palette, true)).child(format!("+{added}")))
        .child(div().text_color(diff_color(palette, false)).child(format!("−{deleted}")))
}

fn number(value: Option<u64>) -> String { value.map(|n| n.to_string()).unwrap_or_default() }

fn diff_color(palette: NativePalette, added: bool) -> Rgba {
    rgb(match (palette == NativePalette::Contrast, palette.is_light(), added) {
        (true, _, _) => palette.colors().text,
        (false, true, true) => 0x37614b,
        (false, true, false) => 0x8b4538,
        (false, false, true) => 0xb9d5b5,
        (false, false, false) => 0xe6b1a1,
    })
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "refresh_tests.rs"]
mod refresh_tests;
