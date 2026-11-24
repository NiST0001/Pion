# #41：从 main 交接到 GPUI 开发入口

## 本机收据

从主工作树运行 `./dev.sh --branch feature/gpui-migration`，按启动器来源分账：

| 来源 | `dev.sh` blob | 离线结果 |
| --- | --- | --- |
| 本机 `main` 的已提交版本 `fd97ac5c013284427bb26b37ba2691e73adae4f6` | `4ee5a12132b6bc1fbd2663278c5ee6f0e4803c40` | 找到 GPUI 工作树并切换 cwd，但仍执行原脚本的 Electron 路径。记录到该工作树中的 `npx electron-vite dev`，未进入 GPUI 启动器。 |
| 本机 `main` 磁盘上的 `dev.sh`（已有未暂存改动） | `5f229e14b4235b92493bdc6f9c8fc366f3483686` | 命名分支交接通过。执行了目标的 `dev.sh` → `scripts/dev-native.mjs`，最终原生替身收到目标工作树 cwd、`--interactive`、本次暂存 Node 入口及隔离状态路径；无 Electron 或 npm 调用。 |
| GPUI 工作树的 `dev.sh` | `bc24cfa629fec1da5c82d3bf811f6f5bdc1ff2f1` | 已包含入口交接与按真实布局分流，生产脚本本轮无需修改。 |

真实主工作树仅用于读取、比对与快照；实际执行在一次性 Git 仓库及其登记的链接工作树进行。两份主线脚本原字节写入临时源分支后提交，启动前后复核源与目标的脚本字节、提交与分支。目标用真实 Bash/Node 启动器，SDK 预检、Cargo 和 Node 打包用离线替身。最终应用边界记录参数与 cwd；未启动 GUI、真实侧进程或执行真实编译。回归还验证目标入口缺失时明确退出，无 Electron 回退。覆盖显式命名选择，交互式编号菜单未执行。

已提交的 main 脚本在 `cd` 或 `git switch` 后继续执行原脚本：先检查 Electron 依赖，再显式 `exec npx electron-vite dev`。它不读取目标的 `dev.sh`，也不调用 `package.json` 的 `dev` 脚本。仅改 GPUI 入口无法接管这条调用；截获 Electron CLI 或安装钩子会引入额外的兼容路径，未采用。补丁将交接提前到依赖检查之前，常规调用无需增加参数。

主工作树当前的磁盘脚本已有该修复，仍未暂存；其解析器仍拒绝 `--binary` 和 `--probe-only`。两个已提交的脚本条目均为 `100644`，本机现有文件有执行权限；保留 Git 模式的干净检出可显式使用 `bash ./dev.sh`。

## 上游补丁（待授权，未应用）

下面的统一 diff 仅修改 `dev.sh`。它让跨分支启动执行目标的 `dev.sh`，保留源解析器已支持的参数及 Electron 同分支逻辑，无 GPUI 依赖。目标已有链接工作树或成功 `git switch` 时均走交接；进程证据覆盖前者。目标缺脚本时停止。

Git 可直接读取本页，或按下方命令导出独立的 `main-dev-sh-branch-handoff.patch`。两种形式都已对隔离目录里的 `main:dev.sh` 通过 `git apply --check`；实际应用只在隔离目录进行，结果与本机未暂存版本逐字节一致。上游获准应用时，从干净目标仓库根目录运行 `git apply --check /绝对路径/main-dev-sh-branch-handoff.patch`，通过后再运行 `git apply /绝对路径/main-dev-sh-branch-handoff.patch`。已有相同本地改动的工作树无需重复应用。

```diff
diff --git a/dev.sh b/dev.sh
index 4ee5a121..5f229e14 100644
--- a/dev.sh
+++ b/dev.sh
@@ -35,7 +35,13 @@ RESET=0
 DEBUG_PORT=""
 BRANCH=""
 PICK_BRANCH=0
+FORWARD_ARGS=()
 while [ $# -gt 0 ]; do
+  case "$1" in
+    -b|--branch|--branch=*) ;;
+    --debug-port|--binary) FORWARD_ARGS+=("$1" "${2:-}") ;;
+    *) FORWARD_ARGS+=("$1") ;;
+  esac
   case "$1" in
     --x11)        ELECTRON_EXTRA+=("--ozone-platform=x11") ;;
     --debug-port) DEBUG_PORT="${2:-}"; [ -n "$DEBUG_PORT" ] && ELECTRON_EXTRA+=("--remote-debugging-port=$DEBUG_PORT"); shift ;;
@@ -141,12 +147,16 @@ if [ "$PICK_BRANCH" -eq 1 ]; then
       echo "[dev] $BRANCH 已检出于 worktree: $WT"
       echo "[dev] 切换到该 worktree 启动（依赖体检与 --reset 将在该目录执行）"
       cd "$WT"
+      [ -f ./dev.sh ] || { echo "[dev] 目标工作树缺少 dev.sh，已停止启动" >&2; exit 1; }
+      exec bash ./dev.sh --branch "$BRANCH" "${FORWARD_ARGS[@]}"
     else
       if [ -n "$(git status --porcelain)" ]; then
         echo "[dev] 提示: 工作区有未提交改动，git switch 可携带则携带，冲突则拒绝"
       fi
       echo "[dev] 切换分支: ${CURRENT_BRANCH:-（detached）} → $BRANCH"
       git switch "$BRANCH"
+      [ -f ./dev.sh ] || { echo "[dev] 目标分支缺少 dev.sh，已停止启动" >&2; exit 1; }
+      exec bash ./dev.sh --branch "$BRANCH" "${FORWARD_ARGS[@]}"
     fi
   fi
 fi
```

## 导出与隔离验证

从 GPUI 仓库根目录运行。命令打印独立补丁的路径，保留临时目录供取件；真实主工作树只读。

```bash
(
  set -eu
  receipt="$PWD/docs/native/history/gpui-branch-handoff.md"
  tmp=$(mktemp -d)
  patch="$tmp/main-dev-sh-branch-handoff.patch"
  awk '/^```diff$/ { emit=1; next } emit && /^```$/ { exit } emit' "$receipt" > "$patch"
  mkdir "$tmp/base"
  git init -q "$tmp/base"
  git show fd97ac5c013284427bb26b37ba2691e73adae4f6:dev.sh > "$tmp/base/dev.sh"
  git -C "$tmp/base" apply --check "$receipt"
  git -C "$tmp/base" apply --check "$patch"
  git -C "$tmp/base" apply "$patch"
  test "$(git hash-object "$tmp/base/dev.sh")" = 5f229e14b4235b92493bdc6f9c8fc366f3483686
  printf '%s\n' "$patch"
)
```

获准执行离线回归时，设 `PION_LEGACY_DEV_SCRIPT` 为隔离验证里的 `base/dev.sh`，运行 `node --test --test-name-pattern='branch handoff' tests/native/dev-launcher.test.mjs`。复现历史缺陷时则指向未应用补丁的基线，并额外设 `PION_EXPECT_ELECTRON_FALLBACK=1`。这两个变量仅供测试选择输入；实际启动命令保持 `./dev.sh --branch feature/gpui-migration`。
