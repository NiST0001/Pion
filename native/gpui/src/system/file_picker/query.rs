//! Filter drafts stay in the sheet until Apply. Sort header clicks act immediately.
use pion_native_dev::scroll::SmoothViewport;
use super::{browser::Browser, directory::{Group, Query, Sort, Visit}, management::{Cmd, Sheet}, panel::name};
use crate::{controls::primary_activation, glass_window::project_picker::popup_button};
use chrono::{DateTime, Local, NaiveDate};
use gpui::{Context, Div, Window, div, prelude::*, px, rgb};
use std::time::SystemTime;

fn date(s: &str, end: bool) -> Result<Option<SystemTime>, String> {
    if s.trim().is_empty() { return Ok(None); }
    let d = NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").map_err(|_| "日期格式：年-月-日")?;
    let d = if end { d.succ_opt().ok_or("日期超出范围")? } else { d };
    d.and_hms_opt(0,0,0).and_then(|d| d.and_local_timezone(Local).earliest()).map(|v| Some(v.into())).ok_or("日期无效".into())
}
fn format_date(t: Option<SystemTime>, end: bool) -> String {
    t.map(|t| {
        let day = DateTime::<Local>::from(t).date_naive();
        if end { day.pred_opt().unwrap_or(day) } else { day }
    }).map(|v| v.to_string()).unwrap_or_default()
}
fn size(s: &str) -> Result<Option<u64>, String> {
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() { return Ok(None); }
    let (n, suffix) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let factor = match suffix.trim() {
        "" | "b" => 1, "k" | "kb" | "kib" => 1024, "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30, _ => return Err("大小单位：B、K、M、G".into()),
    };
    n.parse::<u64>().ok().and_then(|n| n.checked_mul(factor)).map(Some).ok_or("请输入有效大小".into())
}

const SORTS: [(Sort, &str); 4] = [(Sort::Name,"名称"), (Sort::Kind,"类型"), (Sort::Size,"大小"), (Sort::Modified,"修改时间")];
fn choices(sheet: &mut Sheet, q: &Query, recursive: bool) {
    sheet.choices.clear();
    let mut add = |on, label: &str, cmd| sheet.add(if on { format!("✓ {label}") } else { label.to_owned() }, cmd);
    add(recursive, "搜索子目录", Cmd::Recursive);
    for (kind, title) in [(None, "全部"), (Some(true), "仅文件夹"), (Some(false), "仅文件")] {
        add(q.folders == kind, title, Cmd::Kind(kind));
    }
    for (sort, title) in SORTS { add(q.sort == sort, &format!("按{title}"), Cmd::Sort(sort)); }
    add(q.reverse, "降序", Cmd::Reverse);
    for (group, title) in [(Group::None,"取消分组"), (Group::Kind,"类型分组"), (Group::Day,"日期分组"), (Group::Size,"大小分组"), (Group::Initial,"首字母分组")] {
        add(q.group == group, title, Cmd::Group(group));
    }
    sheet.add("重置筛选和排序", Cmd::Reset);
    sheet.query = Some((q.clone(), recursive));
}

