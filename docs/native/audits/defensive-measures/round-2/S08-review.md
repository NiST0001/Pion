# S08 第二轮只读审查

- 覆盖：12 个生产文件、2378 行全部读完；84 个词法候选全部归类，分配范围未读 0。
- 补漏后：56 条实现位置记录，合并为 28 个 family；包含正常产品规则、格式、SDK 上游职责和真实资源等待，勿将总数直接当“多余防御”。
- 待核：8 项；其中 4 条机制来源保留 unresolved。所有分配外未读依赖和已读 SDK 片段的余下范围在 JSON unresolved[].unreviewedRanges 列明。

## 主要扩大

1. `native-extensions.ts:253–285`：真实 MCP close Promise 等待与**已返回拒绝后的锁存**分开计。failed 从未复位，operations 中旧 rejected Promise 留存；`runtime-host.ts:106` 将影响放大到整个替代 runtime 的创建。SDK 本来就会 await MCP close，Pion额外保原 Promise，SDK runner 吞 lifecycle 错误是读到的事实。
2. `native-extensions.ts:297–317`：同 factory memo 同时合并真实在途和保留已结束启动拒绝；shutdown 后旧 factory拒再start。与跨factory close失败锁分开记录。
3. `permission-runtime.ts:20–180`：SDK 已校验参数、处理 hooks/block/abort；Pion再次 begin/end 权限租约、hash/source/descriptor重验，并改 tools accessor、私有 callable resolver 和三个 hooks。固定布局不符会阻安装。原 execute/end 真 pending 仍由 Promise 表达；本文件无跨次 failed 锁。支持读取的 `policy-pipe.ts:298–407` 对明确业务负响应删 pending 后 reject，通道断开 retire 另属传输生命周期。
4. `capability-policy.ts:147–318` 与 `native-extensions.ts:184–246`：注册表、SDK tools/excludeTools、active、prompt、实际 tool_call 多层执行门；SDK已有loadout，Pion额外收紧默认保留的间接 MCP。工具/Skill/MCP开关及计划模式属于真实产品规则，另列族。
5. `capability-state.ts:76–85` 空闲门混用真实 Promise 与 historyStopFailed/awaitingRetry 等布尔；未读设置释放链，保留待核。RPC decoder 的有限业务否定白名单本身没有锁，调用方是否升级隔离另核。

## 查询、认证和显示

- `mcp-status-observer.ts:89–132`：查询 timeout仅停采集，真实 handler Promise 最终返回错误时 finally 清 busy；没有返回错误后永久查询锁。
- `mcp-status-bridge.ts:100–106`：expired 锁只作用状态显示，新 notice 重建即可解除；最近8个 retired IDs为显示缓存保留窗。
- `provider-auth-ui.ts:114–168`：prompt timeout/取消结算当前UI请求；底层认证是否结束未由此证明。设备码私有receipt、文本/链接抑制是Pion额外显示门，详列43–48。
- `runtime-host.ts:186–213` 始终装配CUA models facade；实际命中条件在分配外，本轮未推断所有普通文本行为。

## 来源与验证边界

- 12个输入SHA256全部吻合。相对HEAD分配文件无额外工作树变化。
- 主线对照固定 `2c4e063db548c7868587cecee28667823642adcc`；当前HEAD `42742fa5de34f9124d4b4e5bb5e47ab04b3b3fb6`。主线已有和本分支改动逐项分开。
- `permission-runtime.ts` 的native-added依据为 `9d038715` 实际整文件新增及hash一致，附带GPUI集成提交内容；仅main缺文件不作来源结论。未推断具体LLM作者。
- 安装 SDK `1.4.0` 只读对应 public exports 实现片段。SDK来源证据精确到文件行号；SDK remainder、PolicyStore、CUA、catalogue、auth及helper等未读列表在JSON中，无分配内漏读。
- 仅执行git只读、hash和JSON/候选完整性静态校验；无测试、类型检查、构建、GUI、SDK运行、网络认证或真实资料操作。旧审计与生产文件未改。
