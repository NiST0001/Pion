use pion_native_dev::scroll::SmoothViewport;
use super::*;

impl CreationPanel {
    pub(crate) fn new(tickets: Rc<Cell<u64>>) -> Self {
        Self {
            #[cfg(feature = "creation")] hover: hover::Hover::new(tickets.clone()),
            #[cfg(feature = "creation")] activity: Default::default(),
            wire: BusinessPanelState::new("creation", tickets), enabled: false, palette: NativePalette::default(),
            page: CreationPage::Home, scroll: ScrollHandle::new(), settings: Value::Null, data: json!({}),
            people: vec![], selected: String::new(), form: json!({}), fields: BTreeMap::new(), bodies: BTreeMap::new(),
            error: None, notice: None, refresh: false, opening: None,
            #[cfg(feature = "creation")] mention: None,
            #[cfg(feature = "creation")] picker: style::PanelPicker::default().with_text_size(type_px(18.)),
            #[cfg(feature = "creation")] import: None,
            #[cfg(feature = "creation")] asset_menu: None,
            #[cfg(feature = "creation")] asset_grid: Default::default(),
            #[cfg(feature = "creation")] video: Default::default(),
            #[cfg(feature = "creation")] board: Default::default(),
            #[cfg(feature = "creation")] audition: Default::default(),
            #[cfg(feature = "creation")] image_desk: Default::default(),
            #[cfg(feature = "creation")] image_editor: None,
        }
    }

