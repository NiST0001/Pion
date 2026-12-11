# D03／D04 媒体持久化余链清理

## 本轮范围

仅修改指定的七份 Node／共享实现、对应纯单测与本记录。保留进入本轮前已有的 display-payload、history-user-images 和历史测试等改动。未修改 Rust、媒体 codec／Store、SDK 参数、模型／工具、deny、权限或其他文档。

## 对照上一轮逐行表

| 余链 | 本轮处理 |
| --- | --- |
| `conversation/draft-store.ts` snapshot 32 项、图片 8 MiB、引用 3 MiB、组合 24 MiB | 删除项数、单份与组合额度及失去用途的计账。原文字、原媒体完整保存。 |
| 同文件 journal 新源解析重复额度 | 两类数组和 blob 收据解析同步删除额度；保格式、非负安全整数、hash、实际文件长度与原事务生命周期。临时目录回归实际保存后重建 Store，验证冷读原始较大 blob。 |
| `conversation/draft-service.ts` 12 KiB receipt | 删除重复 target 序列化额度；仍沿原 conversation target parser。列表保原实际显示投影装页。 |
| `desktop-protocol/native-queue.ts` queue-edit 数量 | 删除 legacy 32 项拒门；保原唯一 ID、白名单、非负安全整数和维度成对规则。请求 JSON 沿实际 G1 1 MiB。 |
| `business/session-rewind.ts` count、单份 base64 和 12 KiB target | 删除上述额度及 base64 重新编码相等证明；保原 SDK producer、空输入规则、格式、原稿快照、一次性 ticket、selection 与实际 mutation owner。 |
| `desktop-protocol/native-attachment-preview.ts` 96 KiB／8 MiB | request／preview 规格改沿 G1 1 MiB；源长度记为 helper BE-u32 实际范围。512 保留作缩略图生成目标。 |
| `conversation/display-payload.ts` 接收尺寸、bytes 拒门与重复规范化证明 | 删除 512 接收硬拒、96 KiB 接收硬拒与 base64 重编码相等证明。保正整数、PNG 签名、chunk 边界、IHDR 声明尺寸一致、PNG 格式及 target／ID 解析。最终编码帧归原 G1。 |
| `conversation/history-user-images.ts` sourceCharacters 与额外采样次数 | 删除累计源字符预算、固定 4 次／helper 1 次及每用户 4 图截断；保原真实 partIndex、缓存及 owner。派生图计账改沿实际 G1 1 MiB；原正文和原图继续留在冻结历史中。 |

原 Node Buffer／Uint8Array 的实际分配、readFile、codec 错误直接沿当次操作返回；本轮未替换成另一组任意字节常量。BE-u32、索引字段、安全整数数学、实际 G1 帧和正常格式解析继续保留。范围外 Rust 选取／clipboard／历史预览接收余链保持上一轮表的待清理范围。

## 回归与验证

- `native-draft-store.test.ts`：实际临时目录保存并冷读 40 图片／40 引用，其中原图超过 8 MiB，单份引用超过 3 MiB，合计超过 24 MiB；对比原字节、正文及引用。使用任意私有字节，无真实图片、codec 或 SDK。
- `native-display-payload.test.ts`：增加合成 PNG 结构回归，接收大于 512 的声明尺寸及超过 96 KiB 的数据；此测试仅核 wire 结构，实际 codec 仍归服务。
- `native-media-persistence.test.ts`：内存 queue 40 项及原 metadata、重复 ID／小数反例、超过旧 32 KiB 的 preview JSON、真实 G1 JSON 边界、rewind 40 图／超过 8 MiB 的原字节及 producer base64 解码。Bridge／Store 全部 mock，无 SDK 启动。
- `native-history-reader.test.ts`：原图索引回归改核 40 个真实 partIndex 跨无关 metadata 刷新完整保留。
- 已执行 draft-store 与 display-payload 两文件 Vitest：通过。
- 已执行 media-persistence 与 history-reader 两文件 Vitest：media-persistence 通过；history-reader 有一处既有费用投影断言失败：`constructs with metadata only...` 预期省略 usage，当前收到 `usage.cost.total: 0.0123`。该费用行为来自本轮范围外已有投影，本轮保留原断言和实现，未借改测试掩盖。
- 随后定向执行新 media-persistence 与完整图索引用例：通过。其余 history-reader 用例在上一条完整文件运行中通过。
- scoped `git diff --check`：通过。
- 未执行类型检查、构建、GUI、真实图片、profile、auth、network 或提供商请求。
