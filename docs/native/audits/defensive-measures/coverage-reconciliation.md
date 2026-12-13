# 防御清理：分配、证据与当前源码对账

**结论：** [原 A–F 103 个清理组](cleanup-status.md)均有逐项处置记录。[跨层接续](cross-layer-cleanup.md)列后续实现、保留项及验证范围。另一路[静态普查](REVIEW-CONTRACT.md)有 47 份输入、16 份实审报告。旧报告标记已读的 140 个文件中，30 个在此快照仍逐字节相同。其余证据分为历史记录、可定位片段、行为复核和缺口，分开使用。

[逐文件索引](coverage-index.tsv)覆盖旧生产清单及当前新增路径，含全部旧机制位置和范围外引用。当前源码逐段语义覆盖为 **partial**；下表中的「无报告」仅指缺对应格式的旧普查报告。专项修复、定向回归、旧报告、当前全文件复审各有不同证据范围。

## 快照与复算

- [manifest](manifest.json) 记录 HEAD `42742fa5de34f9124d4b4e5bb5e47ab04b3b3fb6`、main `2c4e063db548c7868587cecee28667823642adcc`。基准取各文件的 SHA-256，包含当时未提交内容。当前取 `39fe397892a4ed953015db25014d6c42e18c8ced` 上的工作树，含并行修改，按文件归属核对。
- 以 `git ls-files -z --cached --others --exclude-standard -- src native scripts dev.sh vitest.config.ts vitest.coverage.config.ts` 的在盘普通文件为输入，保留扩展名 `ts rs mjs mts cjs sh wgsl`。沿旧清单排除 79 个测试、夹具及测试工具，新增排除见下。混合文件按整文件算 hash 和行数，实际行为另查 test gate。顶层 tests、依赖缓存、配置、文档与作者期绘图脚本 `native/gpui/src/dot_background/draw_dawn.py` 在此口径外。
- 旧清单 854 个文件；新增 21、删除 31，当前 844。生产候选 755（native 476、src 258、scripts 20、dev.sh 1），14,060,810 B、305,086 行（原字节 splitlines）。按相对路径升序，逐项拼接小写 SHA-256、两个空格、路径、LF，对结果取 SHA-256：
  - 生产候选：`66aaf20b6adcf4c5ca1f870dbceffea9ed485e988ab96bab292b6e0be92abfd3`
  - 全部 844：`fd161109054ddabf3ef42f8b157d16166084d7a98a2d04f1fd0873e7432dd92d`
- TSV 786 行数据 = 775 旧路径 + 11 新路径。列依次为路径、旧分配、旧报告状态、当前文件状态、当前行数及 SHA-256、首个匹配旧字节的采样提交、旧候选数、旧位置映射、范围外引用。`-` 表缺项。旧报告列 `report` 只表示有对应 coverage；`missing` 表无报告，`new` 表旧清单外。当前待逐段复审的保守范围按每个在盘文件 1 至 current_lines 管理，零散核对未折算覆盖率。
- 位置格式 `机制ID:旧首行-末行>结果`，前缀 `+` 为附加位置。结果 `=` 整文件相同、数字为唯一匹配的新起行、`~` 改写或移出原路径、`?` 未取得旧原文、`x` 路径已删、`*` 多解、`_` 空白。最后一列 `旧候选行:机制ID:角色>结果` 以候选单行定位，角色见下表。历史理由、调用点和证据仍以对应 JSON 为准。

## 分配与实审

输入 SHA 与清单一致，775 个生产路径均有分配，Bridge 分六段，合计 780 段。逐项比对文件、起止行、候选行键、归类 ID 与分支起始段。9,924 个词法候选全部分配；224 个文件原本就没有词法命中。实审 145 段、3,101 个候选（2,985 个关联机制、116 个 ordinary），其余 635 个路径、6,823 个候选缺 S17–S32、S34–S48 的成对报告。清单内 219 个文件有启发式内联测试区间，仍须看编译门。

| 旧分配 | 同 SHA | 改动 | 删除 | 路径总数 | 同 SHA／改动／删除对应旧候选 |
|---|---:|---:|---:|---:|---|
| 有实审报告 | 30 | 89 | 21 | 140 | 52 / 2410 / 639 |
| 无报告 | 332 | 293 | 10 | 635 | 2197 / 4511 / 115 |
| 合计 | 362 | 382 | 31 | 775 | 2249 / 6921 / 754 |

两处范围缺口：

