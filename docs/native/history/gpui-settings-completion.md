# GPUI 设置补齐

## 范围与当前状态

本轮按旧设置职责补齐原生页面，复用 Node Store／Bridge、专用 Auth、原命令和背景编辑器。分类点击即安排所属页面读取，Refresh 保留作手动重读入口。Root 已接齐 14 个分类、同类点击读取、主题与显示偏好的确认回包即时采用，以及原命令／背景入口；外观共页复用同一 Wallpaper Entity，诊断入口保留三页回落。以下矩阵记录当前源码覆盖；定向验证及诊断首帧分层列于文末，真实业务交互与观感继续单独验收。旧 P4 Refresh-only 和其他历史验证保持所属快照。

## 覆盖矩阵

| 页面 | 当前覆盖与事实源 |
| --- | --- |
| 通用 | `settings/preferences.rs`、`preferences/views.rs`：用时／估算费用显示、会话预览三档、历史导航间距 2–16 与最大条数 8–120；`preferences` 域复用 `NativeDisplaySettingsStore`。`showCost` 控制轮次费用显示，费用按已加载轮次聚合真实 SDK `usage.cost.total`，未知省略，部分已知标「已知部分」；导航参数只调布局密度，保全历史与 60 logical px 槽。`previewDensity` 使用既有 metadata，零额外读取。通知、使用总览、提问和子代理沿独立分类。 |
| 会话 | 已有运行时的名称、会话信息、自动压缩／自动重试、steering／follow-up 模式；`preferences.ts` 捕获 existing lease，仅读取及字段保存均守原 backend。改名、立即压缩、HTML 导出交回原 `/name`、`/compact`、`/export`；压缩先明确提示模型费用并确认。无运行时保可读信息，变更按实际资格开放。 |
| 外观 | Store 五主题真实选择：陶土深色、陶土浅色、深色、浅色、信号橙，采用确认返回的显示 metadata。原黎明／本机 SVG 编辑器继续复用，显式媒体沿既有启动参数；玻璃参数沿 F12 Screen，F12 偏好独立。旧 OS 材质的替代入口为现有 F12；当前目标仍限 Linux Wayland 开发，其他平台与旧材质效果独立验收。 |
| 模型 | `settings/models.rs`：独立模型视图、搜索、已有 runtime 的实际模型／思考操作及冷目录事实；provider／model 双游标同快照自动续完，界面本地分页，保完整目录与精确身份。 |
| 提供商 | 独立目录／可见性与专用 Auth 卡；自定义提供商支持 OpenAI Completions、OpenAI Responses、Anthropic Messages、Google Generative AI，多个模型 ID、上下文／输出限制及推理／图片／Auth Header 元数据。注册只向原服务传空 apiKey，表单仅收公开配置；密钥沿专用 Auth 提交。 |
| 子代理 | 独立默认模型、思考等级及数值限制视图，沿真实 SubagentSettingsStore，保搜索和未保存输入；runtime-only 候选继续并入完整目录。 |
| 工具与能力 | `settings/capabilities.rs`：工具／扩展／MCP／Skill／子代理独立开关和已有预设；desired、available 与实际应用事实沿原 Store／后端。 |
| 项目安全 | 项目资源 trust 读取、信任／拒绝／恢复继承；权限各类局部保存／重置及原确认流程。保持项目范围和实际来源，权限、信任与执行授权各守原服务。 |
| 提问／通知 | 精确整数 1–300 分钟或 null（无自动超时），保 dirty 输入；通知完成／权限提醒沿独立分类与原 Store，摘要可能显示在锁屏。 |
| 插件 | `settings/plugins.rs`：打开页自动读取本地 installed 与 cache-only 目录，搜索和全部／扩展／技能／主题／提示词／包／已安装／未安装八类筛选；目录联网获取须明确点击。安装、移除仍经 prepare → 一次性风险确认 → apply，保用户级 source 与实际操作槽。 |
| 关于 | `preferences` 域返回应用／SDK／Node 版本及所属配置路径；更新日志按源顺序有界分页自动续完，保完整版本记录及本地折展。 |
| 诊断 | 白名单连接／选择／会话与诊断分类摘要，读取已有运行时，零 SDK 启动。原始 stderr、任意错误文本与行后缀留宿主，沿原 `/debug` 分类边界。 |

