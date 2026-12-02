# Architecture Decision Records (ADR)

Concise record of key architectural decisions for the cleanroom Durango-CE platform and the phased boundary toward an original commercial release (full roadmap in [`PHASE2_MASTERPLAN.md`](PHASE2_MASTERPLAN.md)).

---

## ADR-001: Cleanroom Rust Client & Launcher Replacing Legacy Client Patching
- **Status**: Deferred (Phase 2 — Currently in Phase 1)
- **Context**: Phase 1 relies on deterministic IL sanitization (`scripts/sanitize_client.py`) and `DurangoCE.ClientMod` (`client-mod/HudPolishMod.cs`) over `.work/client/DurangoV2.exe` paired with the tracked Rust workspace (`durango-wire`, `durango-bot`, `durango-gateway`, `durango-server`) and Wine (`./scripts/play-local.sh` on Linux) while enforcing strict safety rules (never running `DurangoLauncher.exe`, stripping telemetry/webhooks). That legacy-client setup cannot ship commercially and depends on third-party proprietary client assets.
- **Decision**: In Phase 2, build 100% original cleanroom client crates/apps speaking the `durango-wire` 24-byte + Snappy/MsgPack TCP and HTTP gateway protocols with swappable original `DataPack` assets under an original IP/brand.
- **Consequences**: Clear legal and technical migration path to zero runtime dependency on `DurangoV2.exe`, `Assembly-CSharp.dll`, or Wine.

## ADR-002: Server Data Pack Abstraction (`DURANGO_DATA_PACK_DIR`)
- **Status**: Accepted
- **Context**: `durango-server` previously discovered `assets_dir`, `terrains_dir`, and `locales` implicitly via separate env vars and `.work/data/` fallbacks with no schema versioning or manifest integrity checks.
- **Decision**: Introduce [`crates/durango-server/src/datapack.rs`](../crates/durango-server/src/datapack.rs) (`DataPack`, `datapack.json` with `schema_version = 1`, `pack_id`, `version`, `assets_dir`, `terrains_dir`, `locales_dir`, `sha256` verification map, and `--validate-datapack <dir>` CLI), while keeping `DURANGO_ASSETS_DIR`/`DURANGO_TERRAINS_DIR` and synthetic fallback mode 100% backward-compatible.
- **Consequences**: Original Phase 2 content packs drop in deterministically with path-traversal protection and constant-time SHA-256 verification.

## ADR-003: Single CA Federation, Role Separation, Anti-Tamper Approval & Server Authority
- **Status**: Accepted
- **Context**: One global Durango CA should govern Trusted Servers across the entire game, while every player runs a default Local Server (`127.0.0.1:8190`) and any community host can run independent Durango Game Servers and request Trusted Server listing on the Official CA — with modified/tampered server binaries or altered gameplay assets automatically rejected. Previously, `durango-server` always co-hosted both CA and Game Server routes on `:8190`.
- **Decision**:
  - **Explicit Role Separation (`DURANGO_ROLE` / CLI)**:
    - `combined` (default): Co-hosts CA + playable Game Server on the same host (ideal for single-VM testing on `43.134.94.253:8190`).
    - `ca` (`--ca-only`): Dedicated Durango CA & Trusted Server Directory ONLY — skips TCP `:8191`, wildlife AI, bots, and game auth routes, and omits `"self"` from `/servers.json`.
    - `server` (`--server-only`): Playable Durango Game Server ONLY (local `127.0.0.1:8190` or public community shard) — serves `/api/attestation` for CA probes and refuses `/api/ca/*` calls (`403 not_a_ca`).
  - **Tamper-Proof Community Server Registration & Approval Queue (`POST /api/ca/register`, `ca_server_registrations`)**:
    - Any user can request adding their server to the Official CA. The CA performs an **active reverse-probe** (`GET {gateway}/api/attestation?nonce=...`) and validates `exe_sha256`, `assets_digest`, and HMAC-SHA256 release proofs against `CaAllowlist` (or canonical CA binary/asset parity if no external allowlist file is set).
    - **Altered Server Code/Assets -> Immediate Automatic Rejection (`403 untrusted_server_binary`)**, persisted as `rejected` in SQLite `ca_server_registrations`.
    - **Unmodified Official Builds**: Queued as `pending` (`202 Accepted`) for manual CA owner review via `/admin/ca/requests/{id}/approve` or `/reject`, OR automatically approved (`200 OK`) when `DURANGO_CA_AUTO_APPROVE_ATTESTED=true`.
  - **Client Integrity & Server-Authoritative Simulation**:
    - All gameplay mutations (gathering, crafting, tag modifiers, skill research timers, market T-Stone transfers, durability decay/repair, building collapse, climate fatigue, clan research, quests) are **100% server-authoritative** with SQLite WAL transactions (38 tables) and 3-layer moderation (`bans`). Because no untrusted client can prove its own integrity against a determined debugger on a user-controlled PC, server authority is the hard anti-cheat boundary; signed official client builds + build-version checks serve as defense-in-depth.
  - Zero unapproved external VPS IPs, DSNs, or third-party webhooks are permitted in source or config (only the immutable official Durango-CE CA endpoint `http://43.134.94.253:8190` is pinned for directory federation and attestation).
