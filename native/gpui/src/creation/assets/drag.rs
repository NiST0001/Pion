//! Internal drags carry project identities only. The destination owns the edit.
use super::*;
use std::cell::OnceCell;

pub(super) struct Drag {
    project: String,
    revision: Value,
    from: Option<String>,
    ids: OnceCell<Vec<String>>,
    token: Rc<()>,
}

struct Active(gpui::WindowId, std::rc::Weak<()>);
impl gpui::Global for Active {}

pub(crate) fn dragging_asset(window: &Window, cx: &App) -> bool {
    cx.has_active_drag() && cx.try_global::<Active>().is_some_and(|a| a.0 == window.window_handle().window_id() && a.1.strong_count() > 0)
}

struct Preview(String);
impl Render for Preview {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let action = match operation(window.modifiers()) {
            "assets.copy" => "复制", "assets.move" => "移动", _ => "链接",
        };
        div().flex().flex_col().text_color(rgb(0xffffff)).text_size(type_px(16.))
            .child(div().max_w(px(300.)).truncate().child(format!("{action} · {}", self.0)))
            .child("输入框 @ 引用 · Ctrl 复制 · Shift 移动")
    }
}

fn operation(mods: gpui::Modifiers) -> &'static str {
    if mods.control || mods.platform { "assets.copy" } else if mods.shift { "assets.move" } else { "assets.update" }
}

impl CreationPanel {
    pub(in crate::creation) fn asset_source<E: StatefulInteractiveElement>(&self, element: E, asset: &Value, cx: &Context<Self>) -> E {
        if !self.ready() { return element; }
        let project = &self.data["project"];
        let drag = Drag { project: studio::id(project).to_owned(), revision: project["revision"].clone(),
            from: self.asset_folder().filter(|id| in_folder(asset, id)), ids: OnceCell::new(), token: Rc::new(()) };
        let owner = cx.entity();
        let id = studio::id(asset).to_owned();
        let name = file_name(asset).to_owned();
        element.on_drag(drag, move |drag, _, window, cx| {
            cx.set_global(Active(window.window_handle().window_id(), Rc::downgrade(&drag.token)));
            let view = owner.read(cx);
            let ids = drag.ids.get_or_init(|| {
                if view.page == CreationPage::Assets && view.form["assetIds"][&id] == true { view.selected_assets() }
                else { vec![id.clone()] }
            });
            let title = if ids.len() == 1 { name.clone() } else { format!("{} 项素材", ids.len()) };
            cx.new(|_| Preview(title))
        })
    }

    pub(in crate::creation) fn asset_receiver<E: InteractiveElement>(&self, element: E, cx: &Context<Self>,
        receive: impl Fn(&mut Self, &[String], Option<&str>, gpui::Modifiers, &mut Context<Self>) + 'static) -> E {
        self.receive_assets(element, cx, move |this, ids, from, window, cx| receive(this, ids, from, window.modifiers(), cx))
    }

    pub(in crate::creation) fn receive_assets<E: InteractiveElement>(&self, element: E, cx: &Context<Self>,
        receive: impl Fn(&mut Self, &[String], Option<&str>, &mut Window, &mut Context<Self>) + 'static) -> E {
        element.on_drop(cx.listener(move |this, drag: &Drag, window, cx| {
            cx.stop_propagation();
            let project = &this.data["project"];
            if !this.ready() || project["id"] != drag.project || project["revision"] != drag.revision { return; }
            if let Some(ids) = drag.ids.get() { receive(this, ids, drag.from.as_deref(), window, cx); }
        }))
    }

    pub(in crate::creation) fn asset_destination<E: InteractiveElement>(&self, element: E, folder: String, cx: &Context<Self>) -> E {
        self.asset_receiver(element, cx, move |this, ids, from, mods, cx| {
            let op = operation(mods);
            let Some(args) = drop_args(&this.data["project"], ids, from, &folder, op) else { return };
            this.send(op, args, cx);
        })
    }
}

pub(super) fn drop_args(project: &Value, ids: &[String], from: Option<&str>, folder: &str, op: &str) -> Option<Value> {
    if op == "assets.copy" { return Some(json!({"ids":ids, "folderId":folder})); }
    let selected: BTreeSet<_> = ids.iter().map(String::as_str).collect();
    let ids: Vec<_> = rows(&project["assets"]).iter().filter(|a| selected.contains(studio::id(a)))
        .filter(|a| if op == "assets.move" { from.map_or_else(|| primary_folder(a) != folder, |source| source != folder) }
            else { !in_folder(a, folder) }).map(studio::id).collect();
    if ids.is_empty() { return None; }
    Some(if op == "assets.move" { json!({"ids":ids, "from":from, "folderId":folder}) }
        else { json!({"ids":ids, "link":folder}) })
}

#[test]
fn drop_uses_the_source_entry_and_skips_existing_links() {
    let project = json!({"assets":[{"id":"a","folder":"","links":["image"]},{"id":"b","folder":""}]});
    let ids = ["a".to_owned(), "b".to_owned()];
    let link = operation(Default::default());
    assert_eq!(drop_args(&project, &ids, None, "image", link), Some(json!({"ids":["b"],"link":"image"})));
    let mov = operation(gpui::Modifiers { shift:true, ..Default::default() });
    assert!(drop_args(&project, &ids, None, "folder:", mov).is_none());
    assert_eq!(drop_args(&project, &ids[..1], Some("image"), "folder:", mov).unwrap()["from"], "image");
    assert_eq!(drop_args(&project, &ids, None, "folder:", operation(gpui::Modifiers::control())).unwrap()["ids"], json!(ids));
}
