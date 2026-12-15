//! One global workbench view. Only the installation/settings surface is part of the base build.
use std::{cell::Cell, collections::BTreeMap, rc::Rc};
use gpui::{App, ClickEvent, Context, Div, ElementId, Entity, EntityInputHandler, EventEmitter, ScrollHandle, Window, div, prelude::*, px, rgb};
use gpui_base::{Button, input::{InputState, TextareaState}};
#[cfg(feature = "creation")] use gpui_base::input::Textarea;
use pion_native_dev::{agent_wire::Response, business_wire::{BusinessPanelState, BusinessRequest, BusinessScope},
    p4_models::panel_style as style, theme::NativePalette};
use serde_json::{Value, json};

mod panel;
#[cfg(feature = "creation")] mod studio;
#[cfg(feature = "creation")] mod home;
#[cfg(feature = "creation")] mod picker;
#[cfg(feature = "creation")] use picker::CreationPicker;
#[cfg(feature = "creation")] mod hover;
#[cfg(feature = "creation")] mod assets;
#[cfg(feature = "creation")] mod entities;
#[cfg(feature = "creation")] mod images;
#[cfg(feature = "creation")] mod video;
#[cfg(feature = "creation")] mod permissions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CreationPage { Home, Assets, Entities, Images, Video, Permissions, Settings }

#[cfg(feature = "creation")]
struct ImageDraft {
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
    #[cfg(feature = "creation")] picker: style::PanelPicker<&'static str>,
    #[cfg(feature = "creation")] video: video::VideoState,
    #[cfg(feature = "creation")] image_drafts: BTreeMap<String, ImageDraft>,
    #[cfg(feature = "creation")] hover: hover::Hover,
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
        style::action(id, title.to_owned(), self.ready(), self.wire.scope().epoch, self.palette, window, cx)
            .when(matches!(self.page, CreationPage::Images | CreationPage::Video), |b|
                b.h(px(34.)).px(px(11.)).text_size(px(16.)).max_w_full())
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.ready() { f(this, cx); cx.stop_propagation(); cx.notify(); }
            }))
    }
    fn field(&mut self, key: &str, title: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let field = self.fields.entry(key.to_owned()).or_insert_with(|| cx.new(|cx| InputState::new(window, cx).default_value(initial.to_owned())));
        div().min_w_0().flex().flex_col().gap_1().child(title.to_owned()).child(style::input(field, self.palette, cx))
    }
    #[cfg(feature = "creation")]
    fn body_field(&mut self, key: &str, title: &str, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let field = self.bodies.entry(key.to_owned()).or_insert_with(|| cx.new(|cx| {
            let state = TextareaState::new(window, cx).submit_on_enter(false).default_value(initial.to_owned());
            if key == "image.prompt" { state.auto_grow(4, 8).placeholder("描述画面、光线和构图，可引用 @名称 或 @名称·变体") }
            else { state.auto_grow(2, 8) }
        }));
        div().min_w_0().flex().flex_col().gap_1().child(title.to_owned()).child(style::raised(div().w_full().px_2().py_1().flex_none(), self.palette,
            self.palette.colors().surface, 8., cx).child(Textarea::new(field)))
    }
    fn value(&self, key: &str, cx: &App) -> String {
        if let Some(field) = self.fields.get(key) { return field.read(cx).value().to_string(); }
        self.bodies.get(key).map(|f| f.read(cx).value().to_string()).unwrap_or_default()
    }
    fn clear_form(&mut self) {
        #[cfg(feature = "creation")] {
            self.picker.retire();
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
            if operation == "render" { self.data["renderProgress"] = json!({"ticket":request.ticket}); }
            self.error = None;
            self.notice = None;
            cx.emit(request);
            cx.notify();
        }
    }
}
