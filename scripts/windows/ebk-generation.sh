#!/usr/bin/env bash
# Run the real Rune image -> video generation flow inside an ephemeral Windows VM.
#
# This wrapper never creates placeholder media. It requires a real Ark credential,
# a Windows installer, a reusable EBK golden disk, Docker, /dev/kvm and /dev/net/tun.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
EBK_RUN="${EBK_RUN:-/root/.config/opencode/skills/ebk-run/scripts/ebk-run.mjs}"
EBK_ENV="${EBK_ENV:-/root/.config/opencode/skills/ebk-environment/scripts/ebk-env.mjs}"
GOLDEN="${SDW_EBK_GOLDEN:-/srv/ebk/verify-win11/goldens/w11base}"
SETUP=""
ENV_FILE=""
WORKDIR="${SDW_EBK_WORKDIR:-$REPO/dist/ebk-generation}"
RUN_ID=""
KEEP=0
NO_VIDEO=0
TEST_TIMEOUT_MIN="${SDW_EBK_TEST_TIMEOUT_MIN:-45}"
WEB_PORT="${SDW_EBK_WEB_PORT:-8170}"
RDP_PORT="${SDW_EBK_RDP_PORT:-3490}"
BIN_DIR="${SDW_EBK_BIN_DIR:-/srv/ebk/files}"

usage() {
  cat <<'EOF'
Usage: scripts/windows/ebk-generation.sh [options]

Options:
  --setup <path>             Windows installer; default: newest *-setup.exe under dist/
  --env-file <path>          .env file containing ARK_API_KEY (or DOUBAO_API_KEY)
  --golden <dir>             EBK Windows golden storage dir
  --workdir <dir>            Base output directory
  --run-id <id>              EBK run id (letters, digits, dot, underscore, hyphen)
  --test-timeout-min <n>     Guest timeout in minutes (default: 45)
  --web-port <port>          noVNC host port (default: 8170)
  --rdp-port <port>          RDP host port (default: 3490)
  --keep                     Keep the EBK container/storage for inspection
  --no-video                 Disable noVNC recording
  -h, --help                 Show this help

Credential variables may come from the process environment or --env-file:
  ARK_API_KEY (preferred) or DOUBAO_API_KEY
  ARK_BASE_URL
  SDW_GEN_IMAGE_MODEL
  SDW_GEN_VIDEO_MODEL
  SDW_GEN_TEXT_MODEL
  SDW_GEN_SEED

The credential is copied only into a chmod 600 temporary OEM env file and is
removed when this script exits. It is never printed or copied into test artifacts.
EOF
}

