# C／D 原清单最终反查

已逐行读原 inventory 的本表 37 组，并读当前目录全部 `final-*.md`、`integration-*.md` 与根 `integration-node-tests-final.md`。报告中的前批回归只作所属历史收据；本批实际执行见末节。进入前检查工作树并保留已有修改。独占 shared（保留 agent.ts 与 image-generation.ts）、business TS 和所分配 Rust 文件；零 Node main／IO、wire／Root／workbench／GPU 修改。

## 父级先接删除符号的实际消费者

本批直接删除旧额度导出及兼容死链，未改成 Infinity／NumberMax。以下文件在父级所有权内，**当前还引用已删除符号，须同步删进口与真实拒门，随后集中编译**：

- `src/main/agent/subagents.ts`：`SUBAGENT_LIMITS` import、工具 description 的 hard maximum、Type.Array.maxItems 和 execute 的 `.maxParallel.max` 检查。共享替代是 `SUBAGENT_SETTING_KEYS`／`validSubagentSetting`，只表达正安全整数和真实 timeout；执行继续核用户 `settings.maxParallel`、`settings.maxTurns`、`settings.maxResultChars`。同文件 `readSubagentSettings` 还用 `AbortSignal.timeout(5000)`，用户设置读取可改原 Promise；181 行 16KiB 注释已失实。
- `src/main/agent/subagent-session-{observer,store}.ts`：`SUBAGENT_SESSION_MAX_ROWS/MAX_CHARS/MAX_PACKET_CHARS/MAX_RECORDS` imports 及 row／packet 截断、200／64KiB／128KiB／256拒门。共享只留原 ID／状态／真实来源 DTO 和 retention deadline；具体剩余调用约 observer 95–135、store 27–49／145–147／197–198。
- `src/main/agent/capability-{policy,state}.ts`：`CAPABILITY_RUNTIME_MAX_CHARS` imports；policy 的 `remaining` 256KiB 项目预算／description拒绝（约78–98）与 state 215 行解析拒绝。保真正 capability ID、plan/defaultTools/ceiling。
- `src/host/agent-service.ts`：删除 `NATIVE_GIT_CONFLICT_JSON_BYTES`、`NATIVE_TEXT_REFERENCE_PREVIEW_BYTES` imports；551 行冲突事件 `/8` 字节门、1117 行引用预览逐字符 bytes/break。完整响应沿已有 response chunks；实际事件超帧应交所属传输，勿伪造配额。
- `src/host/policy-pipe.ts`：删除 `GENERATED_IMAGE_TRANSFER_BYTES as IMAGE_LIMIT` import 与其累计字节比较，只留真实安全整数／actual G1 chunk／execute lease。
- `src/main/agent/native-diagnostics.ts` 与 `src/host/native/conversation/conversation.ts`：删除 `NATIVE_DIAGNOSTICS_LIMIT` imports 和截数组／break／truncated 配额逻辑，保真正 stderr 分类来源。
- `src/main/agent/image-generation.ts`：删已删除 `MAX_TOOL_IMAGE_BYTES/MAX_TOOL_IMAGE_BASE64_LENGTH` imports、318 行 preview.data 长度门、319 行 decode 的第二额度参数及337行 resize.maxBytes。`MAX_TOOL_IMAGE_DIMENSION=512` 只保缩略生成目标。**用户指定请求型号、尺寸、质量、reference 参数原样留存**；本批未编辑该生成器。
- `src/host/native/system/display-settings.ts`：`NATIVE_DISPLAY_LIMITS` import 和12MiB read/write、64KiB response余门；127／140／144行的 stat／预分配循环应换普通 readFile，223／270／321行发布大小拒绝退出。shared 的 display parse/project/response 已删这些门。
- Rust `live_projection.rs`：删 `TOOL_LIMIT` import 及85行 `.take`、98行 entries、341行 execution、599–600行claims／conflicts共2048门。`backend_workspace/chat_projection.rs:176` 删 `TOOL_DETAIL_BYTES` 比较；`tool_activity.rs:33` 同步注释。两个旧常量已从 owned `history_projection.rs` 删除。

