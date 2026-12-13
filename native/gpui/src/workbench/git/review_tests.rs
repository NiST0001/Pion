use super::*;

fn file(path: &str, staged: bool, unstaged: bool, conflicted: bool) -> FileRow {
    FileRow { path: path.into(), kind: "modified".into(), additions: None, deletions: None, staged, unstaged, conflicted }
}

#[test]
fn file_and_side_changes_retire_the_previous_feedback() {
    let mut view = ReviewView::default();
    for (incarnation, path, side) in [(1, "a.rs", "unstaged"), (2, "b.rs", "unstaged"), (3, "b.rs", "staged")] {
        view.select_file(SelectedFile { group: Group::Unstaged, path: path.into(), side: Some(side) });
        assert_eq!(view.feedback_incarnation, incarnation);
        assert_eq!(view.file.as_ref().unwrap().path, path);
    }
}

#[test]
fn directories_collapse_only_their_side_and_conflicts_are_separate() {
    let a = file("src/dir/a.rs", true, true, false);
    let b = file("src/b.rs", false, true, false);
    let c = file("src/c.rs", false, true, true);
    assert!(Group::Staged.includes(&a) && Group::Unstaged.includes(&a));
    assert!(Group::Conflict.includes(&c) && !Group::Unstaged.includes(&c));
    let collapsed = BTreeSet::from([(Group::Unstaged, "src/dir".to_owned())]);
    let rows = tree_rows(&[&b, &a], Group::Unstaged, &collapsed);
    assert!(matches!(rows.as_slice(), [TreeRow::Directory { path: "src", open: true, .. },
        TreeRow::File { name: "b.rs", .. }, TreeRow::Directory { path: "src/dir", open: false, .. }]));
    let rows = tree_rows(&[&a], Group::Staged, &collapsed);
    assert!(matches!(rows.last(), Some(TreeRow::File { file, .. }) if file.path == "src/dir/a.rs"));
}

#[test]
fn exact_wire_side_and_raw_line_keys_survive_the_review_projection() {
    let mut diff: Diff = serde_json::from_value(json!({
        "path":"src/a","scope":"unstaged","binary":false,"truncated":false,"selectable":true,
        "reviewReceipt":"receipt","patchDigest":"digest","patchBytes":123,
        "lines":[
            {"hunkId":"h1","id":"h1","kind":"meta","text":"@@ -3 +4 @@"},
            {"hunkId":"h1","id":"before","kind":"delete","oldLine":3,"text":"before"},
            {"hunkId":"h1","id":"after","kind":"add","newLine":4,"text":"after"},
            {"hunkId":"h1","id":"eof","kind":"meta","text":"\\ No newline at end of file"}
        ]
    })).unwrap();
    let mut view = ReviewView::default();
    view.file = Some(SelectedFile { group: Group::Unstaged, path: "src/a".into(), side: Some("unstaged") });
    assert!(view.expects(&diff));
    view.file.as_mut().unwrap().side = Some("staged");
    assert!(!view.expects(&diff));
    assert_eq!((diff.lines[1].old_line, diff.lines[1].new_line, diff.lines[2].new_line), (Some(3), None, Some(4)));
    assert!(hunk_header(&diff, 0) && !hunk_header(&diff, 3));
    assert!(valid_selection(&diff, Some("h1"), &BTreeSet::new()));
    assert!(valid_selection(&diff, None, &BTreeSet::from(["after".into()])));
    assert!(!valid_selection(&diff, None, &BTreeSet::from(["eof".into()])));
    assert!(unique_line_keys(&diff));
    diff.lines[2].id = "before".into();
    assert!(!unique_line_keys(&diff));
}

fn conflict_status() -> Status {
    serde_json::from_value(json!({"root":"/repo", "stamp":"identity", "revision":"current", "snapshotId":"snap",
        "branch":"main", "head":null, "operation":"merge", "files":[{"path":"src/a", "kind":"conflicted",
        "staged":true, "unstaged":true, "conflicted":true}], "totalFiles":1, "truncated":false, "mutationsEnabled":false})).unwrap()
}

