//! A worker owns a batch; UI hosts sample its progress and answer conflicts.
use chrono::Local;
#[cfg(unix)]
use std::{ffi::CString, os::unix::{ffi::OsStrExt, fs::{MetadataExt, symlink}}};
#[cfg(windows)]
use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
#[cfg(windows)]
use crate::windows::{identity, publish, set_modified};
use std::{fs::{self, File}, io::{self, Read, Write},
    path::{Component, Path, PathBuf}, process::{Command, Stdio},
    sync::{Mutex, Condvar, atomic::{AtomicU64, Ordering}}, time::Duration};
use url::Url;

type Result<T> = io::Result<T>;
fn error(s: &str) -> io::Error { io::Error::other(s) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision { Skip, KeepBoth, Replace }

#[derive(Clone, Default)]
pub struct Progress {
    pub current: PathBuf, pub conflict: Option<PathBuf>, pub paused: bool, pub cancelled: bool,
    pub done: usize, pub count: usize, pub bytes: u64, pub total: u64,
    decision: Option<Decision>,
}

#[derive(Default)]
pub struct Control { state: Mutex<Progress>, wake: Condvar }

impl Control {
    pub fn snapshot(&self) -> Progress { self.state.lock().unwrap().clone() }
    pub fn pause(&self, paused: bool) { self.state.lock().unwrap().paused = paused; self.wake.notify_all(); }
    pub fn cancel(&self) { self.state.lock().unwrap().cancelled = true; self.wake.notify_all(); }
    pub fn answer(&self, decision: Decision) {
        let mut state = self.state.lock().unwrap();
        if state.conflict.take().is_some() { state.decision = Some(decision); self.wake.notify_all(); }
    }
    fn tick(&self, bytes: u64) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        s.bytes += bytes;
        while s.paused && !s.cancelled { s = self.wake.wait(s).unwrap(); }
        if s.cancelled { Err(error("任务已取消")) } else { Ok(()) }
    }
    fn decide(&self, dest: &Path) -> Result<Decision> {
        let mut s = self.state.lock().unwrap();
        s.conflict = Some(dest.to_owned());
        while s.decision.is_none() && !s.cancelled { s = self.wake.wait(s).unwrap(); }
        s.decision.take().ok_or_else(|| error("任务已取消"))
    }
}

#[derive(Debug)]
pub enum Step {
    Create(PathBuf, bool), Copy(PathBuf, PathBuf), Move(PathBuf, PathBuf),
    Trash(PathBuf), Restore(PathBuf), Delete(PathBuf),
    Pack(Vec<PathBuf>, PathBuf), Unpack(PathBuf, PathBuf),
}
impl Step {
    fn source(&self) -> &Path {
        match self {
            Self::Create(p, _) | Self::Move(p, _) | Self::Copy(p, _) | Self::Trash(p) | Self::Restore(p)
            | Self::Delete(p) | Self::Unpack(p, _) | Self::Pack(_, p) => p,
        }
    }
}

#[derive(Default, Debug)]
pub struct Batch(Vec<(Step, Option<(u64, u64)>)>);
impl Batch {
    pub fn new(steps: impl IntoIterator<Item = Step>) -> Self { Self(steps.into_iter().map(|s| (s, None)).collect()) }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    pub fn transfer(paths: &[PathBuf], dest: &Path, cut: bool) -> Self {
        Self::new(paths.iter().filter_map(|src| {
            let to = dest.join(src.file_name()?);
            Some(if cut { Step::Move(src.clone(), to) } else { Step::Copy(src.clone(), to) })
        }))
    }
    fn inverse(&mut self, step: Step) -> Result<()> {
        let id = identity(step.source())?;
        self.0.push((step, Some(id)));
        Ok(())
    }
}

#[derive(Default, Debug)]
pub struct Report { pub undo: Batch, pub written: Vec<PathBuf>, pub errors: Vec<String>, pub skipped: usize }

