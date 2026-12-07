//! Plain-text bodies for the scoped command reading dialog.
use super::Workspace;
use crate::backend_chat::{Selection, TrustStatus};
use crate::backend_commands::{CommandOutcome, SessionStats};
use pion_native_dev::conversation_state::ConversationMode;
use serde_json::Value;
use std::fmt::Write as _;

// Keep descriptions tied to composer_view/slash_panel and the glass root.
pub(super) const HOTKEYS: &str = concat!(
    "聊天输入框\n",
    "Enter：发送消息或执行精确原生命令\n",
    "Shift+Enter：换行\n",
    "Tab：斜杠菜单打开时补全\n",
    "↑ / ↓：在斜杠菜单内移动选项\n",
    "Enter（斜杠菜单）：执行已完整输入的选中命令，否则补全\n",
    "Esc：关闭斜杠菜单\n",
    "输入法组合期间保留输入，不发送或执行命令。\n\n",
    "工作区\n",
    "Ctrl+Tab：切换 Bot / 普通会话视图\n",
    "Ctrl+1–9：在页签快捷键生效时切换到对应位置\n",
    "Ctrl+Shift+F9：请求最小化窗口\n",
    "Ctrl+Shift+F10：请求切换窗口最大化\n",
    "窗口快捷键在对话框或外观面板打开时停用。\n",
    "F12：打开或关闭外观面板（对话框打开时停用）\n\n",
    "此对话框\n",
    "Esc：关闭",
);

fn metadata(text: &str) -> String {
    // Display-only: preserve the verified target internally, but bound and
    // flatten each visible label, including bidi overrides and line breaks.
    let mut chars = text.chars();
    let mut label: String = chars.by_ref().take(1024).map(|c| {
        if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { ' ' }
        else { c }
    }).collect();
    if chars.next().is_some() { label.push('…'); }
    label
}

pub(super) fn session_text(selection: &Selection, stats: &SessionStats) -> String {
    let name = metadata(stats.name.as_deref().unwrap_or_default());
    let name = if name.trim().is_empty() { "未命名" } else { &name };
    let target = &selection.target;
    let id = metadata(target.session_id.as_deref().unwrap_or("—"));
    let cwd = metadata(&target.cwd);
    let path = metadata(target.session_path.as_deref().unwrap_or("—"));
    let tokens = &stats.tokens;
    format!(concat!(
        "名称：{}\n会话 ID：{}\n项目：{}\n会话文件：{}\n\n",
        "用户消息：{}\n助手消息：{}\n工具调用：{}\n工具结果：{}\n消息合计：{}\n\n",
        "输入：{} tokens\n输出：{} tokens\n缓存读取：{} tokens\n缓存写入：{} tokens\n累计：{} tokens\n",
        "SDK 报告费用：${:.6}\n\n统计范围：此 Pi 会话的全部条目，含其他分支和压缩前历史。账单以服务商记录为准。",
    ), name, id, cwd, path, stats.user_messages, stats.assistant_messages, stats.tool_calls,
        stats.tool_results, stats.total_messages, tokens.input, tokens.output, tokens.cache_read,
        tokens.cache_write, tokens.total, stats.cost)
}

/// Only a settled command can publish a result or recovery suggestion.
pub(super) fn outcome_notice(outcome: &CommandOutcome) -> Option<String> {
    Some(match outcome {
        CommandOutcome::Name(name) => format!("会话名称：{}", metadata(name)),
        CommandOutcome::Exported(path) => format!("已导出到：{}", metadata(path)),
        CommandOutcome::NotSent => "无法执行此命令。".into(),
        CommandOutcome::Unknown => "请检查实际结果后再执行此命令。".into(),
        CommandOutcome::Unavailable => "此命令暂不可用。".into(),
        CommandOutcome::Renamed | CommandOutcome::Compacted => return None,
        _ => outcome.notice()?.into(),
    })
}

fn exact(value: &Value, keys: &[&str]) -> bool {
    value.as_object().is_some_and(|obj| obj.len() == keys.len() && keys.iter().all(|key| obj.contains_key(*key)))
}

