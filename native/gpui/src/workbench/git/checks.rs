//! Bounds and identity checks on the private business projection.
use super::*;

pub(super) fn is_mutation(op: &str) -> bool {
    matches!(
        op,
        "stage"
            | "unstage"
            | "commit"
            | "discard"
            | "applySelection"
            | "createWorktree"
            | "deleteWorktree"
            | "renameBranch"
    )
}

pub(super) fn valid_branch(branch: &str) -> bool {
    text(branch, 512)
        && branch.trim() == branch
        && !branch.starts_with('-')
        && !branch
            .bytes()
            .any(|b| b <= 32 || b == 127 || b"~^:?*[\\".contains(&b))
        && !branch.contains("..")
        && !branch.contains("@{")
        && !branch.ends_with('.')
        && branch
            .split('/')
            .all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(".lock"))
}

pub(super) fn valid_status(status: &Status) -> bool {
    let n = status.files.len();
    let mut seen = BTreeSet::new();
    n <= 512
        && status.total_files >= n
        && status.truncated == (status.total_files > n)
        && status.branch.as_deref().is_none_or(|b| text(b, 4096))
        && status
            .files
            .iter()
            .all(|f| text(&f.path, 4096) && text(&f.kind, 32) && seen.insert(&f.path))
        && status
            .files
            .iter()
            .map(|f| f.path.len() + f.kind.len())
            .sum::<usize>()
            <= 65536
}

pub(super) fn valid_diff(diff: &Diff, args: &Value, source: &Source) -> bool {
    let same = args["path"].as_str() == Some(diff.path.as_str())
        && args["scope"].as_str() == Some(diff.scope.as_str())
        && args["snapshotId"] == source.snapshot_id
        && args["stamp"] == source.stamp
        && args["revision"] == source.revision;
    same && diff.lines.len() <= 120
        && diff.lines.iter().map(|l| l.text.len()).sum::<usize>() <= 65536
        && diff.lines.iter().all(|l| {
            text(&l.hunk_id, 512)
                && text(&l.id, 512)
                && matches!(l.kind.as_str(), "context" | "add" | "delete" | "meta")
        })
        && (!diff.selectable
            || (!diff.binary
                && !diff.truncated
                && (1..=65536).contains(&diff.patch_bytes)
                && diff.patch_digest.len() == 64
                && diff
                    .patch_digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                && diff.review_receipt.as_deref().is_some_and(|r| text(r, 128))))
}

pub(super) fn valid_worktrees(list: &Worktrees, root: &str) -> bool {
    let mut seen = BTreeSet::new();
    !list.truncated
        && list.worktrees.len() <= 512
        && list.worktrees.iter().filter(|w| w.is_main).count() == 1
        && list.worktrees.iter().any(|w| w.cwd == root)
        && list.worktrees.iter().all(|w| {
            absolute(&w.cwd)
                && text(&w.name, 4096)
                && w.git_branch.as_deref().is_none_or(|b| text(b, 4096))
                && seen.insert(&w.cwd)
        })
        && list
            .worktrees
            .iter()
            .map(|w| w.cwd.len() + w.name.len() + w.git_branch.as_ref().map_or(0, String::len))
            .sum::<usize>()
            <= 65536
}

