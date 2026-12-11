# 列表缓存与可选 Token 读取简化

## 范围与实际调用

仅修改 `src/main/agent/session-list-cache.ts`、`session-token-cache.ts`、`session-token-total.ts` 及四份直接回归。本报告之外的文档由父任务整合；Discovery、Bridge、原生目录、Rust、权限与用户 Max 设置保持原样。

实际调用核对：

- `AgentBridge.listSessions` 复用 `SessionListCache`；`syncBackendSession` 为持久会话首次发布调用它，`refreshSidebarSessions`、`refresh` 也消费同一路径。
- 当前源码的 `pushSessionInfo → getSessionInfo → getSessionInfoSnapshot` 读取当前 runtime/manager 信息，未直接调用列表缓存。它和首次发布位于相邻事件流程；本轮按真实源码保持两条路径独立。
- NativeCatalog 的直接来源独立。本轮收益覆盖 legacy 列表发布接缝，完整原生侧栏收益须结合父任务的 Discovery/目录清理衡量。

## 已删除

1. **列表全 pending 时的容量拒绝**：64 项仅作闲置 hint 淘汰目标；实际 scan/Token Promise 保原 Entry，其他 cwd 可继续读取。
2. **无关 cwd 共享四个基础扫描槽**：基础列表按 cwd singleflight 直接派发，移除全局 waiters。
3. **软失效自动再扫、硬失效三次重试**：每次列表调用至多执行一次实际 load。软失效返回本次扫描并使 TTL 过期；下一次明确读取再更新。rename/delete 的实际硬失效使在途结果局部失败，旧行退出发布，后继明确读取可继续。
4. **TokenCache 同路径不同身份 busy gate、容量拒绝**：不同 id/cwd 各读真实 header；同 path/id/cwd 保 singleflight，实际 close 收口后释放所属 pending。容量只淘汰闲置成功 hint。
5. **侧栏 Token 多次来源证明**：变化文件用普通 `O_RDONLY`、一次 FD stat、真实 header/完整用量读取及实际 close；删除 nofollow/nonblock、末端 FD/path 重复 stat。未变成功结果经一次普通 path stat 命中，支持常规符号链接并随目标 stamp 变化更新。账本入口保原完整来源核对。
6. **Token 文件/行/条目软件小门**：删除 32 MiB、1 MiB、10 万条门，完整统计沿真实 SDK usage、entry/event 去重、合法数值和完整 JSONL 语义。

## 保留及复用

- Token 为后台可选项，基础列表立即返回；统计拒绝、pending 或 close 等待均留在原 Token owner 内。
- 保现有后台 4 个目录批次 × 每目录 4 个读者的 IO 调度，避免取消基础扫描调度后额外放大可选整文件扫描。同 cwd 的旧真实读者收口后，仅补最新已采用来源；排队旧源直接退休。
- TokenCache 在 Bridge 内持续复用，成功文件仅做一次 stamp hint；失读清旧 Token 回执。已返回 Token 为零时正常保留；未知保持 undefined。scope/cwd/id、窗口发布回执、真实硬失效和迟到结果归属继续独立核对。
- 实际文件读和 close 的 Promise 保原生命周期；普通失败结束本次，真实显式 closeUnknown 仍留原 reader/handle。零自动业务重发。
- 本轮未建立 Discovery 与 Token 的跨模块新接口。首次/变化 Token 读取仍独立扫描一次正文；现有 `SessionMeta` 未提供完整 usage。跨 Discovery 复用已读用量属于父任务整合点，后续应复用实际结果，避免按 TTL 重扫已知未变正文。

## 验证

全部使用已有离线依赖、内存夹具或临时 FS，无真实 profile/session、Agent/Auth、提供商、网络、GUI、安装、提交操作。

- 四份直接回归最终 **95 项通过**，Vitest 报告总耗时 1.17 秒：`session-list-cache.test.ts`、`session-token-cache.test.ts`、`session-token-total.test.ts`、`session-usage-close-unknown.test.ts`。
- Bridge 直接接缝筛选 `agent-bridge-send-queue.test.ts -t 'sidebar|discovery|cache'`：**4 项通过**，其他 240 项跳过。
- synthetic 延迟对照断言：6 个互不相关 cwd 全部立即进入 load；64 个 hint 全 pending 时第 65 个继续派发；软失效本次 load 由最多两次降至一次；硬失效由最多四次降至一次。后台 Token pending 时基础行照常返回。
- FS 操作断言：新 Token 文件仅一个 FD stat、零 path proof；未变成功缓存一次 path stat、零 reopen/read；变化后完整重读，真实 header 失配/失败保持未知。临时 FS 还覆盖长行、超过原大小/条目门、普通符号链接及目标更新。
- 初轮旧断言出现红灯，已随本轮契约更新。另发现原 `session-usage-close-unknown` 的 Store 顶层未知锁断言已落后于 HEAD：在隔离 HEAD `6851d0f7b6a3fea55020f58129ff30396771163c` 原样复现同一 `undefined vs true` 失败。基线副本与日志保于 `/tmp/pion-session-cache-baseline-XnVSHU/baseline.log`。直接测试现核 source cause 的真实 closeUnknown、原 handle 仅 close 一次、Store 自有 `.lock` 正常逐次清理；Store 生产源码保持原样。
- 指定文件 `git diff --check` 通过。未运行类型检查、构建或实际业务窗口；上述耗时属于 synthetic 回归，实际打开/列表性能由父任务统一验收。

## 父任务文档整合点

已复核 `AGENTS.md`。其「侧栏发现」Token nofollow/前后 proof 概述，以及 `docs/feature-contracts.md` 的列表并发、TokenCache、Token 排序与侧栏预算描述，需随父任务的 Discovery/目录实现一起更新：普通 Token 单次读取、容量 hint、零自动列表重扫、账本完整校验独立；避免继续保留已退出的软件门约定。