pub fn target(parent: &Path, name: &str) -> Result<PathBuf> {
    if !matches!(Path::new(name).components().next(), Some(Component::Normal(s)) if s == name) {
        return Err(error("请输入单个文件名"));
    }
    Ok(parent.join(name))
}

pub fn renamed(src: &Path, pattern: &str, number: usize, folder: bool) -> Result<PathBuf> {
    let stem = if folder { src.file_name() } else { src.file_stem() }.ok_or_else(|| error("缺少名称"))?;
    let ext = if folder { None } else { src.extension() };
    let name = pattern.replace("{n}", &number.to_string()).replace("{ext}", &ext.map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default())
        .replace("{name}", &stem.to_string_lossy());
    target(src.parent().ok_or_else(|| error("缺少父目录"))?, &name)
}

pub fn trash_root() -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|p| p.join(".local/share")));
    #[cfg(target_os = "macos")]
    let data = std::env::home_dir().map(|p| p.join("Library/Application Support/oneiron"));
    #[cfg(windows)]
    let data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::home_dir().map(|p| p.join("AppData").join("Local")))
        .map(|p| p.join("oneiron"));
    data.map(|p| p.join("Trash")).ok_or_else(|| error("回收站路径未配置"))
}

fn info_file(root: &Path, file: &Path) -> PathBuf {
    let mut leaf = file.file_name().unwrap_or_default().to_owned();
    leaf.push(".trashinfo");
    root.join("info").join(leaf)
}

pub fn original(root: &Path, file: &Path) -> Result<PathBuf> {
    let info = fs::read_to_string(info_file(root, file))?;
    info.lines().find_map(|s| s.strip_prefix("Path=/"))
        .and_then(|s| Url::parse(&format!("file:/{s}")).ok()?.to_file_path().ok())
        .ok_or_else(|| error("缺少回收站原路径"))
}

fn numbered(path: &Path, i: usize, folder: bool) -> PathBuf {
    let mut name = if folder { path.file_name() } else { path.file_stem() }.unwrap_or_default().to_owned();
    name.push(format!(" ({i})"));
    if !folder && let Some(ext) = path.extension() { name.push("."); name.push(ext); }
    path.with_file_name(name)
}

#[cfg(unix)]
fn identity(path: &Path) -> Result<(u64, u64)> {
    let meta = path.symlink_metadata()?;
    Ok((meta.dev(), meta.ino()))
}

// Atomic publication with the same no-clobber semantics as create_new().
#[cfg(unix)]
fn publish(from: &Path, to: &Path) -> Result<()> {
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    #[cfg(target_os = "linux")]
    let result = unsafe { libc::renameat2(libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) };
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if result != 0 { return Err(io::Error::last_os_error()); }
    Ok(())
}

fn remove(path: &Path) -> Result<()> {
    let kind = path.symlink_metadata()?.file_type();
    #[cfg(windows)]
    if kind.is_symlink_dir() { return fs::remove_dir(path); }
    if kind.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
}

fn size(path: &Path, control: &Control) -> Result<u64> {
    control.tick(0)?;
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() { return Ok(if meta.is_file() { meta.len() } else { 0 }); }
    let mut total = 0;
    for item in fs::read_dir(path)? { total += size(&item?.path(), control)?; }
    Ok(total)
}

fn copy(src: &Path, dst: &Path, control: &Control) -> Result<()> {
    control.tick(0)?;
    let meta = src.symlink_metadata()?;
    if meta.is_symlink() {
        let target = fs::read_link(src)?;
        #[cfg(unix)]
        return symlink(target, dst);
        #[cfg(windows)]
        return if meta.file_type().is_symlink_dir() { symlink_dir(target, dst) } else { symlink_file(target, dst) };
    }
    if meta.is_dir() {
        fs::create_dir(dst)?;
        for item in fs::read_dir(src)? {
            let item = item?;
            copy(&item.path(), &dst.join(item.file_name()), control)?;
        }
    } else if meta.is_file() {
        let mut input = File::open(src)?;
        let mut output = File::create_new(dst)?;
        let mut block = vec![0; 512 * 1024];
        loop {
            let n = input.read(&mut block)?;
            if n == 0 { break; }
            output.write_all(&block[..n])?;
            control.tick(n as u64)?;
        }
    } else { return Err(error("特殊文件无法复制")); }
    #[cfg(unix)]
    File::open(dst)?.set_modified(meta.modified()?)?;
    #[cfg(windows)]
    set_modified(dst, meta.modified()?)?;
    fs::set_permissions(dst, meta.permissions())
}