#[test]
fn conflict_preview_cas_requires_exact_request_status_and_visible_conflict() {
    let mut status = conflict_status();
    let mut args = status.source_args();
    args["path"] = json!("src/a");
    let source: Source = serde_json::from_value(args.clone()).unwrap();
    let mut view = ReviewView { file: Some(SelectedFile { group: Group::Conflict, path: "src/a".into(), side: None }), ..Default::default() };
    assert!(view.accepts_conflict(&status, &args, &source, "src/a"));
    for key in ["root", "stamp", "revision", "snapshotId", "path"] {
        let mut stale = args.clone(); stale[key] = json!("other");
        assert!(!view.accepts_conflict(&status, &stale, &source, "src/a"), "{key}");
    }
    assert!(!view.accepts_conflict(&status, &args, &source, "src/b"));
    status.root = "/other".into();
    assert!(!view.accepts_conflict(&status, &args, &source, "src/a"));
    status.root = "/repo".into();
    status.files[0].conflicted = false;
    assert!(!view.accepts_conflict(&status, &args, &source, "src/a"));
    status.files[0].conflicted = true;
    view.file.as_mut().unwrap().side = Some("staged");
    assert!(!view.accepts_conflict(&status, &args, &source, "src/a"));
    view.clear();
    assert!(!view.accepts_conflict(&status, &args, &source, "src/a"));
}

#[test]
fn conflict_projection_preserves_missing_empty_and_complete_text() {
    let payload = json!({"path":"src/a", "binary":false, "truncated":false,
        "base":null, "ours":"", "theirs":"a\r\n", "working":"b\n",
        "stages":{"base":false,"ours":true,"theirs":true},
        "stageModes":{"base":null,"ours":"100755","theirs":"100644"}, "reviewReceipt":"current-preview"});
    let complete = ConflictContent::parse(payload.clone()).unwrap();
    assert!(complete.can_edit());
    assert_eq!(complete.base, None);
    assert_eq!(complete.ours.as_deref(), Some(""));
    assert_eq!(complete.theirs.as_deref(), Some("a\r\n"));
    let mut status = conflict_status();
    let source = serde_json::from_value(status.source_args()).unwrap();
    let mut view = ReviewView {
        file: Some(SelectedFile { group: Group::Conflict, path: "src/a".into(), side: None }),
        retained_preview: Some(RetainedPreview::Conflict(ViewedConflict { source, content: complete })),
        ..Default::default()
    };
    assert_eq!(view.displayed_conflict(&status, "src/a").and_then(|c| c.working.as_deref()), Some("b\n"));
    assert!(view.matching_conflict(&status, "src/a").is_none());
    status.snapshot_id = "other".into();
    assert!(view.displayed_conflict(&status, "src/a").is_none());
    status.snapshot_id = "snap".into();
    view.finish_preview_read();
    assert!(view.displayed_conflict(&status, "src/a").is_none());
    let mut invalid = payload.clone();
    invalid.as_object_mut().unwrap().remove("ours");
    assert!(ConflictContent::parse(invalid).is_none());
    let mut truncated = payload.clone();
    truncated["truncated"] = json!(true);
    assert!(ConflictContent::parse(truncated.clone()).is_none());
    truncated["reviewReceipt"] = Value::Null;
    assert!(!ConflictContent::parse(truncated).unwrap().can_edit());
    let mut binary = json!({"path":"src/a", "binary":true, "truncated":false,
        "base":null, "ours":null, "theirs":null, "working":null,
        "stages":{"base":false,"ours":true,"theirs":false},
        "stageModes":{"base":null,"ours":"100644","theirs":null}, "reviewReceipt":null});
    let parsed = ConflictContent::parse(binary.clone()).unwrap();
    assert!(!parsed.can_edit());
    assert!(parsed.can_choose_side() && parsed.stages.ours && !parsed.stages.theirs);
    for mode in ["160000", "120000", "unsupported"] {
        let mut special = binary.clone();
        special["stageModes"]["ours"] = json!(mode);
        let parsed = ConflictContent::parse(special).unwrap();
        assert!(!parsed.can_choose_side() && !parsed.can_edit(), "{mode}");
    }
    let mut mismatch = binary.clone();
    mismatch["stageModes"]["theirs"] = json!("100644");
    assert!(ConflictContent::parse(mismatch).is_none());
    binary["ours"] = json!("");
    assert!(ConflictContent::parse(binary).is_none());
}

