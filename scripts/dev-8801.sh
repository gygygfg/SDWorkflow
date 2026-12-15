#!/usr/bin/env bash
# 本机 UI 开发测试页：v2 后端 8801 + Vite 热更新 5173 + 自动重建 ui/dist。
#
#   scripts/dev-8801.sh              # 默认监听 Tailscale 100.* 地址；改前端热更新
#   scripts/dev-8801.sh --fresh      # 先清空测试数据目录再起
#   scripts/dev-8801.sh --no-seed    # 不自动灌演示数据
#   scripts/dev-8801.sh --host 0.0.0.0   # 监听所有网卡（谨慎：测试实例无鉴权）
#   scripts/dev-8801.sh --host 127.0.0.1 # 只监听回环
#   scripts/dev-8801.sh --port 8802  # 换后端端口（--vite-port 换前端端口）
#   scripts/dev-8801.sh --no-dist    # 不重建 ui/dist（8801 只服务上次构建）
#   scripts/dev-8801.sh --worker     # 启动作业 worker（默认关闭，避免真的调模型/扣费）
#   scripts/dev-8801.sh --no-watch   # 不监听后端源码（改 .rs 不自动重启）
#   scripts/dev-8801.sh --open       # 起好后用 xdg-open 打开 5173
#   scripts/dev-8801.sh --stop       # 停止本脚本启动的实例（按 PID 文件）
#   scripts/dev-8801.sh --help
#
# 安全边界（见 AGENTS.md）：
# - 仅本地/测试；SDW_HOME 必须在 /tmp 下（demo-seed 会清空该库）；
# - 测试实例用 --insecure-lan 监听 Tailscale/局域网，无鉴权；不要暴露到公网；
# - 演示数据是 ffmpeg 生成的占位素材，通过正常导入接口入库，不冒充模型生成，
#   也不用于打包/验收。
#
# 默认地址：优先 Tailscale 的 100.* IPv4（`tailscale ip -4`），找不到再 0.0.0.0。
# 前端：http://<host>:5173/（HMR）   成品：http://<host>:8801/ui/
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD

HOST=""
PORT=8801
VITE_PORT=5173
HOME_DIR="${SDW_HOME:-/tmp/opencode/sdw-ui-dev}"
SEED=auto          # auto | always | never
FRESH=0
DIST=1
WATCH=1
OPEN=0
NO_WORKER=1        # 默认不跑 worker：演示库里的 queued 作业不会真的调模型
STOP=0

