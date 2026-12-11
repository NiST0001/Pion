# 已退出列表运行链的 Token 二次补齐清理

## 源码范围

- `session-list-cache.ts` 移除第五参 `SessionListTokenTotals`、补齐 queue、activeTotals、source proof、publish 与各目录 Token pending。列表只缓存实际 load 已返回的元数据，直接保留已知 Token（含 0）和未知值。
- 保留元数据 TTL、规范 cwd 的共享 pending、只淘汰 idle 的 LRU、真实软／硬失效及 `drain()` 等实际扫描结束。
- 删除已无生产调用的 `session-token-cache.ts` 及专门 `session-token-cache.test.ts`。原实现和收据归 Git 历史。
- `session-list-cache.test.ts` 保留真正元数据缓存回归，增加同次 load 的已知／零／未知 Token 保值且零二次读取，以及 idle 淘汰和实际扫描 drain 回归。
- 首轮死路径删除未修改 Bridge、Discovery、TokenTotal、共享 projection、权限与去重账本。接续测试改动见下节，生产清理由各自所属记录说明。

## 首轮验证（接缝修复前）

- `vitest run tests/unit/sessions/session-list-cache.test.ts`：12 项通过。
- 合跑 Discovery、TokenTotal 与列表缓存时，列表缓存和 Discovery 共 27 项通过、1 项跳过；TokenTotal suite 因剩余测试仍 import 已删除模块而加载失败。
- `tsc --noEmit -p tsconfig.node.json`：通过。
- `tsc --noEmit -p tsconfig.test.json`：失败。除已知 `native-history-transfer.test.ts` 115／153／157 外，其他文件仍有三处接线需所属修改者收口：
  - `session-discovery.test.ts:65` 仍传第五参。
  - `session-token-total.test.ts:7` 仍 import 已删除模块（另有两处实例化）。
  - `worktree-session-isolation.test.ts:8` 仍 import 已删除模块并包含旧后台补齐测试。
- 上述三个测试文件归并行任务所有，本任务保留原文件并向父任务报告接线缺口；未恢复死 API。
- 限定文件 `git diff --check` 通过。无 GUI、真实资料、认证、网络、安装或提交操作。

## 接续：真实发现与列表回包回归

- `session-discovery.test.ts` 移除第五参，244 MiB fixture 继续验证同次元数据遍历的五类用量与 warm stat 命中；新增真实 Discovery → ListCache 同次返回已知 0、未知 totals 和完整元数据，缓存命中保持值且无二次 open。
- `session-token-total.test.ts` 移除已删缓存的 import／实例；独立 total helper 仍验证实际读文件、符号链接及修改后读取，ledger snapshots 的 receipt、digest、来源和关闭测试保持。该 helper 独立于列表元数据来源。
- `worktree-session-isolation.test.ts` 删除已退休 Token 二次读取／后台补齐发布 fixture，改用真实 JSONL、Discovery 和 Bridge list 回包核 0／23 totals、规范 cwd alias、碰撞桶 header ID/cwd 与 worktree 隔离。保留迟到刷新拒发布、读取失败保显示及实际共享 pending；冷 manager fixture 补初始化现存 `sessionSourceStats`，继续核文件变化后 SDK manager 重新打开。
- `host-agent-service.test.ts` 直接通过，无需新增 stream mock 或生产 fallback。未编辑 `native-history-transfer.test.ts`，其类型接缝由父任务修复。

### 接续验证

- 六文件定向 Vitest：`session-discovery`、`session-token-total`、`worktree-session-isolation`、`session-list-cache`、`session-usage-close-unknown`、`host-agent-service`，107 项通过、1 项显式 benchmark 跳过。
- `tsc --noEmit -p tsconfig.node.json`：通过。
- `tsc --noEmit -p tsconfig.test.json`：通过。
- 仅临时 fixture 文件和既有离线依赖；无真实 profile／SDK Agent、Git 写、GUI、Auth、网络、安装或提交。