#[test]
fn complete_conflict_text_and_receipt_have_no_local_byte_or_character_policy() {
    let payload = json!({"path":"src/a", "binary":false, "truncated":false,
        "base":null, "ours":"", "theirs":"a\r\n", "working":"b\n",
        "stages":{"base":false,"ours":true,"theirs":true},
        "stageModes":{"base":null,"ours":"100755","theirs":"100644"}, "reviewReceipt":"current-preview"});
    let text = format!("{}\0\u{1}\r\n", "界".repeat(100_000));
    let receipt = format!("{}\0", "actual-preview".repeat(100));
    let mut large = payload;
    for key in ["ours", "theirs", "working"] { large[key] = json!(text); }
    large["reviewReceipt"] = json!(receipt);
    large["extension"] = json!({"extra":true});
    let parsed = ConflictContent::parse(large).unwrap();
    assert!(parsed.can_edit());
    assert_eq!(parsed.ours.as_deref(), Some(text.as_str()));
    assert_eq!(parsed.theirs.as_deref(), Some(text.as_str()));
    assert_eq!(parsed.working.as_deref(), Some(text.as_str()));
    assert_eq!(parsed.review_receipt.as_deref(), Some(receipt.as_str()));
    let mut invalid = json!({"path":"src/a", "binary":false, "truncated":false,
        "base":null, "ours":"", "theirs":"", "working":"",
        "stages":{"base":false,"ours":true,"theirs":true},
        "stageModes":{"base":null,"ours":"100644","theirs":"100644"}, "reviewReceipt":"receipt"});
    invalid.as_object_mut().unwrap().remove("working");
    assert!(ConflictContent::parse(invalid.clone()).is_none());
    invalid["working"] = json!(42);
    assert!(ConflictContent::parse(invalid.clone()).is_none());
    invalid["working"] = json!("");
    invalid["stageModes"]["theirs"] = Value::Null;
    assert!(ConflictContent::parse(invalid).is_none());
}

#[test]
fn conflict_result_receipt_accepts_metadata_but_requires_actual_result_fields() {
    assert_eq!(conflict_receipt(&json!({"outcome":"completed","changed":true,"refreshRequired":true,"extra":"metadata"})), Some(Some(true)));
    assert_eq!(conflict_receipt(&json!({"outcome":"completed","refreshRequired":true})), None);
    assert_eq!(conflict_receipt(&json!({"outcome":"completed","changed":true,"refreshRequired":false})), None);
    assert_eq!(conflict_receipt(&json!({"outcome":"completed-review-unavailable","changed":false,"refreshRequired":true})), None);
}

#[test]
fn only_known_operation_with_complete_status_can_abort_or_continue() {
    let mut status = conflict_status();
    assert!(operation_allowed(&status, "abortOperation"));
    assert!(!operation_allowed(&status, "continueOperation"));
    status.files[0].conflicted = false;
    assert!(operation_allowed(&status, "continueOperation"));
    status.truncated = true;
    assert!(!operation_allowed(&status, "continueOperation"));
    assert!(!operation_allowed(&status, "abortOperation"));
    status.truncated = false;
    for op in [None, Some("none"), Some("unknown")] {
        status.operation = op.map(str::to_owned);
        assert!(!operation_allowed(&status, "continueOperation"));
        assert!(!operation_allowed(&status, "abortOperation"));
    }
    assert_eq!(conflict_receipt(&json!({"outcome":"completed","changed":true,"refreshRequired":true})), Some(Some(true)));
    assert_eq!(conflict_receipt(&json!({"outcome":"completed","changed":true,"refreshRequired":true,"extra":"metadata"})), Some(Some(true)));
    assert_eq!(conflict_receipt(&json!({"outcome":"completed-review-unavailable","changed":null,"refreshRequired":true})), Some(None));
    assert_eq!(conflict_receipt(&json!({"outcome":"completed-review-unavailable","changed":false,"refreshRequired":true})), None);
}
