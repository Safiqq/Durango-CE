# Durango-CE

**Durango-CE** is a cleanroom Rust authoritative survival-MMO server, HTTP gateway, AI bot runner, and wire-protocol engine paired with a C# HUD polish mod (`client-mod/HudPolishMod.cs`) for private non-commercial playtesting.

> **Notice**: Only original cleanroom Rust/C#/script code is tracked in this repository. Never commit or redistribute decompiled trees or proprietary upstream Unity binaries/assets (all local Unity `6000.6.3f1` workspace/build artifacts live strictly in gitignored `.work/`). Phase 1 stays strictly non-commercial and zero-paywall; see [`docs/ADR.md`](docs/ADR.md) for the Phase 2 Original-IP commercial boundary.

---

## Architecture Overview

| Component | Path | Responsibility |
|---|---|---|
| **Wire Codec** | [`crates/durango-wire`](crates/durango-wire/src/lib.rs) | 24-byte LE header + raw Snappy block-compressed MessagePack frames (`TC_*`) |
| **Game Server** | [`crates/durango-server`](crates/durango-server/src/lib.rs) | HTTP Gateway (`:8190`), TCP Game Server (`:8191`), **37-table** SQLite WAL persistence, **24-file** `GameCatalog` / `DataPack` loader, CA attestation, `/admin` (+ Statistics & AI Bots), `/wiki`, and `/metrics` |
| **AI Survivors** | [`crates/durango-bot`](crates/durango-bot/src/lib.rs) | Autonomous Wire/HTTP bot client (`Gatherer`, `Hunter`, `Builder`, `Explorer`, `Crafter`) with A* dry-land pathfinding |
| **Config & Web** | [`config/`](config/servers.json) | Default server seed (`config/servers.json`), Data Pack template (`config/datapack-template/datapack.json`), and `durango-ce.com` reverse proxy (`config/Caddyfile.durango-ce.com`) |
| **Client UI Mod** | [`client-mod/HudPolishMod.cs`](client-mod/HudPolishMod.cs) | Consistent HUD/Menu typography & captions, Fatigue `>>`/`<<` arrows, Map `FatigueWidget` rate, Auto Combat targeting/chasing, depleted resource cleanup, Island Market labels, and native ESC Menu/Exit flow |
| **Scripts** | [`scripts/`](scripts/play-local.sh) | Local play (`play-local.sh`, `play-linux.sh`), client setup/sanitization (`scripts/client/`), and gitignored QA/Ops (`scripts/qa/`, `scripts/ops/`) |

### Server & Web Model
- **Website & Live Wiki (`https://durango-ce.com`)**: Official web portal (`https://durango-ce.com`) and live searchable Wild Lands Wiki (`https://durango-ce.com/wiki` / `https://wiki.durango-ce.com`), backed directly by `durango-server`'s `/wiki` and `/wiki/data.json` (with `Cache-Control: public, max-age=300` and CORS enabled for Cloudflare edge caching). Client release binaries (`.exe`/`.apk`) should be hosted on GitHub Releases or Cloudflare R2 rather than the 512 GB/mo Tencent Lighthouse VM.
- **Local Server**: Auto-runs on loopback (`127.0.0.1:8190` / `127.0.0.1:8191`) when launching via `./scripts/play-local.sh` or `.work/dist/linux/Durango.sh`.
- **Community Servers + Official CA (`http://43.134.94.253:8190`)**: Anyone can host a Community Server with `durango-server`. Every time the client enters the Lobby / Main Menu, it fetches `http://43.134.94.253:8190/servers.json` from the CA and lists **Local Server** alongside all **Trusted Community Servers**.

---

## Linux Quickstart & Verification

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 1. Full workspace test suite + strict lint
cargo test --workspace
cargo clippy --workspace --all-targets

# 2. Primary Linux local playtest (builds durango-server, refreshes ClientMod if needed,
#    preserves .work/durango.db, and launches .work/client/ via Wine + play-linux.sh)
./scripts/play-local.sh

# 3. Open live web tools while server is running
#    - Searchable Game Encyclopedia: http://127.0.0.1:8190/wiki
#    - Operations & World Statistics: http://127.0.0.1:8190/admin
#    - Live Community Directory:      http://127.0.0.1:8190/directory

# 4. Validate a Data Pack manifest and SHA-256 digests (optional)
cargo run -p durango-server -- --validate-datapack config/datapack-template

# 5. Local headless E2E & VM deployment (gitignored local ops scripts)
xvfb-run -a -s "-screen 0 1280x720x24" ./scripts/qa/playtest-e2e.sh
./scripts/ops/deploy-vps.sh --host 43.134.94.253 --user ubuntu --key ~/.ssh/tencent.pem --skip-data
```

---

## Documentation

- [`AGENTS.md`](AGENTS.md) — Mandatory verification, Linux playtest, Nexon parity, and cleanroom rules
- [`CHANGELOG.md`](CHANGELOG.md) — Release history and recent gameplay, economy, server, and client-mod updates
- [`docs/PROTOCOL.md`](docs/PROTOCOL.md) — TCP 24-byte + Snappy/MessagePack wire framing, TypeCodes, and HTTP Gateway API
- [`docs/DATA_AND_SCHEMA.md`](docs/DATA_AND_SCHEMA.md) — Server `DataPack` (24 JSON catalog files) and 37-table SQLite schema
- [`docs/OPERATIONS.md`](docs/OPERATIONS.md) — Build, Linux play-local runbook, `/admin` Statistics & Bots console, `/wiki`, and `/metrics`
- [`docs/ADR.md`](docs/ADR.md) — Architectural decision records & Phase 1 → Original-IP Phase 2 boundaries
