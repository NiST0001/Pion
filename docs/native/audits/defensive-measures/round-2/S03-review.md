# S03 第二轮只读复核

- 覆盖：`src/main/agent/agent-bridge.ts:2801-4200`，完整1400行、112候选；无未读分配行。
- 机制：51个实现组，48个政策家族；3项未核问题。候选逐行归类见JSON。
- hash与输入一致；本范围current逐行等于HEAD的2800-4199，未发现本段working-tree新增机制。

## 主要扩大及补漏

1. `2894-2921`：凭正文和两秒时间窗猜queued已持久化，非法时间也接纳，继而转interrupted；main实读同实现。
2. `2995-3003`：续接注入额外安全任务要求；`3055-3063`：回滚普通失败后检查点变unavailable。
3. `3213-3240`：账本capture失败会阻止迁移后续；目标发布后失败可同时留两份文件。
4. `3497/3545/3722`：调用前失败把queueAutoReady关掉，保未发项；真实调用后失败另分类，无自动重发。
5. `3578-3709`：原生手动队列发送多层重复准入，含项目必须trusted、getState会话/模型核验和模式变更重复读。
6. `4173-4190`：writer/能力隔离阻新backend，含cwd级扩大；main也有同政策。
7. 私有widget、嵌套事件、append唯一显示源、后台发布、未读实例及真实pending等待均补录；分别归protocol/identity/resource。

## 来源与边界

- HEAD `42742fa5de34f9124d4b4e5bb5e47ab04b3b3fb6`；main `2c4e063db548c7868587cecee28667823642adcc`；base `55857cb0df67295151560bed70db53f6b3b91b20`，git show只读逐行对照证据随机制记录。
- main相同行标pion-main；混合/未匹配行保mixed或unresolved，未凭main缺行主张迁移新增，未推断LLM作者。
- 未读SDK 1.4.0 public entry，零SDK政策归因；越界helper释放路径交其所属scope。
- 未执行测试、构建、GUI、SDK、网络或真实资料操作；生产代码及旧审计保持原样。