这些交接均为实际源命中，未用“权限”统称。旧单测对上述已删符号的 imports／生产最大值造fixture也应改小本地fixture和完整接纳断言，勿恢复导出。

## 37 组逐项

| ID | 当前原源码反查、已删及精确保留 |
|---|---|
| C01 | 实读 `tool-permissions.ts::gate` 与 Bridge 授权入口：admission/current policy 两次 deny、ask/allow、YOLO deny、实际选择回执和执行 lease保留。原授权等待的 `TIMEOUT=120000`、checkpoint=30000仍在 main，属于实际固定等待期限，未称作权限基础；父级可按本轮范围单独处理。未新增授权。 |
| C02 | `tool-permissions.ts::createRequest` 的路径／网络／opaque工具风险分类仍只决定执行授权与 canRemember；本批展示 query、SDK identity、原文本的 control/NUL 正则已拆开清理。`commands.ts` 不再清洗changelog／结果或额外拒命令原参数。真正OS路径只保NUL及实际路径结构。 |
| C03 | 实读 `native-extensions.ts::scopedModelRegistry/boundedCodemode`：8 calls／5分钟 host timer已无运行门，原SDK execute Promise、parent abort、SDK usage单载体完整。`tool-permissions.ts` 每次外层codemode准入仍披露额外models费用并 forced allow-once；无 session/project长期允许。执行配额与这条费用授权分开。 |
| C04 | `capability-policy.ts`／`native-extensions.ts`／`business/capabilities.ts`保实际plan只读builtin交集及captured backend；本地mode成功回显沿现有 operationCompleted。删shared capability display 256KiB导出；main两消费者见首节。 |
| C05 | 实读 `subagents.ts` 父级builtin过滤、before/afterToolCall继承、defaultTools与ceiling：全部仍在。删shared SUBAGENT_LIMITS 的假最大并发及 batches任务/名称/summary quotas，用户明确并发/轮数/结果配置照常验证并执行；main注册schema接线见首节。 |
| C06 | Bridge `getProjectTrust/assertNativeGitMutation`、MCP/capability真实执行前trust保留；目录读取不启动runtime／认证。本批未改变这些授权事实，未借trust保SDK显示长度或项目额度。 |
| C07 | Bridge固定SDK/credential根与 `model-catalog.ts::loadFixedSdk` 读取公开metadata保持：无hash/version再读，无Auth factory。source字段读取为普通SDK属性访问，未添加getter拒绝或catalog条目上限。 |
| C08 | `auth.ts` 单次prepare/begin、logout/cancel/reply/openUrl保原operation/challenge/link对象与真实Promise；无opener起始前置或第二次确认。**本批修复**成功prepare、accepted begin/reply/cancel与真实open完成后的read/退休异常：`publishedWrite()`回operationCompleted，models union接齐，保旧显示与零重发；safeUrl去凭据重复政策。backend_auth设备码额外control拒绝退出。两个纯mock回归通过。 |
| C09 | Agent sidecar显式interactive/readonly入口与Rust Owner mode继续控制真实写操作。本批只放开显示字段/逻辑响应，未让readonly产生SDK写入。actual wire/frame故障仍归原owner。 |
| C10 | owned registry/context、模型snapshot/provider/model offsets、阅读target/selection、草稿CAS、工具assistant/result/entry join、session effect ticket仍核真实对象；删exact字段数及条目/身份长短附加门。`chat_state`去4096路径／512 ID、2048 batch／1MiB body／8 pending receipts门；保真正u64 serial checked与旧ticket结算。路径NUL与原文本分开。 |
| C11 | 实读 `system/clipboard.ts` 原每receipt Map／document／request／hash／typed ACK；后继明确copy可独立，旧ACK只结算自身。本批删shared clipboard无效_limit、旧MAX_BYTES导出与额外字段拒绝，完整Unicode hash字节校验保留。 |
| C12 | 实读 `image-inputs.ts::readImageInputFile`：一次realpath、O_RDONLY、真实FD stat/read/close，无nofollow/nonblock/多轮stamp；生成参数和图像codec未改。本批 attachment path只拒真实NUL，reference query接原文本，relative路径保实际结构，合法Linux换行／冒号／反斜杠文件名接纳。Rust wire counterpart仍旧，见下节。 |
| C13 | 实读atomic JSON的wx/write/sync/close/beforePublish/rename与成功事实保持。owned成功写后显示失败统一占位；坏JSON不覆写。shared reading去fileBytes与无效parser参数，native-display去12MiB/64KiB拒门；IO读取消费者由首节精确交接。 |
| C14 | usage ledger session/entry/lineage去重、capture实际Promise、发布warning路径保持，owned `business/usage.ts`无条目裁剪。本批task metadata与SDK summary放宽仅显示，不派发模型或重复费用。 |
| C15 | 实读 `business/git.ts/git-source.ts`：目标patch/preview真实归属、明确确认、mutation lane保留，普通target writes无全仓前读。本批conflictWorking删MAX_CONFLICT_TEXT与NumberMax preview-size比较；shared去五个假Git额度、原文本content不额外拒NUL。main conflict codec/source重复核验仍归父级，未代签。 |
| C16 | 实读branch-delete与worktree-helper：直接非force worktree remove + branch -d、rename branch -m；无merged／ignored-clean／唯一登记业务前置。Git自身真实结果及部分效果事实保持。本批只删session-source名称120、rewind sessionId200与sessions预览2000等无关附加门。 |
| C17 | 实读plugins prepare→一次manager install/remove：无二次apply确认。原guard仅main manager真正admit/dispatch前调用，资源通知／installed刷新失败保succeeded。真实CLI Promise/owner保持；shared plugin MAX页长导出与query/source control字符附加拒绝清除。 |
| C18 | 实读policy-runtime与native-extensions：第四私有pipe、真实execute parameter/lease、deny/defaultTools/plan/ceiling与来源保持。shared去IMAGE_TRANSFER假额度和task/proof额外字段列表拒绝；真实G1 chunk目标、SHA/opaque/sequence仍在。policy-pipe actual累计消费者父级接齐。 |
| C19 | `history_projection`保真实root_tool、assistant/result/toolCallId关系、private payload opaque与费用身份。删本地2048工具集合拒门及未用preview小常量，tool image的127/128小门改JS安全索引数学。shared task-history去4096/65536/4MiB/依赖数、subagent batch去16KiB/2048字、tool-summary改真实任意string；还发现main子会话显示配额，见首节。 |
| C20 | Markdown AST/text/alt/HTML literal沿既有parser；pending navigation仍取真实会话路径/id，既有auth/secret排除已去；public summary保真实assistant及source receipt。**本批进一步修复** `responses-display-summary.ts` 去4096 content／128 summary／1MiB item／2MiB input／8KiB输出/字段白名单/状态名单/JSON-stringify精确相等，保原summary_text正文（含NUL/control/空白）。仅实际Responses/Codex终态公开summary载体可提取，私有thinking原文仍opaque；未知收到的host摘要source由Rust原样持有。 |
| D01 | 实读Agent FrameDecoder/encode：G1物理1MiB、4-byte length、UTF-8/JSON、sequence/ticket仍在。**发现并修复owned历史逻辑响应重复1MiB门**：`history_projection`删check_frame_budget及TransferPage/direct/tool_receipts调用，已重组大正文正常投影；非实际frame的本地state也无同额门。wire 的 opaque IDs 32 项与 reference 旧字数／Linux 文件名附加拒门已在 event-chunk 集成轮清除，见 `integration-events-final.md`。 |
| D02 | 实读agent-pipe：4MiB总输出、普通/控制请求总槽已退出；真实FIFO writer callback和response-chunk逐帧回压保持。shared不保“总预算”常量；nativeBusinessPageFits只用完整真实G1 envelope试页。 |
| D03 | shared attachment/reference IDs无32/8组/字节总量；删preview dead常量及原文本NUL门。owned `session-effects`删512KiB效果payload拒绝。Rust wire `opaque_ids.len<=32` 已在集成轮删除；保原 UUID opaque 身份与去重。 |
| D04 | `tool-images`删NumberMax假的图片数/字节/base64默认上限；decoder默认无预算，仅显式调用方的预算仍可执行，保base64 canonical/PNG/JPEG结构与safe像素算术，512只为生成目标。附件preview object只保512生成目标和u32 codec长度。Rust ImageBudget的精确字段数和project_slots max参数仍在父级文件；owned调用已不传127/128。 |
| D05 | 实读Rust JPEG worker与Node报告/当前source：无RLIMIT／12秒kill／stderr即失败；真实BE-u32 codec、child/stdio/write callbacks保留。没有新helper、OS操作或资源完成倒计时。 |
| D06 | 实读SVG source／animation与对应终轮报告：1MiB/1600×900/节点/深度/属性/轨道/关键帧小门已删，沿XML/usvg与原SMIL数值/translate/scale/rotate实现。真实renderer不支持的动画只静态降级；没有宣称新增CSS/SMIL完整实现。 |
| D07 | 实读background_image/image_attachment：ImageReader no_limits、现有codec metadata识别与checked上传；64MiB/8192/16Mp普通背景上限已去。AVIF/HEIC原格式接收保留，预览支持由现有codec决定；用户明确生成参数本批未动。 |
| D08 | shared text append去旧32KiB无效常量、NUL原文拒绝和extra字段拒绝；原opaque text ID/target/sequence/unpaired-surrogate真实Rust Unicode格式保留。Rust Transport按真实完整编码帧转块、download顺序保持；本批历史逻辑响应frame重复门也已清。 |
| D09 | ownedmodels页按完整G1 envelope试页，无32接收上限；immutable snapshot/provider/model双offset、真实tuple和SDK实际clamp保持。删shared NATIVE_P4_MODELS_PAGE_SIZE/PLUGIN_PAGE_LIMIT兼容NumberMax导出；模型本地32行分页是完整列表的UI翻页，无条目丢弃或准入拒绝。 |
| D10 | Question及Subagent的shared／Rust表单接收都以真实signed32 timer floor=35791分钟，301合法、35792拒绝，null question保留。其它子代理数值只正安全整数，明确用户值照常执行。shared provider ID正则、URL query/hash/凭据重复政策与模型display control过滤已去；context/maxTokens保实际数值关系。Node main provider validator还需父级对齐SDK结果，见下节。 |
| D11 | sharedterminal删1MiB假input常量和无效_max参数，任意字段扩展及完整大Unicode/NUL VT输入可用；size正安全整数。实际main PTY无活PTY配额、无256KiB/128段门；8 exited snapshots是LRU缓存。本批未改VT codec/sequence/actual onExit。 |
| D12 | 实读system-url/helper-runner：明确用户动作与HTTP(S) URL解析、原helper Promise保留，无单helper/30秒deadline/凭据正则/8KiB门。shared remote request废limits导出退出；auth URL保持实际source/link对象及URL格式。 |
| D13 | 实读replay_atlas与renderer报告/当前source：1GiB／16MiB／accepted cache32MiB软件拒门已去，实际size byte accounting继续。未改变Screen/Frost/涂层、当前pass数或GPU资源生命周期。 |
| D14 | 实读chat_glass：256描述符与8-word mask、三source/crop、80B LensInput/32B去重ABI、Frost配方保持。这些参与实际shader/缓冲布局；本批无单端修改或用NumberMax冒充扩容。 |
| D15 | 原设备limits/checked stride/row/字节/u32索引、finite clip、BVH深64/leaf4保留。renderer MAX_INSTANCE_BUFFER_SIZE256MiB已退出，实际device.limits决定。ownedhistory body计数只剩checked算术，userImages partIndex只JS安全数/原顺序。 |
| D16 | 实读control_spec与当前报告：F12存储数学域可超滑杆上端，render scale正finite；环境非法flag回缺省，显式0/继承/reset保持。bool/blur discrete档、正倒角/finite材质仍为实际类型/几何。 |
| D17 | 实读frame_clock::svg_visible/media_playing：背景/SVG/video不再以focus/visible/active冻结；明确Pause/reduced-motion/forced-colors、真实close/epoch/单worker与失属灯/输入退休保持。控件focus/按压/hover是原宿主交互资格，未混成后台资源额度。 |

