# UI 余链复核与接线

本报告只覆盖本次分配的 Rust UI 文件；已读原 103 分组 inventory 与 cleanup-status 的全部分组状态。未更改共享账本、AGENTS、backend_workspace、backend_chat、wire、main、glass_window、renderer 或系统偏好。进入任务前的工作树改动全部保留，以下仅记本次增量。

## 逐 ID

| ID | 本次结果及真实保留 |
|---|---|
| B07 | Composer 草稿、模型搜索和侧栏项目搜索的最近 preedit latch 退出导航判断；observer 记录当前 marked 状态。导航即时查询原 Input Entity 的 marked range。模型搜索 draining/exit_pending 保原输入收尾，已无导航额外消费一次 latch 的规则。队列只读 API 无 Window 时使用 observer 的当前 marked 缓存；实际写稿仍核原 Entity、稿修订与 live mark。见下方越界交接的归档弹窗。 |
| B08 | 会话列表、项目标题、待处理入口、设置分类、会话菜单及会话角灯取消整段侧栏 flight 禁点；按当帧 pose.opacity、实测裁剪、行身份、可见窗口、活性、拖动和焦点归属处理。Composer 入场时已呈现内容沿实际几何承接操作，省 progress==0 整程等候。Markdown 链接/代码复制取消 first_mouse 一票拒绝，保当前窗口可见/活性、原选区与真实拖动。ScalarTransition、宿主 clock、玻璃/Frost、暖灰、reduced-motion/forced-colors 路径保留。 |
| B09 | 菜单浏览仍从已显示行的真实 target 生成 Source；无 organizer 成功或目录重读前置。菜单写动作移除 Composer/chat_pointer 的通用阻断，直接发原 SessionMenuIntent，保精确 target、epoch、selection 和原服务；普通 Open 继续原选择路径。跨目标写入的实际服务接线归父级 backend_workspace/session_menu。 |
| B10 | BackendModels 保真实 setter 单槽、最后明确目标和原回包归属；候选继续可浏览，失败结束本次，旧请求照常结算。无新增 Start/Resume、SDK 请求或第二层串行框架。外层 read_admitted/write_admitted 仍由原 Workspace 供应，需同父级外层去无关 RPC 门的改动一起采用。 |
| B16 | 已核 PanelReadQueue 当前 settled 释放 flight 并保后继读取；设置页沿原 queue 和 scope 接线。未修改此委派范围外的 business_wire。 |
| A25 / C17 | 插件现有单次 prepare→mutation 路径保留；已无第二次安装/移除确认 UI。本次再去插件文字/source/ID 的额外长度拒绝和每页 PAGE 硬拒；真实 collection、snapshot、offset、total、operation、manager pending 保留。 |
| A33 / C08 | Login 原单次 prepare→begin 保留；Logout 直接派发原 Request::Logout，删除 Confirmation 状态、Confirm/Back 动作和二次确认 UI。普通 authState 读取期间仍可回复原 challenge、登录/登出、选择选项或显式打开原链接；实际 mutation/reply/opener 槽、秘密私有通道、operation/request ID 和迟到拒绝保留。设备码及回复的第二层显示长度政策退出；原设备码对应身份仍核。 |
| C01–C06 / C09 / C18 | 设置仍调用原模型/工具执行服务，deny、plan、ceiling、trust、只读模式及第四权限管道未削弱。policy.reset、信任/计划退出等关键权限动作保原服务与明确动作。无新增权限政策。 |
| C10 / B14 / A16–A17 | UI 的 epoch/ticket/route、真实稿版本、Input Entity、停车稿及选择/ACK 关联保留；未扩张成无关业务 busy 门。纯导航/菜单与写入恢复分层，服务层收口由对应父级工作流负责。 |
| C19 / C20 | 历史 `_pionToolSummary` 直接采用原 host 字符串，删除摘要文字白名单及计数/长度拒绝；host-owned `_pionToolOutput` 删除工具名、错误类型、附加字段数、2048 B/24 行及特殊字符重复筛选，保真实 root tool 和 version/text/omitted 格式。侧栏完成预览去720 B/字符整段拒绝，96字符短句仅作局部显示布局。两份 PendingNavigation 去 provider-auth/global/secret 标记的额外排除，仍须真实 cwd/sessionPath/request ID；全局无会话身份的认证自然不生成会话行。 |
| C20 / D12 | Markdown AST destination 原样进入已有激活链，省 MarkdownUrl::parse 的重复政策；history 的 resource_url/external_url 共用 URL 格式解析，省 UI 的4096/8192 B、authority、凭据和字符重复拒绝。真正打开/私有抓取仍交原 host 服务。现有 parser 文字/图片 alt/HTML literal/解析失败纯文字降级继续使用，未增加 Markdown、媒体或外链协议能力。 |
| D09 | 模型和设置接纳真实正 pageSize，无32硬上限；保原 snapshot、provider/model offset、row count、total、backend 与连续页关系，未重建游标框架。身份/显示名去人为长度小门。setModel/setThinking 已采用原后端实际结果；子代理设置也采用合法实际设置，删除严格等于提交值的附加回显要求。 |
| D10 | 子代理并发/分钟/轮次/结果数及 provider context/maxTokens 只保正整数和 JS safe integer 格式；Rust DTO 改 u64，省32位人工天花板。provider ID/模型数/ID长度/URL长度、URL query/fragment/凭据重复政策退出，保非空标识、原HTTP(S) URL格式与实际API选项。提问分钟数省300上限，保正安全整数/null，并采用实际返回值。历史导航参数省2–16/8–120拒绝，保安全整数字面格式；已有 metadata 预览省128字符与control拒绝。 |
| D01 / D03 / D04 / D08 | 此范围再去历史正文256 KiB、整页派生文字1 MiB、身份512 UTF-16及expected_limit<=200重复门；原G1物理帧、合法页范围、真正顺序/根来源及checked数学保留。Composer媒体之前移除的32项/8组/组合额度未重建；实际Vec/ID/稿回执和真实picker Future继续沿原owner。 |
| D14–D17 / E / F | 本次未改固定图形ABI、设备/数学、宿主frame clock、发行/许可、启动器或ComputerUse退出链。原103组中这些组的非UI实现归各自owner；本报告无替其签收的主张。 |

