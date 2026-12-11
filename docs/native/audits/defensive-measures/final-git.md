# Git／分支及会话整理收尾

范围：A09、A10、B02、B09、C15、C16。修改前检查工作树，保留既有改动；复核 AGENTS 与功能约束中 Git／会话整理章节。仅修改分配的实现、`session.ts` 实际对应的 `sessions.ts` 和隔离 mock 回归；共享台账、Bridge、registry 未改。

## 逐项实账

| ID | 本轮实际处理 | 保留与交接 |
|---|---|---|
| A09 | `sessions.ts` 删除 `unknownMutation` 的后续全域禁写；本次 unknown／partial 仍返回原事实，下一次明确操作可继续。organization 保存成功后省去发布端再次 assertCurrent；`session-rewind.ts` 的 recover 成功也直接返回原结果。 | `session-source.ts` 原 pending／journal／effect owner 已核：真实请求期间持槽，已提交或已发布事实进入私有 journal；显示采用仍核原选择。未重放原事务。 |
| A10 | `git-source.ts::owned` 删除 finally 中的发布 owner 检查，避免成功写被退休显示改判失败；helper 的 runner reject／close reject 沿本次收口。成功 `worktree add` 在原 helper 后置发布报错时保留创建事实；rename 的成功 close 同样保留。 | 原 pending 集合、withMutation、实际 runner Promise、FD 收尾与命令结果保留；无 never Promise、跨 source quarantine 或自动重试。 |
| B02 | helper 保原真正 mutation lane，删除每次写前对整份 registry／所有 worktree HEAD 的重复核验；创建仍用实际请求工作树的捕获 HEAD。 | Bridge／`worktree-source.ts` 的外部生命周期和 backend 范围属于父任务接线，未越权修改；其余全后台门须由父任务合并核清。 |
| B09 | 会话整理普通 invoke／record 失败释放本次域槽；成功组织写保事实。继续核现有精确 target、选择 epoch／intent、原组织 CAS 与真实在途。 | Rust 菜单／导航及跨会话 Select ACK 归并行 UI 工作，本文未将其记为本轮完成。 |
| C15 | 普通 Git 写退出 adapter 的全 source capture；stage／unstage 不要求原整仓 source／snapshot 相同，按当前实际目标文件调用。applySelection 保本次真实 patch digest，并按完全相同 patch 的 hunk／line 结构映射新 snapshot ID，允许无关文件变化。source capture 退出 ignored／全部 tracked bytes／所有 refs／全登记扫描与双轮 metadata；保实际冲突文件和 admin 信息。worktree 写复用已发布意图及实际登记参数，省去状态／source 再读。 | 破坏性 discard 和 commit 的已发布 snapshot 检查仍在；原 `src/main/git-service.ts::{getStatusInternal,assertSnapshot}` 还会 fingerprint 全部 unstaged 文件，stage／selection 调用原服务仍经过此公共读取。该文件未分配给本子任务，须由父任务扩展该文件所有权后收尾，C15 尚有这一实质余链。 |
| C16 | `branch-delete.ts` 退出 merge-base、含 ignored 的全 clean、祖先路径 stamp、唯一登记、主／目标 HEAD／common-dir 多轮预检及删除后重复 FS 检查；直接 `worktree remove -- <cwd>` 后 `branch -d -- <branch>`，分支删除失败保部分成功。普通 rename 直接 `branch -m <old> <new>`；domain/helper 删除 clean、操作 marker、refs 前缀冲突、唯一登记等业务前置。创建删除每轮整份登记复查也已退出。 | 无 force、`-D` 或重试；Git 自身处理脏树／锁定树／主树／分支合并／引用冲突规则。保用户明确动作、实际 cwd／branch、历史退役工作流资料保留、权限与真正 mutation lane。 |

## 验证

执行七个隔离 mock 测试文件，共 118 项通过：

- `branch-delete.test.ts`：更新旧预检回归为 Git 自身拒绝、非 force argv、实际 pending、局部失败及历史资料保留；完整 mock，无真实 Git 命令。
- `native-final-git.test.ts`：只记录 mock Git argv；覆盖非 force 删除、Git 删除拒绝后的下一次明确操作、branch -d 部分成功、rename 无 clean 前置、成功 create 后发布退休。
- `native-p4-git.test.ts`：含无关 source／snapshot 与冲突变化下的目标 stage、脏工作树 rename。
- `native-p4-git-source.test.ts`：mock runner 与临时隔离文件；含 ignored bytes 退出 source、精确 patch 跨 snapshot ID 映射、真实 pending／失败／成功后置错误。
- `native-p4-worktree-helper.test.ts`、`native-p4-session-source.test.ts`、`native-p4-sessions.test.ts`：原 owner／lease／journal 收尾与后续明确动作，新增组织写成功后显示退休回归。

定向 `git diff --check` 通过。未执行真实 Git 写入、SDK、网络、GUI、profile、类型检查或完整构建。既有历史收据保各自快照。
