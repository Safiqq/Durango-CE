# Durango-CE — Project Rules & Architecture Strategy

> **Applies to ALL human contributors and ALL AI coding agents** operating in this repository.

---

## 1. Architecture & Cleanroom Strategy

1. **Keep Git ultra-lean**: Never commit decompiled C# trees, Unity assets, AssetBundles, `.dll`/`.exe` binaries, `.iso` images, or `release/` archives. Never create stale `.handoff.md` dumps or ad-hoc markdown sprawl.
2. **Authoritative Rust Workspace (`durango-server`, `durango-wire`, `durango-gateway`, `durango-bot`)**:
   - Cleanroom Rust HTTP Gateway (`:8190`), MsgPack/Snappy TCP Game Server (`:8191`), **37-table** SQLite WAL persistence, CA attestation, `/admin` Operations + **Statistics** console, `/wiki` (`/wiki/data.json`) live encyclopedia, `/metrics`, quests, and persistent AI bot survivors (`durango-bot`).
   - **Data Pack Abstraction (`DURANGO_DATA_PACK_DIR`)**: Self-contained content packs (`datapack.json` + SHA-256 verification + `--validate-datapack <dir>`) decoupling engine binaries from game data, while preserving backward compatibility with `DURANGO_ASSETS_DIR`, `DURANGO_TERRAINS_DIR`, and synthetic fallback mode.
3. **Private Non-Commercial Legacy Client (`.work/client/` + `client-mod/`) & Linux Playtest Loop**:
   - Primary Linux playtesting runs via `./scripts/play-local.sh` (which builds `durango-server`, refreshes `DurangoCE.ClientMod.dll` if needed, preserves `.work/durango.db`, and launches `.work/client/DurangoV2.exe` via `./scripts/play-linux.sh` + Wine) paired with our clean C# UI mod (`client-mod/HudPolishMod.cs`), neutralizing `OffServerHardwareId::AddTo`, `TestBridge::StartListener`, `RavenClient::*`, leaked Sentry DSNs, and leaked Slack webhooks, and pointing `offserver.txt` strictly to loopback (`http://127.0.0.1:8190`) by default.
   - **NEVER extract or execute upstream `DurangoLauncher.exe`** or unmodified upstream binaries, and do not redistribute proprietary upstream Unity assets.

---

## 2. Mandatory Rules

1. **Always Verify Against Running Binaries Yourself (Local + VM)**:
   - Never ask the user to manually test unverified code.
   - Preserve existing `.work/durango.db` save data during local rebuilds unless a destructive schema reset is explicitly approved.
   - After every server or client change, verify all checks in sequence:
     1. `PATH="$HOME/.cargo/bin:$PATH" cargo test --workspace` and `cargo clippy --workspace --all-targets`.
     2. Build `client-mod/DurangoCE.ClientMod.csproj` cleanly with `/home/safiqq/.dotnet/dotnet build client-mod/DurangoCE.ClientMod.csproj -p:BaseIntermediateOutputPath="$PWD/.work/client-mod-obj/" && rm -rf client-mod/obj` (and refresh `.work/client/` via `python3 scripts/setup-client.py --mod-only` + run headless E2E `xvfb-run -a -s "-screen 0 1280x720x24" ./scripts/playtest-e2e.sh` when modifying client UI). When modifying `unity6-client/`, also run `/home/safiqq/.dotnet/dotnet run --project unity6-client/Tests/DurangoCE.Slice1ATests.csproj -p:BaseIntermediateOutputPath="$PWD/.work/unity6-tests-obj/" && rm -rf unity6-client/Tests/obj unity6-client/Tests/bin`.
     3. Rebuild local `durango-server` (`cargo build -p durango-server`) for `./scripts/play-local.sh`.
     4. Deploy to the live CA VM (`./scripts/deploy-vps.sh --host 43.134.94.253 --key ~/.ssh/tencent.pem --user ubuntu --skip-data`) and verify live endpoints (`GET /status`, `GET /wiki/data.json`, etc.) before reporting completion.
