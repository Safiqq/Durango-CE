# Durango-CE Operations Runbook

Server build, configuration, `/admin` Operations + **Statistics** console, `/metrics`, and Community Server federation guide grounded in [`crates/durango-server`](../crates/durango-server/src/main.rs), [`http.rs`](../crates/durango-server/src/http.rs), and [`db.rs`](../crates/durango-server/src/db.rs).

---

## 1. Build & Verify

```bash
# Full workspace build, tests, and strict lint
cargo build --release --bin durango-server --bin durango-setup
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Estimate host player capacity
./target/release/durango-server --estimate-capacity

# Validate a server Data Pack offline
./target/release/durango-server --validate-datapack /path/to/datapack
```

For guided configuration, run `./target/release/durango-setup`.

---

## 2. Server Environment Configuration (`main.rs`)

| Variable | Default | Description |
|---|---|---|
| `DURANGO_HTTP_BIND` / `DURANGO_HTTP_ADDR` | `127.0.0.1:8190` | HTTP gateway, `/admin`, `/metrics`, `/directory` bind address |
| `DURANGO_TCP_ADDR` | `127.0.0.1:8191` | Game TCP wire server bind address |
| `DURANGO_PUBLIC_HOST` | `127.0.0.1` | Public host/IP advertised in `/entry` and directory heartbeats |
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
| `DURANGO_ROLE` | `combined` | Operational role: `combined` (CA + Game Server), `ca` (`--ca-only` dedicated CA & Directory, no TCP `:8191`), or `server` (`--server-only` playable Game Server) |
| `DURANGO_CA_URL` | `https://api.durango-ce.com` | Official Durango-CE Authority base URL queried by community servers |
| `DURANGO_CA_ALLOWLIST_FILE` | *(unset)* | JSON allowlist (`CaAllowlist`) of official release `exe_sha256`, `assets_digest`, and `hmac_key` |
| `DURANGO_CA_REQUIRE_ATTESTATION` | `false` | Require verified CA release attestation on directory heartbeats |
| `DURANGO_CA_AUTO_APPROVE_ATTESTED` | `false` | If `true`, `POST /api/ca/register` auto-approves untampered official builds; if `false`, verified builds queue as `pending` for manual CA approval |
| `DURANGO_CA_REQUIRE_APPROVAL` | `false` | Require servers to be `approved` in `ca_server_registrations` before heartbeats list them |
| `DURANGO_NOTICE` | `""` | Server banner returned by `GET /notice` |
| `RUST_LOG` | `info` | Tracing level (`trace`, `debug`, `info`, `warn`, `error`) |

### Community Server Federation & Trusted Listing
- **Official Authority (`https://api.durango-ce.com`)**: Clients fetch Trusted Community Servers from `GET https://api.durango-ce.com/servers.json` and merge them with their Local Server (`127.0.0.1:8190`) on desktop.
- **Requesting Trusted Listing**:
  1. Run an unmodified official `durango-server --server-only` and submit `POST https://api.durango-ce.com/api/ca/register` with `{ name, gateway, region, owner_contact }`.
  2. The Authority performs a reverse probe (`GET {gateway}/api/attestation?nonce=...`) and verifies `exe_sha256`, `assets_digest`, and HMAC-SHA256 proofs.
  3. Tampered binaries or assets are rejected (`403 untrusted_server_binary`); verified builds are approved or queued for review.

---

## 3. Web Console (`/admin`) & Encyclopedia

- **Wild Lands Encyclopedia**: Hosted at [https://durango-ce.com/wiki](https://durango-ce.com/wiki) (standalone Cloudflare Pages CDN).
- **`/admin` — Operations, Statistics & AI Bots**:
  - Open `http://<http_bind>/admin` and sign in with `DURANGO_ADMIN_TOKEN` (loopback without a token is allowed only for local debugging).
  - *Overview*: Online/Session/Event/Ban sparklines, Time-Series SVG (`Auto` / manual intervals / brush zoom), World Summary cards, Live Players, and live log tail.
  - *Statistics*: Persistent Human vs AI Bot KPIs (`items_gathered_*`, `items_crafted_*`, `structures_built_*`, `dinos_killed_*`, `dinos_spawned_total`), Per-Island Live Matrix, T-Stone circulation & Market economy breakdown, Durability decay counters, Clans/Titles/Quests/Skills progression, and Top 15 Gathered & Crafted leaderboards.
  - *Players & AI Bots*: Manage online/offline survivors (`POST /admin/kick`) and spawn/despawn/respawn persistent `durango-bot` AI survivors (`/admin/bots*`).
  - *Explore Logs, Moderation & Administration*: Multi-category log search + NDJSON export, 3-layer `bans` (`character`/`account`/`ip`/`mute`), live config updates, and directory management.
  - *Log Rotation*: SQLite `audit_logs` trims above `5,000` rows (`AUDIT_HOT_MAX_ROWS`), while `<db_parent>/logs/audit.jsonl` rotates at `5 MiB` (`AUDIT_ROTATE_BYTES`) into up to `14` gzip archives.

---

## 4. Prometheus `/metrics` (Optional Scraper Endpoint)

- `GET /metrics` returns Prometheus exposition format (`text/plain; version=0.0.4`) including player counts (human vs bot), online player gauges, and lifetime counters (`durango_items_gathered_total`, `durango_items_crafted_total`, `durango_dinos_spawned_total`, `durango_dinos_live`, `durango_t_stone_circulating`, `durango_t_stone_market_volume_total`, `durango_decay_destroyed_total`, `durango_island_dinos_live`).
- Requires `Authorization: Bearer <DURANGO_ADMIN_TOKEN>` or `X-Admin-Token` when `DURANGO_ADMIN_TOKEN` is set.

---

## 5. Graceful Shutdown & Backups

- `durango-server` traps `SIGINT` / `SIGTERM`, calls `flush_all_live_clients()` to persist online player vitals/positions to SQLite, and exits cleanly.
- Back up SQLite safely online via `sqlite3 /path/to/durango.db ".backup durango-backup.db"`, never by raw `cp` while WAL writes are active.
