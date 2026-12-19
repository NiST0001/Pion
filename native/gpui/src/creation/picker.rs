//! Project fields, relinking and multi-file imports share the window's Oneiron chooser.
use super::*;
use crate::controls::primary_activation;
use crate::system::file_picker::{Mode, PickerOutcome, WindowPicker, choose, chosen_path};
use std::path::PathBuf;

pub(super) enum Choose { Import, EntityMedia(String, String), File(&'static str), Directory(&'static str) }
// Capture the destination before the chooser or drag yields input to the window.
pub(super) enum AssetImport { Picking(u64, Option<String>), Selected(Vec<PathBuf>, Option<String>) }
type Editor = (&'static str, gpui::EntityId);

impl CreationPanel {
    pub(super) fn fill_path(&mut self, key: &str, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        match chosen_path(paths) {
            Ok(path) => {
                self.fields[key].update(cx, |input, cx| input.set_value(path.to_owned(), window, cx));
                self.error = None;
            }
            Err(message) => self.error = Some(message.into()),
        }
    }

    pub(super) fn choosing_path(cx: &App) -> bool {
        cx.try_global::<WindowPicker>().is_some_and(|picker| picker.0.borrow().pending().is_some())
    }

    pub(super) fn path_button(&self, choice: Choose, window: &mut Window, cx: &mut Context<Self>) -> style::Projected<Button> {
        self.picker_button(choice, &None, window, cx)
    }

    pub(super) fn picker_button(&self, choice: Choose, option: &Option<studio::Surface>, window: &mut Window,
        cx: &mut Context<Self>) -> style::Projected<Button> {
        let field = |key: &'static str| Some((key, self.fields[key].entity_id()));
        let (id, title, mode, editor) = match &choice {
            Choose::EntityMedia(name, _) => (format!("entity-file-{name}"), "从文件选择", Mode::File, None),
            Choose::Import => ("import-assets".to_owned(), "导入素材", Mode::Files, None),
            Choose::File(key) => (format!("choose-{key}"), "选择文件…", Mode::File, field(key)),
            Choose::Directory(key) => (format!("choose-{key}"), "选择目录…", Mode::Directory, field(key)),
        };
        let group = matches!(choice, Choose::Import) && self.page == CreationPage::Assets && self.form["assetGroup"].is_string();
        let enabled = !group && self.ready() && cx.has_global::<WindowPicker>();
        let button = if option.is_some() {
            self.floating_action(id, title, enabled, option, window, cx)
        } else {
            style::action_on(None, id, title, enabled, self.wire.scope().epoch, self.palette, window, cx)
                .when(editor.is_none(), |b| b.h(px(34.)).px(px(11.)).text_size(type_px(16.)).max_w_full())
        };
        button.on_click(cx.listener(move |this, event, window, cx| {
            if !this.ready() || !primary_activation(event) || this.settings_composing(window, cx) { return; }
            if let Choose::EntityMedia(name, kind) = &choice {
                this.form["entityImport"] = json!({"name":name,"kind":kind});
            }
            this.pick_paths(mode, editor, window, cx);
        }))
    }

    pub(super) fn pick_paths(&mut self, mode: Mode, editor: Option<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let id = choose(mode, window, cx, move |panel, id, outcome, window, cx| {
            panel.picked_paths(id, editor, outcome, window, cx);
        });
        if editor.is_none() && let Some(id) = id { self.import = Some(AssetImport::Picking(id, self.asset_folder())); }
    }

    fn picked_paths(&mut self, id: u64, editor: Option<Editor>, outcome: PickerOutcome, window: &mut Window, cx: &mut Context<Self>) {
        let folder = if let Some((key, owner)) = editor {
            if self.fields.get(key).map(|f| f.entity_id()) != Some(owner) { return; }
            None
        } else if let Some(AssetImport::Picking(ticket, folder)) = &self.import && *ticket == id {
            let folder = folder.clone();
            self.import = None;
            folder
        } else { return };
        match outcome {
            PickerOutcome::Selected(paths) => match editor {
                Some((key, _)) => self.fill_path(key, &paths, window, cx),
                None => self.import = Some(AssetImport::Selected(paths, folder)),
            },
            PickerOutcome::Unknown(message) => self.error = Some(message),
            PickerOutcome::Cancelled => {}
        }
        cx.notify();
    }

    // The chooser or external drag can still own input at selection time. Dispatch
    // once from the next enabled visit; changing project or page clears the form.
    pub(super) fn submit_import(&mut self, cx: &mut Context<Self>) {
        if !self.ready() { return; }
        let Some(AssetImport::Selected(paths, folder)) = &self.import else { return };
        if !paths.is_empty() {
            // Preserve each path verbatim, including whitespace and line breaks.
            match serde_json::to_value(paths) {
                Ok(paths) => {
                    let mut args = json!({"paths":paths});
                    if let Some(key) = folder { args["folderId"] = json!(key); }
                    if let Some(kind) = self.form["entityImport"]["kind"].as_str().filter(|s| !s.is_empty()) {
                        args["entityKind"] = json!(kind);
                    }
                    self.send("assets.import", args, cx);
                }
                Err(_) => {
                    self.error = Some("文件路径含无法显示的字符".into());
                    cx.notify();
                }
            }
        }
        self.import = None;
    }
}

#[cfg(test)]
#[test]
fn project_path_uses_one_exact_local_selection() {
    let path = PathBuf::from("/目录 一/片.oneironproj");
    assert_eq!(chosen_path(std::slice::from_ref(&path)), Ok("/目录 一/片.oneironproj"));
    assert!(chosen_path(&[path.clone(), path]).is_err());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn multi_file_import_waits_for_input_and_stays_with_the_original_form() {
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        let panel = cx.new(|_| {
            let mut p = CreationPanel::new(Default::default());
            p.wire.set_scope(BusinessScope { target: None, epoch: 1, selection: 1, active: true });
            p.settings = json!({"installed":true,"enabled":true});
            p.data = json!({"project":{"id":"p","revision":4,"name":"剪辑","assets":[]}});
            p.page = CreationPage::Assets;
            p
        });
        let win = cx.open_window(Default::default(), |window, cx| {
            cx.new(|cx| gpui_base::Root::new(panel.clone(), window, cx))
        }).unwrap();
        let win = gpui::AnyWindowHandle::from(win);
        let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = requests.clone();
        let _sub = cx.subscribe(&panel, move |_, req: &BusinessRequest, _| sink.borrow_mut().push(req.clone()));
        let paths = ["/目录 一/镜头.mov", "/目录 一/海浪\n原声.wav"];
        let selection = || PickerOutcome::Selected(paths.map(PathBuf::from).to_vec());
        let draw = |cx: &mut App| win.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        win.update(cx, |_, window, cx| panel.update(cx, |p, cx| {
            p.import = Some(AssetImport::Picking(1, p.asset_folder()));
            p.picked_paths(1, None, PickerOutcome::Cancelled, window, cx);
            assert!(p.import.is_none());
            p.import = Some(AssetImport::Picking(2, p.asset_folder()));
            p.clear_form();
            p.picked_paths(2, None, selection(), window, cx);
            assert!(p.import.is_none());
            p.import = Some(AssetImport::Picking(3, p.asset_folder()));
            p.picked_paths(3, None, selection(), window, cx);
        })).unwrap();
        draw(cx);
        assert!(requests.borrow().is_empty());
        panel.update(cx, |p, cx| p.set_input_enabled(true, cx));
        draw(cx);
        let request = requests.borrow_mut().pop().unwrap();
        assert_eq!(request.params["operation"], "assets.import");
        assert_eq!(request.params["args"], json!({"projectId":"p","revision":4,"paths":paths}));
        panel.update(cx, |p, cx| p.rejected(request.ticket, cx));
        draw(cx);
        assert!(requests.borrow().is_empty() && panel.read(cx).bodies.is_empty());
        win.update(cx, |_, window, cx| panel.update(cx, |p, cx| {
            p.form["assetFolder"] = json!("folder:远景");
            p.import = Some(AssetImport::Picking(4, p.asset_folder()));
            p.form["assetFolder"] = Value::Null;
            p.picked_paths(4, None, selection(), window, cx);
            p.submit_import(cx);
        })).unwrap();
        let request = requests.borrow_mut().pop().unwrap();
        assert_eq!(request.params["args"], json!({"projectId":"p","revision":4,"paths":paths,"folderId":"folder:远景"}));
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
