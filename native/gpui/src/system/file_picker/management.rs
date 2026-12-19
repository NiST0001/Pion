//! Window adapter for the shared file commands. A form owns a snapshot of the
//! clicked paths; confirming a form never submits a picker result.
use super::{browser::Browser, directory::Visit, panel::{name, input}};
use crate::{controls::{SmoothScrollHandle, primary_activation}, glass_window::project_picker::popup_button,
    p4_models::panel_style as style};
use gpui::{ClipboardItem, Context, Div, Entity, Window, div, prelude::*, px, rgb};
use gpui_base::input::InputState;
use oneiron_files::session::History;
use oneiron_files::transfer::{self, Batch, Control, Decision, Step};
use std::{path::PathBuf, sync::Arc, time::{Instant, Duration}};

#[derive(Clone)]
pub(super) enum Cmd {
    NewFile, NewDir, ShowFiles, Rename, Copy, Cut, Paste, CopyPath, Trash, Restore, Delete, Undo, Redo,
    Open, OpenWith, Properties, Pack, Unpack, Favorite, Preview, Back, Apply,
    Filters, Locations, Visit(PathBuf), Device(String, String), Connect, Recent, Bin,
    Kind(Option<bool>), Sort(super::directory::Sort), Group(super::directory::Group), Reverse, Recursive, Reset,
    Tree(PathBuf),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Rows { Tree, Recent }

pub(super) struct Sheet {
    pub title: String, pub text: String, pub fields: Vec<(&'static str, Entity<InputState>)>,
    pub choices: Vec<(String, Cmd)>, pub submit: Option<Cmd>, pub scroll: SmoothScrollHandle,
    pub rows: Option<Rows>,
    pub error: Option<String>, pub query: Option<(super::directory::Query, bool)>,
}
impl Sheet {
    pub fn new(title: impl Into<String>, text: impl Into<String>) -> Self {
        Self { title: title.into(), text: text.into(), fields: vec![], choices: vec![], submit: None,
            scroll: Default::default(), rows: None, error: None, query: None }
    }
    pub fn add(&mut self, name: impl Into<String>, cmd: Cmd) { self.choices.push((name.into(), cmd)); }
    pub fn field(&mut self, label: &'static str, value: String, window: &mut Window, cx: &mut Context<Browser>) {
        self.fields.push((label, cx.new(|cx| InputState::new(window, cx).placeholder(label).default_value(value))));
    }
}

#[derive(Default)]
pub(super) struct Manager {
    pub revision: u64,
    pub sheet: Option<Sheet>, pub targets: Vec<PathBuf>, pub running: Option<(Arc<Control>, Instant)>,
    pub message: Option<String>, pub after: Vec<PathBuf>,
}

pub(super) fn paths_text(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n")
}

impl super::LocalFilePicker {
    pub(super) fn copy_files(&mut self, paths: Vec<PathBuf>, cut: bool) -> ClipboardItem {
        let mut item = ClipboardItem::new_string_with_metadata(paths_text(&paths), if cut { "cut" } else { "copy" }.into());
        item.entries.push(gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(paths.into_iter().collect())));
        // These GPUI ports write only the string and metadata of a mixed item.
        // Keep the original paths in the picker; plain text stays plain text.
        #[cfg(any(windows, target_os = "macos"))]
        { self.copied_files = Some(item.clone()); }
        item
    }

    pub(super) fn paste_paths<'a>(&'a self, item: &'a ClipboardItem) -> Option<(&'a [PathBuf], bool)> {
        use gpui::ClipboardEntry::{ExternalPaths, String};
        let entries = item.entries();
        #[cfg(any(windows, target_os = "macos"))]
        let entries = if let [String(_)] = entries && let Some(local) = &self.copied_files
            && entries.first() == local.entries().first() { local.entries() } else { entries };
        let paths = entries.iter().find_map(|entry| match entry { ExternalPaths(p) => Some(p.paths()), _ => None })?;
        let cut = entries.iter().any(|entry| matches!(entry, String(s) if s.metadata.as_deref() == Some("cut")));
        (!paths.is_empty()).then_some((paths, cut))
    }
}

