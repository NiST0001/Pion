# 第二批共享协议与设置 Store 接线

已读 `final-adapters.md`、`final-node-io.md`、AGENTS 与功能约束相关章节。仅编辑本次指定 shared/protocol、五个 main Store 文件、`host/policy-client.ts` 和新增纯 mock 单测；保留进入本批前各文件已有改动。未编辑 `desktop-protocol/agent.ts`、两处 image-generation 源、共享台账、AGENTS 或任务。

## 本域落地

- **D01/D08**：共享 JSON 接受实际 G1 1 MiB UTF-8 帧，旧 16/32/96/192/256 KiB 参数提示退出额外拒门；保 JSON、重复键、safe integer 和原路由字段。删除 8 层/4096 节点软件限制。私有 text upload 重组后的 conversation.send/drafts.save 及完整 clipboard apply 以实际重组字节解析；原 G1 frame 限制仍归 transport。文本 append 去 32 KiB 单字段门，保 Unicode、opaque ID、sequence 和 target。
- **D03/D04**：attachment/reference/history/generated/queue/workspace/display 等协议去路径、身份、正文、数组和页长小额限制；旧 attachment 32/8/24 MiB、reference 32/8组/1/3/24 MiB、user image 4/96 KiB 的无生产消费者配额导出删除。reference preview 退出 8 KiB 裁切额度，沿完整响应传输。Tool images 遍历全部 content 并保 partIndex，去 4 张/128 部件/96 KiB/512 源尺寸及 4096 PNG/JPEG段数软件门；512 仅保既有缩略生成目标，PNG/JPEG 格式识别和真实字节结构保持。remote URL 只作 HTTP(S) URL 语法检查，移除路径/域名/凭据/文本正则小门；原明确动作和 host owner 保持。
- **D09/D10**：model/provider/auth/plugin/task 等字段和数组小门退出，模型与插件接受明确的大页请求，host 按实际 frame 试页；原 tuple/snapshot/offset 顺序保持。subagent maxParallel/maxTurns/maxResultChars 保正安全整数，timeoutMinutes 仅保真实 signed-32-bit Node timer；默认 3/10/24/16000 保持。Question protocol 复用共享真实 timer 校验，支持 300 以上整数分钟/null。自定义模型 context/output 配置保正安全整数及原字段关联，删除产品上下限。
- **D11**：terminal write 去 16 KiB 输入门和 500 行列产品上限；VT 大小保正安全整数。输出目标按 G1 最坏 JSON 转义估算，原 cursor/sequence/完整 suffix 保持。
- **C18**：policy image chunk 从 6 KiB 改为 actual G1 base64 envelope 适配大小；transfer 总量只保安全整数基础，task snapshot 去 2048 行及标题/描述小门。policy-client 保 actual input WeakMap、digest、toolCallId/name/cwd 单次关联，去 permission summary/detail 展示截断；codemode/风险的 canRemember 与 deny/ask/plan/ceiling/逐次费用授权链保持。当前 tree 无 `policy-runtime*.mjs` 文件，实际 runtime channel 仍在 `host/policy-pipe.ts`，该文件按分工保持原样。
- **B17/C13**：Question Store 从 4096 Buffer.alloc 改普通 readFile，去五秒 host 等待期限，get 每次明确读取、坏源保留；Question/Subagent/Visibility 保存合回未知字段，并删原子发布成功后的再次 guard。Visibility 去 64 KiB、256 providers 和 ID 长度小门，明确 load 始终重读（含 ENOENT 回默认）；真实 FS 队尾、发布前 owner 和 shutdown 保持。
- **Tasks/RunStore**：`list()` 无 limit 返回完整匹配集合，明确 limit 只筛选；删除 250 条终态持久化裁剪。原排序、metrics 筛选、实际 pending 与 usage receipt replay floor 缓存保持。ProviderAuthService 可用模型目录去 4096 项拒门；未调用真实 SDK/Auth。
- **Git/诊断**：shared Git 输入去 200 paths、120 lines、32/64 KiB body 小门，保原真实 preview/patch digest/目标确认字段。旧 adapter 依赖的 file/line/body 常量回到 JS 安全索引基础，完整响应沿本轮 owned chunk transport；diagnostics 的 6 条产品裁剪同步退出，原 stderr 白名单保持。

## 父级跨模块精确接线

