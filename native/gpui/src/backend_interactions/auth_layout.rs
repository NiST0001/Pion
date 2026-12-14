//! Group the existing auth actions for display. The panel still owns every
//! button's activation, input generation and the masked challenge editor.
use super::{AuthAction, WorkspaceAction, auth_input::AuthEditor};
use crate::{backend_auth::LoginAuthType, p4_models::panel_style};
use gpui::{AnyElement, App, Div, FontWeight, SharedString, Window, div, prelude::*, px, rgb};
use pion_native_dev::theme::NativePalette;
use std::collections::BTreeMap;

fn provider(action: WorkspaceAction) -> Option<(usize, &'static str)> {
    let WorkspaceAction::Auth(_, action) = action else {
        return None;
    };
    match action {
        AuthAction::Login(i, LoginAuthType::OAuth) => Some((i, "OAuth 登录")),
        AuthAction::Login(i, LoginAuthType::ApiKey) => Some((i, "API Key 登录")),
        AuthAction::Logout(i) => Some((i, "登出")),
        _ => None,
    }
}

pub(super) fn button(
    action: WorkspaceAction,
    id: &str,
    label: &SharedString,
    generation: u64,
    enabled: bool,
    palette: NativePalette,
    window: &mut Window,
    cx: &mut App,
) -> gpui_base::Button {
    let (caption, accessible) = if let Some((_, caption)) = provider(action) {
        (SharedString::from(caption), SharedString::from(format!("{caption} · {label}")))
    } else {
        let caption: &str = match action {
            WorkspaceAction::OpenAuth => "打开",
            WorkspaceAction::CloseAuth => "收起",
            _ => label,
        };
        (SharedString::from(caption.to_owned()), label.clone())
    };
    // The shared workspace wrapper projects the whole button once.
    panel_style::action(id.to_owned(), caption, enabled, generation, palette, window, cx)
        .accessibility_label(accessible)
        .0
        .min_w_0()
        .max_w_full()
        .h_auto()
        .min_h(px(42.))
        .py_2()
        .line_height(px(26.))
        .whitespace_normal()
        .when(palette != NativePalette::Contrast, |b| match action {
            WorkspaceAction::OpenAuth
            | WorkspaceAction::SubmitAuthText
            | WorkspaceAction::Auth(_, AuthAction::Prepare | AuthAction::OpenLink(_)) => {
                b.text_color(rgb(palette.colors().accent))
            }
            WorkspaceAction::Auth(_, AuthAction::Logout(_)) => b.text_color(rgb(palette.colors().muted)),
            _ => b,
        })
}

#[derive(Default)]
pub(super) struct Layout {
    toolbar: Vec<AnyElement>,
    choices: Vec<AnyElement>,
    providers: BTreeMap<usize, (SharedString, Vec<AnyElement>)>,
    pages: Vec<AnyElement>,
    submit: Option<AnyElement>,
}

impl Layout {
    pub(super) fn push(&mut self, action: WorkspaceAction, label: &SharedString, button: AnyElement) {
        if let Some((i, _)) = provider(action) {
            let (_, buttons) = self.providers.entry(i).or_insert_with(|| (label.clone(), Vec::new()));
            buttons.push(button);
            return;
        }
        match action {
            WorkspaceAction::OpenAuth | WorkspaceAction::CloseAuth | WorkspaceAction::Auth(_, AuthAction::Refresh) => {
                self.toolbar.push(button);
            }
            WorkspaceAction::Auth(_, AuthAction::PreviousPage | AuthAction::NextPage) => self.pages.push(button),
            WorkspaceAction::SubmitAuthText => self.submit = Some(button),
            _ => self.choices.push(button),
        }
    }

    pub(super) fn render(
        self,
        status: Option<&SharedString>,
        code: Option<&SharedString>,
        editor: Option<&AuthEditor>,
        palette: NativePalette,
        cx: &App,
    ) -> Option<Div> {
        if self.toolbar.is_empty() && status.is_none() {
            return None;
        }
        let mut card = panel_style::settings_surface(palette, cx).child(
            panel_style::actions()
                .w_full()
                .justify_between()
                .child(
                    div()
                        .text_size(px(24.))
                        .line_height(px(32.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.colors().text))
                        .child("登录管理"),
                )
                .child(panel_style::actions().children(self.toolbar)),
        );
        if let Some(detail) = status.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            card = card.child(panel_style::settings_hint(detail, palette).w_full().min_w_0().whitespace_normal());
        }
        if let Some(code) = code {
            card = card.child(
                panel_style::settings_row("设备代码", "", palette)
                    .child(div().text_size(px(23.)).font_weight(FontWeight::SEMIBOLD).child(code.clone())),
            );
        }
        if let (Some(editor), Some(submit)) = (editor, self.submit) {
            card = card.child(
                div()
                    .id("backend-auth-text-controls")
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(panel_style::input(&editor.input, palette, cx))
                    .child(panel_style::actions().child(submit)),
            );
        }
        if !self.choices.is_empty() {
            card = card.child(panel_style::actions().children(self.choices));
        }
        for (_, (name, buttons)) in self.providers {
            card = card
                .child(panel_style::settings_row(&name, "", palette).child(panel_style::actions().children(buttons)));
        }
        if !self.pages.is_empty() {
            card = card.child(panel_style::actions().w_full().justify_end().children(self.pages));
        }
        Some(card)
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn methods_share_a_provider_row_and_wrap_in_a_narrow_card() {
    use gpui::{AnyWindowHandle, Context, Render, ScrollHandle, WindowBounds, WindowOptions, bounds, point, size};

    struct Sample([ScrollHandle; 3]);

    impl Render for Sample {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let mut layout = Layout::default();
            let name = SharedString::from("fixture-provider");
            let palette = NativePalette::default();
            for (i, method) in [
                AuthAction::Login(2, LoginAuthType::OAuth),
                AuthAction::Login(2, LoginAuthType::ApiKey),
                AuthAction::Logout(2),
            ]
            .into_iter()
            .enumerate()
            {
                let action = WorkspaceAction::Auth(1, method);
                let button = button(action, &format!("method-{i}"), &name, 1, true, palette, window, cx);
                let measured = div().id(("auth-button", i)).track_scroll(&self.0[i]).child(button);
                layout.push(action, &name, measured.into_any_element());
            }
            assert_eq!(layout.providers.len(), 1);
            layout.render(Some(&name), None, None, palette, cx).unwrap()
        }
    }

    gpui_platform::headless().run(|cx| {
        gpui_base::init(cx);
        for (width, wraps) in [(900., false), (310., true)] {
            let win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds(
                            point(px(0.), px(0.)),
                            size(px(width), px(620.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| Sample(Default::default())),
                )
                .unwrap();
            AnyWindowHandle::from(win)
                .update(cx, |view, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let buttons = view.downcast::<Sample>().unwrap().read(cx).0.each_ref().map(ScrollHandle::bounds);
                    for rect in buttons {
                        assert!(
                            rect.size.height >= px(40.) && rect.left() >= px(0.) && rect.right() <= px(width),
                            "{rect:?}"
                        );
                    }
                    assert_eq!(buttons[2].top() > buttons[0].top(), wraps, "{buttons:?}");
                })
                .unwrap();
        }
        cx.to_async().spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
