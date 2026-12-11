# Bridge 与身份寿命定向回归

本轮保留已有改动，先运行现有四份测试，再追加回归；生产源码未修改。

## 已完成

- `tests/unit/settings/capability-bridge.test.ts`：核过已有普通结算错误、真实 applyPromise、替换失败与旧回执断言；追加 control 显式 `closeUnknown` 保原 backend/client、隔离后续替换的回归。普通错误可后续明确应用，失败阶段仍保原 appliedRevision；实际 apply 在途保持原槽。
- `tests/unit/agent/backend-pool.test.ts`：追加所有 retained 后台忙碌时仍可创建、不同 key 并发及同 key 共享原 Promise 的回归；保留完成监听器在途的驱逐限制。
- `tests/unit/sessions/live-session-state.test.ts`：同一 Projection 经过 4100 个有效 scope/input/entry 回执及真实 run 边界，逐个核实际 entry 采用；再核早期 entry 所属冲突仍被拒绝。
- `tests/unit/agent/live-session-state-native-user-append.test.ts`：同一 Projection 经过 4100 个实际 scoped 身份回执后，核真实 fake-SDK append 通道仍采用原 user entry，重复回执仅显示一行。
- 新增寿命回归沿公开 record/annotate/snapshot 与 fake SDK append 路径执行，未写私有饱和 flag；原来源、信任、冲突和迟到拒绝断言保留。

## 实际验证

使用现有离线依赖：

```sh
./node_modules/.bin/vitest run tests/unit/settings/capability-bridge.test.ts tests/unit/agent/backend-pool.test.ts tests/unit/sessions/live-session-state.test.ts tests/unit/agent/live-session-state-native-user-append.test.ts
```

- 修改前：4 文件、102 项通过。
- 修改后：4 文件、107 项通过。
- 四份测试的 `git diff --check` 通过。

本子任务已完成，未发现需修改生产源码的问题。类型检查与 Rust 由父任务集中处理；本轮未运行全仓检查、真实 SDK、GUI、认证、网络、真实 profile 或安装操作。模型／工具权限与 ceiling 的生产实现保持原样。
