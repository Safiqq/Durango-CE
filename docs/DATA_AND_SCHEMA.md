# Data Pack & SQLite Persistence Schema Specification

Authoritative reference for [`crates/durango-server/src/datapack.rs`](../crates/durango-server/src/datapack.rs), [`catalog.rs`](../crates/durango-server/src/catalog.rs), [`terrain.rs`](../crates/durango-server/src/terrain.rs), and [`db.rs`](../crates/durango-server/src/db.rs).

---

## 1. Server Data Pack Specification (`datapack.rs`)

### 1.1 Discovery & Resolution Precedence
`durango-server` resolves game data in `crates/durango-server/src/main.rs`:
1. **`DURANGO_DATA_PACK_DIR`** (when set & non-empty): Loads `<dir>/datapack.json` via `DataPack::load`, runs `DataPack::validate()`, and fails fast if invalid or if any SHA-256 checksum fails.
2. **`DURANGO_ASSETS_DIR` / `DURANGO_TERRAINS_DIR`**: Explicitly set env vars override pack subdirectories for backward compatibility. If `DURANGO_DATA_PACK_DIR` is unset, `discover_dir` checks these env vars, then `.work/data/{assets,terrains}` and `_backup_2026-11-19/...`.
3. **Synthetic Fallback Mode**: When neither a Data Pack nor local data directories exist, `GameCatalog::load(None)` and `TerrainStore::new(None)` provide built-in starter specs (`stone_knife`, `tent` `6151`, `dock` `7001`, 4 starter animals, 15 battle actions, `LoadedTerrain::fallback("pe10gr_1")` 256×256 meadow).

CLI validation:
```bash
durango-server --validate-datapack <dir>
```

### 1.2 `datapack.json` Manifest Schema (`schema_version = 1`)
Starter template: [`config/datapack-template/datapack.json`](../config/datapack-template/datapack.json).

| Field | Type | Constraints | Description |
|---|---|---|---|
| `pack_id` | `string` | `1..=64` ASCII `[A-Za-z0-9._-]` | Unique pack identifier |
| `version` | `string` | `1..=64` chars | Semantic version string |
| `schema_version` | `u32` | Must equal `1` (`CURRENT_SCHEMA_VERSION`) | Manifest schema version |
| `assets_dir` | `string` | Safe relative path inside pack root | Catalog JSON root directory |
| `terrains_dir` | `string` | Safe relative path inside pack root | Terrain `.zip` archive directory |
| `locales_dir` | `string` | Optional safe relative path (defaults to `locales` if present) | GNU gettext `.mo` root (`<locales_dir>/en_US/LC_MESSAGES/messages.mo`) |
| `sha256` | `map<string, string>` | Relative file path → 64-char hex SHA-256 | Verified in constant time (`ct_eq_hex`) by `DataPack::validate()` |

All paths in `assets_dir`, `terrains_dir`, `locales_dir`, and `sha256` keys are canonicalized and verified to stay strictly inside `DataPack.root_dir` (blocking `..`, absolute paths, and symlink escapes).

### 1.3 Loaded Data Files
- **Catalog (`catalog.rs`, 24 JSON files under `assets_dir`)**:
  - `entity_types/natural.json`, `entity_types/artifact.json`, `entity_types/animal.json`
  - `item/prototype_data.json`, `item/generator_client_data.json`, `item/recipes.json`
  - `tags.json`, `titles.json`, `colortable.json`, `performance.json`
  - `building/artifact_models.json`, `building/blueprints.json`
  - `derived/workbench_tags.json`, `derived/animal_motions.json`
  - `player/player_battle_actions.json`, `tag_allow_actions.json`
  - `skill/skills.json`, `skill/rewards.json`, `skill/categories.json`
  - `statistics/player.json`, `quests/quests_for_client.json`, `advices.json`, `pioneer.json`, `memos.json`
