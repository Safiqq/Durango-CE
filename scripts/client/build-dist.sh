#!/usr/bin/env bash
# Unified Unity 6000.6.3f1 batchmode release builder for .work/dist/{linux,windows,android}/
# Usage:
#   ./scripts/client/build-dist.sh [linux|windows|android|all]
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
UNITY="${UNITY_EDITOR:-$HOME/Unity/Hub/Editor/6000.6.3f1/Editor/Unity}"
PROJ="$REPO_ROOT/.work/unity6-project"
DIST="$REPO_ROOT/.work/dist"
LOGS="$REPO_ROOT/.work/logs"
mkdir -p "$LOGS" "$DIST"

if [[ ! -x "$UNITY" ]]; then
  echo "[error] Unity 6000.6.3f1 not found at $UNITY" >&2
  exit 1
fi

export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
export ANDROID_SDK_ROOT="${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}"
export ANDROID_NDK_ROOT="${ANDROID_NDK_ROOT:-$HOME/Unity/Hub/Editor/6000.6.3f1/Editor/Data/PlaybackEngines/AndroidPlayer/NDK}"

TARGET_ARG="${1:-all}"
TARGETS=()
case "$TARGET_ARG" in
  all)     TARGETS=(Linux Windows Android) ;;
  linux)   TARGETS=(Linux) ;;
  windows) TARGETS=(Windows) ;;
  android) TARGETS=(Android) ;;
  *) echo "Usage: $0 [linux|windows|android|all]" >&2; exit 2 ;;
esac

write_cfg() {
  local dir="$1"
  mkdir -p "$dir"
  cat > "$dir/durango.cfg" << 'EOF'
gateway=http://127.0.0.1:8190
servers_url=http://43.134.94.253:8190/servers.json
EOF
}

