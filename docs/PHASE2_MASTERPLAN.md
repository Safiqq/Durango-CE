# Phase 2 Masterplan: Original-IP Cleanroom Unity 6 Transition, Fair Monetization & Indonesia Individual Launch Guide

> **Goal**: Transition from Phase 1 (*Durango-CE* non-commercial preservation) to an original-IP commercial product powered by the existing cleanroom Rust engine (`durango-wire`, `durango-gateway`, `durango-server`, `durango-bot`) + an original **Unity 6** client — **without losing a single gameplay feature** — launched legally by a **solo individual (*Perorangan*, no PT/CV required)** residing in **Indonesia**.

---

## 1. Feasibility Verdict: Unity 6 Without Losing a Single Functionality

| Layer | Can Keep 100% of Features? | What Changes vs What Stays Identical |
|---|---|---|
| **Server Engine (`crates/*`)** | **Yes — 100% preserved** | All authoritative gameplay (gathering, crafting + material tag modifiers, building + domains + decay, combat + wildlife AI, quests, skills + research timers, statuses + climate, market, mail, clans + research, `/wiki`, `/admin`) stays untouched in Rust. |
| **Wire Protocol (`durango-wire`)** | **Yes — 100% preserved** | Unity 6 connects using the exact same HTTP gateway (`:8190`) + 24-byte LE + raw Snappy MessagePack TCP protocol (`:8191`, ~199 `*Msg` structs). Both legacy `.work/client/` and the new Unity 6 client can connect to the same local server side-by-side during migration. |
| **Data & Content (`DataPack`)** | **Yes — schema-identical** | Keep the exact `DURANGO_DATA_PACK_DIR` JSON schema (24 catalog JSONs + terrain `.zip` format). Replace copyrighted Nexon names, lore, UI icons, audio, and 3D assets with original/licensed assets so `GameCatalog` and `TerrainStore` work without rewriting server logic. |
| **Game Client (Unity 6)** | **Yes — rebuilt cleanly in slices** | You cannot copy Nexon's `.dll` IL, Unity AssetBundles, textures, sounds, or 3D models. Every client screen and 3D controller must be cleanroom C# + original/Asset-Store prefabs, built in vertical slices so zero server functionality is lost. |

### Minimal-Change Strategy ("Don't Rebuild the Backend")
1. **Rebrand Everything Player-Facing**: New original game title, new currency name (instead of *T-Stone*), original NPC/quest text, original UI theme, and zero Nexon names/trademarks.
2. **Preserve Internal IDs & Schemas**: Keep proven internal wire IDs/tags/formulas where non-trademarked, OR map new original `DataPack` IDs into the exact same JSON schema (`datapack.json`, `prototype_data.json`, `recipes.json`, `animal.json`, `blueprints.json`, `tags.json`, `titles.json`).
3. **Standardize Unity 6 Prefab Mapping**: Drive 3D visuals from `icon`, `blueprint_id`, `default_parts`, `animal.raw_id`, and `motion_name` strings in Unity `Addressables` / Asset registries using standard Unity Humanoid/Generic animation state names (`stand`, `walk`, `attack`, `dead`).

---

## 2. Cleanroom Engineering Roadmap (Zero Lost Features)

