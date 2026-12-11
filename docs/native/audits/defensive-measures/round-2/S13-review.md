# S13 round-2 只读复核

- 覆盖 **19/19 文件完整生产段**，630 个输入候选全归类；100 条实现机制，28 个 family；partial 0；未核 5 项。内联测试段仅标排除，无生产未读段。
- 全部分配文件 hash 与输入一致。只创建本目录两份 S13-review 文件；生产零改动。

## 来源与当前装配

main `2c4e063db548c7868587cecee28667823642adcc` 明确删除整个旧内建 ComputerUse 家族（含 native/computer-use）。对照其父 `fd97ac5c013284427bb26b37ba2691e73adae4f6`：18 份文件逐字节相同，`src/main/agent/computer-use.ts:104–114` 只抽出返回类型接口，执行分支沿旧实现。**本范围机制均归 pion-main；native 目录的 Rust helper 同为旧 main 家族，零项据目录名归 native-added。** Git 作者未用作LLM作者证据。

`src/main/agent/runtime-host.ts:185–213` 无条件装 model gate，工具开关独立；`src/main/agent/agent-bridge.ts:4207–4208` 在未装host时传 development=0。全src搜索仅有 `configureComputerUseAgent` 定义（`agent-bridge.ts:1303`），无调用；亦无 Service/Driver/Coordination 构造点。helper/marker/真实输入/主动交图是保留的 experimental 旧能力，当前GPUI默认装配未接；**全树taint检查及敏感历史模型门仍可经业务runtime触达**。外部构件注入未运行核验，列U05。

## 六条扩大链

1. **scope**：Bridge、service、tool、model facade及native事件前后反复核owner/run/模型/frame/拓扑/许可；纯同步 `input-policy.ts:113–118` 也双次assert。身份、防重复与额外policy分别分类。
2. **marker**：control独占整个系统账户，观察跳过。`coordination.ts:139–206` 任意既有marker/维护guard均阻control；create普通失败升级unknown。`209–248` 先消费receipt，release失败无重试；unlink后sync失败可能已无marker，service仍隔离。
3. **close**：真实pending等原Promise、thread join、解码、stdio与GPU完成是资源链；`helper-client.ts:344–396` poison和 `service.ts:337–409` 已结束close/release失败后保lease/closing是长期锁存，已单列。精确pre-exec负errno可零资源结束，统计未知与close成功分开。
4. **taint**：`computer-use-model-gate.ts:64–98,330–412` 扫全SDK树，旧runtime/来源未知可封整个敏感模型出口；恢复再审批未实现；append/fsync/close及watch cleanup失败poison。工具关闭仍安装，属于当前可达影响。
5. **预算**：请求ID墓碑占同run额度，watch另限4；capture先扣次数及累计图像额、10分钟；frame30秒单用；拓扑4096寿命阈值、32输出/4seat、POD/查询数、raw/PNG/preview均分列。预览可从512逐半到32，原图无降尺寸重拍。
6. **GPUpark**：`gpu_readback.rs:600–611` 同步未知永久park真实worker；`capture.rs:49–88,248–287,399–409` 保持buffer/PW/FD/GPU/内存整栈，影响helper退出和Node关闭链。借用前初始化失败、已知完成后的handle失败分别处理；保留experimental可达条件，未归日常渲染。

## 漏项补查与边界

完整生产段补入候选外的feature顺序握手、opened一次性、unknown/fatal跨请求锁存、64旧buffer排空、5秒捕获/输入期限、30/120秒Portal等待、stdout两槽背压、固定诊断过滤、watch清理ACK、长期request墓碑、预览先编码及缩边、维护多阶段consume/hardlink/完成见证、ASCII/scroll多层不一致限额。纯分派、声明、导入、数学变换与stdio锁标ordinary。详细位置及每个输入候选映射见JSON。

SDK1.4.0公开entry本轮未读：尺寸默认来源、customTools/事件/append顺序、内部auth/provider收口分别列U01–U03；依赖/Portal/GPU边界列U04。共5项；源码注释未替代上游证据。

仅执行只读git、源码读取、hash与审计JSON静态校验；未执行测试、构建、SDK、认证、联网、OS观察/截图/输入/GUI或真实资料读取。