- **Consequences**: One CA cleanly coordinates unlimited untampered Trusted Game Servers; every client accesses all Trusted Servers + its default Local Server seamlessly; moving the CA to its own dedicated host/port later requires zero client architecture changes.

## ADR-004: Zero-Paywall Phase 1 & Feature-Gated Phase 2 Commercial Isolation
- **Status**: Accepted (Phase 1 Active) / Proposed (Phase 2 Opt-In Features)
- **Context**: Phase 1 Community Edition must stay 100% free of cash-shop gating, pay-to-skip timers, and telemetry bloat, while preserving a clean path if the cleanroom engine powers an original-IP commercial title later.
- **Decision**:
  - **Phase 1 (Non-Negotiable)**: Keep zero paywalls in `durango-server` (`default = []`), zero billing/telemetry SDKs, and runtime flags off by default (`DURANGO_AUTH_MODE=local_secret`, `DURANGO_BILLING_ENABLED=false`, `DURANGO_TELEMETRY_ENABLED=false`, `DURANGO_CRASH_REPORTS_ENABLED=false`).
  - **Phase 2 Commercialization Sequence (Only Under Original IP + Original `DataPack` + Original Client)**:
    1. *IP & Brand Split*: Establish original game name, lore, and copyrightable assets before accepting \$1.
    2. *Feature-Gated Modules*: Implement `commercial-auth` (OIDC/Steam/platform login), `postgres-repo` (multi-region shard storage), and `commercial-billing` (server-authoritative append-only entitlement ledger) strictly behind Cargo features.
    3. *Fair Survival Monetization*: Prefer buy-to-play, managed private realm hosting, or purely cosmetic outfits/camp themes/pet skins/character slots rather than selling combat power or paywalling core gathering/crafting.
    4. *Privacy & Counsel Sign-Off*: Complete `ADR-006` PII scrubbing and `ADR-007` legal review prior to any launch.
- **Consequences**: Phase 1 binaries stay fast, local-first, and fair; Phase 2 commercial modules reuse the exact server architecture without rewriting gameplay logic.

## ADR-005: Canonical Identity & Repository Storage Boundaries
- **Status**: Accepted (`usr_<24-hex>`) / Proposed (`postgres-repo`)
- **Context**: `durango-server` currently derives `usr_<24-hex>` directly from a secret hash and queries `rusqlite` directly across 37 SQLite tables in `db.rs`.
- **Decision**: Retain `usr_<24-hex>` as the immutable internal account key across all gameplay tables; add `accounts` + `account_identities` (`(provider, subject) -> owner_key`) for OAuth2/OIDC via an `AuthProvider` trait; refactor `db.rs` behind domain repository traits (`SqliteBackend` default, `PostgresBackend` via `postgres-repo`) with numbered SQL migrations.
- **Consequences**: Zero foreign-key rewrites when migrating from local secret auth + SQLite to OIDC + multi-region Postgres shards.

