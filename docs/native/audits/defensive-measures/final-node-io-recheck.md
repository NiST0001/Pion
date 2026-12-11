# Node IO 最终源码反查

本次以当前源码与静态 diff 为依据；先前 aborted 批和旧 `final-node-io.md` 未作为完成凭证。未改共享文档、任务、agent-pipe 的 response-chunk 实现。

## 实际源码检查与补改

- A01/A03、D01/D02：`agent-pipe.ts` 已有可关联参数错误的当次失败；请求数量和输出累计软件门已退出。保 1 MiB G1、递增 requestId/sequence、FIFO 和真实 write callback；缓存显示 hint 继续合并。`policy-pipe.ts`/`policy-client.ts` 保第四权限 pipe、实际 execute lease 和原 Promise，无生图特殊 never 等待。
- A21/A22、C12、D03：`image-inputs.ts::readImageInputFile` 使用普通 realpath → O_RDONLY → 单次文件类型读取 → EOF → 实际 close，无重复 stamp/nofollow 证明。本次移除附件／引用准备和候选查询的跨请求 busy 拒门，以及全局 image reference reader busy 门；每个原 FD/Promise 继续观察、关闭，正常返回失败后可明确重试。生图用户参数／模型工具权限和实际 raster 检查保留。
- A23：Node picker/预览消费者迟到归属仍在；Rust picker 的最终采用归父代理范围，本批未修改。
- A24/D12：`helper-runner.ts`、`notifications.ts`、`system-url.ts` 每次独立 helper owner，无宿主计时 kill、总输出额度或 URL 单 pending 门；等待原 child close，stdout 增量使用 StringDecoder；成功仅记录 helper 提交。本次去 remote request 的 32-header 软件门，保真实 request/response/socket 收口。
- A29：本次移除 MCP observer 的 shared busy/cache admission；每次 handler Promise 保持原观察与 generation 退休，旧回包退出当前发布。旧 `slot` 参数仅兼容现有 host 组合，无运行 gate。
- A34/C18：原权限／授权、实际执行租约与 write 回调继续保留；断线交付失败只结束本次。
- C03：`native-extensions.ts` 无宿主 model calls/time 软件门；SDK execute 的原 Promise、取消信号、usage 唯一载体和原工具权限保留。
- C11：clipboard broker 无 1-copy 硬拒，每次各自 hash/ticket/request 对象及 ACK；已派发事实沿原 owner，明确未派发当次失败。Unicode/NUL 完整投影已测。下述大 event 传输交接仍需父代理处理。
- D04/D05：Node preview/history/display 路径退出 96 KiB、源大小、接收 512 和逐帧图片数小门；512 保生成目标，实际 codec／PNG 布局及真实 Buffer 数学边界保留。JPEG helper 无 12 秒门，child/stdio/input callbacks 全收齐后结算。
- D08：text transport 按实际 G1 编码大小分块，Unicode/NUL 和真实 offset/sequence 保留。本次另去 `system/display-settings.ts` 的 sort 16 KiB 拆片门及 collections 32 KiB 拒门，保用户 limit、快照身份和顺序。
- D11：Terminal 已退出 live 数量、500/16KiB 输入、256KiB output、128 journal 门；完整增量／实际 sequence 保留，关闭继续等原 onExit，退出快照 8 项仅作 LRU。loader 的正常运行路径仅读实际 manifest/ABI，不执行准备期全树 hash 重扫。
- `process-exit.ts` 已保 SDK stop 普通拒绝之后的原 child exit/stdio 屏障；本次强化回归，覆盖等待超过 5 秒之后真实关闭、原错误结算及可再次 start。5 秒仅结束 caller wait，原 barrier/listeners 持续观察。
- `ask-user.ts` 无 8 calls/5min 门；本次将并行设置读取改为共享原 pending Promise，保用户设置 deadline、原参数和明确答案规则。
- `reading-store.ts` 普通失败可经明确 get 重读，原串行保存与已接纳 IO 收口保持；`slash-command-files.ts` 导出／读取无额外正文大小门。

## 本次实际修改

源码：`src/main/agent/{mcp-status-observer,image-inputs,ask-user}.ts`、`src/host/native/media/{attachments,text-references,references,remote-resources}.ts`、`src/host/native/system/display-settings.ts`。

回归：`tests/unit/agent/{mcp-status-observer,ask-user}.test.ts`、`tests/unit/media/image-inputs.test.ts`（只迁移旧 busy 断言，未执行此文件）、`tests/unit/sessions/stop-for-history.test.ts`、`tests/unit/host/core/policy-client-entry.test.ts`、`tests/unit/host/native/native-{final-node-io,clipboard,text-transport,attachments,text-references,references,display-settings}.test.ts`。旧 cap 断言改为完整输入与真实归属／格式／pending 回归。

## 实际验证

- 13 个指定 unit 文件当轮 230 passed；MCP observer 过滤 real SDK handler case 后 19 passed / 1 skipped；references 过滤 actual Git fixture 后 7 passed / 1 skipped。
- 后续本批新增 reader/settings/mock regression 及 display 完整文件重跑：`native-final-node-io` 8 passed，`ask-user` 13 passed，`native-display-settings` 15 passed；`stop-for-history` 的超 5 秒普通 stop 拒绝回归包含在上述 230 passed。
- 本次修改文件的 `git diff --check` 已通过。未执行类型检查、构建、GUI、真实 SDK/模型、Auth、网络、真实图片 helper 或 PTY。
- 验证边界例外如实记录：早期误将 `native-references.test.ts` 全文件加入命令，其已有 actual Git fixture 曾在新临时目录运行本机 `git init` 并清理；后续命令已排除此 case。初次 `ask-user` 文件仍沿原继承环境读取 question settings；最终已改为 mock fs 与隔离 env，后续测试全走 mock。无这些操作的成功事实外推。

## 精确交接／保留范围

1. **大 clipboard event**：`agent-pipe.ts::queueEvent` 仍按单 G1 event 编码；超帧 clipboard 明确回 not-dispatched。response-chunk 仅覆盖 response，完整大 copy 的 event/拉取通道需要共享协议与 Rust 消费端一起接续。本批未改父代理已完成的 response-chunk 段，未宣称端到端大 copy 通过。
2. **display 持久化范围**：`src/shared/native-display-settings.ts` 仍有 12 MiB file / 64 KiB response 门；`system/display-settings.ts` 沿该共享规格保文件读取／保存、nofollow/stamp 与实际保存 CAS。这些属于 D13／设置迁移余链，超出本次列出的 D01–D05/D08/D11/D12 分组；需要父代理连同共享 schema 单独收敛。
3. **远端图片 URL 准入**：`remote-resources.ts` 仍有公网地址白名单、DNS pin/remoteAddress 核对、无 redirect/cookie/encoding 的内容准入；`src/shared/desktop-protocol/native-remote-resources.ts` 的 URL 规格归共享协议负责人。本批只去输出／时间／header-count 小门，未将这些网络准入冒称已清。
4. **明确保留**：生图工具的原输入数量／尺寸／字节用户参数与模型工具权限、第四权限 pipe、原 SDK execute/Child/FD Promise、实际格式/codec/Node ABI、OS 路径 NUL 格式及 fixed G1；node-pty 的显式安装准备检查与原 manifest 布局仍归准备阶段。Rust picker/helper/终端消费与共享协议最终矩阵由父代理整合。
