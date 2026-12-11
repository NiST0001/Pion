# 会话加载速度与跳转条接续

## 本轮范围

本页记录 `6851d0f7` 的局部 CPU／传输快照；SDK stdio 巨行、模式窄事实及随后实际窗口复验见[接续记录](gpui-sdk-resume-and-retained-navigation.md)。

接续 `6d2f28a1`。用户反馈加载大幅变慢、跳转条迟到且偶发点不动；先确认工作树干净、既有修复已提交，再对比清理前 `42742fa5`、清理后 `6d2f28a1` 与本轮源码。各阶段均保完整历史、现有 Screen 玻璃、原 SDK／权限、草稿／IME 和实际在途 owner。

用户随后明确授权：将此前约 244 MiB 会话复制到本机私有临时目录，只在副本做对照；原文件只读，零 Agent／认证／模型请求，业务窗口保持原样。

## 已修复

1. **全文装页漏计工具输出。** 完整工具预览在装页后追加，普通页膨胀到逻辑大响应，反复进入二分 JSON 编码。现将完整工具输出的实际 JSON 字节计入装页，序列化结果供发布复用。单条巨大数据仍完整分块，零恢复旧裁减。
2. **大消息编码放大。** 原分片每个物理帧约二十次 stringify；现线性扫描转义及 UTF-8 长度，每片只编码一次。8 MiB 合成夹具由 179 次降至 10 次，保 1 MiB 物理 G1、Unicode、实际回执及完整逻辑数据。
3. **大事件挡住已完成的小响应。** 响应可在事件物理片之间写出，后继事件的序号／逻辑顺序保持。大响应保完整 logical OutputItem，关闭和 history baseline 仍等实际末片 callback。
4. **Index 重复编码与旧门。** Node 对 Reader 已白名单化的锚点一次精确装页；Rust 退出重复 JSON 编码与旧 `1 MiB − 16 KiB` 拒门。此前合法 1,047,399 B 页会被拒绝，earlyIndex 直接放弃，轨道等 Full 才出现；先失败后通过回归已覆盖。
5. **轨道沿正文／键盘状态误拒。** 按钮已有真实索引和独立命中槽，仍依赖正文几何代际、正文已绘标记及键盘焦点归还。空 Context 或正文重测可使可见按钮无意图。现沿真实 selection／阅读 scope 校验，保实际 IME、原控件命中和后续 SDK ID／根 ticket 校验；空正文、重测、焦点归还期间可提交原跳转，换 selection 仍退休。未到达正文的目标继续保最后明确点击，Full 后本地定位。
6. **普通回包备用深拷贝。** Rust 普通 State／Resume 直接 move；真实文本 transfer 的错误映射只保存标量归属，成功路径退出备用 Value clone。上传／下载／Release 原 ticket 与实际 pending 保持。
7. **空闲 pump 多余工作。** 无 source refresh、无显示恢复 hint 时，进入锚点／正文／工具组查询前直接结束；只读 hint 查询保原消费时机。
8. **上轮遗漏的空模式恢复链。** SDK 分支观察普通失败后，已激活后端的 `modePrimed` 仍为空；重选仅读 `mode.get` 会反复读空缓存，旧 `can_resume` 又拒绝活跃实例。现在缺模式的明确重选沿原 Resume 重新观察同一 SDK client，原模式读未返回时保其槽。有效模式已有时零额外恢复；无自动 Resume、模式写入或发送。Rust 回归旧实现实测失败，Node mock 另核空缓存不会自愈、明确恢复复用原 backend/client 且无 prompt。

## 同一真实会话副本：三轮中位数

副本 256,450,754 B、SDK v3；实际 SDK 分支 36,980 个物理条目、当前上下文 62 条、用户锚点 663 个。每版独立 Node 进程，未清 OS 文件缓存；旧版仅取 Git 对象到私有测试树，依赖同用已安装 SDK 1.4.0。SDK 只打开副本；Node 计时包括公开 Reader、完整索引／正文准备和实际响应物理分块编码，包含 Context → Index → Full 顺序，**范围止于 Node CPU，未含管道等待／窗口呈现**。

单位 ms：

