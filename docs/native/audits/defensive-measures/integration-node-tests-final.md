# Node 测试收尾

## 修改范围

- `tests/unit/host/native/native-history-transfer.test.ts`：仅移除未使用的 `NATIVE_DISPLAY_TRUNCATION` 导入，保留进入本轮前的已有修改。
- `tests/unit/host/native/native-remote-resources.test.ts`：移除已退休 bytes/sourceBytes/deadlineMs 导出依赖；旧期限回归改为超过 15 秒仍持真实 pending、明确 retire 后等 request/response/socket close；旧源大小拒绝改为通过注入 JPEG encoder 接受超过 8 MiB 的声明及流数据；保留地址、重定向、cookie、压缩与原 encoder Promise 收尾断言。
- `tests/unit/media/image-generation.test.ts`：移除退休的 `ImageInputError('changed')`；保留任意读取诊断隐藏，补齐 io/raster/bytes/paths/aborted 的真实错误映射及上传、认证、保存前失败断言。原模型、参数、权限、保存及禁止自动重试用例保持。

生产源码和限额未修改；未新增 any。

## 已执行

1. `vitest run tests/unit/host/native/native-remote-resources.test.ts -t 'does nothing at construction/status|stays pending past the former deadline|rejects redirect|rejects socket address mismatch|accepts declared and streamed bytes|retains errored partial bytes|keeps the actual decoder/encoder pending'`：7 passed，7 项由精确过滤留待其他验证。
2. `vitest run tests/unit/media/image-generation.test.ts -t 'keeps reference error mapping before upload|keeps reference failures before upload'`：7 passed，76 项由精确过滤留待其他验证。
3. 三个指定文件 `git diff --check`：通过。
4. 静态搜索：指定文件中已无旧 unused 导入、L.bytes/L.sourceBytes/L.deadlineMs、ImageInputError('changed') 引用。

## 验证边界

仅执行上述隔离 mock 用例。远程请求、DNS、JPEG helper、生成器、认证、保存均沿用注入 mock；PNG 数据由测试内存生成。无真实图片资料读取、SDK 会话/认证操作、Codex 或其他真实网络请求、费用和 GUI。完整类型检查、完整测试集及实机验证本轮未执行。
