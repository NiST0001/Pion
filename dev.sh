#!/usr/bin/env bash
# ============================================================================
# Oneiron 开发版启动脚本
#
# 用法:
#   ./dev.sh                    # 启动当前工作树的 GPUI 开发版（Linux Wayland）
#   ./dev.sh --native           # 兼容旧用法，等同 ./dev.sh
#   ./dev.sh --binary /绝对路径/pion-native-dev  # 复用已有原生二进制
#   ./dev.sh --probe-only       # 仅验证 sidecar 握手与关闭，无 GUI
#   ./dev.sh --branch           # 交互选择本地分支后启动
#   ./dev.sh --branch <name>    # 启动指定本地分支的现有工作树（也支持 -b / --branch=<name>）
#   ./dev.sh --help             # 查看用法
#
# 分支选择:
#   - 按最近提交列出本地分支，由已检出工作树内的 scripts/dev-native.mjs 启动
#   - 未检出或缺少原生入口时停止；不会切换分支、暂存改动或安装依赖
# ============================================================================
set -euo pipefail
if [[ "$0" == */* ]]; then CDPATH= cd -- "${0%/*}/"; fi

die() { printf '[dev] %s\n' "$*" >&2; exit 1; }

# --- 1. 参数解析 -------------------------------------------------------------
NATIVE_ARGS=()
BRANCH=""
PICK_BRANCH=0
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
    --x11|--debug-port|--reset) die "GPUI 启动器已移除 Electron 参数: $1" ;;
    --native) ;; # Compatibility alias: GPUI is the only launch path.
    --probe-only) NATIVE_ARGS+=("$1") ;;
    --binary)
      [[ "${2:-}" == /* ]] || die "--binary 需要绝对路径"
      NATIVE_ARGS+=("$1" "$2"); shift ;;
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
  if [[ ! "$WT" -ef . ]]; then
    CDPATH= cd -- "$WT" || die "目标工作树不可用: $WT"
    [[ -e .git && "$(git rev-parse --path-format=absolute --git-common-dir --is-inside-work-tree)" == "$REPO" ]] ||
      die "目标目录已不属于此仓库: $WT"
  fi
  [[ "$(git symbolic-ref --quiet HEAD)" == "$ref" ]] || die "目标工作树已不在分支 $BRANCH: $WT"
  printf '[dev] %s 已检出于 worktree: %q\n' "$BRANCH" "$WT"
fi

# --- 3. 启动所选工作树的原生入口 --------------------------------------------
# 直接调用原生入口，避免执行旧工作树可能保留的 Electron 启动器。
for parent in scripts native native/gpui; do
  [[ -d "$parent" && ! -L "$parent" ]] || die "所选工作树尚无原生开发入口: $PWD"
done
for entry in scripts/dev-native.mjs native/gpui/Cargo.toml; do
  [[ -f "$entry" && -r "$entry" && ! -L "$entry" ]] || die "所选工作树尚无原生开发入口或入口不可用: $PWD/$entry"
done
[[ -z "${ELECTRON_ARGS:-}" ]] || die "GPUI 启动器已移除 ELECTRON_ARGS"
export NODE_ENV=development
exec node scripts/dev-native.mjs "${NATIVE_ARGS[@]}"