2. **Original Nexon *Durango: Wild Lands* Parity Mandate**:
   - Cross-check loaded `assets/` definitions and authentic Nexon mechanics (gather drops, level-tier scaling, durability & wilderness decay, material tag inheritance/modifiers, status effects & climate resistance, skill research wait timers, titles, clans, unstable factors) instead of inventing shortcuts.
3. **Strict Security, IP Boundary & Commercial Pre-Launch Guardrails**:
   - **NEVER execute `DurangoLauncher.exe`** or unmodified upstream binaries.
   - **Zero paywalls in Phase 1** (Community Edition preservation remains 100% free-to-play with earned in-game progression).
   - **Unity 6 Cleanroom Client (`unity6-client/`)**: Build incrementally one vertical slice at a time (`Auth/Entry` → `Terrain/Movement` → `Gather/Bag/Survival` → `Craft/Build/Domains` → `Wildlife Combat` → `Market/Clans/Quests/Cosmetics`) speaking `durango-wire` + HTTP Gateway (`:8190`) while keeping `./scripts/play-local.sh` intact. Never copy Nexon IL code, AssetBundles, models, textures, audio, or trademarks into `unity6-client/`. Keep Unity build/cache artifacts (`Library/`, `Temp/`, `Obj/`, `Builds/`, `bin/`, `obj/`) excluded from Git.
   - **Phase 2 Commercialization & Indonesia Individual Launch Reminder**: Any future commercial Phase 2 release requires original IP, original `DataPack` assets, cleanroom Unity 6 client, opt-in feature gates (`commercial-auth`, `postgres-repo`, `commercial-billing`), zero-P2W Option A cosmetics/hosting, and counsel review per [`docs/ADR.md`](docs/ADR.md) and [`docs/PHASE2_MASTERPLAN.md`](docs/PHASE2_MASTERPLAN.md). **MANDATORY AGENT REMINDER**: Whenever implementing `commercial-*` features, payment flows, Steamworks/Storefront configs, or preparing a public paid launch, **explicitly remind the user** to complete the **Indonesian Regulatory & Tax Checklist (Before Public Paid Launch)**: OSS `NIB Perorangan` (`KBLI 58211`), `PSE Komdigi` (`pse.komdigi.go.id`), mandatory `IGRS` age rating (`igrs.id`), and `NIK/NPWP` (`PPh Final UMKM 0.5%` / `0%` under Rp 500M + annual `SPT Tahunan 1770` + `W-8BEN` Foreign TIN).
   - Zero third-party telemetry, zero leaked DSNs/webhooks/secrets, and zero unapproved external VPS IPs in tracked files or scripts (only the immutable official Durango-CE CA endpoint `http://43.134.94.253:8190` is pinned).
   - Always check `git status --short` before finishing any task.
4. **Single-Source Documentation & Anti-Bloat Guardrails**:
   - Keep tracked markdowns purely architectural and operations-focused (no doc sprawl); all searchable item/tag/recipe/fauna/title/island encyclopedia data lives dynamically in `durango-server` (`/wiki` & `/wiki/data.json`).
   - This folder (`Durango-CE-Legacy`) preserves the standalone pre-Unity-6 Rust server + legacy client (`client-mod/`) codebase, kept separate from the Unity 6 cleanroom migration.
5. **Regular Git Checkpoint Commits & Private Remote Pushes**:
   - Commit verified milestones and fixes regularly (keeping `git status --short` free of build caches/artifacts) rather than letting work pile up uncommitted.
   - Push verified commits to `origin` after each completed milestone **only when `origin` points to the user's private repository** — never push to the legacy public fork `https://github.com/Safiqq/Durango-CE.git`. If no private `origin` is configured yet, commit locally and remind the user to attach their private repository URL.
