use gpui::{div, prelude::*, px, rgb, Context, Div, Entity, FontWeight, ScrollHandle, Subscription, Window};
use gpui_base::SelectableText;
use std::{cell::RefCell, rc::Rc};
use pion_native_dev::{agent_client::ReadOnlyPaths, read_only_owner::ReadOnlyOwner};

use crate::{read_only_view::ReadOnlyView, chat_lab::ChatLab, composer::Composer, controls_lab::ControlsLab, lab_content::ContentLab,
    terminal_lab::TerminalLab, shell_layout, theme::{self, NativePalette, CARD_RADIUS}, visual};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabPage { Draft, Content, Controls, Terminal, Chat, ReadOnly }

#[derive(Clone, Copy)]
pub struct StartupFixture { page: LabPage, development: bool, pub palette: NativePalette }

fn start_local_backend_on_first_frame(development: bool) -> bool {
    !development
}

fn show_placeholder_workspace(development: bool, page: LabPage) -> bool {
    development && page != LabPage::ReadOnly
}

fn parse_startup_fixture(page: Option<&str>, palette: Option<&str>) -> Result<StartupFixture, String> {
    let page = match page.unwrap_or("readonly") {
        "draft" => LabPage::Draft, "content" => LabPage::Content,
        "controls" => LabPage::Controls, "terminal" => LabPage::Terminal, "chat" => LabPage::Chat,
        "readonly" => LabPage::ReadOnly,
        _ => return Err("unsupported PION_NATIVE_DEV_FIXTURE".into()),
    };
    let palette = match palette.unwrap_or("tidal") {
        "tidal" => NativePalette::Tidal, "pearl" => NativePalette::Pearl,
        "contrast" => NativePalette::Contrast,
        _ => return Err("unsupported PION_NATIVE_DEV_PALETTE".into()),
    };
    Ok(StartupFixture { page, development: page != LabPage::ReadOnly, palette })
}

pub fn startup_fixture() -> Result<StartupFixture, String> {
    let get = |key| std::env::var_os(key).map(|value| value.into_string()
        .map_err(|_| format!("{key} must be UTF-8"))).transpose();
    parse_startup_fixture(get("PION_NATIVE_DEV_FIXTURE")?.as_deref(), get("PION_NATIVE_DEV_PALETTE")?.as_deref())
}

pub struct NativeDev {
    composer: Entity<Composer>,
    palette: NativePalette,
    normal_palette: NativePalette,
    page: LabPage,
    development: bool,
    content: Entity<ContentLab>,
    controls: Entity<ControlsLab>,
    terminal: Entity<TerminalLab>,
    chat: Entity<ChatLab>,
    read_only: Entity<ReadOnlyView>,
    business_configured: bool,
    interactive: bool,
    draft_scroll: ScrollHandle,
    gpu_info: String,
    sidebar_open: bool,
    inspector_open: bool,
    close_pending: bool,
    _composer_observer: Subscription,
    _command_close: Subscription,
}

