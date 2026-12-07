# 普通工作区过程文案清理

用户截图指出搜索框上方仍有“正在读取项目与会话目录…”。本轮沿实际渲染路径统一清理普通工作区例行读取、保存、核验和等待回执提示，避免只改状态栏后其他页面继续出现。

## 变更范围

- **侧栏目录、收藏与待处理入口**：目录初载／分页／刷新返回无过程 notice；收藏读取／保存、待处理快照未确认及空态行退出。搜索框上方无例行进度节点，归档未知数量不再拼“待读取”。保原完整列表、旧快照、部分失读／失败提示、刷新按钮及实际读取／保存生命周期。待处理行的原 unavailable 数据继续控制点击／键盘，仅省显示后缀。
- **普通聊天与浮层**：空历史的 Unloaded／Loading 不生成载入提示或等待副句，保原顶栏 inset。发送等待阶段沿用正常发送／开始对话标签，禁用与 Stop 保持。引用进度在 producer 省去，取消仍可见；权限／提问卡在途省过程行。项目选择、附件／引用弹窗去掉“处理中”等 fallback，菜单 Followup 安装省核验进度。图片预览 pending 省文字和空玻璃面，保原图片槽高度及阅读几何，真实失败／不可用仍显示。
- **设置**：模型／提供商、认证、工具权限、通知、插件和使用总览省例行进度、技术性成功回执及首读前占位。按钮名固定，控件继续沿原真实 enabled／pending。模型 runtime unavailable 仅按实际快照显示。认证挑战、设备码、操作确认、真实完成／失败／取消结果保持；插件保风险确认和原操作查询，真实已安装状态及保留旧页的“上次读取”标识保持；费用、覆盖不足、未知值及旧账期不改写。
- **Git、会话整理、任务、验证与终端**：省例行读取／保存／等待行和初读前占位，保已显示图、只读预览和数据。父提交／引用的未加载范围说明及实际准入保持。真实合并／变基、任务／工具运行状态、历史快照标识、明确任务／运行数据不可用、验证输出、终端 VT／退出码／输出丢失及实际错误照常显示。

过程文案仅退出显示；原实际 pending、请求 owner、连接／会话／后端／代际、权限／信任／确认、IME、草稿和媒体归属继续生效。无新业务门、自动重试、请求或数据清理。匹配的发送未确认与已有正文下的历史重读失败保留明确详情和原恢复入口。原 Capabilities 模式失败后的显示与执行策略属于此前已确认的失败重试语义，本轮只省读取／保存提示。

## 源码归属

- `project_catalog.rs`、`sidebar/{project,pending_view}.rs`：目录／收藏／待处理显示。
- `chat_view.rs`、`composer_view.rs`、`backend_interactions.rs`、`history_image_strip.rs`：正文、发送标签、引用和卡片／图片。
- `backend_workspace.rs`、`backend_workspace/{catalog_navigation,session_menu}.rs`、`glass_window/project_picker.rs`、`media_dialog.rs`：原动作投影与浮层。
- `p4_models.rs`、`backend_auth.rs`、`p4_capabilities.rs`、`p4_notification_settings.rs`、`p5_plugins.rs`、`p4_usage.rs`：设置显示。
- `p4_git{,_review,_history_view,_checks}.rs`、`p4_sessions.rs`、`p4_tasks.rs`、`p4_verification.rs`、`terminal_pane.rs`：工作台显示。

## 验证与边界

收据目录：`/tmp/pion-quiet-workspace.SJnYAu/`。GPUI library／bin 共 296 + 559 项通过，原 9 项 ignored 保留；release GPUI／Node、离线 debug 构建通过，静态 diff 检查通过，最终状态见 `complete.json`／`delivery.json`。保原 `transcript_with_clearance`／`registered_session` dead-code 警告。

回归包含目录首载／刷新无 notice、刷新保旧目录、失败／部分不可用保提示、历史 Loading 留白与错误保留、引用取消与错误、真实认证完成、任务首次未读与明确不可用区分，以及图片 pending／失败／ready 保同一实测尺寸。`round1/` 保中间通过快照；`round2/` 保图片 pending 空玻璃退出后的旧断言失败，已改为核无空玻璃且布局尺寸稳定。

源码静态扫尾确认截图原句、收藏读取／保存、待处理快照例行提示、历史载入、菜单核验及引用／卡片在途提示均退出生产绘制。显式 `/debug`、工具真实状态、实际被拒操作、认证挑战和 Git 进行中状态继续保留，原始用户／工具／终端文字不作关键词过滤。

最终二进制：

```text
debug   $HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA-256 512659f07ee12e4f30793e84461594c5f2356c8f2e55a115950a571ca7acadda
release $HOME/.cache/pion/gpui-migration/rust/target/release/pion-native-dev
SHA-256 68494fd431df107f99d3a4cc9f2a80041c62e138210eb47e31de787dc137f62b
```

本轮未自动重启或操作业务窗口、未执行 GPU／截图／真实资料写入、认证或提供商请求，未修改外观偏好、依赖、TypeScript 业务和协议。当前窗口视觉／IME及实际性能反馈仍待用户重启后的独立确认；任务 #9 与 #10 保留。
