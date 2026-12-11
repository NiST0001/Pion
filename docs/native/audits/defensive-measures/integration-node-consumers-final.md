# Node consumers 最终联动

已读 `final-c-d-recheck.md` 首节及 `/tmp/pion-defense-complete/types-fourth.log` 的 18 条源错误，修改前检查 git 状态并保留其他改动。独占分配的 main 消费者及对应测试；无共享文档／任务／再委派改动。

## owned 实际余链清零

- `subagents.ts`：删已退休 `SUBAGENT_LIMITS` import、schema／execute 的固定 100 并发门、名称／任务／模型文本长度门、设置读取5秒 host deadline；完整模型目录提示，删4096／64项／7800字节提示额度；完整批次摘要，删2048字和16KiB旧注释；父级用户上下文完整继承，删末4条／24000字；错误结果只按用户配置的 `maxResultChars`；usage entry 去重持有整个真实子生命周期，删4096 ID淘汰。用户 `maxParallel/maxTurns/maxResultChars/timeoutMinutes` 原样执行。父级 builtin、plan、active tools、before/afterToolCall、deny及真实 abort／dispose／usage owner 保留。
- `subagent-session-observer.ts`：删256 child slots准入、200 rows／8192字段／64KiB聚合／128KiB packet截断与拒门；完整原始文字及名称；真实 parent manager/UI/source 身份、revision、状态和真实 finish保持。仅公开文字／思考／工具文字，原始 SDK 结构、图片、args 和 usage 仍留执行域。
- `subagent-session-store.ts`：删共享 MAX imports、所有行／文本／包／记录／backend数量拒门，接纳扩展字段而只复制实际显示 DTO；来源 receipt、parent/backend/runtime/cwd/path/revision 仍核实，终态 TTL／来源生命周期保留。
- `capability-policy.ts`：删256KiB回执预算、1024 items／64 notices／字段截断、4096 discoveredSkills截断；公开元数据完整传递。真实 capability ID、core builtin 来源、defaultTools、plan和执行ceiling保留。
- `capability-state.ts`：删已退休 MAX import、commands4096／items1024／notices65／description及元数据长度拒门、catalogue1024截断；删除无写入的 `quarantined` 字段及唯一读点。真实 source／client／cwd／path／revision／runtime采用门保留。
- `native-diagnostics.ts`：删已退休 limit import、8192尾部输入及分类数量截断；完整遍历实际 stderr，仍只输出已知分类。
- `image-generation.ts`：删已退休预览字节／base64额度、SDK resize.maxBytes、重复预览 PNG/base64证明；512仅为生成目标。预览固定10秒／15秒 host小门退出，显式 `previewTimeoutMs` 仍执行，原请求 abort/timeout与真实 decoder single-slot 收尾保持。用户请求 model／size／quality／reference数量及字节参数、认证及生成 transport、完整生成 PNG 的注入快照验证、新PNG no-replace保存语义原样保留；零生成执行。
- `tool-permissions.ts`：删生成 gate 的固定120秒、checkpoint30秒 host deadline与导出，选择只带真实父级/SDK signal；取消／未知回答继续拒绝，逐次 codemode费用披露及 forced allow-once、deny／ask／policy／checkpoint原逻辑保留。权限说明完整输出，删2400／180／120文本截断；worktree metadata读取删4096软件门并按实际size分配。
- `types.ts`：`PendingToolPermission.timeout` 改 optional，仅真实明确 deadline才持timer。
- `agent-bridge/session-source.ts`：删除两个必需 noop callback参数及全部内部 `assertNotQuarantined` 调用。真实 `assertSourceCurrent`、pending stat与SDK manager缓存生命周期保持。

定向源码反查：owned 文件中的 `SUBAGENT_LIMITS`／`SUBAGENT_SESSION_MAX*`／`CAPABILITY_RUNTIME_MAX_CHARS`／`MAX_TOOL_IMAGE_BYTES`／`MAX_TOOL_IMAGE_BASE64_LENGTH`／设置5秒deadline／`quarantined`／固定gate timer／clip截断均零命中。保留生成请求自身显式参数契约、数学safe integer和真实SDK/路径身份规则。

## 父级独占 Bridge 同步的精确接缝

1. `openCachedSessionManager(sessionPath, managers, signatures)` 删除第四个 noop callback。
2. `openCurrentSessionSource(sessionPath, managers, signatures, stats, assertSourceCurrent?)` 删除第五个 noop callback，原第六个真实 owner guard前移为第五个。
3. `src/main/tool-permissions.ts` 已删除 `TOOL_PERMISSION_TIMEOUT_MS`。Bridge删import、权限请求固定 `timeoutAt`、120s timer及普通SDK UI请求120s clamp；明确携带的真实deadline继续沿所属请求执行，无该字段时无host timer。相关位置当前约97、1715–1721、1902–1903、4807、4818行。

## 共享实际消费者接缝（父级所有权）

`src/shared/capability-item.ts::parseCapabilityItem` 仍用name/label128、description1024、reason256与control字符拒门。owned `capability-state.ts` 复用该helper；共享owner应删除软件字段长度／原文本字符门，保真实CapabilityItem类型与tool/resource ID身份关系。owned `capability-policy.ts` 已完整传递公开元数据。此处未擅改共享文件，未将这条共享余链写成已清零。

## 实际验证

- 两份纯内存子会话测试：`subagent-session-observer.test.ts`、`subagent-session-store.test.ts`：54 passed。全包、长字段、超旧记录数量完整接纳，来源与TTL回归通过。其后补的名称含NUL完整传递断言仅静态复核。
- `tool-permission-policy.test.ts` 仅选择mock gate的checkpoint／ask／拒绝回答6项：6 passed，173 skipped。该harness自行求值materialized extension，所有文件、UI和工具execute均mock，无SDK／网络／图片操作。
- 新增 `node-consumers-final.test.ts`：2 passed；SDK入口全mock，覆盖用户102并发完整摘要／103拒绝遵守用户限制，以及4100完整模型目录提示。零SDK runtime。
- 既有 `subagents.test.ts`、`subagent-runner.test.ts`、`capability-policy.test.ts`、`image-generation.test.ts` 只同步旧截断／额度imports与断言，未运行；尤其未运行图片／SDK／Auth套件。
- 上述owned源码及修改的已有测试 `git diff --check`通过；复核AGENTS当前约束。未运行类型检查、build、全仓测试、真实SDK runtime／Auth／网络／图片／费用／GUI／profile。

本报告只签本次owned消费者及mock验证；103组总账与其他owner余链由父级集中整合。