## 自动读取与保存

- 构造保持惰性。真实打开、分类点击（含当前分类）及所属来源变化建立读取意图；Root 按实际显示选择读取，输入资格另核窗口活性、覆盖、IME 与权限。普通焦点／输入 gate 或逐帧 scope 更新保表单，省去重复读取及失败重试。
- 普通面板共用 `business_wire::PanelReadQueue`：保最后一次未派发计划，旧在途守实际槽至响应／明确未准入／所属 owner 真实关闭；新计划随后推进。模型及更新日志的成功续页沿同一计划，退休回包仅收口自身请求，拒绝旧选择和 A→B→A 覆盖。
- 保存采用原 Store 确认回包，直接更新所属字段／快照；必要的 runtime、插件安装状态或显示来源变化只安排相关局部重读。全目录与整工作区重读按实际依赖触发。
- 共用原 InputState、选择和 IME；同源刷新保 dirty 表单，确认只清仍匹配本次提交的编辑，marked text 自然收口后同步。真实换所属按各面板范围退休原凭证。
- 普通失败保旧内容和编辑，结束当次请求，允许再次明确操作，零自动重发。实际 pending、文件／子进程关闭未知继续归原 owner。设置中的 SDK 自动重试开关只控制已有运行时行为，设置 RPC 失败遵循本条。
- 面板复用 `settings/panel_style.rs` 的暖灰有限玻璃卡片、行、输入和反馈；沿原宿主时钟渐亮渐暗，键盘焦点、减少动效与强制色彩提示保持。未增浏览器、网页商店或 #86 已退役工作流入口。

## 验证边界

- 早期 95 项纯回归通过，仅覆盖所属源码快照。
- 新增真实 headless 验证：Preferences 保存后切页确认、最后读取计划与跨 epoch 拒旧通过；Workbench 在 680×480 挂载布局逐个读取 14 分类，输入 gate 更新省去重复读取，当前读取失败后同 operation 零自动重发。插件与使用总览的开启读取已收敛为单一路径，退出宿主与面板双触发。
- Node 启动故障已真实复现并修复：`agent-service.ts` 直接导入根 `package.json` 触发 `devSourceGuard`；应用版本改由 `scripts/native-dev-runtime.mjs` 从所属 root manifest 编译注入 `src/shared/app-metadata.ts`。开发／生产、Vitest／coverage 共用该来源，`src` 边界保持；manifest 已纳入构件缓存 hash。
- 实际 Node 开发／生产 graph 构建、metadata 的 3 项真实 Vite 回归、launcher 的 2 项定向回归、后端相关 12 项回归及完整类型检查通过。当前默认 Rust 开发二进制构建及相关定向回归通过。补齐宿主轮询／失焦路径的显示租约与输入 gate 分离、模型页实际 target 准入；会话设置命令沿实际 scope 与原命令 owner，省去草稿首读及聊天呈现前置。
- 诊断热预览已更新：PID 2512348／launcher 2512341，所属工作树、exe 和 SHA-256 已核，1714×1382 共享首帧已提交，临时偏好字节保持。仅对核验归属的上一诊断窗口发送正常关闭，原窗口与 launcher 实际退出。首帧及进程收据位于 `/tmp/pion-settings-final-preview-GG7aqw/`；挂载、相关回归及构建日志为 `/tmp/pion-settings-final-*.log`。本地诊断三页保持准确只读业务预览；真实设置交互、观感、焦点／IME 完整矩阵与整窗性能独立验收。用户原业务窗口、profile、SDK auth、提供商请求、联网及安装均未执行。

真实认证、提供商请求／费用（含 compact）、插件联网目录／安装、OS 通知和实际业务状态保存各自另验；沿用已有授权边界。G4–G7、平台／许可与发行门保持，旧 P4、P5 等收据仅覆盖原快照。
