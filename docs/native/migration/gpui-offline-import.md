# GPUI 显式离线导入（#68）

这是独立维护命令，正常启动、设置页及安装流程均不会触发导入，也不会发现默认 profile。导出或导入前须退出涉及源和目标的客户端、辅助进程及其他写入者（含账本采集所读取会话的写入者），并保持停止直到操作完成。请选择已有私有父目录下尚不存在的独立目标，不要先启动候选客户端或创建目标目录。

## 入口

- **开发工作树**：用已有本地 esbuild 只构建迁移 adapter（运行于仓库根；`--outfile` 指向自有临时目录里的新文件）：
  ```sh
  tmp=$(mktemp -d)
  node_modules/.bin/esbuild src/host/native-data-migration-entry.ts --bundle --platform=node --format=esm --packages=external --outfile="$tmp/data-migration.mjs"
  node scripts/native-data-migration.mjs --help
  ```
  使用 `$tmp/data-migration.mjs` 作为下文的 `ADAPTER`。
- **原生候选构件**：使用可信同版本的 `scripts/native-data-migration.mjs`（它是独立文件，可从该版本源码取出）及候选自带的 Node 和 `<候选根>/service/data-migration.mjs`。保留 `service/` 的全部共享块及相对布局；无需启动窗口或 sidecar。候选本身须沿[既有构件检查流程](../history/gpui-p7-packaging.md)核验。本命令会直接加载显式指定的本地 ESM，只接受可信构件路径，绝不从 bundle 解析代码位置。

以下以 `node /absolute/native-data-migration.mjs --adapter-module "$ADAPTER" < intent.json` 为例。把脚本与 adapter 路径换成实际路径。每次调用只接收一个 JSON intent，输出一个 JSON 回执。所有 profile/bundle 路径须为规范化绝对路径，彼此分离，无符号链接别名；请使用支持独占目录创建、硬链接和目录同步的私有本地文件系统。

## 导出 → 预览 → 执行 → 核验

1. **选择域并导出。** 新建私有 bundle 路径。只填你明确选择的应用配置文件（[允许名单](../history/gpui-p7-data-migration.md#文件schema-与预算)；本流程排除 usage ledger）。Electron 会话设置页的迁移快照面板已移除。如有此前保存的可信显示快照，可选将其 JSON 对象作为 `rendererSnapshot` 字段放入 export intent，以迁移其中的布局、阅读位置、收藏、排序和显示偏好；没有快照就省略该字段，继续迁移所选配置文件。已有 bundle 可直接进入只读预览，无需重新导出。普通会话 HTML/JSONL 导出保持原样。
   ```json
   {"operation":"export","requestId":"export_1","sourceProfile":"/explicit/old-profile","bundlePath":"/explicit/exports/data.json","files":["pion-theme.json","pion-questions.json"]}
   ```
   只使用可信导出，妥善保管 bundle 与目标内的精确备份。允许域的原始 JSON（含未知扩展字段）按契约保留；请勿将凭据或会话正文手工塞入这些字段。
2. **只读预览。** 输出列出源、目标、bundle、排除范围及各计划写入域（名称、字节数和 SHA-256）。预览不建目标、不取写者标记，故预览成功后仍要复核实际准入。域集合由明确选择的 bundle 决定；修改选择请重新导出并预览。
   ```json
   {"operation":"plan-import","requestId":"import_1","sourceProfile":"/explicit/old-profile","bundlePath":"/explicit/exports/data.json","targetProfile":"/explicit/isolated/native-profile"}
   ```
3. **确认执行。** 核对路径和域后保留相同字段，将 `operation` 改为 `import`，新增 `"confirmPlanSha256":"<从已审阅计划复制完整 planSha256>"`。执行持实际参与式 ProfileWriter 复核当前源内容、目录身份、bundle 和投影。计划变化须重审，已有目标（含空目录）拒绝。接受后独占建目标，逐域无覆盖发布并记录实际 sync/close 回执。源配置与 bundle 不写回；源仅短暂持有参与式 marker。SDK 会话、凭据、包配置、Chromium 存储及 usage ledger 留源。本入口禁用 ledger capture，因原 owner 捕获可能修改原账本；[独立 capture 机制](../history/gpui-p7-data-migration.md#账本sdk-与排除)仍留在受信维护组合，旧 CLI 的显式 capture flags 仅用于导出。
4. **重新启动命令后核验。** 使用相同路径与导入 `requestId`，改 `operation` 为 `inspect` 并去掉确认字段。检查 `manifest.error`、`resourceState` 和各域的 `observed`。`inspect` 成功只表示读到了核验结果。部分发布、失读或关闭未知时保留两端和 marker，停止采用目标；本命令没有清锁、合并、续作、删除或自动重试。

**回退**：让新目标的参与 writer 实际退出，再显式回到仍保留原 profile 的旧客户端，保持新目标与所有收据。不自动切换默认客户端，也不共享 SDK 会话根。参与式锁只约束遵守协议的进程；逐文件校验仅核对各文件，无法证明正在使用的 profile 具有一致快照。只读预览和核验也不提供进程退出凭证。

## 本次隔离证据

`node --test tests/native/native-data-migration*.test.mjs` 在 Linux 使用实际 `mkdtemp` 文件系统及既有候选单批 ESM 构建，在独立 Node 进程执行导出、只读计划、已确认导入与进程退出后的回执核验。验证了计划/源变化拒绝、现存空目标及重复导入拒绝、原文件与 bundle 字节、排除文件未发布、另一个进程持原 ProfileWriter 时拒绝且保留 marker。回退演练关闭临时目标 writer 后在新进程重新取得原 profile writer，并核对两端文件未被回写或删除。仅合成文件与临时 HOME；未启动真实客户端、访问真实 profile、认证或外部服务。实际 GUI 显示采用、真实客户端回退及最终平台/发行仍沿 G7 单独验收。