impl NativeDev {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, initial: StartupFixture,
        owner: Rc<RefCell<ReadOnlyOwner>>, paths: Option<ReadOnlyPaths>, cwd: Option<String>) -> Self {
        let composer = cx.new(|cx| Composer::new(window, cx));
        let observer = cx.observe(&composer, |_, _, cx| cx.notify());
        let content = cx.new(|cx| ContentLab::new(window, cx));
        let controls = cx.new(|cx| ControlsLab::new(window, cx));
        let terminal = cx.new(|cx| TerminalLab::new(window, cx));
        let chat = cx.new(|cx| ChatLab::new(window, cx));
        let business_configured = paths.is_some();
        let interactive = owner.borrow().mode() == crate::agent_wire::AgentMode::Interactive;
        let read_only = cx.new(|cx| ReadOnlyView::new(owner, paths, cwd, window, cx));
        let command_close = cx.subscribe_in(&read_only, window, |this, _, _: &crate::read_only_view::CommandWindowClose, window, cx| {
            this.request_window_close(window, cx);
        });
        read_only.update(cx, |view, cx| {
            view.set_development(initial.development, cx);
            view.set_palette(initial.palette, cx); view.set_active(initial.page == LabPage::ReadOnly, cx);
        });
        composer.update(cx, |view, cx| view.set_palette(initial.palette, cx));
        content.update(cx, |view, cx| { view.set_palette(initial.palette, cx); view.set_active(initial.page == LabPage::Content, cx); });
        controls.update(cx, |view, cx| { view.set_palette(initial.palette, cx); view.set_active(initial.page == LabPage::Controls, cx); });
        terminal.update(cx, |view, cx| { view.set_palette(initial.palette, cx); view.set_active(initial.page == LabPage::Terminal, cx); });
        chat.update(cx, |view, cx| { view.set_palette(initial.palette, cx); view.set_active(initial.page == LabPage::Chat, cx); });
        cx.on_next_frame(window, |this, window, cx| {
            // Start only after the real window reaches its first frame; the view owns path admission.
            if start_local_backend_on_first_frame(this.development) {
                this.read_only.update(cx, |view, cx| view.start_local_backend(cx));
            }
            let specs = window.gpu_specs();
            this.gpu_info = specs.as_ref().map(|gpu| format!("{} / {} / software={}",
                gpu.device_name, gpu.driver_name, gpu.is_software_emulated)).unwrap_or_else(|| "未报告".into());
            eprintln!("[pion-native] Wayland window scale={} viewport={:?} renderer=wgpu specs={:?}",
                window.scale_factor(), window.viewport_size(), specs);
            cx.notify();
        });
        Self {
            composer, palette: initial.palette,
            normal_palette: if initial.palette == NativePalette::Contrast { NativePalette::Tidal } else { initial.palette },
            page: initial.page, development: initial.development,
            content, controls, terminal, chat, read_only, business_configured, interactive,
            draft_scroll: ScrollHandle::new(),
            gpu_info: "等待首帧".into(), sidebar_open: true,
            inspector_open: false, close_pending: false, _composer_observer: observer, _command_close: command_close,
        }
    }

    /// Retain the same Root child/window until journal and actual owner drain.
    pub fn request_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_pending { return; }
        self.close_pending = true; self.page = LabPage::ReadOnly;
        self.read_only.update(cx, |view, cx| view.request_host_close(window, cx));
        let retained = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
                let result = cx.update(|window, app| retained.update(app, |this, cx| {
                    if this.read_only.update(cx, |view, cx| view.host_close_ready(window, cx)) {
                        window.remove_window(); true
                    } else { false }
                }));
                match result { Ok(false) => {}, _ => break }
            }
        }).detach();
        cx.notify();
    }

    fn apply_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        self.palette = palette;
        theme::apply_input_theme(palette, cx);
        self.composer.update(cx, |view, cx| view.set_palette(palette, cx));
        self.content.update(cx, |view, cx| view.set_palette(palette, cx));
        self.controls.update(cx, |view, cx| view.set_palette(palette, cx));
        self.terminal.update(cx, |view, cx| view.set_palette(palette, cx));
        self.chat.update(cx, |view, cx| view.set_palette(palette, cx));
        self.read_only.update(cx, |view, cx| view.set_palette(palette, cx));
        cx.notify();
    }

    fn switch_palette(&mut self, cx: &mut Context<Self>) {
        if self.palette != NativePalette::Contrast {
            self.normal_palette = self.palette.alternate();
            self.apply_palette(self.normal_palette, cx);
        }
    }

    fn select_page(&mut self, page: LabPage, cx: &mut Context<Self>) {
        if !self.development { return; }
        self.page = page;
        self.content.update(cx, |view, cx| view.set_active(page == LabPage::Content, cx));
        self.controls.update(cx, |view, cx| view.set_active(page == LabPage::Controls, cx));
        self.terminal.update(cx, |view, cx| view.set_active(page == LabPage::Terminal, cx));
        self.chat.update(cx, |view, cx| view.set_active(page == LabPage::Chat, cx));
        self.read_only.update(cx, |view, cx| view.set_active(page == LabPage::ReadOnly, cx));
        eprintln!("[pion-native] local fixture page={page:?}");
        cx.notify();
    }

    fn toggle_sidebar(&mut self, width: f32, cx: &mut Context<Self>) {
        let layout = shell_layout::resolve(width, self.sidebar_open, self.inspector_open);
        self.sidebar_open = !layout.sidebar;
        if self.sidebar_open && !shell_layout::resolve(width, true, self.inspector_open).sidebar {
            self.inspector_open = false;
        }
        cx.notify();
    }

    fn sidebar(&self) -> Div {
        let c = self.palette.colors();
        div().w(px(shell_layout::SIDEBAR_WIDTH)).flex_shrink_0().h_full()
            .bg(rgb(c.panel)).border_r_1().border_color(rgb(c.border))
            .p_5().flex().flex_col().gap_5()
            .child(div().flex().items_center().justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("工作区"))
                .child(pill("待接入", self.palette)))
            .child(div().rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border))
                .p_4().flex().flex_col().gap_3()
                .child(div().text_size(px(13.)).child("尚未连接项目"))
                .child(div().text_size(px(12.)).text_color(rgb(c.muted))
                    .child("项目与会话将在业务接线后显示。")))
            .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child("当前为原生交互原型"))
            .child(div().flex_1())
            .child(div().flex().flex_col().gap_2().text_size(px(11.))
                .child(div().text_color(rgb(c.muted)).child("外观预览 · 仅本窗口"))
                .child(div().flex().items_center().gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(c.accent)))
                    .child(self.palette.label())))
    }

    fn inspector(&self) -> impl IntoElement + use<> {
        let c = self.palette.colors();
        div().id("native-inspector").w(px(shell_layout::INSPECTOR_WIDTH)).flex_shrink_0()
            .h_full().overflow_y_scroll().bg(rgb(c.panel)).p_5()
            .border_l_1().border_color(rgb(c.border)).flex().flex_col().gap_5()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("诊断与边界"))
            .child(fact("界面", "GPUI 原生渲染", self.palette))
            .child(fact("图形入口", "Linux Wayland / wgpu", self.palette))
            .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(format!("首帧 GPU: {}", self.gpu_info)))
            .child(fact("动态效果", "静态背景 · 无位移动效", self.palette))
            .child(fact("Node sidecar", "启动握手已完成", self.palette))
            .child(div().text_size(px(11.)).text_color(rgb(c.muted))
                .child("握手仅描述启动时刻；当前存活状态未持续探测。"))
            .child(fact("Agent / 模型 / 工具", "本窗口保持关闭", self.palette))
            .child(fact("Pion 配置与凭据", if self.business_configured {
                "显式连接仅用隔离配置 · 认证关闭"
            } else { "业务未配置 · 凭据未加载" }, self.palette))
            .child(div().border_t_1().border_color(rgb(c.border)).pt_4()
                .flex().flex_col().gap_2()
                .child(div().text_size(px(12.)).text_color(rgb(c.warm)).child("G1 后端已独立验收"))
                .child(div().text_size(px(11.)).text_color(rgb(c.muted))
                    .child("只读页仅在显式配置且点击连接后启用业务管道。合成会话、外观与面板开关仍仅内存生效。")))
    }

    fn welcome(&self) -> impl IntoElement + use<> {
        let c = self.palette.colors();
        div().relative().w_full().min_h(px(300.)).flex_1().overflow_hidden()
            .when(self.palette != NativePalette::Contrast, |view| view.child(visual::ambient(self.palette)))
            .child(div().relative().p_8().flex().flex_col().gap_5()
                .child(div().text_size(px(11.)).text_color(rgb(c.accent)).child("P I O N  /  N A T I V E"))
                .child(div().text_size(px(30.)).font_weight(FontWeight::LIGHT)
                    .child("让思考，有处安放。"))
                .child(div().max_w(px(380.)).text_size(px(14.)).text_color(rgb(c.muted))
                    .child("从一段草稿开始，体验原生输入与安静的工作区。"))
                .child(div().flex().gap_2()
                    .child(pill("原生编辑", self.palette))
                    .child(pill("仅本地预览", self.palette))))
    }

    fn preview(&self, text: String) -> impl IntoElement + use<> {
        let c = self.palette.colors();
        div().w_full().flex().flex_col().gap_4().p_6()
            .child(div().flex().items_center().justify_between()
                .child(div().text_size(px(12.)).text_color(rgb(c.muted)).child("草稿预览"))
                .child(pill("未发送", self.palette)))
            .child(div().w_full().p_5().rounded(px(CARD_RADIUS))
                .border_1().border_color(rgb(c.border)).bg(rgb(c.surface))
                .child(SelectableText::new("local-preview-text", text)))
            .child(div().text_size(px(11.)).text_color(rgb(c.muted))
                .child("这里展示上次明确预览的草稿。编辑输入框会保留该预览，直至再次按 Enter 或点击预览。"))
    }
}

