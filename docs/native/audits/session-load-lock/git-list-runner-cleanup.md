# Git 列表 runner 清理

## 改动

- `src/main/git.ts`：仅增 `runGitBuffer` import 并替换 `canonicalProjectCwd` 的 worktree-list 调用，以 UTF-8 保留原 NUL 登记。沿 helper 内既有 AsyncLocalStorage runner；其余分支与写入 helper 保持。
- `src/main/git/process.ts`：移除默认 45 秒 deadline 和合计 32 MiB 输出门。普通 child/stdin/stdout/stderr 错误只记录首错，继续保留输出，等待该 Child 实际 close 后拒绝。只有明确 `timeoutMs` 安排 timer 与 SIGKILL 请求；signal 失败或 exit 到达均继续等 close。exit-code、stderr detail、输入、所属 env 与私有 scoped runner 保持。
- `src/main/git/constants.ts`：删除已无 caller 的 `GIT_TIMEOUT_MS` / `MAX_GIT_OUTPUT`，保留冲突文本常量。
- `tests/unit/git/git-process.test.ts`：纯 fake Child／clock 覆盖 33 MiB 成功、90 秒仍 pending 且零 kill／timer、独立后继请求、明确 deadline signal 返回 false／抛错后等待 close、四类普通 IO 错及同步 stdin 错无 kill、exit/close、exit code/detail、scoped runner 与 env 传递。原 RPC process-exit 测试保留。

## 验证

- `npx --no-install vitest run tests/unit/git/git-process.test.ts`：最终 17 项通过，152 ms。
- 首次运行在 Vitest 深比较 33 MiB Buffer 时触发 worker 4 GiB heap OOM；改为 byteLength + Buffer.equals 后上述重跑通过，运行参数及生产行为未调整。
- `git diff --check -- src/main/git/process.ts src/main/git/constants.ts src/main/git.ts tests/unit/git/git-process.test.ts` 通过；静态搜索确认两个删除常量已无源码／对应测试 caller。
- 本次测试的 spawn 全部 mock；零真实 Git 命令，未执行 Git 集成写 fixture、GUI、网络、用户 profile、SDK Agent、Auth、安装或提交。类型检查及真实业务路径验收留父级集中验证。

## 范围

保留进入本任务前 `git.ts` 的项目身份／observer 改动及其他工作树改动；此任务只替换其 runner import 与单行调用。未改 CommandRunner，未增 quota、guard 或全局 pending 状态。