1. **明确范围外的 Question fallback**：`src/main/agent/ask-user.ts:24–31` 仍导入 `QUESTION_SETTINGS_MAX_BYTES` 并 Buffer.alloc/read，`src/shared/question-settings.ts` 的 4096 导出仍供它使用。这两文件未获本批编辑权。需该 owner 改普通 readFile，再删该旧常量；本批 `main/question-settings.ts` 已完整改读法，勿将 4096 直接改成 Infinity/巨大 Buffer。
2. **明确范围外的 reading Store**：`src/host/native/conversation/reading-store.ts:82–92` 仍以 `NATIVE_READING_LIMITS.fileBytes` 做 stat/Buffer.alloc 1 MiB 拒门。本批 reading parser 已删文件长度/records/nodes/depth小门，request 仍取 G1；为保现有 allocator，`fileBytes` 暂保原值，需该 owner 改普通 readFile 后清旧字段。该处为剩余真实调用门，单改常量会造成巨量分配。
3. **Bridge caller**：当前 `agent-bridge.ts::getRunTelemetry` 仍 `Math.max(query.limit ??50,50)`；`getScopedRuns` 仍传 limit50。另有运行 tools80 和 question/title/options 等局部裁切。RunStore 已放开；这些 Bridge 调用方归父级，最新一条查找的显式 limit1 仍是功能筛选。
4. **Rust**：消费 model pageSize≤32、models/providers≤32、subagents 100/1000/32000、Question300、terminal16 KiB/500、clipboard64 KiB、reference preview8 KiB 以及 MCP128 等旧数字的 wire/UI 接受门需由 Rust owner 对齐。Shared 保原字段与顺序，真实 G1/ABI/数学基础继续执行。
5. **同名路径**：本 tree 没有 `src/shared/generated-images.ts`/`remote-resources.ts`；其实际请求 schema 是本批已改的 `desktop-protocol/native-generated-images.ts` 和 `native-remote-resources.ts`。`src/shared/native-generated-images.ts` 只有 DTO 与未使用的 `{entries:8,retainedBytes:32MiB}` 旧导出，处于本批明示独占文件列表之外，留父级删除。用户明确生图请求型号/尺寸/质量/参考参数均未编辑。
6. **原测试 fixture 迁移**：本批删除的配额导出仅剩旧测试引用，无生产引用：`tests/unit/shared/desktop-handshake.test.ts`；`tests/unit/agent/{mcp-status,mcp-status-observer,mcp-status-bridge}.test.ts`；`tests/unit/host/native/{native-text-references,native-attachments,native-draft-store}.test.ts`。这些旧测试应改为独立 fixture 大小并断言完整接纳；勿为旧拒门断言恢复生产配额。`NATIVE_REFERENCE_LIMITS`、`NATIVE_CHANGELOG_MAX_BYTES` 已无生产引用并删除。旧 tests 中 `NATIVE_GIT_*`/`NATIVE_DIAGNOSTICS_LIMIT` 若以生产最大值分配 fixture，也需替换为小本地 fixture。此处仅静态盘点，未执行这些旧集合。
7. `src/host/policy-pipe.ts` 已沿前批实际 G1 1 MiB、原 execute lease 与参数权限运行；本批只共享 chunk/transfer/task DTO 与 policy-client。4096 图像尺寸仍来自原生图请求格式，对用户明确生图规格保持原样。

## 实际验证

新增 `tests/unit/host/native/native-integration-shared.test.ts`，12 项纯 mock/内存 fixture 通过：实际 UTF-8 frame、5000 metadata rows、长 identity/大页、真实 timer、大于 1 MiB 的私有重组文字、300 MCP servers/3000 tasks、policy chunk 实际 envelope、8 张工具图片原位置、300 条 RunStore create/list/明确limit、actual permission input 单次关联、三类 Store 发布后退休成功/未知字段/明确重读。RunStore 文件写定时器已在实例 fixture 上替换为 mock；fs 与原子发布全 mock。

一次新增测试误写不存在的 `upsert`，已改用实际 `create` 并复跑全部 12 项通过。最终指定源码和新增测试 `git diff --check` 通过。未执行类型检查、build、全仓 suite、真实 SDK/Auth/网络/模型/系统 helper/用户资料/GUI；未安装、提交或发布。旧导出测试迁移与上述范围外实际调用门仍需父级接齐，此报告保留精确位置。
