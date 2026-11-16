# P4 业务工作台：源码收敛与分层证据

> main 同步提示：共同后端与 GPUI 运行适配、本轮 narrow 修复已完成源码及非 GUI 集中验证收敛，合并与修复尚未提交。当前完整 coverage、三套 types、Rust、Node 构件与限定实际进程证据见下节；旧收据保各自快照。按用户最新决定，P4 实现任务 #5 已完成，G4 留待后续 UI 迭代联合验收；[同步记录](gpui-main-sync-review.md#9-同步后集中验证与源码收敛)列明范围。

P5 浏览器退出、原生商店与外链已交付实现，尚未执行新 types/测试/构建/GUI；本页既有通过计数及构件仅覆盖 P4 冻结快照，详见 [P5 记录](gpui-p5-native-store.md)。

## 状态与范围

P4 实现任务 #5 已完成；用户决定先不验收，G4 改为后续一边做 UI 一边逐域验收。八域、全局 Auth 与 P3 承接项源码已集成，最新统一离线验证与限定实际进程/GUI 收据已记录；当前不启动 GUI 验收；现有未验项保留在独立的后续联合验收任务。本页按源码快照区分离线、实际进程、目视反馈及剩余门。完整业务对齐仍沿[迁移计划](../migration/gpui-migration-plan.md#p4业务能力与安全对齐)推进；[P3/G3 签收](gpui-p3-g3-acceptance.md)保持原冻结范围与历史证据。

历史 metadata GUI 仅覆盖其原快照。后续已另获隔离 SDK/faux、合成仓库 Git 写及限定 GUI 许可，记录见下节；原认证、真实模型/收费与真实项目写入继续分别准入。配置、目录、mock、进程和用户反馈各保原证据范围。

## 常驻入口与安全边界

- `native/gpui/src/business_workbench.rs` 提供 Models / Capabilities / Tasks / Git / Workflows / Sessions / Usage / Commands 八页；toolbar 业务 toggle 只改变投影，保聊天 Entity、草稿与阅读位置。只有可见当前 tab 的明确 Refresh 意图才请求；构造、切页、显示与 render 均无自动查询。
- `src/shared/desktop-protocol/native-business.ts` 严格解析 `business.request`，Node `src/host/native-business.ts` 注册显式 adapters；组合入口复用原 Store/services。默认只读八方法继续拒绝 business 通道。
- 请求绑定连接 owner、exact target 与捕获原选择 incarnation 的 guard；各域独立持实际 Promise 和 intent 高水位。请求前、异步返回与最终变更/发布逐次核验；隐藏或迟到拒发布，实际操作事实与显示退休分开，无自动重试。
- domain pending 到实际 Promise 收口才释放，连接退出退休拒新请求，等待 domain shutdown 及既有服务/进程/stdio/profile 门。超时、逻辑停止和 UI 隐藏均保原生命周期约束。
- policy.set/reset 的捕获 guard 贯穿 Bridge/ToolPermissionStore，沿 main 单队列读源、继承合并及原子 beforeCommit 复核，rename 成功后提交真实内存事实。策略发布独立于已开始执行的完成等待；FD3 收据继续跟踪实际 execute/进程退出以排空宿主。普通 typed IPC 同样传原主帧 guard；旧退休/ABA/save/reset 定向收据保同步前快照范围。

## 八域账目

| 域 | 当前源码基础 | 显式保留项 |
| --- | --- | --- |
| Models | credential-blind 固定 SDK/hash metadata 冷目录、私有完整 runtime 精确目录；两行 snapshot 分页与32 KiB Composer 预算；capturedBackendId 动作及原子代理 Store | configured 为 unknown 时保可见性；隐藏与禁用独立。认证、真实 provider/模型与计费待独立授权验收 |
| Capabilities | 原能力设置、权限 policy 与 question settings；新增现存 active backend 的 plan/YOLO 控制 lease 及正面 mode receipt | YOLO 协议二次确认；后台 mode 控制及完整跨会话交互待验 |
| Tasks | owned factory 实际 append/branch receipt→FD3→Bridge 权威缓存；严格历史 reader 独立显示，runs/subagent 保原来源 | 历史/list/get 保 unknown；start/tree/compact 撤权；UI 投影失败保 SDK 正面结果，真实 publish 仍持槽；完整子会话交互待验 |
| Git | 受控读/history；stage/unstage/commit、单文件 discard、原 worktree 生命周期及中央 trust/readiness 已接源码 | 单次完整 review、原 non-force/clean/merged 门、真实 FS/child 收口；未知保原 Bridge/策略租约；hunk/line ApplySelection 已中央接原 guard/策略执行租约；完整交互待验，真实写待独立许可 |
| Workflows | verification/workflows 显式意图复用原 services，保所属 owner、取消与实际 pending | 隔离 SDK/faux 执行、取消、清理及合成中断 resume/recreateRole 已有限定进程证据；真实 crash 与完整 UI 继续验收 |
| Sessions | folder/archive/order 复用 Store；rename/copy/fork/revert/delete/migrate 原 core、真实 destination 及 private effects take→采用→ACK 已中央接线 | 原 SDK/header/leaf/ledger/exit/stdio/FS 门、partial/unknown journal；仅 retained new-draft 授权 null/null，迁移用 canonical cwd；真实 folder/session 混合拖排已接 full-members CAS/保存占位，完整交互待验 |
| Usage | 全局长期 ledger、项目/模型/日完整分布 UI 分页、月起始日原子持久化与 interactive 默认后台采集 | 隔离合成根已有 ledger 文件；原长期账本/真实历史全量扫描、lineage/去重、坏读与退出完整矩阵继续独立验收 |
| Commands | 第八域与明确 Send 前拦截、existing-client prepare、原 compact/copy/export guard 已中央接线 | 核心命令留本地，资源命令归 SDK，保草稿/图片/引用；typed Root 导航/动作及私有 write→ACK 已接，原 pending 核心仍 unsupported；实际系统 clipboard 尚未验证 |

