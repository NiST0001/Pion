# S04 第二轮只读审计

- 覆盖 `src/main/agent/agent-bridge.ts:4201-5600` 全段 1400 行，152 个候选逐一归类；输入 SHA256 一致。
- 机制/实现簇 35，政策组 29；候选调用位置见 JSON。ordinary 1。分支按起始行归属，5600 后 guard 留给后段。
- 最明显普通失败扩大：`4389-4393` 能力命令目录普通读取失败直接置 `quarantined`，运行后端仍在，后续 send/queue/newSession 被挡。`5322-5330` 分叉发布/后续采用失败只要保留 child 即隔离源和副本，FD 已正常关闭也可触发；未见 publication 专用解除。
- 其他扩大：`4591` 恢复队列先限 50 条再筛 queued，`queueRestored` 提前置位；`5451-5510` 删除分支检查所有后端、审批和生命周期 cwd，无关项目运行或别名目录也可挡目标删除；`4459` 等调用把 export/migration/能力应用/Git 等全局门传播到会话普通操作。
- 真实 pending：`4704-4752` 逐项等实际 RPC、process/stdio，普通 RPC 拒绝接受收口，UI 超时保原屏障，迟到成功仅释放原实例。区别：`4614-4624` closeUnknown 会缓存已拒绝的 stopInFlight，`4715-4734` historyStop 也缓存未知拒绝；它们与尚未结束 Promise 分别记录。
- `4821-4977` 输入状态读取失败取 null 继续沿本地状态；调用前失败释放 busy，已调用输入失败保本轮占用，等待真实 settled。`5144-5166` abort 无论成功/失败都在 finally 移除真实 control pending，busy 另依原轮末证据。
- 来源：29 个机制有 main `2c4e063d` 同义代码锚点（abort 主体原在普通 abort 函数中）；6 个机制首次引入来源保 unresolved。安装 SDK 1.4.0 的 RPC entry 含 Pion host 补丁；只将已读 public 行为用于对照，未冒称原始上游政策。
- 未核 5 项：FD3/生图、sourceRunId 修复、原生 abort、publication 首次引入/恢复，以及池限额与 Git helper 内部规则（partial）。分配行段本身无未读区间。
- 已做：只读源码、Git 对照、SDK public entry 对照、报告 JSON/候选映射静态校验。未运行测试、构建、GUI、SDK、网络认证或读取用户资料；生产文件和其他报告未改。