fn pill(text: &'static str, palette: NativePalette) -> Div {
    let c = palette.colors();
    div().px_2().py_1().rounded_full().border_1().border_color(rgb(c.border))
        .bg(rgb(c.panel)).text_size(px(10.)).text_color(rgb(c.muted)).child(text)
}

fn fact(label: &'static str, value: &'static str, palette: NativePalette) -> Div {
    let c = palette.colors();
    div().flex().flex_col().gap_2()
        .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(label))
        .child(div().text_size(px(13.)).text_color(rgb(c.text)).child(value))
}

impl Render for NativeDev {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let layout = shell_layout::resolve(width, self.sidebar_open, self.inspector_open);
        let c = self.palette.colors();
        // The business workspace owns its session sidebar and never exposes fixture navigation.
        // Keep every lab entity resident so explicit development page changes retain local state.
        if !self.development {
            return div().size_full().flex().flex_col().overflow_hidden()
                .bg(rgb(c.background)).text_color(rgb(c.text)).text_size(px(13.))
                .child(div().h(px(48.)).flex_shrink_0().px_5()
                    .border_b_1().border_color(rgb(c.border)).flex().items_center().gap_3()
                    .child(div().font_weight(FontWeight::BOLD).text_size(px(17.)).child("Pion"))
                    .child(div().flex_1())
                    .child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(if self.interactive { "工作区" } else { "只读工作区" }))
                    .child(theme::button("quit", "退出", self.palette).on_click(cx.listener(|this, _, window, cx| this.request_window_close(window, cx)))))
                .child(div().flex_1().min_w_0().min_h_0().overflow_hidden()
                    .child(self.read_only.clone()))
                .into_any_element();
        }
        let placeholder_workspace = show_placeholder_workspace(self.development, self.page);
        let preview = self.composer.read(cx).local_preview().map(str::to_owned);
        let content = match self.page {
            LabPage::Draft => div().id("workspace-content").flex().flex_col().size_full().min_h_0()
                .overflow_y_scroll().track_scroll(&self.draft_scroll)
                .child(match preview {
                    Some(text) => self.preview(text).into_any_element(),
                    None => self.welcome().into_any_element(),
                }).into_any_element(),
            LabPage::Content => self.content.clone().into_any_element(),
            LabPage::Controls => self.controls.clone().into_any_element(),
            LabPage::Terminal => self.terminal.clone().into_any_element(),
            LabPage::Chat => self.chat.clone().into_any_element(),
            LabPage::ReadOnly => self.read_only.clone().into_any_element(),
        };
        let inspector_available = width >= shell_layout::RAIL_WIDTH
            + shell_layout::MIN_CONTENT_WIDTH + shell_layout::INSPECTOR_WIDTH;

        div().size_full().flex().flex_col().overflow_hidden()
            .bg(rgb(c.background)).text_color(rgb(c.text)).text_size(px(13.))
            .child(div().h(px(56.)).flex_shrink_0().px_5().border_b_1().border_color(rgb(c.border))
                .flex().items_center().gap_3()
                .child(div().font_weight(FontWeight::BOLD).text_size(px(17.)).child("PION"))
                .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(rgb(c.muted))
                    .when(width >= 900., |view| view.child("原生工作区 / 本地草稿")))
                .child(pill("诊断模式", self.palette))
                .child(theme::button("palette", format!("外观：{}", self.palette.label()), self.palette)
                    .accessibility_label(format!("切换到{}外观，仅本窗口", self.palette.alternate().label()))
                    .disabled(self.palette == NativePalette::Contrast)
                    .on_click(cx.listener(|this, _, _, cx| this.switch_palette(cx))))
                .child(theme::button("contrast", "高对比", self.palette)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = if this.palette == NativePalette::Contrast { this.normal_palette } else { NativePalette::Contrast };
                        this.apply_palette(next, cx);
                    })))
                .child(theme::button("inspector", "诊断", self.palette)
                    .disabled(!inspector_available)
                    .accessibility_label(if layout.inspector { "收起诊断面板" } else { "打开诊断面板" })
                    .when(layout.inspector, |button| button.bg(rgb(c.raised)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inspector_open = !this.inspector_open;
                        cx.notify();
                    })))
                .child(theme::button("quit", "退出", self.palette).on_click(cx.listener(|this, _, window, cx| this.request_window_close(window, cx)))))
            .child(div().flex().flex_1().min_h_0().overflow_hidden()
                .when(placeholder_workspace, |view| view.child(div().w(px(shell_layout::RAIL_WIDTH)).flex_shrink_0().h_full()
                    .border_r_1().border_color(rgb(c.border)).py_5()
                    .flex().flex_col().items_center().gap_3()
                    .child(theme::button("sidebar", "栏", self.palette)
                        .accessibility_label(if layout.sidebar { "收起工作区侧栏" } else { "显示工作区侧栏" })
                        .when(layout.sidebar, |button| button.bg(rgb(c.raised)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_sidebar(f32::from(window.viewport_size().width), cx);
                        })))
                    .child(div().flex_1())
                    .child(div().text_size(px(10.)).text_color(rgb(c.muted)).child("DEV"))))
                .when(placeholder_workspace && layout.sidebar, |view| view.child(self.sidebar()))
                .child(div().flex().flex_col().flex_1().min_w_0().min_h_0().overflow_hidden()
                    .child(div().flex_shrink_0().px_3().py_2().flex().gap_2()
                        .children([
                            ("lab-draft", "草稿", LabPage::Draft), ("lab-content", "正文", LabPage::Content),
                            ("lab-controls", "控件", LabPage::Controls), ("lab-terminal", "终端", LabPage::Terminal),
                            ("lab-chat", "合成", LabPage::Chat), ("lab-readonly", "历史", LabPage::ReadOnly),
                        ].into_iter().map(|(id, label, page)| {
                            theme::button(id, label, self.palette)
                                .when(self.page == page, |button| button.bg(rgb(c.raised)))
                                .on_click(cx.listener(move |this, _, _, cx| this.select_page(page, cx)))
                        })))
                    .child(div().flex_1().min_h_0().overflow_hidden().child(content))
                    .when(!matches!(self.page, LabPage::Chat | LabPage::ReadOnly), |view| view.child(div().flex_shrink_0().p_5().border_t_1().border_color(rgb(c.border))
                        .child(self.composer.clone()))))
                .when(layout.inspector, |view| view.child(self.inspector())))
            .child(div().h(px(28.)).flex_shrink_0().px_5().border_t_1().border_color(rgb(c.border))
                .flex().items_center().justify_between().text_size(px(10.)).text_color(rgb(c.muted))
                .child("GPUI / WAYLAND · 零 WebView")
                .child("本地预览 · Agent 关闭"))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_startup_is_explicit_and_stays_out_of_persisted_theme_ids() {
        let default = parse_startup_fixture(None, None).unwrap();
        assert_eq!(default.page, LabPage::ReadOnly);
        assert!(!default.development);
        assert_eq!(default.palette, NativePalette::Tidal);
        let sample = parse_startup_fixture(Some("controls"), Some("contrast")).unwrap();
        assert_eq!(sample.page, LabPage::Controls);
        assert!(sample.development);
        assert_eq!(sample.palette, NativePalette::Contrast);
        assert!(parse_startup_fixture(Some("agent"), None).is_err());
        assert!(parse_startup_fixture(None, Some("division-dark")).is_err());
    }

    #[test]
    fn only_explicit_labs_enable_development_chrome() {
        for page in ["draft", "content", "controls", "terminal", "chat"] {
            let fixture = parse_startup_fixture(Some(page), None).unwrap();
            assert!(fixture.development);
            assert!(show_placeholder_workspace(fixture.development, fixture.page));
        }
        let readonly = parse_startup_fixture(Some("readonly"), Some("pearl")).unwrap();
        assert_eq!(readonly.page, LabPage::ReadOnly);
        assert!(!readonly.development);
        assert!(!parse_startup_fixture(None, Some("contrast")).unwrap().development);
        for value in ["", "CHAT", "workspace"] {
            assert!(parse_startup_fixture(Some(value), None).is_err());
        }
    }

    #[test]
    fn only_normal_workspace_requests_local_backend_at_first_frame() {
        for page in [None, Some("readonly")] {
            let fixture = parse_startup_fixture(page, None).unwrap();
            assert!(start_local_backend_on_first_frame(fixture.development));
        }
        for page in ["draft", "content", "controls", "terminal", "chat"] {
            let fixture = parse_startup_fixture(Some(page), None).unwrap();
            assert!(!start_local_backend_on_first_frame(fixture.development));
        }
    }

    #[test]
    fn native_exit_sources_keep_live_window_until_drafts_and_owner_drain() {
        let shell = include_str!("shell.rs").split("#[cfg(test)]").next().unwrap();
        assert!(!shell.contains("cx.quit()"));
        assert_eq!(shell.matches("on_click(cx.listener(|this, _, window, cx| this.request_window_close(window, cx)))").count(), 2);
        assert!(shell.find("view.host_close_ready(window, cx)").unwrap() < shell.find("window.remove_window()").unwrap());
        let main = include_str!("main.rs");
        assert!(main.contains("window.on_window_should_close"));
        assert!(main.contains("view.request_window_close(window, cx)"));
        let root = include_str!("read_only_view.rs");
        let gate = root.split("pub fn host_close_ready").nth(1).unwrap().split("pub fn flush_drafts").next().unwrap();
        assert!(gate.find("!self.drafts_drained(cx)").unwrap() < gate.find("request_shutdown()").unwrap());
        assert!(gate.contains("!owner.is_pending()"));
    }
    #[test]
    fn readonly_always_owns_the_session_sidebar() {
        assert!(!show_placeholder_workspace(true, LabPage::ReadOnly));
        assert!(!show_placeholder_workspace(false, LabPage::ReadOnly));
        assert!(!show_placeholder_workspace(false, LabPage::Draft));
    }
}
