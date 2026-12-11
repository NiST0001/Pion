# 媒体协议续清理

## 范围与阻点

只修改授权范围内的两份共享协议、`native/gpui/src/draft_media.rs` 及隔离纯单测；保留进入本轮前的其他改动。未修改共享 AGENTS、Root、任务或再委派。

指定的 `src/host/native/conversation/drafts.ts`、`dispatch.ts` 在当前工作树均缺失。实际草稿实现在 `draft-store.ts`／`draft-service.ts`，发送实现在 `conversation.ts`。本轮按列出的文件边界保留这些实际文件，后续需确认扩围。

共享预览常量位于范围外的 `src/shared/desktop-protocol/native-attachment-preview.ts`，本轮仅记录其余链。因上述范围边界，本轮为部分完成，草稿持久化、UI 选取与预览仍有旧额度。

## 已改

- `native-attachments.ts`：ID 列表退出 32 项硬拒；clipboard transfer 的 byteLength 退出 8 MiB 软件上限，保正安全整数及已有格式解析。release 参数解析按实际 G1 的 1 MiB 范围接纳，退出独立 32 KiB 小门。
- `native-text-references.ts`：ID 列表退出 32 项硬拒；release 参数同样退出 32 KiB 小门。保原 ID 格式、唯一性、路径、owner/target 解析。
- `draft_media.rs`：parse／append 退出每类 32 项、附件单份 8 MiB、引用单份 3 MiB、组合 24 MiB、显示 metadata 192 KiB 软件拒门；删除随之失去用途的 bytes／metadata 计账及引用包装成本计算。保实际 Vec／HashSet、顺序、唯一 ID、receipt 字段／格式和 JS 可精确表达整数的解析。
- 保留共享 legacy 常量及 Rust `MAX_ITEMS` 导出，供本轮范围外现存消费者继续使用，避免静默改变这些路径。8 组常量当前保留在 legacy 导出和既有测试中；本轮三份实现没有新增或保留 8 组运行拒门。
- G1 实际 1 MiB 帧编码／读取、BE-u32 和私有 helper ABI 均未改；模型／工具执行权限及 ImageGen 的用户参数检查未改。无新库。

## 范围外已定位余链

以下位置以本轮静态读取时源码行号记录：

| 位置 | 仍存在的额度或关联 |
| --- | --- |
| `src/host/native/conversation/draft-store.ts:59–72` | snapshot 的两类 32 项、图片 8 MiB、引用 3 MiB、组合 24 MiB 拒门 |
| `src/host/native/conversation/draft-store.ts:176–183` | journal 恢复重复项数／单份 blob 软件额度 |
| `src/host/native/conversation/draft-service.ts:51` | 保存 receipt 的独立 12 KiB 拒门 |
| `src/shared/desktop-protocol/native-queue.ts:75` | queue-edit 附件数按 legacy count 拒门 |
| `src/host/native/business/session-rewind.ts:34,38` | rewind 附件数及单份 base64 长度拒门 |
| `src/shared/desktop-protocol/native-attachment-preview.ts:5–8` | 共享预览 96 KiB／源 8 MiB，512 生成参数；可后续分别接实际 wire 范围和实际 helper ABI |
| `src/host/native/conversation/display-payload.ts:446–455` | 共享预览 bytes／dimension 接收硬拒及规范化证明 |
| `src/host/native/conversation/history-user-images.ts:126` | 共享 sourceBytes 导出源字符预算 |
| `native/gpui/src/backend_media.rs:226,308,357` | 选取批次、release 列表、准备中累计数量仍核 MAX_ITEMS |
| `native/gpui/src/backend_references.rs:64` | 引用准备核当前稿 MAX_ITEMS |
| `native/gpui/src/composer_view.rs:511` | 文件路径列表 MAX_ITEMS |
| `native/gpui/src/clipboard_attachment.rs:12,15` | 图片 8 MiB 和文件列表 MAX_ITEMS |
| `native/gpui/src/clipboard_transfer.rs:10` | 图片 8 MiB |
| `native/gpui/src/system/clipboard_image.rs:8` | 图片 8 MiB |
| `native/gpui/src/history_user_images.rs:8` | 历史预览 96 KiB |

未以修改共享 legacy 导出数值的方式间接绕过这些范围外分支。相关调用源码已读取；Node 媒体 Store 已退出其内部额度，draft-store 是另外一条仍待清理的持久化链。

## 验证

- 新增隔离纯单测 `tests/unit/host/native/native-media-protocol.test.ts`：800 项 ID／大于旧 32 KiB 参数、send 与 draft-save parser 联动、重复／坏 ID、32 MiB clipboard 长度 metadata 及数字格式。全部为内存中的字符串／描述，无真实图片。
- 已执行 `./node_modules/.bin/vitest run tests/unit/host/native/native-media-protocol.test.ts --maxWorkers=1`：单文件四项通过。
- Rust 文件内纯回归已同步：接受 40 项和原单份／组合／metadata 额度以上的 receipt，append 保顺序并继续拒重复 ID；未执行 Rust 测试或构建。
- scoped `git diff --check` 已执行，通过。
- 未运行整仓构建／类型检查、真实图片、SDK、GUI、网络、认证或收费请求。
