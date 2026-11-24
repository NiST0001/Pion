#!/usr/bin/env bash
# ============================================================================
# Pion 开发版启动脚本
#
# 用法:
#   ./dev.sh                    # 启动当前工作树：有 native/gpui/ 则启动原生光追，否则 Electron
#   ./dev.sh --native           # 要求使用原生入口
#   ./dev.sh --binary /绝对路径/pion-native-dev  # 原生工作树复用已有二进制
#   ./dev.sh --probe-only        # 原生工作树仅验证 sidecar 握手与关闭
#   ./dev.sh --x11              # 经 XWayland 运行（规避 wayland+vulkan 告警）
#   ./dev.sh --debug-port 9333  # 开启 CDP 远程调试端口
#   ./dev.sh --reset            # 清空 out/ 缓存后启动
#   ./dev.sh --branch           # 交互选择本地分支后启动
#   ./dev.sh --branch <name>    # 启动指定本地分支的现有工作树
#
# 分支选择:
#   - 按最近提交列出本地分支；仅启动已检出的工作树，由其 dev.sh 处理启动参数
#   - 分支未检出时停止；不会切换分支或暂存改动
#
# 环境变量:
#   ELECTRON_ARGS="..."         # 追加传给 electron 的参数（空格分隔）
#
#   脚本自动处理:
#   - 强制 NODE_ENV=development（本机 shell 常驻 production 会干扰 vite 判断）
#   - 依赖体检：node_modules 缺失或不完整则自动安装；Electron 缺二进制经镜像
#     补装，包损坏则重装
# ============================================================================
set -euo pipefail
if [[ "$0" == */* ]]; then CDPATH= cd -- "${0%/*}/"; fi

die() { printf '[dev] %s\n' "$*" >&2; exit 1; }

# --- 1. 参数解析 -------------------------------------------------------------
ELECTRON_EXTRA=()
NATIVE=auto
NATIVE_EXTRA=()
RESET=0
BRANCH=""
PICK_BRANCH=0
FORWARD_ARGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    -b|--branch|--branch=*)
      (( PICK_BRANCH == 0 )) || die "只能指定一次 --branch"
      PICK_BRANCH=1
      if [[ "$1" == --branch=* ]]; then
        BRANCH="${1#*=}"
        [[ -n "$BRANCH" ]] || die "--branch= 需要分支名"
      elif [[ $# -ge 2 && "$2" != -* ]]; then
        BRANCH="$2"
        [[ -n "$BRANCH" ]] || die "--branch 的分支名为空"
        shift
      fi ;;
    --x11) ELECTRON_EXTRA+=("--ozone-platform=x11"); FORWARD_ARGS+=("$1") ;;
    --debug-port)
      [[ "${2:-}" =~ ^[0-9]{1,5}$ ]] && (( 10#$2 <= 65535 )) || die "--debug-port 需要 0–65535 的十进制端口"
      ELECTRON_EXTRA+=("--remote-debugging-port=$2")
      FORWARD_ARGS+=("$1" "$2"); shift ;;
    --reset) RESET=1; FORWARD_ARGS+=("$1") ;;
    --native) NATIVE=1; FORWARD_ARGS+=("$1") ;;
    --probe-only) NATIVE_EXTRA+=("$1"); FORWARD_ARGS+=("$1") ;;
    --binary)
      [[ "${2:-}" == /* ]] || die "--binary 需要绝对路径"
      NATIVE_EXTRA+=("$1" "$2"); FORWARD_ARGS+=("$1" "$2"); shift ;;
    -h|--help) awk 'NR == 1 {next} /^#/ {sub(/^# ?/, ""); print; next} {exit}' ./dev.sh; exit 0 ;;
    *) die "未知参数: $1（使用 --help 查看用法）" ;;
  esac
  shift
done

# --- 2. 分支选择（可选） ------------------------------------------------------
if (( PICK_BRANCH )); then
  [[ -n "$BRANCH" || -t 0 ]] || die "非交互终端，请使用: ./dev.sh --branch <分支名>"
  REPO="$(git rev-parse --path-format=absolute --git-common-dir --is-inside-work-tree)" &&
    [[ "$REPO" == *$'\ntrue' ]] || die "当前目录不是 Git 工作树，无法使用 --branch"

  # NUL 保留路径原字节；末尾标记验证 Git 成功，mapfile 本身不传递 Git 的退出码。
  mapfile -d '' -t WORKTREE_FIELDS < <(git worktree list --porcelain -z && printf 'ok\0')
  declare -A WORKTREES=()
  field=""
  wt=""
  for field in "${WORKTREE_FIELDS[@]}"; do
    case "$field" in
      '') wt="" ;;
      worktree\ *) wt="${field#worktree }" ;;
      branch\ refs/heads/*)
        ref="${field#branch }"
        # 同一分支出现在多个工作树时，不猜测目标。
        if [[ ${WORKTREES[$ref]+set} ]]; then WORKTREES["$ref"]=""; else WORKTREES["$ref"]="$wt"; fi ;;
    esac
  done
  [[ "$field" == ok ]] || die "读取 Git 工作树列表失败"

  if [[ -z "$BRANCH" ]]; then
    BRANCH_LIST="$(git for-each-ref --sort=-committerdate --format='%(refname)%09%(committerdate:relative)' refs/heads)" ||
      die "读取本地分支列表失败"
    [[ -n "$BRANCH_LIST" ]] || die "没有可选择的本地分支"
    mapfile -t BRANCH_LINES <<< "$BRANCH_LIST"
    echo "[dev] 本地分支（按最近提交排序）:"
    idx=0
    for line in "${BRANCH_LINES[@]}"; do
      ref="${line%%$'\t'*}"
      wt="${WORKTREES[$ref]-}"
      case "$wt" in
        '') mark="  （无可用工作树）" ;;
        *) if [[ "$wt" -ef . ]]; then mark="  ← 当前"; else printf -v mark '  → worktree: %q' "$wt"; fi ;;
      esac
      printf '  %2d) %-30s（%s）%s\n' "$((++idx))" "${ref#refs/heads/}" "${line#*$'\t'}" "$mark"
    done
    printf '   0) 取消\n[dev] 请输入编号: '
    read -r CHOICE || { printf '\n'; die "已取消"; }
    # 先去掉前导零，再检查长度及范围，避免八进制和整数溢出。
    CHOICE="${CHOICE#"${CHOICE%%[!0]*}"}"
    case "$CHOICE" in q|Q|'') die "已取消" ;; esac
    [[ "$CHOICE" =~ ^[1-9][0-9]*$ && ${#CHOICE} -le ${#idx} ]] && (( CHOICE <= idx )) || die "无效编号: $CHOICE"
    line="${BRANCH_LINES[CHOICE-1]}"
    ref="${line%%$'\t'*}"
    BRANCH="${ref#refs/heads/}"
  fi

  ref="refs/heads/$BRANCH"
  git show-ref --verify --quiet -- "$ref" || die "本地分支不存在: $BRANCH"
  WT="${WORKTREES[$ref]-}"
  [[ -n "$WT" ]] || die "分支 $BRANCH 没有唯一的已检出工作树，请先准备工作树"
  if [[ "$WT" -ef . ]]; then
    HANDOFF=0
  else
    HANDOFF=1
    CDPATH= cd -- "$WT" || die "目标工作树不可用: $WT"
    [[ -e .git && "$(git rev-parse --path-format=absolute --git-common-dir --is-inside-work-tree)" == "$REPO" ]] ||
      die "目标目录已不属于此仓库: $WT"
  fi
  [[ "$(git symbolic-ref --quiet HEAD)" == "$ref" ]] || die "目标工作树已不在分支 $BRANCH: $WT"
  if (( HANDOFF )); then
    [[ -f ./dev.sh && -r ./dev.sh && ! -L ./dev.sh ]] || die "目标工作树缺少 dev.sh 或入口不可用: $WT"
    printf '[dev] %s 已检出于 worktree: %q\n' "$BRANCH" "$WT"
    # 已验证目标分支；旧版启动器也只接收其本地启动参数。
    exec "$BASH" ./dev.sh "${FORWARD_ARGS[@]}"
  fi
  echo "[dev] 已在分支 $BRANCH"
fi

# --- 3. 本地启动环境 ---------------------------------------------------------
export NODE_ENV=development
if [ -n "${ELECTRON_ARGS:-}" ]; then
  # shellcheck disable=SC2206
  ELECTRON_EXTRA+=($ELECTRON_ARGS)
fi

# 依据所选工作树的真实布局分流，不按分支名称猜测前端。
# 原生布局存在但入口损坏时明确失败，避免意外启动 Electron。
if [ "$NATIVE" = auto ]; then
  if [ -d native/gpui ]; then NATIVE=1; else NATIVE=0; fi
fi
# 原生入口复用上方分支/worktree选择；在任何 Electron 安装或缓存删除前分流。
if [ "$NATIVE" -eq 1 ]; then
  if [ "$RESET" -eq 1 ] || [ "${#ELECTRON_EXTRA[@]}" -gt 0 ]; then
    echo "[dev] 原生光追工作树支持 --branch、--native、--binary 和 --probe-only；Electron 参数请移除" >&2
    exit 1
  fi
  if [ ! -f scripts/dev-native.mjs ] || [ ! -f native/gpui/Cargo.toml ]; then
    echo "[dev] 所选工作树尚无原生开发入口" >&2
    exit 1
  fi
  exec node scripts/dev-native.mjs "${NATIVE_EXTRA[@]}"
fi
if [ "${#NATIVE_EXTRA[@]}" -gt 0 ]; then
  echo "[dev] --binary 和 --probe-only 仅用于原生工作树，请用 --branch 选择对应工作树" >&2
  exit 1
fi

# --- 4. 依赖体检 -------------------------------------------------------------
# 用 require.resolve 而非文件存在性检查：空文件/占位 node_modules 骗得过
# [ -f package.json ]，但骗不过模块解析
if ! node -e "require.resolve('electron-vite'); require.resolve('react'); require.resolve('vite')" >/dev/null 2>&1; then
  echo "[dev] node_modules 缺失或不完整，安装依赖（约 1-2 分钟）..."
  npm install --include=dev --no-audit --no-fund
fi
if [ ! -x node_modules/electron/dist/electron ]; then
  if [ -f node_modules/electron/install.js ]; then
    echo "[dev] Electron 二进制缺失（安装脚本被 npm 白名单拦截），经镜像补装..."
    # 直接 node 调用不会继承 .npmrc 的镜像配置，显式传递
    if [ -z "${ELECTRON_MIRROR:-}" ]; then
      mirror="$(npm config get electron_mirror 2>/dev/null || true)"
      [ -n "$mirror" ] && [ "$mirror" != "undefined" ] && export ELECTRON_MIRROR="$mirror"
    fi
    node node_modules/electron/install.js
  else
    echo "[dev] electron 包不完整，重装 electron（约 1-2 分钟）..."
    npm install electron --no-save --no-audit --no-fund
  fi
fi
if [ ! -x node_modules/electron/dist/electron ]; then
  echo "[dev] Electron 二进制仍缺失（安装脚本可能被 npm 白名单拦截），请手动执行: node node_modules/electron/install.js" >&2
  exit 1
fi

# --- 5. 可选清缓存 -----------------------------------------------------------
if [ "$RESET" -eq 1 ]; then
  echo "[dev] 清空 out/ 构建缓存..."
  rm -rf out
fi

# --- 6. 启动 -----------------------------------------------------------------
echo "[dev] 启动 electron-vite dev（NODE_ENV=$NODE_ENV，目录: $(pwd)）..."
if [ "${#ELECTRON_EXTRA[@]}" -gt 0 ]; then
  echo "[dev] electron 附加参数: ${ELECTRON_EXTRA[*]}"
  exec npx electron-vite dev -- "${ELECTRON_EXTRA[@]}"
fi
exec npx electron-vite dev
