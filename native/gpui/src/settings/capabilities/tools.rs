//! Preview the requested switch over the catalogue. Only the snapshot supplies write inputs.
use super::*;
use gpui::{Div, ElementId, FontWeight, relative};
use gpui_base::MotionReveal;
use crate::theme::SIGNAL_ORANGE;

const GROUPS: [(&str, &str); 5] = [
    ("tool", "编码工具"), ("subagent", "子代理"), ("mcp", "MCP 服务与工具"),
    ("skill", "技能"), ("extension", "扩展"),
];

fn tool_summary(id: &str) -> Option<&'static str> {
    Some(match id {
        "tool:read" => "读取文件与图片",
        "tool:bash" => "运行 Bash 命令",
        "tool:powershell" => "运行 PowerShell 命令",
        "tool:edit" => "精确替换文件内容",
        "tool:write" => "创建或重写文件",
        "tool:grep" => "搜索文件内容",
        "tool:find" => "按名称或路径查找文件",
        "tool:ls" => "列出目录内容",
        "tool:codemode" => "用 JavaScript 组合工具调用",
        "tool:tool_search" => "查找按需加载的工具",
        "tool:oneiron_task" => "管理任务与进度",
        "tool:oneiron_ask_user" => "向用户提问并等待回答",
        "tool:oneiron_generate_image" => "使用 Codex 订阅生成或编辑图片",
        "tool:oneiron_subagents" => "分派可并行处理的任务",
        _ => return None,
    })
}

impl Snapshot {
    pub(super) fn change_args(&self, change: Value) -> Value {
        json!({"expectedRevision":self.revision,"catalogueRevision":self.catalogue,"change":change})
    }
}

impl CapabilitiesPanel {
    fn tool_checked(&self, item: &Item) -> bool {
        self.state.pending_args("update").map(|args| &args["change"])
            .filter(|change| change["type"] == "toggle" && change["id"] == item.id)
            .and_then(|change| change["enabled"].as_bool()).unwrap_or(item.desired)
    }

