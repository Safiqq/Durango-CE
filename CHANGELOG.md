# Durango-CE Changelog

All notable changes to the cleanroom Rust workspace (`durango-server`, `durango-wire`, `durango-bot`), deterministic client sanitizer/mod (`scripts/client/sanitize_client.py`, `client-mod/DurangoCE.ClientMod`), and community operations tooling.

---

## [Unreleased] — 2026-12-02

### Repository Compaction, Unity 6.6 Local Workspace & Security Hardening
- **Compact Repository Restructure**: Removed dead upstream manifests (`android.json`, `pc-launcher.json`), redundant `crates/durango-gateway/`, and unused standalone `durango-bot` binary/deps; organized configs under `config/` (`servers.json`, `datapack-template/`) and scripts under `scripts/{client,qa,ops}/`; consolidated `.work/build/` intermediate caches.
- **Local Unity `6000.6.3f1` Project & Unified `.work/dist/` Pipeline**: Extracted and compiled `.work/unity6-project/` in Unity `6000.6.3f1` with `0` errors via `DurangoBuildPipeline.cs`, producing `.work/dist/windows/Durango.exe`, `.work/dist/linux/Durango.x86_64` (+ auto-Local-Server `Durango.sh`), and `.work/dist/android/Durango.apk` (all gitignored).
- **Config & Server List Cleanup**: Replaced client `offserver.txt` / `Dorangu:Renewal` branding with `durango.cfg` / `Durango` and wired Lobby/Main Menu refresh to fetch live trusted Community Servers from the official CA (`http://43.134.94.253:8190/servers.json`) merged with the auto-started Local Server (`127.0.0.1:8190`).
- **Decoupled Official Website & Wiki (`durango-ce-web` → `https://durango-ce.com`)**: Moved the Wild Lands Encyclopedia out of `durango-server` (removed `wiki_ui.html`, `/wiki`, and `/wiki/data.json` routes) into the separate standalone `durango-ce-web` Cloudflare Pages repository (`https://durango-ce.com` & `https://durango-ce.com/wiki`), and added public CORS + `Cache-Control` headers on `GET /servers.json` for live CA directory display.
- **Unified Dist Builder & Shader Upgrade (`scripts/client/build-dist.sh`)**: Added repeatable batchmode builder for `.work/dist/{windows,linux,android}/` (+ Windows `Play Durango.bat`, Linux `Durango.sh`, Android ARM64 IL2CPP signing, `SHA256SUMS.txt`) and upgraded all 332 ripped dummy shaders in `.work/unity6-project/` to real CG shaders.
- **Hardened QA Bridge (`TestBridge.cs`, Option A)**: Compile-time gated under `#if UNITY_EDITOR || DEVELOPMENT_BUILD` (completely stripped from Release `.exe`/`.x86_64`/`.apk` builds), requiring `--qa-bridge-token <hex>`, loopback-only `127.0.0.1` binding, constant-time token auth, and immediate drop of HTTP-verb probes.

---

## [Unreleased] — 2026-12-01

