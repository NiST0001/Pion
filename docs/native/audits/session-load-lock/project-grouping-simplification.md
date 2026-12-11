# 项目列表分组读取收敛

## 本轮源码

- `src/main/projects.ts`：`list()` 与 `listGrouped()` 各捕获一次实际已提交 Store 快照，省去等待整个 mutation queue、Git 期间 queue 变化后的整表重扫。尚未发布的写继续原串行队列；发布成功才更新 cache，shutdown 仍等待实际读写。
- 独立 cwd 的归属查询直接并行，省去固定四 worker。同一 Store 的同 cwd 仅共享实际在途 Promise，完成即移除，无期限缓存。真正 touch/remove/canonical 写继续原 mutate 队列。
- `lastAvailableCwd()` 直接检查已登记目录是否存在，省去路径长度、绝对/规范形式等重复门，保持排序与精确登记 cwd。
- `src/main/git.ts` 仅修改只读 `canonicalProjectCwd`：直接读 Git worktree registry，省去复用完整 branch 展示带来的 rev-parse、branch 名称查询及起点 exists 检查。按 registry 第一项及实际成员分组，保缺失主目录时的原独立记录语义；Git 写代码保持。
- `src/host/native/conversation/workspace.ts` 仅改 catalog 只读接线：移除环境预拒、rev-parse exact-root 预检及全 registry 的 exact/duplicate 证明；一次 registry 同时给出真实主目录、成员和分支。普通子目录缺少精确成员时保独立项目，真实读取错误交原调用方提示；实际 owner 与 Git close 仍走现有 runner。

原坏读、记录未知字段、原子写与 accepted queue drain 保持。未触碰 project-catalog、Bridge、AgentService、Git 写。

## 首屏仍有的产品依赖

当前 `project-catalog.ts::rows()` 先 `await sources.listProjects()`，再发布项目头；业务接线采用 `listGrouped()` 时，全部归属 Git 很慢仍会延后第一次项目头。现有 rows 已在项目头之后 yield boundary，项目/工作树异步 merge 与逐源 unavailable 也可复用。

`ProjectStore.list()` 现在随时可返回真实已提交登记，适合先展示登记项目。若首屏须同时保持最终主工作树去重，需让目录协议/采用层接纳“精确登记占位 → Git 确认后的合并/重归属”，或明确允许登记先显示、后续刷新。原始 worktree 登记会在最终分组中折入主项目，直接把登记 cwd 标作 canonical 会制造错误身份。本轮保现有产品语义，未扩展该协议；父任务负责决定及接线。

## 同代 registry 复用接续

分组仍等待实际 canonical 归属，再发布最终项目头。本轮增加只在调用方 snapshot 内复用的接口，省去后续 catalog 的第二次相同 registry 读取：

- `src/main/git.ts` 导出 `ProjectWorktreeRegistry = { output: string } | { error: unknown } | null` 及 `ProjectWorktreeObserver = (projectCwd: string, registry: ProjectWorktreeRegistry) => void`。`output` 是实际查询的原始 porcelain 字符串；明确非成员子目录给 `null`；普通 failure 保原 error，catalog 保原失败分类。空／坏输出保原字符串，交已有 catalog 解析报错。
- `canonicalProjectCwd(cwd, observer?)` 返回类型仍为 `Promise<string>`，原 API 兼容；observer 获得同一次查到的 canonical cwd 和 facts，失败继续原登记 cwd，不猜主目录。
- `ProjectStore.listGrouped(observer?)` 返回类型仍为 `Promise<ProjectMeta[]>`。同 cwd 的现有在途 Promise 现同时持有 cwd 与 facts，各调用者收到各自 observer 回调；真实完成即移除，下一代刷新重新读。touch/remove 仍沿原 Store 串行写及真实 IO／shutdown。
- `readCatalogWorktrees(cwd, assertCurrent, registry?)`：传 `{ output }` 直接走原映射、传 `null` 返回 standalone、传 `{ error }` 保原 no-repository／ordinary failure 分类；只有 `undefined` 执行 Git。复用路径仍核已有 assertCurrent，未增 generation、nonce、hash、Source 或额外 guard。

