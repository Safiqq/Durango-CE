# Durango-CE Wire & HTTP Protocol Specification

Authoritative reference grounded in [`crates/durango-wire/src/lib.rs`](../crates/durango-wire/src/lib.rs), [`crates/durango-server/src/http.rs`](../crates/durango-server/src/http.rs), [`crates/durango-server/src/tcp.rs`](../crates/durango-server/src/tcp.rs), and [`crates/durango-gateway/src/lib.rs`](../crates/durango-gateway/src/lib.rs).

---

## 1. TCP Game Wire Protocol (`:8191`)

### 1.1 Framing Format
Every TCP packet consists of a **24-byte Little-Endian header** (`HEADER_SIZE = 24`) followed by a **raw Snappy block-compressed MessagePack array payload** (`MAX_PAYLOAD_SIZE = 524_288 - 24 = 524_264` bytes compressed; `MAX_UNCOMPRESSED_SIZE = 2 * 1024 * 1024` bytes decompressed):

| Offset | Size | Type | Field | Notes |
|---|---|---|---|---|
| `0` | 8 | `u64` LE | `time_ms` | Milliseconds since epoch/session (`time_secs * 1000.0`) |
| `8` | 4 | `u32` LE | `seq` | Monotonic frame sequence number |
| `12` | 4 | `u32` LE | `reply_of` | Request `seq` being answered, or `0` for push/unsolicited |
| `16` | 4 | `u32` LE | `type_code` | Message TypeCode (`TC_*`) |
| `20` | 4 | `u32` LE | `payload_size` | Byte length of raw Snappy-compressed payload |
| `24` | `payload_size` | `[u8]` | `compressed` | `snap::raw` block-compressed MessagePack array |

- **MessagePack Encoding**: Structs serialize as positional MessagePack arrays (`write_array_len` + fields in exact order), matching `Pack(packer, val, hint=false)`. Binary fields accept both MsgPack `bin` (`0xc4..=0xc6`) and Classic raw string tags (`0xa0..=0xbf`, `0xd9..=0xdb`).
- **Codec Entrypoints**: `encode_frame(time_secs, seq, reply_of, type_code, msgpack)` and `try_decode_frame(buf)` in `durango-wire`.

### 1.2 Handshake & Session Lifecycle
1. Client connects to TCP (`:8191`) and sends `TC_GET_CLOCK (4000)` → Server replies `TC_CLOCK (4001)`.
2. Client sends `TC_AUTH (1)` (`Auth { entity_id, session_token, client_version, device_model }`).
   - Validates `session_token`, ban state, and optional `join_password`. Failure sends `TC_ABORT (1024)` and closes socket.
   - Success sends `TC_WELCOME (22)` (`Welcome { user_id, name, region: RegionMsg, storage, bool_options, int_options, personal_region_id, engagement_reward_sent }`).
3. Client sends `TC_READY (20)`:
   - Runs offline bag/container/wilderness durability decay catch-up, syncs clan research buffs, replies `TC_OK (1231)` (`reply_of = req.seq`), and streams initial state:
     `TC_SURVIVAL (182)`, `TC_STATISTICS (2040)`, `TC_SKILLS (123)`, `TC_RECIPES (120)`, `TC_ARTIFACT_BLUEPRINTS (316)`, `TC_POINTS (2033)`, `TC_PIONEER_GRADE_INFO (812234573)`, `TC_ESTATE_LICENSES (3821)`, `TC_MAILS (2073)`, `TC_INVENTORY (110)`, `TC_EQUIPMENTS (111)`, `TC_DEFOGGED_CHUNKS (203)`, `TC_QUEST_CATEGORIES (237902)`, `TC_CHEAT_FLAGS (2089)`, `TC_APPEAR_PLAYER (90)`, `TC_APPEAR_ARTIFACT (93)`, `TC_STATUS_EFFECTS (317)`, and regional wildlife via `TC_APPEAR_ANIMAL (91)`.
4. **Chunks & Keepalive**: `TC_SET_CHUNK (199)` → `TC_CHUNK (200)` + `TC_ESTATE_GRIDS (2429)` + artifacts; `TC_KEEPALIVE (254)` heartbeat.