## 其他父级当前实际源接缝

- `native/gpui/src/agent_wire.rs::opaque_ids` 的 32 项附加门已删除；`reference_path` 与 shared 共用同等 Linux 相对路径规则，接纳 Unicode、冒号、反斜杠、换行及 `.git`，保非空、NUL、相对路由分段格式。集成与验证见 `integration-events-final.md`。`text`及裸agent.send／question raw文本NUL策略仍由原 owner 核对。
- `native/gpui/src/history_user_images.rs::ImageBudget`：project恰3字段、item恰2字段；project_slots(max_part_index,max_images)仍为旧接口，owned tool调用目前只传实际JS安全索引数学常量。可改共用project_slots(descriptor)并统一正安全partIndex/omitted与真实升序，接纳额外字段；tool descriptor有5字段，勿让其误走旧project恰3字段入口。
- `src/main/agent/agent-bridge/session-info-projection.ts`仍给`nativeModelText`传128/64无效提示；本批该getter本身仅保非空原字符串，无二次长度/字符拒绝。其余内部`_max`参数目前仅历史调用形状，不执行数值拒门；可按实际caller一起简化，未改为假最大。
- `src/main`实际自定义提供商注册validator及Auth UI若仍拒provider ID空格、URL query/hash、SDK合法display结果，应由其owner同步。共享与Rust接受端已对齐真实数字/URL类型，未声称main完成。
- `src/main/git` conflict codec内MAX_CONFLICT_TEXT／源stamp重复证明位于父级文件；business当前两处size门已删，真实digest/path/preview receipt未改。用户生成图片明确参数的共享image-generation.ts保持原样。