usage() {
  awk 'NR > 1 { if ($0 !~ /^#/) exit; sub(/^# ?/, ""); print }' "$0"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --fresh) FRESH=1 ;;
    --seed) SEED=always ;;
    --no-seed) SEED=never ;;
    --dist) DIST=1 ;;
    --no-dist) DIST=0 ;;
    --watch) WATCH=1 ;;
    --no-watch) WATCH=0 ;;
    --open) OPEN=1 ;;
    --no-worker) NO_WORKER=1 ;;
    --worker) NO_WORKER=0 ;;
    --stop) STOP=1 ;;
    --host)
      [ $# -ge 2 ] || { echo "--host 需要参数" >&2; exit 2; }
      HOST=$2; shift ;;
    --port)
      [ $# -ge 2 ] || { echo "--port 需要参数" >&2; exit 2; }
      PORT=$2; shift ;;
    --vite-port)
      [ $# -ge 2 ] || { echo "--vite-port 需要参数" >&2; exit 2; }
      VITE_PORT=$2; shift ;;
    --home)
      [ $# -ge 2 ] || { echo "--home 需要参数" >&2; exit 2; }
      HOME_DIR=$2; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "未知参数：$1" >&2; usage; exit 2 ;;
  esac
  shift
done

# ---------------------------------------------------------------- 停止旧实例
PID_FILE="$HOME_DIR/dev-8801.pid"
if [ "$STOP" = 1 ]; then
  if [ ! -f "$PID_FILE" ]; then
    echo "没有 PID 文件：$PID_FILE" >&2
    exit 1
  fi
  pid="$(cat "$PID_FILE" 2>/dev/null || true)"
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    echo "==> 停止开发实例 $pid"
    kill -TERM -"$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
    for _ in $(seq 1 50); do
      kill -0 "$pid" 2>/dev/null || break
      sleep 0.1
    done
    kill -KILL -"$pid" 2>/dev/null || true
  fi
  rm -f "$PID_FILE"
  echo "==> 已停止"
  exit 0
fi

# ---------------------------------------------------------------- 安全检查
case "$HOME_DIR" in
  /tmp/*) ;;
  *)
    if [ "${SDW_DEV_ALLOW_HOME:-0}" != "1" ]; then
      cat >&2 <<EOF
拒绝启动：SDW_HOME=$HOME_DIR 不在 /tmp 下。
demo-seed 会清空该库的所有工程，只能用测试目录。
确实要用请显式设置 SDW_DEV_ALLOW_HOME=1。
EOF
      exit 1
    fi
    ;;
esac

command -v curl >/dev/null || { echo "缺少 curl" >&2; exit 1; }
command -v cargo >/dev/null || { echo "缺少 cargo" >&2; exit 1; }

# ---------------------------------------------------------------- 监听地址
if [ -z "$HOST" ]; then
  if command -v tailscale >/dev/null; then
    HOST="$(tailscale ip -4 2>/dev/null | head -1 || true)"
  fi
  [ -n "$HOST" ] || HOST=0.0.0.0
fi
case "$HOST" in
  0.0.0.0|::|"[::]") PROBE_HOST=127.0.0.1; LAN=1 ;;
  127.0.0.1|localhost) PROBE_HOST=127.0.0.1; LAN=0 ;;
  *) PROBE_HOST=$HOST; LAN=1 ;;
esac
BASE="http://$PROBE_HOST:$PORT"
VITE_URL="http://$PROBE_HOST:$VITE_PORT/"

if [ "$FRESH" = 1 ]; then
  echo "==> 清空测试数据目录 $HOME_DIR"
  rm -rf "$HOME_DIR"
fi
mkdir -p "$HOME_DIR/logs"

export SDW_HOME="$HOME_DIR"
export SDW_ADDR="$HOST:$PORT"
export SDW_UI_DIR="$ROOT/ui/dist"
export SDW_P2P=0 SDW_RELAY_ENROLL=0 SDW_PRELOAD_AUTO=0 SDW_AUTO_BOOTSTRAP=0
export SDW_PROXY_TARGET="$BASE"
# 测试实例：Tailscale 内网无鉴权；只允许测试目录。
export SDW_DEV_ALLOW_HOME="${SDW_DEV_ALLOW_HOME:-0}"

LOG_DIR="$HOME_DIR/logs"
BACKEND_LOG="$LOG_DIR/dev-backend.log"
VITE_LOG="$LOG_DIR/dev-vite.log"
DIST_LOG="$LOG_DIR/dev-dist.log"

port_busy() {
  (exec 3<>"/dev/tcp/$PROBE_HOST/$1") 2>/dev/null || return 1
  exec 3<&- 3>&-
  return 0
}

health_ok() {
  curl -sf -m 2 "$BASE/health" >/dev/null 2>&1
}

have_setsid=0
command -v setsid >/dev/null && have_setsid=1

start_group() {
  local log=$1
  shift
  if [ "$have_setsid" = 1 ]; then
    setsid "$@" >>"$log" 2>&1 &
  else
    "$@" >>"$log" 2>&1 &
  fi
  echo $!
}

stop_group() {
  local pid=${1:-}
  [ -n "$pid" ] || return 0
  if kill -0 "$pid" 2>/dev/null; then
    if [ "$have_setsid" = 1 ]; then
      kill -TERM -"$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null || true
    else
      kill -TERM "$pid" 2>/dev/null || true
    fi
    for _ in $(seq 1 50); do
      kill -0 "$pid" 2>/dev/null || break
      sleep 0.1
    done
    if kill -0 "$pid" 2>/dev/null; then
      if [ "$have_setsid" = 1 ]; then
        kill -KILL -"$pid" 2>/dev/null || true
      else
        kill -KILL "$pid" 2>/dev/null || true
      fi
    fi
  fi
  wait "$pid" 2>/dev/null || true
}

check_children() {
  if [ -n "${VITE_PID:-}" ] && ! kill -0 "$VITE_PID" 2>/dev/null; then
    echo "Vite 已退出，最后 30 行日志：" >&2
    tail -n 30 "$VITE_LOG" >&2 || true
    exit 1
  fi
  if [ -n "${BACKEND_PID:-}" ] && ! kill -0 "$BACKEND_PID" 2>/dev/null; then
    echo "后端已退出，最后 30 行日志：" >&2
    tail -n 30 "$BACKEND_LOG" >&2 || true
    exit 1
  fi
}

BACKEND_PID=""
VITE_PID=""
DIST_PID=""
CLEANED=0
cleanup() {
  [ "$CLEANED" = 1 ] && return 0
  CLEANED=1
  trap - INT TERM EXIT
  echo
  echo "==> 停止开发环境"
  stop_group "$VITE_PID"
  stop_group "$DIST_PID"
  stop_group "$BACKEND_PID"
  rm -f "$PID_FILE"
  echo "==> 已停止（日志：$LOG_DIR）"
}
trap cleanup INT TERM EXIT
echo $$ >"$PID_FILE"

# ---------------------------------------------------------------- 后端
if health_ok; then
  echo "端口 $PORT 上已经有 sdwd 在运行：$BASE/ui/" >&2
  echo "先停掉它（scripts/dev-8801.sh --stop），或换端口 --port 8802。" >&2
  exit 1
fi
if port_busy "$PORT"; then
  echo "端口 $PORT 被其他程序占用。" >&2
  echo "换一个端口：scripts/dev-8801.sh --port 8802" >&2
  exit 1
fi

BIN="$ROOT/target/debug/sdwd"
echo "==> 构建 sdwd（debug）"
cargo build -p sdwd >/dev/null
[ -x "$BIN" ] || { echo "没有构建出 $BIN" >&2; exit 1; }

start_backend() {
  local -a cmd=("$BIN" --insecure-lan)
  [ "$NO_WORKER" = 1 ] && cmd+=(--no-worker)
  echo "==> 启动后端：${cmd[*]}（$SDW_ADDR）" | tee -a "$BACKEND_LOG"
  BACKEND_PID=$(start_group "$BACKEND_LOG" "${cmd[@]}")
}

wait_backend() {
  local i
  for i in $(seq 1 180); do
    if health_ok; then return 0; fi
    if [ -n "$BACKEND_PID" ] && ! kill -0 "$BACKEND_PID" 2>/dev/null; then
      echo "后端进程已退出，最后 40 行日志：" >&2
      tail -n 40 "$BACKEND_LOG" >&2 || true
      return 1
    fi
    sleep 1
  done
  echo "等待 $BASE/health 超时（180s），最后 40 行日志：" >&2
  tail -n 40 "$BACKEND_LOG" >&2 || true
  return 1
}

start_backend
wait_backend || exit 1
echo "==> 后端就绪：$BASE/ui/"

# ---------------------------------------------------------------- 演示数据
if [ "$SEED" != "never" ]; then
  n=$(curl -s -m 5 "$BASE/api/v1/projects" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(len(d.get("data", [])))' 2>/dev/null || echo 0)
  if [ "$SEED" = "auto" ] && [ "$n" != "0" ]; then
    echo "==> 已有 $n 个工程，跳过 demo-seed（强制重灌：--seed）"
  elif ! command -v python3 >/dev/null; then
    echo "==> 跳过 demo-seed：缺少 python3"
  elif ! command -v ffmpeg >/dev/null; then
    echo "==> 跳过 demo-seed：缺少 ffmpeg"
  else
    echo "==> 灌演示数据（ffmpeg 占位素材，通过正常导入接口入库，仅 UI 调试）"
    args=(--url "$BASE" --home "$HOME_DIR")
    [ "$SEED" = "auto" ] && args+=(--no-purge)
    python3 scripts/demo-seed.py "${args[@]}" || echo "!! demo-seed 失败（可 --no-seed 起空库）" >&2
  fi
fi

# ---------------------------------------------------------------- 前端
if [ "$DIST" = 1 ]; then
  echo "==> 启动 ui/dist 自动重建"
  DIST_PID=$(start_group "$DIST_LOG" bash -c "cd '$ROOT/ui' && exec npx vite build --watch --logLevel warn")
fi

if port_busy "$VITE_PORT"; then
  echo "前端端口 $VITE_PORT 已被占用：先停掉占用进程，或加 --vite-port 8802。" >&2
  exit 1
fi

echo "==> 启动 Vite 热更新（$VITE_URL）"
VITE_PID=$(start_group "$VITE_LOG" bash -c "cd '$ROOT/ui' && exec npx vite --host '$HOST' --port '$VITE_PORT' --strictPort")

vite_ready=0
for _ in $(seq 1 60); do
  if curl -sf -m 2 "$VITE_URL" >/dev/null 2>&1; then vite_ready=1; break; fi
  sleep 1
done
if [ "$vite_ready" != 1 ]; then
  echo "Vite 启动失败，最后 30 行日志：" >&2
  tail -n 30 "$VITE_LOG" >&2 || true
  exit 1
fi

if [ "$OPEN" = 1 ] && command -v xdg-open >/dev/null; then
  xdg-open "$VITE_URL" >/dev/null 2>&1 || true
fi

LAN_LINES=""
if [ "$HOST" = "0.0.0.0" ]; then
  LAN_LINES="  所有网卡均可访问（$HOST）；测试实例无鉴权，只应在可信网络使用。"
else
  LAN_LINES="  监听 $HOST（测试实例无鉴权，只应在 Tailscale/可信网络使用）。"
fi

cat <<EOF

────────────────────────────────────────
 热更新（推荐）：$VITE_URL
 成品 8801    ：$BASE/ui/
 监听地址     ：$HOST（后端 $PORT / 前端 $VITE_PORT）
$LAN_LINES
 数据目录     ：$HOME_DIR
 日志         ：$LOG_DIR
 停止         ：scripts/dev-8801.sh --stop   （或 Ctrl-C）
────────────────────────────────────────

EOF

# ---------------------------------------------------------------- 后端自动重启
if [ "$WATCH" = 1 ]; then
  STAMP="$HOME_DIR/.dev-watch-stamp"
  touch "$STAMP"
  while true; do
    sleep 1
    check_children
    changed=$(find crates config Cargo.toml -type f \( -name '*.rs' -o -name '*.toml' -o -name '*.yaml' \) -newer "$STAMP" -print -quit 2>/dev/null || true)
    [ -n "$changed" ] || continue
    sleep 0.5
    touch "$STAMP"
    echo "==> 检测到 $changed 变化，重启后端（会中断当前作业）"
    stop_group "$BACKEND_PID"
    if cargo build -p sdwd >/dev/null 2>&1; then
      start_backend
      if wait_backend; then
        echo "==> 后端已重启：$BASE/health"
      else
        echo "!! 后端重启失败，继续监听下一次修改" >&2
      fi
    else
      echo "!! cargo build 失败，保持旧进程" >&2
      start_backend
      wait_backend || true
    fi
  done
else
  while true; do
    sleep 1
    check_children
  done
fi
