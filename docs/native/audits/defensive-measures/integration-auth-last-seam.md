# Auth／普通 ExtensionUI 最后余链（A33／C08／D12）

## 已落地

- `provider-auth-ui.ts` 删除默认十分钟 host timer，`timeoutAt:null`；原 operation controller、SDK prompt signal、原请求 receipt 与专用凭据回复通道保持。明确回复、abort、cancel 和 owner 清理沿原对象收口，无自动回复或授权。
- `PendingProviderAuthUi.timeout` 改为可选；`PendingRequestStore` 原 `clearTimeout(undefined)` 与 abort listener 清理继续复用。
- Provider 标题、placeholder、完整 options／label／description、回复字符串、公开说明／链接数量／链接标签退出软件裁剪。设备码仍私有持有，普通显示与提示继续遮罩，原 reveal／专用 Auth 合同保持。
- 普通 SDK ExtensionUI 缺明确 timeout 时无 host deadline；明确 SDK timeout 原值采用，用户 Question 原 deadline 与 null 继续采用。标题保原字符串，空白／空选项标签完整保留并按原值返回。
- `safeExternalUrl` 去 4096 字符门，沿 `URL` 解析与 HTTP(S) 协议判断；删除已无 caller 的 `EXTENSION_UI_TIMEOUT_MS` 导出。后端 retention 常量与 evict API 保持。
- 旧 ExtensionUI 回归中的默认十分钟断言已迁移，无 Infinity timer 替身。

## 本次实际验证

仅执行 `./node_modules/.bin/vitest run tests/unit/agent/auth-last-seam.test.ts`：单文件 15 项通过。

该文件全量为内存 Store、prototype Bridge 与 mock ports：无 Bridge／SDK 构造、文件夹 fixture、提供商 factory、真实 Auth／SDK 调用、网络、OS opener、profile 或 GUI。已有混合 ExtensionUI／ProviderAuth 测试文件含临时目录及服务 fixture，本轮未运行这些文件。

回归覆盖：超过十分钟仍保同一 prompt／receipt 直到明确回复或 prompt/controller abort；超长标题／placeholder／选项／回复／URL；空白标签与空 provider option ID；真实 SDK signal deadline、25ms 与 21 分钟显式 timeout；Question null／20 分钟期限；明确取消与 owner close；设备码遮罩与私有 receipt。

限定路径 `git diff --check` 已通过。类型检查、构建、真实资料／认证／SDK／网络／OS／GUI 验证未执行。本项源码与纯 mock 回归已完成。
