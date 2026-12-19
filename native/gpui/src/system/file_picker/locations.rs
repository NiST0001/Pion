//! Location enumeration is lazy. Only the named device and network actions
//! can request a mount; ordinary navigation uses the existing directory job.
use super::{browser::Browser, directory::{self, Mode, Visit}, management::{Cmd, Rows, Sheet}, panel::name};
use gpui::{Context, Window};
use oneiron_files::desktop;
use std::{collections::BTreeMap, path::{Path,PathBuf}};

#[derive(Default)]
pub(super) struct Locations {
    branches: BTreeMap<PathBuf, Vec<PathBuf>>,
    root: PathBuf,
    device_pending: bool,
}

impl Locations {
    fn node(&self, path: &Path, indent: usize, sheet: &mut Sheet) {
        let children = self.branches.get(path);
        let arrow = if children.is_some() { "▾" } else { "▸" };
        sheet.add(format!("{}{} {}", "　".repeat(indent), arrow, name(path)), Cmd::Tree(path.to_owned()));
        sheet.add("进入", Cmd::Visit(path.to_owned()));
        if let Some(children) = children {
            for child in children { self.node(child, indent + 1, sheet); }
        }
    }
}

impl Browser {
    pub(super) fn in_bin(&self) -> bool {
        self.picker.borrow().files.bin().as_ref() == Some(&self.dir.path)
    }
    fn tree_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut sheet = Sheet::new("目录树", self.locations.root.display().to_string());
        if let Some(prev) = &self.manager.sheet { sheet.scroll = prev.scroll.clone(); }
        sheet.rows = Some(Rows::Tree);
        self.locations.node(&self.locations.root, 0, &mut sheet);
        self.present(sheet, window, cx);
    }
    pub(super) fn location_command(&mut self, cmd: Cmd, value: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        match cmd {
            Cmd::Recent => {
                let mut sheet = Sheet::new("最近访问", "");
                sheet.rows = Some(Rows::Recent);
                for path in self.picker.borrow().files.recent() { sheet.add(path.display().to_string(), Cmd::Visit(path.clone())); }
                self.present(sheet, window, cx);
            }
            Cmd::Bin => {
                let bin = self.picker.borrow().files.bin().ok_or("回收站路径未配置")?;
                self.dismiss(window, cx);
                self.visit(bin, Visit::Open, window, cx);
            }
            Cmd::Tree(path) => {
                if self.manager.sheet.as_ref().is_none_or(|s| s.rows != Some(Rows::Tree)) {
                    self.locations.root = path.clone();
                    self.locations.branches.clear();
                    self.tree_sheet(window, cx);
                } else if self.locations.branches.remove(&path).is_some() {
                    self.tree_sheet(window, cx);
                    return Ok(());
                }
                let hidden = self.dir.hidden;
                self.sheet_job(window, cx, move || directory::scan(path, Mode::Directory), move |this, result, window, cx| {
                    let Some(sheet) = this.manager.sheet.as_mut() else { return };
                    match result {
                        Ok(list) => {
                            this.locations.branches.insert(list.path, list.entries.iter().filter(|e| hidden || !e.hidden).map(|e| e.path.clone()).collect());
                            this.tree_sheet(window, cx);
                        }
                        Err(e) => sheet.error = Some(e.to_string()),
                    }
                });
            }
            Cmd::Locations => {
                let home = self.home.clone();
                let mut sheet = Sheet::new("位置与设备", "");
                sheet.add("最近访问", Cmd::Recent);
                sheet.add("回收站", Cmd::Bin);
                sheet.add("目录树", Cmd::Tree(self.dir.path.clone()));
                sheet.add("连接网络位置…", Cmd::Connect);
                self.present(sheet, window, cx);
                self.sheet_job(window, cx, move || (desktop::common(&home), desktop::volumes()), |this, (common, volumes), _, _| {
                    let Some(sheet) = this.manager.sheet.as_mut() else { return };
                    for (label, path) in common { sheet.add(label, Cmd::Visit(path)); }
                    match volumes {
                        Ok(volumes) => for v in volumes {
                            if let Some(mount) = v.mount {
                                sheet.add(format!("{}　{}", v.label, mount.display()), Cmd::Visit(mount.clone()));
                                if mount.parent().is_some() { sheet.add(format!("卸载 {}", v.device), Cmd::Device("unmount".into(), v.device)); }
                            } else {
                                sheet.add(format!("挂载 {}", v.label), Cmd::Device("mount".into(), v.device));
                            }
                        }
                        Err(e) => sheet.error = Some(e),
                    }
                });
            }
            Cmd::Device(..) | Cmd::Connect => {
                if self.locations.device_pending { return Ok(()); }
                let location = value.trim().to_string();
                self.locations.device_pending = true;
                let request = self.manager.revision;
                self.background(window, cx, move || match cmd {
                    Cmd::Device(action, path) => desktop::device(&action, &path),
                    _ => desktop::connect(&location),
                }, move |this, result, window, cx| {
                    this.locations.device_pending = false;
                    if this.manager.revision != request || this.manager.sheet.is_none() { return; }
                    match result {
                        Ok(Some(path)) => { this.dismiss(window, cx); this.visit(path, Visit::Open, window, cx); }
                        Ok(None) => this.command(Cmd::Locations, window, cx),
                        Err(e) => this.manager.sheet.as_mut().unwrap().error = Some(e),
                    }
                });
            }
            _ => unreachable!(),
        }
        Ok(())
    }
}
