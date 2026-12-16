//! A short, rotating caption. Only a change of activity restarts the reading interval.
use super::{Cycle, RunPhase, bump};
use crate::{chat_view::MESSAGE_TEXT_SIZE, theme::SIGNAL_ORANGE};
use gpui::{Div, FontWeight, HighlightStyle, SharedString, StyledText, div, prelude::*, px, rgb};
use pion_ui::effects::motion::Pulse;

#[derive(Default)]
pub(super) struct Captions {
    phase: Option<RunPhase>,
    started: f64,
    variant: usize,
    text: SharedString,
}

impl Captions {
    pub(super) fn sample(&mut self, phase: Option<&RunPhase>, now: f64, immediate: bool) -> Option<SharedString> {
        if self.phase.as_ref() != phase || (!immediate && phase.is_some() && now - self.started >= 5.4) {
            self.phase = phase.cloned();
            self.started = now;
            self.text = phrase(phase?, self.variant);
            self.variant = self.variant.wrapping_add(1);
        }
        phase.map(|_| self.text.clone())
    }
}

fn phrase(phase: &RunPhase, variant: usize) -> SharedString {
    use RunPhase::*;
    let options: &[&str] = match phase {
        Working => &["正在处理", "忙活中，稍等呀", "还在处理呢", "工作进行中"],
        Thinking => &["思考中", "让我想一想", "正在梳理思路", "小脑袋飞速运转中", "正在认真推敲", "再琢磨琢磨"],
        Replying => &["正在写回复", "正在敲字啦", "回复撰写中", "正在一字一句地写", "回信进行中", "哒哒哒，打字中"],
        PreparingTool => &["正在准备调用工具", "工具调用准备中", "正在整理工具参数"],
        Briefing => &["正在给子代理分工", "调教子代理中", "正在写子代理任务单", "给子代理划重点中"],
        Dispatching => &["派发子代理中", "正在召集子代理", "正在给子代理派活儿", "子代理小队集合中"],
        Delegated => &["子代理工作中", "子代理正在忙活", "等子代理捎回结果", "子代理小队出动中"],
        Collecting => &["正在汇总子代理结果", "正在收齐子代理回报", "子代理任务收尾中"],
        Compacting => &["正在压缩上下文", "上下文压缩中", "正在给上下文瘦身"],
        Permission => &["等待你的授权", "等你确认权限", "请看看权限请求"],
        Question => &["等你回答呀", "有个问题想问你", "正在等你的答复"],
        Tool { name, count } => {
            let name = name.trim();
            if name.is_empty() { return "正在使用工具".into(); }
            if *count > 1 {
                return match variant % 2 {
                    0 => format!("{name} 等 {count} 项调用中"),
                    _ => format!("并行调用 {count} 项 · {name}"),
                }.into();
            }
            let action = crate::chat_view::tool_group_view::operation(name);
            return match variant % 4 {
                0 => format!("正在用 {name} 工具"),
                1 if action != name => format!("{name} · {action}中"),
                1 => format!("正在调用 {name}"),
                2 => format!("{name} 工具开工啦"),
                _ => format!("使用 {name} 工具中"),
            }.into();
        }
    };
    options[variant % options.len()].into()
}

pub(super) fn render(text: SharedString, height: f32, seconds: f64, gain: f32, immediate: bool, forced: bool) -> Div {
    let size = (height - 2.).clamp(11., MESSAGE_TEXT_SIZE);
    let label = div().min_w_0().max_w_full().truncate().text_center().text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD).line_height(px(height));
    if immediate || forced {
        return label.text_color(rgb(if forced { 0xffffff } else { SIGNAL_ORANGE })).child(text);
    }
    // Keep the glyph positions fixed. A warm crest crosses the line once per
    // cycle; the three dots breathe in sequence without changing its width.
    let full: SharedString = format!("{text}...").into();
    let length = text.chars().count() as f32;
    let crest = Cycle { period: 1.8, phase: 0. }.progress(seconds) * (length + 5.) - 3.;
    let highlight = rgb(0xffa43d);
    let base = rgb(SIGNAL_ORANGE).blend(highlight.alpha(0.4 * gain));
    let styles = full.char_indices().enumerate().map(|(i, (at, c))| {
        let offset = i as f32;
        let color = if at < text.len() {
            base.blend(highlight.alpha(bump(offset - crest, 2.6)))
        } else {
            let cycle = Cycle { period: 0.9, phase: -(offset - length) * 1.15 };
            base.opacity(Pulse { cycle, floor: 0.25, power: 2 }.sample(seconds))
        };
        (at..at + c.len_utf8(), HighlightStyle { color: Some(color.into()), ..Default::default() })
    }).collect::<Vec<_>>();
    label.child(StyledText::new(full).with_highlights(styles))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_rotate_without_restarting_for_tokens_and_switch_phase_immediately() {
        let mut captions = Captions::default();
        let think = Some(&RunPhase::Thinking);
        let first = captions.sample(think, 0., false).unwrap();
        assert_eq!(first.as_ref(), "思考中");
        assert_eq!(captions.sample(think, 4., false).unwrap(), first);
        assert_ne!(captions.sample(think, 5.5, false).unwrap(), first);
        let tool = RunPhase::Tool { name: "read".into(), count: 1 };
        let label = captions.sample(Some(&tool), 5.6, false).unwrap();
        assert!(label.contains("read"));
        assert_eq!(captions.sample(Some(&tool), 26., true).unwrap(), label);
        assert!(captions.sample(None, 27., false).is_none());
        for phase in [RunPhase::Briefing, RunPhase::Dispatching, RunPhase::Delegated, RunPhase::Collecting] {
            for index in 0..4 { assert!(phrase(&phase, index).contains("子代理")); }
        }
    }
}
