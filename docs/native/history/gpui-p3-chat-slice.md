# P3：聊天身份与合成会话首轮

> 本文保留阶段历史与当时证据。P3 已按冻结范围完成，最新 G3 三门签收及移交项见[最终记录](gpui-p3-g3-acceptance.md)。

## 当前状态

本文保留首轮进程内合成快照。后续真实 headless 只读继承管道已隔离验证，见[阶段记录](gpui-p3-readonly-pipe.md)；默认 GUI/本页样本仍未连接业务管道。

P3/G3 继续进行。本轮完成协议/投影基础与内存会话页，获准完成离线构建、定向回归和诊断探针；用户选择暂不开 GUI。本轮未启动窗口、SDK、认证、模型或真实 PTY，未连接真实 Agent 业务 sidecar。

P2/G2 的实机记录属于此前原型基线；新增 P3 UI、文本焦点/复制及输入事件投影仍待实际窗口验收。G3 的项目/历史/附件/异常恢复和执行安全闭环继续保留。

## 源码

- `native/gpui/src/agent_wire.rs`：复用 G1 的 4BE、1 MiB 上限及 hello/selected/accept/ready/request/response/event/shutdown/stopped 词汇。嵌套重复键、非法 UTF-8、深度/节点/接收预算、信封安全整数、未知字段/通道、乱序握手和事件序号均拒绝；SDK payload 中正常浮点数保留。只提供六种只读请求枚举，捕获连接代际、请求 ID 和调用者 ticket。退休保未知 pending；EOF/停止 ACK 没有被表示为真实 child/stdio 已关闭。此模块尚无 OS 管道/进程驱动。
- `chat_state.rs`：exact cwd/session path 加连接、选择、backend、分支代际；区分 SDK/live/明确 synthetic 身份，同文不同 ID 保独立。历史 ticket 捕获本地 live 修订，旧快照保新输出，空 final 权威，显式裁剪保完整正文，整份历史先验证再原子提交，读取失败保原显示。live→entry 只接受显式绑定入口，已有目标冲突拒绝；私有 render key 随绑定保留，独立于 SDK ID。阅读锚点/恢复 ticket 受手势和代际门约束，实际布局接线及持久化仍待完成。
- `chat_fixture.rs`：进程内合成后端，经真实帧编解码和 G1 信封状态机演练历史请求/响应。载荷显式标注 synthetic，固定 A/B 会话，全部显示 ID 使用 synthetic 命名；准备帧是本地样本，无 Node/SDK 连接。可逐片追加、生成空终态、暂存/交付旧历史和模拟读取失败。没有真实执行、收费、时钟或任务重放。
- `chat_lab.rs`：新增“会话”页，复用主题按钮、原 Composer、多行输入、TextView/SelectableText、Root 选择层与滚动条。每个合成会话持有独立编辑实体、正文实体和 ScrollHandle，切换保内存状态；隐藏退休阅读意图，当前页才消费本地预览事件。用户正文按纯文本投影，固定助手样本用 Markdown，外链/URI 图片加载封闭。
- `composer.rs`：成功本地预览发布单调编号的 typed `LocalPreview`，IME/空白/大小检查先行，事件不携会话授权；默认草稿页保持原语义，只有合成会话消费者接入。相同正文的两次明确提交有不同本地操作编号；草稿保持原样。
- `selection.rs`：终端与合成会话共用明确用户选择复制，保首尾空白；仅在对应焦点路径触发，不读取系统原剪贴板，OSC 事件保持丢弃。

启动样本增加 `PION_NATIVE_DEV_FIXTURE=chat`，局部外观选择保持。默认入口及诊断 sidecar 沿 P2，生产 Node、SDK roots、权限 Store 和业务派发均未改变。serde/serde_json 直接依赖沿现有 Cargo.lock 版本，离线缓存已具备。

## 合成页交互范围

源码提供以下操作，GUI 尚未运行：

1. A/B 会话分别输入；Enter/预览按钮仅把已验证的本地预览投影到该合成会话，保留草稿。
2. “下一片”推进固定文本；“空终态”用完整空正文结束该合成回复。已有未结束样本回复时拒绝新预览，真实 steer/FIFO 后续接线。
3. “暂存旧历史”→追加本地内容→“交付旧历史”，演练旧历史保护；A→B→A 后交付退休的旧选择回执。
4. “模拟读错”保旧正文；“回到底部”按实测滚动结束恢复合成跟随，用户手势退休旧意图。
5. 所有斜杠输入目前本地消费并提示待接入，不进入合成消息、真实 prompt 或队列；共享原生命令目录和资源命令分流属于后续安全闭环。

用户输入、分片与读取都属于合成显示动作；此页未提供真实模型、工具权限批准或认证入口。

## 已验证

- 用户批准“离线构建、回归与探针；暂不开 GUI”。执行在原临时缓存、断网 bwrap、只读项目/工具链与临时 HOME/target 下进行，Cargo 使用 `--offline --locked`。
- 最终构建无警告，25 项 Rust 定向回归通过，包含此前基线及新增帧/顺序/重复键、ticket、未知 pending、历史/live、空终态、裁剪、原子批次、绑定 render key、阅读恢复和合成回环。
- `dev-native.mjs --binary … --probe-only` 观察诊断握手、stopped、实际 child exit 和 stdout close；这是原诊断进程，G1 的实际业务继承管道尚未接入 Rust。
- 首次构建发现 SelectableText ID 参数及赋值求值顺序的所有权问题，已修正后复核。最终日志：`/tmp/pion-gpui-p2.wdZF0c/p3-verify-final.log`。
- 已做静态 whitespace 检查。没有本轮 GUI/IME/像素、TypeScript 全项目检查、真实 SDK/provider、远端/收费、安装或发行结果。

## 后续接线门

当前 G1 保留已签收的 headless 范围，P3 调用端还需以下增量：

1. **真实私有管道驱动**：显式路径和隔离 profile，握手后只读接入，真实 writer/reader/child/stdio 收口、输出背压和断连隔离；纯 wire 状态机提供的 ACK/EOF 只作协议事实。
2. **目标/事件收据**：现有 `agent.ts` 的 `session.state/entries` 参数为 null、`agent.send` 只有 message。生产投影须联查实际返回 backend/cwd/session/run、请求捕获目标与事件来源，补足 selection/branch/revision fence；调用者 ticket 单独使用时仅证明该连接的请求归属。
3. **发现与分页**：现有 `AgentBridge.listSessions` 复用 SessionDiscovery；`registerAgentIpc` 已有 `getHistoryIndex/getEntriesPage`。AgentService 目前只映射 session.list/entries，项目/worktree 目录、索引/分页等须经明确 schema/owner 接入，保持基础列表先返回、Token 后补和失败保源。
4. **执行安全与输入**：权限/提问 UI、deny/信任/计划/能力/工具交集、检查点、真实 pending、共享原生斜杠目录，以及 attachment/queue/steer/abort 身份先闭环。此前只运行合成后端；实际模型调用仍需单独授权。
5. **完整阅读/媒体**：entry+偏移持久化、双向分页/定位/末尾跟随、真实几何避让、受控媒体加载与渐显仍待实现；当前每会话 ScrollHandle 和纯状态 ticket 不代表这些产品门已通过。