| 工序 | 清理前 `42742fa5` | 修复前 `6d2f28a1` | 本轮 |
| --- | ---: | ---: | ---: |
| SDK open | 474.8 | 486.7 | 479.4 |
| Context 就绪累计 | 491.6 | 504.9 | 498.7 |
| 全索引就绪累计 | 504.9 | 517.9 | 509.1 |
| Full 独立阶段 | 1603.0 | 2760.1 | 1265.9 |
| 其中逻辑分片编码 | 0.03 | 1714.6 | 218.4 |
| SDK open 至 Node Full 累计 | 2108.5 | 3283.7 | 1767.6 |
| 暖 Context | 1.05 | 0.87 | 0.91 |

三版均保 36,980 个物理槽与 663 个锚点。旧版逻辑正文约 14.24 MB，修复前 55.22 MB、本轮 55.86 MB：旧工具预览裁减与本轮完整输出应分开计量。本轮增加页数带来少量重复元数据，单条巨项继续分块；未借裁减达到速度结果。该真实会话在 Node 的索引本来约 0.5 秒可用，余下可见延迟须结合 Rust 拒门、输出排队、UI 采用与实际恢复链解释。

另有 36k 合成工具分支：修复前 Full 加分片约 1998 ms，本轮装页修正后约 407 ms；它与真实会话的数据形状不同，倍数各守各自夹具。

## Rust 与 UI 采用

- 真实副本的 Node 编码捕获逐条交给生产 `HistoryBrowser`：Context／earlyIndex／Full 全部采用，52 个 Full 页、17,563 个投影行，早期与最终各 663 个用户锚点；逻辑 JSON 解析约 312 ms，历史投影约 673 ms。本项明确跳过 G1／guardian／窗口，另有真实 G1 合成回归覆盖分片与实际 ticket 收口。
- 合成 CPU headless：3 万消息＋1.5 万工具组＋单项 9 MiB 输出，投影／发布约 34–36 ms，实际仅布局／解析 6 行，后继布局约 0.06 ms；本域未见新增全量屏外 Markdown／测高。
- 新轨道 headless 回归在旧实现失败于缺正文几何的意图；修复后空正文、正文重测、焦点归还均通过，换 selection 拒旧按钮。原测试夹具直接在 App bootstrap 中 quit 曾令断言后退出等待，已复用现成 Composer fixture 的异步正常退出；早期超时未算成功。

## 验证与交接

- 集中 Node 10 文件 **204 passed**，涵盖 reader／transfer／隐私、大回复、会话准备、事件顺序、实际 writer、协议及真实 SDK 合成快照。
- Rust：Index 7、文本传输 10、BackendChat 105、轨道导航 8、G1 互插 1、新 headless 意图 1、授权捕获 1；合计 **133 passed**，BackendChat 原 4 个环境专用项保 ignored。其余 headless 性能探针各有独立阶段收据。
- Node／测试 tsconfig 类型检查通过；早期发现未用 import，已移除。两项 Reader 旧裁减、两项事件队列旧 4 MiB 配额期望按既有完整数据契约同步，生产配额保持退出；完整顺序、关键事件及实际字节持槽断言保留。
- Rust 1.98.1 默认 `--offline --locked --bin pion-native-dev` 构建通过，Node 开发三入口／共享 ESM 构建通过（`node-dev-9ed0l1`）；构件未启动窗口。静态 diff 核对通过。运行实例保持原样，零推送／安装／提供商请求；用户原现场是否覆盖全部触发条件，仍需真实业务窗口复验。

原始日志与脚本：`/tmp/pion-session-load-performance/`；三轮汇总 `real-summary.json`。复制前后源大小／mtime 一致；全部副本 SDK 读取后，副本 SHA-256 与源元数据仍一致，见 `real-after.json`。所有副本进程与捕获回放正常结束后，含正文的私有副本和捕获已删除，保留聚合数据和可复现源码。

分域原始收据：`docs/native/audits/session-load-lock/{node-load-performance,protocol-load-comparison,protocol-load-fix,rust-rail-loading,rust-transport-move,bridge-load-performance,gpui-load-hotspots}.md`。其中待父域接续项以本记录及当前源码为准；Bridge 可选整树模式观察属旧路径，现保实际 SDK 确认，未改成文件推断或默认模式。