/// Decode a bounded typed snapshot. Only local labels and the validated UTC clock
/// are rendered; arbitrary host text is never accepted on the diagnostics route.
pub(crate) fn diagnostics_text(payload: &Value) -> Option<String> {
    let runtime = &payload["runtime"];
    let stderr = &runtime["stderr"];
    if !exact(payload, &["runtime", "activity", "recent"])
        || !exact(runtime, &["status", "stderr"]) || !exact(stderr, &["status", "truncated", "entries"]) { return None; }
    let activity = match payload["activity"].as_str()? {
        "idle" => "暂无发送或继续操作",
        "preparing-send" => "正在准备发送",
        "preparing-resume" => "正在准备继续会话",
        "dispatching" => "已调用发送接口，等待回执",
        _ => return None,
    };
    let runtime_state = match runtime["status"].as_str()? {
        "no-runtime" => "当前目标没有已登记的运行时",
        "unverified" => "运行时归属或状态待核验",
        "starting" => "观察到目标路径正在启动，等待会话身份核验",
        "running" => "已核验的运行时就绪",
        "failed" => "所属运行时失败",
        "stopping" => "所属运行时正在收尾",
        _ => return None,
    };
    let entries = stderr["entries"].as_array()?;
    let recent = payload["recent"].as_array()?;
    let truncated = stderr["truncated"].as_bool()?;
    if entries.len() > 6 || recent.len() > 6 { return None; }
    let stderr_status = match stderr["status"].as_str()? {
        "unavailable" if entries.is_empty() && !truncated => "不可用：当前运行时没有已核验的读取来源",
        "empty" if entries.is_empty() && !truncated => "空：所属进程暂无 stderr",
        "filtered" if entries.is_empty() => "有输出，本次范围内没有可安全展示的片段",
        "available" if !entries.is_empty() => "最近识别到的安全片段（最新在前）",
        _ => return None,
    };
    if runtime["status"] != "running" && stderr["status"] != "unavailable" { return None; }
    let mut text = format!("宿主会话操作：{activity}\nPi RPC 运行时：{runtime_state}\n\nPi RPC 子进程 stderr（仅白名单片段）：{stderr_status}");
    if truncated { text.push_str("\n已截断：仅读取输出尾部，最多显示最近 6 条匹配。"); }
    for entry in entries {
        let excerpt = match entry.as_str()? {
            "startup" => "[pion runtime] Startup failed: …　启动失败；检查 SDK 构件与运行时配置。",
            "cleanup" => "[pion runtime] Runtime cleanup failed.　收尾失败；先确认原操作结束。",
            "missingModule" => "Error [ERR_MODULE_NOT_FOUND]: …　模块加载；检查依赖与运行时入口。",
            "network" => "Error: connect ECONNREFUSED …　连接被拒；检查目标服务或代理。",
            "address" => "Error: getaddrinfo ENOTFOUND …　地址解析；检查 DNS 与服务配置。",
            _ => return None,
        };
        write!(text, "\n• {excerpt}").ok()?;
    }
    text.push_str("\n\n最近会话操作异常（Pion 宿主，当前选择，UTC）：");
    if recent.is_empty() { text.push_str("暂无记录"); }
    for event in recent {
        if !exact(event, &["operation", "outcome", "category", "at"]) { return None; }
        let operation = match event["operation"].as_str()? { "send" => "发送", "resume" => "继续会话", _ => return None };
        let outcome = match event["outcome"].as_str()? { "not-sent" => "未派发", "unknown" => "结果待确认", _ => return None };
        let category = match (event["outcome"].as_str()?, event["category"].as_str()?) {
            ("unknown", "resume-unknown") if operation == "继续会话" => "继续调用后未获确认；先核实会话状态。",
            ("unknown", "dispatch-unknown") if operation == "发送" => "派发后未获确认；先核实会话与队列，避免重复发送。",
            ("not-sent", "preparation-failed") => "准备失败；检查运行时配置与会话可读性。",
            ("not-sent", "sdk-host-patch-required") => "SDK 宿主补丁缺失；检查锁定版本及构件。",
            ("not-sent", "project-untrusted") => "项目未获信任；请在信任面板核对。",
            ("not-sent", "model-unavailable") => "暂无模型；请在模型面板选择。",
            ("not-sent", "scope-unverified") => "作用域未核验；检查选择及所属会话状态。",
            ("not-sent", "backend-quarantined") => "后端隔离；先核实原操作的收口状态。",
            ("not-sent", "operation-pending") => "已有操作在途；请等待原回执。",
            _ => return None,
        };
        let at = event["at"].as_str()?;
        let clock = b"0000-00-00T00:00:00.000Z";
        if at.len() != clock.len() || !at.bytes().zip(clock.iter().copied()).all(|(b, pattern)|
            if pattern == b'0' { b.is_ascii_digit() } else { b == pattern }) { return None; }
        write!(text, "\n• {at}　{operation} · {outcome}：{category}").ok()?;
    }
    Some(text)
}

#[cfg(test)]
#[test]
fn slash_result_copy_distinguishes_output_from_recovery() {
    assert_eq!(outcome_notice(&CommandOutcome::Name("散步".into())).as_deref(), Some("会话名称：散步"));
    assert_eq!(outcome_notice(&CommandOutcome::Unknown).as_deref(), Some("请检查实际结果后再执行此命令。"));
    assert!(outcome_notice(&CommandOutcome::Hotkeys).is_none()); // Rendered in the reading dialog.
}

impl Workspace {
    pub(super) fn command_diagnostics(&self, selection: &Selection, report: Option<&str>) -> String {
        let sdk = if selection.target.session_path.is_none() { "新会话草稿，尚未落盘" }
            else if self.chat.slash_mode_backend().is_some() { "已有会话运行时快照" }
            else { "暂无已核验的运行时快照" };
        let mode = match self.chat.current_mode() {
            Some(ConversationMode::Build) => "构建",
            Some(ConversationMode::Plan) => "计划",
            None => "未确认",
        };
        let trust = match self.chat.trust_status() {
            TrustStatus::Trusted => "已信任",
            TrustStatus::Untrusted => "未信任",
            TrustStatus::Unavailable => "未确认",
        };
        let status = if self.drafts.send_unconfirmed(selection) { "发送结果未确认，请核对会话历史" }
            else if self.chat.busy() { "观察到会话运行中" }
            else if self.chat.can_resume() { "可从侧栏点选会话续聊" }
            else { "暂无运行中标记" };
        let policy = if self.chat.policy_ready() { "已核验" } else { "未确认" };
        let mut error = metadata(self.chat.error().unwrap_or("暂无错误记录"));
        if let Some(failure) = self.slash_modes.failure(selection) { error.push_str(&format!("\n模式请求：{failure}")); }
        format!(concat!(
            "GPUI 连接：就绪\n选择修订：{}\n会话：{}\n模式：{}\n项目信任：{}\n策略快照：{}\n会话状态：{}\n本地错误：{}\n\n",
            "{}\n\n可重新执行 /debug 刷新；此操作不会启动 SDK。",
        ), selection.revision, sdk, mode, trust, policy, status, error,
            report.unwrap_or("宿主诊断：不可用。请确认选择与连接就绪后重试。"))
    }
}