### Stage 0 — IP Quarantine & Repo Hardening (Zero Breaking Changes)
- Keep Phase 1 non-commercial testing intact via `./scripts/play-local.sh` while isolating Phase 2 work under a new client folder (`unity6-client/`) and opt-in Rust Cargo features (`default = []`).
- Set up an empty original `DataPack` pack (`DURANGO_DATA_PACK_DIR`) verified via `durango-server --validate-datapack` alongside an original Unity 6 URP project (C# Snappy + MessagePack framing matching `crates/durango-wire/src/lib.rs`).

### Stage 1 — Unity 6 Vertical Slice Parity (No Feature Dropped)
Build and verify one slice at a time against live `durango-server` until all existing TCP/HTTP capabilities work in Unity 6:
1. **Slice 1A — Auth, Server Directory, Character Creation & World Entry**: `/servers.json`, `/accounts`, `/sessions`, `/players`, `/admission`, `/entry`, TCP `TC_GET_CLOCK` → `TC_AUTH` → `TC_WELCOME` → `TC_READY`.
2. **Slice 1B — Terrain, Chunks, Movement & Exploration**: `/terrains/*`, `TC_SET_CHUNK` / `TC_CHUNK`, dry-land/water rendering, POIs (`TC_EXPLORE_POI`, warpholes, craters), and Archipelago Travel (`TC_GET_ROUTES`, `Unstable Factor` `1..=10`).
3. **Slice 1C — Survival, Gathering & Bag/Equipment**: Natural resource nodes (`TC_TOUCH`, `TC_COLLECT`), Bag/Equip (`TC_INVENTORY`, `TC_EQUIP`), durability bars + decay notifications, food/water/campfire status effects (`TC_STATUS_EFFECTS`, `TC_TOGGLE_STATUS_EFFECT`, fatigue velocities).
4. **Slice 1D — Crafting, Building & Domains**: Recipe UI (`TC_ESTIMATE_CRAFT`, `TC_CRAFT` with material tag inheritance), Construction (`TC_OCCUPY_ARTIFACT_SITE`, `TC_BUILD_ARTIFACT`, `TC_COMPLETE_ARTIFACT`), Domain claims (`TC_DECLARE_ESTATE`, domain decay protection), Containers & Warehouses.
5. **Slice 1E — Combat, Wildlife AI & Pets**: `TC_APPEAR_ANIMAL`, `TC_MOVE` interpolation, Aggro telegraphs, Action Bar (`TC_ACTIONS`, `TC_USE_BATTLE_ACTION`), death/revive, animal harvesting.
6. **Slice 1F — Progression & Social**: Timed Skill Research (`TC_RESEARCH_SKILL_CATEGORY`), Body Resistance (`TC_GET_RESISTANCE_EXP_CAPS`), Titles (`TC_SELECT_TITLE`), Encyclopedia (`TC_GET_ENCYCLOPEDIA`), Quests, Market, Mail, and Clans (`Lv.1..=25` + `/clan research`).

### Stage 2 — Opt-In Commercial Infrastructure (`ADR-004`–`ADR-006`)
Enable via Cargo features only after original client + `DataPack` replace legacy assets:
- **`commercial-auth`**: OIDC / Steam / Google / Apple identity linking (`accounts`, `account_identities` mapped to immutable `usr_<24-hex>`).
- **`postgres-repo`**: Trait-backed repository layer in `db.rs` supporting Postgres multi-region shards while keeping SQLite WAL as the single-node default.
- **`commercial-billing`**: Append-only `billing_ledger` (idempotent `(provider, provider_txn_id)` uniqueness) + `entitlements` table verified purely server-side (Steam `ISteamMicroTxn` `BeginTxn`/`FinalizeTxn`, Google Play Billing, Apple StoreKit, or Web MoR webhooks).
- **Privacy & DSAR (`ADR-006`)**: Strip `account`/`name`/`ip` labels from `/metrics`, publish Privacy Policy / ToS, and implement `POST /api/account/export` + `POST /api/account/erase`.

---

## 3. Fair Monetization Model (Option A — Zero Pay-to-Win)

All core survival loops (gathering speed, weapon damage, crafting tags, combat power, inventory weight, research timers, and Warp Stones) stay **100% earned in-game**. Paid SKUs grant strictly non-combat / non-progression entitlements:

| SKU Category | Server Implementation Hook | Anti-P2W Guardrail |
|---|---|---|
| **Cosmetic Outfits** | Override `PlayerAppearance` / `Decorative Gear` appearance slots | Zero combat, armor, durability, or climate resistance stats |
| **Camp & Structure Themes** | Visual style override in `ArtifactDisplay` / blueprints | Identical footprint, HP, durability, and storage capacity |
| **Mount / Pet Skins** | Visual prefab override on spawned companions | Identical speed, carry capacity, and combat stats |
| **Extra Character Slots** | Entitlement bonus added to `DEFAULT_PLAYER_SLOTS = 5` | Convenience only; per-character progression remains independent |
| **Supporter Season Track** | Extends existing `GET /season/pass` + `POST /season/claim` | Paid track drops cosmetics, titles, and camp themes only |

---

## 4. Launch & Compliance Checklist for an Individual in Indonesia (No PT/CV Required)

> *Informational compliance summary — confirm final tax filings and legal agreements with a qualified Indonesian tax/legal advisor before launching paid transactions.*

### A. Best Launch Path Without Forming a Company
1. **Primary Platform — Steam Direct (`Individual / Sole Proprietor`) & Pre-Launch Beta Testing**:
   - **Pre-Launch Testing Before Paid Release**:
     - **Steam Playtest** *(Recommended for public/open betas)*: Creates a free child AppID on your Coming Soon store page (`Request Access` button + up to 50,000 keys), lets strangers stress-test your server & vertical slices **without allowing premature reviews** and without affecting wishlists.
     - **Steam Beta Branches**: Password-protected branches under your main AppID (`Builds` → `Betas`) with Release State Override keys for private QA / Friends & Family builds.
     - **Sandbox IAP Testing**: Test Steam Wallet transactions safely using `ISteamMicroTxnSandbox` with dummy funds before enabling real-money transactions.
   - **Linux & Steam Deck Coverage (No Separate Web Checkout Needed on Steam)**:
     - Valve's Steamworks SDK works natively on **Linux (`libsteam_api.so`) and Steam Deck** with the exact same **Steam Wallet (`ISteamMicroTxn`)** overlay (`InitTxn` / `FinalizeTxn`). On Steam builds, Valve requires all in-game purchases to route through Steam Wallet—so distributing on Steam covers both Windows and Linux players natively without needing an external payment gateway.
   - **Registration & Taxes (W-8BEN)**: Register with personal KTP/Passport name + matching Indonesian personal bank account (no PT/CV required). Complete the digital **Form W-8BEN** using your **16-digit Indonesian NIK** (integrated as individual NPWP) as Foreign TIN to claim the **Indonesia–U.S. Tax Treaty** reduced withholding rate (instead of the default 30% withholding on U.S.-sourced sales). Annual U.S. withholding summary arrives via IRS Form **1042-S**.
2. **Co-Launch Platform — Google Play Console (`Individual`) & Apple App Store (`Later`)**:
   - **Google Play Console (Individual)**: No D-U-N-S required (`\$25` one-time fee), shares the same backend account (`commercial-auth` OAuth/Play Games → `usr_<24-hex>`). Note that personal accounts created after Nov 13, 2023 must complete **Closed Testing with >= 12 opted-in testers for 14 consecutive days** before Production unlocks, and trader accounts with IAPs publicly expose legal contact/physical address info on store listings (forming a PT later shields your home address).
   - **Apple App Store (`Later`)**: Works with Indonesian Individual Developer account, Paid Apps Agreement, Form **W-8BEN**, and local bank SWIFT/BIC.
3. **Optional Standalone Web Checkout (Only If Distributing Outside Steam / Google Play)**:
   - **Global Buyers**: **Paddle** or **Lemon Squeezy** act as *Merchant of Record (MoR)* (~5% + \$0.50 fee), onboard Indonesian individuals via KTP/Passport, and collect/remit global VAT/sales tax automatically.
   - **Indonesian Buyers (QRIS, GoPay, VA BCA/Mandiri/BNI/BRI, Convenience Stores)**: **Midtrans** supports **Merchant Individu** accounts using KTP + matching personal bank book (typically verified in 1–3 business days). *(Note: Xendit requires a corporate entity such as PT/CV.)*

### B. Indonesian Legal, Licensing & Tax Obligations (*Perorangan*)
1. **OSS NIB *Perorangan* (`oss.go.id`)**: Free instant business ID using your **NIK** (no minimum paid-up capital; e.g., **KBLI `58211`** — *Penerbitan Perangkat Lunak Video Gim dalam Jaringan*).
2. **PSE Komdigi Registration (`pse.komdigi.go.id`)**: Mandatory domestic private PSE registration (*Tanda Daftar PSE*) linked to your NIB before serving paid online games to Indonesian players (declaring domain/IP, business model, Personal Data Protection compliance, and security statements).
3. **IGRS Game Age Rating (`igrs.id` — Permenkominfo No. 2/2024 & Perpres No. 19/2024)**: Mandatory self-assessed age classification (`3+`, `7+`, `13+`, `15+`, or `18+` plus content descriptors) displayed cleanly on store/launch pages; strictly prohibit real-money cash-out gambling mechanics.
4. **Indonesian Income Tax (DJP Online — `djponline.pajak.go.id`)**:
   - Ensure your **NIK is paired/active as your NPWP**.
   - Solo indie game sales qualify under **PPh Final UMKM (0.5%)** up to Rp 4.8B/year gross turnover, with **0% tax on the first Rp 500M/year** of turnover for individual taxpayers (*Wajib Pajak Orang Pribadi*).
   - Regardless of profit/turnover, file **SPT Tahunan 1770** every year by **March 31** and archive Steam/Midtrans/MoR payout statements.
5. **Pre-Commercial Counsel Gate (`LICENSE` & `ADR-007`)**: Choose Proprietary vs Open-Core (`BSL 1.1` / `AGPLv3 + Commercial`) in [`LICENSE`](../LICENSE), remove all `[LEGAL REVIEW REQUIRED]` placeholders after counsel review, and verify 100% original client/asset provenance before accepting any player payment.