### Nexon Wild Lands Parity, Economy & Wiki
- **Crater POIs, Island-Wide Wildlife & Level-Scaled Natural Resources**: Fixed `"Explore: Find a Crater"` completion on Dormant Craters (`POI_CRATER` canonicalization and instant `explored_pois` sync), randomized wildlife spawns away from starter harbor clusters using multi-sector dry-land spread, exhaustively mapped `natural.json` (`resolve_natural_pairs` + official `recipes.json` links covering fishing shoals, craters, plants, minerals, and props), and scaled resource node levels to island tier.
- **Island Market Starter Supplies & UI Branding**: Renamed Market title to `"Island Market"` in `HudPolishMod.cs` and seeded curated pricey common-to-rare starter items (`ensure_system_market_listings`) so players can browse and buy supplies without skipping gathering/crafting progression.
- **Item & Wilderness Building Durability Decay + Auto-Destruction**: Enforced real elapsed durability decay in bags (`1.0/hr` gear, `6.0/hr` perishables, `0/hr` blueprints/quest items/`t_stone`/`r_piece`), `0.25x` preservation inside storage containers, and `4.0/hr` decay for structures built outside claimed domains (`decay_wilderness_artifacts`), auto-destroying items and collapsing wilderness buildings at `0` durability (plus active wear across combat, gathering, crafting, and construction).
- **Material Tag Inheritance (`tags.json`) & Dynamic Craft Scaling**: Loaded `tags.json` modifiers (`tags_meta`) and `inventory_items.tags_json`; crafting (`TC_ESTIMATE_CRAFT`, `TC_CRAFT`) propagates ingredient material tags to outputs, scales `max_durability`, computes dynamic `craft_rates`, and applies tag attack/defense/climate modifiers.
- **Status Effects, Biome Climate Fatigue, Survival Actions & Research Timers**: Added real timed Skill Research gates (`Start Researching`), 10s environmental climate loop (`wet` in water, `warm_up` drying near lit campfires, ambient biome fatigue mitigated by equipped outfit resistance tags), food buffs (`savory` +25%, `taste_good`, `robust`), `TC_TOGGLE_STATUS_EFFECT`, and `TC_DRINK_WATER` / `TC_WASH_BODY`.
- **Titles (`titles.json`), Body Resistance, Unstable Factor `1..=10`, Clans `Lv.1..=25` & Research**: Added `player_titles`, `TC_SELECT_TITLE` / `TC_GET_TITLES`, `TC_GET_RESISTANCE_EXP_CAPS`, `TC_GET_ENCYCLOPEDIA`, archipelago `Unstable Factor` (`1..=10`) & island lifespan rotation, shared Clan XP across `Lv.1..=25` (`10..=55` capacity), and 15 `/clan research <branch>` buffs persisted in `clan_research`.
- **Built-In Searchable Wild Lands Encyclopedia (`/wiki`)**: Added public `GET /wiki` ([`wiki_ui.html`](crates/durango-server/src/wiki_ui.html)) and `GET /wiki/data.json` exposing live server rules, islands, items, tags, recipes, natural drops, dinosaurs, skills, titles, status effects, and clan research branches.

### Operations, AI Bots & Telemetry (`/admin`)
- **Persistent AI Bot Survivors (`durango-bot` + `bots.rs`)**: Added `durango-bot` crate (`Gatherer`, `Hunter`, `Builder`, `Explorer`, `Crafter` archetypes with A* dry-land navigation) speaking live HTTP/TCP wire protocols and managed via `/admin` **AI Bots** view (`/admin/bots*`).
- **Grafana-Style World & Island Statistics (`/admin` Statistics + SQLite Counters)**: Added `server_counters` & `item_activity_stats` tables tracking lifetime items gathered/crafted, structures built, dinos killed/spawned, durability decay losses, T-Stone economy flows, top gathered/crafted leaderboards, and a live per-island matrix (online/total humans vs AI bots, alive/dead/aggressive dinosaurs, top species, structures, active domains, and depleted nodes), mirrored to `/metrics`.

---

## [Unreleased] — 2026-11-30

### World, POIs & Gameplay Parity
- **Unstable Island Communication Centers & Camp Clusters**: Added deterministic inland site selection (`synthesize_unstable_warpholes` in `terrain.rs`) for Unstable Islands whose terrain archives ship with `warpholes: {}`. `ensure_region_pois` spawns `neutral_warphole` (`9450`), `camp_radio_station` (`9100`), lit `camp_square_fire` (`9104`), `camp_warehouse` (`9103`, wired to Warehouse), and `camp_board` (`9102`), exposed via `TC_GET_EXPLORED_POIS`, `TC_GET_POI_COUNT`, and `TC_SEARCH_POIS` (`Warphole` radar), with `CargoWarphole` (`5`) → `POI_WARPHOLE` (`1`) reconciliation in `TC_EXPLORE_POI`.
- **Fatigue HUD Arrows & Map Screen Change Rate**: Removed the main-HUD `-2.0/s` pill and disabled internal scrolling chevrons; cloned the Health bar's `>>`/`<<` velocity arrows onto `_fatigueGauge` (`UpdateFatigueVisuals`), and updated the Map screen's `FatigueWidget` (`UpdateMapFatigueRate`) to display per-second fatigue change rate (`-2.0/s` / `+X.X/s`).
- **Resting Tick & Immediate Stop**: Prevented initial Health dips on rest start caused by mid-ramp `TC_SURVIVAL` overwrites in `run_wildlife_ai_loop`, and cleared resting state/velocity immediately on `TC_CANCEL` or non-rest `TC_MOVE`.
- **Depleted Resource Radial Cleanup**: Push an empty `TC_COLLECTIBLE` frame when the final unit of a natural node is gathered and trigger `GatheringSystem.TargetRunOut` / `DismissDepletedNaturalTarget` so stale radial menus close cleanly.
- **Auto Combat Chasing & Attacking**: Added `UpdateAutoCombat()` in `HudPolishMod.cs` (using `CombatSystem.FindAutoTarget()`) so characters chase and attack targets in auto-combat mode.
- **Building Action Audit & Consistent HUD Styling**: Audited `TC_TOUCH` building flags so non-workbenches (`Road Sign`, `Makeshift Tent`, etc.) do not expose `Craft`; styled the bottom-left `Menu` caption and bottom-center character state indicator (`Running` / `Walking` / `Resting` / `Riding` / `Gathering`) to match Menu-screen typography (`Character`/`Skill`/`Exit Game`).
- **Set Sail, Starter Spawn & Per-Server PlayGuide Progression**: Fixed Set Sail archipelago/region route rendering and starter Tamed Island spawns, and added per-server account PlayGuide high-water reconciliation during `TC_AUTH` → `TC_WELCOME` (strictly isolated per server SQLite DB with no cross-server sync).

