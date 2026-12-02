#!/usr/bin/env bash
# Build + run local Durango-CE Rust server (:8190/:8191) and launch the Durango-CE client.
# durango-server immutably syncs the official Durango-CE CA (http://43.134.94.253:8190/servers.json)
# automatically with no flags needed so "Select Server" shows BOTH your local server and CA servers.
#
# Usage:
#   ./scripts/play-local.sh
#
# Env equivalents:
#   DURANGO_HTTP_BIND (default: 127.0.0.1:8190)

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

export PATH="$HOME/.cargo/bin:$PATH"

CLIENT_ARGS=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    --)
      shift
      CLIENT_ARGS+=("$@")
      break
      ;;
    *)
      CLIENT_ARGS+=("$1")
      shift
      ;;
  esac
done

mkdir -p .work
rm -f .work/vm-servers-url

if [[ ! -f ".work/client/DurangoV2.exe" ]]; then
  echo "[play-local] Setting up Durango-CE client into .work/client/..."
  python3 scripts/client/setup-client.py
else
  MOD_DLL=".work/client/DurangoV2_Data/Managed/DurangoCE.ClientMod.dll"
  if [[ ! -f "$MOD_DLL" || "client-mod/HudPolishMod.cs" -nt "$MOD_DLL" || "client-mod/AutoPlaytestMod.cs" -nt "$MOD_DLL" || "client-mod/DurangoCE.ClientMod.csproj" -nt "$MOD_DLL" || "scripts/client/sanitize_client.py" -nt "$MOD_DLL" ]]; then
    echo "[play-local] Updating DurangoCE.ClientMod.dll & client assemblies..."
    python3 scripts/client/setup-client.py --mod-only
  fi
fi

if [[ ! -d ".work/data/assets" || ! -d ".work/data/terrains" ]]; then
  if [[ -d "../Durango-CE/.work/data/assets" && -d "../Durango-CE/.work/data/terrains" ]]; then
    echo "[play-local] Copying server data (assets/terrains/locales) into .work/data/..."
    mkdir -p .work/data
    cp -a ../Durango-CE/.work/data/. .work/data/
  elif [[ -f "_backup_2026-11-19/workspace-artifacts.zip" ]]; then
    echo "[play-local] Extracting server assets/terrains/locales into .work/data/..."
    python3 - << 'PY'
import pathlib, zipfile

zip_path = pathlib.Path("_backup_2026-11-19/workspace-artifacts.zip")
dest_root = pathlib.Path(".work/data").resolve()
prefix = "workspace-artifacts/build/server/data/"
dest_root.mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(zip_path, "r") as zf:
    for info in zf.infolist():
        if not info.filename.startswith(prefix):
            continue
        rel = info.filename[len(prefix):].lstrip("/")
        if not rel:
            continue
        rel_path = pathlib.Path(rel)
        if rel_path.is_absolute() or ".." in rel_path.parts:
            continue
        target = (dest_root / rel_path).resolve()
        if target != dest_root and dest_root not in target.parents:
            continue
        if info.is_dir():
            target.mkdir(parents=True, exist_ok=True)
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            with zf.open(info, "r") as src, open(target, "wb") as dst:
                dst.write(src.read())
PY
  fi
fi

echo "[play-local] Building cleanroom Rust server (durango-server)..."
cargo build -p durango-server

TARGET_DIR="${CARGO_TARGET_DIR:-target}"
SERVER_BIN="$TARGET_DIR/debug/durango-server"
mkdir -p .work/logs
SERVER_LOG=".work/logs/durango-server.log"
PID_FILE=".work/durango-server.pid"

if [[ -f "$PID_FILE" ]]; then
  OLD_PID="$(cat "$PID_FILE" 2>/dev/null || true)"
  if [[ -n "$OLD_PID" ]] && kill -0 "$OLD_PID" 2>/dev/null; then
    echo "[play-local] Stopping previous tracked durango-server instance (pid=$OLD_PID)..."
    kill "$OLD_PID" 2>/dev/null || true
    for _ in $(seq 1 20); do
      if ! kill -0 "$OLD_PID" 2>/dev/null; then
        break
      fi
      sleep 0.1
    done
  fi
  rm -f "$PID_FILE"
fi

