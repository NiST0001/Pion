# Git discard／commit 精确对象收尾

承接 `integration-small-seams.md` 第 1 项。保留进入本批前的 GitService、target／patch 与 mock 测试成果；本批仅修改 `src/main/git-service.ts`、对应纯 mock 单测及本报告。已读功能约束的工作台／审查章节并复核 AGENTS；共享文档和任务保持原样。

## 已落地

- `discardPathsInternal` 退出 `assertSnapshot → getStatusInternal` 的写前全仓链。复用原 path-scoped `targetSnapshot`，只验证明确 paths 的当前内容／文件模式与已显示 status 或单文件 diff 捕获的内容。复用原 fingerprint 计算期间已有 digest，随原 snapshot 对象保存每个 path 的内容标识；元数据单独变化且实际内容相同时允许操作。无关 unstaged 的状态、可读性及 fingerprint 均不参与写前准入。
- `commitInternal` 退出同一全仓链。从已显示 status cache 取得原 HEAD 与当时已捕获的 `ls-files --stage -z` 对象，再核当前 HEAD／index 对象；未暂存内容无需读取，也无需全仓 status／operation／numstat 预检。原 index 的 mode、object ID、stage 与 path 变化仍会使提交预览失效。原冲突／无暂存项提示保留，Git 自身继续处理真实提交条件。
- 显示 snapshot 的私有证据归原对象的 WeakMap；复用原 index Buffer 与 fingerprintCache 的 digest，未增加跨层校验框架。单文件 unstaged diff 在原显示记录内保存该路径内容标识，整文件丢弃也可沿该显示对象执行。
- discard／commit 成功后复用已有 `changedTargetSnapshot`：可选显示刷新失败保成功返回；提交已完成但后续 hash 读取失败时返回空 hash 表示未知，保实际 commit 输出，零自动重提。普通显示刷新仍可读取全仓，属于写后可选展示，失败无写入否决效果。
- 原显式动作、native guard、非 force Git 命令、宿主 mutation lane、真实 pending／shutdown 收口保持。未修改其他冲突／继续／中止路径的既有行为。

## 实际验证

`npx --no-install vitest run tests/unit/git/git-service-final.test.ts tests/unit/git/git-service-targets.test.ts`：2 文件、15 项通过。

- 新增纯 mock 回归：selected bytes 变化拒丢弃；仅元数据变化通过；无关文件不可读仍可丢弃；仅单文件 diff 的丢弃；HEAD／index 分别变化拒提交；无关 unstaged 变化且不可读仍可提交；两种写入的后续显示失败保成功；commit 成功后 hash 读取失败保成功。
- 保留并重跑原 target／selection patch 身份、旧仓库 revision、失败刷新及真实 pending shutdown 测试；该文件补 fs mock，新增单文件 fingerprint 读取也全 mock。
- 精确文件 `git diff --check` 通过。

未执行真实 Git 写入、SDK、network、GUI、用户资料操作、build、类型检查或全仓测试；无安装、提交、发布。本报告对应的 discard／commit 全仓写前混合门已在源码移除。