### Infrastructure, Federation & Content Packs
- **Immutable Official Durango-CE CA (`http://43.134.94.253:8190`)**: Pinned `OFFICIAL_CA_HOST` / `OFFICIAL_CA_BASE_URL` / `OFFICIAL_CA_SERVERS_URL` in `durango-server`; non-CA instances automatically sync `/servers.json` from the CA and (when `DURANGO_DIRECTORY_SECRET` or `DURANGO_ATTESTATION_KEY` is configured) send heartbeats automatically, removing manual `--vm` flags from `scripts/play-local.sh`.
- **Server Data Pack Abstraction (`DURANGO_DATA_PACK_DIR`)**: Added `datapack.rs` (`schema_version = 1`, `datapack.json`, constant-time SHA-256 verification, path-traversal guards, `--validate-datapack <dir>`) and `datapack-template/`.

---

## [2026-11-23]

### Gameplay & World Fixes (Live Playtest Polish)
- **Visible 3D Player-Built Structures**: Loaded `building/blueprints.json` (`default_look` + slot `model_key`s) and `building/artifact_models.json` into `ArtifactSpec.default_parts`; hydrated `ArtifactDisplay.Parts` in `AppearArtifact` (`93`) and broadcast `TC_ARTIFACT_DISPLAY` (`2433`) + `TC_ARTIFACT_STATE` (`323`) on `TC_COMPLETE_ARTIFACT` so Moss Huts and all player-built structures render immediately in 3D.
- **Equippable Crafted Weapons, Tools & Gear**: Loaded `assets/performance.json` (with level-scaling formula evaluation) into `GameCatalog` and populated `Item.Performance` (`PerformanceMsg`) on every item, enabling equipping and using crafted weapons/tools like `Stone Blade`, armor, bags, and consumables.
- **Authentic Island-Tier Wildlife Ecology**: Parsed real `size_level`, `difficulty`, and `represent_combat_level` from `animal.json`, excluded seasonal/holiday/pet/event variants from wild spawns, and restricted Tamed Island (`pe10gr_*`) to gentle starter grassland fauna only.
- **Real Pioneer Grade Progression**: Fixed `PioneerGradeInfoMsg` so new characters start at Pioneer Grade `1` and scale naturally with level.
- **Authentic Resting State & Fatigue Recovery Visuals**: Added wire message `TC_FATIGUE_VELOCITIES` (`318`) for smooth Fatigue arrows (`-2.0/s`).
- **Native `ESC` → Menu Window → Highlighted Bottom `Exit` → Native Quit Modal** and zoomed-out PC camera defaults in `DurangoCE.ClientMod`.
- **Bounded Gzip-Rotated Activity Logs, Prometheus `/metrics` & Grafana Dashboard UI (`/admin`)**: Added 1s `metrics_history` ring buffer, `GET /admin/snapshot`, audit log rotation (`5 MiB` / `14` `.jsonl.gz`), `dur_*` canonical identifiers (`usr_<24-hex>`, kebab-case zone codes), and `scripts/deploy-grafana-vps.sh`.

### Community Hosting, Phase 2B, Phase 2A, Phase 1 & Foundation
- Federation `/servers.json`, `/directory`, 3-layer `bans`, SQLite Wallet + Island Market + Storage Containers + Warehouses + Mail, Wildlife AI combat/herds, Combat Action Bar, Personal Domains/Estates, 80-level XP curve, deterministic IL sanitizer (`scripts/sanitize_client.py`), and 33,107-entry English `.mo` localization.
