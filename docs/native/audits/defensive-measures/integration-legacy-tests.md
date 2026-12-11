# 旧额度与队尾测试接线

已先读 `integration-shared.md`、`final-stores.md`；进入时检查 git 状态并保留各文件已有修改。本次只编辑旧回归测试及本报告，生产 source、Node/Rust 实现、AGENTS、共享台账和任务均保持。

## 路径核对

指派中的三个文件在当前树采用以下实际路径，沿对应功能测试处理，未另建同名空测试：

- `tests/unit/shared/external-link.test.ts` → `tests/unit/system/external-link.test.ts`（已符合当前行为，只运行，零修改）。
- `tests/unit/agent/image-inputs.test.ts` → `tests/unit/media/image-inputs.test.ts`。
- `tests/unit/host/native/native-reading.test.ts` → `tests/unit/host/native/native-reading-store.test.ts`。

## 调整

- Handshake：删除已退役额度导入，局部 fixture 覆盖多版本、多 family、长 family 接纳；保真实 G1 1 MiB、重复键、唯一版本／family、canonical safe integer 与 requirement 关系。
- MCP parser／observer／Bridge：删除 `MCP_STATUS_MAX_BYTES/MAX_SERVERS` 旧导入，内存 fixture 验证超过旧 rows／name／scope／diagnostic 字节额度仍接纳；畸形格式、唯一 namespace、真实 safe integer、来源与回执归属继续验证。超过旧字节值的非法纯 `x` 文本仍按格式失败。
- Attachments／text references／drafts：删除已退役额度导入，以局部 fixture 核原始字节、replacement UTF-8、NUL 文本、fresh ID、顺序／owner／scope、坏源／CAS／修源及大内容接纳。私有重组 draft JSON 超 1 MiB 正常解析；transport G1 门保持独立。
- 普通文件读取：image inputs、attachments、text references 删除 nofollow／多轮 root/path/FD stamp 证明专属测试和 flag mock；改核单次 realpath、O_RDONLY、一次 FD stat、实际分块读取及真实 close。保有效 PNG/JPEG 参数／格式／尺寸／生成请求参考图预算、权限错误、取消、真实 pending 和显式重试测试。所有图片均为测试现场构造的内存字节，零用户图片、OS picker 或远端请求。
- Display payload：旧 field／aggregate／node／metadata 软件额度断言改完整接纳；保工具参数与私有输出过滤、history slot／真实 ID、reasoning 隐私、真正空 final、main loss marker、queue ID 稳定与原有 160 字符摘要、preview wire shape 和伪造 receipt 拒绝。codec 仍归服务；本文件只核 wire shape，未恢复投影层二次 PNG 证明。
- Reading：普通 tagged reject 后保旧位置、允许明确重试；rename 后成功采用；读取故障、发布前 owner、重复／畸形输入及 follow/anchor 关系保持。safe integer 大 offset 接纳。
- Small Stores：旧 closeUnknown 永久队尾预期改为明确 retry；provider 已采用 readFile，退役 read-close 专属参数只留真实 FD reader 的 capability 分支，补 provider pending read/shutdown 和 tagged reject 后重读的纯 mock 回归。其他 Store 已更新的相关用例直接复用，未改生产实现。

## 实际验证

最终两次精准 Vitest 调用：

1. 十一个指定功能文件（含上述实际路径）：**272 项通过**。
2. `settings/{atomic-json-file,profile-small-stores-shutdown}`、`usage/usage-ledger-migration-close`、`verification/verification`，只选 `legacy closeUnknown|queue settlement pending|releases a rejected|explicit save retry|provider waits for a pending read|usage ledger explicit unknown close|legacy close tag`：**17 项通过，53 项未选中**。

合计 **289 项通过**。测试限定 mock／内存／隔离临时目录；真实 SDK composition、Auth、网络、profile、模型请求、系统 helper、GUI 均未运行。未执行类型检查、构建、安装、全仓 suite、提交或发布。

首次旧集合实际暴露 12 条过时预期，更新后通过；实际路径对应集合另暴露 5 条旧 Buffer／Uint8Array 和 reading 预期，已改并通过。一次较宽 `-t 'reject|tag|pending|waits'` 命中 provider 已退役 FD-close mock 场景，120 秒超时；随后确认无残留 Vitest 进程，改为上述精确选择。该文件其余旧 provider read-close 场景归此次授权外的非队尾用例，未宣称整个 small-store 文件通过。未发现最终所选集合需额外排除真实 SDK composition。

指定修改文件静态 `git diff --check` 通过；已复核当前 AGENTS 的范围与 source 保持要求。