## 必须由父级承接的范围外接缝

1. `native/gpui/src/sidebar/project/dialogs.rs` 位于所给 `sidebar/*.rs` glob 之外，保原文件。仍有 `archive.saw_preedit |= marked`、`archive_composing` 消费 latch，以及 `project_dialog_available` 的整段 `motion.is_animating` 门。B07/B08 全链完成前须由其 owner 改成原输入 live mark、实际可见几何。此文件未留下本子任务 diff。
2. `backend_workspace/session_menu.rs` 及模型浏览/read-write admission 的外层原服务由父级处理。本次 UI intent 已携真实行 target 直达，未跨文件猜测或重建服务。
3. `backend_interactions/auth_input.rs` 属范围外，仍导入 `valid_reply_length`；本次 `settings/auth.rs` 仅保兼容符号并恒为 true，实际输入不再受16k小门。父级可一起删除旧调用与兼容符号，保 wire 自身编码/尺寸规则。
4. `chat_view.rs::MarkdownUrl::parse` 属范围外，Markdown blocks 已省该调用，仍保原类型/动作。其他调用方的链接策略由父级统一；实际 host policy 未在本任务绕开。
5. `history_projection` 对公开推理摘要继续调用范围外 `chat_state.rs::ThinkingSummary::from_message`；该函数仍有 receipt 字段数、source 白名单及其自身文字规则。此次已去 host 工具摘要的附加筛选，未跨界修改推理摘要类型。C20 总账需由该类型 owner 再核这一支。

## 验证

仅离线 Cargo 1.98.1 定向纯测试，复用 `native/gpui/dev-runtime.local.json` 中的 cargo-home/target；未全 build、开GUI、做OS输入、访问SDK/network/profile。

当前通过：
- 模型设置9、权限/分钟格式7：`/tmp/pion-defense-cleanup/final-ui-current-lib.log`。
- 历史投影22：`final-ui-history-fixed.log`；该日志替代旧limit=201断言的首轮失败。
- Auth transport12、偏好纯数据5：`final-ui-pure-3.log`。
- BackendAuth13、BackendModels45：`final-ui-current-bin.log`。
- Markdown parser/layout纯测试6：`final-ui-markdown-fixed.log`；该日志替代旧凭据链接过滤期待的首轮失败。
- 插件4、侧栏pending1、未读3：`final-ui-additional.log`。
- 独立PendingNavigation2：`final-ui-pure-2.log`。
- `p5_plugins::tests --lib` 曾匹配0项，只记命令结果；后以bin命中4项。
- 初次未注入项目缓存的offline命令缺alacritty_terminal；改用原已配置缓存后执行，无联网恢复。
- 范围内 `git diff --check` 通过；编译仅余当前其他接线移除后未使用方法警告。

源码/测试编译覆盖 UI；真实窗口首击、动效命中、IME、观感及平台行为仍待父级独立验收。本次新增未执行任何GUI回归。