write_launchers() {
  if [[ -d "$DIST/linux" ]]; then
    write_cfg "$DIST/linux"
    cat > "$DIST/linux/Durango.sh" << 'EOF'
#!/usr/bin/env bash
set -euo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$DIR/../../.." && pwd)"
LOG_FILE="${DURANGO_LOG:-$REPO_ROOT/.work/logs/durango-linux.log}"
mkdir -p "$(dirname "$LOG_FILE")"

LOCAL_SRV_PID=""
cleanup() {
  if [[ -n "$LOCAL_SRV_PID" ]] && kill -0 "$LOCAL_SRV_PID" 2>/dev/null; then
    kill "$LOCAL_SRV_PID" 2>/dev/null || true
    wait "$LOCAL_SRV_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT

if ! curl -fsS http://127.0.0.1:8190/status >/dev/null 2>&1; then
  SRV_BIN="$REPO_ROOT/target/debug/durango-server"
  if [[ -x "$SRV_BIN" ]]; then
    echo "[Durango] Auto-starting Local Server (127.0.0.1:8190)..."
    DURANGO_HTTP_BIND="127.0.0.1:8190" \
    DURANGO_TCP_ADDR="127.0.0.1:8191" \
    DURANGO_DB_PATH="$REPO_ROOT/.work/durango.db" \
    DURANGO_ASSETS_DIR="$REPO_ROOT/.work/data/assets" \
    DURANGO_TERRAINS_DIR="$REPO_ROOT/.work/data/terrains" \
      "$SRV_BIN" \
      > "$REPO_ROOT/.work/logs/local-server.log" 2>&1 &
    LOCAL_SRV_PID=$!
    for _ in $(seq 1 30); do
      if curl -fsS http://127.0.0.1:8190/status >/dev/null 2>&1; then
        break
      fi
      sleep 0.25
    done
  fi
fi

if [[ "${1:-}" == "--native" ]]; then
  shift
  cd "$DIR"
  "$DIR/Durango.x86_64" -screen-fullscreen 0 -screen-width 1280 -screen-height 720 -logFile "$LOG_FILE" "$@"
else
  WIN_DIR="$REPO_ROOT/.work/dist/windows"
  cd "$WIN_DIR"
  WINEDEBUG="${WINEDEBUG:--all}" \
  WINEESYNC="${WINEESYNC:-1}" \
  WINEFSYNC="${WINEFSYNC:-1}" \
  DXVK_STATE_CACHE="${DXVK_STATE_CACHE:-1}" \
  DXVK_LOG_LEVEL="${DXVK_LOG_LEVEL:-none}" \
  wine64 "$WIN_DIR/Durango.exe" \
    -force-d3d11 \
    -screen-fullscreen 0 \
    -screen-width 1280 \
    -screen-height 720 \
    -logFile "Z:${LOG_FILE//\//\\}" "$@"
fi
EOF
    chmod +x "$DIST/linux/Durango.sh"
  fi

  if [[ -d "$DIST/windows" ]]; then
    write_cfg "$DIST/windows"
    if [[ -d "$REPO_ROOT/.work/client/DurangoV2_Data/Plugins/x86_64" ]]; then
      mkdir -p "$DIST/windows/Durango_Data/Plugins/x86_64"
      cp -an "$REPO_ROOT/.work/client/DurangoV2_Data/Plugins/x86_64/." "$DIST/windows/Durango_Data/Plugins/x86_64/"
    fi
    cat > "$DIST/windows/Play Durango.bat" << 'EOF'
@echo off
setlocal
cd /d "%~dp0"
if exist "durango-server.exe" (
  echo [Durango] Starting Local Server on 127.0.0.1:8190...
  set DURANGO_HTTP_BIND=127.0.0.1:8190
  set DURANGO_TCP_ADDR=127.0.0.1:8191
  start "" /B "durango-server.exe"
  timeout /t 2 /nobreak >nul
)
echo [Durango] Launching Durango.exe...
start "" /WAIT "Durango.exe" -screen-fullscreen 0 -screen-width 1280 -screen-height 720 %*
if exist "durango-server.exe" (
  taskkill /IM durango-server.exe /F >nul 2>&1
)
EOF
  fi
}

render_progress() {
  local idx="$1" total="$2" target="$3" pct="$4" spin="$5" elapsed="$6" stage="$7" tail_note="${8:-}"
  local width=22
  local filled=$(( pct * width / 100 ))
  local empty=$(( width - filled ))
  local bar_fill="" bar_empty=""
  (( filled > 0 )) && bar_fill="$(printf '█%.0s' $(seq 1 "$filled"))"
  (( empty > 0 )) && bar_empty="$(printf '░%.0s' $(seq 1 "$empty"))"
  local mins=$(( elapsed / 60 ))
  local secs=$(( elapsed % 60 ))
  if [[ -n "$tail_note" ]]; then
    printf "\r\033[K[%d/%d] %-7s %s [%s%s] %3d%% · %02d:%02d · %.42s · %s" \
      "$idx" "$total" "$target" "$spin" "$bar_fill" "$bar_empty" "$pct" "$mins" "$secs" "$stage" "$tail_note"
  else
    printf "\r\033[K[%d/%d] %-7s %s [%s%s] %3d%% · %02d:%02d · %.60s" \
      "$idx" "$total" "$target" "$spin" "$bar_fill" "$bar_empty" "$pct" "$mins" "$secs" "$stage"
  fi
}

run_unity_target() {
  local idx="$1" total="$2" target="$3" log="$4"
  rm -f "$log"
  : > "$log"

  "$UNITY" -batchmode -nographics -quit \
    -projectPath "$PROJ" \
    -executeMethod "DurangoBuildPipeline.Build${target}" \
    -logFile "$log" >/dev/null 2>&1 &
  local pid=$!

  local frames=('⠋' '⠙' '⠹' '⠸' '⠼' '⠴' '⠦' '⠧' '⠇' '⠏')
  local tick=0 start_ts=$SECONDS pct=5 stage="Starting Unity 6000.6.3f1..."
  local last_size=0 last_change_ts=$SECONDS tail_note="log 0 KB"

  trap 'kill "$pid" 2>/dev/null || true; printf "\n[aborted] Stopped Unity build (PID %d)\n" "$pid"; exit 130' INT TERM

  while kill -0 "$pid" 2>/dev/null; do
    local elapsed=$(( SECONDS - start_ts ))
    local spin="${frames[tick % ${#frames[@]}]}"
    tick=$(( tick + 1 ))

    if (( tick % 4 == 1 )) && [[ -f "$log" ]]; then
      local cur_size
      cur_size="$(stat -c %s "$log" 2>/dev/null || echo 0)"
      if (( cur_size != last_size )); then
        last_size=$cur_size
        last_change_ts=$SECONDS
      fi
      local idle=$(( SECONDS - last_change_ts ))
      local kb=$(( cur_size / 1024 ))
      local size_str
      if (( kb >= 1024 )); then
        size_str="$(( kb / 1024 )).$(( (kb % 1024) * 10 / 1024 )) MB"
      else
        size_str="${kb} KB"
      fi
      if (( idle >= 15 )); then
        tail_note="log ${size_str} (idle ${idle}s)"
      else
        tail_note="log ${size_str}"
      fi

      local last_bar new_pct=$pct
      last_bar="$(grep -E 'DisplayProgressbar:|\[DurangoBuild\]|Application\.AssetDatabase Initial Refresh|Building Gradle|> Task :|Target graphics API:|il2cpp|Building Player|^\[[0-9]+/[0-9]+ ' "$log" 2>/dev/null | tail -n 1 || true)"
      if [[ -n "$last_bar" ]]; then
        case "$last_bar" in
          *"SUCCEEDED"*)                    new_pct=98; stage="Finalizing output..." ;;
          *"> Task :"*)
            new_pct=93
            stage="Gradle ${last_bar#*> }"
            ;;
          *"Building Gradle"*)              new_pct=91; stage="Packaging & signing APK (Gradle)..." ;;
          *"Target graphics API:"*)
            new_pct=60
            stage="Compiling shaders (${last_bar##*: })..."
            ;;
          *"il2cpp"*)                       new_pct=84; stage="Compiling IL2CPP..." ;;
          *"Incremental Player Build"*)     new_pct=62; stage="Building player data & shaders..." ;;
          *"Starting "*)                    new_pct=50; stage="Starting ${target} player build..." ;;
          *"Initial Refresh End"*)          new_pct=40; stage="Assets & scripts ready..." ;;
          *"Compiling Scripts"*)            new_pct=25; stage="Compiling C# scripts..." ;;
          *"Initial Refresh Start"*)        new_pct=12; stage="Refreshing AssetDatabase..." ;;
          "["*"/"*"]"*)
            local cur tot action
            cur="${last_bar#\[}"; cur="${cur%%/*}"
            tot="${last_bar#*/}"; tot="${tot%% *}"
            action="${last_bar#*\] }"; action="${action%% *}"
            if [[ "$cur" =~ ^[0-9]+$ && "$tot" =~ ^[0-9]+$ && "$tot" -gt 0 ]]; then
              new_pct=$(( 62 + cur * 28 / tot ))
              stage="${action:-Compiling} (${cur}/${tot})"
            fi
            ;;
          *"DisplayProgressbar:"*)
            (( pct < 85 )) && new_pct=$(( pct < 55 ? 55 : pct + 1 ))
            stage="${last_bar#*DisplayProgressbar: }"
            ;;
        esac
        # Keep progress bar strictly monotonic (never jump backwards)
        (( new_pct > pct )) && pct=$new_pct
      fi
    fi

    render_progress "$idx" "$total" "$target" "$pct" "$spin" "$elapsed" "$stage" "$tail_note"
    sleep 0.25
  done

  set +e
  wait "$pid"
  local rc=$?
  set -e
  trap - INT TERM

  local elapsed=$(( SECONDS - start_ts ))
  if [[ "$rc" -eq 0 ]]; then
    local summary=""
    summary="$(grep -E '\[DurangoBuild\] .*SUCCEEDED' "$log" 2>/dev/null | tail -n 1 || true)"
    summary="${summary#*] }"
    render_progress "$idx" "$total" "$target" 100 "✓" "$elapsed" "${summary:-Build succeeded}"
    printf "\n"
  else
    render_progress "$idx" "$total" "$target" "$pct" "✗" "$elapsed" "FAILED (exit $rc) — see $log"
    printf "\n"
    grep -E '\[DurangoBuild\]|Fatal error|Error building Player|error CS|UnityException:' "$log" 2>/dev/null | tail -n 10 || true
    return "$rc"
  fi
}

TOTAL_TARGETS="${#TARGETS[@]}"
TARGET_IDX=0
for t in "${TARGETS[@]}"; do
  TARGET_IDX=$(( TARGET_IDX + 1 ))
  LOG="$LOGS/unity6-build-${t,,}.log"
  run_unity_target "$TARGET_IDX" "$TOTAL_TARGETS" "$t" "$LOG"
done

write_launchers

(
  cd "$DIST"
  rm -f SHA256SUMS.txt
  for f in windows/Durango.exe linux/Durango.x86_64 android/Durango.apk; do
    if [[ -f "$f" ]]; then
      sha256sum "$f" >> SHA256SUMS.txt
    fi
  done
)
echo "=== Build complete (.work/dist/SHA256SUMS.txt) ==="
cat "$DIST/SHA256SUMS.txt" 2>/dev/null || true
