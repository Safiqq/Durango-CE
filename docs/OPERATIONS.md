# Durango-CE Operations Runbook

Build, Linux local playtest, runtime configuration, `/wiki`, `/admin` Operations + **Statistics** console, and `/metrics` guide grounded in [`crates/durango-server`](../crates/durango-server/src/main.rs), [`http.rs`](../crates/durango-server/src/http.rs), and [`db.rs`](../crates/durango-server/src/db.rs).

---

## 1. Build, Test & Linux Play-Local Loop

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 1. Full workspace build, tests, and strict lint
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets

# 2. Primary Linux local playtest (via Wine)
./scripts/play-local.sh

# 3. Rebuild C# ClientMod cleanly
"$HOME/.dotnet/dotnet" build client-mod/DurangoCE.ClientMod.csproj \
  -p:BaseIntermediateOutputPath="$PWD/.work/build/client-mod-obj/" && rm -rf client-mod/obj
python3 scripts/client/setup-client.py --mod-only

# 4. Validate a server Data Pack offline
cargo run -p durango-server -- --validate-datapack /path/to/datapack

# 5. Headless E2E & VM deployment (gitignored local scripts)
xvfb-run -a -s "-screen 0 1280x720x24" ./scripts/qa/playtest-e2e.sh
./scripts/ops/deploy-vps.sh --host 43.134.94.253 --key ~/.ssh/tencent.pem --user ubuntu --skip-data
```

- **Save Safety**: Existing `.work/durango.db` saves are preserved across builds and `play-local.sh` restarts. Never execute unmodified upstream binaries or `DurangoLauncher.exe`.

### Local Unity `6000.6.3f1` Multi-Platform Builds (Gitignored `.work/`)
- Project path: `.work/unity6-project/` (`m_EditorVersion: 6000.6.3f1`), build script: `Assets/Editor/DurangoBuildPipeline.cs`.
- Batchmode targets (outputting cleanly into `.work/dist/`):
  - `DurangoBuildPipeline.BuildWindows` → `.work/dist/windows/Durango.exe` (`+ durango.cfg`)
  - `DurangoBuildPipeline.BuildLinux` → `.work/dist/linux/Durango.x86_64` (`+ Durango.sh` auto-starting local `durango-server` + `durango.cfg`)
  - `DurangoBuildPipeline.BuildAndroid` → `.work/dist/android/Durango.apk` (requires `AndroidPlayer`, `OpenJDK 17`, `NDK r27c`, and `~/Android/Sdk`)
- **Hardened QA Bridge**: Completely stripped from Release builds (`#if UNITY_EDITOR || DEVELOPMENT_BUILD`). In Editor/Development builds, launch with `--qa-bridge-token <32..256-char-hex>` and send `AUTH <token>` on `127.0.0.1` before any command (HTTP-like requests are dropped immediately).

---

## 2. Server Environment Configuration (`main.rs`)

