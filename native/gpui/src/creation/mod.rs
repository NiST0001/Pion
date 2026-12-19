//! Creation panes share an open project. The base build retains installation and settings.
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use gpui::{App, ClickEvent, Context, Div, ElementId, Entity, EntityInputHandler, EventEmitter, ScrollHandle, Window, div, prelude::*, px, rgb};
use gpui_base::{Button, input::{InputState, TextareaState}};
#[cfg(feature = "creation")] use gpui_base::input::Textarea;
use pion_native_dev::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    p4_models::panel_style as style, theme::NativePalette};
use serde_json::{Value, json};

// Creation typography is independent of media geometry and timeline time scales.
fn type_px(base: f32) -> gpui::Pixels { px(base + 2.) }

#[cfg(feature = "creation")]
fn creation_hint(text: &str, palette: NativePalette) -> Div {
    style::settings_hint(text, palette).text_size(type_px(18.))
}

mod panel;
mod dock;
#[cfg(feature = "creation")] mod progress;
#[cfg(feature = "creation")] mod studio;
#[cfg(feature = "creation")] mod mentions;
#[cfg(feature = "creation")] mod links;
#[cfg(feature = "creation")] mod motion;
#[cfg(feature = "creation")] mod home;
#[cfg(feature = "creation")] mod picker;
#[cfg(feature = "creation")] use picker::{AssetImport, Choose};
#[cfg(feature = "creation")] mod hover;
#[cfg(feature = "creation")] mod assets;
#[cfg(feature = "creation")] pub(crate) use assets::dragging_asset;
#[cfg(feature = "creation")] mod entities;
#[cfg(feature = "creation")] mod audition;
#[cfg(feature = "creation")] mod providers;
#[cfg(feature = "creation")] mod images;
#[cfg(feature = "creation")] mod video;
#[cfg(feature = "creation")] mod nodes;
#[cfg(feature = "creation")] mod permissions;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CreationPage { Home, Assets, Entities, Images, Video, Nodes, Permissions, Settings }

#[cfg(feature = "creation")]
struct ImageEditor {
    values: Value,
    fields: BTreeMap<String, Entity<InputState>>,
    prompt: Option<Entity<TextareaState>>,
    selected: String,
}

pub(crate) struct CreationPanel {
    wire: BusinessPanelState,
    enabled: bool,
    palette: NativePalette,
    page: CreationPage,
    scroll: ScrollHandle,
    settings: Value,
    data: Value,
    people: Vec<Value>,
    selected: String,
    form: Value,
    fields: BTreeMap<String, Entity<InputState>>,
    bodies: BTreeMap<String, Entity<TextareaState>>,
    error: Option<String>,
    notice: Option<String>,
    refresh: bool,
    opening: Option<(CreationPage, String)>,
    #[cfg(feature = "creation")] mention: Option<mentions::Picker>,
    #[cfg(feature = "creation")] picker: style::PanelPicker<&'static str>,
    #[cfg(feature = "creation")] import: Option<AssetImport>,
    #[cfg(feature = "creation")] asset_menu: Option<assets::Menu>,
    #[cfg(feature = "creation")] asset_grid: assets::Grid,
    #[cfg(feature = "creation")] video: video::VideoState,
    #[cfg(feature = "creation")] board: nodes::Board,
    #[cfg(feature = "creation")] audition: audition::Audition,
    #[cfg(feature = "creation")] image_desk: images::Desk,
    #[cfg(feature = "creation")] image_editor: Option<ImageEditor>,
    #[cfg(feature = "creation")] hover: hover::Hover,
    #[cfg(feature = "creation")] pub(crate) activity: progress::Shared,
}
impl EventEmitter<BusinessRequest> for CreationPanel {}
#[cfg(feature = "creation")]
fn label(v: &Value) -> &str { v.as_str().unwrap_or_default() }
#[cfg(feature = "creation")]
fn rows(v: &Value) -> &[Value] { v.as_array().map(Vec::as_slice).unwrap_or_default() }

