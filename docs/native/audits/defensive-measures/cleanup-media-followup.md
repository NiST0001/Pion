# A–F 媒体续清理

## 范围

本轮只改用户列出的媒体、URL、PTY、GPUI 图片模块及对应单测；本文件为本轮持久记录。保留进入本轮前已有改动。未改共享协议、共享文档、任务或其他模块，未再委派。

## 实际修改

### D03：附件与文本引用（部分完成）

- `attachments.ts`：移除私有 Store 每稿 32 项、8 组、累计编码量及组合正文额度拒门；队列图片导入、restore、rebind 与 rewind 容量检查同步收敛。原文件字节上限改用 Node 实际 Buffer 分配范围，移除任意读取次数上限。
- `text-references.ts`：移除 Store 的每稿／全局项数、分组、累计正文、单文件及还原文本软件额度；保留实际 Buffer 分配范围。清除失去用途的 cost／encoded 计账字段。
- 保留原 owner、真实 pending、scope、输入格式及当前原文件读取生命周期。普通已返回 close 错误按原已有实现局部结束，对应旧隔离测试已同步。
- **未完成**：范围外 `src/shared/desktop-protocol/native-{attachments,text-references}.ts` 的 ID 数组校验仍限制 32 项，clipboard transfer 描述仍有单份字节限制；当前 Store 的 resolve／snapshot／release 等继续调用这些共享校验。范围外发送、草稿与 Rust UI 也可能继续施加相同额度。本轮完成 Store 内额度移除，端到端 33 项操作仍待联动，未宣称全链路完成。

### D04：缩略图重复证明（本路径完成，其他消费者待联动）

- Node PNG 路径复用 `decodeNativePreviewPng` 的实际样本重建，退出重复的生成图片 CRC／结构验证器与 `inspectRasterImage` 前置证明；PNG 布局、采样格式、scanline、chunk 读范围及实际分配正确性保留。
- `attachment-preview.ts` 使用 Node base64 转换，退出先解码再重编码比对的严格规范化证明。
- Rust `private_preview.rs` 使用现有 `image` decoder，删除自写 CRC／严格 chunk 白名单与 RGBA8 专属拒门；base64 保实际转换所需语法，退出 padding bit 的重复规范化证明。
- 移除 Node service／codec、Node helper 与 Rust helper 的 96 KiB 输出拒门；512 继续作为生成缩略图的缩放目标，接收端退出 512-side 输出拒门。
- 1 MiB G1 规格沿现有帧编码／读取实现保留；Rust 私有预览 encoded 范围及 Node helper 收集范围使用 1 MiB。实际 base64 与 JSON envelope 超过帧规格时由现有 wire 局部报错，未提高 G1 单帧规格。
- Helper 输入仅保 BE-u32 长度 ABI 及真实 Node 分配范围；退出额外 8 MiB 源拒门。Rust helper 使用已启用 codec 的正常解码，退出第二层栅格格式白名单。
- **范围外保留**：共享 `NATIVE_ATTACHMENT_PREVIEW_LIMITS` 的旧 96 KiB／8 MiB 常量，以及历史、工具、生图等其他消费者未改；这些路径后续需单独联动。当前 Node 纯 PNG decoder 仍负责实际样本重建，未新引入 decoder 依赖。

### D05：helper stderr（完成）

- `jpeg-preview-worker.ts` 消费普通 stderr 数据，不再因有字节就 kill／失败。
- 真实 child、stdin 回调、stdout／stderr close、退出状态及实际 pending 继续沿原生命周期；已返回失败只结束所属操作。无自动重发。
- 原 Linux helper 进程资源限制本轮保留。

### D07：普通背景（完成本文件清理）

- `background_image.rs` 采用现有 `ImageReader::open`／format guessing／decoder，删除 PNG/JPEG 专属白名单、64 MiB 文件预拒、8192-side 与 16MP 预拒。
- 保留 codec 实际解析／分配错误和下游实际设备范围；未新增格式支持或依赖。
- `svg_source.rs` 本轮未改：它负责独立 SVG 的资源引用语义，未承担本轮移除的普通栅格文件额度。

### D11：PTY（完成指定运行入口清理）

- `terminal-service.ts` 删除 8 个 live／closing 终端硬拒；用户可明确打开第九个及后续终端。
- 已退出快照的 8 项 LRU 继续作为缓存目标，不阻新终端；真实 onExit／closing owner 保持。
- `node-pty-loader.mjs` 运行加载保留版本、modules ABI、平台、架构、明确 Node executable 归属及私有 manifest 布局，删除 Node 可执行文件全文 hash 和运行时重复 manifest／目录／文件 hash 扫描。实际 require／addon 加载错误按原入口收口。
- 显式准备／检查 API 的完整 hash 检查继续保留；未加载真实 addon、启动 PTY 或修改准备脚本。

### D12：URL（完成 opener 本地清理）

- `system-url.ts` 删除单个 pending helper 阻塞其他显式 URL 的门；每次操作保自身 request／Promise，关闭仍等各自原 helper。
- 直接用 URL parser 验证 HTTP(S)，保无凭据 URL 与原明确动作／owner；退出共享 8 KiB 长度硬拒。
- 范围外其他 URL 校验入口未改，未宣称全部调用方的长度门已退出。

## 验证

- 已做 scoped `git diff --check`，通过。
- 已执行隔离 mock unit：URL 与 TerminalService 两组文件通过；附件、文本引用、PTY loader 的隔离 mock unit 通过；JPEG worker 的 mock child／stdio 单测通过，覆盖普通 stderr 与真实关闭等待。
- 首次 Vitest 命令因当前版本缺少 `--minWorkers` 参数在启动前退出，随后去掉该参数执行。
- 首次附件／引用回归暴露三处旧额度／旧 close 隔离预期，已更新并重跑通过。
- PNG codec／preview 单测及 Rust helper 内单测已更新，未执行；未运行 Rust 构建、全仓构建或完整类型检查。
- 未实际加载用户图片、真实 PTY／addon、OS helper、Auth、network、SDK、GUI 或用户资料。

## 后续

1. 扩围共享协议、调用方及 Rust UI 后，联动 D03 的 32 项与单份限制，按同一 G1 实际帧规格验证完整发送／草稿链。
2. 对其他历史／工具／生图缩略图消费者分别确认旧共享额度的作用，保持模型／工具自身权限和请求参数。
3. 获准后执行少量纯内存 codec 与 Rust 定向验证；实际窗口、图片与 PTY 验收单独授权。