die() {
  echo "ERROR: $*" >&2
  exit 2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --setup)
      [[ $# -ge 2 ]] || die "--setup needs a path"
      SETUP="$2"
      shift 2
      ;;
    --env-file)
      [[ $# -ge 2 ]] || die "--env-file needs a path"
      ENV_FILE="$2"
      shift 2
      ;;
    --golden)
      [[ $# -ge 2 ]] || die "--golden needs a path"
      GOLDEN="$2"
      shift 2
      ;;
    --workdir)
      [[ $# -ge 2 ]] || die "--workdir needs a path"
      WORKDIR="$2"
      shift 2
      ;;
    --run-id)
      [[ $# -ge 2 ]] || die "--run-id needs a value"
      RUN_ID="$2"
      shift 2
      ;;
    --test-timeout-min)
      [[ $# -ge 2 ]] || die "--test-timeout-min needs a number"
      TEST_TIMEOUT_MIN="$2"
      shift 2
      ;;
    --web-port)
      [[ $# -ge 2 ]] || die "--web-port needs a number"
      WEB_PORT="$2"
      shift 2
      ;;
    --rdp-port)
      [[ $# -ge 2 ]] || die "--rdp-port needs a number"
      RDP_PORT="$2"
      shift 2
      ;;
    --keep)
      KEEP=1
      shift
      ;;
    --no-video)
      NO_VIDEO=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown option: $1"
      ;;
  esac
done

trim() {
  local value="$1"
  value="${value#"${value%%[![:space:]]*}"}"
  value="${value%"${value##*[![:space:]]}"}"
  printf '%s' "$value"
}

has_newline() {
  [[ "$1" == *$'\n'* || "$1" == *$'\r'* ]]
}

declare -A FILE_ENV=()
if [[ -n "$ENV_FILE" ]]; then
  [[ -r "$ENV_FILE" ]] || die "env file is not readable: $ENV_FILE"
  while IFS= read -r raw || [[ -n "$raw" ]]; do
    line="$(trim "$raw")"
    [[ -z "$line" || "$line" == \#* ]] && continue
    if [[ "$line" == export[[:space:]]* ]]; then
      line="${line#export}"
      line="$(trim "$line")"
    fi
    [[ "$line" == *=* ]] || continue
    key="$(trim "${line%%=*}")"
    value="$(trim "${line#*=}")"
    if [[ ${#value} -ge 2 ]]; then
      if [[ "${value:0:1}" == '"' && "${value: -1}" == '"' ]]; then
        value="${value:1:${#value}-2}"
      elif [[ "${value:0:1}" == "'" && "${value: -1}" == "'" ]]; then
        value="${value:1:${#value}-2}"
      fi
    fi
    case "$key" in
      ARK_API_KEY|DOUBAO_API_KEY|ARK_BASE_URL|SDW_GEN_IMAGE_MODEL|SDW_GEN_VIDEO_MODEL|SDW_GEN_TEXT_MODEL|SDW_GEN_SEED)
        FILE_ENV["$key"]="$value"
        ;;
    esac
  done < "$ENV_FILE"
fi

get_setting() {
  local name="$1"
  local current="${!name:-}"
  if [[ -n "$current" ]]; then
    printf '%s' "$current"
    return
  fi
  printf '%s' "${FILE_ENV[$name]:-}"
}

ARK_KEY="$(get_setting ARK_API_KEY)"
DOUBAO_KEY="$(get_setting DOUBAO_API_KEY)"
ARK_BASE_URL_VALUE="$(get_setting ARK_BASE_URL)"
IMAGE_MODEL_VALUE="$(get_setting SDW_GEN_IMAGE_MODEL)"
VIDEO_MODEL_VALUE="$(get_setting SDW_GEN_VIDEO_MODEL)"
TEXT_MODEL_VALUE="$(get_setting SDW_GEN_TEXT_MODEL)"
SEED_VALUE="$(get_setting SDW_GEN_SEED)"

if [[ -z "$SETUP" ]]; then
  SETUP="$(find "$REPO/dist/installers" "$REPO/dist/windows" \
      -maxdepth 1 -type f -name '*-setup.exe' -printf '%T@ %p\n' 2>/dev/null \
    | sort -nr | head -n 1 | cut -d' ' -f2- || true)"
  if [[ -z "$SETUP" ]]; then
    SETUP="$(find "$REPO/dist/installers" "$REPO/dist/windows" \
        -maxdepth 1 -type f -name 'SDWorkflow-setup.exe' -printf '%T@ %p\n' 2>/dev/null \
      | sort -nr | head -n 1 | cut -d' ' -f2- || true)"
  fi
fi

if [[ -z "$RUN_ID" ]]; then
  RUN_ID="generation-$(date +%Y%m%d-%H%M%S)"
fi
[[ "$RUN_ID" =~ ^[A-Za-z0-9._-]+$ ]] || die "invalid --run-id: $RUN_ID"
[[ "$TEST_TIMEOUT_MIN" =~ ^[0-9]+$ && "$TEST_TIMEOUT_MIN" -ge 1 ]] \
  || die "--test-timeout-min must be a positive integer"
[[ "$WEB_PORT" =~ ^[0-9]+$ && "$RDP_PORT" =~ ^[0-9]+$ ]] \
  || die "ports must be numeric"

errors=()
if [[ -z "$ARK_KEY" && -z "$DOUBAO_KEY" ]]; then
  errors+=("缺少真实媒体密钥：请在环境或 --env-file 中设置 ARK_API_KEY（或 DOUBAO_API_KEY）")
fi
for setting_name in \
  ARK_API_KEY ARK_BASE_URL SDW_GEN_IMAGE_MODEL SDW_GEN_VIDEO_MODEL \
  SDW_GEN_TEXT_MODEL SDW_GEN_SEED; do
  setting_value=""
  case "$setting_name" in
    ARK_API_KEY) setting_value="$ARK_KEY" ;;
    ARK_BASE_URL) setting_value="$ARK_BASE_URL_VALUE" ;;
    SDW_GEN_IMAGE_MODEL) setting_value="$IMAGE_MODEL_VALUE" ;;
    SDW_GEN_VIDEO_MODEL) setting_value="$VIDEO_MODEL_VALUE" ;;
    SDW_GEN_TEXT_MODEL) setting_value="$TEXT_MODEL_VALUE" ;;
    SDW_GEN_SEED) setting_value="$SEED_VALUE" ;;
  esac
  if has_newline "$setting_value"; then
    errors+=("$setting_name 含换行，拒绝写入临时环境文件")
  fi
done
if has_newline "$DOUBAO_KEY"; then
  errors+=("DOUBAO_API_KEY 含换行，拒绝写入临时环境文件")
fi
if [[ -z "$SETUP" || ! -f "$SETUP" ]]; then
  errors+=("找不到 Windows 安装包；请先运行 scripts/build-installers.sh 或传 --setup")
fi
if [[ ! -d "$GOLDEN" || ! -f "$GOLDEN/data.img" || ! -f "$GOLDEN/windows.boot" ]]; then
  errors+=("找不到完整 EBK Windows golden：$GOLDEN（需要 data.img 与 windows.boot）")
fi
if [[ ! -f "$EBK_RUN" ]]; then
  errors+=("找不到 ebk-run.mjs：$EBK_RUN")
fi
if [[ ! -f "$EBK_ENV" ]]; then
  errors+=("找不到 ebk-env.mjs：$EBK_ENV")
fi

if (( ${#errors[@]} == 0 )); then
  if ! command -v node >/dev/null 2>&1; then
    errors+=("缺少 node")
  else
    probe_output=""
    if ! probe_output="$(node "$EBK_ENV" probe 2>&1)"; then
      errors+=("EBK 宿主环境未就绪：docker daemon、/dev/kvm、/dev/net/tun 必须全部可用")
    fi
  fi
fi

if (( ${#errors[@]} > 0 )); then
  for item in "${errors[@]}"; do
    echo "ERROR: $item" >&2
  done
  if [[ -n "${probe_output:-}" ]]; then
    echo "--- ebk-env probe ---" >&2
    printf '%s\n' "$probe_output" >&2
  fi
  exit 2
fi

SETUP="$(cd "$(dirname "$SETUP")" && pwd)/$(basename "$SETUP")"
RUN_ROOT="$WORKDIR/$RUN_ID"
TEST_DIR="$RUN_ROOT/tests"
RESULT_FILE="$TEST_DIR/RESULT_${RUN_ID}.json"
GOLDEN_RESULT_FILE="$TEST_DIR/RESULT_winaccept.json"
if [[ -e "$RUN_ROOT" ]]; then
  die "run directory already exists, choose a new --run-id: $RUN_ROOT"
fi
mkdir -p "$TEST_DIR"

# Reused Windows goldens already boot with the old acceptance startup hook,
# which copies these two names from the shared folder and executes the script.
# Stage the real generation script under that entry name; never copy the API
# key into the guest-writable share (the installer .env carries it instead).
cp "$REPO/scripts/windows/ebk-generation.ps1" "$TEST_DIR/sdw-acceptance.ps1"
cp "$SETUP" "$TEST_DIR/SDWorkflow-setup.exe"
chmod 0644 "$TEST_DIR/sdw-acceptance.ps1" "$TEST_DIR/SDWorkflow-setup.exe"
for bin_name in ffmpeg.exe ffprobe.exe; do
  if [[ -f "$BIN_DIR/$bin_name" ]]; then
    cp "$BIN_DIR/$bin_name" "$TEST_DIR/$bin_name"
    chmod 0644 "$TEST_DIR/$bin_name"
  fi
done

OEM_DIR="$(mktemp -d "${TMPDIR:-/tmp}/sdw-ebk-generation.XXXXXX")"
chmod 700 "$OEM_DIR"
cleanup() {
  rm -rf "$OEM_DIR"
}
trap cleanup EXIT

cp "$REPO/scripts/windows/ebk-generation-oem/install.bat" "$OEM_DIR/install.bat"
cp "$REPO/scripts/windows/ebk-generation.ps1" "$OEM_DIR/sdw-generation.ps1"
cp "$SETUP" "$OEM_DIR/SDWorkflow-setup.exe"
printf '%s\r\n' "$RUN_ID" > "$OEM_DIR/run-id.txt"

for bin_name in ffmpeg.exe ffprobe.exe; do
  if [[ -f "$BIN_DIR/$bin_name" ]]; then
    cp "$BIN_DIR/$bin_name" "$OEM_DIR/$bin_name"
  fi
done

umask 077
: > "$OEM_DIR/generation.env"
write_setting() {
  local name="$1"
  local value="$2"
  if [[ -n "$value" ]]; then
    printf '%s=%s\n' "$name" "$value" >> "$OEM_DIR/generation.env"
  fi
}
write_setting ARK_API_KEY "$ARK_KEY"
write_setting DOUBAO_API_KEY "$DOUBAO_KEY"
write_setting ARK_BASE_URL "$ARK_BASE_URL_VALUE"
write_setting SDW_GEN_IMAGE_MODEL "$IMAGE_MODEL_VALUE"
write_setting SDW_GEN_VIDEO_MODEL "$VIDEO_MODEL_VALUE"
write_setting SDW_GEN_TEXT_MODEL "$TEXT_MODEL_VALUE"
write_setting SDW_GEN_SEED "$SEED_VALUE"
chmod 600 "$OEM_DIR/generation.env"

if [[ -n "$ARK_KEY" ]]; then
  echo "Credential: ARK_API_KEY supplied (value hidden)"
elif [[ -n "$DOUBAO_KEY" ]]; then
  echo "Credential: DOUBAO_API_KEY supplied (value hidden)"
fi
echo "Setup:      $SETUP"
echo "Golden:     $GOLDEN"
echo "OEM temp:   $OEM_DIR (removed on exit)"
echo "Test dir:   $TEST_DIR"

cmd=(
  node "$EBK_RUN"
  --os-id win11
  --run-id "$RUN_ID"
  --ram 8G
  --cpu 4
  --disk 80G
  --golden "$GOLDEN"
  --oem-dir "$OEM_DIR"
  --test-dir "$TEST_DIR"
  --workdir "$RUN_ROOT"
  --web-port "$WEB_PORT"
  --rdp-port "$RDP_PORT"
  --boot-settle-sec 45
  --test-timeout-min "$TEST_TIMEOUT_MIN"
)
if (( KEEP == 1 )); then
  cmd+=(--keep)
fi
if (( NO_VIDEO == 1 )); then
  cmd+=(--no-video)
fi

"${cmd[@]}"

if [[ -f "$RESULT_FILE" ]]; then
  RESULT_TO_USE="$RESULT_FILE"
elif [[ -f "$GOLDEN_RESULT_FILE" ]]; then
  RESULT_TO_USE="$GOLDEN_RESULT_FILE"
else
  echo "ERROR: expected result marker was not produced: $RESULT_FILE or $GOLDEN_RESULT_FILE" >&2
  exit 1
fi

echo "Result marker: $RESULT_TO_USE"
if ! grep -Eq '"status"[[:space:]]*:[[:space:]]*"pass"' "$RESULT_TO_USE"; then
  echo "ERROR: real generation acceptance failed; see $RESULT_TO_USE and $TEST_DIR/generation-gui.log" >&2
  exit 1
fi

if [[ -f "$RESULT_TO_USE" ]]; then
  echo "Generated assets:"
  find "$TEST_DIR" -maxdepth 1 -type f \( -name 'generated-image.*' -o -name 'generated-video.*' \) -printf '  %f %s bytes\n'
fi