struct Stage(PathBuf);
impl Stage {
    fn new(parent: &Path) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = parent.join(format!(".oneiron-transfer-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Stage { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

fn check_tree(src: &Path, dst: &Path) -> Result<()> {
    let canonical = |p: &Path| -> Result<PathBuf> {
        Ok(p.parent().ok_or_else(|| error("缺少父目录"))?.canonicalize()?.join(p.file_name().ok_or_else(|| error("缺少名称"))?))
    };
    let (src, dst) = (canonical(src)?, canonical(dst)?);
    if dst.starts_with(&src) || src.starts_with(&dst) { return Err(error("源目录和目标目录相互包含")); }
    Ok(())
}

fn relocate(src: &Path, dst: &Path, control: &Control) -> Result<()> {
    match publish(src, dst) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            let stage = Stage::new(dst.parent().unwrap())?;
            let out = stage.0.join("data");
            let bytes = size(src, control)?;
            control.state.lock().unwrap().total += bytes;
            copy(src, &out, control)?;
            publish(&out, dst)?;
            remove(src)
        }
        result => result,
    }
}

fn trash(src: &Path, root: &Path, control: &Control) -> Result<PathBuf> {
    let files = root.join("files");
    let base = files.join(src.file_name().ok_or_else(|| error("缺少名称"))?);
    if root.starts_with(src) || src.starts_with(root) { return Err(error("请在回收站中使用还原或永久删除")); }
    fs::create_dir_all(&files)?;
    fs::create_dir_all(root.join("info"))?;
    let url = Url::from_file_path(src).map_err(|_| error("路径无效"))?;
    // Preserve the server in UNC paths as //server/share/... .
    let path = if url.has_host() { url.as_str().strip_prefix("file:").unwrap() } else { url.path() };
    let data = format!("[Trash Info]\nPath={path}\nDeletionDate={}\n", Local::now().format("%Y-%m-%dT%H:%M:%S"));
    let mut dst = base.clone();
    for i in 1.. {
        let info = info_file(root, &dst);
        if dst.symlink_metadata().is_err() {
            match File::create_new(&info) {
                Ok(mut f) => {
                    let result = f.write_all(data.as_bytes()).and_then(|_| relocate(src, &dst, control));
                    if result.is_err() { let _ = fs::remove_file(info); }
                    return result.map(|_| dst);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        dst = numbered(&base, i, false);
    }
    unreachable!()
}

fn archive(cmd: &mut Command, control: &Control) -> Result<()> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() { Ok(()) } else { Err(error("压缩或解压失败")) };
        }
        let (cancel, paused) = { let state = control.state.lock().unwrap(); (state.cancelled, state.paused) };
        if cancel { let _ = child.kill(); child.wait()?; return Err(error("任务已取消")); }
        if paused {
            // The child is still owned (unreaped) while paused.
            #[cfg(unix)]
            unsafe { libc::kill(child.id() as i32, libc::SIGSTOP); }
            let _ = control.tick(0);
            #[cfg(unix)]
            unsafe { libc::kill(child.id() as i32, libc::SIGCONT); }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

fn execute(step: Step, root: &Path, control: &Control, report: &mut Report) -> Result<()> {
    use Step::*;
    let src = step.source().to_owned();
    let restore = matches!(step, Restore(_));
    let moving = matches!(step, Move(..) | Restore(_));
    let mut dst = match &step {
        Trash(p) => {
            let trashed = trash(p, root, control)?;
            return report.undo.inverse(Restore(trashed));
        }
        Delete(p) => {
            remove(p)?;
            if p.parent() == Some(&root.join("files")) { let _ = fs::remove_file(info_file(root, p)); }
            return Ok(());
        }
        Restore(p) => {
            let path = original(root, p)?;
            fs::create_dir_all(path.parent().ok_or_else(|| error("还原路径无效"))?)?;
            path
        }
        Create(p, _) | Copy(_, p) | Move(_, p) | Pack(_, p) | Unpack(_, p) => p.clone(),
    };
    let parent = dst.parent().ok_or_else(|| error("缺少目标目录"))?.to_owned();
    let mut replace = false;
    if dst.symlink_metadata().is_ok() {
        let copying = matches!(step, Copy(..));
        // Case-insensitive volumes can expose the source under the requested spelling.
        let same = src == dst || cfg!(any(windows, target_os = "macos")) && (moving || copying)
            && identity(&src)? == identity(&dst)?;
        if moving && same {
            if src == dst { report.skipped += 1; return Ok(()); }
            // Let the filesystem perform a case-only rename, without trashing the source.
        } else {
            let decision = if copying && same { Decision::KeepBoth } else { control.decide(&dst)? };
            match decision {
                Decision::Skip => { report.skipped += 1; return Ok(()); }
                Decision::KeepBoth => {
                    let folder = dst.is_dir();
                    let base = dst.clone();
                    for i in 1.. { dst = numbered(&base, i, folder); if dst.symlink_metadata().is_err() { break; } }
                }
                Decision::Replace => replace = true,
            }
        }
    }
    if matches!(step, Copy(..) | Move(..) | Restore(_)) { check_tree(&src, &dst)?; }
    let stage = if moving { None } else { Some(Stage::new(&parent)?) };
    let ready = stage.as_ref().map(|s| s.0.join("data")).unwrap_or_else(|| src.clone());
    match step {
        Create(_, true) => fs::create_dir(&ready)?, Create(_, false) => { File::create_new(&ready)?; }
        Copy(from, _) => copy(&from, &ready, control)?,
        Pack(paths, _) => {
            let mut cmd = Command::new(crate::BSDTAR);
            cmd.args(["--format", "zip", "-cf"]).arg(&ready).arg("--");
            for path in paths {
                check_tree(&path, &dst)?;
                cmd.arg(path.strip_prefix(&parent).map_err(|_| error("请在共同父目录中压缩"))?);
            }
            archive(cmd.current_dir(&parent), control)?;
        }
        Unpack(from, _) => {
            fs::create_dir(&ready)?;
            archive(Command::new(crate::BSDTAR).arg("-xf").arg(from).arg("-C").arg(&ready), control)?;
        }
        _ => ()
    }
    control.tick(0)?;
    if replace {
        let previous = trash(&dst, root, control)?;
        report.undo.inverse(Restore(previous))?;
    }
    relocate(&ready, &dst, control)?;
    let inverse = if restore || !moving { Trash(dst.clone()) } else { Move(dst.clone(), src.clone()) };
    report.undo.inverse(inverse)?;
    report.written.push(dst);
    if restore { fs::remove_file(info_file(root, &src))?; }
    Ok(())
}

pub fn run(batch: Batch, root: &Path, control: &Control) -> Report {
    let mut report = Report::default();
    control.state.lock().unwrap().count = batch.0.len();
    for (step, _) in &batch.0 {
        if let Step::Copy(path, _) = step && let Ok(bytes) = size(path, control) {
            control.state.lock().unwrap().total += bytes;
        }
    }
    for (step, expected) in batch.0 {
        if control.tick(0).is_err() { break; }
        let path = step.source().to_owned();
        control.state.lock().unwrap().current = path.clone();
        let result = if expected.is_some_and(|id| identity(&path).ok() != Some(id)) {
            Err(error("原操作目标已变更"))
        } else { execute(step, root, control, &mut report) };
        if let Err(e) = result { report.errors.push(format!("{} · {e}", path.display())); }
        control.state.lock().unwrap().done += 1;
    }
    report.undo.0.reverse();
    report
}