| Variable | Default | Description |
|---|---|---|
| `DURANGO_HTTP_BIND` / `DURANGO_HTTP_ADDR` | `127.0.0.1:8190` | HTTP gateway, `/wiki`, `/admin`, `/metrics`, `/directory` bind address |
| `DURANGO_TCP_ADDR` | `127.0.0.1:8191` | Game TCP wire server bind address |
| `DURANGO_PUBLIC_HOST` | `127.0.0.1` | Host advertised in `/entry` and directory heartbeats |
| `DURANGO_SERVER_NAME` | `Durango-CE Local Server` | Display name in `/status` and `/servers.json` |
| `DURANGO_SERVER_MODE` | `Survival` | `Survival` or `Sandbox` (`cheats_allowed` when `sandbox`) |
| `DURANGO_REGION` | `Global` | Region tag in `/servers.json` and `/api/directory/servers` |
| `DURANGO_MAX_PLAYERS` | `100` | Clamped to `1..=5000` |
| `DURANGO_DB_PATH` | `.work/durango.db` | SQLite database path (audit logs written to `<db_parent>/logs/audit.jsonl`) |
| `DURANGO_DATA_PACK_DIR` | *(unset)* | Path to Data Pack directory containing `datapack.json` (validated on startup) |
| `DURANGO_ASSETS_DIR` | `.work/data/assets` | Override catalog JSON root |
| `DURANGO_TERRAINS_DIR` | `.work/data/terrains` | Override terrain `.zip` root |
| `DURANGO_JOIN_PASSWORD` | *(unset)* | Optional join password gate (enforced on HTTP & `TC_AUTH`) |
| `DURANGO_ADMIN_TOKEN` | *(unset)* | Bearer/`X-Admin-Token` secret protecting `/admin/*` & `/metrics` |
| `DURANGO_ADMIN_KEYS` | *(unset)* | Comma-separated canonical `usr_*` keys granted in-game GM slash commands |
| `DURANGO_ADMIN_CORS_ORIGIN` | *(loopback/same-host)* | Additional allowed `Origin` for `/admin/*` CORS |
| `DURANGO_DIRECTORY_SECRET` | *(unset)* | Shared `X-Directory-Secret` header for directory heartbeat auth |
| `DURANGO_ATTESTATION_KEY` | *(unset)* | HMAC-SHA256 signing key for `/api/attestation` & directory claims |
| `DURANGO_ROLE` | `combined` | Operational role: `combined` (single-VM CA + Game Server), `ca` (`--ca-only` dedicated CA & Trusted Directory, no TCP `:8191`), or `server` (`--server-only` playable Game Server) |
| `DURANGO_CA_URL` | `http://43.134.94.253:8190` | Official Durango CA base URL queried by non-CA game servers |
| `DURANGO_CA_ALLOWLIST_FILE` | *(unset)* | JSON allowlist (`CaAllowlist`) of official release `exe_sha256`, `assets_digest`, and `hmac_key` |
| `DURANGO_CA_REQUIRE_ATTESTATION` | `false` | Require verified CA release attestation on directory heartbeats |
| `DURANGO_CA_AUTO_APPROVE_ATTESTED` | `false` | If `true`, `POST /api/ca/register` auto-approves untampered official builds; if `false`, verified builds queue as `pending` for manual CA owner approval |
| `DURANGO_CA_REQUIRE_APPROVAL` | `false` | Require servers to be `approved` in `ca_server_registrations` before heartbeats list them |
| `DURANGO_NOTICE` | `""` | Server banner returned by `GET /notice` |
| `RUST_LOG` | `info` | Tracing level (`trace`, `debug`, `info`, `warn`, `error`) |

### Single CA vs. Multi-Server Federation & Tamper-Proof Approval Workflow
- **One Official CA (`http://43.134.94.253:8190`)**: Today the single test VM runs `DURANGO_ROLE=combined` (hosting both CA + one test game server on `:8190`). To run a dedicated CA-only node on its own host/port later, launch `durango-server --ca-only` (or `DURANGO_ROLE=ca`); to run pure community/local game servers, launch `durango-server --server-only` (or `DURANGO_ROLE=server`).
- **Default Client Experience**: All clients fetch Trusted Servers from the Official CA (`GET /servers.json`) AND run/connect to their Local Server (`127.0.0.1:8190`) by default, allowing players to join any Trusted Server or their Local Server.
- **Requesting Trusted Listing on the Official CA**:
  1. A user runs an unmodified official `durango-server` and submits `POST /api/ca/register` (via `curl`) with `{ name, gateway, region, owner_contact }`.
  2. The Official CA immediately performs an **active reverse probe** (`GET {gateway}/api/attestation?nonce=...`) and verifies `exe_sha256`, `assets_digest`, and HMAC-SHA256 proofs against `CaAllowlist` (or CA binary/asset self-parity).
  3. **Modified/Tampered Server Code or Assets**: Automatically **REJECTED (`403 untrusted_server_binary`)** and logged in `ca_server_registrations`.
  4. **Verified Official Build**: Either auto-approved (`DURANGO_CA_AUTO_APPROVE_ATTESTED=true`) or queued as `pending` for manual owner decision via `GET /admin/ca/requests`, `POST /admin/ca/requests/:server_id/approve`, and `POST /admin/ca/requests/:server_id/reject`.

---

## 3. Web Console (`/admin`) & Built-in Encyclopedia (`/wiki`)

