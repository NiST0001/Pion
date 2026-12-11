# Workspace registry 复用测试接续

## 修改范围

仅调整 `tests/unit/host/native/native-workspace.test.ts`，生产源码保持原样。

- Git mock 改为 `main/git/process.runGitBuffer`，返回真实 `Buffer`；每次 worktrees 请求只核一条 `worktree list --porcelain -z`。
- 覆盖主工作树、外部关联工作树和 detached 当前项，核原请求 `selectionRevision`、主根、分支及 current 映射。
- 保原 store/Git Error 对象传播；退休后原 Git Promise 继续 pending，真实完成才拒绝发布。
- 覆盖缺根、缺 NUL 终止、非法 UTF-8、未登记 cwd／子目录、相对路径、NUL 路径和非法修订。
- 重复 registry 记录按共享 parser 保留，省去旧整组拒绝断言。
- 参数测试按所要求的普通 JSON 值语义接纳扩展字段、重复 key 最后值和 `1e0` 整数。

## 实际验证

执行：

```sh
./node_modules/.bin/vitest run tests/unit/host/native/native-workspace.test.ts tests/unit/host/native/project-grouping-simplification.test.ts
git diff --check -- tests/unit/host/native/native-workspace.test.ts
```

结果：20 项中 18 通过、2 失败；grouping 文件 6 项全通过，Workspace 的 registry／owner 及其他参数 12 项通过。静态 diff 检查通过。

两项失败均为当前生产解析接缝与要求语义的差异：`parseNativeWorkspaceParams` 继续调用 `parseDesktopJson`，`handshake.ts` 的 `checkTokens` 仍拒绝重复 key 和 `1e0`。测试已保留要求的正向断言，未改生产源码、未跳过测试。需由父任务决定生产接缝的后续处理。

未执行实际 Git 写入、GUI、SDK Agent、真实 profile、网络、安装或提交；两个文件使用 mock／注入 runner，grouping 仅读写测试创建的临时目录。
