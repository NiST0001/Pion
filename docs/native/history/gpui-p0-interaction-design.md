# GPUI P0：终端与原生文本交互候选

状态：**只读方案调查，尚未实现或验证**。用户已选 `alacritty_terminal` 库，版本候选为 `0.26.0`；GPUI 版本候选为 `gpui-pre 0.3.10`、`gpui-component 0.8.1`；版本、包来源、已做的独立探针及 Wayland 依赖边界见[选型](gpui-p0-selections.md)和[探针证据](gpui-p0-probe-evidence.md)。本次只读当前仓库、探针隔离缓存中的公开发布源码及下列固定上游源码；未运行测试、构建、GUI、真实 PTY、认证或模型，也未读取用户数据。以下均为设计候选与验收门，G0/G2/G6 继续按整体计划判定。

## 1. 终端引擎：可复用的边界

`alacritty_terminal` 的[固定清单](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/Cargo.toml)声明 Apache-2.0，依赖 `vte 0.15.0` 的 `std`、`ansi`；发布包、checksum 和来源记录见[选型](gpui-p0-selections.md)。这只覆盖该 crate 声明：完整目标依赖、特性、系统库、许可证文本和分发告知仍需随实际 lockfile 审查。上游 Zed terminal/terminal_view 的 GPL 边界单独审查；这里使用 Alacritty 的公开库 API，暂不引入其前端代码或第二个 PTY。[联合探针](gpui-p0-terminal-probe-evidence.md)已有 Linux 非 GUI 编译和有限合成 VT 测试；产品 adapter、其他平台及完整许可仍待核对。

| 公开入口及固定证据 | 候选职责 | 仍需自行处理 |
| --- | --- | --- |
| [`Term::new`、`Config`、`Dimensions`、`Term::resize`、`mode`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/src/term/mod.rs)、[`Dimensions`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/src/grid/mod.rs) | 每个真实终端实例独立持有 Term，按字号/可见区域创建并调整 grid，配置滚动历史。 | 适配实际列行、设备缩放、resize 顺序和所有者；保持 Node `node-pty` 是唯一 PTY owner。 |
| [事件循环](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/src/event_loop.rs)持有 `vte::ansi::Processor`，以 `advance(&mut term, bytes)` 逐段处理 | 保持一个 parser 跨分片驱动同一个 Term；Term 实现 vte 的 Handler。 | 按有序流喂入；参考上游的 `sync_timeout` / `stop_sync` 和 wakeup 处理同步更新期限，避免只在新数据到来时刷新。该处为参考行为，集成代码及计时语义待验证。 |
| [`renderable_content`、`damage`、`reset_damage`、`grid`、`scroll_display`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/src/term/mod.rs) | 从视口迭代格、游标、选区、颜色和 display offset；可评估以 damage 减少重绘。 | GPUI 绘制、字体回退、行列几何、光标闪烁、主题、鼠标命中、无障碍及屏幕变更的独立实现。只有绘制真正提交后才按所属状态清理 damage；全量重绘可先作为正确性基线。 |
| [`Selection::new/update/to_range` 与 `SelectionType`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/src/selection.rs)、`Term::selection_to_string` | 通过终端坐标与 Side 更新引擎选区，调用引擎提取文本；区分简单/块/语义选择等。 | 视口坐标、滚动历史、换行/宽格与复制策略；系统剪贴板只在明确用户动作或另经明确批准的策略下访问。 |
| [`EventListener` 和 `Event`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/src/event.rs) | 接收 PtyWrite、颜色/窗口尺寸查询、标题、剪贴板及 wakeup 等事件。 | 根据实际事件类型与当前 owner/实例代际分类；提供终端响应所需的有序回写，限定来源及预算，避免误把控制序列请求当作用户复制或可信导航。恢复/重放时禁止重发历史副作用。 |

[`Cell`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/src/term/cell.rs)含字符、颜色、flags 和零宽字符；组合字符、宽字符及占位格须按引擎实际 flag 处理。按格定位并裁剪绘制，比较字体度量和终端宽度；禁止假设普通比例文本布局自然等于终端栅格。处理颜色、反色、粗体、下划线、透明背景、cursor 及缩放，链接仅经显式用户激活和受控 URL 检查。OSC 52/标题/查询/铃声等逐项评审，默认保守处理，禁止终端输出直接获得系统剪贴板或外链授权。

## 2. 当前字符串链路与迁移协议

现有 [`TerminalService`](../../../src/main/terminal-service.ts) 以 node-pty 默认数据监听取得 JS 字符串，32 ms 聚合，`MAX_OUTPUT = 256 * 1024` 按 UTF-16 code unit 截取 `pending` 和快照后缀；前者截断设置 update 的 `reset`，快照后缀裁剪本身无完整性标记。[`TerminalPanel`](../../../src/renderer/src/features/terminal/TerminalPanel.tsx)先订阅后打开，快照携 sequence/output，延迟更新按 id/sequence 过滤；open 前 pending 仅留 128 条，reset 后继续写后缀；输入按 16 Ki code unit 分段并异步调用。现有实现语义见[终端协议类型](../../../src/shared/terminal.ts)与[功能约束](../../feature-contracts.md)。这些事实只描述当前代码，后缀回放无法证明屏幕完整或原始字节可逆。