- **Localization (`catalog.rs::load_english_mo`)**: Cleanroom GNU gettext `.mo` parser (`0x9504_12de` LE / `0xde12_0495` BE) checking explicit `locales_dir`, `DURANGO_DATA_PACK_DIR` manifest `locales_dir`, `assets_dir/../locales/...`, and `.work/data/locales/...`.
- **Terrains (`terrain.rs`)**: `<id>.zip` archives containing `info.yml` (JSON metadata), `whole.biomes`, `whole.ocean`, `whole.rivers`, `whole.garden` (6-byte records: `x:u16, y:u16, entity_type:u16`), `whole.landmarks` (16-byte records), `pois.yml`, and `herds.yml`. For Unstable/Savage islands (`!pe*`, `>= 128×128`) whose `pois.yml` has empty `warpholes: {}`, `LoadedTerrain::synthesize_unstable_warpholes` deterministically picks 2–3 flat dry inland Communication Center / Camp Warphole sites (`ensure_region_pois`) and spawns `crater` / `warphole` nodes scaled by island level.

---

## 2. SQLite Persistence Schema (`db.rs`)

Opened via `Database::open(path)` (default `.work/durango.db`) with `PRAGMA journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`, `temp_store = MEMORY`, `cache_size = -16000`, `foreign_keys = ON`. Existing `.work/durango.db` saves are preserved across local rebuilds.

### 2.1 Canonical Identifier Rules
- **Account Keys (`owner_key`)**: `usr_<24-hex>` derived from client secret via `canonical_account_id_from_secret` (`state.rs`).
- **Region / Zone IDs (`region_id`)**: Semantic kebab-case zone codes (e.g., `tamed-grassland-lv10-01`, `unstable-volcanic-lv60-01`), mapped 1-to-1 to terrain archive IDs via `KNOWN_REGION_TEMPLATES` (`state.rs`). Startup `purge_legacy_identifiers` deletes non-canonical rows.

### 2.2 Tables (`Database::open` — 37 Tables)