impl CreationPanel {
    fn ready(&self) -> bool { self.enabled && self.wire.scope().active && !self.wire.busy() }
    fn action(&self, id: impl Into<ElementId>, title: &str, window: &mut Window, cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> style::Projected<Button> {
        self.action_on(None, id, title, window, cx, f)
    }

    fn action_on(&self, layer: Option<&style::ButtonLayer>, id: impl Into<ElementId>, title: &str, window: &mut Window,
        cx: &mut Context<Self>, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> style::Projected<Button> {
        style::action_on(layer, id, title.to_owned(), self.ready(), self.wire.scope().epoch, self.palette, window, cx).text_size(type_px(18.))
            .when(matches!(self.page, CreationPage::Images | CreationPage::Video | CreationPage::Nodes), |b|
                b.h(px(34.)).px_2().text_size(type_px(16.)).max_w_full())
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.ready() { f(this, cx); cx.stop_propagation(); cx.notify(); }
            }))
    }
    fn line_state(&mut self, key: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> &Entity<InputState> {
        self.fields.entry(key.to_owned()).or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(initial.to_owned()));
            #[cfg(feature = "creation")]
            Self::watch_property(key, &input, window, cx);
            input
        })
    }
    fn line_input(&mut self, key: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        style::input(self.line_state(key, initial, window, cx), palette, cx).text_size(type_px(18.))
    }
    fn field(&mut self, key: &str, title: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        div().min_w_0().flex().flex_col().gap_1().child(title.to_owned()).child(self.line_input(key, initial, window, cx))
    }
    #[cfg(feature = "creation")]
    fn body_input(&mut self, key: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = self.palette.colors();
        let node = key.starts_with("node:");
        let field = self.bodies.entry(key.to_owned()).or_insert_with(|| {
            let input = cx.new(|cx| {
                let mut state = pion_native_dev::scroll::textarea(window, cx).submit_on_enter(false).default_value(initial.to_owned());
                if !node && key != "image.prompt" { return state.auto_grow(2, 8); }
                state.set_editor_style(gpui_base::input::InputEditorStyle {
                    foreground: rgb(colors.text).into(), muted_foreground: rgb(colors.muted).into(),
                    caret: rgb(colors.accent).into(), selection: style::highlight(self.palette, 0.35), ..Default::default()
                });
                if node {
                    state.set_accessibility(gpui_base::input::InputAccessibility::new(Some(gpui::Role::TextInput))
                        .with_label(Some("节点创作描述".into())));
                    state.auto_grow(5, 10).placeholder("输入创作描述或台词…")
                } else { state.auto_grow(5, 8).placeholder("描述主体、环境、光线与构图…") }
            });
            Self::watch_property(key, &input, window, cx);
            Self::watch_mentions(key, &input, window, cx);
            input
        });
        let body = div().w_full().px_2().py_1().flex_none();
        let body = if node { body.text_size(type_px(17.)) } else { style::raised(body, self.palette, colors.surface, 8., cx) };
        let field = field.clone();
        let links = self.mention_links(&field, cx);
        let body = body.relative().child(Textarea::new(&field)).children(links);
        self.mention_drop(body, key, field, cx)
    }
    #[cfg(feature = "creation")]
    fn body_field(&mut self, key: &str, title: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        div().min_w_0().flex().flex_col().gap_1().child(title.to_owned()).child(self.body_input(key, initial, window, cx))
    }
    fn value(&self, key: &str, cx: &App) -> String {
        if let Some(field) = self.fields.get(key) { return field.read(cx).value().to_string(); }
        self.bodies.get(key).map(|f| f.read(cx).value().to_string()).unwrap_or_default()
    }
    fn clear_form(&mut self) {
        #[cfg(feature = "creation")] {
            self.picker.retire();
            self.mention = None;
            self.import = None;
            self.asset_menu = None;
            self.audition.stop();
            self.board.clear_selection();
            self.park_video();
        }
        self.fields.clear();
        self.bodies.clear();
        self.form = json!({"useProxies": self.form["useProxies"] == true});
    }
    fn select(&mut self, id: &str) { self.clear_form(); self.selected = id.to_owned(); }
    fn send(&mut self, operation: &str, mut args: Value, cx: &mut Context<Self>) {
        if self.data["project"]["id"].is_string() && !matches!(operation, "settings" | "configure" | "providers" | "home" | "create" | "import" | "unpack" | "open") {
            if args["projectId"].is_null() { args["projectId"] = self.data["project"]["id"].clone(); }
            if args["revision"].is_null() { args["revision"] = self.data["project"]["revision"].clone(); }
        }
        #[cfg(feature = "creation")]
        if matches!(operation, "save" | "timeline.edit" | "sequences.save") && let Some(position) = self.video_position() {
            args["position"] = position;
        }
        if let Some(request) = self.wire.request(operation, args) {
            #[cfg(feature = "creation")]
            self.start_activity(&request, cx);
            self.error = None;
            self.notice = None;
            cx.emit(request);
            cx.notify();
        }
    }
}