**Runtime Protocol Guarantees:**
- **Timed Skill Research & Body Resistance**: `TC_RESEARCH_SKILL_CATEGORY (2446)` enforces real server-side research wait durations before raising category caps; XP progression unlocks titles (`titles.json`) and resistance stats (`TC_GET_RESISTANCE_EXP_CAPS`).
- **Durability Decay & Tag Inheritance**: Periodic decay ticks (`30s` wilderness buildings, `60s` bags) push `TC_INVENTORY_UPDATED` / `TC_DISAPPEAR_ENTITY` when items or outside-domain buildings reach `0`; `TC_ESTIMATE_CRAFT` / `TC_CRAFT` inherit ingredient material tags and apply `tags.json` modifiers.
- **Travel, POIs & Unstable Factors**: Archipelago nodes carry `Unstable Factor` (`1..=10`) and lifespan cycles; `TC_EXPLORE_POI` reconciles craters (`POI_CRATER`) and warpholes (`POI_WARPHOLE`), while depleted nodes push an empty `TC_COLLECTIBLE`.

### 1.3 Core TypeCodes by Domain (`crates/durango-wire/src/lib.rs`)

| Domain | Client → Server (`TC_*`) | Server → Client (`TC_*`) |
|---|---|---|
| **Control / Errors** | `TC_READY (20)`, `TC_CANCEL (2036)`, `TC_KEEPALIVE (254)`, `TC_GET_CLOCK (4000)` | `TC_OK (1231)`, `TC_FAILED (1232)`, `TC_ERROR (1022)`, `TC_ABORT (1024)`, `TC_CANCELED (2038)`, `TC_TIMER (1134)`, `TC_CLOCK (4001)`, `TC_REPLY_SEQUENCE_MARK (0)` |
| **Movement / World** | `TC_MOVE (4)`, `TC_DASHED (2491)`, `TC_RUN_UP (7300013)`, `TC_RUN_DOWN (7300014)`, `TC_SET_CHUNK (199)`, `TC_GET_DEFOGGED_CHUNKS (204)`, `TC_GET_REGION_MAP_INFO (205)`, `TC_GET_REGION (2120)`, `TC_GET_ARCHIPELAGO (2121)` | `TC_APPEAR_PLAYER (90)`, `TC_DISAPPEAR_ENTITY (101)`, `TC_DISAPPEAR_ENTITY_ON_TILE (112)`, `TC_CHUNK (200)`, `TC_DEFOGGED_CHUNKS (203)`, `TC_REGION_MAP_INFO (206)`, `TC_SET_BASE_MOVE_SPEED (8749871)`, `TC_REGION (2041)`, `TC_PERSONAL_REGION (2042)`, `TC_ARCHIPELAGO (2053)` |
| **Travel / POIs** | `TC_WARP (2108)`, `TC_WARP_TO_PORT (9081241)`, `TC_TRAVEL_BY_REGION (2029)`, `TC_TRAVEL_BY_REGION_IN_ARCHIPELAGO (2054)`, `TC_TRAVEL_TO_STABLE_REGION (20321235)`, `TC_TRAVEL_TO_RANDOM_PERSONAL_REGION (20314)`, `TC_WARP_TO_PERSONAL_REGION (3023)`, `TC_RETURN_TO_HOME (2100)`, `TC_RETURN_TO_ESTATE (10190234)`, `TC_RETURN_TO_CAMP (3462987)`, `TC_SAILING_BACK (3130)`, `TC_SET_AS_HOME (2102)`, `TC_SET_RETURNING_POINT (2105)`, `TC_REMOVE_DEATH_POINT (2034)`, `TC_GET_ROUTES (2030)`, `TC_GET_WARP_COSTS (2106)`, `TC_GET_SAILING_BACK_COST (3110)`, `TC_GET_POI_COUNT (900)`, `TC_GET_EXPLORED_POIS (902)`, `TC_SEARCH_POIS (904)`, `TC_EXPLORE_POI (908)`, `TC_REQUEST_NEAREST_POI (911)`, `TC_OPEN_MAP (915)` | `TC_TELEPORTED (2037)`, `TC_EMIGRATED (2099)`, `TC_ROUTES (2032)`, `TC_WARP_COSTS (2107)`, `TC_SAILING_BACK_COST (3120)`, `TC_POINTS (2033)`, `TC_POI_COUNT (901)`, `TC_EXPLORED_POIS (903)`, `TC_SEARCHED_POIS (905)`, `TC_NEAREST_POI (912)`, `TC_LAST_SEARCHED_TIME (907)`, `TC_IS_WARPHOLE_AVAILABLE (3021)`, `TC_ACTIVE_PERSONAL_REGION_WARPHOLE (3022)` |
| **Gathering & Crafting** | `TC_TOUCH (2021)`, `TC_COLLECT (2026)`, `TC_GET_COLLECTIBLE (2017)`, `TC_DEPART (2448)`, `TC_GET_RECIPES (2011)`, `TC_ESTIMATE_CRAFT (7)`, `TC_CRAFT (6)`, `TC_CANCEL_CRAFTING (2023)`, `TC_GET_WORKBENCH (2025)`, `TC_SET_RECIPE_LIKE (3800)` | `TC_TOUCHED (2020)`, `TC_COLLECTED (104)`, `TC_COLLECTIBLE (2019)`, `TC_COLLECTIBLE_CHANGED (2417)`, `TC_RECIPES (120)`, `TC_CRAFT_ESTIMATION_INFO (406132)`, `TC_CRAFTED (122)`, `TC_WORKBENCH (3000)` |
| **Building & Estates** | `TC_GET_ARTIFACT_BLUEPRINTS (2012)`, `TC_ESTIMATE_BUILD (2414)`, `TC_OCCUPY_ARTIFACT_SITE (2057)`, `TC_GET_ARTIFACT (2018)`, `TC_PUT_MATERIALS_INTO_ARTIFACT (2092)`, `TC_BUILD_ARTIFACT (2090)`, `TC_COMPLETE_ARTIFACT (2094)`, `TC_DESTRUCT_ARTIFACT (2051)`, `TC_REPAIR_ARTIFACT (2055)`, `TC_REPAIR_IMMEDIATELY (2056)` / `TC_REPAIR_IMMEDIATE`, `TC_FIRE_BURNABLE (2096)`, `TC_EXTINGUISH_BURNABLE (2097)`, `TC_OPEN_GATE (3804)`, `TC_CLOSE_GATE (3805)`, `TC_SET_ARTIFACT_ACCESS (987123450)`, `TC_GET_PERSONAL_REGION_INFO (20420)`, `TC_SET_PERSONAL_REGION_ADMISSION (20423)`, `TC_KICK_VISITOR (20424)`, `TC_GET_ESTATE_LICENSES (3820)`, `TC_DECLARE_ESTATE (2422)`, `TC_EXPAND_ESTATE (2421)`, `TC_SHRINK_ESTATE (2426)`, `TC_EXTEND_ESTATE_ACTIVATION (3822)`, `TC_REMOVE_ESTATE (9518234)`, `TC_VISIT_ESTATE (2104)`, `TC_SET_ESTATE_LICENSE (2420)` | `TC_ARTIFACT_BLUEPRINTS (316)`, `TC_BUILD_ESTIMATION (2415)`, `TC_OCCUPIED (301)`, `TC_ARTIFACT_MATERIALS (2091)`, `TC_ARTIFACT_BUILT (2093)`, `TC_ARTIFACT_COMPLETED (2095)`, `TC_APPEAR_ARTIFACT (93)`, `TC_ARTIFACT_STATE (323)`, `TC_ARTIFACT_DISPLAY (2433)`, `TC_DESTRUCTING (2007)`, `TC_PERSONAL_REGION_INFO (20422)`, `TC_ESTATE_GRIDS (2429)`, `TC_ESTATE_LICENSE (2430)`, `TC_ESTATE_LICENSES (3821)` |
| **Survival, Skills & Progression** | `TC_REST_ON (2416)`, `TC_DRINK_WATER (3492)`, `TC_WASH_BODY (3494)`, `TC_WASH (13497)`, `TC_USE_ITEM (17)`, `TC_GET_STATUS_EFFECTS (2016)`, `TC_TOGGLE_STATUS_EFFECT (2081)`, `TC_GET_STATISTICS (2039)`, `TC_GET_SKILLS (2047)`, `TC_LEARN_SKILL (2048)`, `TC_UNTRAIN_SKILL (2049)`, `TC_RESEARCH_SKILL_CATEGORY (2446)`, `TC_GET_RESISTANCE_EXP_CAPS (349378781)`, `TC_GET_PIONEER_GRADE_INFO (812234574)`, `TC_GET_TITLES (2044)`, `TC_SELECT_TITLE (2046)`, `TC_GET_ENCYCLOPEDIA (37125)` | `TC_SURVIVAL (182)`, `TC_FATIGUE_VELOCITIES (318)`, `TC_STATUS_EFFECTS (317)`, `TC_STATISTICS (2040)`, `TC_EXP_GAINED (3707)`, `TC_REWARDED (2065)`, `TC_LEVEL_UP_EFFECT (2062)`, `TC_SKILLS (123)`, `TC_RESISTANCE_EXP_CAPS (349378783)`, `TC_PIONEER_GRADE_INFO (812234573)`, `TC_TITLES (2045)`, `TC_FARMING_ENCYCLOPEDIA (37126)` |
| **Wildlife & Combat** | `TC_GET_ACTIONS (314)`, `TC_SELECT_BATTLE_TARGET (3441)`, `TC_ENTER_BATTLE (3495)`, `TC_EXIT_BATTLE (3496)`, `TC_USE_BATTLE_ACTION (3440)`, `TC_REVIVE (2101)`, `TC_REVIVE_IMMEDIATELY (210201)`, `TC_GET_REVIVE_IMMEDIATELY_INFO (210101)` | `TC_APPEAR_ANIMAL (91)`, `TC_COMBAT_INTERACTION (23)`, `TC_ACTIONS (315)`, `TC_BATTLE_BEGUN (3278)`, `TC_BATTLE_ENDED (3587)`, `TC_DAMAGED (12)`, `TC_ENTITY_DIED (119)`, `TC_ENTITY_REVIVED (119119)`, `TC_REVIVED (131)`, `TC_REVIVE_IMMEDIATELY_INFO (210102)` |
| **Inventory & Gear** | `TC_GET_INVENTORY (2010)`, `TC_INVENTORY_ORDER (15)`, `TC_DUMP_ITEMS (16)`, `TC_LOCK_OR_UNLOCK_ITEMS (3497)`, `TC_EQUIP (10)`, `TC_CHANGE_EQUIP_SLOT_TYPE (81534)`, `TC_REPAIR_ITEM (3717)`, `TC_PUT_IN_ITEM (2434)`, `TC_TAKE_OUT_ITEM (2435)`, `TC_GET_WAREHOUSE (3683)`, `TC_GET_SECTION_ITEMS (3692)`, `TC_ADD_ITEMS_TO_WAREHOUSE (3690)`, `TC_POP_ITEMS_FROM_WAREHOUSE (3691)`, `TC_MOVE_ITEMS_IN_WAREHOUSE (3685)`, `TC_MAKE_SECTION (3686)`, `TC_REMOVE_SECTION (3687)`, `TC_RENAME_WAREHOUSE_SECTION (3696)`, `TC_SET_SECTION_ORDER (3688)`, `TC_SET_SECTION_ITEM_ORDER (3689)` | `TC_INVENTORY (110)`, `TC_INVENTORY_INFOS (109)`, `TC_INVENTORY_ITEMS (107)`, `TC_INVENTORY_UPDATED (113)`, `TC_EQUIPMENTS (111)`, `TC_PLAYER_DISPLAY (2431)`, `TC_WAREHOUSE (3684)` |
| **Market, Mail, Social** | `TC_SEARCH_PRODUCTS (5016)`, `TC_REGISTER_PRODUCT (2069)`, `TC_REGISTER_MULTIPLE_PRODUCTS (82309)`, `TC_BUY_PRODUCT (2071)`, `TC_GET_REGISTERED_PRODUCTS (5011)`, `TC_GET_SOLD_PRODUCTS (5012)`, `TC_GET_PURCHASED_PRODUCTS (5013)`, `TC_GET_EXPIRED_PRODUCTS (5015)`, `TC_GET_FAVORITE_PRODUCTS (179238)`, `TC_ADD_TO_FAVORITE_PRODUCTS (123482)`, `TC_REMOVE_FROM_FAVORITE_PRODUCTS (423809)`, `TC_MARKET_COLLECT_PAYMENT (5101)`, `TC_MARKET_COLLECT_ALL_PAYMENTS (5102)`, `TC_GET_MAILS (2072)`, `TC_SEND_MAIL (2077)`, `TC_ACCEPT_MAILS (2075)`, `TC_ACCEPT_USER_MAILS (9786523)`, `TC_DELETE_MAILS (2076)`, `TC_DELETE_USER_MAILS (9786524)`, `TC_MARK_MAILS_AS_READ (98712435)`, `TC_MARK_USER_MAILS_AS_READ (98712436)`, `TC_MAKE_CLAN (3651)`, `TC_LEAVE_CLAN (3652)`, `TC_SAY_IN_EXCLUSIVE_CHANNEL (2408)`, `TC_GET_FACTIONS (3600)`, `TC_ACTIVATE_FACTION (3610)`, `TC_GET_ADVISOR_TARGETS (3708)`, `TC_SELECT_TARGET_TITLE (3900)`, `TC_CANCEL_TARGET_TITLE (3901)`, `TC_GET_TARGET_TITLE (3906)`, `TC_RECEIVE_ADVISOR_REWARD (3908)` | `TC_WALLET_UPDATED (5198234)`, `TC_PRODUCTS (5100)`, `TC_MAILS (2073)`, `TC_MEMBER (105)`, `TC_SAY_IN_EXCLUSIVE_CHANNEL (2408)`, `TC_FACTIONS (3601)`, `TC_ADVISOR_TARGETS (3709)`, `TC_TARGET_TITLE (3907)`, `TC_TITLES (2045)` |

