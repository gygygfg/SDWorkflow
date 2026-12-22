#!/usr/bin/env bash
# 从仓库根目录 .env 加载本地密钥/域名/证书路径（不进 git）。
# 用法：. "$(dirname "$0")/lib/load-env.sh"; sdw_load_env
#
# 只解析 KEY=VALUE，不执行 shell，也不做变量/命令替换。
# 支持：注释、空行、export 前缀、单/双引号、CRLF、重复键覆盖。
sdw_load_env() {
  local root file line key value rest lineno=0 i len ch next out quote escaped closed
  root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  if [ $# -gt 0 ]; then
    file="$1"
  else
    file="$root/.env"
  fi
  [ -f "$file" ] || return 0

  while IFS= read -r line || [ -n "$line" ]; do
    lineno=$((lineno + 1))
    line="${line%$'\r'}"
    if [ "$lineno" -eq 1 ]; then
      line="${line#$'\xEF\xBB\xBF'}"
    fi
    line="${line#"${line%%[![:space:]]*}"}"
    [ -z "$line" ] && continue
    [[ "$line" == \#* ]] && continue
    if [[ "$line" =~ ^export[[:space:]]+(.*)$ ]]; then
      line="${BASH_REMATCH[1]}"
    fi
    if [[ ! "$line" =~ ^([A-Za-z_][A-Za-z0-9_]*)[[:space:]]*=(.*)$ ]]; then
      echo "警告: $file 第 $lineno 行不是合法的 KEY=VALUE，已跳过" >&2
      continue
    fi

    key="${BASH_REMATCH[1]}"
    value="${BASH_REMATCH[2]}"
    value="${value#"${value%%[![:space:]]*}"}"
    out=""

    if [[ "$value" == \"* ]]; then
      quote='"'
      value="${value:1}"
      len=${#value}
      i=0
      escaped=0
      closed=0
      while (( i < len )); do
        ch="${value:i:1}"
        if (( escaped )); then
          case "$ch" in
            n) out+=$'\n' ;;
            r) out+=$'\r' ;;
            t) out+=$'\t' ;;
            '"') out+='"' ;;
            '\') out+='\' ;;
            *) out+="\\$ch" ;;
          esac
          escaped=0
        elif [ "$ch" = '\' ]; then
          escaped=1
        elif [ "$ch" = '"' ]; then
          closed=1
          i=$((i + 1))
          break
        else
          out+="$ch"
        fi
        i=$((i + 1))
      done
      if [ "$closed" -ne 1 ]; then
        echo "警告: $file 第 $lineno 行双引号未闭合，已跳过" >&2
        continue
      fi
      rest="${value:i}"
      rest="${rest#"${rest%%[![:space:]]*}"}"
      if [ -n "$rest" ] && [[ "$rest" != \#* ]]; then
        echo "警告: $file 第 $lineno 行引号后有多余内容，已跳过" >&2
        continue
      fi
      value="$out"
    elif [[ "$value" == \'* ]]; then
      value="${value:1}"
      len=${#value}
      i=0
      closed=0
      while (( i < len )); do
        ch="${value:i:1}"
        if [ "$ch" = "'" ]; then
          closed=1
          i=$((i + 1))
          break
        fi
        out+="$ch"
        i=$((i + 1))
      done
      if [ "$closed" -ne 1 ]; then
        echo "警告: $file 第 $lineno 行单引号未闭合，已跳过" >&2
        continue
      fi
      rest="${value:i}"
      rest="${rest#"${rest%%[![:space:]]*}"}"
      if [ -n "$rest" ] && [[ "$rest" != \#* ]]; then
        echo "警告: $file 第 $lineno 行引号后有多余内容，已跳过" >&2
        continue
      fi
      value="$out"
    else
      len=${#value}
      i=0
      while (( i < len )); do
        ch="${value:i:1}"
        if [ "$ch" = '#' ] && { [ "$i" -eq 0 ] || [ "${value:i-1:1}" = $' ' ] || [ "${value:i-1:1}" = $'\t' ]; }; then
          break
        fi
        out+="$ch"
        i=$((i + 1))
      done
      value="$out"
      value="${value%"${value##*[![:space:]]}"}"
    fi

    printf -v "$key" '%s' "$value"
    export "$key"
  done < "$file"
}
