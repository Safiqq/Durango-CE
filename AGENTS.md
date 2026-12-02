# Durango-CE — Project Rules & Architecture Strategy

> **Applies to ALL human contributors and ALL AI coding agents** operating in this repository.

---

## 1. Architecture & Cleanroom Strategy

1. **Keep Git ultra-lean**: Never commit decompiled C# trees, Unity assets, AssetBundles, `.dll`/`.exe` binaries, `.iso` images, or `release/` archives. Never create stale `.handoff.md` dumps or ad-hoc markdown sprawl.
2. **Authoritative Rust Workspace (`durango-server`, `durango-wire`, `durango-bot`)**:
   - Cleanroom Rust HTTP Gateway (`:8190`), MsgPack/Snappy TCP Game Server (`:8191`), **37-table** SQLite WAL persistence, CA attestation, `/admin` Operations + **Statistics** console, `/metrics`, quests, and persistent AI bot survivors (`durango-bot`). (The public website and Wild Lands Encyclopedia live in the separate `durango-ce-web` repo at `https://durango-ce.com` & `https://durango-ce.com/wiki`.)
   - **Data Pack Abstraction (`DURANGO_DATA_PACK_DIR`)**: Self-contained content packs (`datapack.json` + SHA-256 verification + `--validate-datapack <dir>`) decoupling engine binaries from game data, while preserving backward compatibility with `DURANGO_ASSETS_DIR`, `DURANGO_TERRAINS_DIR`, and synthetic fallback mode.
3. **Private Non-Commercial Client Workspace (`.work/` + `client-mod/`) & Playtest Loop**:
   - Primary Linux playtesting runs via `./scripts/play-local.sh` (which builds `durango-server`, refreshes `DurangoCE.ClientMod.dll` if needed, preserves `.work/durango.db`, and launches `.work/client/DurangoV2.exe` via `./scripts/play-linux.sh` + Wine) paired with our clean C# UI mod (`client-mod/HudPolishMod.cs`), neutralizing hardware fingerprinting, unauthenticated TCP bridges, Sentry/Slack leaks, and external third-party URLs.
   - Local gitignored Unity `6000.6.3f1` client work lives in `.work/unity6-project/` and builds unified Release outputs into `.work/dist/{windows/Durango.exe, linux/Durango.x86_64 + Durango.sh, android/Durango.apk}` using `durango.cfg`, live CA (`http://43.134.94.253:8190/servers.json`) + Local Server merging, and compile-time gated `TestBridge.cs` (`#if UNITY_EDITOR || DEVELOPMENT_BUILD` + `--qa-bridge-token` + `127.0.0.1` + constant-time auth + HTTP-verb drop).
   - **NEVER extract or execute upstream `DurangoLauncher.exe`** or unmodified upstream binaries, and do not commit or redistribute proprietary upstream Unity assets.

---

## 2. Mandatory Rules

1. **Always Verify Against Running Binaries Yourself (Local + VM)**:
   - Never ask the user to manually test unverified code.
   - Preserve existing `.work/durango.db` save data during local rebuilds unless a destructive schema reset is explicitly approved.
   - After every server or client change, verify all checks in sequence:
     1. `PATH="$HOME/.cargo/bin:$PATH" cargo test --workspace` and `cargo clippy --workspace --all-targets`.
     2. Build `client-mod/DurangoCE.ClientMod.csproj` cleanly with `/home/safiqq/.dotnet/dotnet build client-mod/DurangoCE.ClientMod.csproj -p:BaseIntermediateOutputPath="$PWD/.work/build/client-mod-obj/" && rm -rf client-mod/obj` (and refresh `.work/client/` via `python3 scripts/client/setup-client.py --mod-only` + run headless E2E `xvfb-run -a -s "-screen 0 1280x720x24" ./scripts/qa/playtest-e2e.sh` when modifying client UI).
     3. Rebuild local `durango-server` (`cargo build -p durango-server`) for `./scripts/play-local.sh`.
     4. Deploy to the live CA VM (`./scripts/ops/deploy-vps.sh --host 43.134.94.253 --key ~/.ssh/tencent.pem --user ubuntu --skip-data`) and verify live endpoints (`GET /status`, `GET /wiki/data.json`, etc.) before reporting completion.
2. **Original Nexon *Durango: Wild Lands* Parity Mandate**:
   - Cross-check loaded `assets/` definitions and authentic Nexon mechanics (gather drops, level-tier scaling, durability & wilderness decay, material tag inheritance/modifiers, status effects & climate resistance, skill research wait timers, titles, clans, unstable factors) instead of inventing shortcuts.
3. **Strict Security**:
   - **NEVER execute `DurangoLauncher.exe`** or unmodified upstream binaries.
   - Zero third-party telemetry, zero leaked DSNs/webhooks/secrets, and zero unapproved external VPS IPs in tracked files or scripts (only the immutable official Durango-CE CA endpoint `http://43.134.94.253:8190` is pinned).
   - Always check `git status --short` before finishing any task.
4. **Single-Source Documentation & Anti-Bloat Guardrails**:
   - Keep tracked markdowns purely architectural and operations-focused (no doc sprawl); all searchable item/tag/recipe/fauna/title/island encyclopedia data lives dynamically in `durango-server` (`/wiki` & `/wiki/data.json`).
5. **Regular Git Checkpoint Commits & Private Remote Pushes**:
   - Commit verified milestones and fixes regularly (keeping `git status --short` free of build caches/artifacts) rather than letting work pile up uncommitted.
   - Push verified commits to `origin` after each completed milestone **only when `origin` points to the user's private repository** — never push to the legacy public fork `https://github.com/Safiqq/Durango-CE.git`. If no private `origin` is configured yet, commit locally and remind the user to attach their private repository URL.
