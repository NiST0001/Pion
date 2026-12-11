# Node IO 收尾（本批独占范围）

## 跨批接线提醒

- `clipboard.ts` 已改为每次真实 receipt 单独 Map，允许后继明确 copy；旧 ACK 仅结算原 receipt。Bridge `withSessionCommandRead('copy')` 若仍以固定字符串单槽等待 ACK，需由 Bridge owner 同批拆开该读槽；本子任务按要求未编辑 Bridge。
- `display-payload.ts` 已去自身 metadata/nodes/depth/text/tool preview 硬拒，保实际投影计数供分块；`history-encoding.ts`、`project-catalog.ts` 仍导入旧 metadata/nodes 数值，归对应 conversation owner 一起改为真实 G1 分块。
- `policy-pipe.ts` 去 64 pending、512 生图累计、8×输出和双帧输入额度。第四 FD frame 已统一到 G1 的 1 MiB，分块次序、执行 lease/参数权限继续保持。对应 policy-client/共享 policy-runtime 属其他 owner，需同步退出其 16 KiB/6 KiB/其他同额度；真实生成参数沿原格式协议。
- `shared/tool-images.ts`、`shared/mcp.ts`、shared generated-images/remote-resources/native-text/p6-terminal 及各自 native 协议仍由共享协议 owner 收口，本批调用方已删自设小门；请在父任务统一复核全链。
- `NativeSystemHelperRunner` 为本地 helper 共用无 host deadline 的执行器，供普通 URL、通知和 @ 文件候选复用；原 CommandRunner 的强制 timeout 接口原样留给其他 owner。本执行器只随原 child close 结算，取消只请求 SIGTERM 并等待同一 child。

## ID 收口

| ID | 本批落地及原样保留的基础 |
|---|---|
| A01 | 可关联参数错误仍只回原 requestId；未知 method/损坏 frame 保连接协议处理。 |
| A03 | 去总输出拒门及其回收/驱逐分支；未登记缓存域的事件投影失败回当次发布失败，连接继续。已登记域沿原 bitset/hint 缓存恢复。Clipboard 未入队沿原明确失败类型。 |
| A21 | 附件/文本引用普通 close 拒绝结束当次，原 pending 集合持实际 read/close Promise；删重复路径/FD stamp 证明。 |
| A22 | @ 候选 runner reject/缺 receipt 结束当次；删全目录 stamp、候选复读、额外输出/路径总量及 15 秒期限；实际 child close/owner 继续保持。 |
| A24 | 通知普通 reject/缺 receipt 结束当次；去默认 30 秒 helper 期限，shutdown 等实际 Promise；来源与原权限请求期限保留。 |
| A29 | MCP pending 时发布已确认缓存，零叠加 handler；去采集 host deadline，原 handler Promise 继续持同一 busy 槽，换源清旧缓存。 |
| A34 | 交付断线/写失败仍 reject 当次；无人工 never。已生成/保存事实、真实交付身份与 lease 保留。 |
| C02 | 执行策略归 tool-permissions owner；本批无新增风险规则/权限绕过。 |
| C03 | 去 native-extensions 的 8 次/5 分钟、64 KiB 文本/128 部件/摘要与详情软件裁切；保 parent abort、原 SDK execute 收口与唯一 usage 载体；逐次费用/deny/defaultTools/plan/ceiling 仍归原权限/执行链。 |
| C09 | 显式只读模式及真实写入口限制保留。 |
| C11 | receipt Map 分持每次 copy，零自动 OS 写；迟到 ACK 仅结算原次，真实 document close 清所属等待；Bridge 固定 copy 槽由其 owner 接续。 |
| C12 | 附件、文本引用、生图参考共用 `readImageInputFile`：一次 realpath、O_RDONLY、普通 FD stat/read 到真实 EOF、原 FD close；去 nofollow/nonblock、父目录证明、前后 stamp 与多轮快照；保原路径参数、codec/生成参数和执行权限。 |
| C18 | 第四 pipe、真实 execute 参数/lease/工具权限原样保持；去该 pipe pending/输出/累计调用软件拒门。 |
| D01 | 去 28/32 请求槽、双帧输入 chunk cap 与握手 5 秒 host deadline；G1 1 MiB frame、递增 ID、实际 writer callback 与控制顺序保留。Agent schema 去重复 8 KiB layout/4096/512/12000 字符门和阅读偏移软上限。 |
| D02 | 去 4 MiB 总输出、失败/停止/hint 预留额度和驱逐 queued read 的逻辑；FIFO tail 与每次 output.write callback 保留，实际输出字节 observer 继续核算。 |
| D03 | 延续附件/文本引用原已清 item/group/bytes 门；去额外快照 name 512 门；真实 scope/ID/CAS 保持。 |
| D04 | 去历史工具图 128 部件/图片数/base64小门、生成图库 retention/96 KiB、生成 preview 512/128 KiB 与重复 PNG decode、display preview 二次 PNG chunk 证明；512 保生成目标，原 codec 继续负责图像解释。remote preview 同样退出源/输出尺寸字节小门及重复验证。 |
| D05 | Node JPEG helper 去 12 秒 kill 和额外 1 MiB helper输出门；stderr只消费；原 child/stdin/stdout/stderr/写 callback 全收口保持。Linux Rust RLIMIT 归 Rust owner。 |
| D08 | 文本内容在投影不再按字段/总量/depth/nodes硬拒；真实文本 transfer opaque/顺序/分块由相应协议 owner 保持并按 G1 对齐。 |
| D11 | PTY 退出 256 KiB snapshot/pending、128 段 journal及64 KiB write拒门；完整增量与真实 sequence 保持，真实 exit才完成；8退出快照仅LRU。私有loader运行读manifest去hash/大小小门，实际ABI保持，普通失败允许明确重试；显式prepare校验仍归独立工具用途。 |
| D12 | 普通 URL 仅保 URL 解析的 HTTP(S)及明确用户动作/所属 port；去长度、凭据/文本正则、单 helper互斥和30秒期限；remote open独立记录每个真实 Promise；通知共用无 host deadline helper。 |

