//! Search the local settings catalogue without opening pages or starting reads.
use super::{section_title, settings_navigation};
use pion_raytrace_lab::{appearance::visible_targets, panel, panel_layout::{CATEGORIES, sections}};

const ITEMS: [&str; 16] = [
    "统计显示|显示用时|显示估算费用|新会话位置 · 自动排列到最上面或最下面 置顶 置底|会话预览程度|历史导航条间距|历史导航最大条数|外部工具 · 即梦 CLI jimeng-novel FFmpeg FFprobe FFplay Git Python 路径 检测版本|迁移旧配置 配置迁移 pion oneiron",
    "启动动画 · 百合 聚拢 驻留 消散 方向 速度 持续时间 预览|背景 · 黎明海面 预览|像素动态背景|SVG 背景路径|页面字体 · 界面字体 · 字体名称或文件路径|代码字体 · Maple Mono 字体名称或文件路径|Emoji 字体 · Noto Color Emoji 表情 字体名称或文件路径|输入框 · 自动增高 最大可见行数|输入框 · 状态栏运行提示 动态文字 像素动画|画面参数 F12",
    "编译包信息|项目许可证|OFL-1.1 字体许可|版本与本机路径|Oneiron 配置目录|Pi Agent 根目录|更新日志",
    "主会话模型|模型目录|显示模型|隐藏模型|推理支持",
    "预设 · 极简 标准 关闭技能|内置工具|扩展|技能 Skill|MCP 服务与工具|read 读取文件|bash 执行命令|PowerShell|edit 编辑文件|write 写入文件|grep 搜索文件|find 查找文件|ls 列出目录|codemode|tool_search|oneiron_task 任务|oneiron_ask_user 提问|oneiron_generate_image 生图|oneiron_subagents 子代理",
    "获取官方目录|已安装|扩展|技能|主题|提示词|包|手工来源 · npm Git 本地包|安装与移除",
    "后台自动采集|采集并刷新|全局本地账本 · 费用|UTC 年份 日期 月账期|月起始日|项目分布|模型分布|每日明细",
    "显示与隐藏提供商|全开|全关|仅显示已配置模型|登录与登出 · OAuth|API Key 密钥|自定义提供商 ID|Base URL|API 类型 · OpenAI Anthropic Google|模型 ID|上下文窗口|最大输出",
    "会话名称|自动压缩|自动重试|转向消息模式|追加消息模式|立即压缩|导出 HTML",
    "默认模型|思考等级|继承父级|并发|超时（分钟）|轮次|结果字符数",
    "项目信任 · 信任或拒绝项目资源|权限规则 · 读取文件 写入文件 执行命令 网络访问 外部工具|重置本项目规则",
    "提问设置 · 等待时间（分钟）|不自动超时",
    "系统通知 · 会话完成通知|权限提醒",
    "会话快照|会话 ID|会话文件|消息数量|当前模型|诊断摘要",
    "安装与启用创作模块 · 实体 图像 视频|最近项目与作品数量",
    "键盘绑定 · 录入组合键 · 恢复默认",
];

pub(super) type Hit = (usize, Option<&'static str>, &'static str);

pub(super) fn results(business: bool, query: &str) -> Vec<Hit> {
    let query = query.to_lowercase();
    let mut hits = Vec::new();
    for &(index, group) in settings_navigation(business) {
        let title = section_title(index);
        if query.is_empty() {
            hits.push((index, group, title));
            continue;
        }
        let mut add = |label: &'static str| {
            let key = format!("{title} {label}").to_lowercase();
            if query.split_whitespace().all(|word| key.contains(word)) {
                hits.push((index, None, label));
            }
        };
        ITEMS[index].split('|').for_each(&mut add);
        if index == 15 {
            drop(add);
            let (bindings, _) = pion_native_dev::shortcuts::snapshot();
            let terms = query.replace('+', "-");
            for &(group, rows) in pion_native_dev::shortcuts::GROUPS {
                for &(id, label) in rows {
                    let current = bindings.get(id).map_or(id, String::as_str);
                    let key = format!("{title} {group} {label} {id} {current}").to_lowercase();
                    if terms.split_whitespace().all(|word| key.contains(word)) {
                        hits.push((index, None, label));
                    }
                }
            }
        } else if index == 1 {
            crate::dot_background::ui::landscape_names().for_each(&mut add);
            for category in CATEGORIES {
                add(category.label());
                for section in sections(category) {
                    add(section.label);
                    for &control in section.controls { add(panel::label(control)); }
                }
            }
            for (_, _, name) in visible_targets() { add(name); }
        }
    }
    hits
}

#[test]
fn settings_search_respects_navigation_and_indexes_renderer_fields() {
    for index in 0..ITEMS.len() {
        assert!(results(true, section_title(index)).iter().any(|hit| hit.0 == index));
    }
    assert!(results(false, "自动压缩").is_empty());
    assert!(results(false, "创作").is_empty());
    assert_eq!(super::section_destination(results(true, "创作 视频")[0].0), Some(super::Destination::Creation));
    assert_eq!(results(true, "快捷键 Ctrl+Shift+F9")[0].0, 15);
    assert_eq!(results(true, "新会话 最下")[0].0, 0);
    assert_eq!(results(true, "子代理 并发")[0].0, 9);
    assert_eq!(results(true, "base url")[0].0, 7);
    assert_eq!(results(true, "守望者")[0].0, 1);
    assert_eq!(results(true, "状态栏 像素动画")[0].0, 1);
    assert_eq!(results(false, "字体")[0].0, 1);
    assert_eq!(results(false, "Maple Mono")[0].0, 1);
    assert_eq!(results(false, "Noto Color Emoji")[0].0, 1);
    assert!(results(true, "反光曝光").iter().any(|hit| hit.0 == 1));
}
