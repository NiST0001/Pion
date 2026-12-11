# ProjectStore 测试读取接缝同步

## 修改范围

仅修改 `tests/unit/shared/projects.test.ts`；生产代码和其他测试文件保持原样。

- 私有模块 fixture 将旧 `node:child_process.execFile` mock 改为 `git/process.runGitBuffer` mock，返回含 NUL 分隔字段、完整 40 位 HEAD 的 porcelain-z Buffer。
- 保留原 Git 归属解析及 ProjectStore 实现；复用已有临时 profile、fake registry 和可延迟 mock adapter。
- 保留父任务已接的 committed snapshot 断言：读取在 Git lookup 前捕获登记快照，lookup 期间成功发布的新记录由后续读取采用；当前投影只查原 root 一次。
- writer 串行、坏读拒写、原子发布失败保旧值、主工作树分组、实际 pending shutdown drain 的断言保持。
- mock 清理追加校验后续 `git/process.runGitBuffer` 恢复真实导出；只检查函数身份，未调用真实 Git。

## 静态边界核对

执行前阅读两份测试源码并搜索进程/Git 写入入口。`projects.test.ts` 的 Git 入口由模块 mock 接管；`project-grouping-simplification.test.ts` 通过 `withReadonlyGitRunner` 注入 fake registry。两者仅在 `tmpdir()` 新建的临时 profile 内读写文件，无 Git init/commit/worktree 写入，无 SDK Agent、用户 profile、GUI、Auth、网络、安装或提交操作。迟到 registry callback 的隔离由后者现有用例覆盖。

## 实际验证

执行：

```sh
./node_modules/.bin/vitest run tests/unit/shared/projects.test.ts tests/unit/host/native/project-grouping-simplification.test.ts
git diff --check -- tests/unit/shared/projects.test.ts
```

结果：两文件共 28 项通过；定向 diff 空白检查通过。本次未执行类型检查、构建或实机窗口验证。该范围未发现生产归属问题。