    pub(crate) fn available(&self) -> bool {
        cfg!(feature = "creation") && self.wire.scope().active && self.settings["installed"] == true && self.settings["enabled"] == true
    }
    pub(crate) fn page(&self) -> CreationPage { self.page }
    pub(crate) fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette { self.palette = palette; cx.notify(); }
    }
    pub(crate) fn set_input_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.enabled == enabled { return; }
        self.enabled = enabled;
        #[cfg(feature = "creation")]
        if !enabled { self.mention = None; self.picker.retire(); self.audition.stop(); self.video.stop(); self.board.cancel(); self.image_desk.cancel(); }
        #[cfg(feature = "creation")]
        if enabled && !self.wire.busy() { self.resume(cx); }
        cx.notify();
    }
    pub(crate) fn settings_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.fields.values().any(|field| field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
            || self.bodies.values().any(|field| field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()))
    }
    pub(super) fn release(&mut self, _cx: &mut Context<Self>) {
        self.select("");
        self.data = json!({});
        self.people.clear();
        self.opening = None;
        self.refresh = false;
        #[cfg(feature = "creation")] {
            self.clear_activity(_cx);
            self.video.stop();
            self.video = Default::default();
            self.board = Default::default();
            self.image_desk.cancel();
            self.image_editor = None;
            self.form = json!({});
        }
    }
    pub(crate) fn set_scope(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        if self.wire.scope() == &scope { return; }
        self.bind(scope, cx);
        if self.wire.scope().active { self.refresh(cx); }
    }
    pub(crate) fn bind(&mut self, scope: BusinessScope, cx: &mut Context<Self>) {
        #[cfg(feature = "creation")] self.hover.set_scope(scope.clone());
        self.wire.set_scope(scope);
        self.settings = Value::Null;
        self.release(cx);
        cx.notify();
    }
    pub(crate) fn can_dispatch(&self, request: &BusinessRequest) -> bool {
        #[cfg(feature = "creation")]
        if self.hover.wire.can_dispatch(request) || self.hover.models.can_dispatch(request) { return true; }
        self.wire.can_dispatch(request)
    }
    // Retain the editor's original revision for a three-way merge on Save.
    pub(super) fn editing_entity(&self) -> bool {
        self.form["entity"].is_object() || self.form["type"].is_object()
    }
    pub(crate) fn project_changed(&mut self, id: &str, revision: u64, cx: &mut Context<Self>) -> bool {
        if !self.available() || self.page == CreationPage::Settings { return false; }
        if self.page == CreationPage::Home { if self.enabled { self.refresh(cx); } return false; }
        let project = &self.data["project"];
        if project["id"] != id || project["revision"].as_u64().is_some_and(|r| r >= revision) { return false; }
        if self.editing_entity() {
            self.notice = Some(format!("协作者已更新到修订 {revision}，保存时将合并改动。"));
            cx.notify();
            return false;
        }
        if self.enabled { self.refresh(cx); } else { self.refresh = true; }
        self.page != CreationPage::Permissions
    }
    pub(crate) fn owner_closed(&mut self, epoch: u64, cx: &mut Context<Self>) {
        #[cfg(feature = "creation")] self.hover.owner_closed(epoch);
        #[cfg(feature = "creation")]
        if self.wire.scope().epoch == epoch { self.clear_activity(cx); }
        self.wire.owner_closed(epoch);
        self.resume(cx);
    }
    pub(crate) fn rejected(&mut self, ticket: u64, cx: &mut Context<Self>) {
        #[cfg(feature = "creation")]
        if self.reject_preview(ticket) { self.request_review(cx); cx.notify(); return; }
        #[cfg(feature = "creation")] self.finish_activity(ticket, cx);
        self.wire.rejected(ticket);
        self.opening = None;
        self.resume(cx);
    }
    fn resume(&mut self, cx: &mut Context<Self>) {
        if !self.wire.busy() {
            #[cfg(feature = "creation")] {
                self.video.pending_drop = None;
                self.resume_properties(cx);
            }
            if self.refresh && self.enabled { self.refresh(cx); }
        }
        cx.notify();
    }
    pub(super) fn switch_page(&mut self, page: CreationPage, object: &str, _project: Option<&str>) {
        #[cfg(feature = "creation")]
        match self.page {
            CreationPage::Video => self.video.stop(),
            CreationPage::Nodes => { self.board.cancel(); self.video.stop(); }
            CreationPage::Images => { self.image_desk.cancel(); self.park_image_editor(); }
            _ => {}
        }
        self.page = page;
        self.select(object);
        #[cfg(feature = "creation")]
        if _project.is_some_and(|id| self.data["project"]["id"] != id) {
            self.image_editor = None;
        } else if page == CreationPage::Images && let Some(editor) = self.image_editor.take() {
            if let Value::Object(values) = editor.values {
                for (key, value) in values { self.form[key] = value; }
            }
            self.fields = editor.fields;
            if let Some(prompt) = editor.prompt { self.bodies.insert("image.prompt".into(), prompt); }
            if object.is_empty() { self.selected = editor.selected; }
        }
        self.scroll.set_offset(Default::default());
        self.error = None;
        self.notice = None;
    }
    pub(crate) fn show(&mut self, page: CreationPage, cx: &mut Context<Self>) {
        #[cfg(feature = "creation")]
        if self.page == page && matches!(page, CreationPage::Images | CreationPage::Video | CreationPage::Nodes) && self.jobs_visible() {
            self.show_jobs(false);
            cx.notify();
            return;
        }
        self.mount_page(page, true, cx);
    }

    pub(crate) fn mount_page(&mut self, page: CreationPage, refresh: bool, cx: &mut Context<Self>) {
        if self.page != page {
            #[cfg(feature = "creation")]
            if matches!(self.page, CreationPage::Video | CreationPage::Nodes) {
                self.board.cancel();
                if !self.finish_properties_before(page, cx) { return; }
            }
            self.opening = None;
            self.switch_page(page, "", None);
        }
        if page == CreationPage::Images { self.form["catalogRead"] = Value::Null; }
        if refresh { self.refresh(cx); }
        cx.notify();
    }
    pub(crate) fn has_project(&self) -> bool { self.data["project"]["id"].is_string() }
    fn needs_project(&self) -> bool {
        use CreationPage::*;
        !self.has_project() && matches!(self.page, Assets | Entities | Images | Video | Nodes)
    }

    #[cfg(feature = "creation")]
    fn open_recent(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = home::recent_project(rows(&self.data["entries"])).map(str::to_owned) else { return false };
        self.open_project(&id, self.page, "", cx);
        true
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh = self.wire.busy();
        if self.refresh { return; }
        if self.page == CreationPage::Settings || !self.available() {
            self.send("settings", json!({}), cx);
        } else if self.page == CreationPage::Home || !self.has_project() {
            #[cfg(feature = "creation")]
            if self.needs_project() && self.open_recent(cx) { return; }
            self.send("home", json!({}), cx);
        } else if self.page == CreationPage::Permissions {
            self.send("people", json!({}), cx);
        } else {
            self.send("open", json!({"projectId":self.data["project"]["id"]}), cx);
        }
    }
    #[cfg(feature = "creation")]
    pub(super) fn open_project(&mut self, id: &str, page: CreationPage, object: &str, cx: &mut Context<Self>) {
        let page = if page == CreationPage::Assets && self.data["project"].is_null() && self.page != CreationPage::Home {
            self.page
        } else { page };
        self.opening = Some((page, object.to_owned()));
        self.send("open", json!({"projectId":id}), cx);
    }
    // Only a current, successful response may update another visible editor.
    pub(crate) fn receive(&mut self, response: &Response, cx: &mut Context<Self>) -> bool {
        #[cfg(feature = "creation")]
        if self.receive_preview(response, cx) { return false; }
        let Some(reply) = self.wire.receive(response) else { return false; };
        #[cfg(feature = "creation")] self.finish_activity(response.ticket, cx);
        if !reply.current { self.resume(cx); return false; }
        let mut payload = reply.payload;
        let op = reply.operation.as_str();
        let opening = self.opening.take();
        // Switching between project tabs shares the in-flight registry read or first open.
        let entering = self.needs_project() && matches!(op, "home" | "open");
        if entering { self.refresh = false; }
        let success = !reply.error && !payload["error"].is_string();
        #[cfg(feature = "creation")]
        if self.form["cutPaste"] == op {
            if success { self.asset_grid.clear_cut(); }
            self.form["cutPaste"] = Value::Null;
        }
        if !success {
            let stale = &payload["staleProject"];
            if let (Some(id), Some(revision)) = (stale["id"].as_str(), stale["revision"].as_u64()) {
                self.project_changed(id, revision, cx);
                self.error = Some("工程已变更，本次操作未执行。请核对后再试。".into());
            } else {
                self.error = Some(payload["error"].as_str().unwrap_or("创作操作失败，请刷新后再试").to_owned());
            }
        } else if matches!(op, "settings" | "configure") {
            self.settings = payload["settings"].take();
            if !self.available() { self.release(cx); }
        } else if op == "deleteProject" {
            let manager = self.form["projectsOpen"] == true;
            self.share_reply(&payload, cx);
            self.form["projectsOpen"] = json!(manager);
            self.form["homeProject"] = Value::Null;
            self.form["homeAction"] = Value::Null;
            self.data["deletion"] = Value::Null;
            self.notice = payload["notice"].as_str().map(str::to_owned);
        } else if op == "people" {
            self.people = payload["people"].take().as_array_mut().map(std::mem::take).unwrap_or_default();
        } else {
            #[cfg(feature = "creation")]
            {
                if let Some(project) = payload.get("project") { self.sync_jobs(project, cx); }
                self.properties_saved(&payload["project"], cx);
                self.accept_nodes(op, &payload["project"]);
                if op == "assets.import" && self.page == CreationPage::Entities { self.accept_entity_import(&payload["project"]); }
                if matches!(op, "assets.update" | "assets.relink" | "assets.createFolder" | "folders.edit") {
                    self.asset_edit_saved(payload["createdFolder"].as_str(), cx);
                }
            }
            if let Some((page, ref object)) = opening {
                // The management form asks for its project's current revision before editing.
                if page != CreationPage::Home {
                    let key = if page == CreationPage::Nodes { "" } else { object };
                    self.switch_page(page, key, payload["project"]["id"].as_str());
                }
            } else if matches!(op, "create" | "import" | "unpack" | "copy" | "relocate") {
                let page = if self.page == CreationPage::Home { CreationPage::Assets } else { self.page };
                self.switch_page(page, "", payload["project"]["id"].as_str());
            } else if matches!(op, "undo" | "redo" | "types.save" | "entities.remove" | "rename" | "pack") && self.page != CreationPage::Images
                || op == "entities.save" && self.page == CreationPage::Entities {
                #[cfg(feature = "creation")]
                if matches!(op, "rename" | "pack") && self.form["projectsOpen"] == true {
                    self.edit_project(None, None);
                } else { self.select(""); }
                #[cfg(not(feature = "creation"))]
                self.select("");
            }
            #[cfg(feature = "creation")]
            if op == "generate.prepare" && matches!(self.page, CreationPage::Images | CreationPage::Video | CreationPage::Nodes) {
                self.show_jobs(true);
            } else if op == "generate.confirm" && self.page == CreationPage::Images && !self.jobs_visible()
                && let Some(id) = payload["imageOutputId"].as_str() {
                self.selected = id.to_owned();
            }
            if matches!(op, "proxies.build" | "proxies.clear" | "relocate") { self.data["playback"] = Value::Null; }
            self.notice = payload["notice"].as_str().map(str::to_owned);
            if let Value::Object(fields) = payload {
                #[cfg(feature = "creation")]
                let project_changed = fields.contains_key("project");
                for (key, value) in fields { self.data[key] = value; }
                #[cfg(feature = "creation")]
                if project_changed {
                    if matches!(op, "assets.update" | "assets.move") && self.page == CreationPage::Assets
                        && let Some(folder) = self.form["assetFolder"].as_str()
                    {
                        let assets = &self.data["project"]["assets"];
                        let removed: Vec<_> = rows(assets).iter().filter(|a| self.form["assetIds"][studio::id(a)] == true
                            && !assets::in_folder(a, folder)).map(studio::id).collect();
                        if !removed.is_empty() {
                            for id in removed { self.form["assetIds"][id] = Value::Null; }
                            self.reset_asset_editor();
                        }
                    }
                    if matches!(op, "assets.delete" | "folders.delete") {
                        self.form["assetIds"] = Value::Null;
                        self.reset_asset_editor();
                    }
                }
            }
            #[cfg(feature = "creation")]
            if let Some((CreationPage::Nodes, key)) = opening && !key.is_empty() { self.locate_node(&key, cx); }
            #[cfg(feature = "creation")]
            if entering && op == "home" { self.open_recent(cx); }
        }
        self.resume(cx);
        success
    }

    fn settings_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let mut body = style::settings_page(p).text_size(type_px(18.));
        if self.settings.is_null() {
            return body.child(self.action("creation-read-settings", "读取创作设置", window, cx, Self::refresh));
        }
        if !cfg!(feature = "creation") || self.settings["installed"] != true {
            return body.child(style::settings_card("创作 · 未安装", "", p, cx)
                .child("安装 Oneiron 时选择创作组件，或在源码目录执行：")
                .child("npm run install:local -- --with-creation"));
        }
        let enabled = self.available();
        let toggle = self.action("creation-enabled", if enabled { "关闭创作" } else { "开启创作" }, window, cx,
            move |this, cx| this.send("configure", json!({"enabled":!enabled}), cx));
        let recent = self.settings["recentLimit"].to_string();
        body = body.child(style::settings_card("创作工作台", "", p, cx)
            .child(style::settings_row(if enabled { "已开启" } else { "已关闭" }, "关闭后保留工程、授权和任务记录。", p).child(toggle))
            .child(style::actions().items_end()
                .child(self.field("recent", "最近工程数量", &recent, window, cx).w(px(180.)))
                .child(self.action("creation-save-recent", "保存", window, cx, |this, cx| {
                    match this.value("recent", cx).trim().parse::<u64>() {
                        Ok(count) => this.send("configure", json!({"recentLimit":count}), cx),
                        Err(_) => this.error = Some("请填写非负整数".into()),
                    }
                }))));
        body
    }

    #[cfg(feature = "creation")]
    pub(super) fn thumb(&self, path: &str, width: f32, height: f32) -> Div {
        use gpui::{ObjectFit, StyledImage, img};
        div().w(px(width)).h(px(height)).flex_none().overflow_hidden().rounded(px(8.))
            .when(!path.is_empty(), |box_| box_.child(img(std::path::Path::new(path)).size_full().object_fit(ObjectFit::Contain)))
    }

    #[cfg(feature = "creation")]
    fn workspace_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use CreationPage::*;
        if self.ready() && matches!(self.import, Some(AssetImport::Selected(..))) {
            cx.defer_in(window, |this, _, cx| this.submit_import(cx));
        }
        let p = self.palette;
        let mut body = div().w_full().min_w_0().flex().flex_col().gap_4().px(px(24.)).py(px(20.))
            .text_size(type_px(18.)).text_color(rgb(p.colors().text));
        let project = &self.data["project"];
        let has_project = self.has_project();
        let studio = has_project && matches!(self.page, Images | Video | Nodes);
        let inbox = studio && self.jobs_visible();
        let mut bar = style::actions().min_w_0();
        let mut tools = style::actions();
        if has_project {
            let name = label(&project["name"]);
            bar = bar.child(self.action("creation-switch", &format!("{name}  ▾"), window, cx, |this, cx| {
                this.show(Home, cx);
                this.form["projectsOpen"] = json!(true);
            }).when(studio, |b| b.max_w(px(228.)).min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD)));
            tools = tools.child(self.action("creation-permissions", "协作授权", window, cx,
                |this, cx| this.show(Permissions, cx)).selected(self.page == Permissions));
            if studio {
                let count = self.module_jobs().count();
                let title = if self.page == Nodes { format!("本节点任务 · {count}") }
                    else if count == 0 { "生成任务".into() } else { format!("生成任务 · {count}") };
                let available = self.page != Nodes || inbox || studio::find(&project["nodes"], &self.selected).is_some();
                let button = self.action("creation-inbox", &title, window, cx, move |this, _| this.show_jobs(!inbox))
                    .when(!available, |b| style::Projected(b.0.disabled(true)));
                bar = bar.child(studio::active(button, inbox, p, window, cx));
            }
            bar = bar.child(self.action("creation-save", "保存工程", window, cx, |this, cx| this.send("save", json!({}), cx)));
            for (key, op, title) in [("canUndo", "undo", "撤销"), ("canRedo", "redo", "重做")] {
                if self.data[key] == true {
                    bar = bar.child(self.action(format!("creation-{op}"), title, window, cx, move |this, cx| this.send(op, json!({}), cx)));
                }
            }
            let edit = &self.data["lastEdit"];
            let origin = match label(&edit["origin"]) { "window" => "本人", other => other };
            let mut version = format!("修订 {}", project["revision"]);
            if !origin.is_empty() {
                let action = match label(&edit["action"]) { "undo" => "撤销", "redo" => "重做", _ => "编辑" };
                version.push_str(&format!(" · {action} · {origin}"));
            }
            tools = tools.child(if studio { studio::caption(&version, p) } else { creation_hint(&version, p) });
        }
        tools = tools.child(self.action("creation-refresh", "刷新", window, cx, |this, cx| {
            if this.page == Images { this.form["catalogRead"] = Value::Null; }
            this.refresh(cx);
        }));
        if has_project && self.page == Images && !inbox {
            tools = tools.child(self.action("image-reset-layout", "恢复布局", window, cx, |this, _| {
                this.image_desk.reset();
                this.scroll.set_offset(Default::default());
            }));
        }
        if self.page == Home || !has_project {
            body = body.max_w(px(home::HOME_WIDTH + 48.)).self_center();
        }
        if studio {
            body = body.px(px(18.)).py(px(12.)).gap_3().text_size(type_px(16.))
                .when(matches!(self.page, Video | Nodes) && !inbox, |d| d.px_3().py_2().gap_2());
        }
        if has_project {
            let open = self.form["projectTools"] == true;
            bar = bar.child(self.action("creation-tools", if open { "工程工具 ▾" } else { "工程工具 ›" }, window, cx,
                move |this, _| this.form["projectTools"] = json!(!open)).aria_expanded(open));
            if self.page == Assets {
                let media = self.form["libraryMedia"] == true;
                bar = bar.child(self.path_button(Choose::Import, window, cx))
                    .child(self.action("library-media", if media { "预览与代理 ▾" } else { "预览与代理 ›" }, window, cx,
                        move |this, _| this.form["libraryMedia"] = json!(!media))
                        .aria_expanded(media).selected(self.form["useProxies"] == true));
                if !self.form["assetGroup"].is_string() { bar = self.import_target(bar, cx); }
            }
            body = body.child(bar).children(motion::drawer("project-tools", open.then_some((0, tools)), p, window, cx));
            if self.page == Assets {
                let panel = (self.form["libraryMedia"] == true).then(|| (0, self.library_media(window, cx)));
                body = body.children(motion::drawer("library-media-controls", panel, p, window, cx));
            }
        } else { body = body.child(tools); }
        let content = match if has_project { self.page } else { Home } {
            _ if inbox => self.jobs_view(window, cx),
            Assets => self.assets_page(window, cx), Entities => self.entities_page(window, cx),
            Images => self.images_page(window, cx), Video => self.video_page(window, cx),
            Nodes => self.nodes_page(window, cx),
            Permissions => self.permissions_page(window, cx), Home | Settings => self.home_page(window, cx),
        };
        let content = if studio { motion::page("creation-jobs", inbox as usize, content, p, window, cx) } else { content };
        if has_project && !inbox && !self.form["assetGroup"].is_string() && matches!(self.page, Assets | Images | Nodes | Video) {
            let folder = self.asset_folder().unwrap_or_else(|| "folder:".into());
            if studio::find(&self.data["assetFolders"], &folder).is_some() {
                return self.asset_destination(body.child(content), folder, cx);
            }
        }
        body.child(content)
    }
}