**过渡字符串候选**：以终端 id、连接 incarnation、单调序号持有同一 parser。保序拼接 UTF-16 code units，跨片缓存尾随 high surrogate，遇到匹配 low surrogate 后转换 UTF-8；不匹配/流结束时以明示的替换或错误策略收口并报告损失。JSON/传输/Rust 字符串是否能无损承载孤立代理项须先验证；若传输要求合法 Unicode，应在 Node 端先做跨片转换，且截断或缺段时标记损失，杜绝静默归一化。这个方法仅保持**已解码字符串**的可表示内容：先前解码后的无效字节及被替换内容无法恢复，ANSI 控制序列可能跨任何事件边界。输入方向同样按 Unicode 标量安全边界分片，保留转义/粘贴序列的顺序；等待实际写入结果按协议建槽，避免并发调用乱序及对送达未知内容自动重发。

**长期优先候选**：评审 `node-pty` 固定版本的平台实现及二进制模式后，以有界字节帧传原始 PTY 输出；每终端可靠递增序号、背压与独立终态，parser 直接消费字节。需单独核查 Windows ConPTY、Unix、Node API、字节输入、实际绑定和 ABI；本调查未证明该路径在各平台可用。新增协议须与现有服务协同升级，禁止将 string 重新编码宣称为原始字节。

- 同一 terminal id/owner/connection incarnation 建立初始化水位，先注册事件再 open；快照与事件的真实边界原子对齐，正确处理先到事件、重复、序号缺口、旧 id、A→B→A 及退出。128 项队列溢出须报告断档，禁止静默跳过。
- `reset` 既有语义表示前缀损失；可重建 parser 和 Term 后显示保留后缀作为**不完整投影**，但被截断的 CSI/OSC、模式、备用屏、初始光标和尺寸均无法推断；不得宣称恢复。序号缺口、发送溢出、无效编码、重连或快照后缀裁剪同样进入断档状态，禁用声称准确的复制/状态依赖操作或明确标示不完整，直至可靠恢复。
- 可靠恢复候选一：保留连续 parser/Term 实例，隐藏视图时继续消费，视图重挂只读取当前投影。候选二：权威端建立版本化**完整**终端状态收据及与增量原子水位；需包含主/备用屏、历史、尺寸、模式、颜色、游标和 parser 的未完成序列及同步状态，跨版本兼容另行验证。普通 Grid 序列化或纯文本后缀均缺少完整性证明；若无完整状态，显式断档并提供用户决定的重新打开流程，旧进程实际退出仍按原生命周期确认。
- 回放与快照恢复时使用禁止外部副作用的事件 sink，禁止再次发送终端响应、剪贴板或外链动作；从实时水位切换时防重及顺序须可证明。若缺口影响了必须回复的实时查询，保持未知并提示，禁止伪造已经回复。
- 背压须保留每字节及所属终态，合理拆分帧并限制内存；可合并**连续**数据的帧，禁止丢 VT 内容后继续声称完整。饱和时按真实传输与 PTY 平台能力决定暂停、隔离或断档；终端控制消息保留进度，暂停/取消/断连均不证明 shell 已退出。

## 3. 输入、尺寸与绘制顺序

1. 初始尺寸由实际可见终端栅格估算并与 Node open 一致；隐藏、零尺寸和异步布局时保留已知尺寸。尺寸变化对同一实例串行化：登记本地目标尺寸，协调 Term resize 与所属 PTY resize，确认顺序与收到输出间的边界；失败提示并保留已知状态，后续成功再对齐，避免虚报精确同步。`resize` 本身会改变回流、滚动和选区，相关行为须用固定 fixture 验证。P6 校验 Node 的 2–500 约束及平台端适配。
2. `TermMode` 只提供当前模式状态；前端仍须实现按键到序列：普通文本/IME 提交、Ctrl/Alt/功能键、应用光标/小键盘、修饰键、焦点与鼠标报告、bracketed paste 等分别按模式编码。按键处理、文本输入及 IME 提交去重，组合中优先输入法；接收不到焦点时禁止输入。粘贴加边界与输入分片必须顺序一致，优先用户显式操作并遵守大小预算。终端仍有系统用户权限，独立于 Agent 权限和项目沙箱。
3. 按实例维持稳定绘制与选区；隐藏仅停止不必要绘制，持续消费或按上节说明断档。切换 cwd 不改变已打开 PTY 的初始归属；关闭请求与 kill 不代表真实 exit/stdio 收口。颜色和字体变化触发必要重绘，禁止为主题重建 shell。
4. 解析事件的自动 `PtyWrite`、颜色与尺寸回复必须绑定有效实例、实时水位和请求；用户键入及自动回复共享顺序写入路径。关闭/断连后拒绝旧回写，已派发且结果未知的操作保持未知。

## 4. P2 输入法、跨块选区、变高列表