    pub(super) fn tools_catalogue(&self, mut page: Div, snapshot: &Snapshot, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = self.palette;
        let enabled = self.caps_fresh && !self.state.busy();
        let accent = if palette == NativePalette::Contrast || palette.is_light() { palette.selection_ink() } else { SIGNAL_ORANGE };
        let stamp = Rc::as_ptr(&self.stamp) as usize as u64;
        let total = snapshot.items.len();
        let on = snapshot.items.iter().filter(|item| self.tool_checked(item)).count();
        let summary = div().flex().flex_wrap().items_center().justify_between().gap_2()
            .child(div().flex().items_center().gap_2()
                .child(div().text_size(px(27.)).font_weight(FontWeight::SEMIBOLD).child(on.to_string()))
                .child(panel_style::settings_hint(&format!("/ {total} 项已开启"), palette)))
            .child(div().flex().items_center().gap_2().text_size(px(16.))
                .child(div().size(px(6.)).rounded_full().bg(rgb(accent)))
                .child(if self.caps_fresh { snapshot.application.clone() } else { "上次读取的配置".into() }));
        let mut presets = div().w_full().flex().flex_wrap().gap(px(8.));
        for (preset, label, detail) in [
            ("minimal", "极简", "仅核心编码工具"), ("standard", "标准", "开启全部能力"),
            ("no-skills", "关闭技能", "保留其他开关"),
        ] {
            let id = ElementId::from(format!("caps-{preset}"));
            let applying = self.state.pending_args("update").is_some_and(|args| args["change"]["preset"] == preset);
            let button = self.change_action(id.clone(), label, json!({"type":"preset", "preset":preset}), cx)
                .text_color(panel_style::selection_text(id.clone(), applying, palette, window, cx))
                .disabled(!enabled).flex_grow(1.).min_w_0().h(px(44.)).rounded(px(11.))
                .flex().items_center().justify_center().text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD).accessibility_label(format!("{label}，{detail}，立即批量保存"));
            presets = presets.child(div().relative().flex_grow(1.).w(px(200.)).max_w(relative(1.)).rounded(px(11.))
                .flex().child(panel_style::selection_feedback(button, id, stamp, enabled, 11., palette, window, cx)));
        }
        page = page.child(panel_style::settings_surface(palette, cx).child(summary).child(presets));
        for (kind, title) in GROUPS {
            let items = snapshot.items.iter().filter(|item| item.group == kind);
            let count = items.clone().count();
            if count == 0 { continue; }
            let checked = items.clone().filter(|item| self.tool_checked(item)).count();
            let mcp = kind == "mcp";
            if mcp {
                let id = ElementId::from("caps-mcp-fold");
                let open = self.mcp.open;
                let toggle = controls::button(id.clone(), title, palette)
                    .w_full().h(px(60.)).px_5().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD)
                    .aria_expanded(open).cursor_pointer().gap_3()
                    .child(panel_style::settings_hint(&format!("已开启 {checked} / {count}"), palette).flex_1().text_right())
                    .child(if open { "▾" } else { "›" })
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.mcp.toggle(cx.reduce_motion() || panel.palette == NativePalette::Contrast);
                        panel.mcp_frame = Some(cx.background_executor().now());
                        cx.notify();
                    }));
                page = page.child(panel_style::card_feedback(toggle, id, stamp, true, 16., palette, window, cx));
                if self.mcp.amount > 0. {
                    let mut body = div().w_full().flex().flex_col().gap_2();
                    let mut remaining: Vec<_> = items.clone().filter(|i| i.id.starts_with("tool:")).collect();
                    let mut servers: Vec<_> = items.filter(|i| i.id.starts_with("mcp:")).collect();
                    servers.sort_by_key(|s| std::cmp::Reverse(s.label.len()));
                    for server in servers.into_iter().map(Some).chain([None]) {
                        let name = server.map_or("其他 MCP 工具", |s| s.label.as_str());
                        let prefix = format!("tool:mcp__{}__", name.replace('-', "_"));
                        let mut children = Vec::new();
                        remaining.retain(|item| {
                            if server.is_none() || item.id.starts_with(&prefix) { children.push(*item); false } else { true }
                        });
                        if server.is_none() && children.is_empty() { continue; }
                        let key = server.map_or("other", |s| s.id.as_str()).to_owned();
                        let fold = self.servers.get(&key);
                        let expanded = fold.is_some_and(|f| f.open);
                        let amount = fold.map_or(0., |f| f.amount);
                        let id = ElementId::from(format!("mcp-server-{key}"));
                        let count = children.iter().filter(|item| self.tool_checked(item)).count();
                        let toggle = controls::button(id.clone(), format!("{}  {name}   {count} / {}", if expanded { "▾" } else { "›" }, children.len()), palette)
                            .h(px(44.)).flex_1().min_w_0().text_size(px(19.)).justify_start().aria_expanded(expanded)
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                panel.servers.entry(key.clone()).or_insert_with(|| pion_ui::animation::Disclosure::new(false))
                                    .toggle(cx.reduce_motion() || panel.palette == NativePalette::Contrast);
                                panel.mcp_frame = Some(cx.background_executor().now());
                                cx.notify();
                            }));
                        let mut line = div().w_full().flex().flex_wrap().items_center().gap_2()
                            .child(panel_style::panel_feedback(toggle, id, stamp, true, false, palette, window, cx));
                        if let Some(service) = server {
                            let mut button = service.clone();
                            button.label = if self.tool_checked(service) { "服务已开启" } else { "服务已关闭" }.into();
                            line = line.child(self.tool_button(&button, enabled, window, cx));
                        }
                        let mut group = panel_style::settings_surface(palette, cx).child(line);
                        if amount > 0. {
                            let grid = div().w_full().flex().flex_wrap().gap(px(6.)).pl(px(12.))
                                .children(children.into_iter().map(|item| {
                                    let mut tool = item.clone();
                                    if let Some(short) = tool.label.strip_prefix(&prefix[5..]) { tool.label = short.to_owned(); }
                                    self.tool_button(&tool, enabled && amount == 1., window, cx)
                                }));
                            group = group.child(MotionReveal::new(format!("mcp-tools-{name}"), amount, grid.into_any_element()));
                        }
                        body = body.child(group);
                    }
                    page = page.child(MotionReveal::new("caps-mcp-items", self.mcp.amount, body.into_any_element()));
                }
                continue;
            }
            let heading = div().flex().items_center().justify_between().flex_wrap().gap_2()
                .child(div().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(panel_style::settings_hint(&format!("已开启 {checked} / {count}"), palette));
            let grid = div().w_full().min_w_0().flex().flex_wrap().gap(px(6.))
                .children(items.map(|item| self.tool_button(item, enabled, window, cx)));
            #[cfg(all(test, target_os = "linux"))]
            let grid = grid.on_children_prepainted(|rows, _, cx| {
                if let Some(measure) = cx.try_global::<ToolLayout>() { measure.0.replace(rows.to_vec()); }
            });
            page = page.child(panel_style::settings_surface(palette, cx).child(heading).child(grid));
        }
        page
    }

    fn tool_button(&self, item: &Item, enabled: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = ElementId::from(format!("caps-item-{}", item.id));
        let checked = self.tool_checked(item);
        let next = !item.desired;
        let palette = self.palette;
        let gain = panel_style::selection_gain(id.clone(), checked, palette, window, cx);
        let c = palette.colors();
        let contrast = palette == NativePalette::Contrast;
        let active = if contrast { c.text } else if palette.is_light() { 0xb3480c } else { SIGNAL_ORANGE };
        let label = div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
            .child(div().text_size(px(17.)).line_height(px(23.)).whitespace_normal()
                .font_weight(if checked { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(rgb(c.muted).blend(rgb(active).opacity(gain)))
                .when(contrast && checked, |d| d.child("✓ ")).child(item.label.clone()))
            .when_some(if item.available { tool_summary(&item.id) } else { Some("当前不可用") }, |d, text|
                d.child(div().text_size(px(16.)).line_height(px(21.)).text_color(rgb(c.muted)).child(text)));
        let stamp = self.stamp.clone();
        let generation = Rc::as_ptr(&stamp) as usize as u64;
        let key = item.id.clone();
        let control = gpui_base::Button::new(id.clone())
            .on_click(cx.listener(move |panel, _, _, cx| {
                if !Rc::ptr_eq(&panel.stamp, &stamp) { return; }
                let Some(snapshot) = &panel.snapshot else { return; };
                let args = snapshot.change_args(json!({"type":"toggle", "id":key, "enabled":next}));
                panel.request("update", args, cx);
            }))
            .disabled(!enabled).aria_toggled(if checked { gpui::Toggled::True } else { gpui::Toggled::False })
            .accessibility_label(format!("{}，{}", item.label, if item.available { "可用" } else { "当前不可用" }))
            .w(px(222.)).max_w(relative(1.)).min_w_0().h_auto().min_h(px(52.))
            .flex().items_center().text_left().rounded(px(10.)).px_3().py_2()
            .when(enabled, |d| d.cursor_pointer()).focus_visible(|s| s.underline()).child(label);
        panel_style::panel_feedback(control, id, generation, enabled, false, palette, window, cx)
    }
}

#[cfg(all(test, target_os = "linux"))]
#[derive(Default)]
struct ToolLayout(std::cell::RefCell<Vec<gpui::Bounds<Pixels>>>);
#[cfg(all(test, target_os = "linux"))]
impl gpui::Global for ToolLayout {}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn tool_grid_wraps_and_button_uses_the_rendered_snapshot() {
    use gpui::{AnyWindowHandle, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
        WindowBounds, WindowOptions, bounds, point, size};
    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        cx.set_global(ToolLayout::default());
        for width in [980., 390.] {
            let mut view = None;
            let win = cx.open_window(WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds(point(px(0.), px(0.)), size(px(width), px(900.))))),
                ..Default::default()
            }, |window, cx| {
                let panel = cx.new(|cx| CapabilitiesPanel::new(Rc::new(Cell::new(0)), window, cx));
                panel.update(cx, |panel, cx| {
                    panel.set_scope(BusinessScope { target: None, epoch: 7, selection: 1, active: true }, cx);
                    panel.snapshot = Snapshot::parse(&json!({"revision":4,"catalogueRevision":"b".repeat(64),
                        "items":[{"id":"tool:read","kind":"tool","label":"read","enabled":true,"available":true},
                            {"id":"tool:other","kind":"tool","label":"other","enabled":false,"available":false},
                            {"id":"tool:mcp__example__list","kind":"tool","label":"list","enabled":true,"available":true},
                            {"id":"tool:remote","kind":"tool","origin":"mcp","label":"remote","enabled":true,"available":true},
                            {"id":format!("mcp:{}", "a".repeat(64)),"kind":"mcp","label":"example","enabled":false,"available":true}],
                        "application":{"state":"applied","requestedRevision":4,"appliedRevision":4}}));
                    panel.caps_fresh = true;
                });
                view = Some(panel.clone());
                cx.new(|cx| gpui_base::Root::new(panel, window, cx))
            }).unwrap();
            AnyWindowHandle::from(win).update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let rows = cx.global::<ToolLayout>().0.take();
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0].top() == rows[1].top(), width > 700., "{rows:?}");
                assert!(rows.iter().all(|b| b.right() <= px(width) && b.size.height >= px(48.)));
                let position = point(rows[0].right() - px(30.), rows[0].center().y);
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left, position, click_count: 1, ..Default::default()
                }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left, position, click_count: 1, ..Default::default()
                }), cx);
                let panel = view.as_ref().unwrap().read(cx);
                assert!(!panel.mcp.open);
                assert!(panel.snapshot.as_ref().unwrap().items[2..].iter().all(|row| row.group == "mcp"));
                let request = panel.pending.as_ref().expect("button issues update");
                assert_eq!(request.params["args"], json!({"expectedRevision":4,"catalogueRevision":"b".repeat(64),
                    "change":{"type":"toggle","id":"tool:read","enabled":false}}));
                let item = &panel.snapshot.as_ref().unwrap().items[0];
                assert!(item.desired && !panel.tool_checked(item));
                let ticket = request.ticket;
                view.as_ref().unwrap().update(cx, |panel, cx| {
                    panel.rejected(ticket, cx);
                    assert!(panel.tool_checked(&panel.snapshot.as_ref().unwrap().items[0]));
                    panel.mcp.set_open(true, true);
                    cx.notify();
                });
                window.refresh();
                window.draw(cx).clear(cx);
                assert_eq!(cx.global::<ToolLayout>().0.take().len(), 2);
                view.as_ref().unwrap().update(cx, |panel, cx| {
                    panel.servers.insert(format!("mcp:{}", "a".repeat(64)), pion_ui::animation::Disclosure::new(true));
                    cx.notify();
                });
                window.refresh();
                window.draw(cx).clear(cx);
            }).unwrap();
        }
        cx.to_async().spawn(async |cx| { cx.update(|cx| cx.quit()); }).detach();
    });
}