| Table | Primary Key | Purpose & Key Columns |
|---|---|---|
| `characters` | `entity_id` | Player/bot character (`owner_key`, `name`, `job`, `level`, `region_id`, `terrain_id`, `pos_x`, `pos_y`, `gender`, `model_info`, `exp`, `untrained_count`, `last_ip`, `life`, `stamina`, `energy`, `fatigue`, `t_stone`, `r_piece`, `is_bot`, `pioneer_points`, `equipped_title`, `resistance_exp`, `resistance_level`) |
| `sessions` | `token` | Active HTTP/TCP sessions (`owner_key`, `entity_id`, `password_ok`, `created_at`) |
| `inventory_items` | `item_id` | Bag items (`entity_id`, `prototype_id`, `name`, `icon`, `level`, `size`, `durability`, `max_durability`, `last_decay_at`, `tags_json`, `locked`, `collectible_id`, `generator_id`, `slot_order`) |
| `equipped_items` | `(entity_id, slot_name)` | Equipped item references (`item_id`) |
| `removed_naturals` | `(region_id, tile_x, tile_y)` | Depleted natural resource nodes |
| `artifacts` | `entity_id` | World structures (`region_id`, `entity_type`, `blueprint_id`, `tile_x`, `tile_y`, `size_x`, `size_y`, `height`, `rotation`, `building_state`, `founder_entity_id`, `durability`, `max_durability`, `last_decay_at`, `gate_opened`, `is_lit`, `materials_json`) |
| `market_products` | `product_id` | Active Island Market listings (`seller_entity_id`, `region_id`, `item_json`, `prototype_id`, `item_name`, `item_level`, `price`, `listed_at`, `expires_at`) |
| `market_sales` | `product_id` | Completed sales awaiting/after `payment_collected` (`seller_entity_id`, `buyer_entity_id`, `price`, `sold_at`) |
| `market_favorites` | `(entity_id, product_id)` | Player market watchlist |
| `clans` | `clan_id` | Clans (`name` UNIQUE, `leader_entity_id`, `level`, `exp`, `created_at`) |
| `clan_research` | `(clan_id, research_id)` | Active timed clan research buffs (`status_effect_id`, `started_at`, `expires_at`) |
| `clan_members` | `entity_id` | Clan membership (`clan_id`, `role_id`, `joined_at`) |
| `player_skills` | `(entity_id, skill_id, sub_id)` | Learned skills (`category`, `level`) |
| `player_skill_categories` | `(entity_id, category)` | Skill category level, XP, and timed research timers (`research_started_at`, `research_ends_at`, `research_saved_time`) |
| `player_storage` | `(entity_id, key)` | Client key-value binary blobs (`Welcome.storage`) |
| `player_points` | `entity_id` | `home_artifact_id`, `returning_{x,y,region_id}`, `personal_region_id`, `personal_region_template_id`, `admission_csv` |
| `estates` | `estate_id` | Domain claims (`owner_type`, `owner_id`, `region_id`, `anchor_x`, `anchor_y`, `activated_at`, `expires_at`, `access_for_others`) |
| `estate_cells` | `(region_id, cell_x, cell_y)` | 16×16-tile domain grid cells mapped to `estate_id` |
| `explored_pois` | `(entity_id, region_id, tile_x, tile_y)` | Discovered map POIs (`poi_type`, `icon`, `title`, `entity_type`) |
| `container_items` | `item_id` | Storage chests & warehouse items (`container_id`, `section_name`, `item_json`, `last_decay_at`, `slot_order`) |
| `warehouse_sections` | `(container_id, section_name)` | Custom warehouse tabs (`sort_order`) |
| `player_titles` | `(entity_id, title_id)` | Unlocked character titles (`unlocked_at`) |
| `player_encyclopedia` | `(entity_id, category, entry_id)` | Discovered encyclopedia entries (`count`, `unlocked_at`) |
| `mails` | `mail_id` | In-game mail (`recipient_entity_id`, `sender_entity_id`, `is_user_mail`, `mail_type`, `text`, `t_stone`, `items_json`, `accepted`, `is_read`, `sent_at`, `expires_at`) |
| `bans` | `id` (AUTOINCREMENT) | 3-layer moderation (`ban_type`, `target_value`, `reason`, `banned_by`, `created_at`, `expires_at`) |
| `server_settings` | `key` | Runtime server overrides (`key`, `value`, `updated_at`) |
| `audit_logs` | `id` (AUTOINCREMENT) | Hot audit log (`AUDIT_HOT_MAX_ROWS = 5_000`) mirrored to `logs/audit.jsonl` with gzip rotation |
| `metrics_samples` | `ts` | 1s/downsampled time-series telemetry (`online`, `sessions`, `resting`, `bans`, `events_1m`) |
| `player_quests` | `(entity_id, quest_id)` | Story & side quest progression (`category`, `state`, `progress`, `goal_count`, `rewarded`, `updated_at`) |
| `player_factions` | `(entity_id, faction_type)` | Comm Center company faction points & weekly rank progress |
| `player_missions` | `(entity_id, mission_id)` | Comm Center repeatable missions |
| `player_advisors` | `(entity_id, slot_id)` | Advisor target assignments & rewards |
| `player_memos` | `(entity_id, memo_type, memo_num)` | Collected story memos (`collected_at`) |
| `region_pinboard` | `id` (AUTOINCREMENT) | Regional communication pinboard messages |
| `bot_profiles` | `bot_id` | Persistent AI survivor profiles (`owner_key`, `entity_id`, `display_name`, `archetype`, `active`, `region_hint`) |
| `server_counters` | `stat_key` | Persistent Human/Bot gameplay & economy counters (`items_gathered_*`, `t_stone_market_volume`, `dinos_spawned_total`, `*_decayed_destroyed`) |
| `item_activity_stats` | `prototype_id` | Persistent top-gathered & top-crafted item counts (`display_name`, `gathered_count`, `crafted_count`) |