## 实际验证与边界

- 新增 `tests/unit/host/native/native-final-c-d-recheck.test.ts`：9项纯内存／mock，通过。覆盖原NUL/control send/draft/chunk、5000 reading/task entries、超旧base64/VT输入、合法Linux文件名、模型SDK值/URL扩展、真实timer、120子任务完整summary、Responses合法未知字段与长公开summary/私有推理仍opaque、Auth accepted及prepare后显示退休保成功。
- 复用 `native-final-adapters.test.ts`7项纯mock通过，合计**16 passed**。首轮新增8项时两文件15 passed，补入task/Responses后16 passed；无失败后隐藏用例。
- 新增Rust原上下文回归：`chat_state::complete_display_text_and_pending_receipts_have_no_software_quota`；历史大逻辑response测试同步新行为。**未运行Rust/Cargo、类型检查或build**。源级shared删除符号的父级消费者尚未接齐，集中编译应在首节处理完后执行。
- 精确所改shared、business、分配Rust与新增测试 `git diff --check`通过。最终两份定向测试耗时约0.3秒；零SDK/Auth服务、CLI、网络、Git写、GUI、profile、build、安装、发布或再委派。
- shared原有单测中对已删除常量和截断的旧期待未运行；父级处理其imports时用小fixture回归完整接纳。原final/integration收据独立，本文没有代签真实窗口、性能、认证或发行。
