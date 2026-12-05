# 固定 SDK 的宿主补丁

`pi-coding-agent-1.4.0-node-executable.patch` 同时适用于锁定的 `@earendil-works/pi-coding-agent` 1.4.0 和 1.5.2：两版已核的 RPC JS 和声明原始字节一致。声明与运行时代码新增 `RpcClient.pionHostVersion = 1`、`nodeExecutable` 和 `onHostPipe(stream: Duplex)`。显式 Node 原样传给 `spawn`，默认仍为 `node`；未传回调仍使用三个管道，传回调时启用第四个管道并在记录 child、安装退出/错误监听后、RPC 读取前交付。回调抛错时 child 保留在 client，所属调用方仍须等待实际进程与全部 stdio 收口。

`node scripts/apply-sdk-patches.mjs` 解析安装的包；隔离副本可使用 `--sdk-dir <package-directory>`。脚本先核包名、版本、两文件的完整已知内容及整体状态，仅接受全部原版或全部目标版；目标版重复调用保持幂等，未知内容、版本或部分应用均拒绝。写入失败可能留下部分状态，后续调用会拒绝，需人工检查。脚本不下载、不清理用户数据；补丁文件供审阅与隔离 fixture 使用。源映射未重建。`--check` 只读且只接受完整目标版。候选验证复用 `checkSdkPatch(codingRoot, expectedVersion, readBytes?)` 及 `checkSdkCatalog({ codingRoot, aiRoot }, expectedVersion, readBytes?)`；`readBytes` 可提供已经采集的候选快照。冷态目录要求两包版本与各自已核源文件摘要匹配，1.5.2 额外固定 `core/pi-ai-schemas.js`；不加载认证或启动 SDK。此处摘要门覆盖指定文件，完整目标依赖及许可仍由打包门核验。

`createNodeAgentRuntime` 接受宿主显式传入的 Node 可执行文件和 runtime 入口，在启动前核对绝对路径、文件和可选摘要。开发入口复用启动器的 Node；候选的 Node、SDK、服务块及许可凭证沿[原生交付门](../docs/native/migration/gpui-p7-delivery.md)单独核验。旧 Electron staging 工具已退役。此补丁无凭据读取或迁移授权。