1. Bridge 共 8418 行。S01–06 每段 1400 行，S06-053 仅覆盖 8396–8400，**8401–8418 未分配**。其余文件的分配段首尾连续。旧文件 SHA-256 `b69d13558cfbb27c3e087f8966871ebcb518acb3836b5058ca705755e0059285` 与当时 HEAD 不同。当前 [refreshSidebarSessions](../../../../src/main/agent/agent-bridge.ts#L7755) 只采纳同 cwd 列表，扫描失败保旧行；7769 行 refresh 并行读信息与列表，原生 scoped 模式省树读取，发布前核选择、修订、活动实例与路径。这是当前对应行为，旧缺段仍缺原文。
2. [S14-U001](round-2/S14-review.md) 只有阻塞记录，清单无该组，未找到输入。旧 Electron 的 `src/main/ipc`、`src/preload` 于 `84f25724` 退出；S26 的 `src/shared/ipc.ts` 仍为 Bridge、Git、终端、验证及 Node 管道提供事件名。抽查 nodebuild68 两套 main 目录的 mjs，未命中 ipcMain、ipcRenderer、contextBridge 访问和 Electron 直接导入。旧 IPC 历史与 S14 分配范围分开记账。

### 各组输入与旧报告

链接分别指向输入和旧报告；— 表无报告。最后一列按组内文件计，跨组合计须去重 Bridge。

| 组 | 范围 | 段 | 候选 | 机制 / 未核问题 | 同 / 改 / 删 |
|---|---|---:|---:|---:|---:|
| [S01](S01-input.json) | Bridge分段1 | 1 | 118 | [42 / 6](round-2/S01-review.md) | 0/1/0 |
| [S02](S02-input.json) | Bridge分段2 | 1 | 107 | [52 / 5](round-2/S02-review.md) | 0/1/0 |
| [S03](S03-input.json) | Bridge分段3 | 1 | 112 | [51 / 3](round-2/S03-review.md) | 0/1/0 |
| [S04](S04-input.json) | Bridge分段4 | 1 | 152 | [35 / 5](round-2/S04-review.md) | 0/1/0 |
| [S05](S05-input.json) | Bridge分段5 | 1 | 217 | [42 / 6](round-2/S05-review.md) | 0/1/0 |
| [S06](S06-input.json) | Bridge分段6 | 1 | 163 | [53 / 5](S06-review.md) | 0/1/0 |
| [S07](S07-input.json) | Bridge拆分与会话辅助 | 22 | 257 | [89 / 8](round-2/S07-review.md) | 4/17/1 |
| [S08](S08-input.json) | SDK能力权限MCP认证runtime | 12 | 84 | [56 / 8](round-2/S08-review.md) | 3/9/0 |
| [S09](S09-input.json) | 工具子代理任务与事件投影 | 16 | 151 | [68 / 2](round-2/S09-review.md) | 4/12/0 |
| [S10](S10-input.json) | 共享Store账本与设置 | 14 | 209 | [83 / 5](round-2/S10-review.md) | 1/13/0 |
| [S11](S11-input.json) | Git验证命令与进程收尾 | 12 | 210 | [84 / 5](round-2/S11-review.md) | 2/9/1 |
| [S12](S12-input.json) | 提供商插件终端共享服务 | 8 | 107 | [50 / 3](round-2/S12-review.md) | 2/6/0 |
| [S13](S13-input.json) | ComputerUse共享与原生helper | 19 | 630 | [100 / 5](round-2/S13-review.md) | 0/0/19 |
| [S15](S15-input.json) | Node主端口与policy私有通道 | 20 | 392 | [56 / 4](round-2/S15-review.md) | 12/8/0 |
| [S16](S16-input.json) | Node历史显示和索引 | 12 | 103 | [50 / 4](round-2/S16-review.md) | 2/10/0 |
| [S17](S17-input.json) | Node会话草稿阅读队列目录 | 9 | 168 | — | 0/9/0 |
| [S18](S18-input.json) | Node模型认证能力插件 | 8 | 193 | — | 2/6/0 |
| [S19](S19-input.json) | Node会话整理命令和业务调度 | 12 | 256 | — | 0/12/0 |
| [S20](S20-input.json) | Node Git工作树任务验证 | 7 | 327 | — | 2/5/0 |
| [S21](S21-input.json) | Node附件系统与helper | 18 | 396 | — | 2/16/0 |
| [S22](S22-input.json) | 生图传输和发布 | 7 | 223 | — | 4/3/0 |
| [S23](S23-input.json) | 显式迁移安装维护 | 12 | 187 | — | 4/7/1 |
| [S24](S24-input.json) | 启动构建缓存许可工具 | 14 | 211 | — | 10/4/0 |
| [S25](S25-input.json) | 共享业务协议验证 | 39 | 220 | — | 4/35/0 |
| [S26](S26-input.json) | 共享类型数据与产品限额 | 37 | 181 | — | 16/18/3 |
| [S27](S27-input.json) | Rust传输协议Owner与认证 | 5 | 148 | — | 0/5/0 |
| [S28](S28-input.json) | Rust聊天运行与队列 | 12 | 213 | — | 2/10/0 |
| [S29](S29-input.json) | Rust模型交互与状态 | 13 | 106 | — | 6/7/0 |
| [S30](S30-input.json) | Rust草稿阅读与收藏 | 7 | 194 | — | 0/7/0 |
| [S31](S31-input.json) | Rust工作区准入导航命令 | 13 | 117 | — | 1/12/0 |
| [S32](S32-input.json) | Rust工作区历史媒体与采用 | 11 | 75 | — | 1/10/0 |
| [S33](S33-input.json) | Rust聊天布局阅读手势 | 4 | 89 | [36 / 3](S33-review.md) | 0/4/0 |
| [S34](S34-input.json) | Rust编辑器输入焦点与发送 | 4 | 91 | — | 2/2/0 |
| [S35](S35-input.json) | Rust项目树目录菜单整理 | 10 | 49 | — | 4/6/0 |
| [S36](S36-input.json) | Rust侧栏顶栏和状态导航 | 18 | 88 | — | 10/8/0 |
| [S37](S37-input.json) | Rust设置面板 | 14 | 95 | — | 1/13/0 |
| [S38](S38-input.json) | Rust工作台 | 8 | 121 | — | 0/8/0 |
| [S39](S39-input.json) | Rust窗口帧生命周期 | 13 | 50 | — | 4/9/0 |
| [S40](S40-input.json) | RustDock与导航Markdown | 12 | 148 | — | 5/7/0 |
| [S41](S41-input.json) | Rust历史索引投影与轨道 | 9 | 270 | — | 1/8/0 |
| [S42](S42-input.json) | Rust系统媒体终端及其余入口 | 53 | 641 | — | 20/33/0 |
| [S43](S43-input.json) | Raytrace渲染资源帧 | 8 | 203 | — | 2/6/0 |
| [S44](S44-input.json) | Raytrace窗口参数媒体场景 | 24 | 182 | — | 6/13/5 |
| [S45](S45-input.json) | UI数学shader与约束 | 40 | 54 | — | 29/10/1 |
| [S46](S46-input.json) | GPUI WGPU上游及Pion补丁 | 19 | 131 | — | 17/2/0 |
| [S47](S47-input.json) | GPUI Linux上游及Pion补丁 | 28 | 132 | — | 26/2/0 |
| [S48](S48-input.json) | Naga上游及Pion补丁 | 151 | 1353 | — | 151/0/0 |

## 机制、位置与来源

- 947 条机制，按旧分类：extra-policy 206、repeated-admission 108、identity 192、resource 174、product-rule 150、format 70、protocol 46、upstream 1。活动：normal 766、experimental 115、explicit-tool 60、unknown 4、dormant 2。
- 旧来源：pion-main 479、native-added 215、mixed 171、unresolved 75、working-tree 6、sdk 1。16 份报告共 77 个未核问题，另有 S14 阻塞 1 项。来源待证的 75 条中，42 条缺精确原文、19 条主片段仍可定位、14 条已改写或移位。内容相同、作者名、main 缺路径均不足以归因具体模型、会话或首次引入提交。
- 组内 family 去重后合计 665，全局字面标签 645，按标签和分类组合 723。例：display-budget 20 条同时涉及即时报文、状态缓存与列表；runtime-identity 7 条分属不同 owner。反过来，能力初始化与加载执行虽有不同标签，却共用同一能力上限。去重须比较触发条件、执行主体、作用对象、失败后果和解除时机。独立政策总数仍待语义合并。
- 947 条主记录落在 946 个不同的文件／首末行三元组，S15-016 与 S15-017 共用 `agent-pipe.ts:293–355`。合入 implementationLocations、implementationSites、S12 secondaryRanges 和 S16 additionalImplementationSites 后，得到 1487 个机制与区间关联、1477 个独立区间，均在旧文件范围内。若逐项显式位置优先，缺项才用主位置及汇总补充，则为 1338 个关联、1328 个区间。自然语言备注未机械拆分为新位置。
- 285 条候选虽有合法 ID，却在该机制所有显式区间之外，涉及 103 条机制，与 A–F 的 103 个分组独立。41 条跨文件，另有 10／23／211 条分别相距 1–3／4–20／20 行以上。82 条落入其他机制区间，203 条在全部区间外。对候选文本按去首尾空白、同路径整行查找：唯一 123、多处 93、无匹配 61、路径消失 8。S15-006 的 owner 检查、S16-022 的 check() 包含调用者；S11-077 的旧 stepTimeout 调用已退出。按原候选文本和所属机制拆开看，41 个文件的引用逐条列在 TSV 末列。

### 范围外候选的作用

按旧候选行的主要作用标记；例如回调内转交 owner 复核算调用，直接拒绝或改变状态算判定。数字列反映同路径整行文本匹配。多解或已改写的行保留原角色，不猜新位置。

| 角色 | 唯一 | 多解 | 已改写或移位 | 路径删除 | 合计 |
|---|---:|---:|---:|---:|---:|
| C 调用、回调或接线 | 45 | 76 | 19 | 0 | 140 |
| G 条件、状态变化或错误分支 | 62 | 15 | 26 | 0 | 103 |
| D 声明、默认值或导入 | 14 | 0 | 15 | 0 | 29 |
| X 已删 ComputerUse 路径 | 0 | 0 | 0 | 8 | 8 |
| U 与所标机制的关系待证 | 2 | 2 | 1 | 0 | 5 |

- S03-031 的十行涉及 run、选择和派发归属，含一处转入忙碌的报错。实际 State 读取看 `promoteLocalFollowUp` 和 `applyDesiredMode`：首次分流 steer／prompt，已在目标模式时省去后续读取；切换模式时核命令来源、模式写入前后会话与空闲事实。十个标注对应的 RPC 数须沿这些分支计算。
- S15-006 和 S16-022 的短调用跨越多次异步让行，分别指向连接和历史读取所有者。S15-022 还接项目权限、验证和终端占用。S11-069 的常量限制调用者等待，底层 `stopWithProcessExitBarrier` 仍等原进程与全部管道。声明和调用次数均只作定位。
- 五个 U：旧 Bridge:2200 的通用「会话已关闭」、agent-pipe:287 的退役分支、history-reader:891 的原样抛错及 chat_view.rs:1478 的空返回缺唯一归因；agent-service:238 是通用外链不可用，和所标 S15-026 剪贴板 ACK 的关系未证。保留原分配供回查。

### 原文追溯与映射

同路径读取 Git blob，用 SHA-256 对照清单；`42742fa5 / 4a535ebc / 6851d0f7 / 6d2f28a1 / 39fe3978` 分别匹配 674 / 474 / 471 / 473 / 441 个文件，去重后 719。余下 56 个路径另查 `git log -m --raw --no-abbrev --no-renames --all` 的同路径前后版本，362 个不同 blob 无新增匹配。未覆盖历史改名、未提交或不可达对象。

其中七个有报告的文件占 373 条主记录：`src/main/agent/{agent-bridge,live-session-state}.ts`、`src/host/{agent-pipe,agent-service}.ts`、`src/host/native/conversation/{display-payload,history-reader}.ts`、`native/gpui/src/chat_view.rs`。余 49 个路径见索引中无旧 blob 且有旧输入的记录。

对可回取的已变文件，以旧首末行含边界整行字节搜索当前同路径文件，旧文和新文均唯一才标新行。主行段仅作定位线索。

| 计数对象 | 同文件 | 唯一片段 | 改写／移位 | 缺旧字节 | 删除 | 多解 | 空白 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 947 主记录 | 32 | 157 | 283 | 373 | 102 | 0 | 0 |
| 其中 314 条 extra / repeated | 3 | 39 | 122 | 116 | 34 | 0 | 0 |
| 1477 独立区间 | 47 | 452 | 412 | 422 | 105 | 36 | 3 |
| 1328 显式优先区间 | 38 | 400 | 324 | 422 | 105 | 36 | 3 |

## 重点行为复核

原 314 条中，插件预检清理前有 44 处主片段可定位。S12-015 去掉插件 Node 重复文件预检、S10-038 去掉运行账本回执淘汰后，余 **42 处**（24 个文件）。下列说明按实际调用与相邻逻辑核对。链接是当前片段起点，等号指旧行仍在原位。保留的规则包括真实授权、来源、格式、存储事务及明确产品行为。

| 旧机制 | 旧行 → 当前起行 | 触发、影响与解除条件 |
|---|---|---|
| S07-021 | [session-source.ts:77–95 → 86](../../../../src/main/agent/agent-bridge/session-source.ts#L86) | 选择与历史打开在异步操作前后核目标删除和选择状态；选择调用者带 guard 保原错误，未传 guard 的兼容路径仍泛化为「会话不存在」。核对 Bridge `selectListedSession`、`assertSessionLoadAllowed`。 |
| S07-065 | [session-token-total.ts:76–90 → 75](../../../../src/main/agent/session-token-total.ts#L75) | 旧行段定义错误和持有表。仅显式 `closeUnknown` 保原文件系统、路径、FD 与 close Promise（见 160、342、421）；普通失读可重试。列表已另走共享 Discovery。 |
| S08-007 | [capability-policy.ts:34–48 → 34](../../../../src/main/agent/capability-policy.ts#L34) | `runtime-host` 在配置了资源时给 SDK resolver 一份省略资源键的设置副本，避免发现阶段自行安装；真实模型设置沿原 receiver。 |
| S08-009 | [capability-policy.ts:147–150 → 137](../../../../src/main/agent/capability-policy.ts#L137) | 预设关闭工具时核核心同名工具的 builtin 来源；插件同名不获隐式授权。 |
| S08-011 | [capability-policy.ts:151–162 → 141](../../../../src/main/agent/capability-policy.ts#L141) | 注册、当前 active 子集、提示词和调用分别面对不同的 SDK 时点。`before_agent_start` 再取 Plan 交集，`tool_call` 核实际来源和上限。 |
| S08-013 | [capability-policy.ts:265–270 → 255](../../../../src/main/agent/capability-policy.ts#L255) | `/skill:` 未命中已启用 Skill 时提示并消费输入，避免把命令送成模型正文。 |
| S08-016 | [capability-policy.ts:280–318 → 270](../../../../src/main/agent/capability-policy.ts#L270) | 初始化确定 SDK 默认工具及显式子集；注册与 MCP 曝光共用同一执行上限，设置只在范围内生效。 |
| S08-033 | [native-extensions.ts:184–246 → 175](../../../../src/main/agent/native-extensions.ts#L175) | loadout 约束真实 SDK 工具选择与后续变更，保留空集合、Plan 和父子权限。与 S08-016 共享上限，执行点分列。 |
| S08-036 | [native-extensions.ts:297–317 → 282](../../../../src/main/agent/native-extensions.ts#L282) | 同一 factory 多次绑定共用一次 start/close Promise，结束后旧实例退休。新 factory 等前一实例真实 shutdown，`allSettled` 观察已返回错误；缺 shutdown 与普通拒绝分开。 |
| S08-039 | [permission-runtime.ts:38–49 → =](../../../../src/main/agent/permission-runtime.ts#L38) | 真实执行前取得权限租约、复核取消与输入身份，`finally` 归还同一 lease；逐执行保留。 |
| S08-040 | [permission-runtime.ts:86–180 → =](../../../../src/main/agent/permission-runtime.ts#L86) | `runtime-host` 安装到 SDK 实际工具数组、setter 和上下文 hook。布局检查保证包装到达真实 execute，保原方法接收者。 |
| S08-045 | [provider-auth-ui.ts:33–56 → 32](../../../../src/main/agent/provider-auth-ui.ts#L32) | 设备码凭证仅限同一等待中的 Auth operation；取消、换对象或退休后失效。旧 `getLegacyDisplayState` 与原生状态分开。 |
| S08-049 | [runtime-host.ts:32–55 → 32](../../../../src/main/agent/runtime-host.ts#L32) | 受管 runtime 解析 RPC 参数；显式 worker 子集要求禁扩展和技能。保 worker 的真实执行范围。 |
| S09-001 | [ask-user.ts:10–10 → 10](../../../../src/main/agent/ask-user.ts#L10) | 受管提问沿 `runtime-host` 注入的私有设置通道。仅缺必需端口时拒绝兼容读取；答案裁剪另见 S09-008。 |
| S09-041 | [subagent-session-store.ts:152–158 → 145](../../../../src/main/agent/subagent-session-store.ts#L145) | 旧标题的双 256 限额已退出。相同片段负责来源去重和 runtime 交接，首次 starting 核父工具真实 receipt，结束后随记录退休。 |
| S09-050 | [subagents.ts:201–201 → 198](../../../../src/main/agent/subagents.ts#L198) | 此处是用户 `timeoutMinutes` 批次计时器，结束时清理；`maxTurns` 在 389 行处理。保明确设置。 |
| S09-052 | [subagents.ts:264–276 → 261](../../../../src/main/agent/subagents.ts#L261) | 显式子模型依次核目录与可用快照，一个回答是否存在，另一个回答是否可用；失败只影响该项，无模型回退。 |
| S09-056 | [subagents.ts:253–255 → 250](../../../../src/main/agent/subagents.ts#L250) | 私有 `writeTail` 串行兄弟写工具的权限确认、检查点与实际执行；只读可并行。 |
| S10-023 | [capability-settings.ts:149–158 → 136](../../../../src/main/capability-settings.ts#L136) | 设置失读保原文件；显式 `get` 走 `load(true)`，成功后解除失读；更新另核实际 revision。 |
| S10-055 | [tool-permissions.ts:589–618 → 572](../../../../src/main/tool-permissions.ts#L572) | 生图参考路径由权限扩展分类读写和敏感风险；读取器与传输另负责真实文件和上传格式。保用户授权范围。 |
| S10-062 | [tool-permissions.ts:832–843 → 802](../../../../src/main/tool-permissions.ts#L802) | 检查点等待期间策略可变，执行前重新读 deny；父子调用沿同一权限路径。 |
| S10-066 | [usage-ledger-store.ts:116–129 → 105](../../../../src/main/usage-ledger-store.ts#L105) | 账本直接目录取设备和 inode，事务提交前按捕获目录复核；防止来源替换后沿旧归属提交。 |
| S10-074 | [usage-ledger.ts:208–265 → 208](../../../../src/main/usage-ledger.ts#L208) | 固定 SDK 根及直接子目录发现 JSONL，跳过符号链接。目录前后元数据核实扫描一致性，每 64 项让出事件循环。 |
| S10-075 | [usage-ledger.ts:204–214 → 204](../../../../src/main/usage-ledger.ts#L204) | 目录明确报告关闭未知时按根持原目录和 close；普通目录读取失败只标本次采集，后续显式操作独立。 |
| S10-076 | [usage-ledger.ts:269–288 → 269](../../../../src/main/usage-ledger.ts#L269) | 提交前核文件、目录再核文件，后一次覆盖目录检查期间的异步间隙。仅账本来源证明，侧栏扫描不走此链。 |
| S10-079 | [usage-ledger.ts:575–583 → 575](../../../../src/main/usage-ledger.ts#L575) | 严格采集核归档、来源和 lineage；失败保旧账本，普通概览可报告部分覆盖。A08／C14 的会话操作等采集返回，普通统计失败转提示；文件操作保自身结果。 |
| S10-081 | [usage-ledger.ts:648–661 → 648](../../../../src/main/usage-ledger.ts#L648) | `flush` 等真实队列，失败集合未清会报告失败。成功重采同一路径会清该项（566、619），后续采集仍开放。 |
| S11-034 | [git.ts:28–32 → 28](../../../../src/main/git.ts#L28) | 写工作树前依次执行首次写、预期 HEAD 与逐次写 hook；仅有 hooks 时适用，保真实写入归属。 |
| S11-041 | [git.ts:264–281 → 255](../../../../src/main/git.ts#L255) | 工作树目录先写本地排除，实际建目录后核目录身份和 Git ignore；只作用于创建，不增加删除前的 clean/merged 拒绝。 |
| S11-048 | [branch-delete.ts:155–158 → 79](../../../../src/main/git/branch-delete.ts#L79) | 删除闭包只准尝试一次；失败后新明确操作可重新准备。worktree remove 和 branch -d 分步结算，保部分成功。 |
| S11-055 | [commit-tree.ts:14–20 → 14](../../../../src/main/git/commit-tree.ts#L14) | Git 浅历史文件 close 错误由 `GitMetadataCloseUnknown` 携带原句柄和错误。本段只是错误类，158 行产生，未见以该类建立全局禁用表。 |
| S11-076 | [verification.ts:670–689 → 670](../../../../src/main/verification.ts#L670) | 验证命令缺真实退出回执时保 run/cwd；同根新验证、删除及退出沿原资源约束。普通已收口失败分开处理。 |
| S11-081 | [verification.ts:652–666 → 652](../../../../src/main/verification.ts#L652) | 验证步骤只保最后 16000 字符并标截断，修复提示另取末 8000。留存 60 次与修复次数 0–3 属验证策略；命令默认期限及列表二次裁剪已退。 |
| S12-012 | [plugin-manager.ts:331–353 → 300](../../../../src/main/plugin-manager.ts#L300) | 已安装列表依赖同份用户配置，读错整次列表标未知；`finally` 清本次 pending，目录缓存与下一次读取独立。 |
| S12-032 | [provider-config.ts:187–234 → 171](../../../../src/main/provider-config.ts#L171) | 仅兼容接口实际带密钥时创建隔离配置并响应一次 secret 提示。原生公开 addProvider 只传元数据，真实凭据走 Auth。 |
| S15-002 | [agent-sidecar-options.ts:7–33 → =](../../../../src/host/agent-sidecar-options.ts#L7) | `agent-sidecar.ts:10` 的进程入口解析四个显式绝对路径、只读模式、可选端口与剪贴板能力。服务直调另有独立入口。 |
| S15-008 | [frame-codec.ts:11–30 → 19](../../../../src/host/frame-codec.ts#L19) | 读跨 realm 字节视图真实内部槽，排除共享、伪造视图；与 1 MiB G1 实际帧长分开。 |
| S33-029 | [history_rows.rs:445–458 → 464](../../../../native/gpui/src/chat_view/history_rows.rs#L464) | 旧行段跨生产末尾与测试导入，单看字节无法证明图片门。当前历史图实际在 `backend_workspace/chat_projection.rs:484` 用 SDK 身份取所属图片。 |
| S33-031 | [measurements.rs:311–373 → 314](../../../../native/gpui/src/chat_view/measurements.rs#L314) | 预热采用核手势、窗口、缩放、尾部让位与真实位置；几何失配放弃或回滚预热高度，正常布局继续。 |
| S33-032 | [measurements.rs:391–469 → 394](../../../../native/gpui/src/chat_view/measurements.rs#L394) | 布局迭代按实际可见行和阅读几何发布回执，尚未稳定时保留待定位目标。与业务翻页分开。 |
| S33-034 | [measurements.rs:919–1004 → 922](../../../../native/gpui/src/chat_view/measurements.rs#L922) | 恢复按唯一用户行与当帧裁剪确认，区分 Applied、Pending 和 Unattainable，避免误存旧位置。 |
| S33-035 | [measurements.rs:1007–1034 → 1010](../../../../native/gpui/src/chat_view/measurements.rs#L1010) | Preserve/Bottom 先算可达偏移，再沿真实范围与锚点确认；属于同次恢复流程的独立计算位置。 |

### 改写处的专项证据

- S02-013、S04-032、033：`agent-bridge.ts:1252,4997–5042` 核目标而非全后台，移除只写未读的 WeakMap。策略租约、删除事务持有的后台集合和真实外部占用各自保留；`git/branch-delete.ts:91` 明确标识已移除阶段。原目录消失后可继续非强制删分支。SDK stop 报错仍等原进程退出、stdio 和权限通道，已确认收口后释放该实例（`agent-bridge.ts:4202,4230`）。
- S03-004：`agent-bridge.ts:2517,2530,2570,4139` 复用 `hasRunDispatchEvidence`。旧队列按原 run 的派发、启动或工具事实恢复。兼容恢复候选和显式续接删除了按消息重开 SDK、逐条全文匹配及两秒猜测；常规激活本来就只看派发证据。
- S02-023、S03-013、S04-010、013、015–017、S05-016、019、S11-068：[进程退出](../../../../src/main/process-exit.ts#L109)区分句柄清空与替换；[后端停止](../../../../src/main/agent/agent-bridge.ts#L4230)在原进程、权限通道及 RPC 收尾后统一回收。普通停止在 [stop](../../../../src/main/agent/agent-bridge.ts#L4150) 解除关闭标志，永久退休与未知回执分别持有。撤销等待中的复用失败保退出提示，迟到回执仅恢复原选择下仍匹配的提示。
- S03-014–021、S05-006–013：[迁移](../../../../src/main/agent/agent-bridge.ts#L5202)使用[首行和正文视图](../../../../src/main/agent/agent-bridge/session-source.ts#L10)。已停实例独立释放，普通失败释放本次路径，实际关闭未知保原文件句柄和 Promise。重名保旧目标，发布后检查失败保源及已发布事实。兼容分支沿同一首行处理，保独占暂存和无覆盖发布。
- S06-019、S08-018：[思考设置](../../../../src/main/agent/capability-state.ts#L93)仅在 SDK 同步派发时临时接入 send。原生入口见 [Bridge](../../../../src/main/agent/agent-bridge.ts#L6908)。常驻 getData 改写、负响应登记及其无效参数退出；同一 client 其他 RPC 各自解码。
- S07-027：旧十项后端配额和测试专用淘汰表退出。`BackendPool.start` 同 key 合并，启动收口释放；原实例等所属关闭。无关启动与选中会话撤销分开。
- S08-023、025–028：`mcp-status-bridge.ts:63–81` 复用后端所属的 Set，旧 runtime ID 随后端退休，保留超过八次更换后的去重依据。保真正 builtin、SDK 适配版本、命令来源、原生启动和 runtime 代际。状态观察允许前一次未结束时继续采样，原先闲置的跨实例 busy 对象及 2 秒常量退出；旧协议 reason 仍可解析。权限、提问回应同走当前连接与原请求，不再传无效特例参数。
- S09-008、017：`ask-user.ts:93` 返回完整 trim 后的答案；`message-identities.ts:76–78` 在 SDK 同步 append 通知期间持有真实回执，finally 退休。无 8000 字和 2048 条窗口。S09-067、068 另属临时 SQLite 归档：事务成功才释放对象，rollback 或 close 未确认保源，Bridge 对故障 scope 用内存 seen 去重。
- S12-015：`plugin-manager.ts:419–464` 固定显式绝对 Node、HOME 和 SDK 根，直接由 execFile 报实际启动结果；普通错误当次收口，回调与子进程 close 分别等。PATH 查找其他命令仍需实际选取候选。
- S04-012、S10-034、035、037、038：[RunStore](../../../../src/main/run-store.ts#L222) 只复制当前队列，绑定无变化时跳过写回，失读清临时前缀。运行、排队及独立用量回执无条数淘汰，显式查询仍按调用者 limit。独立用量按会话路径和 entry ID 去重，按条目时间单次查找最近相符派发（307–342 行）；旧版本已淘汰回执的重播下界原样保留，边界内仍可能漏记。旧普通写失败只结束当次，重试沿实际队列和原子发布。
- S12-039、041、043、044：`terminal-service.ts:59,120` 在 realpath 前登记，解出目录后只约束同目录和上下级。登记项目直接命中，分支查到即止；目标列表复用 `projects.ts:71` 一份登记快照。活动 PTY 保真实 onExit，八个退出快照只管保留；按实际 flush 序号回放后缀。
- `live-session-state.ts:17–24,585,775` 的 256 行／4 MiB 是当前轮缓存；32 KiB 值、768 KiB 结果、行／消息开销与流式预留用于该投影，通用值还有深度 5、256 节点。即时显示树 `agent-bridge/display-projection.ts:7–47` 保留 8192 节点、深度 16、32 MiB 字段预算，原生跳过私有参数及图片字节。完整历史沿 Context → Index → Full；兼容 `projectHistoryPage` 默认 160、上限 240，未发现原生滚动调用该旧分页方法。回执、历史和状态缓存分别验证。
- `renderer.rs:1234` 等真实 GPU 完成；1640、1682 行 park 在 1473 行测试模块内，`ui_material.rs:702` 同属硬件夹具。生图原图、参考图上传预算和 PNG 校验沿[产品约定](../../../feature-contracts.md)，普通工具图片槽另走实际格式及解码。

## 新增、删除及上游

相对普查，新增生产候选如下。列出入口与核对到的行为，含同期独立功能；分支及调用方全覆盖仍按 partial 计。

| 新文件 | 入口与作用 |
|---|---|
| `native/gpui/src/composer_view/input_history.rs` | glass_window:282。按焦点、选区、编辑修订和用户 render key 上下回看，返回原稿恢复图片 token。 |
| `native/gpui/src/glass_window/graphics_settings.rs` | glass_window:1404。仅外观页且无遮挡时处理，复用范围和步进，拖动释放收尾；目标切换与确认保存分开。 |
| `native/gpui/src/heif_preview.rs` | jpeg_preview_worker:29–35。按需加载系统 libheif，核 ABI、平面、尺寸与 stride，逐行复制，持库释放句柄。实机 codec 另验。 |
| `native/gpui/src/native_math.rs` | native_markdown_blocks:132,186,419。解析支持的数学子集，空、未知或残缺公式走原文本路径；字号下限只影响布局。 |
| `native/gpui/src/run_metrics.rs` | backend_chat/status、backend_workspace、chat_view、dock_view。区分缺样本、压缩待刷新与数值；百分比夹取只作用于指示器，估算费用按显示偏好。 |
| `native/gpui/src/workbench/git/refresh.rs` | glass_window:653。可见 Git 页每 5 秒检查变化；等待确认或编辑中的审查保原状态，按根和修订刷新，不发写操作。 |
| `src/host/jsonl-reader.ts` | agent-runtime:27。增量 UTF-8 组行、LF/CRLF、尾行、解绑；原 RPC client 处理内容与进程。 |
| `src/host/native/system/helper-runner.ts` | 通知、外链、引用。取消发送 SIGTERM，等原 child close，真实流错误归原操作。 |
| `src/main/agent/desktop-commands.ts` | runtime-host:63。FD3 窄查询核所属会话，撤销核用户及分支；变更另核 leaf 和实际忙碌，目录预览独立。 |
| `src/main/agent/session-metadata-projection.ts` | session-discovery:190、session-token-total:354。选择性读取列表字段、预览与五类 Token 来源，按真实 ID 去重，完整扫描后区分未知和零。 |
| `src/shared/json-string.ts` | frame-codec、终端、live、撤销。按 Unicode 标量、UTF-8 和转义成本分段，末片信封按实际字节核算。 |

新增测试排除（相对 `native/gpui/`）：`src/backend_chat/history_pipeline_{peer.cjs,tests.rs}`、`src/backend_workspace/{chat_load_hotspots,command_roots_tests}.rs`、`src/chat_view/load_hotspots.rs`、`src/glass_window/graphics_settings_tests.rs`、`src/sidebar/root_sidebar_focus_admission_tests.rs`、`src/workbench/git/refresh_tests.rs`、`tests/{protocol_load_comparison,session_load_captured_history}.rs`。依据为父模块 test gate、测试专用 include_str 或 Cargo 测试入口。

删除 31 个生产路径：ComputerUse 相关 23 个（S13 的 19 个，加维护脚本和 3 个 shared 文件），以及 `session-token-cache.ts`、`git/constants.ts` 和 raytrace 的 `cpu_timings.rs`、`interaction.rs`、`main.rs`、`panel_gpu.rs`、`shaders/panel.wgsl`、`window.rs`。完整路径见索引 gone。图形路径变化属同期工作；删除路径与实际策略去留分开。

上游依据：[Linux NOTICE](../../../../native/gpui-linux/NOTICE)、[WGPU README](../../../../native/gpui-wgpu/README.md) 标记 gpui-pre 0.3.10、Zed `08cbb88a152c3751a43e853425a70e9f631a5918`。Linux 含 Wayland 和剪贴板修改，WGPU 含合成与重放接线。[Naga 说明](../../../../native/naga/PION.md) 将 SPIR-V 补丁定位至 buffer_layout、writer、block、mod，自导入提交 `84f25724` 的路径 diff 为空。离线未取得三份精确上游原包，未逐行划为 upstream-excluded。

## 后续复审入口

1. 缺 31 组原报告；先按索引复核仍在盘的 625 个对应文件、89 个已变旧报告文件和 11 个新增文件。30 个同 SHA 文件仍需核调用者变化。按分支起点和实际编译门做逐段分类，候选数仅供定位。
2. 继续复核范围外 5 个待证关联及有多解的当前调用者、交叉标签、原 77 个问题和 75 个来源缺证项；若能取得原 S14 分配与缺失字节，再补历史核验。未取得前保留缺口。
3. 此页仅作静态对账。实窗长时间切换、输入法、真实认证、提供商及费用、跨平台与发布验收继续独立。