impl Browser {
    pub(super) fn background<T: Send + 'static>(&self, window: &mut Window, cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        receive: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static) {
        let task = cx.background_executor().spawn(async move { work() });
        let job = cx.spawn_in(window, async move |owner, cx| {
            let result = task.await;
            let _ = owner.update_in(cx, |this, window, cx| {
                if this.current() { receive(this, result, window, cx); cx.notify(); }
            });
        });
        let mut picker = self.picker.borrow_mut();
        picker.reads.retain(|t| !t.is_ready());
        picker.reads.push(job);
    }

    pub(super) fn sheet_job<T: Send + 'static>(&mut self, window: &mut Window, cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        receive: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static) {
        self.manager.revision += 1;
        let request = self.manager.revision;
        self.background(window, cx, work, move |this, result, window, cx| {
            if this.manager.revision == request && this.manager.sheet.is_some() {
                receive(this, result, window, cx);
            }
        });
    }

    pub(super) fn present(&mut self, sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input)) = sheet.fields.first() {
            input.update(cx, |s, cx| { s.focus(window, cx); s.select_all(window, cx); });
        } else { window.focus(&self.list, cx); }
        self.manager.revision += 1;
        self.manager.sheet = Some(sheet);
        cx.notify();
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.manager.sheet = None;
        window.focus(&self.list, cx);
        cx.notify();
    }

    pub(super) fn management_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use Cmd::*;
        let event = &pion_native_dev::shortcuts::local_event(event);
        let m = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let cmd = match (m.control || m.platform, m.shift, key) {
            _ if m.alt => return false,
            (true, true, "n") => NewDir, (true, false, "n") => NewFile,
            (true, false, "c") => Copy, (true, true, "c") => CopyPath, (true, false, "x") => Cut,
            (true, false, "v") => Paste, (true, false, "z") => Undo, (true, true, "z") => Redo, (false, false, "f2") => Rename,
            (false, false, "delete") => Trash, (false, true, "delete") => Delete,
            (false, false, "space") => Preview, (true, false, "i") => Properties,
            (true, true, "f") => Filters,
            (false, true, "f10") => {
                if !event.is_held { self.menu(self.dir.marks(), window, cx); }
                return true;
            }
            (true, _, "=" | "+" | "-" | "0") => {
                self.zoom_view(match key { "-" => -1, "0" => 0, _ => 1 }, window, cx);
                return true;
            }
            _ => return false,
        };
        if !event.is_held { self.command(cmd, window, cx); }
        true
    }

    pub(super) fn menu(&mut self, targets: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        use Cmd::*;
        if !self.current() || self.composing(window, cx) { return; }
        cx.stop_propagation();
        let mut menu = Sheet::new(if targets.is_empty() { "文件管理".to_owned() } else { format!("已选 {} 项", targets.len()) },
            if targets.len() == 1 { paths_text(&targets) } else { self.dir.path.display().to_string() });
        if targets.len() == 1 {
            let path = &targets[0];
            let folder = self.dir.rows.find(path).map_or(true, |i| self.dir.entry(i).folder);
            if folder { menu.add("收藏文件夹", Favorite); }
            else { menu.add("打开方式…", OpenWith); }
            menu.add("快速预览", Preview);
            menu.add("系统打开", Open);
            if !folder && oneiron_files::preview::archive(path) { menu.add("解压到文件夹", Unpack); }
        }
        if !targets.is_empty() {
            for (title, cmd) in [("复制", Copy), ("剪切", Cut), ("复制路径", CopyPath),
                (if targets.len() == 1 { "重命名" } else { "批量重命名" }, Rename), ("压缩为 ZIP", Pack), ("属性", Properties)] {
                menu.add(title, cmd);
            }
            if self.in_bin() { menu.add("还原", Restore); } else { menu.add("移到回收站", Trash); }
            menu.add("永久删除…", Delete);
        }
        menu.add("新建文件夹", NewDir); menu.add("新建文件", NewFile); menu.add("粘贴", Paste);
        if self.picker.borrow().files.can_undo() { menu.add("撤销上次操作", Undo); }
        if self.picker.borrow().files.can_redo() { menu.add("重做", Redo); }
        if self.dir.mode == super::Mode::Directory {
            menu.add(if self.show_files { "仅列文件夹" } else { "同时显示文件" }, ShowFiles);
        }
        menu.add("位置与设备", Locations);
        self.manager.targets = targets;
        self.present(menu, window, cx);
    }

    pub(super) fn command(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current() || self.composing(window, cx) { return; }
        if self.manager.sheet.is_none() {
            self.manager.targets = if let Some(quick) = &self.quick { vec![quick.path.clone()] }
                else if matches!(cmd, Cmd::Preview) && let Some(i) = self.dir.cursor { vec![self.dir.entry(i).path.clone()] }
                else { self.dir.marks() };
        }
        let result = self.execute(cmd, window, cx);
        if let Err(error) = result {
            if let Some(sheet) = &mut self.manager.sheet { sheet.error = Some(error); }
            else { self.issue = Some(error); }
        }
        cx.notify();
    }

    fn execute(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        use Cmd::*;
        let targets = self.manager.targets.clone();
        let first = || targets.first().cloned().ok_or_else(|| "请选择文件或目录".to_string());
        let base = self.dir.path.clone();
        let applying = matches!(cmd, Apply);
        let mut values = vec![];
        let cmd = if applying {
            let Some(sheet) = &self.manager.sheet else { return Ok(()) };
            values = sheet.fields.iter().map(|(_, v)| v.read(cx).value().to_string()).collect();
            sheet.submit.clone().unwrap_or(Back)
        } else { cmd };
        if !applying {
            let prompt = match cmd {
                NewDir => Some(("新建文件夹", "目录名", "新建文件夹".into())),
                NewFile => Some(("新建文件", "文件名", "新建文件.txt".into())),
                Rename if targets.len() > 1 => Some(("批量重命名", "{name} 原名 · {n} 序号 · {ext} 扩展名", "{name}-{n}{ext}".into())),
                Rename => Some(("重命名", "新名称", first()?.file_name().unwrap().to_string_lossy().into_owned())),
                OpenWith => Some(("打开方式", "应用程序名称或绝对路径", String::new())),
                Pack => Some(("压缩为 ZIP", "文件名", format!("{}.zip", name(&first()?)))),
                Delete => Some(("永久删除这些项目？此操作无法撤销", "", String::new())),
                Connect => Some(("连接网络位置", if cfg!(windows) { r"smb:// 或 \\服务器\共享目录" } else { "smb:// 或 sftp://" }, String::new())),
                _ => None,
            };
            if let Some((title, label, initial)) = prompt {
                if matches!(cmd, Delete) { first()?; }
                let mut sheet = Sheet::new(title, if matches!(cmd, NewDir | NewFile) { base.display().to_string() } else { paths_text(&targets) });
                if !label.is_empty() { sheet.field(label, initial, window, cx); }
                sheet.submit = Some(cmd);
                self.present(sheet, window, cx);
                return Ok(());
            }
        }
        let value = || values.first().map(String::as_str).unwrap_or_default();
        let target = |s| transfer::target(&base, s).map_err(|e| e.to_string());
        let batch = match cmd {
            NewDir | NewFile => Batch::new([Step::Create(target(value())?, matches!(cmd, NewDir))]),
            Rename => {
                let mut steps = vec![];
                for (i, src) in targets.iter().enumerate() {
                    let folder = self.dir.rows.find(src).is_some_and(|row| self.dir.entry(row).folder);
                    let dst = if targets.len() == 1 { transfer::target(src.parent().unwrap(), value()) }
                        else { transfer::renamed(src, value(), i + 1, folder) }.map_err(|e| e.to_string())?;
                    if dst != *src { steps.push(Step::Move(src.clone(), dst)); }
                }
                Batch::new(steps)
            }
            Copy | Cut | CopyPath => {
                first()?;
                let item = if matches!(cmd, CopyPath) { ClipboardItem::new_string(paths_text(&targets)) }
                    else { self.picker.borrow_mut().copy_files(targets, matches!(cmd, Cut)) };
                cx.write_to_clipboard(item);
                self.dismiss(window, cx);
                return Ok(());
            }
            Paste => {
                self.dismiss(window, cx);
                self.paste_files(window, cx);
                return Ok(());
            }
            Undo | Redo => {
                self.submit(if matches!(cmd, Undo) { History::Undo } else { History::Redo }, Batch::default(), window, cx);
                return Ok(());
            }
            Trash | Delete | Restore => {
                first()?;
                Batch::new(targets.into_iter().map(|p| match cmd { Delete => Step::Delete(p), Restore => Step::Restore(p), _ => Step::Trash(p) }))
            }
            Pack => { first()?; Batch::new([Step::Pack(targets, target(value())?)]) }
            Unpack => {
                let src = first()?;
                let dst = src.with_file_name(src.file_stem().unwrap());
                Batch::new([Step::Unpack(src, dst)])
            }
            ShowFiles => {
                self.show_files = !self.show_files;
                self.dismiss(window, cx);
                self.visit(base, super::directory::Visit::Refresh, window, cx);
                return Ok(());
            }
            Back => { self.dismiss(window, cx); return Ok(()); }
            Visit(path) => { self.dismiss(window, cx); self.visit(path, super::directory::Visit::Open, window, cx); return Ok(()); }
            Favorite => { let path = first()?; self.dismiss(window, cx); self.edit_favorite(path, window, cx); return Ok(()); }
            Preview => { let path = first()?; self.dismiss(window, cx); self.quick_look(path, window, cx); return Ok(()); }
            Properties => {
                first()?;
                self.present(Sheet::new("属性", paths_text(&targets)), window, cx);
                self.sheet_job(window, cx, move || oneiron_files::preview::properties(&targets), |this, text, _, _| {
                    this.manager.sheet.as_mut().unwrap().text = text;
                });
                return Ok(());
            }
            Open | OpenWith => {
                let path = first()?;
                let app = if matches!(cmd, Open) { "xdg-open" } else { value().trim() }.to_owned();
                self.dismiss(window, cx);
                self.background(window, cx, move || oneiron_files::desktop::open(&app, &path), |this, result, _, _| {
                    if let Some(view) = &mut this.quick { view.error = result.err(); }
                    else { this.issue = result.err(); }
                });
                return Ok(());
            }
            Filters | Kind(_) | Sort(_) | Group(_) | Reverse | Recursive | Reset => return self.query_command(cmd, applying, values, window, cx),
            Locations | Device(..) | Connect | Recent | Bin | Tree(_) =>
                return self.location_command(cmd, value(), window, cx),
            Apply => unreachable!(),
        };
        self.start_batch(batch, window, cx);
        Ok(())
    }

    fn paste_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let read = cx.read_from_clipboard_async();
        let job = cx.spawn_in(window, async move |owner, cx| {
            let item = read.await.ok().flatten();
            let _ = owner.update_in(cx, |this, window, cx| {
                if !this.current() || generation != this.generation { return; }
                let picker = this.picker.borrow();
                let Some((paths, cut)) = item.as_ref().and_then(|item| picker.paste_paths(item)) else {
                    this.issue = Some("剪贴板中没有本机文件".into()); cx.notify(); return;
                };
                if this.manager.running.is_none() && this.manager.sheet.is_none() && this.editor.is_none() {
                    let batch = Batch::transfer(paths, &this.dir.path, cut);
                    drop(picker);
                    this.start_batch(batch, window, cx);
                }
            });
        });
        self.picker.borrow_mut().reads.push(job);
    }

    pub(super) fn start_batch(&mut self, batch: Batch, window: &mut Window, cx: &mut Context<Self>) {
        if !batch.is_empty() { self.submit(History::Edit, batch, window, cx); }
        else { self.dismiss(window, cx); }
    }

    fn submit(&mut self, history: History, batch: Batch, window: &mut Window, cx: &mut Context<Self>) {
        if self.manager.running.is_some() { return; }
        self.dismiss(window, cx);
        let job = match self.picker.borrow_mut().files.begin(history, batch) {
            Ok(job) => job, Err(e) => { self.issue = Some(e.to_string()); return; }
        };
        self.manager.running = Some((job.control.clone(), Instant::now()));
        self.issue = None;
        self.background(window, cx, move || job.run(), |this, mut report, window, cx| {
            this.manager.running = None;
            this.picker.borrow_mut().files.complete(&mut report);
            if this.dir.mode == super::Mode::Directory && !report.written.is_empty() { this.show_files = true; }
            this.manager.after = report.written;
            this.manager.message = if !report.errors.is_empty() { Some(report.errors.join("\n")) }
                else if report.skipped > 0 { Some(format!("跳过 {} 项", report.skipped)) } else { None };
            this.visit(this.dir.path.clone(), Visit::Refresh, window, cx);
        });
        cx.spawn_in(window, async move |owner, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(90)).await;
                if !owner.update_in(cx, |this, _, cx| {
                    if this.manager.running.is_none() || !this.current() { return false; }
                    cx.notify(); true
                }).unwrap_or(false) { break; }
            }
        }).detach();
    }

    pub(super) fn sheet_view(&self, sheet: &Sheet, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let p = self.palette;
        let mut body = div().flex().flex_col().flex_none().gap_2().w_full().min_w_0();
        if !sheet.text.is_empty() { body = body.child(div().w_full().whitespace_normal().text_size(px(16.)).text_color(rgb(p.colors().muted)).child(sheet.text.clone())); }
        let mut fields = div().flex().flex_wrap().w_full().gap_2();
        for (label, field) in &sheet.fields {
            fields = fields.child(div().min_w_0().w(px(258.)).max_w_full().flex_grow(1.).child(*label).child(input(field, p)));
        }
        let mut commands = div().flex().flex_wrap().gap_2().w_full();
        let command = |i: usize, label: &String, cmd: &Cmd, window: &mut Window, cx: &mut Context<Self>| {
            let act = cmd.clone();
            popup_button(("file-command", i), label.clone(), true, p, window, cx).max_w_full().overflow_hidden()
                .on_click(cx.listener(move |this, event, window, cx| {
                    if primary_activation(event) { this.command(act.clone(), window, cx); }
                }))
        };
        if let Some(rows) = sheet.rows {
            let columns = if rows == Rows::Tree { 2 } else { 1 };
            let owner = cx.weak_entity();
            let layer = crate::controls::content_glass::picker_option(window);
            commands = commands.child(crate::controls::RowBand::new(sheet.choices.len().div_ceil(columns), 38., 4., move |rows, _, window, cx| {
                owner.update(cx, |this, cx| {
                    let Some(sheet) = &this.manager.sheet else { return vec![] };
                    rows.map(|row| {
                        let mut line = div().flex().size_full().gap_2();
                        for i in row * columns..(row + 1) * columns {
                            if let Some((label, cmd)) = sheet.choices.get(i) {
                                let key = gpui::ElementId::from(("location-choice",i));
                                let action = cmd.clone();
                                let b = crate::workbench_controls::button(key.clone(), label.clone(), p)
                                    .h(px(38.)).min_w_0().overflow_hidden().justify_start().cursor_pointer().rounded(px(10.));
                                let b = style::glass_feedback(b, key, 0, true, false, p, |lift| layer(10.,lift), window, cx);
                                line = line.child(style::Projected(b).when(i % columns == 0, |b| b.flex_1())
                                    .on_click(cx.listener(move |this, e, window, cx| {
                                        if primary_activation(e) { this.command(action.clone(), window, cx); }
                                    })));
                            }
                        }
                        line.into_any_element()
                    }).collect()
                }).unwrap_or_default()
            }));
        } else {
            for (i, (label, cmd)) in sheet.choices.iter().enumerate() {
                commands = commands.child(command(i, label, cmd, window, cx));
            }
        }
        let mut footer = div().flex().items_center().gap_2().flex_none().justify_end();
        if let Some(error) = &sheet.error { footer = footer.child(div().min_w_0().flex_1().text_color(rgb(p.selection_ink())).child(error.clone())); }
        footer = footer.child(popup_button("file-sheet-back", "返回", true, p, window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))));
        if let Some(cmd) = &sheet.submit {
            let label = match cmd { Cmd::Delete => "确认永久删除", Cmd::Filters => "应用", _ => "确认" };
            footer = footer.child(popup_button("file-sheet-apply", label, true, p, window, cx).text_color(rgb(p.selection_ink()))
                .on_click(cx.listener(|this, e, window, cx| { if primary_activation(e) { this.command(Cmd::Apply, window, cx); } })));
        }
        div().id("file-manager-sheet").size_full().flex().flex_col().p_4().gap_3().track_focus(&self.list)
            .capture_key_down(cx.listener(Self::key)).child(div().text_size(px(21.)).child(sheet.title.clone()))
            .child(style::scroll_viewport("file-sheet-items", &sheet.scroll, p, cx).flex_1().min_h_0().child(body.child(commands).child(fields))).child(footer)
    }

    pub(super) fn transfer_view(&self, control: &Arc<Control>, started: Instant, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let s = control.snapshot();
        let speed = s.bytes as f64 / started.elapsed().as_secs_f64().max(0.01);
        let fraction = if s.total > 0 { s.bytes as f32 / s.total as f32 } else { s.done as f32 / s.count.max(1) as f32 };
        let mut message = format!("{} / {} 项　{} / {}", s.done, s.count, bytes(s.bytes), bytes(s.total));
        if speed > 0. && !s.paused { message.push_str(&format!("　{}/秒　剩余约 {:.0} 秒", bytes(speed as u64), s.total.saturating_sub(s.bytes) as f64 / speed)); }
        let mut buttons = div().flex().flex_wrap().gap_2();
        let mut options = vec![];
        if let Some(dest) = &s.conflict {
            message = format!("目标已存在：{}", dest.display());
            options.extend([("跳过", Some(Decision::Skip)), ("保留两份", Some(Decision::KeepBoth)), ("替换", Some(Decision::Replace))]);
        } else { options.push((if s.paused { "继续" } else { "暂停" }, None)); }
        options.push(("取消任务", None));
        for (label, decision) in options {
            let task = control.clone();
            buttons = buttons.child(popup_button(label, label, !s.cancelled, self.palette, window, cx).on_click(cx.listener(move |_, event, _, cx| {
                if !primary_activation(event) { return; }
                if let Some(choice) = decision { task.answer(choice); }
                else if label == "取消任务" { task.cancel(); } else { task.pause(!s.paused); }
                cx.notify();
            })));
        }
        div().id("file-task").size_full().flex().flex_col().justify_center().p_4().gap_3().track_focus(&self.list)
            .capture_key_down(cx.listener(Self::key)).child(div().truncate().child(s.current.display().to_string()))
            .child(div().w_full().h(px(6.)).bg(rgb(0x383838)).child(div().h_full().bg(rgb(0xffffff)).w(gpui::relative(fraction.min(1.)))))
            .child(div().whitespace_normal().child(message)).child(buttons)
    }
}

pub(super) fn bytes(n: u64) -> String {
    if n < 1024 { return format!("{n} B"); }
    let mut value = n as f64;
    for unit in ["KiB", "MiB", "GiB", "TiB"] {
        value /= 1024.;
        if value < 1024. || unit == "TiB" { return format!("{value:.1} {unit}"); }
    }
    unreachable!()
}