## 验证

- 已通过：pipe/MCP cache/clipboard/新增 helper与普通FD读取 4 个隔离文件，48 项；PTY 两个完全 mock 文件 16 项；native-extensions 精确 mock 子集 14 项（余 26 项未选）；JPEG helper/URL/external-link 三个隔离文件 33 项；通知隔离文件修订旧 unknown 永久等待断言后 6 项。
- 静态 `git diff --check` 覆盖本批 source 与已调整单测，通过。
- 首轮扩展整文件曾误含两项已有 SDK codemode composition 用例，两项返回 isError，未据此宣称实际 SDK 可用；后续只执行明确 mock 子集。初轮旧 cap/单槽/unknown 断言的失败已按新行为修改，相关隔离复核通过。未执行全类型检查、全仓回归或构建。
- 未启动真实 OS helper、SDK Agent/runtime、网络/Auth/提供商、PTY、profile、费用或 GUI；无依赖安装/发布。原其他 hardening 单测（image-inputs/attachments/text-reference/display 大集合）未整套执行，旧严格路径/字节拒门断言需父任务统一迁移为新契约，原验证快照独立。

## 本批文件

生产修改：`src/host/{agent-pipe,policy-pipe}.ts`；`native/system/{clipboard,notifications,system-url,node-pty-loader,helper-runner}`；`native/media/{attachments,text-references,references,jpeg-preview-worker,generated-images,generated-image-service,remote-resources}`；`native/conversation/{display-payload,history-tool-images}.ts`；`src/shared/{external-link,desktop-protocol/agent}.ts`；`src/main/terminal-service.ts`、`src/main/agent/{native-extensions,mcp-status-observer,image-inputs}.ts`。

`history-user-images.ts` 复核无剩余直接额度，本批未追加修改。Bridge/业务 adapter/其他 shared协议/脚本及共享说明文档均保持本批编辑边界。pipe 单测已用纯 mock 的 FIFO/实际 writer、>4 MiB/>32 请求/真实 G1、局部失败及所属测试替代旧预算压力测试集合；新增 FD/helper 测试无真实文件或图像解码。
