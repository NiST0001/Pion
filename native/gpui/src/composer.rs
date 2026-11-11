use gpui::{div, prelude::*, px, rgb, App, Context, Entity, EntityInputHandler, EventEmitter, Focusable, Subscription, Window};
use crate::theme::{self, NativePalette, CARD_RADIUS};
use gpui_base::input::{InputBase, InputEvent, Textarea, TextareaState};

const PREVIEW_MAX_BYTES: usize = 16 * 1024;

fn preview_text(draft: &str, composing: bool) -> Result<String, &'static str> {
    if composing { return Err("请先确认输入法候选；草稿保持原样。"); }
    if draft.trim().is_empty() { return Err("输入一些文字后再预览。"); }
    if draft.len() > PREVIEW_MAX_BYTES { return Err("本地预览限 16 KiB；完整草稿仍保留在输入框。"); }
    Ok(draft.to_string())
}

/// A validated UI preview receipt; consumers supply their own owner and admission gates.
#[derive(Clone)]
pub struct LocalPreview { pub receipt: u64, pub text: String }

/// Local-only editor. It has no sidecar, SDK, session identity or dispatch capability.
pub struct Composer {
    input: Entity<TextareaState>,
    palette: NativePalette,
    preview: String,
    receipt: u64,
    notice: &'static str,
    _input_subscription: Subscription,
}

impl EventEmitter<LocalPreview> for Composer {}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx)
            .placeholder("在这里编辑中文、emoji 和多行草稿…")
            .auto_grow(3, 8)
            .submit_on_enter(true));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            match event {
                InputEvent::PressEnter { secondary: false, shift: false } => this.preview(window, cx),
                _ => cx.notify(),
            }
        });
        Self { input, palette: NativePalette::default(), preview: String::new(), receipt: 0, notice: "仅当前窗口内存 · 关闭后草稿不保留", _input_subscription: subscription }
    }

    pub fn local_preview(&self) -> Option<&str> {
        (!self.preview.is_empty()).then_some(self.preview.as_str())
    }

    pub fn draft_text(&self, cx: &App) -> String { self.input.read(cx).value().to_string() }

    pub fn set_palette(&mut self, palette: NativePalette, cx: &mut Context<Self>) {
        if self.palette != palette {
            self.palette = palette;
            cx.notify();
        }
    }

    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composing = self.input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some());
        let draft = self.input.read(cx).value();
        match preview_text(draft.as_ref(), composing) {
            Ok(text) => {
                let Some(receipt) = self.receipt.checked_add(1) else {
                    self.notice = "本地预览编号已用尽；草稿保持原样。"; cx.notify(); return;
                };
                self.receipt = receipt;
                self.preview = text.clone();
                self.notice = "已更新本地预览；未发送给模型，输入草稿保持原样。";
                cx.emit(LocalPreview { receipt, text });
            },
            Err(message) => self.notice = message,
        }
        cx.notify();
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette.colors();
        let focused = self.input.focus_handle(cx).is_focused(window);
        let compact = crate::shell_layout::compact_composer(f32::from(window.viewport_size().height));
        div().w_full().flex().flex_col().gap(px(if compact { 6. } else { 12. }))
            .when(!compact, |view| view.child(div().flex().items_center().justify_between()
                .child(div().text_size(px(12.)).text_color(rgb(c.text)).child("本地草稿"))
                .child(div().text_size(px(11.)).text_color(rgb(c.warm)).child("尚未发送"))))
            .child(InputBase::new("native-composer").w_full().min_h(px(if compact { 64. } else { 96. }))
                .max_h(px(if compact { 96. } else { 240. }))
                .p_4().rounded(px(CARD_RADIUS)).border_1().border_color(rgb(c.border))
                .bg(rgb(c.surface)).text_color(rgb(c.text))
                .focused(focused)
                .styles(|styles| styles.focused(|style| style.border_color(rgb(c.accent))))
                .accessibility_label("本地草稿，Enter 仅预览，Shift+Enter 换行")
                .child(Textarea::new(&self.input)))
            .child(div().flex().justify_between().items_center().gap_3()
                .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(rgb(c.muted))
                    .child("Enter 预览 · Shift+Enter 换行"))
                .child(theme::button("preview-draft", "预览 ↑", self.palette)
                    .flex_shrink_0().border_color(rgb(c.accent))
                    .on_click(cx.listener(|this, _, window, cx| this.preview(window, cx)))))
            .when(!compact, |view| view.child(div().text_size(px(11.)).text_color(rgb(c.muted)).child(self.notice)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_preserves_unicode_and_newlines_without_mutating_draft() {
        let draft = "中文 👩🏽‍💻 e\u{301}\n第二行".to_string();
        assert_eq!(preview_text(&draft, false).unwrap(), draft);
    }
    #[test]
    fn composing_empty_and_oversized_drafts_are_not_previewed() {
        assert!(preview_text("候选", true).is_err());
        assert!(preview_text(" \n\t", false).is_err());
        assert!(preview_text(&"中".repeat(PREVIEW_MAX_BYTES), false).is_err());
        assert!(preview_text(&"x".repeat(PREVIEW_MAX_BYTES), false).is_ok());
    }
}
