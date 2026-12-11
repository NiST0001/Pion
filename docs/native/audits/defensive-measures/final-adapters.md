# Node business adapter 最终复核

独占范围：`src/host/native/business/` 的 TS（排除 git.ts、git-source.ts、session*.ts、worktree-helper.ts），`src/shared/question-settings.ts` 和所属测试。未改 Bridge、系统 Store、其他 shared protocol、共享任务或文档。

## 父级即时联动

- **B17 成功写入的显示失败**：`types.ts::NativeBusinessWriteCompleted` 为 `{ operationCompleted: true }`，`publishNativeBusinessWrite` 只包围已成功写入后的读取/显示步骤。models、preferences、capabilities mode、verification 会在成功写后显示所属退休或刷新失败时返回该成功占位。外层 registry 仍回原 owner/target/intent 成功 envelope。请在 `native/gpui/src/business_wire.rs::BusinessPanelState::receive` / `business_workbench.rs::receive` 及 `settings/{models,capabilities,preferences}.rs::receive`、`workbench/verification.rs::receive`、`backend_models.rs::receive_event` 的结果采用处接此通用成功占位：结束本次请求，保现有显示，按现有明确刷新动作读取；省去 payload schema 错误或写入失败提示。该占位无自动重发，无实际值伪造。
- **D09**：`models.ts::page` 已移除 32 行上限，按当前完整 snapshot 剩余数组长度试页，实际 G1 response 超过 1 MiB 时减半。`types.ts::nativeBusinessPageFits` 共用于 Models、Plugins、Preferences，省去各自小额度。`NATIVE_P4_MODELS_PAGE_SIZE` 仍有协议/Rust消费者，请父级取消 `pageSize <=32`、`models/providers/subagentModels <=32` 等接受限制，保原 snapshot/offset/tuple。
- **D10**：`question-settings.ts` 去产品 300 分钟上限，保 Node/SDK signed-32-bit timer 真实范围 `QUESTION_TIMEOUT_MAX_MS=0x7fffffff`（正整数分钟最多 floor(max/60000)）。请同步 protocol/Rust 提问表单。`shared/subagents.ts::SUBAGENT_LIMITS/validateSubagentSettings` 与 Rust 表单归父级：maxParallel/maxTurns/maxResultChars 的人为上限需移除，timeout 同真实 timer；保用户明确配置与 SDK thinking 支持档位。adapter 已删二次 Store 预读和严格相等回显。
- **D10 字段**：`native-p4-models.ts::nativeModelText/nativeModelDisplayName/parseNativeP4ModelsArgs`、`native-p4-auth.ts`、`native-p5-plugins.ts`、`native-p4-tasks.ts`、`native-p4-commands.ts` 等协议仍归父级移除字段/数组软件小门。adapter 已去本地 label/provider/auth/link/challenge、插件分页/来源长度、任务条目/工具/运行窗口和命令文本/changelog小门。原完整字符串与 tuple 直接保留。
- **Store 交接**：`src/main/question-settings.ts` 仍导入 `QUESTION_SETTINGS_MAX_BYTES=4096` 作 Buffer.alloc，上限删除须在该 Store 改为普通 readFile 后移除该常量；请勿仅将常量设 Infinity。该 Store `set` 在 `writeAtomicJson` 后的 `current()` 仍可能误报已成功发布，归 Store owner 联动。Models 注入 `setSubagentSettings/setProviderVisible/addProvider`、Preferences `setTheme/patchPreferences`、Usage 注入写口若内部成功后抛 guard，adapter 无真实成功凭证；父级仍需去这些注入口/Store的发布后拒绝。
- **E01 冷目录**：`model-catalog.ts` 已退出 `checkSdkCatalog` hash/version 扫描，直接载入固定根的三个实际 metadata 模块，保所用 exports 支持检查。`sdk-catalog-pins.mjs/.d.mts` 本轮未改（TS源独占范围外的mjs仍供候选/脚本），父级核其他启动消费者即可。

- **Tasks 底层余门**：adapter 去 `limit:100`、`slice(0,50)` 和每 run 200 tools；`RunStore.list` 仍有 `query.limit ??20`／100 clamp，`AgentBridge.getRunTelemetry`／`getScopedRuns` 调用归父级消除此底层窗口，避免 adapter 完整请求仍被默认裁剪。
- **Commands 协议/来源余门**：adapter 的 stats/help/changelog/navigation 读取可与真实写并行；`registry.ts::commandRead` 按原 rawSlash 分 lane。`createNativeP4CommandSource` 已去全 source pending.size 门，`/session` 与无参 `/name` 退出 `withSessionOperation` 和 idle 预读门；`Bridge.prepareNativeCommandLease/getSessionCommandInfo/getPiChangelog` 内部若仍有显示小额度或额外读忙门，归 Bridge owner。

## 逐 ID 结果

已完整阅读 inventory 的 A01–F06 与 cleanup-status，逐项归到本独占源；其余实现由所属父级/兄弟分工负责。

