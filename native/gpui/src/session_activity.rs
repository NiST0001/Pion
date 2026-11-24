//! Display-only activity for one ordinary chat route. The parent retains one
//! log per route and delivers picker phases only to the initiating route.

use crate::system::file_picker::PickerPhase;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum RecordKey {
    Sample(u8),
    Picker(u64),
}

#[derive(Default)]
pub(super) struct ActivityLog {
    records: Vec<ActivityRecord>,
}

impl ActivityLog {
    pub(super) fn for_route(route: &str) -> Self {
        // Exact sidebar::session_route IDs (cwd byte length, ':', cwd, path)
        // from sidebar/tree.rs. Transcript copy may use a name suffix; we do not.
        let samples = match route {
            "10:/demo/pion/demo/sessions/welcome" => WELCOME,
            "10:/demo/pion/demo/sessions/glass" => GLASS,
            "10:/demo/pion/demo/sessions/motion" => MOTION,
            "18:/demo/pion-feature/demo/sessions/sidebar" => SIDEBAR,
            _ => &[],
        };
        Self { records: samples.to_vec() }
    }

    /// A missing projection is not an observation. Terminal phases stay in
    /// place; the real picker resolves its future at most once per request.
    pub(super) fn observe_picker(&mut self, id: u64, phase: PickerPhase) -> bool {
        match self.picker_slot(id) {
            Ok(index) => {
                let row = &mut self.records[index];
                if !matches!(row.detail, Detail::Picker(PickerPhase::Waiting))
                    || phase == PickerPhase::Waiting
                {
                    return false;
                }
                row.detail = Detail::Picker(phase);
            }
            Err(index) => self.records.insert(index, ActivityRecord {
                key: RecordKey::Picker(id),
                detail: Detail::Picker(phase),
            }),
        }
        true
    }

    fn picker_slot(&self, id: u64) -> Result<usize, usize> {
        // Picker IDs increase at request start. A late observation of an old
        // request still belongs in history, ahead of newer real requests.
        self.records.binary_search_by(|row| match row.key {
            RecordKey::Sample(_) => Ordering::Less,
            RecordKey::Picker(other) => other.cmp(&id),
        })
    }

    pub(super) fn picker_display_index(&self, id: u64) -> Option<usize> {
        self.picker_slot(id).ok().map(|slot| self.records.len() - 1 - slot)
    }

    pub(super) fn records(&self) -> &[ActivityRecord] {
        &self.records
    }

    pub(super) fn get(&self, key: RecordKey) -> Option<&ActivityRecord> {
        match key {
            RecordKey::Sample(_) => self.records.iter()
                .take_while(|row| matches!(row.key, RecordKey::Sample(_)))
                .find(|row| row.key == key),
            RecordKey::Picker(id) => self.picker_slot(id).ok().map(|i| &self.records[i]),
        }
    }

    pub(super) fn headline(&self) -> String {
        let Some(row) = self.records.last() else { return "空闲".into(); };
        match row.detail {
            Detail::Picker(phase) => match phase {
                PickerPhase::Waiting => "正在选择附件",
                PickerPhase::Selected => "空闲 · 上次已选择附件",
                PickerPhase::Cancelled => "空闲 · 上次已取消附件选择",
                PickerPhase::Unconfirmed => "附件选择结果未确认",
            }.into(),
            Detail::Sample { kind, state, name, .. } => {
                let action = match (kind, state) {
                    (SampleKind::Read, SampleState::Running) => "正在读取",
                    (SampleKind::Read, SampleState::Success(_)) => "已读取",
                    (SampleKind::Read, SampleState::Error(_)) => "读取失败",
                    (SampleKind::Tool, SampleState::Running) => "正在使用工具",
                    (SampleKind::Tool, SampleState::Success(_)) => "工具已完成",
                    (SampleKind::Tool, SampleState::Error(_)) => "工具失败",
                    (SampleKind::Mcp, SampleState::Running) => "正在调用 MCP",
                    (SampleKind::Mcp, SampleState::Success(_)) => "MCP 已返回",
                    (SampleKind::Mcp, SampleState::Error(_)) => "MCP 调用失败",
                };
                if matches!(state, SampleState::Running) { format!("示例 · {action} {name}") }
                else { format!("空闲 · 上次示例：{action} {name}") }
            }
        }
    }

