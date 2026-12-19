//! Local diagnostic messages and their transcript chrome.

use std::{cell::Cell, rc::Rc};
use gpui::{App, Div, Pixels, RenderOnce, Window, div, prelude::*, px};
use super::{MUTED, ink, transcript_clearance};

#[derive(IntoElement)]
pub(super) struct SampleTranscriptContent {
    pub(super) messages: Div,
    pub(super) clearance: Option<Rc<Cell<Pixels>>>,
}

impl RenderOnce for SampleTranscriptContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // Keep the existing sample padding even when the composer is inline.
        self.messages.pb(px(24.) + transcript_clearance(self.clearance.as_deref()))
    }
}

pub(super) fn diagnostic_transcript_heading(forced: bool) -> Div {
    div().flex().flex_col().gap(px(8.)).pb(px(8.))
        .text_size(px(24.)).line_height(px(34.)).text_color(ink(forced, 0xf2e8dc))
        .child("诊断预览 · 本地示例")
        .child(div().text_size(px(15.)).line_height(px(25.)).text_color(ink(forced, MUTED))
            .child("查看真实 Pi 会话，请使用 ./dev.sh 启动业务工作区。"))
}

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub(super) title: &'static str,
    pub(super) prompt: &'static str,
    pub(super) reply: &'static str,
    pub(super) follow_up: &'static str,
    pub(super) closing: &'static str,
    pub(super) stages: [&'static str; 3],
}

impl Sample {
    pub(super) fn for_route(bot: bool, route: &str) -> Self {
        // Root supplies the complete identity for state ownership. The known
        // demo names below select copy only; they never alias scroll state.
        let name = route.rsplit(['/', ':']).next().unwrap_or_default();
        let (title, prompt, reply, stages) = match (bot, name) {
            (true, "amber") => ("本地预览 · 夜景", "给这段夜景起个名字。", "「灯火入海」——让远处的微光成为画面的落点。",
                ["例：提取夜景的关键词", "例：围绕远处微光构思", "例：给出一个标题"]),
            (true, "violet") => ("本地预览 · 留白", "把这一页变得安静一点。", "留下一处主标题，把次要说明收进留白里。",
                ["例：观察文字层级", "例：先保留主标题", "例：列出减法建议"]),
            (true, "mint") => ("本地预览 · 薄荷", "给窗边的薄荷写一句便签。", "朝光生长，记得喝水。",
                ["例：识别薄荷和窗边", "例：选取一句短文案", "例：展示便签文字"]),
            (true, _) => ("本地预览 · 观察卡", "帮我整理一张散步观察卡。", "从光线、声音和脚步开始。每项只留一条最想记下的细节。",
                ["例：识别散步记录的目标", "例：按光线、声音、脚步归类", "例：整理为一张观察卡"]),
            (false, "glass") => ("本地预览 · 玻璃", "玻璃界面的第一版保留什么？", "保留清晰的轮廓和文字，把背景的变化留给透射与反射。",
                ["例：读设计要求", "例：优先保证文字与轮廓", "例：整理设计重点"]),
            (false, "motion" | "sidebar") => ("本地预览 · 导航", "怎样让切换时更容易辨认当前位置？", "固定选中项的视觉标记，让其余内容在各自的区域内移动。",
                ["例：定位导航目标", "例：保留选中标记", "例：说明切换规则"]),
            (false, _) => ("本地预览 · 散步", "怎么记下一次散步？", "用三句话就够了：走到了哪里、听见了什么、哪一刻想停下来。",
                ["例：识别问题", "例：提炼三条记录线索", "例：给出简短建议"]),
        };
        let (follow_up, closing) = match (bot, name) {
            (true, "tide" | "") => ("可以留一项空白吗？", "可以。最后一行留空，写下沿路遇到的意外。"),
            (false, "welcome" | "") => ("想留作日记的开头。", "试试用一个具体的画面开场：「转过街角，风里带着雨后的气味。」"),
            _ => ("", ""),
        };
        Self { title, prompt, reply, follow_up, closing, stages }
    }
}