HTTP_ADDR="${DURANGO_HTTP_BIND:-127.0.0.1:8190}"
HTTP_HOST="${HTTP_ADDR%:*}"
HTTP_PORT="${HTTP_ADDR##*:}"
if [[ "$HTTP_HOST" == "0.0.0.0" || -z "$HTTP_HOST" ]]; then
  HTTP_HOST="127.0.0.1"
fi
LOCAL_BASE="http://${HTTP_HOST}:${HTTP_PORT}"
LOCAL_SERVERS_URL="${LOCAL_BASE}/servers.json"

echo "[play-local] Starting local Rust server ($HTTP_ADDR) syncing immutable CA (http://43.134.94.253:8190/servers.json)..."

"$SERVER_BIN" > "$SERVER_LOG" 2>&1 &
SRV_PID=$!
echo "$SRV_PID" > "$PID_FILE"

STOPPED=0
cleanup() {
  if [[ "$STOPPED" -eq 0 ]]; then
    STOPPED=1
    echo "[play-local] Stopping local Rust server (pid=$SRV_PID)..."
    kill "$SRV_PID" 2>/dev/null || true
    wait "$SRV_PID" 2>/dev/null || true
    rm -f "$PID_FILE"
  fi
}
trap cleanup EXIT INT TERM

STATUS_URL="${LOCAL_BASE}/status"
for _ in $(seq 1 50); do
  if ! kill -0 "$SRV_PID" 2>/dev/null; then
    echo "[play-local] ERROR: Rust server exited early ($HTTP_ADDR in use?). Log:"
    cat "$SERVER_LOG"
    exit 1
  fi
  if curl --noproxy '*' -sf "$STATUS_URL" >/dev/null 2>&1; then
    break
  fi
  sleep 0.2
done

if ! kill -0 "$SRV_PID" 2>/dev/null || ! curl --noproxy '*' -sf "$STATUS_URL" >/dev/null 2>&1; then
  echo "[play-local] ERROR: Rust server failed to start. Log:"
  cat "$SERVER_LOG"
  exit 1
fi

# Point client at unified /servers.json and cache merged server list to .work/client/servers.json
DURANGO_LOCAL_BASE="$LOCAL_BASE" DURANGO_LOCAL_SERVERS_URL="$LOCAL_SERVERS_URL" python3 - <<'PY'
import os, pathlib, urllib.request

local_base = os.environ["DURANGO_LOCAL_BASE"]
local_servers_url = os.environ["DURANGO_LOCAL_SERVERS_URL"]
client_dir = pathlib.Path(".work/client")
offserver = client_dir / "offserver.txt"
servers_file = client_dir / "servers.json"

preserved_lines = []
if offserver.exists():
    for raw in offserver.read_text(encoding="utf-8", errors="ignore").splitlines():
        s = raw.strip()
        if s and not s.startswith("#"):
            k = s.split("=", 1)[0].strip().lower()
            if k not in ("gateway", "name", "servers_url"):
                preserved_lines.append(s)

lines = [
    "# Durango-CE client configuration",
    f"gateway={local_base}",
    "name=Durango-CE Local Server",
    f"servers_url={local_servers_url}",
    *preserved_lines,
]
offserver.write_text("\n".join(lines) + "\n", encoding="utf-8")

try:
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(local_servers_url, timeout=4) as resp:
        data = resp.read().decode("utf-8")
    if '"servers"' in data:
        servers_file.write_text(data, encoding="utf-8")
        print("[play-local] Synced merged server list ->", servers_file)
except Exception as ex:
    print("[play-local] WARN: could not pre-cache servers.json:", ex)
PY

echo "[play-local] Server ready! Launching Durango-CE client (log: $SERVER_LOG)..."
case "$(uname -s)" in
  Linux)
    ./scripts/play-linux.sh "${CLIENT_ARGS[@]}"
    ;;
  Darwin)
    echo "[play-local] macOS detected: launch your Wine/macOS wrapper against $STATUS_URL (Ctrl+C to stop server)."
    wait "$SRV_PID"
    ;;
  *)
    echo "[play-local] Windows/other OS detected: launch .work/client/DurangoV2.exe directly against $STATUS_URL (Ctrl+C to stop server)."
    wait "$SRV_PID"
    ;;
esac