**IME 与编辑候选**：[`EntityInputHandler`、`ElementInputHandler`](https://docs.rs/crate/gpui-pre/0.3.10/source/src/input.rs) 提供 UTF-16 范围查询、marked text、替换提交、命中和几何；元素 paint 时用 `Window::handle_input` 注册。固定[输入示例](https://docs.rs/crate/gpui-pre/0.3.10/source/examples/input.rs)展示实现；[Wayland 客户端源码](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/src/linux/wayland/client.rs)含 IME 位置及 preedit 状态。`gpui-component` 的 [`Input` / `InputState` 及 Textarea 入口](https://docs.rs/crate/gpui-component/0.8.1/source/src/input/)值得优先对照复用；其 API 和样例本身尚无 Pion 中文输入法、撤销重做或多平台兼容证明。

输入模型维护 UTF-8 字节、UTF-16 code unit、grapheme 和布局坐标之间的显式边界映射；组合区与选区、撤销事务、草稿及焦点属于稳定会话实例。以真实候选窗口几何返回 `bounds_for_range`；缩放/滚动/换行后更新。组合期间 Enter 优先输入法，确认后的 Enter、Shift+Enter、@ 菜单与发送各走原契约；切换会话及迟到回调以实例代际隔离。含中文、emoji、代理对、组合符、ZWJ 的插入/删除、取消、候选确认及撤销均须实测。

**跨块选择候选**：独立文档投影为稳定消息身份 + 块身份 + 文本偏移 + affinity；映射 Markdown 正文、列表、表格、代码块的可见文本及块边界，定义有序复制分隔符，复制从模型读取而非依赖所有视图同时挂载。利用 GPUI [`StyledText` 和文本布局位置/索引 API](https://docs.rs/crate/gpui-pre/0.3.10/source/src/elements/text.rs)对可见块命中并绘制选区，注意该布局 API 的索引为 UTF-8 字节，输入法范围使用 UTF-16，二者均需显式换算。跨块拖动、反向及键盘扩选可在父级统一处理；虚拟化回收屏外视图时保端点和复制内容。按消息真实身份及内容修订接纳后缀，稳定前缀选区保持；替换、裁剪、分页及折叠造成端点失效时明确映射或失效，禁止按文本相同猜身份。双向文本、表格顺序、软换行/代码换行、链接文本、隐藏工具内容与无障碍语义均需定规格及验证；这些是自建模型的工作量，GPUI API 存在并不自动提供跨块选择。

**变高列表候选**：[`list` / `ListState`](https://docs.rs/crate/gpui-pre/0.3.10/source/src/elements/list.rs)提供不同高度项、`splice`、`remeasure_items`、`logical_scroll_top`、`scroll_to` 与 follow 状态；`uniform_list` 面向等高项。列表文档要求屏外高度变化通知状态；图片加载、工具展开、流式追加、字体/宽度改变均要显式失效或重测。应用层保存真实消息/entry 身份 + 项内阅读偏移，而非长期保存索引；前插时映射新索引并补偿，真实用户上滚立即退休旧跟随意图，只有真实末尾才恢复。针对多轮测量、预估高度、前插、异步图片、缩放、隐藏/再显示、失读和迟到回包测试锚点稳定；源码可用性不等于阅读体验已通过。

## 5. 验证与授权门

| 阶段 | 定向证据与门 |
| --- | --- |
| P0 接口和依赖 | 针对实际组合生成并审查目标 lockfile、许可证及链接；编译最小 adapter，确认事件监听器、同步超时、绘制/输入 API 与目标平台依赖，逐项记录差异。此文仅为静态调查。 |
| P2 合成内存 fixture | 扩展[既有终端 fixture](../../../tests/fixtures/gpui-p0-terminal.json)，登记精确字节/字符串及多种分片，包括拆 UTF-8、代理对、ESC/CSI/OSC、同步更新期限、reset/缺口/尺寸竞态、主备用屏、宽格和选择复制；以事先确定的独立期望比对 screen、mode、cursor、滚动、事件、回复次数。使用纯内存 sink，系统剪贴板与真实 PTY 保持关闭。 |
| P2 真实 Wayland | 单独获准 GUI 后在隔离 profile 验证中文 IME 组合/候选几何、撤销和发送优先级，跨块反向选择/复制、变高前插/阅读锚点及减少动效；记录合成器、输入法、字体、缩放和驱动。系统剪贴板操作须另获准，先用内存复制 sink 验证文本。 |
| P6 真实 PTY | 单独获准后在隔离路径验证 shell、node-pty 所选编码、写入/回写顺序、交互模式、resize、隐藏、重连/断档、退出与高输出背压；验证 Windows/macOS 各自平台，Electron ABI 与 Node ABI 分开记录。未知退出和丢失保持真实状态。 |
| 集成与性能 | 与[基线](gpui-p0-baseline.md)及[性能提案](gpui-p0-performance-targets.md)同样本比较完整进程树，保留原始数据；连接、状态、执行及收口分开记录。授权、运行、实际平台和发布结论分别签收。 |

本方案的关键待决为原始字节的跨平台可行性、终端断档后的可靠恢复、输入模式覆盖、富文本的统一选择模型及实际 Wayland IME/阅读体验；在这些证据齐备前保持相应门未通过。