impl Render for CreationPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "creation")]
        self.audition_frame(window, cx);
        #[cfg(feature = "creation")]
        let body = if self.page != CreationPage::Settings && self.available() { self.workspace_page(window, cx) }
            else { self.settings_page(window, cx) };
        #[cfg(not(feature = "creation"))]
        let body = self.settings_page(window, cx);
        let mut root = div().size_full().min_h_0().flex().flex_col().text_size(type_px(18.)).text_color(rgb(self.palette.colors().text));
        #[cfg(feature = "creation")]
        if self.available() { root = root.children(self.activity_bar(window, cx)); }
        let message = self.error.as_ref().or(self.notice.as_ref());
        #[cfg(feature = "creation")]
        let message = self.audition.error.as_ref().or(message).filter(|_| !self.managing_projects());
        if let Some(message) = message { root = root.child(div().px_5().py_2().child(message.clone())); }
        // Studio desks fill the pane; short or wrapped desks can still scroll as a unit.
        let body = if matches!(self.page, CreationPage::Assets | CreationPage::Video | CreationPage::Nodes | CreationPage::Images) {
            body.flex_grow(1.).flex_shrink_0()
        } else { style::scroll_body(px(0.), body) };
        let root = root.child(div().id("creation-scroll").flex_1().min_h_0().w_full().flex().flex_col()
            .smooth_y(window, cx, Some(&self.scroll)).child(body));
        #[cfg(feature = "creation")]
        let root = root.children(self.mention_panel(window, cx));
        root
    }
}