| ID | 本范围结果与依据 |
|---|---|
| B17 | Registry 已按真实读取 operation、当前 target 与纯命令类别拆读取槽；写按 theme/display/session、question/policy-trust、visibility/subagents、插件 manager 与 captured terminal resource 拆槽。Capabilities 本地单 mutation 改同样的 lane Map。纯读继续拒旧发布，已成功写保原成功 envelope；SDK/Store 写后 guard/refresh 失败回通用成功占位。真实 Promise 仍保留至 settle，零自动重发。 |
| C08 / A33 | Auth 无 opener 登录前置和二次启用/登出确认；prepare→begin 为一次明确动作沿原 source 接续。去本地 provider regex/4096 项、challenge/options 总量、title/placeholder截断、8 links、8 KiB URL、16K reply 小门。原 operation/challenge/link/device 原对象、secret 专用 resolver 与 actual/opening Promise 保留。Auth Source 仅复用真实 Bridge binding，无凭据复制或普通问答通道。 |
| C17 / A25 | 插件 prepare 直接 install/uninstall，旧 apply 仅兼容拒绝旧 ticket；未恢复第二次确认。已 settle 错误局部 failed、真实 manager Promise 保 mutation。成功后的资源通知/installed 刷新失败只作 warning，保成功事实。去本地 source/label/snapshotId长度、展示文本截断和 28 KiB页小门，改实际 G1 frame。cache-only 打开、明确联网 refresh、原 scope/package normalization 和 host-held link仍保。 |
| D09 / B10 | 退出32页长；按实际 frame分块，保持同 snapshot、provider/model索引和原 provider/id/transport，完整 SDK支持列表供精确命令。SDK setModel/setThinking 无预读，成功后读取实际 SDK值。独立catalog/provider/subagent settings读并行；删除provider visibility availability预读、subagent setter前重复get和严格相等回显，Store实际merge负责坏源。默认模型精确tuple可用性与实际SDK档位保留，无静默替换。 |
| D10 | 本地字段/条目小门已清；Question支持300以外的正整数分钟/null，最大值仅取真实Node/SDK计时器。去widget行长、nonce/toolCallId长度门，保schema、原身份与真实timeout格式。Subagent产品上限与provider/model/auth/plugin协议值域交父级精确接口，adapter已去额外硬编码门。 |
| D11 / B17 | Terminal 退休后仍返回已成功open/close/write/resize事实；读取仍核显示owner。去16份replay软件淘汰；每个实际terminal的cursor/sequence和原PTY Promise保留，实际G1输出分块参数仍随协议父级联动。 |
| D12 | Auth本地8KiB URL门与插件open完成后的重复display guard已去；原明确打开动作、receipt归属及既有URL scheme/link kind保留。系统helper与shared external-link的其余链归其他owner。 |
| A11–A13 / C13–C14 | Usage完整聚合不裁数组，成功设置保持collector一致；初始化已收口失败清本地rejected promise，后续明确initialize可重读，无自动重试。Preferences原子Store、theme dirty/IME全未改。Verification成功start/cancel/policy/repair的显示退休保成功，真实waitForRun仍等原Promise。底层坏源与原子发布归原Store。 |
| C04 / C05 / C06 / C18 / C19 | Capabilities保deny/plan/ceiling/trust、captured mode backend和原permission执行来源，未增加授权、默认模型替换或secret通道。Tasks保真实scope/sourceRevision/leaf/user/child来源关联，仅去标题/描述、tools与runs额外裁剪。 |
| C10 / C15 / C16 | Destinations去额外realpath/lstat/inode重复目录证明，保ProjectStore membership与真实registered worktree归属。`worktrees.ts`、`worktree-source.ts`的原helper、实际FS/child/stdio receipt与写前原权限owner保持；git.ts/git-source.ts/session*.ts/worktree-helper.ts未编辑，具体Git写条件交其owner。 |
| E01 / C07 | Cold ModelCatalog退出固定hash/version扫描、8MiB读门、before/after stamp及close reject→Promise<never>。普通公开包定位用readFile；固定宿主library/profile根和实际metadata exports保留。读取SDK正常metadata属性，保SDK模型多重项及冻结当前DTO；退出额外accessor拒绝/重复ID拒绝，无Runtime/Auth factory启动。候选pins工具和发行校验未改。 |
| A01–A24、A26–A32、A34–A35、B01–B16、C01–C03、C09、C11–C12、C20、D01–D08、D13–D17、E02–E08、F01–F06 | 已对照103组索引核所属；本独占源内的交叉效果按上行处理，其余原实现和待验项由对应owner继续，不以本报告替代其整链完成证据。无ComputerUse替代入口。 |

## 源与测试范围

编辑源：`auth.ts`、`capabilities.ts`、`command-source.ts`、`commands.ts`、`destinations.ts`、`model-catalog.ts`、`models.ts`、`plugins.ts`、`preferences.ts`、`registry.ts`、`tasks.ts`、`terminal.ts`、`types.ts`、`usage.ts`、`verification.ts`、`src/shared/question-settings.ts`。`auth-source.ts`、`worktree-source.ts`、`worktrees.ts`、`sdk-catalog-pins.d.mts`复核后保原接口/资源所属，未编辑。

测试补齐/同步：`native-final-adapters.test.ts`（新增）、`native-p4-models.test.ts`、`native-p4-capabilities.test.ts`、`native-p4-commands.test.ts`、`native-p5-plugins.test.ts`、`native-p4-verification.test.ts`、`native-model-catalog.test.ts`、`native-model-catalog-paths.test.ts`、`native-preferences.test.ts`、`native-p4-usage.test.ts`、`settings/question-settings.test.ts`。原临时文件/实际Store fixture测试只改预期，未运行。

## 已执行验证

- 纯mock五文件定向回归：`native-final-adapters`、`native-p4-commands`、`native-p4-capabilities`、`native-p5-plugins`、`native-p4-verification`，55项通过。
- Models仅用 `-t` 选择纯mock的分页/原tuple/成功事实/真实pending/Store merge分支：10项通过，37项跳过。后续父级正在清共享display门时曾暴露旧32行测试期待，已按实际G1 frame同步并重新通过。
- 最终重复同一纯mock范围：55项及10项继续通过；所属源与全部所改测试的 `git diff --check` 通过。
- 未执行类型检查、build、完整suite、真实SDK/Auth/CLI/网络/费用/用户资料/Git写/GUI。未提交或修改共享任务/AGENTS/feature-contracts等文档。
