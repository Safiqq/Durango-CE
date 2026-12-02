# Durango-CE

**Durango-CE** is a cleanroom Rust authoritative survival-MMO server, HTTP gateway, AI bot runner, and wire-protocol engine paired with a C# HUD polish mod (`client-mod/HudPolishMod.cs`) for private Linux/Wine local playtesting with the sanitized Unity client (`.work/client/`).

> **Notice**: Only original cleanroom Rust/C#/script code is tracked in this repository. Never commit or redistribute proprietary upstream Unity binaries or assets. Phase 1 stays strictly non-commercial and zero-paywall; see [`docs/ADR.md`](docs/ADR.md) for the Phase 2 Original-IP commercial boundary.

---

## Architecture Overview

| Component | Path | Responsibility |
|---|---|---|
| **Wire Codec** | [`crates/durango-wire`](crates/durango-wire/src/lib.rs) | 24-byte LE header + raw Snappy block-compressed MessagePack frames (`TC_*`) |
| **Game Server** | [`crates/durango-server`](crates/durango-server/src/lib.rs) | HTTP Gateway (`:8190`), TCP Game Server (`:8191`), **37-table** SQLite WAL persistence, **24-file** `GameCatalog` / `DataPack` loader, CA attestation, `/admin` (+ Statistics & AI Bots), `/wiki`, and `/metrics` |
| **AI Survivors** | [`crates/durango-bot`](crates/durango-bot/src/lib.rs) | Autonomous Wire/HTTP bot client (`Gatherer`, `Hunter`, `Builder`, `Explorer`, `Crafter`) with A* dry-land pathfinding |
| **Standalone Gateway** | [`crates/durango-gateway`](crates/durango-gateway/src/lib.rs) | Lightweight HTTP gateway & asset server |
| **Data Pack Template** | [`datapack-template/datapack.json`](datapack-template/datapack.json) | Content pack manifest starter (`DURANGO_DATA_PACK_DIR`) |
| **Unity 6 Client (Phase 2)** | [`unity6-client`](unity6-client/Assets/Scripts/Core/Auth/CleanroomClientSession.cs) | Cleanroom Unity 6 client built in vertical slices (Slice 1A `Auth/Entry` live-verified) speaking `durango-wire` + HTTP Gateway |
| **Client UI Mod** | [`client-mod/HudPolishMod.cs`](client-mod/HudPolishMod.cs) | Consistent HUD/Menu typography & captions, Fatigue `>>`/`<<` arrows, Map `FatigueWidget` rate, Auto Combat targeting/chasing, depleted resource cleanup, Island Market labels, and native ESC Menu/Exit flow |

Every non-CA `durango-server` instance immutably syncs [`http://43.134.94.253:8190/servers.json`](http://43.134.94.253:8190/servers.json) automatically (zero flags needed) so **Select Server** displays both your local server and CA community servers.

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

# 4. Build C# ClientMod & test cleanroom Unity 6 Slice 1A against live durango-server
"$HOME/.dotnet/dotnet" build client-mod/DurangoCE.ClientMod.csproj \
  -p:BaseIntermediateOutputPath="$PWD/.work/client-mod-obj/" && rm -rf client-mod/obj
"$HOME/.dotnet/dotnet" run --project unity6-client/Tests/DurangoCE.Slice1ATests.csproj \
  -p:BaseIntermediateOutputPath="$PWD/.work/unity6-tests-obj/" && rm -rf unity6-client/Tests/obj unity6-client/Tests/bin

# 5. Validate a Data Pack manifest and SHA-256 digests (optional)
cargo run -p durango-server -- --validate-datapack datapack-template

# 6. Local headless E2E & VM deployment (gitignored local ops scripts)
xvfb-run -a -s "-screen 0 1280x720x24" ./scripts/playtest-e2e.sh
./scripts/deploy-vps.sh --host 43.134.94.253 --user ubuntu --key ~/.ssh/tencent.pem --skip-data
```

---

## Documentation

- [`AGENTS.md`](AGENTS.md) — Mandatory verification, Linux playtest, Nexon parity, and cleanroom rules
- [`CHANGELOG.md`](CHANGELOG.md) — Release history and recent gameplay, economy, server, and client-mod updates
- [`docs/PROTOCOL.md`](docs/PROTOCOL.md) — TCP 24-byte + Snappy/MessagePack wire framing, TypeCodes, and HTTP Gateway API
- [`docs/DATA_AND_SCHEMA.md`](docs/DATA_AND_SCHEMA.md) — Server `DataPack` (24 JSON catalog files) and 37-table SQLite schema
- [`docs/OPERATIONS.md`](docs/OPERATIONS.md) — Build, Linux play-local runbook, `/admin` Statistics & Bots console, `/wiki`, and `/metrics`
- [`docs/ADR.md`](docs/ADR.md) — Architectural decision records & Phase 1 → Original-IP Phase 2 boundaries
- [`docs/PHASE2_MASTERPLAN.md`](docs/PHASE2_MASTERPLAN.md) — Unity 6 zero-lost-feature migration plan, Option A cosmetic monetization & Indonesia individual launch guide