### `/wiki` — Live Searchable Game Encyclopedia & `durango-ce.com` Hosting
- Publicly served at `http://<http_bind>/wiki` (HTML) and `http://<http_bind>/wiki/data.json` (raw catalog JSON with `Cache-Control: public, max-age=300` and `Access-Control-Allow-Origin: *`), directly backed by loaded `GameCatalog` + `KNOWN_REGION_TEMPLATES`.
- Covers Islands/Biomes/Unstable Factors, Items/Decay rates, `tags.json` Modifiers, Crafting Recipes, Natural Resource Drops, Dinosaurs, Skills, Titles, Status Effects, and Clan Research commands.
- **Hosting `durango-ce.com` + `wiki.durango-ce.com` on the Tencent Lighthouse VM (`43.134.94.253`, 512 GB/mo transfer)**:
  1. In your DNS provider (recommended: **Cloudflare Free** with proxy ON for HTTPS + edge caching), create `A` records for `@` (`durango-ce.com`), `www`, and `wiki` pointing to `43.134.94.253`.
  2. Open TCP ports `80` and `443` in the Tencent Cloud Lighthouse Firewall.
  3. Install Caddy on the VM (`sudo apt install -y caddy`), copy [`config/Caddyfile.durango-ce.com`](../config/Caddyfile.durango-ce.com) to `/etc/caddy/Caddyfile`, place your static landing page in `/var/www/durango-ce/index.html`, and run `sudo systemctl reload caddy`.
  4. **Bandwidth protection**: Keep large client downloads (`.exe` / `.apk`, ~1.1–1.4 GB) on **GitHub Releases** (up to 2 GB/file, free unlimited bandwidth) or **Cloudflare R2** ($0 egress) and link to them from `durango-ce.com` so the 512 GB/mo VM stays dedicated to game traffic, CA `/servers.json`, and cached `/wiki`.

### `/admin` — Operations, Statistics & AI Bots
- **Access**: Open `http://<http_bind>/admin` and enter `DURANGO_ADMIN_TOKEN` (loopback without a token is allowed only for local debugging).
- **Dashboard Views**:
  - *Overview*: Online/Session/Event/Ban sparklines, Grafana-style Time-Series SVG (`Auto` / manual intervals / brush zoom), compact World Summary cards, Live Players, and Loki tail.
  - *Statistics*: Persistent Human vs AI Bot split KPIs (`items_gathered_*`, `items_crafted_*`, `structures_built_*`, `dinos_killed_*`, `dinos_spawned_total`), **Per-Island Live Matrix** (humans, bots, alive/dead & aggressive/docile dinos, top species, structures, active domains, depleted nodes), T-Stone circulation & Market economy breakdown, Durability decay loss counters, Clans/Titles/Quests/Skills progression, and Top 15 Gathered & Crafted item leaderboards.
  - *Players & AI Bots*: Manage online/offline survivors (`POST /admin/kick`) and spawn/despawn/respawn persistent `durango-bot` AI survivors (`/admin/bots*`).
  - *Explore Logs, Moderation & Administration*: Multi-category log search + NDJSON export, 3-layer `bans` (`character`/`account`/`ip`/`mute`), live config updates, and federated directory pruning.
- **Log Rotation**: SQLite `audit_logs` trims above `5,000` rows (`AUDIT_HOT_MAX_ROWS`), while `<db_parent>/logs/audit.jsonl` rotates at `5 MiB` (`AUDIT_ROTATE_BYTES`) into up to `14` gzip archives.

---

## 4. Prometheus `/metrics` (Optional Scraper Endpoint)

- `GET /metrics` returns Prometheus exposition format (`text/plain; version=0.0.4`) including player counts (human vs bot), online player gauges, and lifetime counters (`durango_items_gathered_total`, `durango_items_crafted_total`, `durango_dinos_spawned_total`, `durango_dinos_live`, `durango_t_stone_circulating`, `durango_t_stone_market_volume_total`, `durango_decay_destroyed_total`, `durango_island_dinos_live`).
- Because `/metrics` requires `Authorization: Bearer <DURANGO_ADMIN_TOKEN>` or `X-Admin-Token`, opening it directly in a browser when `DURANGO_ADMIN_TOKEN` is set returns `{"error":"invalid_admin_token"}` — use `/admin` for browser dashboards and reserve `/metrics` for Prometheus scrapers.

---

## 5. Graceful Shutdown & Backups
- `durango-server` traps `SIGINT` / `SIGTERM`, calls `flush_all_live_clients()` to persist online player vitals/positions to SQLite, and exits cleanly.
- Back up SQLite safely online via `sqlite3 .work/durango.db ".backup durango-backup.db"`, never by raw `cp` while WAL writes are active.