## ADR-006: Privacy-First Telemetry & DSAR Completeness
- **Status**: Proposed
- **Context**: Current `/metrics` includes `account`, `name`, and `ip` labels alongside aggregate gameplay counters (`server_counters`, `item_activity_stats`), and `delete_character` focuses on active player tables while `audit_logs` retains text summaries.
- **Decision**: Keep `/admin/snapshot` and `/metrics` behind fail-closed `verify_admin_request`; strip player PII labels from Prometheus exports prior to multi-tenant commercial hosting; require explicit opt-in and scrubbing for crash reports; implement full 37-table GDPR/CCPA export (`POST /api/account/export`) and erasure/anonymization (`POST /api/account/erase`).
- **Consequences**: Full player privacy compliance before commercial shard launch.

## ADR-007: Licensing & Commercial Transition Options
- **Status**: Proposed (`[LEGAL REVIEW REQUIRED BEFORE COMMERCIAL RELEASE]`)
- **Context**: The repository separates original cleanroom Rust/C# engine code from externally supplied `DataPack` content (`DURANGO_DATA_PACK_DIR`).
- **Decision**: Maintain the draft [`LICENSE`](../LICENSE) at repository root marked `[LEGAL REVIEW REQUIRED BEFORE COMMERCIAL RELEASE]`, strictly excluding third-party game assets. Before commercial launch, legal counsel should select:
  1. **All-Rights-Reserved Proprietary Commercial** (default draft in `LICENSE`): Full IP control for commercial game/hosting distribution.
  2. **Open-Core / Dual-License (`BSL 1.1` or `AGPLv3` + Commercial)**: Community-hostable `durango-wire`/`durango-server` + commercial licensing for managed hosting, storefront, and proprietary client/assets.
- **Consequences**: Clear legal separation between Phase 1 non-commercial preservation research and any Phase 2 commercial product.

## ADR-008: Unity 6.3 LTS Layered Architecture & Data-Driven Stories/Quests
- **Status**: Accepted
- **Context**: In the legacy client, quest scripts were packed inside opaque binary tables, making the game's narrative impossible to inspect or edit cleanly. Meanwhile, authoritative quest state in `durango-server` lives in [`crates/durango-server/src/quests.rs`](../crates/durango-server/src/quests.rs) (`SLICE_QUEST_DEFS`, 54 quest IDs across Track 2 Story, Track 3 Sunset Horizon, and Weekly Dispatches).
- **Decision**: Structure [`unity6-client/Assets/`](../unity6-client/Assets) into strict architectural layers:
  - `Scripts/Core/` (`Wire`, `Net`, `Auth`, `I18n`, `Narrative`): 100% pure C# (zero `UnityEngine` dependency), unit- and E2E-tested via `unity6-client/Tests/DurangoCE.Slice1ATests.csproj`.
  - `Scripts/Systems/` (`GameBootstrap`, `ServerDirectorySystem`, `StoryQuestSystem`): Runtime domain orchestration (Official CA Trusted Servers + default Local Server + CA submission; Story & Quest state).
  - `Scripts/World/` (`ExpeditionWorldStage`): Real-time URP 17.3 3D biomes, Blender 5.2 LTS Cycles PBR assets, camera & minimap.
  - `Scripts/UI/` (`UIStyleTokens`, `DurangoArtCatalog`, `DurangoUIShell`): Production uGUI HUD, Bag, Construction, Sail Chart, and interactive **Expedition Stories & Quests Journal (`J`)**.
  - `Data/Stories/*.json`: Cleanroom human-readable JSON chapter & quest scripts (`01_prologue_landfall.json`, `02_frontier_expedition.json`, `03_sunset_horizon.json`, `04_weekly_dispatches.json`) mapped 1:1 to `quests.rs` IDs and serialized as `TextAsset[]` into standalone builds.
- **Consequences**: Every story beat, dialogue transmission, objective, and lore note is human-readable, version-controlled, unit-tested, and decoupled from C# code, while authoritative progression stays on `durango-server`.
