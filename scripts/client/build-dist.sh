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
    "$SRV_BIN" \
      --http-bind 127.0.0.1:8190 \
      --tcp-bind 127.0.0.1:8191 \
      --db-path "$REPO_ROOT/.work/durango.db" \
      --assets-dir "$REPO_ROOT/.work/data/assets" \
      --terrains-dir "$REPO_ROOT/.work/data/terrains" \
      --locales-dir "$REPO_ROOT/.work/data/locales" \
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

cd "$DIR"
"$DIR/Durango.x86_64" -screen-fullscreen 0 -screen-width 1280 -screen-height 720 -logFile "$LOG_FILE" "$@"
EOF
    chmod +x "$DIST/linux/Durango.sh"
  fi

  if [[ -d "$DIST/windows" ]]; then
    write_cfg "$DIST/windows"
    cat > "$DIST/windows/Play Durango.bat" << 'EOF'
@echo off
setlocal
cd /d "%~dp0"
if exist "durango-server.exe" (
  echo [Durango] Starting Local Server on 127.0.0.1:8190...
  start "" /B "durango-server.exe" --http-bind 127.0.0.1:8190 --tcp-bind 127.0.0.1:8191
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

for t in "${TARGETS[@]}"; do
  LOG="$LOGS/unity6-build-${t,,}.log"
  rm -f "$LOG"
  echo "=== Building $t via Unity 6000.6.3f1 ==="
  "$UNITY" -batchmode -nographics -quit \
    -projectPath "$PROJ" \
    -executeMethod "DurangoBuildPipeline.Build${t}" \
    -logFile "$LOG"
  grep -E '\[DurangoBuild\]' "$LOG" | tail -n 5 || true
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
