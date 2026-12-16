use super::directory::*;
use super::watch::Watch;
use super::transfer::{self, Batch, Control, Decision, Step};

#[test]
fn copy_conflicts_undo_restore_and_cancel_are_local() {
    let tmp = Temp::new("transfer");
    let bin = tmp.0.join("Trash");
    let src = tmp.0.join("照片 #1");
    let dest = tmp.0.join("copy");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("a"), b"new").unwrap();
    fs::write(&dest, b"old").unwrap();
    let control = Control::default();
    let done = std::thread::scope(|scope| {
        let batch = Batch::new([Step::Copy(src.clone(), dest.clone())]);
        let worker = scope.spawn(|| transfer::run(batch, &bin, &control));
        while !worker.is_finished() && control.snapshot().conflict.is_none() { std::thread::yield_now(); }
        control.answer(Decision::Replace);
        worker.join().unwrap()
    });
    assert!(done.errors.is_empty(), "{:?}", done.errors);
    assert_eq!(fs::read(dest.join("a")).unwrap(), b"new");
    let run = |batch| transfer::run(batch, &bin, &Control::default());
    assert!(run(done.undo).errors.is_empty());
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    let trashed = run(Batch::new([Step::Trash(src.clone())]));
    assert!(!src.exists());
    assert!(run(trashed.undo).errors.is_empty());
    assert!(src.is_dir());
    let cancel = Control::default();
    cancel.cancel();
    transfer::run(Batch::new([Step::Delete(src.clone())]), &bin, &cancel);
    assert!(src.exists());
    let nested = run(Batch::new([Step::Copy(src.clone(), src.join("back"))]));
    assert_eq!(nested.errors.len(), 1);
    let archive = tmp.0.join("files.zip");
    if std::process::Command::new("bsdtar").arg("--version").output().is_ok() {
        let done = run(Batch::new([Step::Pack(vec![src.clone()], archive.clone()), Step::Unpack(archive, tmp.0.join("out"))]));
        assert!(done.errors.is_empty(), "{:?}", done.errors);
        assert_eq!(fs::read(tmp.0.join("out/照片 #1/a")).unwrap(), b"new");
        let files = crate::preview::inspect(&tmp.0.join("files.zip"), 0, false).unwrap();
        assert!(files.text.contains("照片 #1/a"));
    }
}
use std::{fs, path::PathBuf, sync::atomic::AtomicBool};

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("oneiron-files-{}-{tag}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp { fn drop(&mut self) { fs::remove_dir_all(&self.0).unwrap(); } }

#[test]
fn session_history_and_local_preview_stay_with_the_host() {
    use crate::{preview::{inspect, Kind}, session::{Session, History}};
    let tmp = Temp::new("session");
    let dir = &tmp.0;
    let path = dir.join("草稿.md");
    let mut host = Session::new(Some(dir.join(".test-trash")));
    let mut run = |history, steps| {
        let mut report = host.begin(history, Batch::new(steps)).unwrap().run();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        host.complete(&mut report);
    };
    run(History::Edit, vec![Step::Create(path.clone(), false)]);
    fs::write(&path, "# 草稿").unwrap();
    let renamed = transfer::renamed(&path, "{n}-{name}{ext}", 3, false).unwrap();
    run(History::Edit, vec![Step::Move(path.clone(), renamed.clone())]);
    assert_eq!(renamed, dir.join("3-草稿.md"));
    run(History::Undo, vec![]);
    run(History::Undo, vec![]);
    assert!(!path.exists() && !renamed.exists());
    run(History::Redo, vec![]);
    run(History::Redo, vec![]);
    let doc = inspect(&renamed, 0, false).unwrap();
    assert_eq!(doc.kind, Kind::Markdown);
    assert_eq!(doc.text, "# 草稿");
    let model = dir.join("模型.obj");
    fs::write(&model, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3").unwrap();
    let doc = inspect(&model, 0, false).unwrap();
    assert_eq!(doc.kind, Kind::Model);
    assert!(doc.image.unwrap().starts_with(b"<svg"));
    assert!(inspect(dir, 0, false).unwrap().text.contains("模型.obj"));
    assert!(transfer::target(dir, "../bad").is_err());
    let source = dir.join("source.ts");
    let code = format!("{}中文", " ".repeat(crate::preview::TEXT_PAGE as usize - 1));
    fs::write(&source, code.as_bytes()).unwrap();
    let pages = (0..2).map(|i| inspect(&source, i, false).unwrap().text).collect::<String>();
    assert_eq!(pages, code);
}

#[test]
fn recursive_filter_sort_group_and_change_receipt() {
    let tmp = Temp::new("query");
    let root = &tmp.0;
    fs::create_dir(root.join("照片")).unwrap();
    fs::create_dir(root.join(".cache")).unwrap();
    fs::write(root.join(".cache/a.png"), b"cached").unwrap();
    fs::write(root.join("a.png"), b"1").unwrap();
    fs::write(root.join("照片/a.PNG"), b"1234").unwrap();
    std::os::unix::fs::symlink(root, root.join("照片/back")).unwrap();
    let mut d = Directory::new(Mode::Files);
    d.query = Query { extensions: vec!["png".into()], group: Group::Kind, sort: Sort::Size, reverse: true, ..Default::default() };
    d.accept(scan_tree(root.clone(), d.mode, true, Some(Watch::new().unwrap()), &AtomicBool::new(false)).unwrap(), Visit::Open, "a");
    assert_eq!((d.len(), d.rows.sections[0].len), (2, 2));
    assert_eq!(d.entry(0).path, root.join("照片/a.PNG"));
    d.query.min_size = Some(2);
    d.filter("");
    assert_eq!(d.len(), 1);
    d.hidden = true;
    d.filter("");
    assert_eq!(d.len(), 2);
    fs::write(root.join("照片/b.png"), b"new").unwrap();
    assert!(d.watch.unwrap().changed());
}
