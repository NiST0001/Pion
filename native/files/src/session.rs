//! Host-neutral, per-window state. A host sends the owned Job to its executor,
//! presents its Control, then returns the Report here before the next operation.
use crate::transfer::{self, Batch, Control, Report};
use std::{path::{Path, PathBuf}, sync::Arc};

pub struct Session {
    trash: Option<PathBuf>,
    recent: Vec<PathBuf>,
    undo: Vec<Batch>,
    redo: Vec<Batch>,
    active: Option<(History, Arc<Control>)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum History { Edit, Undo, Redo }

pub struct Job {
    pub control: Arc<Control>,
    batch: Batch,
    root: PathBuf,
}
impl Job {
    pub fn run(self) -> Report { transfer::run(self.batch, &self.root, &self.control) }
}

impl Default for Session {
    fn default() -> Self { Self::new(transfer::trash_root().ok()) }
}

impl Session {
    pub fn new(trash: Option<PathBuf>) -> Self {
        Self { trash, recent: vec![], undo: vec![], redo: vec![], active: None }
    }
    pub fn visit(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
    }
    pub fn recent(&self) -> &[PathBuf] { &self.recent }
    pub fn bin(&self) -> Option<PathBuf> { self.trash.as_ref().map(|p| p.join("files")) }
    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }
    pub fn cancel(&self) { if let Some((_, task)) = &self.active { task.cancel(); } }

    pub fn begin(&mut self, history: History, batch: Batch) -> Result<Job, &'static str> {
        let root = self.trash.clone().ok_or("回收站路径未配置")?;
        let batch = match history {
            History::Edit => batch,
            History::Undo => self.undo.pop().ok_or("暂无可撤销的操作")?,
            History::Redo => self.redo.pop().ok_or("暂无可重做的操作")?,
        };
        let control = Arc::new(Control::default());
        self.active = Some((history, control.clone()));
        Ok(Job { control, batch, root })
    }
    pub fn complete(&mut self, report: &mut Report) {
        let Some((history, _)) = self.active.take() else { return };
        if history == History::Edit { self.redo.clear(); }
        if report.undo.is_empty() { return; }
        let stack = if history == History::Undo { &mut self.redo } else { &mut self.undo };
        stack.push(std::mem::take(&mut report.undo));
    }
}