    pub(super) fn running_sample(&self) -> bool {
        matches!(self.records.last().map(|row| row.detail), Some(Detail::Sample { state: SampleState::Running, .. }))
    }
}

#[derive(Clone, Copy)]
pub(super) struct ActivityRecord {
    pub(super) key: RecordKey,
    detail: Detail,
}

#[derive(Clone, Copy)]
enum Detail {
    Sample {
        kind: SampleKind,
        state: SampleState,
        name: &'static str,
        input: &'static str,
    },
    Picker(PickerPhase),
}

#[derive(Clone, Copy)]
enum SampleKind { Read, Tool, Mcp }

#[derive(Clone, Copy)]
enum SampleState {
    Running,
    Success(&'static str),
    Error(&'static str),
}

impl ActivityRecord {
    pub(super) fn name(&self) -> &str {
        match self.detail {
            Detail::Sample { name, .. } => name,
            Detail::Picker(_) => "选择附件",
        }
    }

    pub(super) fn state_label(&self) -> &str {
        match self.detail {
            Detail::Sample { state, .. } => match state {
                SampleState::Running => "示例运行中",
                SampleState::Success(_) => "示例成功",
                SampleState::Error(_) => "示例失败",
            },
            Detail::Picker(phase) => match phase {
                PickerPhase::Waiting => "等待选择",
                PickerPhase::Selected => "已选择",
                PickerPhase::Cancelled => "已取消",
                PickerPhase::Unconfirmed => "结果未确认",
            },
        }
    }

    pub(super) fn source_label(&self) -> &str {
        match self.detail {
            Detail::Sample { kind, .. } => match kind {
                SampleKind::Read => "本地示例 · 读取",
                SampleKind::Tool => "本地示例 · 工具",
                SampleKind::Mcp => "本地示例 · MCP",
            },
            Detail::Picker(_) => "系统文件选择器",
        }
    }

    pub(super) fn input(&self) -> &str {
        match self.detail {
            Detail::Sample { input, .. } => input,
            Detail::Picker(_) => "选择本地文件作为附件",
        }
    }

    pub(super) fn result(&self) -> &str {
        match self.detail {
            Detail::Sample { state, .. } => match state {
                SampleState::Running => "示例状态：暂无返回，未执行实际操作。",
                SampleState::Success(text) | SampleState::Error(text) => text,
            },
            Detail::Picker(phase) => match phase {
                PickerPhase::Waiting => "尚未收到系统选择结果。",
                PickerPhase::Selected => "系统已确认选择。",
                PickerPhase::Cancelled => "系统已确认取消。",
                PickerPhase::Unconfirmed => "系统未提供可确认的选择结果。",
            },
        }
    }

    pub(super) fn timing(&self) -> Option<&str> {
        // Neither the picker projection nor these fixtures supplies timing.
        None
    }
}

const fn sample(id: u8, kind: SampleKind, name: &'static str, input: &'static str, state: SampleState) -> ActivityRecord {
    ActivityRecord { key: RecordKey::Sample(id), detail: Detail::Sample { kind, name, input, state } }
}

// Static snapshots for the sidebar's four ordinary sample transcripts. The
// running rows are intentional examples and have no execution or transition.
const WELCOME: &[ActivityRecord] = &[
    sample(1, SampleKind::Read, "散步观察卡", "示例输入：散步记录范例。",
        SampleState::Success("示例返回：地点、声音、想停留的时刻。")),
    sample(2, SampleKind::Tool, "提炼日记线索", "示例输入：将散步观察写成日记开头。",
        SampleState::Success("示例返回：用转过街角时闻到的雨后气味开场。")),
];
const GLASS: &[ActivityRecord] = &[
    sample(3, SampleKind::Read, "初版设计提纲", "示例输入：玻璃界面的首版目标。",
        SampleState::Success("示例返回：优先保留文字的可读性和清晰轮廓。")),
    sample(4, SampleKind::Read, "透射与反射说明", "示例输入：确认背景变化的呈现范围。",
        SampleState::Running),
];
const MOTION: &[ActivityRecord] = &[
    sample(5, SampleKind::Read, "导航动效要求", "示例输入：切换时如何提示当前位置。",
        SampleState::Success("示例返回：选中项需要稳定的视觉标记。")),
    sample(6, SampleKind::Tool, "整理切换规则", "示例输入：固定选中标记，让其余内容在各自区域移动。",
        SampleState::Running),
];
const SIDEBAR: &[ActivityRecord] = &[
    sample(7, SampleKind::Mcp, "导航索引", "示例输入：查找侧栏选中标记的旧设计说明。",
        SampleState::Error("示例错误：索引中没有旧版说明。")),
    sample(8, SampleKind::Mcp, "侧栏设计笔记", "示例输入：查找现版导航的选中标记规则。",
        SampleState::Running),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_full_sidebar_routes_seed_labeled_samples() {
        for (route, headline, active) in [
            ("10:/demo/pion/demo/sessions/welcome", "空闲 · 上次示例：工具已完成 提炼日记线索", false),
            ("10:/demo/pion/demo/sessions/glass", "示例 · 正在读取 透射与反射说明", true),
            ("10:/demo/pion/demo/sessions/motion", "示例 · 正在使用工具 整理切换规则", true),
            ("18:/demo/pion-feature/demo/sessions/sidebar", "示例 · 正在调用 MCP 侧栏设计笔记", true),
        ] {
            let log = ActivityLog::for_route(route);
            assert_eq!(log.headline(), headline);
            assert_eq!(log.running_sample(), active);
            assert!(log.records().iter().all(|row| row.source_label().starts_with("本地示例")
                && row.result().starts_with("示例") && row.timing().is_none()));
        }
        for route in ["", "glass", "10:/demo/fake/demo/sessions/glass", "10:/demo/pion/demo/sessions/sidebar"] {
            let log = ActivityLog::for_route(route);
            assert!(log.records().is_empty());
            assert_eq!(log.headline(), "空闲");
            assert!(!log.running_sample());
        }
        assert!(ActivityLog::default().records().is_empty());
        let sidebar = ActivityLog::for_route("18:/demo/pion-feature/demo/sessions/sidebar");
        assert_eq!(sidebar.get(RecordKey::Sample(7)).unwrap().state_label(), "示例失败");
    }

    #[test]
    fn picker_receipts_override_samples_without_reopening_terminal_rows() {
        let mut log = ActivityLog::for_route("10:/demo/pion/demo/sessions/glass");
        assert!(log.observe_picker(4, PickerPhase::Waiting));
        assert!(!log.observe_picker(4, PickerPhase::Waiting));
        assert_eq!(log.headline(), "正在选择附件");
        assert!(!log.running_sample()); // An actual pending chooser stays static.
        assert!(log.observe_picker(4, PickerPhase::Selected));
        assert!(!log.observe_picker(4, PickerPhase::Waiting));
        assert!(!log.observe_picker(4, PickerPhase::Selected));
        assert!(!log.observe_picker(4, PickerPhase::Cancelled));
        assert_eq!(log.headline(), "空闲 · 上次已选择附件");
        assert!(!log.running_sample());
        assert_eq!(log.records().len(), 3);
        assert_eq!(log.get(RecordKey::Sample(4)).unwrap().name(), "透射与反射说明");
        let picker = log.get(RecordKey::Picker(4)).unwrap();
        assert_eq!(picker.result(), "系统已确认选择。");
        assert_eq!(picker.timing(), None);
    }

    #[test]
    fn late_observations_go_in_history_without_displacing_the_newest_request() {
        let mut log = ActivityLog::default();
        assert!(log.observe_picker(2, PickerPhase::Unconfirmed));
        assert!(log.observe_picker(1, PickerPhase::Cancelled));
        assert_eq!(log.records()[0].key, RecordKey::Picker(1));
        assert_eq!(log.records()[1].key, RecordKey::Picker(2));
        assert_eq!(log.headline(), "附件选择结果未确认");
        assert!(!log.running_sample());
        assert!(!log.observe_picker(2, PickerPhase::Waiting));
    }
}
