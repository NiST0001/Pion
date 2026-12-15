use super::{Value, field};
use crate::chat_view::tool_group_view::operation;

/// Keep the original detail, especially shell whitespace and any warning after it.
/// The host also sends a one-line summary for notifications.
pub(super) fn copy(request: &Value) -> (String, String) {
    let tool = field(request, "toolName");
    let detail = field(request, "detail");
    let summary = field(request, "summary");
    let subagent = request["subagent"] == true;
    let summary = if subagent { summary.strip_prefix("子代理 · ").unwrap_or(summary) } else { summary };
    let image = tool == "oneiron_generate_image" && detail.starts_with("目标路径：");
    let action = if image && summary.starts_with("编辑图片 · ") { "编辑图片".to_owned() } else { operation(tool) };
    let mut title = if subagent { "子代理 · ".to_owned() } else { String::new() };
    if tool.is_empty() {
        title.push_str("权限请求");
    } else if action == tool {
        title.push_str(&format!("运行 {tool}"));
    } else {
        title.push_str(&format!("{action} · {tool}"));
    }

    let command = detail.split_once("\n提示：").map_or(detail, |(command, _)| command);
    let repeated = summary.is_empty() || summary == action || summary.strip_prefix("运行工具 ") == Some(tool)
        || ["访问 ", "修改 "].iter().any(|prefix| summary.strip_prefix(prefix) == Some(detail))
        || summary.split_whitespace().eq(command.split_whitespace())
        || image && summary.starts_with(&format!("{action} · "));
    let body = if repeated { detail.to_owned() }
        else if detail.is_empty() { summary.to_owned() }
        else { format!("{summary}\n{detail}") };
    (title, body)
}

pub(super) fn risks(request: &Value) -> String {
    request["risks"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .map(|risk| match risk {
            "outside-workspace" => "工作区外的路径",
            "sensitive-path" => "敏感路径",
            "destructive-command" => "高风险命令",
            other => other,
        }).collect::<Vec<_>>().join(" · ")
}

#[test]
fn permission_copy_keeps_the_operation_once_and_preserves_distinct_warnings() {
    use serde_json::json;
    let command = "echo  'a  b'\npwd\n提示：请核对范围";
    let shell = json!({"toolName":"bash", "summary":"echo 'a b' pwd", "detail":command});
    assert_eq!(copy(&shell), ("执行终端命令 · bash".into(), command.into()));
    let file = json!({"toolName":"write", "subagent":true, "summary":"子代理 · 修改 /etc/a",
        "detail":"/etc/a", "risks":["outside-workspace","sensitive-path"]});
    assert_eq!(copy(&file), ("子代理 · 写入文件 · write".into(), "/etc/a".into()));
    assert_eq!(risks(&file), "工作区外的路径 · 敏感路径");
    let script = json!({"toolName":"codemode","summary":"运行工具 codemode","detail":"可能产生额外费用"});
    assert_eq!(copy(&script), ("执行脚本 · codemode".into(), "可能产生额外费用".into()));
    let image = json!({"toolName":"oneiron_generate_image","summary":"编辑图片 · 模型 → /a.png",
        "detail":"目标路径：/a.png\n上传原图\n消耗额度"});
    assert_eq!(copy(&image), ("编辑图片 · oneiron_generate_image".into(), "目标路径：/a.png\n上传原图\n消耗额度".into()));
    assert_eq!(copy(&json!({"toolName":"custom","summary":"同步远端","detail":"目标：a"})).1, "同步远端\n目标：a");
}