---

## 2. HTTP Gateway API (`:8190`)

All game routes are mounted at `/` and mirrored under `/p/:join_pw/*` (which injects `JoinPasswordExt` for stock clients).

### 2.1 Discovery, Health, Wiki & Assets
- `GET /status` → `{ ok, online, max_players, name, region, password_required, version, server_mode }`
- `GET /health` → `{ ok, engine: "durango-server-rs", version, name, players_online, sessions, password_required, tcp_port }`
- `GET /servers.json` → `{ servers: [{ name, gateway, region, online, max_players, password_required, version, verified? }] }`
- `GET /wiki` → Interactive HTML Wild Lands Encyclopedia ([`wiki_ui.html`](../crates/durango-server/src/wiki_ui.html))
- `GET /wiki/data.json` → Live catalog JSON (`server_rules`, `islands`, `items`, `tags`, `recipes`, `naturals`, `animals`, `titles`, `skills`, `status_effects`, `clan_researches`)
- `GET /knock?platform=...&version=...`, `GET /notice`, `GET /events/calendar`, `GET /cs/answer`, `GET/POST /season/pass`, `GET/POST /season/claim`, `GET /live/:platform/Info.5.2.1.json`
- `GET /assets/*path`, `GET /terrains/*path`

### 2.2 Accounts, Sessions, Characters & Entry
- `POST /accounts` (`usr_<24-hex>`), `POST /sessions` (`SESSION_TTL_SECS = 86_400.0`), `GET /players`, `POST /players` (`DEFAULT_PLAYER_SLOTS = 5`), `GET/DELETE /players/:entity_id`, `POST /players/:entity_id/cancel_player_deletion`, `GET /admission`, `GET /entry`.

### 2.3 Directory, Attestation, Metrics & Admin Operations
- `GET /directory`, `GET /api/directory/servers`, `GET /api/attestation?nonce=...`, `GET /api/directory/challenge`, `POST/DELETE /api/directory/heartbeat`
- `GET /metrics` (Prometheus exposition format; requires `Authorization: Bearer` or `X-Admin-Token`)
- `GET /admin`, `GET /admin/snapshot` (includes real-time `metrics` + full `statistics` breakdown), `GET /admin/players`, `GET /admin/logs`, `GET /admin/logs/export`, `GET/POST /admin/bans`, `DELETE /admin/bans/:id`, `POST /admin/kick`, `GET/POST /admin/config`, `DELETE /admin/directory/:server_id`, `GET /admin/bots`, `POST /admin/bots/spawn`, `POST /admin/bots/:id/respawn`, `POST /admin/bots/:id/despawn`.