每域实现位于 `src/host/native-p4-*.ts`。`agent-service.ts::domains` 已注册全部八域；unsupported / unavailable / disabled 保持真实状态，入口覆盖与完整功能签收分账。Usage 分布/偏好/后台、Models 冷态目录、Commands typed 导航/动作与私有 clipboard、Sessions fork 发布修复已闭合源码；协议与边界见 feature-contracts，精确源链及剩余签收见[固定矩阵的实施分账](../migration/gpui-p4-final-matrix.md#实施缺口与验收缺口分账当前静态源码)。源码闭合与实际验收分别记账，G4 原范围保持；系统 clipboard 实测及新副作用仍须独立许可。

P3 移交的 JPEG 预览、图片双击编号引用、受控远程资源、跨重启草稿、扩展 Markdown/动效及完整安全/几何/跨后台矩阵继续保留 P4/P7 待办。原生斜杠命令、生图及完整业务矩阵也沿迁移计划推进。

## 当前集中证据与失败历史

### 同步后当前源码与非 GUI 集中收敛

以下为已存在收据的静态对账，本次文档工作未运行验证。`N=$HOME/.cache/pion/gpui-migration/node`，`T=N/tmp`；Rust 根为 `$HOME/.cache/pion/gpui-migration/rust`。审计入口 `N/p4-final-audit-20261113/audit-handoff.md`，最新子代理交接另列。每项 qualification 仅签自身 source/artifact/owner；raw false、旧 v15b 及未知实例均保留。

| 当前证据（相对上述根） | 已核事实与限定范围 |
| --- | --- |
| `N/p4-canonical-harness-20261113/full-1794562094037929386/` | 383 files / 8142 tests 全通过；coverage producer0、lcov 已输出、extraUnhandled0，实际 wait/stdio 收口，source/SDK/Node/harness 前后相同。freeze 为同目录上级 `freeze-1794561271922235808.json`；内部 suite 数与文件数分开 |
| `N/p4-offline-supplement-20261113/supplement-1794565038611037088/` | node/web/test 三套 types 各0，native MJS 5 files /13 passed；真实 producer wait/stdio 与完整 freeze 一致，无第二轮 coverage |
| Rust 根下 `sync-p4-rust-0aza9btu/` | all-targets build0/test0，311 passed /7 ignored，source manifest 前后相同、producer wait/stdio 正面；outer owner rc 原 shell 未捕获，保留缺口 |
| canonical 前的 offline raw / failure-layers | dual module/Chai、Web Storage、unpatched SDK 与后续 69 mocks 失败各保原 scope；避免将 fixture/运行环境失败泛化为生产故障。private SDK copy 1279 文件、exact patch 两文件，internal deps 1783 只读；仅隔离副本，未改项目 `node_modules`、未安装 |
| `T/currentbuild-corrected-wv8j48zv/`、`T/p4-postpublication-sltmyxpi/` | 原 compile 成功；raw builder1 为 postcompile regex scanner 误读 Undici JSDoc import 目录。独立 qualification0：17 outputs syntax、325 direct imports、SQLite 临时事务、policy namespace one-claim、sourceExports load；前一 metadata false 保原位。此为限定 Node 产物资格，发行构建与动态依赖完整闭包仍保原门 |
| `T/p4-queue-delay-derived-build-vsd7_cn3/` | 测试辅助单批11 entries/17 outputs，补服务 sourceExports 仅供 fixtures；196 production inputs 与原构件相同，source/SDK/Node 相同。24 registry sources/39 consumer reachability、namespace identity/policy one-claim/syntax/SQLite 及新 producer/owner/supervisor 均0。与原产物各签自身范围 |
| `T/after-main-domain-QayDd342/` 的 `receipts/qualified-*`、`new-metadata/` | 精确 models/thinking/visibility、cap desired/applied、mode、private copy NACK、Usage31/false 已有限定正面；同 profile 新 Root 重读31/false→显式 true。defaultcold 42 providers/1599 models 两行分页，readonly 八方法成功且八业务域均拒，SDK/Auth/model0。runtime-only Store save/reopen 为 injected metadata，非 SDK/G1 authority；原 observational guard 未 dispatch、PID 复用等 driver false 各保原 scope；独立 qualified 正面保持单项 |
| `T/p4-min-real-fdwph2fp/` | 实际 Git status/stage/commit/create-delete worktree qualified，SDK0，所属 Root/children/FD 有真实 close。Session copy 已发布，但 effect.take 被 driver 普通 parser 拒绝、未派发，原 Session false 保留 |
| `T/after-main-effects-canonical-csx7l4xh/` | 实际 Workflow resume 为人工 seed interrupted 后恢复，非真实 crash；Reviewer callback EIO→failed 保 worker/error/candidate。原 cleanup/recreate 失败及旧 Git/Session owner/marker 未知保原位 |
| `T/wf-maintenance-ubhd8bmw/`、`T/wf-reviewer-cleanup-aeO9Jq12/` | 新 shell-allow 意图下 resume 清角色 worktrees 并记 cleanupCompletedAt；Reviewer Recreate 零追加 SDK、保原 worker/error/candidate。旧 cancel 误期望 cancelled 的 false 保留。独立 cleanup failed rev28→29、三个 role worktrees 实际 non-force 移除；未 merge candidate branch、warning 保留且无 cleanupCompletedAt，正确记录 partial，未 force 全清；新实例按各 close 收据限定 |
| `T/p4-session-effects-fresh-34noyej2/` | copy/fork/migrate dedicated take→select→空稿 apply→ACK、重复 ACK 拒，parent/header/full entries/held FD/ledger alias 正面。最后 post-migrate delete 实际 `operation-failed` 保 false；writer 已退休后的 API unavailable 为静态门分析，内部 precise throw 未捕获 |
| `T/p4-delete-cas-fresh-4l1mpk0x/` | 新 active-backend direct delete qualified：全部 writer FD 先于 unlink 收口→retained null/null 新稿→专用 take/select/load/input ACK→stable UUID/CAS0-rev1，stale CAS/重复 ACK 拒；Root2 重启重读 text/revision、SDK0，两 Root 按实际 close 收据。独立新证据保留上一行失败 |
| `T/p4-queue-delay-sourcebound-23a90j3r/` | checkpoint/steer/listener 三例实际原 gate held，settled 仍待该 pending，release 后单项 FIFO 恰一次，全部所属 SDK/Bridge/Store/Profile/owner 正面收口。仅同进程 direct composition、local faux；非纯 G1 或 GUI，独立物理 provider 内部完成仍属一般未知边界，无新增无限 G4 项 |
| `T/p4-subagent-sourcebound-jvxkwfa8/HANDOFF-current-subagent.md` | 当前 main first starting 最佳努力、无 reservation/ACK：真实 parent2/child6 faux callbacks、两 starting/两 completed，两个 child 实际 read/write 独立正确 bytes，exact root/run/source 正面；startup model0。fixture 误将 prompt gen0 与真实 agent_start 后 gen1 断言恒等，原 case false/exit1 保留；stale/foreign 负例、post-completion lease/pending 断言未执行。原 SDK143/四 FD 与 profile/root 收尾正面，外层 `owner-close.json` exit1 保留；source/artifact 不变，仅限定正面来源，未扩签 TTL expiry、GUI 父 inert、完整负例或非零 usage 去重。旧 source04 始终仅签旧快照 |

当前 narrow 生产修复已纳入上述完整 coverage：Bridge child-exit observer 接纳真实3/4 FD，原 stop/exit/stdio 屏障仍各司其职；ToolPermissionStore 注入 provider 的 ENOENT 拒绝并保守 deny 快照，真实配置文件 ENOENT 沿默认值，源修复后可显式恢复。八个 Store 共用 `settleJsonQueue`，普通已收口失败可显式 retry，`closeUnknown:true` 锁存原原因且无 unhandled；actual pending 持续占槽。Capability 发布后 guard 失效仍随 main 清 cache/unknown，后续显式重读，本轮保留该语义。

旧 wrong-guard 引起的 Core Git unknown、缺 owner/control 的 micro-observer、旧 v5/v13 等未知资源维持原 scope，未 kill/清 marker；旧 after-main-effects Git pending/Session 缺 stopped/Root-close 与 outer observer 亦保原未知，PID 缺席或复用均仅作观察；各新 qualified 实例仅由所属真实 close 证明收口，无全局“所有实例已释放”结论。GUI 继续暂停；八域交互、A/B/JPEG 目视恢复、混排/编号/Markdown 真 paint、子会话 inert、后台/几何等沿原固定门。Auth、公网/付费模型、生图、OS clipboard 实写按独立许可及 P5–P7 原阶段推进，G4 留待后续 UI 联合验收。

### 同步前历史收据

缓存根 `$HOME/.cache/pion/gpui-migration/node/tmp/`；下表简称 `final` 为 `p4-g4-final-cgZu6X8o/`，`gui` 为 `p4-g4-final-portal-9fd472ac-6beb-405e-b5e4-b0c42f07c809/`。既有失败日志原位保留，后续通过仅归所属快照与范围。

| 快照/路径 | 已核验事实与限制 |
| --- | --- |
| `final/offline-node-corrected-v14-final-433cf8d9-96a1-4e98-8c74-bc047983670a/` | 历史 Node 76 files / 1461 passed，两套 types 均 exit0；launcher 2 files / 6 passed 沿此前未变 scripts 收据。仅覆盖对应源码与断言，本次文档同步未执行验证 |
| `final/offline-rust-library-final-02bc3c1b-b874-42c2-9e77-427d54eb7f35/` | Rust all targets、305 passed / 7 ignored，source `47c…`、binary `b33e…`；无 actual GUI metadata 实测 |
| `final/newprocess/products-v15.json` | `publicationReady:true`，SHA256 `0ad2a906caf661421ba66722d7ac08555706ac741540b23ecfb851461156aa3d`；实际产物 `newproducts/acceptance-node-final-v15b/`，producer/owner/supervisor 均0且 stdio/FS closed，baseline 869 与 SDK 1279 前后相同。七入口、十 ESM 的 task/private publication WeakSet 共用 module；源码迁移已修自有 hardlink unlink 的 ctime，held target FD/inode/nlink/完整 bytes/stamp 核后才删源，子代理目录完整联合 catalog 与 runtime-only provider/id tuple；fullDeps 42637 继承原只读 seal 的正面证据，本轮未重 hash |
| 旧 v14 build owner / v15 preflight | v14 owner 未记录 return code，保持未观测；旧 v15 preflight 仅签自身检查范围，共同 source hash 相同仍独立于构建 exit0。新 v15b 正面收据与旧未知/失败并列保存 |
| `final/offline-history-final-fd05114e-0752-43c3-836a-9932c91f4de5/result.json` | Node/test 两套 types exit0，67 files / 1329 passed；source freeze 相等，产物/SDK manifest 已核。该离线批未运行 SDK、Git 业务或 GUI |
| `final/offline-gui-close-final-8c83c6d6-619a-4c55-9b9c-03d0caa49a5a/rust-result.json` | Rust build exit0，287 passed / 7 ignored，源码冻结前后相等；五文件关闭修复及静态复核未发现高置信问题，目视恢复另待验 |
| `final/process/execution-v3/`（actual G4 v3） | 只读八域、隔离 SDK/faux 权限/提问/任务/历史及进程草稿跨重启定向通过；范围限各实际驱动断言，完整 UI 矩阵仍待签收 |
| `final/process/execution-v{4,5,6}/`（actual G4） | v4 check-ignore 缺陷留下 partial/unknown，实例正常关闭；v5 删除 parser 已知关闭失败误 quarantine，侧进程 exit0、缺 stopped、marker 保留；v6 Git 写、hunk、create/delete 断言通过，history 的 Z 时钟失败、实例正常关闭。以上历史失败保留，G4 未通过；v1–v7 controller 的 dispatched=false 预检只记未派发，保各自原上下文 |
| `final/process/execution-v7/outcomes.json`、`runs/v7-04-git/wire-state.json` | actual 04 完整通过 stage/unstage/hunk/discard/commit/create/delete/history（严格 ISO Z 修复）；normal-close，stopped、exit0、全部 stdio 收口，markerAbsent；仅签合成仓库所属断言 |
| `final/process/execution-v7/failure.json`、`runs/v7-05-sessions/` | 05 copy 已通过；fork 选择首 user 的 before/excluded 分支为空，empty lazy branch accepted 后 child JSONL 缺失、filename/header ID 分离。原先“无 assistant 就 lazy”归因已修正：公开 SDK snapshot 含 user 时可 flush。共享发布源码已修，修后实际会话收据见下行；本行保原失败与原快照 |
| `final/process/execution-v9/` | 06 ordinary Verifier passed、Root0；07 草稿90项/12页、opaque cursor、旧 owner 与重启拒绝；08 坏 Draft/ledger 保原 hash，load 失败后 unbound save 拒绝，覆盖尚未进入真实已绑定 Store write 事务。09 十个 SDK role 的 plan/approve/implement/review/waive/merge/repair/cancel/cleanup 断言通过；旧 strict SDK0 检查因实际10 SDK exit143/四管道而失败，原 `qualificationPass:false` 保留 |
| `final/process/execution-workflows-v10/v19-sanitized-acceptance.json` | 三例 actual resume 使用合成中断，real crash 待验；显式 `workflow.recreateRole` 成功且零追加 SDK spawn，unique detached 拒绝并保路径。全部 Root0/profileAbsent；8个原 captured stopPromise→SDK143/四 FD 的强 source 链 qualified，仅签本批，旧09保持原强度 |
| `final/process/execution-session-v11/` | copy/fork 复用 SDK public FileSnapshot，实际图片 prefill、SDK header ID/parent ancestry/源 bytes preserved。runtime observer 旧5与 FD8 tail/custom Root 主进程源分层；revert 仅目标 SDK82 exit143/四 FD 正面，无关 SDK48/65保持运行；harness 强制全停失败仅归错误断言 |
| `final/process/execution-session-v15/`、`execution-session-v18/` | 实际 migration accepted、无 partial，源文件删除、目标同 ID/new cwd、完整 entries/images/model prefs 与 ledger aliases 正面。v18 effect take→realSelect→loadEmpty→RootInput→ACK 正面；一个正常 SDK PID 的两次 observations 保单进程计数。随后 argv guard 漏接合法 require 前缀的 harness 失败原位保留 |
| `final/process/execution-session-v19-delete/v19-sanitized-acceptance.json` | delete→retained new-draft null→take/select/apply/ACK→CAS0 revision1、stale CAS 拒绝完整正面；SDK exit/FD 先于 unlink，Root0/markerAbsent，无 workspace rollback |
| `final/process/execution-domains-v19/`（README/domain-outcomes/normalclose/supervisorfinal） | 一个 SDK、一次 faux call、费用0，两 Root 正常关闭。Models 实际 fake set/thinking（仅 off）、provider hide 保模型/登录，runtimeOnlyFake 联合菜单1600项可达保存；Capabilities 实际 readScopeID/Store/apply 同 backend、plan/YOLO expectedBackendId 正负及 confirmed 断言；Commands Nav G1 为 metadata，/copy 经 actual Conversation Send 私有 ALS→realLastAssistant→完整 UTF-8 SHA/64 KiB event→native ACK，结果 not-dispatched、typed RPC ok、not-sent/native-command/unavailable，未访问 OS clipboard。business-only copy 为 operation-failed 安全拒绝；Usage31/false 原 atomic Store→同 profile/SDK 根实际重启重读→显式 true，指定 UTC 窗口真实零值。另六组 compiled fake negative 独立记录；该批未覆盖真实 FIFO，新增限定 busy 收据见下行 |
| `final/newprocess/busy-fifo-02/evidence/{qualified-fifo-receipt,qualified-closure}.json` | 本机定向 busy FIFO qualified：精确 `G4 wait`/`req_12` 的 public prompt RPC 仅 acceptance；原 faux Promise 的源码 causal release→SDK settled→`req_30` abort RPC 完成后，真实来源 capability applied receipt 先于原 SDK 自动 FIFO `req_43` 一次。busy 保存 `read:false` 时 desired revision1/applied0，随后 applied1；第二 provider 经 `getCurrentTools(transcript)` 实际无 read。同一 SDK、2 faux calls/费用0、50对实际 RPC 全匹配；Root stopped/exit0/close0、SDK143/四 FD close、profileAbsent、pending0。原错误 assert（prompt RPC 必须晚于 provider release）、driver/supervisor exit1 及 publication 保留；release 日志结合原 Promise/settled 因果链，未伪造 Promise 完成时钟。活跃 checkpoint、steer、外部完成监听器延迟未覆盖，完整 UI/fullQueue/final G4 保待验 |
| `final/newprocess/busy-fifo-01/`、`subagent-source-20260716/`（source01）、`subagent-source-{02,03}/` | busy01 无 SDK，observer 本身保留、未 kill，未签 normal stop；source01 工具 BUILD 门、02 旧 context.tools、03 缺同目录 policy-client 的外部 fixture 失败保一行审计 |
| `final/newprocess/subagent-source-04/{qualified-source-receipt,qualified-closure,qualified-session-snapshot}.json` | 独立 qualified 仅签目标来源矩阵：Root1/SDK1、内存 child2/子进程0、faux requests4、费用0；真实批次 toolResult 成功，children/detail、错 parent/backend/旧 revision 拒绝及选择退休不取消原 batch 已核。sealed 原 factory 与实际 parent/session/SDK append source 有 bounded receipts；`modelRuntimeSame:false` 保原记录。物理 user 第5行 entry `81403465`、header `01a1c5e3-05c5-746f-b136-971b783a9c0c` 与 public SessionManager 一致；普通 message_end 持久化路径未发 user entry_appended，所见仅 custom metadata 事件，故原 observer assert/driver false 保留，未改原 case fullPass。原 nonce/inode 一次 graceful 后 Root stopped/exit0/close0、SDK143/FD0–3 closed、Root FD0–2 closed、profile markerAbsent、truepending[]。source04 仅修外部 fixture same-module policy forward + public `getCurrentTools(transcript)` 组合契约，无 production/SDK 修改。TTL 仅核有界剩余期限，未实测过期；GUI 父 inert、完整伪造来源矩阵待验；子工具继承 read/bash，未实际执行编码工具，无全工具禁写或非零费用去重实测结论。无 Auth/网络/OS clipboard write/收费实证；G4/#5 与 P5–P7 原门保持 |
| `coldcatalog-resolver-final-tJmJJgwB/results-default/default-installed.json`、`results-fixed/fixed.json`（同缓存根） | installed defaultResolver 与 explicit paths：空配置42 providers/1599 models，合成43/1600；两行 host pages822/823，membership exact、旧 owner 拒、最大1922 bytes、auth 尝试/reads0、forbidden calls0、invalid schema 拒绝。仅一次纯内存 Collection，未构造 ModelRuntime；source probe 为 host domain+encodeFrame，G1端到端另见 domains-v19。配对只读公共 library code root 与凭据/config root 分离 |
| `gui/GUIseal/first/` | 用户确认 Send 与项目内 picker PNG/JPEG；SDK exit143，strict allNode0=false。qualified receipt 仅保上述限定事实，整体验收未通过 |
| `gui/versionedreopencontroller/v3/reopen-save/` | 真实 session 草稿 15 UTF-16、revision27+3、单张 JPEG 389 B 已落盘；OwnerClosed 提前清 metadata IDs 导致 native barrier 挂起。business exit1240 / markerAbsent / SDK0，未获正常 native 退出 |
| 上述挂起实例的单独终止 | 用户明确授权后以 pidfd 对 native 一次 SIGTERM；native bwrap143 / diagnostic1，全部 stdio 正面收口、数据 hash 全部不变。记录为 authorized termination，保留原 normal-close 失败 |
| `gui/fixed-close-controller/restore-display/postcheck.json` | 修后 appExitCode=0、nodeActualExit0=true、stdioEofAndJoined=true、childAllStdioClosed=true、profileOwnerMarkerAbsent=true、authStillEmpty=true（auth={}）、runtimeStartNewBytes=0（SDK0）、noRejectedOperations=true；用户反馈直接退出、未目视 A/B 恢复，仅签本实例 normal close。用户明确“暂不重开，继续其他验收”，A/B 与 JPEG 目视恢复继续待验，本轮未启 GUI |

当前源码修复：check-ignore 仅精确白名单 argv 设置 `GIT_LITERAL_PATHSPECS=0`，readSuperproject 接纳合法空结果；known-closed failure 使用 scope-owned WeakMap 原对象收据，保原错误，unknown 继续 quarantine；历史时间严格采用 ISO Z 契约。关闭链保 metadata 至消费、撤权 epoch，依次 flush → IME finish → exact content/key/revision CAS freeze → actual owner close。上述均保所属源码及证据边界。

最新恢复窗口仅准入五种实际 Git metadata argv 与 JPEG；未开 Portal proxy、D-Bus、截图或远程输入，GPU 为软件 llvmpipe。controlledFileChooser proxy 的精确 onlyFileChooser 边界尚未满足，未启用；产品系统 picker 支持性继续独立评估，项目内 picker 已有实际 Ready/选图反馈。

## 源码集成记录（统一验证前快照）

以下保留统一验证前的源码接线记录；其中“未执行/待最后验证”描述当时快照，最新执行结论仅以上节及固定矩阵为准。

- 早期四路中止批次的部分 Git 修改保留并由父级静态整合；后续四路初批及两路跟进源码已完成。该进展仅为源码完成收据；新增 mock/Rust 回归均只编写、未执行。子代理 fetchfailed 的部分源码由父级保留复核。
- mode 仅读取已存在后台的内存元数据，变更仅作用于 captured active backend：plan/YOLO 经过实际 controlLease，YOLO 启用须 `confirmed:true` 二次确认。`NativeConversation` 的 externalMutation lane 串行模式变更与发送，YOLO 批准仅绑定实际 backendId，新 backend 默认关闭；外部变更先失效旧 mode cache，成功且原 scope 当前才登记正面 receipt；Root 仅将当前 `plan.set` 结果同步 Composer，保原 Entity、草稿、图片和阅读。
- `strictNativeHistoryReader.taskDisplay` 要求完整 branch/sourceRevision/leaf，通过原 sessionTasks 显示历史分支快照，读取无 SDK 启动；owned factory 的实际 manager/entry/data/branch receipt 经 FD3 私有缓存；历史恢复和只读查询保 unknown。append 成功后发布失败只失权，保原 SDK 结果，真实 publish 等待收口。选择退休只退所属 source，保 reader 的其他合法请求。
- session source 的 rename/forkPoints 核 existing active 或正面缓存后台；变更字段 epoch 来自私有 ConnectionOwner 与真实 Native.select incarnation，可选已接纳 peer viewEpoch 仅作关联。拒绝从 mutation 自报 epoch 推导批准；复制/分叉/撤销/删除/迁移及 private effects 已接原 core 与中央。take 保原 mutation context，再按新选择发布；Root 实际应用后 ACK。删除保 retained new-draft 空身份授权，迁移采用真实 destination；rename 仅识别自身实际 control Promise，invoke 前退休保未派发。
- `native-p4-auth{,-source}` 复用 Bridge canonicalProviderAuthService/UI，按原 operation/request 对象绑定全局 State。Root 常驻独立 Auth Entity，`target:null` 保全局身份，切会话/页签保请求；authState 仅读缓存、无 factory。显式 prepareAuth 才初始化明确 SDK 认证目录，实际点击涉及认证 root 读取，仍须单独授权。
- 原始 authState 留在 host，G1 仅投影 opaque link IDs；providerAuth 从普通 question.pending/resolve 过滤，以专用 receipt 解析。密钥遮罩、仅内存暂存，明确提交直接 resolve，日志/正文/普通提问均无该载荷。SDK/服务真实 Promise、取消、退休和 shutdown 继续持槽。
- 原生已接 `native-system-url.ts` 显式异步 OS helper：原 operation/link pre-dispatch guard、白名单环境、单 URL argv、无 shell/输出捕获，等待实际 child/全部 stdio。取消请求终止 helper，原 Promise 保持持槽；auth/workflow 控制 lane 独立。缺端口继续双端关闭 OAuth；真实认证/外链未执行。
- ProviderVisibilityStore.setEnabled 与 SubagentSettingsStore.set 新增 optional guard，贯穿 precommit；发布成功后内存保实际事实。整合与回归待最后统一门。选择过期后共享历史 reader 继续服务合法请求、原生可见性/子代理设置 precommit 保源等回归亦只写源码，未执行。
- JPEG 隔离 bytes-only worker 已从 Rust 最早入口、显式 executable、Node preview encoder 接至真实退出屏障。8-bit sequential/progressive/multi-scan 使用独立 entropy strict proof；输入 ≤8 MiB、边 ≤4096/16M pixels、≤256 scans、≤128M coefficient visits，派生 PNG ≤512 边/96 KiB，保 RLIMIT/量化表/EOI/EXIF 门。arithmetic/lossless/hierarchical/non-8-bit 及超预算输入 unsupported，色彩/decoder 子集限制保留，无普适 JPEG 承诺；原 Photon/SDK resize 风险路径维持隔离。
- Git 提交图复用现有 `getGitCommitTree` 的 refs/HEAD/shallow revision 与分页；原文本 `runGit` 补入所属 AsyncLocalStorage runner，避免绕过 native close 屏障；每次服务读取固定原 cwd，helper 改指其他根时在下一命令前拒绝。
- history 仅接纳原 helper 固定只读 argv；stdin 限定唯一同长度 SHA-1/SHA-256 tips、4 MiB 范围及固定 log/skip 参数。新 `CommandSpec.input` 等实际 write/end 回调、stdin close、child/stdio 和既有终止收口；其他命令保原忽略 stdin 行为。非空诊断、取消/超时/输入失败继续拒绝，不伪装 unborn。
- shallow/普通元数据 close 失败保留原 handle，经 cause 链进入 quarantine，原调用持续 pending，Bridge mutation 与策略执行租约随其持槽；常规文件打开增加 NONBLOCK。工作树删除仅凭私有当前事务集合豁免自身 busy/history 标记，实际 RPC/run/queue 仍守门。
- 已编写 scoped history/no-unapproved-argv/unknown-close 与 stdin 回调/close/EPIPE/budget 回归源码，**尚未执行**。当前仅检查静态 diff。

统一离线验证已产生上节限定收据；实际业务驱动与 GUI 另按各自许可及快照记录。真实认证/网络/模型收费、真实项目 Git 写及工作流副作用继续单独授权。

- 私有草稿已接 blob/atomic journal、load/bind/save/clear、opaque owner snapshot 的 metadata 预算分页；loadedTarget 隐藏保存、fresh bind 保当前稿、existing-session Send-clear 后 needsBind、WM 活窗口 flush/真实 owner barrier 与图片/引用 atomic restore 均已落盘。图片双击用 opaque actual IDs/frozen order 计算编号，并按 UTF-16 选区插入。
- workflow cleanup、failed reviewer/tester receipt-only 重建复用原 core，FD unknown 持原 Promise/资源；子会话常驻只读 Entity 与父 controls 的独立 readonly surface 保原 pending/RPC；pending 快跳/蓝点按实际 scope。
- 生图原 builtin receipt/SDK FD3 chunks→Bridge claim→private Store→Node 三方法→Root metadata/派生 preview/reference 已接；原图保持私有。远程资源 Root 真实 entry/branch/source/current typed preview/open 沿 strict DNS/public-IP pinned 服务，无 auth/cookies/redirect/raw-image 投影，仅 bounded PNG 与 success-method 特许 G1。每次明确点击创建 fresh service，前次实际 shutdown/pending 收口前拒新请求，无自动重试。
- Markdown 成熟 AST/highlighter cache 与原创 owned block/leaf 已接实际 StyledText prepaint/paint receipt，history/live 同序新后缀、earliest real tool IDs/expand gates 保身份；Node `_pionSdkToolEntry` 经实际 append/manager identity 接 `LiveToolReceipts`。`PION_NATIVE_REDUCED_MOTION` / `PION_NATIVE_FORCED_COLORS` 为显式开发配置，无系统探测承诺；缓存 `gpui_base` 为 Apache-2.0，原创 renderer 无复制其实现，许可/素材仍保发行门。

## 离线证据分层（上轮源码快照）

持久缓存根：`$HOME/.cache/pion/gpui-migration/`。

| 范围 | 上轮快照记录（本轮未重跑） |
| --- | --- |
| Rust | `rust/logs/p4-workbench-build.log` 构建通过；`rust/logs/p4-workbench-test.log` 合计 190 passed、2 ignored |
| Node 定向回归 | `node/logs/p4-batch-tests-final.log`：21 files、602 passed，含权限发布/IPC owner 修复；较早 17 文件 376 项保留原快照，不重复汇总 |
| Node/test types | `node/logs/p4-batch-types-node-final.log`、`p4-batch-types-test-final.log`，修复后两套 --noEmit 均 exit0；早期 current 日志保留 |
| 首轮失败与复验 | combined 首轮失败日志保存在 `node/logs/p4-current-*-first.log`；父级 guard 补逗号后完成 final 复验。子代理早期 `/tmp` 日志已复制到同缓存，单独保留原快照 |
| 实际进程与 GUI | `node/tmp/p4-gui-964e06oc/{postcheck,qualified-evidence}.json` 均 passed；GPU/窗口信息在 stderr.log，用户确认七页显式刷新、隔离设置保存及草稿保持，正常关闭 |
| 真实认证、远端模型、Git 提交/删除、验证/工作流执行 | 未授权、未执行 |

190 Rust / 602 Node 及 `p4-gui-964e06oc` 均为上轮快照收据，最新集中证据见上节。以上为定向离线结果，未执行全项目回归；mock、构建及 types 与真实桌面、实际服务、模型请求和账号收费兼容性分别记录。文档同步仅检查源码、既有日志及静态 diff，未重跑构建或测试。

## 隔离 metadata GUI 收据

- case：`node/tmp/p4-gui-964e06oc/`；全新 profile/SDK root、合成 A/B 会话及 unborn fixture Git 仓库，网络隔离、无原 HOME，runtime 入口为禁用 stub；未安装字体、下载或接入真实认证。
- 用户反馈仅采纳本轮明确步骤：七页刷新、工作台收放保草稿、本地设置/文件夹保存、正常关闭。无逐请求诊断流；每项显示成功以反馈及最终隔离 Store 为证。窗口缩窄为可选步骤，复杂几何/焦点、ABA 与异步异常继续独立矩阵。
- `profile/pion-subagents.json` 保存 `defaultThinkingLevel:max`，`pion-questions.json` 为 10 分钟，`pion-session-organization.json` revision1 含“P4检查”；合成 ledger/verification/workflow Store 产生各自文件，未启动执行。
- GUI exit0，stdout/stderr EOF 及 reader join，205 个已追踪元数据子进程均有 close/stdio destroyed 收据，profile marker 缺失；未独立采集业务 sidecar 自身退出码。SDK spawn0、禁用 stub 未调用，SDK 文件集和全部受控输入 hash 保持。
- 上轮本机仅 Linux Wayland/niri、RTX5090 Vulkan、scale1；P3 历史证据继续限原快照，P4/G4 全业务签收待后续。

## 后续门

1. 用户暂缓重开 GUI；A/B 草稿与 JPEG 目视恢复、八页完整交互及混合拖排保持 UI/G4 待验，现有 normal-close 收据仅签退出。
2. 当前同步后源码、离线/Node 构件与限定 headless 集中证据已收敛，v15b 保历史快照；本机定向 busy FIFO 与当前 direct composition 的 checkpoint/steer/listener 三 gate 已有限定正面，完整 UI、child readonly/几何、资源/生图私有链、Markdown paint/焦点及故障矩阵继续保原固定 P4/G4 门，局部 case 未扩签 fullQueue/final G4。旧失败/未知 marker（含 v5/v13 Core partial）保源，沿真实收口证据处理；无按 PID/年龄清除。各新 qualified 实例按所属真实 close 记账，旧未知实例保留；范围调整须明确决定。
3. 原认证/登录、真实模型与收费、网络及新业务副作用逐次准入；保持原 auth，无凭据复制/符号链接或付费回退。限定系统 FileChooser proxy 仍缺精确边界，项目内 picker 可继续按已许可范围验收。
4. 按[固定矩阵](../migration/gpui-p4-final-matrix.md)逐域签收后再更新 G4；P4 实现任务已完成，G4 验收单独跟踪。

本轮无安装、下载、依赖目录修改、commit 或 push。
