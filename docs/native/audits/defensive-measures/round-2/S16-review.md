# S16 第二轮只读审计

- 覆盖：12/12 生产文件全文、2,642 实际行（输入含文件末尾空槽共 2,654 行），103/103 候选已映射；12 份输入 hash 均吻合。
- 记录：50 个机制、10 个 family、75 个命名实现范围（50 主位置 + 25 补充范围，可相交）。其中 extra-policy 15、repeated-admission 1；其他 34 项分别归产品、协议、身份或资源规则。
- 未核：4 项分配外依赖/端到端来源问题，JSON 明确标 partial/unresolved；分配生产文件未读范围为 0。

## 两条实际路径

**普通交互**：`src/host/agent-service.ts:185-186` 注入 Bridge snapshot，`history-reader.ts:765-781` 直接采用。接缝通过原 `SessionManager.open`、同一 manager 的 `getEntries/getBranch/buildContextEntries` 取得快照；SDK 自行处理迁移/修复。这里绕过本 reader 的 procfs、nofollow、整树严格格式、root 固定、FD close 锁存及无 source 并发拒绝。

**显式只读**：无 source，`history-reader.ts:783-924` 执行逐级 FD 打开、规范路径/bucket、v2/v3 整树校验、源戳复核及最多三次读取尝试，再调用 `SessionManager.inMemory(persist=false)`。根变化会退休整个 reader；任何 close 拒绝锁存未来读取。真实 pending 占槽与上述长效锁存分开登记。

两路仍共用：显示白名单/裁剪、工具正文隐藏、敏感内容启发式、图片来源门和额度、历史块与发布身份。

## 候选之外补出的主要扩大

1. **全树媒体封锁**：`history-user-images.ts:67-88`，只要 `parentSession` 存在，或任意分支有 ComputerUse 线索，全部历史图片预览退出，普通用户附件也受影响。
2. **已结束工具仍累计**：`tool-summary.ts:196-212`，call 墓碑保留；512 项后清空并关闭本轮所有后续摘要，等 `agent_settled` 或换所属才复位。
3. **整段/整卡隐式丢弃**：`history-file-changes.ts:33-70`、`tool-summary.ts:67-141`，未知参数、敏感路径、长 base64、凭据式样或后段命中均可隐藏整个预览；SDK 已裁剪输出也会被整段排除。
4. **多层预算回落**：字段 64 KiB、普通包文本 96 KiB、历史单行 256 KiB、结构 16,000 节点/64 层、元数据 192 KiB；另有差异 4 KiB/卡及 16 KiB/页、工具预览 12 KiB/页及 2 KiB/24 行、图片 96 KiB/页、4 次解码/1 次 helper。超额可能截短、换身份壳、静默省略可选字段，或整页图片回纯文字。
5. **重复预览核验与原图等字节排除**：`display-payload.ts:440-484` 再验服务派生 PNG 的形态/块；`history-user-images.ts:168-178` 为避免等字节输出额外改压缩等级，仍相同就保空缩略图。

## 覆盖文件

`src/host/native/conversation/` 下：

- `assistant-error.ts`、`display-payload.ts`
- `history-branch.ts`、`history-encoding.ts`、`history-file-changes.ts`
- `history-live-evidence.ts`、`history-reader.ts`、`history-transfer.ts`
- `history-tool-images.ts`、`history-user-images.ts`、`history-work.ts`
- `tool-summary.ts`

## 来源及边界

已读 Git blame/log/diff；费用字段为当前工作树新增。已有规则的实现可定位 GPUI 提交及旧 native 路径；main 当前缺目录只作路径事实，旧共享政策的逐项继承与具体 LLM 作者仍未知。

安装 SDK 版本为 1.4.0。仅读 `dist/core/session-manager.js` 对应 public 方法：原 parser 会跳过坏 JSON 行；v1 可迁移；`open` 使用持久化 manager；`inMemory` 禁止 `_rewriteFile` 写盘。这些源码证据支持两路差异。grep/bash/edit 只核相关输出摘行，其他 SDK 工具及共享隐私/协议函数完整实现、media codec/helper、外层显示恢复全链留在 4 项未核问题中。

完成文档 JSON 静态校验；未执行测试、类型检查、构建、GUI、SDK、网络、认证或真实会话资料读取。只新增本组 `round-2/S16-review.json` 与本文件，生产、旧审计及别组文件保持原样。