父 AgentService 接线示意（本轮未编辑该文件）：

```ts
let snapshotFacts = new Map<string, ProjectWorktreeRegistry>()
// 每次 listProjects 建新 Map；callback 只捕获本代局部变量。
listProjects: async () => {
  const facts = new Map<string, ProjectWorktreeRegistry>()
  snapshotFacts = facts
  return projects.listGrouped((cwd, registry) => { facts.set(cwd, registry) })
},
readWorktrees: (cwd, assertCurrent) =>
  readCatalogWorktrees(cwd, assertCurrent, snapshotFacts.get(cwd))
```

父需将 `snapshotFacts` 放在原 catalog 读取 owner 内；每代 callback 写局部 `facts`，旧代晚回调保持旧 Map。沿既有目录逐源错误处理保 `unknownGit`／partial failure。此接口复用真实已有查询结果，无 TTL／永久 cache。原 Git runner／IO 实际收尾保持；execFile 的 no-repository stderr 与原 catalog runner 的 message 同样按现有 no-repository 文案识别。

## 限定验证

已执行：

```
npx --no-install vitest run tests/unit/shared/projects.test.ts tests/unit/host/native/project-grouping-simplification.test.ts
```

两文件 25 项通过，含隔离临时目录、held atomic write 期间已提交列表、真实 shutdown drain、held Git 期间 touch 后保持单快照、六独立 owner 同时启动、同 cwd 在途共享/完成后重读、单 registry 查询及迟到 owner 拒绝。

额外运行旧 `native-workspace.test.ts`：5 项通过，参数严格拒绝用例失败于既有 `parseNativeWorkspaceParams('project.list', ...)` 接纳行为；本轮未改共享参数解析及该旧测试。首次项目测试暴露的旧“等待所有写/重扫到最新”断言与 held-Git 用例等待写依赖已按单快照语义调整，再运行通过。

已检查限定文件 `git diff --check`。未执行完整类型检查/构建、真实 Git 写、用户资料、GUI、Auth、联网、安装或提交。性能量化与真实首屏另验。

接续验证：同命令两文件 28 项通过。新增 mock 计数核同代分组加 catalog 总共一次 registry、refresh 下一代重新读取并采用新分支；延迟旧 observer 的闭包仅写旧 Map；复用 null、原 ordinary failure、空输出和 execFile no-repository stderr 时零额外 Git。该闭包用例明确模拟晚回调，未启动真实 AgentService／SDK／Git／GUI。已复核 AGENTS.md；父统一同步总契约文档。

## Catalog 既有 Git fixture 验证例外与 mock 接续

此前父整合运行 `host-project-catalog.test.ts` 的既有 worktree 用例时，曾在新建 `/tmp` fixture 内实际执行 Git init、空提交与 worktree add；该次临时 fixture 已 cleanup，未改写现有仓库。父已向用户披露并暂停真实 Git 写 fixture。上文“未执行真实 Git 写”仅覆盖其所属早期定向命令，后续这次例外单独记账。

本次将该用例改为整段生命周期持有 `runGitBuffer` mock，返回合法 NUL porcelain registry；真实临时目录／JSONL、旧版本与未标版本身份、点击、重开、部分来源失败、正常关闭及 fixture 保源断言继续保留。已移除独用 `execFileSync` import、git helper 及 init／commit／worktree add。新增逐代断言：每个已登记 cwd 仅一次 registry、零主目录额外 probe、显式刷新重新读取。lost 目录删除后返回普通目录错误，其他 cwd 的 registry 继续保 stale lost 成员。

当前仅静态检查：`canonicalProjectCwd` 仍调用 legacy `runGit`，尚未接入 `runGitBuffer`；为保持本次纯 mock 范围，子任务暂停单用例／整文件运行，交父完成该源码接线后执行。mock 回归与真实 Git 接受收据分别记录；本次未执行真实 Git 写、资料、GUI、SDK Agent、Auth、网络、安装或提交。