pub(super) fn mutation_receipt(operation: &str, args: &Value, value: &Value) -> Option<String> {
    if value["operation"] != operation || value["refreshRequired"] != true {
        return None;
    }
    let outcome = value["outcome"].as_str()?;
    if operation == "renameBranch" {
        let cwd = value["cwd"].as_str()?;
        let old = value["branch"].as_str()?;
        let new = value["newBranch"].as_str()?;
        if !absolute(cwd) || args["cwd"] != cwd || args["root"] != cwd
            || args["branch"] != old || args["newBranch"] != new
            || !valid_branch(old) || !valid_branch(new) || old == new
        {
            return None;
        }
        return match (outcome, value["worktree"].as_str()?, value["branchState"].as_str()?) {
            ("completed", "unchanged", "renamed") => Some(format!("分支 {old} 已重命名为 {new}。")),
            ("completed-review-unavailable", "unchanged", "renamed") => Some(format!("分支 {old} → {new} 写入成功；审查暂不可用。")),
            ("unknown", "unknown", "unknown") => Some("重命名效果未知；请显式刷新，勿重复操作。".into()),
            _ => None,
        };
    }
    if matches!(operation, "createWorktree" | "deleteWorktree") {
        let branch = value["branch"].as_str()?;
        let cwd = match value.get("cwd")? {
            Value::Null => None,
            Value::String(path) if absolute(path) => Some(path.as_str()),
            _ => return None,
        };
        let worktree = value["worktree"].as_str()?;
        let branch_state = value["branchState"].as_str()?;
        let (effect, expected_target) = if operation == "createWorktree" {
            ("created", None)
        } else {
            ("removed", args["cwd"].as_str())
        };
        if !valid_branch(branch)
            || args["branch"] != branch
            || !matches!(outcome, "completed" | "partial" | "unknown")
            || [worktree, branch_state]
                .iter()
                .any(|s| *s != effect && !matches!(*s, "unchanged" | "unknown"))
            || (operation == "deleteWorktree" && cwd != expected_target)
            || (outcome == "completed"
                && (cwd.is_none() || worktree != effect || branch_state != effect))
        {
            return None;
        }
        let registration = if operation == "createWorktree"
            && outcome == "completed"
            && value["registered"] != true
        {
            "；新路径登记尚未核实"
        } else {
            ""
        };
        return Some(format!(
            "{operation} · {outcome} · 路径 {cwd:?} · 分支 {branch:?} · 工作树 {worktree} · 分支 {branch_state}{registration}。请显式刷新，勿自动重试。"
        ));
    }
    if operation == "applySelection" && value["action"] != args["action"] {
        return None;
    }
    if operation == "discard" && value["paths"] != args["paths"] {
        return None;
    }
    Some(
        match outcome {
            "completed" => "写操作已完成；请显式刷新审查。",
            "completed-review-unavailable" => {
                "写入已有成功凭证，后续审查暂不可用；请显式刷新，勿重复操作。"
            }
            "unknown" => "写入效果未知；请显式刷新，勿重复操作。",
            _ => return None,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_must_match_the_requested_path_side_and_snapshot() {
        let args = json!({"path":"a","scope":"staged","snapshotId":"snapshot","stamp":"stamp","revision":"revision"});
        let mut source = Source {
            root: "/repo".into(),
            snapshot_id: "snapshot".into(),
            stamp: "stamp".into(),
            revision: "revision".into(),
        };
        let mut diff = Diff {
            path: "a".into(),
            scope: "staged".into(),
            lines: vec![],
            truncated: false,
            binary: false,
            selectable: false,
            review_receipt: None,
            patch_digest: String::new(),
            patch_bytes: 0,
        };
        assert!(valid_diff(&diff, &args, &source));
        diff.scope = "unstaged".into();
        assert!(!valid_diff(&diff, &args, &source));
        diff.scope = "staged".into();
        source.stamp = "different".into();
        assert!(!valid_diff(&diff, &args, &source));
    }

    #[test]
    fn rename_requires_the_confirmed_cwd_and_names_and_distinguishes_unknown() {
        let args = json!({"root":"/repo","cwd":"/repo","branch":"old","newBranch":"new"});
        let mut value = json!({"operation":"renameBranch","outcome":"completed","refreshRequired":true,
            "cwd":"/repo","branch":"old","newBranch":"new","worktree":"unchanged","branchState":"renamed"});
        assert_eq!(mutation_receipt("renameBranch", &args, &value).as_deref(), Some("分支 old 已重命名为 new。"));
        value["newBranch"] = json!("other");
        assert!(mutation_receipt("renameBranch", &args, &value).is_none());
        value["newBranch"] = json!("new");
        value["outcome"] = json!("completed-review-unavailable");
        assert_eq!(mutation_receipt("renameBranch", &args, &value).as_deref(), Some("分支 old → new 写入成功；审查暂不可用。"));
        value["outcome"] = json!("unknown");
        assert!(mutation_receipt("renameBranch", &args, &value).is_none());
        value["worktree"] = json!("unknown");
        value["branchState"] = json!("unknown");
        assert!(mutation_receipt("renameBranch", &args, &value).is_some());
    }

    #[test]
    fn partial_delete_retains_effects_but_wrong_target_is_rejected() {
        let args = json!({"cwd":"/repo/topic","branch":"topic"});
        let mut value = json!({"operation":"deleteWorktree","outcome":"partial","refreshRequired":true,
            "cwd":"/repo/topic","branch":"topic","worktree":"removed","branchState":"unknown"});
        let receipt = mutation_receipt("deleteWorktree", &args, &value).unwrap();
        assert!(receipt.contains("工作树 removed") && receipt.contains("分支 unknown"));
        value["cwd"] = json!("/repo/other");
        assert!(mutation_receipt("deleteWorktree", &args, &value).is_none());
    }
}
