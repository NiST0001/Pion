# GPUI 消息与草稿文字边界清理（源码）

## 当前实现

对照 `main@fd97ac5c` 的 Composer → Agent API → Bridge：移除迁移添加的 12,000 字符正文门，以及草稿恢复的独立 48,000 UTF-8 字节门。普通正文退出附件／引用的 24 MiB 准备预算，媒体仍按原预算核验。原始类型、NUL、真实选择、CAS、所属回执与实际 pending 检查保留。

`text_transport.rs` 与 `NativeTextTransport` 在原 G1 owner 内透明适配长文：

- `conversation.send`／`drafts.save` 超过 16 KiB 时，guardian 将正文分为至多 32 KiB UTF-8 的片段，依次 begin → append → finish，再凭私有一次性 receipt 执行原操作。
- Node 私有内存保存全文；receipt 绑定原操作、完整非正文参数、真实 target 与捕获来源。片段按实际序号确认，原操作仍经原权限、信任、队列和真实执行入口。
- `drafts.load`、`queue.edit` 及会话接管正文按 receipt 分段读取，Rust 完整装配后交还原结果。草稿下载另绑定 key、revision 和加载代际，来源变更后退休。
- 失败保原稿；操作结果未知时保原有防重发语义。无自动重发、文件中转、独立线程或新配置门。

## 传输边界

G1 每帧保持 1 MiB UTF-8 上限；普通显示仍采用原 text／metadata 预算。私有片段分别遵守帧与字段预算；完整应用正文经组装后交给业务 parser，发送和保存 parser 按实际完整文本解析。metadata-only 方法保原 parser 预算。

跨语言字符串采用 Unicode scalar values。遗留 JavaScript 文本含孤立 UTF-16 surrogate 时，私有传输明确拒绝且保源；尚无该类原文的 opaque 往返表示。该限制与正文长度分别记录。

## 验证范围

已编写定向回归并检查静态 diff。本轮按用户选择仅改源码，未运行构建、测试或 GUI。此前历史修复的构建／测试收据归原快照。
