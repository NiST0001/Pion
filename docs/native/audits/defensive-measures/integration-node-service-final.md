# Node service 最终接续

## 实际修改

独占源码：`src/host/agent-service.ts`、`src/host/policy-pipe.ts`、`src/host/native/system/display-settings.ts`、`src/host/native/media/remote-resources.ts`、`src/host/native/conversation/{conversation,queue}.ts`、`src/main/{provider-auth,provider-visibility,provider-config}.ts`。实际注册 validator 位于 `provider-config.ts`，仓库无 `model-provider-settings.ts`。进入前检查 git status，保留已有改动；本报告的变更范围仅限本批新增修改。

- 删 `NATIVE_GIT_CONFLICT_JSON_BYTES`／`NATIVE_TEXT_REFERENCE_PREVIEW_BYTES`／`NATIVE_DIAGNOSTICS_LIMIT`／`NATIVE_DISPLAY_LIMITS`／`GENERATED_IMAGE_TRANSFER_BYTES as IMAGE_LIMIT` 的 imports 与消费者。冲突事件直接沿原 events transport，引用预览完整返回原文本，diagnostics 完整保留所属记录。大响应及事件使用已接 chunk transport，无假最大值。policy image 仍核真实安全整数、chunk 顺序和原执行 lease。
- display 改一次普通 `readFile(..., 'utf8')`，退出 lstat/nofollow/nonblock、FD stat、预分配循环和 12 MiB/response/write 软件门。发布 CAS 对比本次已读完整源文本与提交前原文件文本；真实缺文件与已有源分别保持原 writer 的 no-replace/atomic 发布行为。顶层未知 JSON 及偏好扩展原样留存。坏源保旧快照并停止写入，明确 read 可恢复。原子发布后沿已确认事实返回，后续退休 guard 退出成功路径。
- queue 实际 invoke+retain Promise 以 cwd/path/session/backend/run 键分持；同一真实 flight 仍占自身槽，其他 run 可明确操作。普通返回 unknown 的 edit 保原 recovery 身份并允许后继明确 send/remove；没有自动重发。
- remote 退出公网白名单、主动 DNS resolve/pin、remoteAddress 比对、cookie 与 encoding 整条拒绝、redirect 整条拒绝。沿普通 HTTP(S) GET；redirect 等原 request/response/socket 全部 close 后才接下一目标。支持普通 gzip/deflate/br content codings，Content-Type 参数正常解析；PNG/JPEG 仍沿现有实际 codec。每次明确 preview 各持自身 Promise/socket 集合，无连接全局 busy；退休等待所有原操作。没有新增网络探测。
- provider 注册 validator 与 shared 接齐：保非空原 ID/模型 ID、真实 HTTP(S) URL、正安全整数和 maxTokens/contextWindow 关系，退出 ID 正则/长度、32 模型、URL query/hash/凭据、无关上下限及 key 字符额度。原 SDK 凭证通道与调用保持；Auth login/logout 原样传 provider ID，visibility 原样关联 SDK ID。

## 实际验证

- 新增 `tests/unit/host/native/native-node-service-final.test.ts`：8 个全 mock／内存用例通过。覆盖 13 MiB 未知 display JSON、坏源重读、原子发布后 owner 退休成功、真实源 CAS、并行 run 与 unknown edit 后继动作、恢复 payload 原 identity、localhost→127.0.0.1 redirect／cookie／gzip 与实际 socket 收口、独立 remote flights、合法 provider 字段与 mock auth 精确 ID。
- 首轮 7 passed／1 failed：新增 CAS fixture 使用了空 layout，未进入 CAS；修为实际 `defaultDockLayout` 与完整 visibility 后 8 passed。
- 精确修改文件 `git diff --check` 通过。
- `rg` 检查当前 `src/`：上述删除符号、`NativeRemoteAddress`／`isNativeRemotePublicAddress` 已无消费者；未恢复旧导出或用 NumberMax 冒充清理。
- 未执行类型检查、build、真实 Auth/network/OS/SDK/Git 写/profile/GUI。测试中的 HTTP client、socket、文件读写、原子 writer、SDK 均为 mock；gzip 仅内存编码。

## 父级整合交接

- 用户指定其它源保持，本批未修改 `AGENTS.md` 或共享契约文档；父级可同步当前 display 普通读取/CAS、remote 普通客户端、queue per-run 与 provider 实值契约。
- 旧 `native-remote-resources.test.ts` 仍 import 已删除 `isNativeRemotePublicAddress` 并期待 DNS pin/redirect拒绝；旧 `native-final-node-io.test.ts` 仍传已退出的 `resolve` port。旧 `native-display-settings.test.ts` 仍 import `NATIVE_DISPLAY_LIMITS` 且 fixture 仅模拟旧 FD open/read。它们需由测试所有者迁移；本批新增文件已覆盖新行为，未重跑这些旧期待。
- 旧 `native-p4-git.test.ts` 仍 import 已被 shared 所有者删除的 Git 额度。全仓编译和测试最终矩阵由父级统一执行，本文仅签上述 mock 与静态检查。
