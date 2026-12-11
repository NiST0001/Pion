# S07 第二轮只读复核

- 覆盖：22 个完整生产文件，3784 行；输入 257 个候选全部归类，SHA256 全吻合；无未读生产范围。
- 机制：89 个实现记录，72 个 family；隐式门已补入，零候选文件也逐行检查。机制包含正常产品/身份/资源规则，数量直接视为“多余策略”会失真。
- 未核：8 项。依赖实现、SDK全部字段与来源未确证处明确保留。

## 放大最明显的状态

1. `src/main/agent/live-session-state.ts:528-561`：4096 来源/entry 后 `identitySaturated` 终身保持，`agent_start` 清轮次仍保此锁。影响后续所有轮次的显示身份收据，独立于实际请求。
2. `src/main/agent/agent-bridge/session-commands.ts:139-146`：非 helper 已识别的 HTML RPC 错误统一升级 unknown。`src/main/agent/slash-command-files.ts:65-68,156-159`：任何已拒 close 都升级同类型。外部清锁待核；main 原单体已有同义升级。
3. `src/main/agent/session-token-total.ts:76-90,170-172,416-423`：仅显式 `closeUnknown` 才按 filesystem/path 永久留表；普通解析/读/close失败只结束当次。二者分列，局部 `failed` 未算长期锁。
4. `src/main/agent/backend-pool.ts:67-92`：10后端全局配额，驱逐资格同时消费真实 pending 与 quarantine/historyStopFailed，满额时扩大到其他项目新打开；赋值/解锁端待核。
5. `src/main/agent/session-discovery.ts:89-170`：目录双次全名/戳与每文件 path/FD 稳定门；`session-token-total.ts:193-373`：全文件严格格式/版本/预算使单条无关数据也可令整项总数未知。

## 来源与 SDK 对照

- main 固定为 `2c4e063db548c7868587cecee28667823642adcc`。直接同文件逐字节对照或原 `agent-bridge.ts` 实际同义块作为 Pion-main 证据，拆分路径缺失未用于强推新策略。
- 原生复制64KiB+getMessages、live私有身份/4096饱和、usage显式unknown表有相对main的正面代码差异。分叉发布的首次策略来源保未核，创建提交/作者信息未当逐策略证明。
- 安装SDK包版本1.4.0，只读 public导出及其 SessionManager/RpcClient 实现。SDK `parseSessionEntryLine` 跳坏JSON，Pion发现器整文件失败；SDK `getBranch` 缺祖先即停，Pion额外拒绝/查cycle；SDK分叉已有真实新ID/path/lineage及metadata-only lazy写规则。其余字段兼容性待核。

## 普通结果与未核边界

- 统计/复制/导出预检、发现器、token格式及容量拒绝多数仅本次失败；新动作可再试。通知内容白名单、preview裁切、URL协议、任务/分支筛选属于产品显示规则，各给分类。
- `types.ts` 完整只读，纯声明与注释未虚构成独立执行门。`stop-for-history.ts` 是委托包装，外部真实屏障与锁释放保未核。模型显示helper、共享图像/私有过滤内部同样保留未核。
- 完整清单和每个候选归属见 JSON；未核问题 U01–U08。

## 实际核验

只读源码/Git/SDK安装文本及文档JSON静态校验。未运行测试、构建、GUI、SDK、网络、认证或真实资料操作；无任务工具、再委派。仅新建本目录 `S07-review.json` 与本文件，旧报告/其他组/生产文件保持。