impl Browser {
    pub(super) fn query_command(&mut self, cmd: Cmd, applying: bool, fields: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let draft = self.manager.sheet.as_ref().and_then(|s| s.query.clone());
        let (mut q, mut recursive) = draft.clone().unwrap_or_else(|| (self.dir.query.clone(), self.recursive));
        match cmd {
            Cmd::Filters if !applying => {
                let mut sheet = Sheet::new("搜索范围、筛选与排序", "");
                for (label, value) in [("扩展名 · 使用空格或逗号分隔", q.extensions.join(" ")),
                    ("最小大小 · 如 500K", q.min_size.map(|v| v.to_string()).unwrap_or_default()),
                    ("最大大小 · 如 2G", q.max_size.map(|v| v.to_string()).unwrap_or_default()),
                    ("修改起日 · YYYY-MM-DD", format_date(q.since, false)), ("修改止日 · YYYY-MM-DD", format_date(q.until, true))] {
                    sheet.field(label, value, window, cx);
                }
                choices(&mut sheet, &q, recursive);
                sheet.submit = Some(Cmd::Filters);
                self.present(sheet, window, cx);
                return Ok(());
            }
            Cmd::Filters => {
                q.extensions = fields[0].split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';'))
                    .map(|s| s.trim_start_matches("*.").trim_start_matches('.')).filter(|s| !s.is_empty()).map(str::to_lowercase).collect();
                q.min_size = size(&fields[1])?; q.max_size = size(&fields[2])?;
                q.since = date(&fields[3], false)?; q.until = date(&fields[4], true)?;
                if q.min_size.zip(q.max_size).is_some_and(|(a,b)| a > b) || q.since.zip(q.until).is_some_and(|(a,b)| a >= b) {
                    return Err("请检查大小或日期范围".into());
                }
            }
            Cmd::Kind(kind) => q.folders = kind,
            Cmd::Sort(s) => { if draft.is_none() { q.reverse = q.sort == s && !q.reverse; } q.sort = s; }
            Cmd::Group(group) => q.group = group,
            Cmd::Reverse => q.reverse = !q.reverse,
            Cmd::Recursive => recursive = !recursive,
            Cmd::Reset => { q = Query::default(); recursive = false; }
            _ => unreachable!(),
        }
        if !applying && !matches!(cmd, Cmd::Reset) && let Some(sheet) = self.manager.sheet.as_mut() {
            choices(sheet, &q, recursive);
            return Ok(());
        }
        self.dismiss(window, cx);
        self.dir.query = q;
        if recursive != self.recursive || self.dir.mode == super::Mode::Directory {
            self.recursive = recursive;
            self.visit(self.dir.path.clone(), Visit::Refresh, window, cx);
        } else {
            let marks = self.dir.marks();
            let cursor = self.dir.cursor.map(|i| self.dir.entry(i).path.clone());
            self.filter(cx);
            self.dir.restore(&marks, cursor.as_deref());
            self.reveal(window);
        }
        Ok(())
    }

    pub(super) fn detail_head(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut head = div().flex().w_full().flex_none().gap_2().px_2();
        for (sort, title) in SORTS {
            let active = self.dir.query.sort == sort;
            let label = if active { format!("{title} {}", if self.dir.query.reverse { "↓" } else { "↑" }) } else { title.to_string() };
            head = head.child(popup_button(("file-sort", sort as usize), label, true, self.palette, window, cx)
                .text_size(px(14.)).px_0().min_w_0().h(px(29.))
                .when(sort == Sort::Name, |b| b.flex_1().justify_start())
                .when(sort != Sort::Name, |b| b.w(px(column_width(sort,window))).flex_none())
                .when(active, |b| b.text_color(rgb(self.palette.selection_ink())))
                .on_click(cx.listener(move |this, e, window, cx| {
                    if primary_activation(e) { this.command(Cmd::Sort(sort), window, cx); }
                })));
        }
        head
    }

    pub(super) fn crumbs(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let mut row = div().id("file-crumbs").flex().flex_1().min_w_0().h(px(36.)).gap_1().items_center()
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                if event.button == gpui::MouseButton::Left && event.click_count == 2 {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.edit_address(window, cx);
                }
            }));
        let mut paths = self.dir.path.ancestors().collect::<Vec<_>>();
        paths.reverse();
        for (i, path) in paths.into_iter().enumerate() {
            let target = path.to_owned();
            let button = popup_button(("file-crumb", i), name(path), true, self.palette, window, cx)
                .h(px(30.)).text_size(px(15.)).flex_none().max_w(px(185.)).overflow_hidden()
                .when(path == self.dir.path, |b| b.text_color(rgb(self.palette.selection_ink())))
                .on_click(cx.listener(move |this, event, window, cx| {
                    if primary_activation(event) && target != this.dir.path { this.command(Cmd::Visit(target.clone()), window, cx); }
                }));
            if i > 0 { row = row.child("›"); }
            row = row.child(self.drop_target(button, path.to_owned(), cx));
        }
        row.smooth_x(window, cx, Some(&self.views.crumbs))
    }
}

pub(super) fn column_width(sort: Sort, window: &Window) -> f32 {
    match (sort, window.viewport_size().width < px(640.)) {
        (Sort::Modified, true) => 84., (Sort::Modified, _) => 138., (Sort::Size, _) => 76., _ => 64.,
    }
}
