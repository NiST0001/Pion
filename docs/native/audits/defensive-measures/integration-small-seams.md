# 阅读、提问、公开摘要与 Git 接缝

已读 `integration-shared.md`、`integration-git-render.md`、`integration-rust-shell.md`、AGENTS 及功能约束的提问、阅读、Git 章节。仅编辑本次指定源码、对应隔离测试与本报告；保留进入本批前已有改动。

## 本域落地

- `main/agent/ask-user.ts`：旧 fallback 改普通 `readFile`，删除 4096 Buffer/read 循环及额外五秒 `Promise.race`。实际 Promise 继续持共享读取槽到收口；ENOENT 默认、真实失败和明确下次读取保持。用户选择的分钟数仍由共享真实 signed-32-bit timer 校验，同题选择／自定义输入沿原单调 deadline；301 分钟可用，null 保持。删除 `shared/question-settings.ts` 唯一遗留 `QUESTION_SETTINGS_MAX_BYTES` 导出，其他共享内容保持。
- `conversation/reading-store.ts`：普通完整 `readFile` 取代 1 MiB stat／预分配／手写读取／双 stat。Document parser 已由前批去 records／depth／nodes 软件门，本批省去保存时再次序列化解析的重复检查。每次明确 get 重读；坏 JSON 保源并阻止保存，修复后明确 get 成功恢复。实际 FS 读写仍由原队尾与 shutdown 等待，普通已收口写失败结束本次并清缓存供下次真实读取；原原子发布前 owner 保持，发布成功后直接采用事实，去发布后追加拒绝与错误永久锁。
- `shared/native-generated-images.ts`：删除无生产消费者的 8 entries／32 MiB 配额导出；DTO、用户请求的生图规格保持。
- `desktop-protocol/native-tool-summary.ts`：删除无生产消费者的 2048 B／24 行导出，原 tool identity／输出 DTO 保持。上述删除符号在 `src/` 已无引用。
- `business/git.ts`：stage／unstage／discard／commit／工作树明确写入沿已显示的原 review 对象，省去写前额外全仓 `getStatus`；selection 在任何 status／source 读取前沿原 path／patch receipt 交给服务，原 owner／target／单次消费和 mutation lane 保持。真实路径／patch 写入核验继续归原 GitService。成功返回后无新增发布拒绝。顺带清本文件已退出的 status／diff／worktree／history／conflict 展示小门与无效逐字符预算循环，完整投影沿本轮 chunk transport。
- `reasoning_summary_view.rs`：去 8 KiB／64 行及字符清洗，完整已准入正文用于本地分行；partial 仅取真实来源标记。provider 改拥有型 String，已知 OpenAI/Codex 标签保持，未知 provider 原字符串显示。无新增摘要提取、模型请求或费用消费。
- `workbench/git/checks.rs`：去 512 文件／工作树、120 diff 行、64 KiB、分支／路径／ID／receipt 字段长度小门。保实际 root／snapshot／patch 身份、非空、真实文件数关系、路径结构、patch 正字节与固定 SHA-256 数学格式。

## 所有权外仍需集成的精确接缝

1. **`src/main/git-service.ts` 未在本批独占列表**：当前 `discardPathsInternal`（约 276 行）与 `commitInternal`（约 338 行）仍调用 `assertSnapshot`；该函数（约 490 行）调用全仓 `getStatusInternal` 并核全仓 snapshot。外层 `git.ts` 的多余读取已删除，实际服务的 discard／commit 仍需该 owner 改为明确对象核验（discard 目标 paths／内容；commit 实际 HEAD/index/staged 对象），以退出无关 unstaged 文件的 fingerprint。此次 mock 只证明 adapter 跳过读取，未声称服务此链完成；请父级继续分配该源码 owner。
2. **`src/shared/desktop-protocol/native-reading.ts` 未在本批独占列表**：`NATIVE_READING_LIMITS.fileBytes` 仍留 1 MiB 旧导出并传给已经忽略 `_maxBytes` 的 parser；现已无实际文件读取门或预分配消费者。可由 shared owner 删除该无效字段／旧参数；真实 reading request 的 G1 帧门保留。
3. `workbench/git/mod.rs` 的通用 `text`／`relative`／`absolute` 及其他 UI admission 不在本批文件；本批 `checks.rs` 已避免继承这些 helper 的长度门。其他调用方如仍有 4096／512 等门，由其 owner 联查。
4. 部分旧测试以已退出的 `NATIVE_GIT_*` 大值导出生成拒门 fixture，运行旧整文件前应迁移，避免按 `Number.MAX_SAFE_INTEGER` 分配。此次只更新旧 `native-p4-git.test.ts` 的 stage 回执断言为原已显示 snapshot，新增测试采用小本地 fixture。

## 实际验证

- `npx --no-install vitest run tests/unit/host/native/native-integration-small-seams.test.ts`：9 项通过。fs／原子写／Git ports 全 mock，覆盖完整大设置、301 分钟、超过旧五秒的真实 pending、超过 1 MiB 阅读、坏 JSON 保源／明确重读恢复、shutdown 等实际读、普通写失败再操作、四种普通写无全仓前读、selection 无前读及超过旧 64 KiB 的 diff 完整接纳。
- 临时纯 Rust harness（`/tmp/integration-small-seams-rust.py`）直接提取当前 `Summary` 实现、`valid_status`／`valid_worktrees` 函数，以最小内存 DTO 用 `rustc --test` 编译执行：3 项通过。覆盖 600 行／600 worktrees／长字段和长摘要／未知 provider／原始字符。临时二进制与源码自动回收。
- 两个所属 Rust 文件另写生产上下文回归，涵盖长摘要与大 status／patch；本批未编译整个 GPUI crate，故这些 crate 内新增测试保持待父级集中执行。上述纯 harness 无 GUI／GPU 依赖，范围仅对应提取函数。
- 旧 `native-p4-git.test.ts` 仅按测试名称过滤执行本批更新的 stage 用例：1 项通过，22 项跳过；未运行其旧预算 fixture 集合。
- 指定源码与对应测试静态 `git diff --check` 通过。

未执行完整类型检查、全 build、全仓 suite、真实 profile／SDK／GUI／Git 写入／network；无安装、提交或发布。报告保留所有权外两处实际余链，供父级继续收口。
