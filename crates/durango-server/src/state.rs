use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use durango_wire::{CharacterAppearance, GaugeMsg, SurvivalMsg};
use serde_json::Value;
use tokio::sync::{mpsc, RwLock};
use uuid::Uuid;

use crate::catalog::{GameCatalog, NaturalSpec};
use crate::db::{ArtifactRecord, CharacterRecord, Database, ItemRecord};
pub use crate::db::MetricSample;
use crate::terrain::{LoadedTerrain, TerrainStore, DEFAULT_TERRAIN_ID};

const METRICS_HI_RES_CAP: usize = 4_000;
const METRICS_ARCHIVE_CAP: usize = 8_640;
const METRICS_ARCHIVE_INTERVAL_SECS: f64 = 10.0;
const METRICS_RETENTION_SECS: f64 = 86_400.0;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DirectoryServerEntry {
    pub server_id: String,
    pub name: String,
    pub gateway: String,
    pub region: String,
    pub online_players: usize,
    pub max_players: usize,
    pub password_required: bool,
    pub pvp_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    #[serde(default)]
    pub official: bool,
    pub version: String,
    pub last_seen_at: f64,
}

/// Runtime operational role of a `durango-server` instance.
/// - `Combined`: Single-host dev/test VM mode hosting BOTH the Durango CA/Directory AND a playable Game Server.
/// - `CaOnly`: Dedicated Durango Certificate Authority & Global Trusted Server Directory (no TCP game world, no self-listing as a game server).
/// - `GameServerOnly`: Playable Durango Game Server (including every user's default local server on `127.0.0.1:8190` and community/regional nodes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ServerRole {
    #[default]
    Combined,
    CaOnly,
    GameServerOnly,
}

impl ServerRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Combined => "combined",
            Self::CaOnly => "ca",
            Self::GameServerOnly => "server",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "combined" | "both" | "all" => Some(Self::Combined),
            "ca" | "ca_only" | "ca-only" | "directory" => Some(Self::CaOnly),
            "server" | "game" | "game_server" | "server-only" | "server_only" => {
                Some(Self::GameServerOnly)
            }
            _ => None,
        }
    }

    pub fn serves_ca(self) -> bool {
        matches!(self, Self::Combined | Self::CaOnly)
    }

    pub fn serves_game(self) -> bool {
        matches!(self, Self::Combined | Self::GameServerOnly)
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub role: ServerRole,
    pub http_bind: String,
    pub tcp_bind: String,
    pub public_host: String,
    pub server_name: String,
    pub server_mode: String,
    pub assets_dir: Option<PathBuf>,
    pub terrains_dir: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    pub collect_delay_ms: u64,
    pub craft_delay_ms: u64,
    pub build_delay_ms: u64,
    pub wildlife_wander_interval_ms: Option<u64>,
    pub wildlife_attack_cooldown_secs: f64,
    pub wildlife_respawn_secs: f64,
    pub directory_url: Option<String>,
    pub directory_secret: Option<String>,
    pub upstream_servers_urls: Vec<String>,
    pub attestation_key: Option<String>,
    pub ca_allowlist_path: Option<PathBuf>,
    pub ca_require_attestation: bool,
    pub ca_auto_approve_attested: bool,
    pub ca_require_approval: bool,
    pub ca_official_gateways: Vec<String>,
    pub join_password: Option<String>,
    pub admin_token: Option<String>,
    pub admin_keys: Vec<String>,
    pub max_players: usize,
    pub region_tag: String,
    pub notice_text: String,
    pub max_bots: usize,
    pub bot_hibernate: bool,
    pub auto_respawn_bots: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            role: ServerRole::Combined,
            http_bind: "127.0.0.1:8190".to_string(),
            tcp_bind: "127.0.0.1:8191".to_string(),
            public_host: "127.0.0.1".to_string(),
            server_name: "Durango-CE Local Server".to_string(),
            server_mode: "Survival".to_string(),
            assets_dir: None,
            terrains_dir: None,
            db_path: None,
            collect_delay_ms: 1500,
            craft_delay_ms: 500,
            build_delay_ms: 400,
            wildlife_wander_interval_ms: Some(500),
            wildlife_attack_cooldown_secs: 2.2,
            wildlife_respawn_secs: 75.0,
            directory_url: None,
            directory_secret: None,
            upstream_servers_urls: Vec::new(),
            attestation_key: None,
            ca_allowlist_path: None,
            ca_require_attestation: false,
            ca_auto_approve_attested: false,
            ca_require_approval: false,
            ca_official_gateways: Vec::new(),
            join_password: None,
            admin_token: None,
            admin_keys: Vec::new(),
            max_players: 50,
            region_tag: "Global".to_string(),
            notice_text: String::new(),
            max_bots: 12,
            bot_hibernate: true,
            auto_respawn_bots: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionEntry {
    pub owner_key: String,
    pub entity_id: String,
    pub password_ok: bool,
    pub created_at: f64,
}

pub const SERVER_VERSION: &str = "1.0.0";
/// Official ISO 3166-1 Alpha-2 country codes (https://www.iban.com/country-codes).
pub const ISO_3166_ALPHA2: &[&str] = &[
    "AD", "AE", "AF", "AG", "AI", "AL", "AM", "AO", "AQ", "AR", "AS", "AT", "AU", "AW", "AX", "AZ",
    "BA", "BB", "BD", "BE", "BF", "BG", "BH", "BI", "BJ", "BL", "BM", "BN", "BO", "BQ", "BR", "BS",
    "BT", "BV", "BW", "BY", "BZ", "CA", "CC", "CD", "CF", "CG", "CH", "CI", "CK", "CL", "CM", "CN",
    "CO", "CR", "CU", "CV", "CW", "CX", "CY", "CZ", "DE", "DJ", "DK", "DM", "DO", "DZ", "EC", "EE",
    "EG", "EH", "ER", "ES", "ET", "FI", "FJ", "FK", "FM", "FO", "FR", "GA", "GB", "GD", "GE", "GF",
    "GG", "GH", "GI", "GL", "GM", "GN", "GP", "GQ", "GR", "GS", "GT", "GU", "GW", "GY", "HK", "HM",
    "HN", "HR", "HT", "HU", "ID", "IE", "IL", "IM", "IN", "IO", "IQ", "IR", "IS", "IT", "JE", "JM",
    "JO", "JP", "KE", "KG", "KH", "KI", "KM", "KN", "KP", "KR", "KW", "KY", "KZ", "LA", "LB", "LC",
    "LI", "LK", "LR", "LS", "LT", "LU", "LV", "LY", "MA", "MC", "MD", "ME", "MF", "MG", "MH", "MK",
    "ML", "MM", "MN", "MO", "MP", "MQ", "MR", "MS", "MT", "MU", "MV", "MW", "MX", "MY", "MZ", "NA",
    "NC", "NE", "NF", "NG", "NI", "NL", "NO", "NP", "NR", "NU", "NZ", "OM", "PA", "PE", "PF", "PG",
    "PH", "PK", "PL", "PM", "PN", "PR", "PS", "PT", "PW", "PY", "QA", "RE", "RO", "RS", "RU", "RW",
    "SA", "SB", "SC", "SD", "SE", "SG", "SH", "SI", "SJ", "SK", "SL", "SM", "SN", "SO", "SR", "SS",
    "ST", "SV", "SX", "SY", "SZ", "TC", "TD", "TF", "TG", "TH", "TJ", "TK", "TL", "TM", "TN", "TO",
    "TR", "TT", "TV", "TW", "TZ", "UA", "UG", "UM", "US", "UY", "UZ", "VA", "VC", "VE", "VG", "VI",
    "VN", "VU", "WF", "WS", "YE", "YT", "ZA", "ZM", "ZW",
];
pub const MIN_COMMUNITY_MAX_PLAYERS: usize = 1;
pub const MAX_COMMUNITY_MAX_PLAYERS: usize = 500;

/// Normalizes a region string to `"Global"` or an official ISO 3166-1 Alpha-2 country code
/// (e.g. `ID`, `TH`, `KR`, `SG`, `US`, `JP`, `DE`). Rejects non-standard codes like `KO`.
pub fn normalize_canonical_region(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("Global") {
        return Some("Global");
    }
    ISO_3166_ALPHA2
        .iter()
        .copied()
        .find(|code| code.eq_ignore_ascii_case(trimmed))
}

/// Validates that a Community Server complies with canonical Durango-CE CA rules:
/// - Compatible server version (`1.0.x`)
/// - `"Global"` or official ISO 3166-1 Alpha-2 country code (`ID`, `KR`, `TH`, `US`, etc.)
/// - Realistic `max_players` (`1..=500`)
/// - Standard gameplay timing bounds when reported via `/api/attestation`
pub fn validate_community_server_rules(
    version: &str,
    region: &str,
    max_players: usize,
    collect_delay_ms: Option<u64>,
    craft_delay_ms: Option<u64>,
    build_delay_ms: Option<u64>,
) -> Result<&'static str, String> {
    let v = version.trim();
    let major_minor = SERVER_VERSION
        .rsplit_once('.')
        .map(|(mm, _)| format!("{mm}."))
        .unwrap_or_else(|| SERVER_VERSION.to_string());
    if v != SERVER_VERSION && !v.starts_with(&major_minor) {
        return Err(format!(
            "version_mismatch: expected {SERVER_VERSION} (or {major_minor}x), got '{v}'"
        ));
    }
    let Some(canon_region) = normalize_canonical_region(region) else {
        return Err(format!(
            "invalid_region: '{}' (allowed: 'Global' or ISO 3166-1 Alpha-2 country code, e.g. ID, KR, TH, US)",
            region.trim()
        ));
    };
    if !(MIN_COMMUNITY_MAX_PLAYERS..=MAX_COMMUNITY_MAX_PLAYERS).contains(&max_players) {
        return Err(format!(
            "max_players_out_of_bounds: {max_players} (allowed: {MIN_COMMUNITY_MAX_PLAYERS}..={MAX_COMMUNITY_MAX_PLAYERS})"
        ));
    }
    if let Some(cd) = collect_delay_ms {
        if !(1000..=3000).contains(&cd) {
            return Err(format!(
                "collect_delay_ms_out_of_bounds: {cd} (allowed: 1000..=3000)"
            ));
        }
    }
    if let Some(cr) = craft_delay_ms {
        if !(250..=1500).contains(&cr) {
            return Err(format!(
                "craft_delay_ms_out_of_bounds: {cr} (allowed: 250..=1500)"
            ));
        }
    }
    if let Some(bd) = build_delay_ms {
        if !(200..=1500).contains(&bd) {
            return Err(format!(
                "build_delay_ms_out_of_bounds: {bd} (allowed: 200..=1500)"
            ));
        }
    }
    Ok(canon_region)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MarketIndexItem {
    pub prototype: String,
    pub name: String,
    pub avg_price: i64,
    pub min_price: i64,
    pub max_price: i64,
    pub volume: u64,
}

#[derive(Debug, Clone)]
pub struct MarketIndexReport {
    pub server_id: String,
    pub updated_at: f64,
    pub items: Vec<MarketIndexItem>,
}

pub const SESSION_TTL_SECS: f64 = 86_400.0;
pub const TEMP_CHAR_TTL_SECS: f64 = 7_200.0;

pub const STAMINA_REGEN_PER_SEC: f32 = 5.0;
pub const DASH_STAMINA_COST: f32 = 20.0;
pub const GATHER_ENERGY_COST: f32 = 5.0;
pub const GATHER_FATIGUE_GAIN: f32 = 3.0;
pub const REST_FATIGUE_PER_SEC: f32 = 2.0;
pub const REST_ENERGY_PER_SEC: f32 = 4.0;
pub const REST_LIFE_PER_SEC: f32 = 3.0;
pub const DEFAULT_STARTING_T_STONE: i64 = 50_000;
pub const DEFAULT_PLAYER_SLOTS: usize = 5;
pub const ESTATE_LEASE_DAYS: f64 = 7.0;
pub const MAIL_EXPIRY_DAYS: f64 = 30.0;
/// Canonical SWE kebab-case default region/zone code stored directly in SQLite & wire RegionMsg.id.
pub const DEFAULT_REGION_CODE: &str = "tamed-grassland-lv10-01";

/// Pure-Rust FIPS 180-4 SHA-256 digest helper (no extra Cargo dependencies).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn sha256_usr_24(secret: &str) -> String {
    let digest = sha256(secret.as_bytes());
    let mut s = String::with_capacity(28);
    s.push_str("usr_");
    for byte in &digest[..12] {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{byte:02x}");
    }
    s
}

/// Derives the authoritative `usr_<24-hex>` Account ID strictly by hashing the full client secret.
/// Never accepts an existing `usr_...` string verbatim so public IDs cannot be replayed as secrets.
pub fn canonical_account_id_from_secret(raw_secret: &str) -> Option<String> {
    let trimmed = raw_secret.trim();
    if trimmed.len() < 4 || trimmed.len() > 256 {
        return None;
    }
    if trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(sha256_usr_24(&trimmed.to_ascii_lowercase()))
}

/// Canonicalizes an account identifier or secret (`usr_<24-hex>` normalized lowercase,
/// or a raw secret hashed with full SHA-256 entropy to `usr_<24-hex>`).
pub fn canonical_account_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.len() < 4 || trimmed.len() > 256 {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("usr_") {
        if rest.len() == 24 && rest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(trimmed);
        }
    }
    canonical_account_id_from_secret(&trimmed)
}

/// Returns the canonical Account ID (`usr_<24-hex>`) from an account or display string.
pub fn format_account_tag(owner_key: &str) -> String {
    canonical_account_id(owner_key).unwrap_or_else(|| "usr_guest".to_string())
}

/// Returns a shortened public-safe account tag (`usr_<12-hex>`) without exposing full owner keys.
pub fn public_account_tag(owner_key: &str) -> String {
    match canonical_account_id(owner_key) {
        Some(tag) if tag.len() >= 16 => tag[..16].to_string(),
        Some(tag) => tag,
        None => "usr_guest".to_string(),
    }
}

/// Authoritative metadata for each of the 18 official v3.3.6 island terrains (`data/terrains/*.zip`)
/// and `assets/region_templates.json`, mapping losslessly 1-to-1 between:
/// - `terrain_id`: `.zip` terrain archive name (`pe10gr_1`, `ri15sv01`, `ua60vol`, ...)
/// - `template_id`: `region_templates.json` template ID (`pe10gr_1`, `gen002020`, `ri35deSub01`, ...)
/// - `zone_code`: canonical SWE kebab-case zone code (`tamed-grassland-lv10-01`, `unstable-volcanic-lv60-01`, ...)
/// - `role`: `durango_wire::RegionRole` (`Personal = 9`, `Risky = 4`)
/// - `level`: island level (`10..=60`)
/// - `biome`: `Shared.Region.Biome` enum (`0=TemperateForest, 1=TropicalForest, 2=Desert, 3=Tundra, 4=SnowField, 5=Grassland, 6=SwampMud, 7=Volcanic`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionTemplateMeta {
    pub terrain_id: &'static str,
    pub template_id: &'static str,
    pub zone_code: &'static str,
    pub role: durango_wire::RegionRole,
    pub level: i32,
    pub biome: i32,
    pub biome_name: &'static str,
}

pub const KNOWN_REGION_TEMPLATES: &[RegionTemplateMeta] = &[
    RegionTemplateMeta {
        terrain_id: "pe10gr_1",
        template_id: "pe10gr_1",
        zone_code: "tamed-grassland-lv10-01",
        role: durango_wire::RegionRole::Personal,
        level: 10,
        biome: 5,
        biome_name: "Grassland",
    },
    RegionTemplateMeta {
        terrain_id: "pe10gr_2",
        template_id: "pe10gr_2",
        zone_code: "tamed-grassland-lv10-02",
        role: durango_wire::RegionRole::Personal,
        level: 10,
        biome: 5,
        biome_name: "Grassland",
    },
    RegionTemplateMeta {
        terrain_id: "pe10gr_3",
        template_id: "pe10gr_3",
        zone_code: "tamed-grassland-lv10-03",
        role: durango_wire::RegionRole::Personal,
        level: 10,
        biome: 5,
        biome_name: "Grassland",
    },
    RegionTemplateMeta {
        terrain_id: "pe10gr_4",
        template_id: "pe10gr_4",
        zone_code: "tamed-grassland-lv10-04",
        role: durango_wire::RegionRole::Personal,
        level: 10,
        biome: 5,
        biome_name: "Grassland",
    },
    RegionTemplateMeta {
        terrain_id: "pe10gr_5",
        template_id: "pe10gr_5",
        zone_code: "tamed-grassland-lv10-05",
        role: durango_wire::RegionRole::Personal,
        level: 10,
        biome: 5,
        biome_name: "Grassland",
    },
    RegionTemplateMeta {
        terrain_id: "ri15sv01",
        template_id: "ri15sv01",
        zone_code: "unstable-savanna-lv15-01",
        role: durango_wire::RegionRole::Risky,
        level: 15,
        biome: 5,
        biome_name: "Savanna",
    },
    RegionTemplateMeta {
        terrain_id: "ri18tp01",
        template_id: "ri18tp01",
        zone_code: "unstable-tropical-lv18-01",
        role: durango_wire::RegionRole::Risky,
        level: 18,
        biome: 1,
        biome_name: "Tropical",
    },
    RegionTemplateMeta {
        terrain_id: "sn20snow",
        template_id: "gen002020",
        zone_code: "unstable-snow-lv20-01",
        role: durango_wire::RegionRole::Risky,
        level: 20,
        biome: 4,
        biome_name: "SnowField",
    },
    RegionTemplateMeta {
        terrain_id: "ri25tp01",
        template_id: "ri25tp01",
        zone_code: "unstable-tropical-lv25-01",
        role: durango_wire::RegionRole::Risky,
        level: 25,
        biome: 1,
        biome_name: "Tropical",
    },
    RegionTemplateMeta {
        terrain_id: "ri30td01",
        template_id: "ri30td01",
        zone_code: "unstable-tundra-lv30-01",
        role: durango_wire::RegionRole::Risky,
        level: 30,
        biome: 3,
        biome_name: "Tundra",
    },
    RegionTemplateMeta {
        terrain_id: "ri35de",
        template_id: "ri35deSub01",
        zone_code: "unstable-desert-lv35-01",
        role: durango_wire::RegionRole::Risky,
        level: 35,
        biome: 2,
        biome_name: "Desert",
    },
    RegionTemplateMeta {
        terrain_id: "ri35te",
        template_id: "ri35teSub01",
        zone_code: "unstable-temperate-lv35-01",
        role: durango_wire::RegionRole::Risky,
        level: 35,
        biome: 0,
        biome_name: "Temperate",
    },
    RegionTemplateMeta {
        terrain_id: "ri40tr",
        template_id: "ri40trSub01",
        zone_code: "unstable-tropical-lv40-01",
        role: durango_wire::RegionRole::Risky,
        level: 40,
        biome: 1,
        biome_name: "Tropical",
    },
    RegionTemplateMeta {
        terrain_id: "ri45sa",
        template_id: "ri45saSub01",
        zone_code: "unstable-savanna-lv45-01",
        role: durango_wire::RegionRole::Risky,
        level: 45,
        biome: 5,
        biome_name: "Savanna",
    },
    RegionTemplateMeta {
        terrain_id: "ri50sn",
        template_id: "ri50snSub01",
        zone_code: "unstable-snow-lv50-01",
        role: durango_wire::RegionRole::Risky,
        level: 50,
        biome: 4,
        biome_name: "SnowField",
    },
    RegionTemplateMeta {
        terrain_id: "ri55tu",
        template_id: "ri55tuSub01",
        zone_code: "unstable-tundra-lv55-01",
        role: durango_wire::RegionRole::Risky,
        level: 55,
        biome: 3,
        biome_name: "Tundra",
    },
    RegionTemplateMeta {
        terrain_id: "ra60sw",
        template_id: "ra60sw180226",
        zone_code: "unstable-swamp-lv60-01",
        role: durango_wire::RegionRole::Risky,
        level: 60,
        biome: 6,
        biome_name: "Swamp",
    },
    RegionTemplateMeta {
        terrain_id: "ua60vol",
        template_id: "ua60vol_06_03",
        zone_code: "unstable-volcanic-lv60-01",
        role: durango_wire::RegionRole::Risky,
        level: 60,
        biome: 7,
        biome_name: "Volcanic",
    },
    // Aliased Sunset Ch.1 story island + Lv.40 Urban Island onto existing biome terrain zips
    RegionTemplateMeta {
        terrain_id: "ri18tp01",
        template_id: "ri18tr_01_01",
        zone_code: "unstable-tropical-story-ch1",
        role: durango_wire::RegionRole::Risky,
        level: 18,
        biome: 1,
        biome_name: "Tropical",
    },
    RegionTemplateMeta {
        terrain_id: "ri35te",
        template_id: "ci40te_01",
        zone_code: "urban-temperate-lv40-01",
        role: durango_wire::RegionRole::Urban,
        level: 40,
        biome: 0,
        biome_name: "Temperate",
    },
];

pub fn lookup_region_template(id_or_code: &str) -> Option<&'static RegionTemplateMeta> {
    let trimmed = id_or_code.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean = trimmed
        .strip_prefix("arch-")
        .or_else(|| trimmed.strip_prefix("arch_"))
        .unwrap_or(trimmed);
    if clean.eq_ignore_ascii_case("18Tr_epic_01")
        || clean.eq_ignore_ascii_case("ri18tr_01_01")
        || clean.eq_ignore_ascii_case("unstable-tropical-story-ch1")
    {
        return KNOWN_REGION_TEMPLATES
            .iter()
            .find(|m| m.zone_code == "unstable-tropical-story-ch1");
    }
    if clean.eq_ignore_ascii_case("ci40te_01")
        || clean.eq_ignore_ascii_case("urban-temperate-lv40-01")
    {
        return KNOWN_REGION_TEMPLATES
            .iter()
            .find(|m| m.zone_code == "urban-temperate-lv40-01");
    }
    if clean.eq_ignore_ascii_case("tropical_event_ancora_01") {
        return KNOWN_REGION_TEMPLATES.iter().find(|m| m.terrain_id == "ri18tp01");
    }
    if clean.eq_ignore_ascii_case("grass_company_safehouse_01") {
        return KNOWN_REGION_TEMPLATES.iter().find(|m| m.terrain_id == "pe10gr_2");
    }
    if clean.eq_ignore_ascii_case("unstable-temperate-lv20-01")
        || clean.eq_ignore_ascii_case("20Te")
        || clean.eq_ignore_ascii_case("ri20te190710")
    {
        return KNOWN_REGION_TEMPLATES
            .iter()
            .find(|m| m.terrain_id == "ri35te")
            .or_else(|| KNOWN_REGION_TEMPLATES.iter().find(|m| m.terrain_id == "sn20snow"));
    }
    KNOWN_REGION_TEMPLATES.iter().find(|m| {
        m.zone_code.eq_ignore_ascii_case(clean)
            || m.terrain_id.eq_ignore_ascii_case(clean)
            || m.template_id.eq_ignore_ascii_case(clean)
    })
}

/// Parses either a canonical zone code (`tamed-grassland-lv10-01`) OR a legacy terrain ID (`pe10gr_1`)
/// into `(role_slug, role_name, level_num, biome_slug, biome_name, instance_num)`.
fn parse_region_parts(region_id: &str) -> (&'static str, &'static str, u32, &'static str, &'static str, u32) {
    if let Some(meta) = lookup_region_template(region_id) {
        let (role_slug, role_name) = match meta.role {
            durango_wire::RegionRole::Personal => ("tamed", "Tamed Island"),
            durango_wire::RegionRole::Urban => ("civilized", "Civilized Island"),
            _ => ("unstable", "Unstable Island"),
        };
        let biome_slug = match meta.biome_name {
            "Grassland" => "grassland",
            "Savanna" => "savanna",
            "Tropical" => "tropical",
            "Temperate" => "temperate",
            "Desert" => "desert",
            "Tundra" => "tundra",
            "SnowField" => "snow",
            "Swamp" => "swamp",
            "Volcanic" => "volcanic",
            _ => "wilderness",
        };
        let inst = meta
            .zone_code
            .rsplit_once('-')
            .and_then(|(_, s)| s.parse::<u32>().ok())
            .unwrap_or(1);
        return (
            role_slug,
            role_name,
            meta.level as u32,
            biome_slug,
            meta.biome_name,
            inst,
        );
    }
    let lower = region_id.trim().to_ascii_lowercase();
    let (role_slug, role_name) = if lower.starts_with("tamed-") || lower.starts_with("pe") {
        ("tamed", "Tamed Island")
    } else if lower.starts_with("outpost-") || lower.starts_with("op") {
        ("outpost", "Outpost Island")
    } else if lower.starts_with("clan-") || lower.starts_with("cl") {
        ("clan", "Clan Island")
    } else if lower.starts_with("civilized-")
        || lower.starts_with("tr")
        || lower.starts_with("s30")
        || lower.starts_with("ur")
        || lower.starts_with('c')
    {
        ("civilized", "Civilized Island")
    } else if lower.starts_with("event-") || lower.starts_with("ev") {
        ("event", "Event Island")
    } else if lower.starts_with("starter-") || lower.starts_with("i01") {
        ("starter", "Starter Island")
    } else {
        ("unstable", "Unstable Island")
    };

    let digits: String = lower
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .take(2)
        .collect();
    let level_num = digits
        .parse::<u32>()
        .ok()
        .filter(|&n| n > 0 && n <= 80)
        .unwrap_or(10);

    let (biome_slug, biome_name) = if lower.contains("grassland") || lower.contains("gr") {
        ("grassland", "Grassland")
    } else if lower.contains("tropical") || lower.contains("tp") || (lower.contains("tr") && !lower.starts_with("tr")) {
        ("tropical", "Tropical")
    } else if lower.contains("temperate") || lower.contains("te") {
        ("temperate", "Temperate")
    } else if lower.contains("forest") || lower.contains("fo") {
        ("forest", "Forest")
    } else if lower.contains("savanna") || lower.contains("sa") || lower.contains("sv") {
        ("savanna", "Savanna")
    } else if lower.contains("desert") || lower.contains("de") {
        ("desert", "Desert")
    } else if lower.contains("snow") || lower.contains("sn") {
        ("snow", "SnowField")
    } else if lower.contains("tundra") || lower.contains("tu") || lower.contains("td") {
        ("tundra", "Tundra")
    } else if lower.contains("swamp") || lower.contains("sw") {
        ("swamp", "Swamp")
    } else if lower.contains("volcanic") || lower.contains("vol") {
        ("volcanic", "Volcanic")
    } else {
        ("wilderness", "Wilderness")
    };

    let instance_num = lower
        .rsplit_once('-')
        .or_else(|| lower.rsplit_once('_'))
        .and_then(|(_, suf)| suf.parse::<u32>().ok())
        .filter(|&n| n > 0 && n < 100)
        .unwrap_or(1);

    (role_slug, role_name, level_num, biome_slug, biome_name, instance_num)
}

/// Canonicalizes a legacy terrain ID (`pe10gr_1`) or existing zone code into the authoritative
/// SWE kebab-case zone code stored in SQLite & sent in `RegionMsg.id` (`tamed-grassland-lv10-01`).
pub fn format_region_code(region_id: &str) -> String {
    let id = region_id.trim();
    if id.is_empty() {
        return String::new();
    }
    if id.eq_ignore_ascii_case("unstable-temperate-lv20-01")
        || id.eq_ignore_ascii_case("20Te")
        || id.eq_ignore_ascii_case("ri20te190710")
    {
        return "unstable-temperate-lv20-01".to_string();
    }
    if let Some(meta) = lookup_region_template(id) {
        return meta.zone_code.to_string();
    }
    let (role_slug, _, level_num, biome_slug, _, inst) = parse_region_parts(id);
    format!("{role_slug}-{biome_slug}-lv{level_num}-{inst:02}")
}

/// Resolves a canonical zone code (`tamed-grassland-lv10-01`) back to its static terrain map asset ID
/// (`pe10gr_1`) for loading `.zip` terrain geometry. Passes raw terrain asset IDs straight through.
pub fn terrain_id_for_region(region_or_terrain: &str) -> String {
    let id = region_or_terrain.trim();
    if id.is_empty() || id == "1" {
        return DEFAULT_TERRAIN_ID.to_string();
    }
    if let Some(meta) = lookup_region_template(id) {
        return meta.terrain_id.to_string();
    }
    // Already a raw terrain asset filename (no hyphens, e.g. `pe10gr_1`)
    if !id.contains('-') {
        return id.to_string();
    }
    let (role_slug, _, level_num, biome_slug, biome_name, inst) = parse_region_parts(id);
    if let Some(meta) = KNOWN_REGION_TEMPLATES.iter().find(|m| {
        m.zone_code.starts_with(role_slug)
            && m.biome_name.eq_ignore_ascii_case(biome_name)
            && m.level == level_num as i32
    }) {
        return meta.terrain_id.to_string();
    }
    let role_prefix = match role_slug {
        "tamed" => "pe",
        "outpost" => "op",
        "clan" => "cl",
        "civilized" => "c",
        "event" => "ev",
        "starter" => "i01",
        _ => "ri",
    };
    let biome_code = match biome_slug {
        "grassland" => "gr",
        "tropical" => "tr",
        "temperate" => "te",
        "forest" => "fo",
        "savanna" => "sa",
        "desert" => "de",
        "tundra" => "tu",
        "snow" => "sn",
        "swamp" => "sw",
        "volcanic" => "vol",
        _ => "gr",
    };
    format!("{role_prefix}{level_num}{biome_code}_{inst}")
}

/// Standardized human-readable region label (e.g. `tamed-grassland-lv10-01` -> `Tamed Island · Lv.10 Grassland`).
pub fn region_display_name(region_id: &str) -> String {
    if region_id.trim().eq_ignore_ascii_case("unstable-temperate-lv20-01") {
        return "Unstable Island · Lv.20 Temperate".to_string();
    }
    let (_, role_name, level_num, _, biome_name, _) = parse_region_parts(region_id);
    format!("{role_name} · Lv.{level_num} {biome_name}")
}

#[derive(Debug, Clone)]
pub struct ActiveStatusEffect {
    pub effect_id: String,
    pub level: i32,
    pub since: f64,
    /// `<= 0.0` indicates an indefinite toggle/stance until deactivated.
    pub until: f64,
}

#[derive(Debug, Clone)]
pub struct LiveClient {
    pub conn_id: u64,
    pub entity_id: String,
    pub owner_key: String,
    pub peer_ip: String,
    pub name: String,
    pub level: i32,
    pub region_id: String,
    pub pos_x: f32,
    pub pos_y: f32,
    pub life: f32,
    pub max_life: f32,
    pub stamina: f32,
    pub stamina_at: f64,
    pub energy: f32,
    pub fatigue: f32,
    pub is_alive: bool,
    pub is_resting: bool,
    pub rest_updated_at: f64,
    pub rest_anchor_x: f32,
    pub rest_anchor_y: f32,
    pub rest_started_at: f64,
    pub rest_fatigue_active: bool,
    pub last_dodge_at: f64,
    pub last_battle_action_at: f64,
    pub well_rested_until: f64,
    pub warp_generation: u64,
    pub in_battle: bool,
    pub battle_target_id: Option<String>,
    pub boarding_on: i32,
    pub boarding_since: Option<f64>,
    pub boarding_until: Option<f64>,
    pub vehicle_entity_id: String,
    pub last_move_at: f64,
    pub move_budget: f32,
    pub loading_immune: bool,
    pub loading_immune_since: f64,
    pub active_effects: BTreeMap<String, ActiveStatusEffect>,
    pub tx: mpsc::Sender<Vec<u8>>,
    pub kick_tx: Option<tokio::sync::watch::Sender<bool>>,
}

impl LiveClient {
    pub fn set_loading_immune(&mut self, immune: bool, now: f64) {
        self.loading_immune = immune;
        self.loading_immune_since = if immune && now.is_finite() { now } else { 0.0 };
    }

    pub fn set_status_effect(&mut self, effect_id: &str, level: i32, since: f64, until: f64) {
        if effect_id.is_empty() {
            return;
        }
        self.active_effects.insert(
            effect_id.to_string(),
            ActiveStatusEffect {
                effect_id: effect_id.to_string(),
                level: level.max(1),
                since,
                until,
            },
        );
    }

    pub fn clear_status_effect(&mut self, effect_id: &str) -> bool {
        self.active_effects.remove(effect_id).is_some()
    }

    pub fn prune_expired_effects(&mut self, now: f64) -> bool {
        let prev_len = self.active_effects.len();
        self.active_effects
            .retain(|_, ef| ef.until <= 0.0 || ef.until > now);
        self.active_effects.len() != prev_len
    }

    /// Ambient biome fatigue rate per second on Unstable/wilderness islands (`0.0` on Tamed islands
    /// or while resting/unconscious), mitigated by equipped clothing/accessory climate resistance
    /// tags and `warm_up` campfire warmth.
    pub fn ambient_biome_fatigue_per_sec(
        &self,
        island_lv: i32,
        biome_slug: &str,
        is_safe_tamed_island: bool,
        heat_res: f32,
        cold_res: f32,
        humid_res: f32,
        gale_res: f32,
    ) -> f32 {
        if is_safe_tamed_island || !self.is_alive || self.is_resting {
            return 0.0;
        }
        let relevance = match biome_slug.to_ascii_lowercase().as_str() {
            b if b.contains("snow") || b.contains("tundra") => cold_res + gale_res * 0.5,
            b if b.contains("trop") || b.contains("swamp") => humid_res + heat_res * 0.5,
            b if b.contains("desert") || b.contains("volcan") || b.contains("savanna") => heat_res,
            _ => gale_res + (heat_res + cold_res) * 0.25,
        };
        let req = (island_lv as f32 * 0.35).max(1.0);
        let mitigation = (relevance / req).clamp(0.0, 0.85);
        let mut base = (0.015 + island_lv as f32 * 0.0012).min(0.08);
        if self.active_effects.contains_key("warm_up") {
            base *= 0.5;
        }
        if self.active_effects.contains_key("wet") && biome_slug.to_ascii_lowercase().contains("snow")
        {
            base *= 1.4;
        }
        (base * (1.0 - mitigation)).max(0.0)
    }

    pub fn reset_move_tracking(&mut self, now: f64) {
        self.last_move_at = if now.is_finite() { now } else { 0.0 };
        self.move_budget = 2400.0;
    }

    /// Server-authoritative teleport/speed sanity check using a burst-tolerant token bucket.
    /// Returns `true` and updates `(pos_x, pos_y, last_move_at, move_budget)` when plausible.
    pub fn accept_move(&mut self, next_x: f32, next_y: f32, now: f64) -> bool {
        if !next_x.is_finite() || !next_y.is_finite() || !now.is_finite() {
            return false;
        }
        const MAX_BUDGET: f32 = 2400.0;
        let (max_speed, max_single_step) = if self.boarding_on == durango_wire::BOARDING_ON_AIR_BALLOON {
            (4000.0f32, 12000.0f32)
        } else {
            (1800.0f32, 6000.0f32)
        };
        let dt = if self.last_move_at > 0.0 {
            (now - self.last_move_at).clamp(0.0, 10.0) as f32
        } else {
            0.0
        };
        let mut budget = (self.move_budget + dt * max_speed).min(MAX_BUDGET);
        let dist = (next_x - self.pos_x).hypot(next_y - self.pos_y);
        if dist > max_single_step || dist > budget {
            return false;
        }
        budget = (budget - dist).max(0.0);
        self.move_budget = budget;
        self.last_move_at = now;
        self.pos_x = next_x;
        self.pos_y = next_y;
        true
    }

    pub fn current_stamina(&self, now: f64) -> f32 {
        let dt = if now.is_finite() && self.stamina_at.is_finite() {
            (now - self.stamina_at).max(0.0) as f32
        } else {
            0.0
        };
        (self.stamina + dt * STAMINA_REGEN_PER_SEC).clamp(0.0, 100.0)
    }

    pub fn consume_stamina(&mut self, now: f64, cost: f32) -> f32 {
        let cur = self.current_stamina(now);
        self.stamina = (cur - cost.max(0.0)).max(0.0);
        self.stamina_at = now;
        self.stamina
    }

    pub fn consume_dash(&mut self, now: f64) -> f32 {
        self.consume_stamina(now, DASH_STAMINA_COST)
    }

    pub fn apply_gather(&mut self, now: f64) {
        self.stamina = self.current_stamina(now);
        self.stamina_at = now;
        self.energy = (self.energy - GATHER_ENERGY_COST).max(0.0);
        self.fatigue = (self.fatigue + GATHER_FATIGUE_GAIN).min(100.0);
    }

    pub fn apply_eat_with(&mut self, now: f64, life_delta: f32, energy_delta: f32, fatigue_delta: f32) {
        self.stamina = self.current_stamina(now);
        self.stamina_at = now;
        self.life = (self.life + life_delta).clamp(0.0, self.max_life);
        self.energy = (self.energy + energy_delta).clamp(0.0, 100.0);
        self.fatigue = (self.fatigue + fatigue_delta).clamp(0.0, 100.0);
    }

    pub fn apply_eat(&mut self, now: f64) {
        self.apply_eat_with(now, 12.0, 25.0, -10.0);
    }

    pub fn apply_craft(&mut self, now: f64, energy_cost: f32) {
        self.stamina = self.current_stamina(now);
        self.stamina_at = now;
        self.energy = (self.energy - energy_cost.clamp(0.0, 40.0)).max(0.0);
        self.fatigue = (self.fatigue + 2.0).min(100.0);
    }

    pub fn apply_rest(&mut self, now: f64) {
        self.stamina = self.current_stamina(now);
        self.stamina_at = now;
        // Start continuous resting recovery (stays resting indefinitely until player moves away or acts)
        self.is_resting = true;
        self.rest_updated_at = now;
        self.rest_started_at = now;
        self.rest_anchor_x = self.pos_x;
        self.rest_anchor_y = self.pos_y;
        self.rest_fatigue_active = self.fatigue > 0.001;
        // Well-Rested ("energetic") buff lasts 10 minutes (+25% XP gain)
        self.well_rested_until = now + 600.0;
    }

    /// Advances continuous resting recovery (`-2.0` fatigue/sec, `+4.0` energy/sec, `+3.0` life/sec).
    /// Returns `true` if any gauge changed. Keeps `is_resting = true` even after gauges reach full
    /// so the character remains resting until the player moves away or performs another action.
    pub fn tick_rest(&mut self, now: f64) -> bool {
        if !self.is_resting || !self.is_alive {
            if !self.is_alive {
                self.is_resting = false;
                self.rest_fatigue_active = false;
            }
            return false;
        }
        let dt = (now - self.rest_updated_at).max(0.0) as f32;
        if dt < 0.05 {
            return false;
        }
        self.rest_updated_at = now;
        let old_f = self.fatigue;
        let old_e = self.energy;
        let old_l = self.life;
        self.fatigue = (self.fatigue - dt * REST_FATIGUE_PER_SEC).max(0.0);
        self.energy = (self.energy + dt * REST_ENERGY_PER_SEC).min(100.0);
        self.life = (self.life + dt * REST_LIFE_PER_SEC).min(self.max_life);
        (self.fatigue - old_f).abs() > 0.001
            || (self.energy - old_e).abs() > 0.001
            || (self.life - old_l).abs() > 0.001
    }

    /// Stops resting (e.g., player moves away or acts), finalizing any recovery accrued so far.
    pub fn stop_rest(&mut self, now: f64) -> bool {
        if !self.is_resting {
            return false;
        }
        self.tick_rest(now);
        self.is_resting = false;
        self.rest_fatigue_active = false;
        true
    }

    pub fn to_survival_msg(&self, now: f64) -> SurvivalMsg {
        let cur_stamina = self.current_stamina(now);
        let mut gauges = BTreeMap::new();
        gauges.insert(
            "stamina".into(),
            GaugeMsg::ramp(now, cur_stamina, 100.0, STAMINA_REGEN_PER_SEC, 100.0),
        );
        if self.is_resting {
            let energy_g = if self.energy < 100.0 {
                GaugeMsg::ramp(now, self.energy, 100.0, REST_ENERGY_PER_SEC, 100.0)
            } else {
                GaugeMsg::constant(now, self.energy, 100.0)
            };
            let fatigue_g = if self.fatigue > 0.0 {
                let dur = (self.fatigue / REST_FATIGUE_PER_SEC).max(0.01) as f64;
                GaugeMsg {
                    min: 0.0,
                    max: 100.0,
                    nodes: vec![(now, self.fatigue), (now + dur, 0.0)],
                }
            } else {
                GaugeMsg::constant(now, 0.0, 100.0)
            };
            let life_g = if self.life < self.max_life {
                GaugeMsg::ramp(now, self.life, self.max_life, REST_LIFE_PER_SEC, self.max_life)
            } else {
                GaugeMsg::constant(now, self.life, self.max_life)
            };
            gauges.insert("energy".into(), energy_g);
            gauges.insert("fatigue".into(), fatigue_g);
            SurvivalMsg {
                entity_id: self.entity_id.clone(),
                life: life_g,
                gauges,
            }
        } else {
            gauges.insert("energy".into(), GaugeMsg::constant(now, self.energy, 100.0));
            gauges.insert(
                "fatigue".into(),
                GaugeMsg::constant(now, self.fatigue, 100.0),
            );
            SurvivalMsg {
                entity_id: self.entity_id.clone(),
                life: GaugeMsg::constant(now, self.life, self.max_life),
                gauges,
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct LiveAnimal {
    pub entity_id: String,
    pub region_id: String,
    pub entity_type: u16,
    pub name: String,
    pub level: i32,
    pub hp: f32,
    pub max_hp: f32,
    pub home_x: f32,
    pub home_y: f32,
    pub pos_x: f32,
    pub pos_y: f32,
    pub walk_from_x: f32,
    pub walk_from_y: f32,
    pub walk_start_at: f64,
    pub walk_end_at: f64,
    pub yaw: f32,
    pub base_scale: f32,
    pub size_level: i32,
    pub is_aggressive: bool,
    pub attack_cooltime: f32,
    pub stand_motion: String,
    pub move_motion: String,
    pub dead_motion: String,
    pub battle_stand_motion: String,
    pub attack_motion: String,
    pub attacks: Vec<String>,
    pub attack_damage: i32,
    pub next_wander_at: f64,
    pub stop_walking_at: f64,
    pub stand_at: f64,
    pub threat_telegraph_until: f64,
    pub aggro_seen_at: f64,
    pub next_attack_at: f64,
    pub respawn_at: f64,
    pub is_alive: bool,
    pub butchered: bool,
    pub butcher_stock: HashMap<String, i32>,
    pub enemy_id: Option<String>,
}

impl LiveAnimal {
    /// Returns the animal's real-time interpolated world position mid-walk so chases,
    /// proximity aggro, and death poses never snap back to a stale coordinate.
    pub fn current_pos(&self, now: f64) -> (f32, f32) {
        if self.walk_end_at > self.walk_start_at && now < self.walk_end_at {
            let t = ((now - self.walk_start_at) / (self.walk_end_at - self.walk_start_at))
                .clamp(0.0, 1.0) as f32;
            (
                self.walk_from_x + (self.pos_x - self.walk_from_x) * t,
                self.walk_from_y + (self.pos_y - self.walk_from_y) * t,
            )
        } else {
            (self.pos_x, self.pos_y)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub enum EventOverride {
    #[default]
    Auto,
    Off,
    Forced(HashSet<crate::catalog::SeasonalEvent>),
}

#[derive(Clone)]
pub struct ServerState {
    pub config: Arc<ServerConfig>,
    pub db: Arc<Database>,
    pub terrains: Arc<TerrainStore>,
    pub catalog: Arc<GameCatalog>,
    pub event_override: Arc<RwLock<EventOverride>>,
    pub sessions: Arc<RwLock<HashMap<String, SessionEntry>>>,
    pub temp_characters: Arc<RwLock<HashMap<String, CharacterRecord>>>,
    pub live_clients: Arc<RwLock<HashMap<String, LiveClient>>>,
    pub removed_naturals: Arc<RwLock<HashMap<String, HashSet<(u16, u16)>>>>,
    pub natural_stocks: Arc<RwLock<HashMap<(String, u16, u16), HashMap<String, i32>>>>,
    pub animals: Arc<RwLock<HashMap<String, LiveAnimal>>>,
    pub seeded_animal_regions: Arc<RwLock<HashSet<String>>>,
    pub seeded_poi_regions: Arc<RwLock<HashSet<String>>>,
    pub directory_servers: Arc<RwLock<HashMap<String, DirectoryServerEntry>>>,
    pub market_index_reports: Arc<RwLock<HashMap<String, MarketIndexReport>>>,
    pub gameplay: Arc<RwLock<crate::gameplay::GameplayWorldState>>,
    pub metrics_history: Arc<RwLock<VecDeque<MetricSample>>>,
    pub metrics_archive: Arc<RwLock<VecDeque<MetricSample>>>,
    metrics_archive_writes: Arc<AtomicU64>,
    pub self_exe_sha256: String,
    pub assets_digest: String,
    pub attestation_release_id: String,
    pub ca_allowlist: Arc<RwLock<Option<crate::attestation::CaAllowlist>>>,
    pub ca_challenges: Arc<crate::attestation::CaChallengeStore>,
    pub bot_manager: Arc<crate::bots::BotManager>,
    pub started_at: f64,
    pub game_tcp_port: u16,
}

impl ServerState {
    pub fn effective_attestation_key(&self) -> Option<&str> {
        self.config
            .attestation_key
            .as_deref()
            .or(crate::attestation::COMPILED_BUILD_KEY)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn new(config: ServerConfig, game_tcp_port: u16) -> Result<Self, rusqlite::Error> {
        let db = Database::open(config.db_path.as_deref())?;
        let terrains = TerrainStore::new(config.terrains_dir.clone());
        let catalog = GameCatalog::load(config.assets_dir.as_deref());
        let self_exe_sha256 = crate::attestation::compute_self_exe_sha256();
        let assets_digest = crate::attestation::compute_assets_digest(config.assets_dir.as_deref());
        let attestation_release_id = crate::attestation::COMPILED_RELEASE_ID
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("source-build")
            .to_string();
        let loaded_allowlist = config
            .ca_allowlist_path
            .as_deref()
            .and_then(|p| match crate::attestation::CaAllowlist::load_from_file(p) {
                Ok(al) => Some(al),
                Err(err) => {
                    tracing::warn!(%err, "failed to load DURANGO_CA_ALLOWLIST_FILE");
                    None
                }
            });
        let started_at = Self::now_unix_secs();
        db.log_audit(
            started_at,
            "SERVER",
            "system",
            "",
            "",
            &format!(
                "Server started: '{}' (HTTP {}, TCP {})",
                config.server_name, config.http_bind, game_tcp_port
            ),
        );
        let mut initial_sessions = HashMap::new();
        if let Ok(persisted) = db.load_valid_sessions(started_at - SESSION_TTL_SECS) {
            for s in persisted {
                initial_sessions.insert(
                    s.token,
                    SessionEntry {
                        owner_key: s.owner_key,
                        entity_id: s.entity_id,
                        password_ok: s.password_ok,
                        created_at: s.created_at,
                    },
                );
            }
        }
        let persisted_metrics = db
            .load_metric_samples_since(started_at - METRICS_RETENTION_SECS)
            .unwrap_or_default();
        let mut initial_archive =
            VecDeque::with_capacity(METRICS_ARCHIVE_CAP.min(persisted_metrics.len() + 1));
        let mut initial_metrics = VecDeque::with_capacity(METRICS_HI_RES_CAP);
        for s in persisted_metrics {
            if initial_archive.len() >= METRICS_ARCHIVE_CAP {
                initial_archive.pop_front();
            }
            initial_archive.push_back(s.clone());
            if s.ts >= started_at - 3_600.0 {
                if initial_metrics.len() >= METRICS_HI_RES_CAP - 1 {
                    initial_metrics.pop_front();
                }
                initial_metrics.push_back(s);
            }
        }
        let initial_sample = MetricSample {
            ts: started_at,
            online: 0,
            sessions: initial_sessions.len(),
            resting: 0,
            bans: db.list_active_bans(started_at).map_or(0, |b| b.len()),
            events_1m: 1,
        };
        initial_metrics.push_back(initial_sample.clone());
        if initial_archive.len() >= METRICS_ARCHIVE_CAP {
            initial_archive.pop_front();
        }
        initial_archive.push_back(initial_sample.clone());
        let _ = db.insert_metric_sample(&initial_sample);
        let bot_manager = Arc::new(crate::bots::BotManager::new(
            config.max_bots,
            config.bot_hibernate,
        ));
        Ok(Self {
            config: Arc::new(config),
            db: Arc::new(db),
            terrains: Arc::new(terrains),
            catalog: Arc::new(catalog),
            event_override: Arc::new(RwLock::new(EventOverride::Auto)),
            sessions: Arc::new(RwLock::new(initial_sessions)),
            temp_characters: Arc::new(RwLock::new(HashMap::new())),
            live_clients: Arc::new(RwLock::new(HashMap::new())),
            removed_naturals: Arc::new(RwLock::new(HashMap::new())),
            natural_stocks: Arc::new(RwLock::new(HashMap::new())),
            animals: Arc::new(RwLock::new(HashMap::new())),
            seeded_animal_regions: Arc::new(RwLock::new(HashSet::new())),
            seeded_poi_regions: Arc::new(RwLock::new(HashSet::new())),
            directory_servers: Arc::new(RwLock::new(HashMap::new())),
            market_index_reports: Arc::new(RwLock::new(HashMap::new())),
            gameplay: Arc::new(RwLock::new(crate::gameplay::GameplayWorldState::default())),
            metrics_history: Arc::new(RwLock::new(initial_metrics)),
            metrics_archive: Arc::new(RwLock::new(initial_archive)),
            metrics_archive_writes: Arc::new(AtomicU64::new(1)),
            self_exe_sha256,
            assets_digest,
            attestation_release_id,
            ca_allowlist: Arc::new(RwLock::new(loaded_allowlist)),
            ca_challenges: Arc::new(crate::attestation::CaChallengeStore::default()),
            bot_manager,
            started_at,
            game_tcp_port,
        })
    }

    pub async fn sample_metrics(&self) {
        let now = Self::now_unix_secs();
        let (online, resting) = {
            let live = self.live_clients.read().await;
            let rest = live.values().filter(|c| c.is_resting).count();
            (live.len(), rest)
        };
        let sessions = self.sessions.read().await.len();
        let bans = self.db.count_active_bans(now).unwrap_or(0);
        let events_1m = self.db.count_audit_logs_since(now - 60.0).unwrap_or(0);
        let sample = MetricSample {
            ts: now,
            online,
            sessions,
            resting,
            bans,
            events_1m,
        };
        let maybe_rollup = {
            let mut hist = self.metrics_history.write().await;
            if let Some(last) = hist.back() {
                if now >= last.ts && now - last.ts < 0.85 {
                    return;
                }
            }
            hist.push_back(sample.clone());
            while hist.len() > METRICS_HI_RES_CAP {
                hist.pop_front();
            }
            let mut arch = self.metrics_archive.write().await;
            let last_arch_ts = arch.back().map(|s| s.ts).unwrap_or(f64::NEG_INFINITY);
            if now - last_arch_ts >= METRICS_ARCHIVE_INTERVAL_SECS {
                let mut rollup = sample;
                for s in hist.iter().rev() {
                    if s.ts <= last_arch_ts {
                        break;
                    }
                    rollup.online = rollup.online.max(s.online);
                    rollup.sessions = rollup.sessions.max(s.sessions);
                    rollup.resting = rollup.resting.max(s.resting);
                    rollup.bans = rollup.bans.max(s.bans);
                    rollup.events_1m = rollup.events_1m.max(s.events_1m);
                }
                arch.push_back(rollup.clone());
                while arch.len() > METRICS_ARCHIVE_CAP {
                    arch.pop_front();
                }
                Some(rollup)
            } else {
                None
            }
        };
        if let Some(rollup) = maybe_rollup {
            let db = self.db.clone();
            let prune = self
                .metrics_archive_writes
                .fetch_add(1, Ordering::Relaxed)
                .is_multiple_of(60);
            let _ = tokio::task::spawn_blocking(move || {
                let _ = db.insert_metric_sample(&rollup);
                if prune {
                    let _ = db.prune_metric_samples_before(rollup.ts - METRICS_RETENTION_SECS);
                }
            })
            .await;
        }
    }

    pub async fn query_metrics(
        &self,
        from: f64,
        to: f64,
        max_points: usize,
    ) -> (Vec<MetricSample>, f64, usize) {
        let max_points = max_points.max(2);
        let (merged, raw_count) = {
            let hist = self.metrics_history.read().await;
            let arch = self.metrics_archive.read().await;
            let hi_res_oldest = hist.front().map(|s| s.ts).unwrap_or(f64::INFINITY);
            let mut out = Vec::new();
            for s in arch.iter() {
                if s.ts >= from && s.ts <= to && s.ts < hi_res_oldest {
                    out.push(s.clone());
                }
            }
            for s in hist.iter() {
                if s.ts >= from && s.ts <= to {
                    out.push(s.clone());
                }
            }
            out.sort_by(|a, b| a.ts.total_cmp(&b.ts));
            let count = out.len();
            (out, count)
        };

        if merged.len() <= max_points {
            let mut deltas: Vec<f64> = merged
                .windows(2)
                .filter_map(|w| {
                    let d = w[1].ts - w[0].ts;
                    (d > 0.05 && d.is_finite()).then_some(d)
                })
                .collect();
            let step_secs = if deltas.is_empty() {
                2.0
            } else {
                deltas.sort_by(|a, b| a.total_cmp(b));
                let med = deltas[deltas.len() / 2];
                (med * 10.0).round() / 10.0
            };
            return (merged, step_secs.max(1.0), raw_count);
        }

        let span = (to - from).max(1.0);
        let bucket_secs = (span / max_points as f64).max(1.0);
        let mut buckets: BTreeMap<usize, MetricSample> = BTreeMap::new();
        for s in merged {
            let idx = ((s.ts - from) / bucket_secs).floor().max(0.0) as usize;
            buckets
                .entry(idx)
                .and_modify(|acc| {
                    if s.ts > acc.ts {
                        acc.ts = s.ts;
                    }
                    acc.online = acc.online.max(s.online);
                    acc.sessions = acc.sessions.max(s.sessions);
                    acc.resting = acc.resting.max(s.resting);
                    acc.bans = acc.bans.max(s.bans);
                    acc.events_1m = acc.events_1m.max(s.events_1m);
                })
                .or_insert(s);
        }
        let downsampled: Vec<MetricSample> = buckets.into_values().collect();
        (downsampled, (bucket_secs * 10.0).round() / 10.0, raw_count)
    }

    pub fn now_unix_secs() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }

    pub fn effective_join_password(&self) -> Option<String> {
        if let Ok(Some(saved)) = self.db.get_setting("join_password") {
            let trimmed = saved.trim().to_string();
            return if trimmed.is_empty() { None } else { Some(trimmed) };
        }
        self.config
            .join_password
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    }

    pub fn effective_server_name(&self) -> String {
        if let Ok(Some(saved)) = self.db.get_setting("server_name") {
            let trimmed = saved.trim().to_string();
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
        self.config.server_name.clone()
    }

    pub fn effective_notice(&self) -> String {
        if let Ok(Some(saved)) = self.db.get_setting("notice") {
            return saved;
        }
        self.config.notice_text.clone()
    }

    pub fn verify_join_password(&self, provided: Option<&str>) -> bool {
        let Some(expected) = self.effective_join_password() else {
            return true;
        };
        let Some(given) = provided.map(str::trim) else {
            return false;
        };
        // Hash both sides to fixed 32-byte digests so constant-time comparison never leaks length.
        let a = sha256(expected.as_bytes());
        let b = sha256(given.as_bytes());
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

    pub fn is_admin_owner(&self, owner_key: &str) -> bool {
        let Some(needle) = canonical_account_id(owner_key) else {
            return false;
        };
        self.config.admin_keys.iter().any(|k| {
            canonical_account_id(k)
                .is_some_and(|canon_k| canon_k.eq_ignore_ascii_case(&needle))
        })
    }

    pub async fn kick_by_entity(&self, entity_id: &str) -> bool {
        let client = self.live_clients.read().await.get(entity_id).cloned();
        if let Some(c) = client {
            if let Some(ktx) = &c.kick_tx {
                let _ = ktx.send(true);
            }
            return true;
        }
        false
    }

    pub async fn kick_by_owner(&self, owner_key: &str) -> usize {
        let targets: Vec<LiveClient> = self
            .live_clients
            .read()
            .await
            .values()
            .filter(|c| c.owner_key.eq_ignore_ascii_case(owner_key))
            .cloned()
            .collect();
        let n = targets.len();
        for c in targets {
            if let Some(ktx) = &c.kick_tx {
                let _ = ktx.send(true);
            }
        }
        n
    }

    pub async fn kick_by_ip(&self, ip_pattern: &str) -> usize {
        let targets: Vec<LiveClient> = self
            .live_clients
            .read()
            .await
            .values()
            .filter(|c| crate::db::ip_matches_pattern(&c.peer_ip, ip_pattern))
            .cloned()
            .collect();
        let n = targets.len();
        for c in targets {
            if let Some(ktx) = &c.kick_tx {
                let _ = ktx.send(true);
            }
        }
        n
    }

    pub async fn upsert_directory_server(&self, entry: DirectoryServerEntry) {
        self.directory_servers
            .write()
            .await
            .insert(entry.server_id.clone(), entry);
    }

    pub async fn remove_directory_server(&self, server_id: &str) -> bool {
        self.directory_servers
            .write()
            .await
            .remove(server_id)
            .is_some()
    }

    pub async fn replace_upstream_directory_servers(&self, entries: Vec<DirectoryServerEntry>) {
        let mut map = self.directory_servers.write().await;
        map.retain(|k, _| !k.starts_with("upstream:"));
        for entry in entries {
            map.insert(entry.server_id.clone(), entry);
        }
    }

    pub fn is_official_gateway(&self, gateway: &str) -> bool {
        let norm = gateway.trim().trim_end_matches('/');
        self.config
            .ca_official_gateways
            .iter()
            .any(|g| g.trim().trim_end_matches('/').eq_ignore_ascii_case(norm))
    }

    /// Returns playable servers: Official servers ALWAYS first (in `/servers.json` order),
    /// followed by live federated/approved community servers that sent a heartbeat within 90s.
    /// In `ServerRole::CaOnly`, `"self"` is omitted because the dedicated CA does not host a game world.
    pub async fn list_live_directory_servers(
        &self,
        self_gateway: &str,
        now: f64,
    ) -> Vec<DirectoryServerEntry> {
        const TTL_SECS: f64 = 90.0;
        let online_self = self.live_clients.read().await.len();
        let norm_self = self_gateway.trim_end_matches('/').to_string();

        let mut list = Vec::new();
        if self.config.role.serves_game() {
            list.push(DirectoryServerEntry {
                server_id: "self".to_string(),
                name: self.effective_server_name(),
                gateway: norm_self.clone(),
                region: self.config.region_tag.clone(),
                online_players: online_self,
                max_players: self.config.max_players,
                password_required: self.effective_join_password().is_some(),
                pvp_enabled: false,
                verified: Some(true),
                official: self.is_official_gateway(&norm_self),
                version: SERVER_VERSION.to_string(),
                last_seen_at: now,
            });
        }

        let mut map = self.directory_servers.write().await;
        map.retain(|_, v| now - v.last_seen_at <= TTL_SECS);
        let mut remotes: Vec<DirectoryServerEntry> = map
            .values()
            .filter(|e| {
                !self.config.role.serves_game()
                    || !e.gateway.trim_end_matches('/').eq_ignore_ascii_case(&norm_self)
            })
            .cloned()
            .map(|mut e| {
                if self.is_official_gateway(&e.gateway) {
                    e.official = true;
                }
                e
            })
            .collect();
        // Official servers ALWAYS first, then online players desc, then name asc
        remotes.sort_by(|a, b| {
            b.official
                .cmp(&a.official)
                .then_with(|| b.online_players.cmp(&a.online_players))
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
        list.extend(remotes);
        list
    }

    pub async fn prune_stale_sessions(&self) {
        let now = Self::now_unix_secs();
        let min_session_ts = now - SESSION_TTL_SECS;
        let min_temp_ts = now - TEMP_CHAR_TTL_SECS;
        self.sessions
            .write()
            .await
            .retain(|_, s| s.created_at >= min_session_ts);
        let active_entities: HashSet<String> = self
            .sessions
            .read()
            .await
            .values()
            .map(|s| s.entity_id.clone())
            .collect();
        self.temp_characters.write().await.retain(|eid, ch| {
            ch.created_at >= min_temp_ts || active_entities.contains(eid)
        });
        let _ = self.db.prune_expired_sessions(min_session_ts);
    }

    pub async fn get_valid_session(&self, token: &str) -> Option<SessionEntry> {
        let now = Self::now_unix_secs();
        let entry = self.sessions.read().await.get(token).cloned()?;
        if entry.created_at + SESSION_TTL_SECS < now {
            self.sessions.write().await.remove(token);
            let _ = self.db.delete_session(token);
            return None;
        }
        Some(entry)
    }

    pub async fn issue_session(&self, owner_key: &str) -> (String, String) {
        self.issue_session_with_auth(owner_key, true).await
    }

    pub async fn issue_session_with_auth(
        &self,
        owner_key: &str,
        password_ok: bool,
    ) -> (String, String) {
        let now = Self::now_unix_secs();
        self.prune_stale_sessions().await;
        let existing = self.db.list_by_owner(owner_key).unwrap_or_default();
        let entity_id = if let Some(first) = existing.first() {
            first.entity_id.clone()
        } else {
            let id = Uuid::new_v4().to_string();
            let short = id[..8].to_string();
            let temp = CharacterRecord {
                entity_id: id.clone(),
                owner_key: owner_key.to_string(),
                name: short,
                job: 0,
                level: 1,
                region_id: DEFAULT_REGION_CODE.to_string(),
                terrain_id: DEFAULT_TERRAIN_ID.to_string(),
                pos_x: 63.0,
                pos_y: 71.0,
                disconnected_at: 0.0,
                created_at: now,
                gender: "male".to_string(),
                model_info: String::new(),
                exp: 0,
                untrained_count: 0,
                life: 100.0,
                stamina: 100.0,
                energy: 100.0,
                fatigue: 0.0,
            };
            self.temp_characters.write().await.insert(id.clone(), temp);
            id
        };

        let token = Uuid::new_v4().simple().to_string();
        let entry = SessionEntry {
            owner_key: owner_key.to_string(),
            entity_id: entity_id.clone(),
            password_ok,
            created_at: now,
        };
        self.sessions.write().await.insert(token.clone(), entry);
        let _ = self
            .db
            .upsert_session(&token, owner_key, &entity_id, password_ok, now);
        (entity_id, token)
    }

    pub async fn resolve_character(&self, entity_id: &str) -> Option<CharacterRecord> {
        if let Ok(Some(rec)) = self.db.get_by_entity_id(entity_id) {
            return Some(rec);
        }
        self.temp_characters.read().await.get(entity_id).cloned()
    }

    pub async fn bind_session_to_entity(&self, token: &str, entity_id: &str) -> bool {
        let Some(entry) = self.get_valid_session(token).await else {
            return false;
        };
        let Some(ch) = self.resolve_character(entity_id).await else {
            return false;
        };
        if !ch.owner_key.eq_ignore_ascii_case(&entry.owner_key) {
            return false;
        }
        let updated = {
            let mut sessions = self.sessions.write().await;
            if let Some(s) = sessions.get_mut(token) {
                s.entity_id = entity_id.to_string();
                true
            } else {
                false
            }
        };
        if updated {
            let _ = self.db.update_session_entity(token, entity_id);
        }
        updated
    }

    pub async fn broadcast_region_except(
        &self,
        region_id: &str,
        skip_entity_id: &str,
        frame: &[u8],
    ) {
        let live = self.live_clients.read().await;
        for (eid, client) in live.iter() {
            if eid != skip_entity_id && client.region_id == region_id {
                let _ = client.tx.try_send(frame.to_vec());
            }
        }
    }

    pub async fn broadcast_region_all(&self, region_id: &str, frame: &[u8]) {
        let live = self.live_clients.read().await;
        for client in live.values() {
            if client.region_id == region_id {
                let _ = client.tx.try_send(frame.to_vec());
            }
        }
    }

    /// Snapshots all live connected players (releasing the lock before SQLite I/O)
    /// and flushes their position, survival vitals, and disconnect timestamp on shutdown.
    pub async fn flush_all_live_clients(&self) -> usize {
        let now = Self::now_unix_secs();
        let snapshot: Vec<(String, f32, f32, f32, f32, f32, f32)> = {
            let live = self.live_clients.read().await;
            live.iter()
                .map(|(eid, c)| {
                    (
                        eid.clone(),
                        c.pos_x,
                        c.pos_y,
                        c.life,
                        c.current_stamina(now),
                        c.energy,
                        c.fatigue,
                    )
                })
                .collect()
        };
        let count = snapshot.len();
        for (eid, px, py, life, stamina, energy, fatigue) in snapshot {
            let _ = self
                .db
                .flush_character_vitals(&eid, px, py, life, stamina, energy, fatigue, now);
        }
        count
    }

    pub async fn removed_naturals_snapshot(&self, region_id: &str) -> HashSet<(u16, u16)> {
        if let Some(existing) = self.removed_naturals.read().await.get(region_id) {
            return existing.clone();
        }
        let loaded: HashSet<(u16, u16)> = self
            .db
            .list_removed_naturals(region_id)
            .unwrap_or_default()
            .into_iter()
            .collect();
        let mut map = self.removed_naturals.write().await;
        map.entry(region_id.to_string())
            .or_insert_with(|| loaded.clone())
            .clone()
    }

    /// Atomically reserves/removes a natural tile for a region. Returns `true` if newly removed,
    /// `false` if already depleted.
    pub async fn reserve_and_remove_natural(&self, region_id: &str, tile: (u16, u16)) -> bool {
        let _ = self.removed_naturals_snapshot(region_id).await;
        let inserted = {
            let mut map = self.removed_naturals.write().await;
            map.entry(region_id.to_string()).or_default().insert(tile)
        };
        if inserted {
            let _ = self.db.mark_natural_removed(region_id, tile.0, tile.1);
        }
        inserted
    }

    /// Returns the remaining per-generator resource stock for a natural tile without mutating
    /// `natural_stocks` on read-only touch/inspect calls (prevents unbounded map growth).
    pub async fn peek_natural_stock(
        &self,
        region_id: &str,
        tile: (u16, u16),
        spec: &NaturalSpec,
    ) -> HashMap<String, i32> {
        let key = (region_id.to_string(), tile.0, tile.1);
        if let Some(existing) = self.natural_stocks.read().await.get(&key) {
            return existing.clone();
        }
        let mut stock = HashMap::new();
        for g in &spec.generators {
            stock.insert(g.id.clone(), g.amount.max(1));
        }
        stock
    }

    /// Returns the remaining per-generator resource stock for a natural tile (initializing from
    /// `NaturalSpec` on first touch so trees/bushes/rocks yield ALL their logs, branches, leaves, etc.).
    pub async fn get_or_init_natural_stock(
        &self,
        region_id: &str,
        tile: (u16, u16),
        spec: &NaturalSpec,
    ) -> HashMap<String, i32> {
        self.peek_natural_stock(region_id, tile, spec).await
    }

    /// Atomically decrements a single unit from `generator_id` on a natural tile.
    /// Returns `Some((remaining_in_generator, tile_fully_depleted))` or `None` if already depleted.
    pub async fn consume_natural_generator(
        &self,
        region_id: &str,
        tile: (u16, u16),
        spec: &NaturalSpec,
        generator_id: &str,
    ) -> Option<(i32, bool)> {
        self.consume_natural_generator_inner(region_id, tile, spec, generator_id, true)
            .await
    }

    /// Variant for permanent POI landmarks (such as Dormant Craters): depletes in-memory stock
    /// without marking the tile removed from the terrain or deleting the landmark artifact.
    pub async fn consume_crater_generator(
        &self,
        region_id: &str,
        tile: (u16, u16),
        spec: &NaturalSpec,
        generator_id: &str,
    ) -> Option<(i32, bool)> {
        self.consume_natural_generator_inner(region_id, tile, spec, generator_id, false)
            .await
    }

    async fn consume_natural_generator_inner(
        &self,
        region_id: &str,
        tile: (u16, u16),
        spec: &NaturalSpec,
        generator_id: &str,
        persist_removal: bool,
    ) -> Option<(i32, bool)> {
        if persist_removal {
            let _ = self.removed_naturals_snapshot(region_id).await;
        }
        let key = (region_id.to_string(), tile.0, tile.1);
        // Hold `removed_naturals` and `natural_stocks` together across check+decrement+removal
        // so two concurrent gathers cannot double-consume or re-seed a just-depleted tile.
        let (gen_left, fully_depleted, newly_removed) = {
            let mut removed_map = self.removed_naturals.write().await;
            let removed_set = removed_map.entry(region_id.to_string()).or_default();
            if persist_removal && removed_set.contains(&tile) {
                return None;
            }
            let mut stocks = self.natural_stocks.write().await;
            let entry = stocks.entry(key.clone()).or_insert_with(|| {
                spec.generators
                    .iter()
                    .map(|g| (g.id.clone(), g.amount.max(1)))
                    .collect()
            });
            let target_key = if generator_id.is_empty() {
                entry
                    .iter()
                    .find(|(_, &v)| v > 0)
                    .map(|(k, _)| k.clone())?
            } else if entry.get(generator_id).copied().unwrap_or(0) > 0 {
                generator_id.to_string()
            } else {
                return None;
            };
            let rem = entry.get_mut(&target_key)?;
            if *rem <= 0 {
                return None;
            }
            *rem -= 1;
            let gen_left = *rem;
            let total_left: i32 = entry.values().copied().filter(|&v| v > 0).sum();
            let depleted = total_left <= 0;
            let newly_removed = if depleted && persist_removal {
                stocks.remove(&key);
                removed_set.insert(tile)
            } else {
                false
            };
            (gen_left, depleted, newly_removed)
        };
        if newly_removed {
            let _ = self.db.mark_natural_removed(region_id, tile.0, tile.1);
        }
        Some((gen_left, fully_depleted))
    }

    /// Builds a full-color Durango `CharacterAppearance` from the player's persisted gender,
    /// `model_info` JSON, and currently equipped body clothing so characters never render black/gray.
    pub fn build_character_appearance(&self, ch: &CharacterRecord) -> CharacterAppearance {
        let is_male = !ch.gender.eq_ignore_ascii_case("female");
        let mut app = CharacterAppearance::default_for_gender(is_male);

        // Apply saved model_info customization from Character Creation
        if !ch.model_info.trim().is_empty() {
            if let Ok(v) = serde_json::from_str::<Value>(&ch.model_info) {
                if let Some(h) = v["hair"].as_str().filter(|s| !s.is_empty()) {
                    app.hair = h.to_string();
                }
                if let Some(arr) = v["body_color"].as_array() {
                    for (i, c) in arr.iter().take(3).enumerate() {
                        if let Some(s) = c.as_str().filter(|s| !s.is_empty()) {
                            app.body_color[i] = s.trim_start_matches('#').to_string();
                        }
                    }
                }
                if let Some(arr) = v["head_color"].as_array() {
                    for (i, c) in arr.iter().take(3).enumerate() {
                        if let Some(s) = c.as_str().filter(|s| !s.is_empty()) {
                            app.head_color[i] = s.trim_start_matches('#').to_string();
                        }
                    }
                }
                if let Some(s) = v["skin_color"].as_str().filter(|s| !s.is_empty()) {
                    app.skin_color = s.trim_start_matches('#').to_string();
                }
                if let Some(s) = v["hair_color"].as_str().filter(|s| !s.is_empty()) {
                    app.hair_color = s.trim_start_matches('#').to_string();
                }
                if let Some(s) = v["eye_color"].as_str().filter(|s| !s.is_empty()) {
                    app.eye_color = s.trim_start_matches('#').to_string();
                }
                if let Some(s) = v["lip_color"].as_str().filter(|s| !s.is_empty()) {
                    app.lip_color = s.trim_start_matches('#').to_string();
                }
                if let Some(p) = v["portrait"].as_i64() {
                    app.portrait = p as i32;
                }
                if let Some(p) = v["portrait_bg"].as_i64() {
                    app.portrait_bg = p as i32;
                }
                if let Some(s) = v["portrait_bg_color"].as_str().filter(|s| !s.is_empty()) {
                    app.portrait_bg_color = Some(s.trim_start_matches('#').to_string());
                }
                if let Some(s) = v["beard"].as_str().filter(|s| !s.is_empty()) {
                    app.beard = Some(s.to_string());
                }
                if let Some(vt) = v["voice_type"].as_i64() {
                    app.voice_type = vt as i32;
                }
                if let Some(bs) = v["body_size"].as_f64() {
                    app.body_size = (bs as f32).clamp(0.0, 1.0);
                }
            }
        }

        // Resolve equipped body clothing, headwear & weapon framework/model for 3D rendering
        let equipped = self.db.list_equipped(&ch.entity_id).unwrap_or_default();
        let items = self.db.list_items(&ch.entity_id).unwrap_or_default();
        if let Some((_, body_item_id)) = equipped
            .iter()
            .find(|(s, _)| s.eq_ignore_ascii_case("body") || s.eq_ignore_ascii_case("hoody"))
        {
            if let Some(item) = items.iter().find(|it| &it.item_id == body_item_id) {
                if let Some(path) = self
                    .catalog
                    .armor_model_for(&item.prototype_id, item.level, is_male)
                    .or_else(|| clothes_prototype_to_fbx(&item.prototype_id, is_male))
                {
                    app.body = path;
                }
                if item.prototype_id != "clothes_jobless" {
                    app.body_color = self.catalog.item_colors_for(&item.prototype_id);
                }
            }
        }
        if let Some((_, head_item_id)) = equipped.iter().find(|(s, _)| s.eq_ignore_ascii_case("head")) {
            if let Some(item) = items.iter().find(|it| &it.item_id == head_item_id) {
                if let Some(path) = self
                    .catalog
                    .armor_model_for(&item.prototype_id, item.level, is_male)
                {
                    app.head = Some(path);
                }
                app.head_color = self.catalog.item_colors_for(&item.prototype_id);
            }
        }
        if let Some((_, weapon_item_id)) = equipped.iter().find(|(s, _)| {
            s.eq_ignore_ascii_case("main")
                || s.eq_ignore_ascii_case("both")
                || s.eq_ignore_ascii_case("weapon")
        }) {
            if let Some(item) = items.iter().find(|it| &it.item_id == weapon_item_id) {
                app.equip = self.catalog.weapon_model_for(&item.prototype_id, item.level);
                app.equip_color = Some(self.catalog.item_colors_for(&item.prototype_id));
                app.weapon_framework = self
                    .catalog
                    .weapon_framework_for(&item.prototype_id, item.level);
                let (proj, proj_speed) = self
                    .catalog
                    .weapon_projectile_for(&item.prototype_id, item.level);
                app.weapon_projectile = proj;
                app.weapon_projectile_speed = proj_speed;
            }
        }
        app
    }

    pub async fn ensure_region_pois(&self, region_id: &str, terrain: &LoadedTerrain) {
        if self.seeded_poi_regions.read().await.contains(region_id) {
            return;
        }
        let existing = self.db.list_artifacts_in_region(region_id).unwrap_or_default();
        let existing_ids: HashSet<String> = existing.into_iter().map(|a| a.entity_id).collect();
        let now = Self::now_unix_secs();

        let poi_specs: [(&str, u16, &str, u16, u16, &[(u16, u16)]); 4] = [
            ("port", 7001, "dock", 3, 3, &terrain.pois.port_points),
            ("warphole", 9450, "neutral_warphole", 6, 6, &terrain.pois.warpholes),
            ("rift", 6282, "warp_accelerator", 2, 2, &terrain.pois.rifts),
            ("crater", 7037, "crack_01", 4, 4, &terrain.pois.craters),
        ];

        for (kind, entity_type, bp_id, default_sx, default_sy, coords) in poi_specs {
            let (sx, sy, height) = self
                .catalog
                .resolve_artifact_type(entity_type)
                .map(|s| (s.size_x, s.size_y, s.height))
                .unwrap_or((default_sx, default_sy, 1));
            for &(tx, ty) in coords {
                let eid = format!("poi-{kind}-{region_id}-{tx}-{ty}");
                if existing_ids.contains(&eid) {
                    continue;
                }
                let rec = ArtifactRecord {
                    entity_id: eid,
                    region_id: region_id.to_string(),
                    entity_type,
                    blueprint_id: bp_id.to_string(),
                    tile_x: tx,
                    tile_y: ty,
                    size_x: sx,
                    size_y: sy,
                    height,
                    rotation: 0,
                    building_state: durango_wire::BUILDING_STATE_COMPLETED,
                    founder_entity_id: "system".to_string(),
                    level: 1,
                    created_at: now,
                    durability: 100.0,
                    max_durability: 100.0,
                    last_decay_at: now,
                    gate_opened: false,
                    is_lit: false,
                    materials_json: "{}".to_string(),
                };
                let _ = self.db.upsert_artifact(&rec);
            }
        }

        // Spawn authentic Durango Communication Center Camp structures around every Warphole POI
        let camp_offsets: [(&str, u16, &str, u16, u16, i32, i32, bool); 4] = [
            ("comm_center", 9100, "camp_radio_station", 6, 6, 7, 0, false),
            ("camp_fire", 9104, "camp_square_fire", 1, 1, 3, 7, true),
            ("camp_warehouse", 9103, "camp_warehouse", 3, 4, -5, 0, false),
            ("camp_board", 9102, "camp_board", 3, 4, 7, 7, false),
        ];
        for &(tx, ty) in &terrain.pois.warpholes {
            for (kind, entity_type, bp_id, default_sx, default_sy, dx, dy, lit) in camp_offsets {
                let ox_i = i32::from(tx) + dx;
                let oy_i = i32::from(ty) + dy;
                if ox_i < 1
                    || oy_i < 1
                    || ox_i >= terrain.width as i32 - 1
                    || oy_i >= terrain.height as i32 - 1
                {
                    continue;
                }
                let (ox, oy) = (ox_i as u16, oy_i as u16);
                if !terrain.is_dry_land(ox, oy) {
                    continue;
                }
                let eid = format!("poi-{kind}-{region_id}-{ox}-{oy}");
                if existing_ids.contains(&eid) {
                    continue;
                }
                let (sx, sy, height) = self
                    .catalog
                    .resolve_artifact_type(entity_type)
                    .map(|s| (s.size_x, s.size_y, s.height))
                    .unwrap_or((default_sx, default_sy, 1));
                let rec = ArtifactRecord {
                    entity_id: eid,
                    region_id: region_id.to_string(),
                    entity_type,
                    blueprint_id: bp_id.to_string(),
                    tile_x: ox,
                    tile_y: oy,
                    size_x: sx,
                    size_y: sy,
                    height,
                    rotation: 0,
                    building_state: durango_wire::BUILDING_STATE_COMPLETED,
                    founder_entity_id: "system".to_string(),
                    level: 1,
                    created_at: now,
                    durability: 100.0,
                    max_durability: 100.0,
                    last_decay_at: now,
                    gate_opened: false,
                    is_lit: lit,
                    materials_json: "{}".to_string(),
                };
                let _ = self.db.upsert_artifact(&rec);
            }
        }

        // Seed story POIs & Warp Accelerators deterministically:
        // 1) Personal islands get a K Contact Radio Beacon near entry inland dry land
        // 2) Unstable islands with empty rifts get 1 Warp Accelerator (`6282`) on dry land for Sunset Ch.2
        // 3) `unstable-tropical-story-ch1` gets 3 Fallen Survivor rescue markers (`11226..11228`)
        let is_personal = lookup_region_template(region_id)
            .map(|m| m.role == durango_wire::RegionRole::Personal)
            .unwrap_or_else(|| region_id.starts_with("tamed-") || region_id.starts_with("pe"));
        let is_risky = lookup_region_template(region_id)
            .map(|m| m.role == durango_wire::RegionRole::Risky)
            .unwrap_or_else(|| region_id.starts_with("unstable-") || region_id.starts_with("ri") || region_id.starts_with("sn") || region_id.starts_with("ra") || region_id.starts_with("ua"));

        let mut extra_artifacts: Vec<(String, u16, &str, u16, u16)> = Vec::new();
        if is_personal {
            let (kx, ky) = terrain.find_nearest_dry_tile(
                (
                    (terrain.entry_tile.0 + 4).min(terrain.width as u16 - 4),
                    (terrain.entry_tile.1 + 4).min(terrain.height as u16 - 4),
                ),
                20,
            );
            extra_artifacts.push((
                format!("poi-kcontact-{region_id}-{kx}-{ky}"),
                6352,
                "k_contact_radio",
                kx,
                ky,
            ));
        }
        if is_risky && terrain.pois.rifts.is_empty() {
            let anchor = terrain
                .pois
                .warpholes
                .first()
                .copied()
                .unwrap_or(((terrain.width / 2) as u16, (terrain.height / 2) as u16));
            let (rx, ry) = terrain.find_nearest_dry_tile(
                (
                    (anchor.0 + 10).min(terrain.width as u16 - 4),
                    (anchor.1 + 4).min(terrain.height as u16 - 4),
                ),
                24,
            );
            if terrain.is_dry_land(rx, ry) {
                extra_artifacts.push((
                    format!("poi-warpacc-{region_id}-{rx}-{ry}"),
                    6282,
                    "warp_accelerator",
                    rx,
                    ry,
                ));
            }
        }
        if region_id == "unstable-tropical-story-ch1" || region_id == "unstable-tropical-lv18-01" {
            for (idx, (dx, dy)) in [(6u16, 4u16), (12, 8), (18, 12)].into_iter().enumerate() {
                let (sx, sy) = terrain.find_nearest_dry_tile(
                    (
                        (terrain.entry_tile.0 + dx).min(terrain.width as u16 - 4),
                        (terrain.entry_tile.1 + dy).min(terrain.height as u16 - 4),
                    ),
                    20,
                );
                let et = 11226 + (idx as u16 % 3);
                extra_artifacts.push((
                    format!("poi-survivor-{region_id}-{idx}"),
                    et,
                    "fallen_survivor",
                    sx,
                    sy,
                ));
            }
        }

        for (eid, entity_type, bp_id, tx, ty) in extra_artifacts {
            if existing_ids.contains(&eid) {
                continue;
            }
            let (sx, sy, height) = self
                .catalog
                .resolve_artifact_type(entity_type)
                .map(|s| (s.size_x, s.size_y, s.height))
                .unwrap_or((2, 2, 1));
            let rec = ArtifactRecord {
                entity_id: eid,
                region_id: region_id.to_string(),
                entity_type,
                blueprint_id: bp_id.to_string(),
                tile_x: tx,
                tile_y: ty,
                size_x: sx,
                size_y: sy,
                height,
                rotation: 0,
                building_state: durango_wire::BUILDING_STATE_COMPLETED,
                founder_entity_id: "system".to_string(),
                level: 1,
                created_at: now,
                durability: 100.0,
                max_durability: 100.0,
                last_decay_at: now,
                gate_opened: false,
                is_lit: false,
                materials_json: "{}".to_string(),
            };
            let _ = self.db.upsert_artifact(&rec);
        }

        self.seeded_poi_regions
            .write()
            .await
            .insert(region_id.to_string());
    }

    pub fn region_ecology(region_id: &str) -> (i32, &'static str, bool) {
        let (role_slug, _, parsed_lv, biome_slug, _, _) = parse_region_parts(region_id);
        let is_safe_tamed_island =
            role_slug == "tamed" || role_slug == "civilized" || role_slug == "starter";
        let island_lv = if let Some(meta) = lookup_region_template(region_id) {
            meta.level
        } else if is_safe_tamed_island {
            (parsed_lv as i32).clamp(10, 60)
        } else {
            (parsed_lv as i32).clamp(10, 60)
        };
        (island_lv, biome_slug, is_safe_tamed_island)
    }

    /// Computes a deterministic resource/generator level for a natural tile scaled to the island level.
    /// Permanent POIs (craters, warpholes) match `island_lv`; starter Tamed islands spread `1..=island_lv`
    /// and higher-level islands (`>= 15`) spread `(island_lv - 3)..=island_lv`.
    pub fn natural_level_for_tile(region_id: &str, tile: (u16, u16), entity_type: u16) -> i32 {
        let (island_lv, _, _) = Self::region_ecology(region_id);
        let max_lv = island_lv.clamp(1, 60);
        if matches!(entity_type, 15001 | 15002 | 15004 | 15005 | 15006) {
            return max_lv;
        }
        let hash = u32::from(tile.0)
            .wrapping_mul(73_856_093)
            ^ u32::from(tile.1).wrapping_mul(19_349_663)
            ^ u32::from(entity_type).wrapping_mul(83_492_791);
        if max_lv < 15 {
            1 + (hash % (max_lv as u32)) as i32
        } else {
            let min_lv = (max_lv - 3).max(1);
            let span = (max_lv - min_lv + 1) as u32;
            min_lv + (hash % span) as i32
        }
    }

    /// Maps an island's level and role to an Unstable Factor tier (`1..=10`), or `0` on safe Tamed islands.
    pub fn unstable_factor_for_level(level: i32, is_safe_tamed: bool) -> i32 {
        if is_safe_tamed {
            return 0;
        }
        match level.clamp(1, 80) {
            1..=15 => 1,
            16..=20 => 2,
            21..=25 => 3,
            26..=30 => 4,
            31..=35 => 5,
            36..=40 => 6,
            41..=45 => 7,
            46..=50 => 8,
            51..=55 => 9,
            _ => 10,
        }
    }

    /// Computes the floating-point `unstable_factor` multiplier (`1.0` on Tamed islands,
    /// `1.08..=1.80` on Unstable islands) used in Nexon `animal.json` HP/ATK formulas.
    pub fn unstable_stat_multiplier(region_id: &str, level: i32) -> f32 {
        let lower = region_id.to_ascii_lowercase();
        let is_tamed = lower.contains("tamed") || lower.starts_with("pe");
        let tier = Self::unstable_factor_for_level(level, is_tamed);
        1.0 + (tier as f32) * 0.08
    }

    pub async fn active_seasonal_events(
        &self,
        now: f64,
    ) -> HashSet<crate::catalog::SeasonalEvent> {
        let guard = self.event_override.read().await;
        match &*guard {
            EventOverride::Auto => crate::catalog::active_seasonal_events_at(now),
            EventOverride::Off => HashSet::new(),
            EventOverride::Forced(set) => set.clone(),
        }
    }

    fn build_live_animal(
        region_id: &str,
        id: String,
        spec: crate::catalog::AnimalSpec,
        tile_x: u16,
        tile_y: u16,
        level: i32,
        yaw: f32,
        next_wander_at: f64,
    ) -> LiveAnimal {
        let wx = f32::from(tile_x) * 200.0;
        let wy = f32::from(tile_y) * 200.0;
        let unstable_factor = ServerState::unstable_stat_multiplier(region_id, level);
        let (scaled_hp, scaled_atk) = spec.scaled_stats(level, unstable_factor);
        LiveAnimal {
            entity_id: id,
            region_id: region_id.to_string(),
            entity_type: spec.entity_type,
            name: spec.name,
            level,
            hp: scaled_hp,
            max_hp: scaled_hp,
            home_x: wx,
            home_y: wy,
            pos_x: wx,
            pos_y: wy,
            walk_from_x: wx,
            walk_from_y: wy,
            walk_start_at: 0.0,
            walk_end_at: 0.0,
            yaw,
            base_scale: spec.base_scale,
            size_level: spec.size_level,
            is_aggressive: spec.is_aggressive,
            attack_cooltime: spec.attack_cooltime,
            stand_motion: spec.stand_motion,
            move_motion: spec.move_motion,
            dead_motion: spec.dead_motion,
            battle_stand_motion: spec.battle_stand_motion,
            attack_motion: spec.attack_motion,
            attacks: spec.attacks,
            attack_damage: scaled_atk,
            next_wander_at,
            stop_walking_at: 0.0,
            stand_at: 0.0,
            threat_telegraph_until: 0.0,
            aggro_seen_at: 0.0,
            next_attack_at: 0.0,
            respawn_at: 0.0,
            is_alive: true,
            butchered: false,
            butcher_stock: HashMap::new(),
            enemy_id: None,
        }
    }

    pub async fn ensure_region_wildlife(&self, region_id: &str, entry_tile: (u16, u16)) {
        {
            if self.seeded_animal_regions.read().await.contains(region_id) {
                return;
            }
        }
        let mut seeded = self.seeded_animal_regions.write().await;
        if !seeded.insert(region_id.to_string()) {
            return;
        }
        let terrain = self.terrains.get_or_load(region_id).await;
        let now = Self::now_unix_secs();
        let active_events = self.active_seasonal_events(now).await;
        let mut animals = self.animals.write().await;
        let mut used_tiles: std::collections::HashSet<(u16, u16)> = std::collections::HashSet::new();

        // Time-seeded PRNG so real islands get varied, non-static dinosaur species & placements
        let mut rng_state: u64 = ((now * 1_000_000.0) as u64) ^ 0xA5A5_D1A0_2026_1123;
        let mut next_rand = || -> u64 {
            rng_state = rng_state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            rng_state >> 16
        };

        let max_tx = (terrain.width.saturating_sub(3) as i32).max(2);
        let max_ty = (terrain.height.saturating_sub(3) as i32).max(2);
        let harbor_radius: i32 = if terrain.width.min(terrain.height) >= 64 {
            14
        } else {
            4
        };
        let is_outside_harbor = |x: u16, y: u16| -> bool {
            let too_close_to = |(px, py): (u16, u16)| {
                let dx = i32::from(x) - i32::from(px);
                let dy = i32::from(y) - i32::from(py);
                dx * dx + dy * dy < harbor_radius * harbor_radius
            };
            if too_close_to(entry_tile) {
                return false;
            }
            !terrain.pois.port_points.iter().copied().any(too_close_to)
        };
        let find_dry_near_filtered = |base_x: u16,
                                      base_y: u16,
                                      jitter: i32,
                                      require_outside_harbor: bool,
                                      used: &mut HashSet<(u16, u16)>,
                                      rng: &mut dyn FnMut() -> u64|
         -> Option<(u16, u16)> {
            let ok_tile = |cx: u16, cy: u16, used_set: &HashSet<(u16, u16)>| -> bool {
                terrain.is_safe_inland_land(cx, cy)
                    && !used_set.contains(&(cx, cy))
                    && (!require_outside_harbor || is_outside_harbor(cx, cy))
            };
            if jitter > 0 {
                let span = (jitter * 2 + 1) as u64;
                for _ in 0..16 {
                    let ox = (rng() % span) as i32 - jitter;
                    let oy = (rng() % span) as i32 - jitter;
                    let cx = (i32::from(base_x) + ox).clamp(2, max_tx) as u16;
                    let cy = (i32::from(base_y) + oy).clamp(2, max_ty) as u16;
                    if ok_tile(cx, cy, used) {
                        used.insert((cx, cy));
                        return Some((cx, cy));
                    }
                }
            }
            if ok_tile(base_x, base_y, used) {
                used.insert((base_x, base_y));
                return Some((base_x, base_y));
            }
            for r in 1..=48i32 {
                for ox in -r..=r {
                    for oy in -r..=r {
                        if ox.abs() != r && oy.abs() != r {
                            continue;
                        }
                        let cx = (i32::from(base_x) + ox).clamp(2, max_tx) as u16;
                        let cy = (i32::from(base_y) + oy).clamp(2, max_ty) as u16;
                        if ok_tile(cx, cy, used) {
                            used.insert((cx, cy));
                            return Some((cx, cy));
                        }
                    }
                }
            }
            None
        };
        let find_dry_near = |base_x: u16,
                             base_y: u16,
                             jitter: i32,
                             used: &mut HashSet<(u16, u16)>,
                             rng: &mut dyn FnMut() -> u64|
         -> Option<(u16, u16)> {
            find_dry_near_filtered(base_x, base_y, jitter, false, used, rng)
        };

        // Build spawn plan:
        // - Headless/fallback terrains (no herds.yml): 3 deterministic nearby dinosaurs for unit tests
        // - Real islands with herds.yml: 6x6 sector-stratified island-wide wildlife outside the Harbor safe buffer
        let mut spawn_plan: Vec<(crate::catalog::AnimalSpec, u16, u16, i32)> = Vec::new();
        if terrain.herds.is_empty() {
            let defaults: [(u16, i16, i16, i32); 3] = [
                (2048, 4, 2, 2),
                (2051, 6, -1, 3),
                (2056, 3, 5, 4),
            ];
            for (et, dx, dy, level) in defaults {
                let spec = self.catalog.resolve_animal(et);
                let bx = (i32::from(entry_tile.0) + i32::from(dx)).clamp(2, max_tx) as u16;
                let by = (i32::from(entry_tile.1) + i32::from(dy)).clamp(2, max_ty) as u16;
                if let Some((tx, ty)) = find_dry_near(bx, by, 0, &mut used_tiles, &mut next_rand) {
                    spawn_plan.push((spec, tx, ty, level));
                }
            }
        } else {
            let (island_lv, biome_slug, is_safe_tamed_island) = Self::region_ecology(region_id);
            let pool = self.catalog.island_wildlife_pool_for(
                island_lv,
                biome_slug,
                is_safe_tamed_island,
                &active_events,
            );
            // Bucket verified inland dry-land herds.yml points across a 6x6 spatial grid outside Harbor safe zone
            let mut sectors: Vec<Vec<(u16, u16)>> = vec![Vec::new(); 36];
            let w_usize = terrain.width.max(1);
            let h_usize = terrain.height.max(1);
            let sector_idx = |x: u16, y: u16| -> usize {
                let sx = ((usize::from(x) * 6) / w_usize).min(5);
                let sy = ((usize::from(y) * 6) / h_usize).min(5);
                sy * 6 + sx
            };
            for &(hx, hy) in terrain.herds.land.iter().chain(terrain.herds.beach.iter()) {
                if terrain.is_safe_inland_land(hx, hy) && is_outside_harbor(hx, hy) {
                    sectors[sector_idx(hx, hy)].push((hx, hy));
                }
            }
            // Supplement any dry inland 6x6 sectors that lack herds.yml points so the whole island stays populated
            for sy in 0..6usize {
                for sx in 0..6usize {
                    let sidx = sy * 6 + sx;
                    if !sectors[sidx].is_empty() {
                        continue;
                    }
                    let x0 = ((sx * w_usize) / 6).max(2);
                    let x1 = (((sx + 1) * w_usize) / 6).min(max_tx as usize + 1);
                    let y0 = ((sy * h_usize) / 6).max(2);
                    let y1 = (((sy + 1) * h_usize) / 6).min(max_ty as usize + 1);
                    let step = ((x1.saturating_sub(x0)) / 4).max(3);
                    let mut y = y0;
                    while y < y1 && sectors[sidx].len() < 4 {
                        let mut x = x0;
                        while x < x1 && sectors[sidx].len() < 4 {
                            let ux = x as u16;
                            let uy = y as u16;
                            if terrain.is_safe_inland_land(ux, uy) && is_outside_harbor(ux, uy) {
                                sectors[sidx].push((ux, uy));
                            }
                            x += step;
                        }
                        y += step;
                    }
                }
            }
            for bucket in &mut sectors {
                for i in (1..bucket.len()).rev() {
                    let j = (next_rand() as usize) % (i + 1);
                    bucket.swap(i, j);
                }
            }
            let mut sector_order: Vec<usize> = (0..36).collect();
            for i in (1..sector_order.len()).rev() {
                let j = (next_rand() as usize) % (i + 1);
                sector_order.swap(i, j);
            }
            let target_herds = if is_safe_tamed_island { 26usize } else { 34usize };
            let mut herd_pts: Vec<(u16, u16)> = Vec::with_capacity(target_herds);
            for min_spacing_sq in [100i32, 36i32] {
                if herd_pts.len() >= target_herds {
                    break;
                }
                let mut progress = true;
                let mut cursor = vec![0usize; 36];
                while herd_pts.len() < target_herds && progress {
                    progress = false;
                    for &sidx in &sector_order {
                        if herd_pts.len() >= target_herds {
                            break;
                        }
                        let bucket = &sectors[sidx];
                        while cursor[sidx] < bucket.len() {
                            let cand = bucket[cursor[sidx]];
                            cursor[sidx] += 1;
                            let well_spaced = herd_pts.iter().all(|&(px, py)| {
                                let dx = i32::from(cand.0) - i32::from(px);
                                let dy = i32::from(cand.1) - i32::from(py);
                                dx * dx + dy * dy >= min_spacing_sq
                            });
                            if well_spaced {
                                herd_pts.push(cand);
                                progress = true;
                                break;
                            }
                        }
                    }
                }
            }

            let seasonal_cap = if is_safe_tamed_island { 2usize } else { 4usize };
            let mut seasonal_spawned = 0usize;
            for (idx, (hx, hy)) in herd_pts.into_iter().enumerate() {
                let want_seasonal = seasonal_spawned < seasonal_cap
                    && if is_safe_tamed_island {
                        !pool.seasonal_tamed.is_empty() && (next_rand() % 100) < 6
                    } else {
                        !pool.seasonal_wild.is_empty() && (next_rand() % 100) < 18
                    };
                let want_aggro = !is_safe_tamed_island && idx % 3 == 2 && !pool.aggressive.is_empty();
                let spec = if want_seasonal {
                    seasonal_spawned += 1;
                    let src = if is_safe_tamed_island {
                        &pool.seasonal_tamed
                    } else {
                        &pool.seasonal_wild
                    };
                    src[(next_rand() as usize) % src.len()].clone()
                } else if want_aggro {
                    pool.aggressive[(next_rand() as usize) % pool.aggressive.len()].clone()
                } else if !pool.peaceful.is_empty() {
                    pool.peaceful[(next_rand() as usize) % pool.peaceful.len()].clone()
                } else if !pool.aggressive.is_empty() {
                    pool.aggressive[(next_rand() as usize) % pool.aggressive.len()].clone()
                } else {
                    self.catalog.resolve_animal(2006)
                };
                let max_cap = if is_safe_tamed_island { 8 } else { island_lv };
                let min_lv = spec.min_level.min(max_cap);
                let lv_span = (spec.max_level.min(max_cap) - min_lv).max(0) as u64 + 1;
                let level = (min_lv + (next_rand() % lv_span) as i32).clamp(1, 60);
                if let Some((tx, ty)) =
                    find_dry_near_filtered(hx, hy, 4, true, &mut used_tiles, &mut next_rand)
                {
                    let parent_raw = spec.raw_id.clone();
                    let is_wild_adult =
                        spec.spawn_role == crate::catalog::AnimalSpawnRole::WildAdult;
                    spawn_plan.push((spec, tx, ty, level));

                    // Q3: Co-spawn 1-2 _baby / _female companions right beside matching Unstable adult herds
                    if !is_safe_tamed_island && island_lv >= 15 && is_wild_adult {
                        let companions = self.catalog.herd_companions_for_parent(&parent_raw);
                        if !companions.is_empty() {
                            let count = 1 + (next_rand() % 2) as usize;
                            for c_idx in 0..count {
                                let comp = companions
                                    [(c_idx + (next_rand() as usize)) % companions.len()]
                                .clone();
                                if let Some((ctx, cty)) = find_dry_near_filtered(
                                    tx,
                                    ty,
                                    2,
                                    true,
                                    &mut used_tiles,
                                    &mut next_rand,
                                ) {
                                    let comp_lv = (level - 2).max(1).min(max_cap);
                                    spawn_plan.push((comp, ctx, cty, comp_lv));
                                }
                            }
                        }
                    }
                }
            }
            // Keep 2 peaceful starter dinosaurs at a comfortable inland distance (16-24 tiles from Harbor,
            // outside the 14-tile dock safe buffer) instead of crowding right beside the sailboat.
            if let Some(inland_anchor) =
                find_dry_near(entry_tile.0, entry_tile.1, 0, &mut HashSet::new(), &mut next_rand)
            {
                let starter_offsets: [(i16, i16); 2] = [(18, 6), (-10, 18)];
                for (dx, dy) in starter_offsets {
                    let spec = if !pool.peaceful.is_empty() {
                        pool.peaceful[(next_rand() as usize) % pool.peaceful.len()].clone()
                    } else if !pool.aggressive.is_empty() {
                        pool.aggressive[(next_rand() as usize) % pool.aggressive.len()].clone()
                    } else {
                        self.catalog.resolve_animal(2006)
                    };
                    let bx = (i32::from(inland_anchor.0) + i32::from(dx)).clamp(2, max_tx) as u16;
                    let by = (i32::from(inland_anchor.1) + i32::from(dy)).clamp(2, max_ty) as u16;
                    if let Some((tx, ty)) =
                        find_dry_near_filtered(bx, by, 4, true, &mut used_tiles, &mut next_rand)
                    {
                        let max_cap = if is_safe_tamed_island { 6 } else { island_lv };
                        let lv = (spec.min_level.min(max_cap) + (next_rand() % 4) as i32).clamp(1, max_cap);
                        spawn_plan.push((spec, tx, ty, lv));
                    }
                }
            }
        }

        // Ensure Sunset Ch.1 (`unstable-tropical-story-ch1` / `unstable-tropical-lv18-01`) has >= 12
        // White-Furred Smilodons (`2138`):
        // - Real islands (`!terrain.herds.is_empty()`): distributed across the whole island outside
        //   the Harbor safe buffer (~3 in a 20-45 tile mid-ring and ~9 across distinct dry 6x6 sectors).
        // - Synthetic headless test maps (`terrain.herds.is_empty()`): compact near entry so E2E walks fast.
        if region_id == "unstable-tropical-story-ch1" || region_id == "unstable-tropical-lv18-01" {
            let smilodon_spec = self.catalog.resolve_animal(2138);
            let mut smilodon_tiles: Vec<(u16, u16)> = Vec::with_capacity(12);
            if terrain.herds.is_empty() {
                for i in 0..12 {
                    let bx = (i32::from(entry_tile.0) + (i % 4) * 5 + 4).clamp(2, max_tx) as u16;
                    let by = (i32::from(entry_tile.1) + (i / 4) * 5 + 4).clamp(2, max_ty) as u16;
                    if let Some((tx, ty)) = find_dry_near(bx, by, 3, &mut used_tiles, &mut next_rand) {
                        smilodon_tiles.push((tx, ty));
                    }
                }
            } else {
                let mut candidates: Vec<(u16, u16)> = terrain
                    .herds
                    .land
                    .iter()
                    .chain(terrain.herds.beach.iter())
                    .copied()
                    .filter(|&(hx, hy)| terrain.is_safe_inland_land(hx, hy) && is_outside_harbor(hx, hy))
                    .collect();
                let w_usize = terrain.width.max(1);
                let h_usize = terrain.height.max(1);
                let step = (w_usize.min(h_usize) / 18).max(4);
                let mut py = 4usize;
                while py <= max_ty as usize {
                    let mut px = 4usize;
                    while px <= max_tx as usize {
                        let ux = px as u16;
                        let uy = py as u16;
                        if terrain.is_safe_inland_land(ux, uy) && is_outside_harbor(ux, uy) {
                            candidates.push((ux, uy));
                        }
                        px += step;
                    }
                    py += step;
                }
                for i in (1..candidates.len()).rev() {
                    let j = (next_rand() as usize) % (i + 1);
                    candidates.swap(i, j);
                }
                let dist_sq_to_entry = |x: u16, y: u16| -> i32 {
                    let dx = i32::from(x) - i32::from(entry_tile.0);
                    let dy = i32::from(y) - i32::from(entry_tile.1);
                    dx * dx + dy * dy
                };
                // Up to 3 in the 20..45 tile mid-ring so quests find early targets inland
                for &(cx, cy) in &candidates {
                    if smilodon_tiles.len() >= 3 {
                        break;
                    }
                    let d2 = dist_sq_to_entry(cx, cy);
                    if (400..=2025).contains(&d2)
                        && !used_tiles.contains(&(cx, cy))
                        && smilodon_tiles.iter().all(|&(sx, sy)| {
                            let dx = i32::from(cx) - i32::from(sx);
                            let dy = i32::from(cy) - i32::from(sy);
                            dx * dx + dy * dy >= 100
                        })
                    {
                        used_tiles.insert((cx, cy));
                        smilodon_tiles.push((cx, cy));
                    }
                }
                // Spread remaining across distinct 6x6 sectors island-wide with >= 12-tile spacing
                let mut used_sectors: HashSet<usize> = HashSet::new();
                for pass in 0..2 {
                    let min_d2 = if pass == 0 { 144 } else { 36 };
                    for &(cx, cy) in &candidates {
                        if smilodon_tiles.len() >= 12 {
                            break;
                        }
                        let sec = ((usize::from(cy) * 6) / h_usize).min(5) * 6
                            + ((usize::from(cx) * 6) / w_usize).min(5);
                        if pass == 0 && used_sectors.contains(&sec) {
                            continue;
                        }
                        if !used_tiles.contains(&(cx, cy))
                            && smilodon_tiles.iter().all(|&(sx, sy)| {
                                let dx = i32::from(cx) - i32::from(sx);
                                let dy = i32::from(cy) - i32::from(sy);
                                dx * dx + dy * dy >= min_d2
                            })
                        {
                            used_sectors.insert(sec);
                            used_tiles.insert((cx, cy));
                            smilodon_tiles.push((cx, cy));
                        }
                    }
                }
            }
            // Fallback for tiny synthetic test maps so all 12 Smilodons always spawn cleanly
            let center = (
                (terrain.width / 2).max(2) as u16,
                (terrain.height / 2).max(2) as u16,
            );
            while smilodon_tiles.len() < 12 {
                let i = smilodon_tiles.len() as i32;
                let bx = (i32::from(center.0) + (i % 4 - 2) * 8).clamp(2, max_tx) as u16;
                let by = (i32::from(center.1) + (i / 4 - 1) * 8).clamp(2, max_ty) as u16;
                if let Some((tx, ty)) =
                    find_dry_near_filtered(bx, by, 6, !terrain.herds.is_empty(), &mut used_tiles, &mut next_rand)
                        .or_else(|| find_dry_near(bx, by, 6, &mut used_tiles, &mut next_rand))
                {
                    smilodon_tiles.push((tx, ty));
                } else {
                    break;
                }
            }
            for (tx, ty) in smilodon_tiles {
                spawn_plan.push((smilodon_spec.clone(), tx, ty, 18));
            }
        }

        let spawned_count = spawn_plan.len() as i64;
        for (idx, (spec, tile_x, tile_y, level)) in spawn_plan.into_iter().enumerate() {
            let yaw = ((next_rand() % 360) as f32).rem_euclid(360.0);
            let id = format!("wild-{region_id}-{idx}");
            let next_wander = now + 0.8 + ((idx % 6) as f64) * 0.6;
            animals.insert(
                id.clone(),
                Self::build_live_animal(
                    region_id,
                    id,
                    spec,
                    tile_x,
                    tile_y,
                    level,
                    yaw,
                    next_wander,
                ),
            );
        }
        drop(animals);
        if spawned_count > 0 {
            self.db.incr_counter("dinos_spawned_total", spawned_count, now);
        }
    }

    /// Auto-despawns and replaces any out-of-biome, wrong-tier, orphaned `_baby`/`_female`, or
    /// off-season wild creatures (`wild-*`), and swaps in seasonal visitors when an event turns on.
    /// Never touches player pets.
    pub async fn reconcile_region_wildlife(
        &self,
        region_id: &str,
        now: f64,
    ) -> (Vec<String>, Vec<LiveAnimal>) {
        let terrain = self.terrains.get_or_load(region_id).await;
        if terrain.herds.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let (island_lv, biome_slug, is_safe_tamed_island) = Self::region_ecology(region_id);
        let active_events = self.active_seasonal_events(now).await;
        let pool = self.catalog.island_wildlife_pool_for(
            island_lv,
            biome_slug,
            is_safe_tamed_island,
            &active_events,
        );
        let seasonal_cap = if is_safe_tamed_island { 2usize } else { 4usize };
        let empty_set: HashSet<String> = HashSet::new();

        let mut rng_state: u64 = ((now * 1_000_000.0) as u64) ^ 0x51A7_E910_2026_1126;
        let mut next_rand = || -> u64 {
            rng_state = rng_state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            rng_state >> 16
        };

        let max_tx = (terrain.width.saturating_sub(3) as i32).max(2);
        let max_ty = (terrain.height.saturating_sub(3) as i32).max(2);
        let mut animals = self.animals.write().await;

        let mut present_adults: HashSet<String> = HashSet::new();
        for a in animals.values() {
            if a.region_id != region_id {
                continue;
            }
            let spec = self.catalog.resolve_animal(a.entity_type);
            if spec.spawn_role != crate::catalog::AnimalSpawnRole::HerdCompanion
                && self.catalog.is_animal_valid_for_island(
                    a.entity_type,
                    island_lv,
                    biome_slug,
                    is_safe_tamed_island,
                    &active_events,
                    &empty_set,
                )
            {
                present_adults.insert(spec.raw_id);
            }
        }

        let mut replace_ids: Vec<(String, f32, f32, bool)> = Vec::new();
        let mut seasonal_kept = 0usize;
        let mut swap_candidates: Vec<(String, f32, f32)> = Vec::new();

        let mut region_keys: Vec<String> = animals
            .iter()
            .filter(|(id, a)| a.region_id == region_id && id.starts_with("wild-"))
            .map(|(id, _)| id.clone())
            .collect();
        region_keys.sort();

        for eid in &region_keys {
            let Some(a) = animals.get(eid) else {
                continue;
            };
            let spec = self.catalog.resolve_animal(a.entity_type);
            let is_seasonal = matches!(
                spec.spawn_role,
                crate::catalog::AnimalSpawnRole::Seasonal { .. }
            );
            let valid = self.catalog.is_animal_valid_for_island(
                a.entity_type,
                island_lv,
                biome_slug,
                is_safe_tamed_island,
                &active_events,
                &present_adults,
            );
            if !valid || (is_seasonal && seasonal_kept >= seasonal_cap) {
                replace_ids.push((eid.clone(), a.home_x, a.home_y, false));
            } else if is_seasonal {
                seasonal_kept += 1;
            } else if matches!(
                spec.spawn_role,
                crate::catalog::AnimalSpawnRole::StarterTamed
                    | crate::catalog::AnimalSpawnRole::WildAdult
            ) && a.is_alive
                && !a.butchered
            {
                swap_candidates.push((eid.clone(), a.home_x, a.home_y));
            }
        }

        // If an event is currently active (e.g. triggered via `/event <name> on`) and no seasonal
        // visitor is present on this already-seeded island, convert 1 (Tamed) or 2 (Unstable) candidates.
        let seasonal_choices = if is_safe_tamed_island {
            &pool.seasonal_tamed
        } else {
            &pool.seasonal_wild
        };
        if seasonal_kept == 0 && !seasonal_choices.is_empty() && !swap_candidates.is_empty() {
            let want = if is_safe_tamed_island { 1 } else { 2.min(swap_candidates.len()) };
            for _ in 0..want {
                let idx = (next_rand() as usize) % swap_candidates.len();
                let (cid, hx, hy) = swap_candidates.swap_remove(idx);
                replace_ids.push((cid, hx, hy, true));
            }
        }

        if replace_ids.is_empty() {
            return (Vec::new(), Vec::new());
        }

        let mut removed_ids = Vec::with_capacity(replace_ids.len());
        let mut spawned_animals = Vec::with_capacity(replace_ids.len());
        let mut used_tiles: HashSet<(u16, u16)> = animals
            .values()
            .filter(|a| a.region_id == region_id)
            .map(|a| {
                (
                    (a.pos_x / 200.0).round().clamp(2.0, max_tx as f32) as u16,
                    (a.pos_y / 200.0).round().clamp(2.0, max_ty as f32) as u16,
                )
            })
            .collect();

        for (i, (old_id, hx, hy, force_seasonal)) in replace_ids.into_iter().enumerate() {
            animals.remove(&old_id);
            removed_ids.push(old_id);

            let spec = if force_seasonal && !seasonal_choices.is_empty() {
                seasonal_choices[(next_rand() as usize) % seasonal_choices.len()].clone()
            } else if !is_safe_tamed_island && !pool.aggressive.is_empty() && (i % 3 == 2) {
                pool.aggressive[(next_rand() as usize) % pool.aggressive.len()].clone()
            } else if !pool.peaceful.is_empty() {
                pool.peaceful[(next_rand() as usize) % pool.peaceful.len()].clone()
            } else if !pool.aggressive.is_empty() {
                pool.aggressive[(next_rand() as usize) % pool.aggressive.len()].clone()
            } else {
                continue;
            };

            let base_tx = (hx / 200.0).round().clamp(2.0, max_tx as f32) as u16;
            let base_ty = (hy / 200.0).round().clamp(2.0, max_ty as f32) as u16;
            let mut chosen = (base_tx, base_ty);
            if !terrain.is_safe_inland_land(base_tx, base_ty) || used_tiles.contains(&chosen) {
                for r in 0..=15i32 {
                    let mut found = false;
                    for ox in -r..=r {
                        for oy in -r..=r {
                            let cx = (i32::from(base_tx) + ox).clamp(2, max_tx) as u16;
                            let cy = (i32::from(base_ty) + oy).clamp(2, max_ty) as u16;
                            if terrain.is_safe_inland_land(cx, cy) && !used_tiles.contains(&(cx, cy))
                            {
                                chosen = (cx, cy);
                                found = true;
                                break;
                            }
                        }
                        if found {
                            break;
                        }
                    }
                    if found {
                        break;
                    }
                }
            }
            used_tiles.insert(chosen);

            let max_cap = if is_safe_tamed_island { 8 } else { island_lv };
            let min_lv = spec.min_level.min(max_cap);
            let lv_span = (spec.max_level.min(max_cap) - min_lv).max(0) as u64 + 1;
            let level = (min_lv + (next_rand() % lv_span) as i32).clamp(1, 60);
            let yaw = ((next_rand() % 360) as f32).rem_euclid(360.0);
            let new_id = format!("wild-{region_id}-rec-{}", next_rand());
            let live = Self::build_live_animal(
                region_id,
                new_id.clone(),
                spec,
                chosen.0,
                chosen.1,
                level,
                yaw,
                now + 1.0 + (i as f64) * 0.4,
            );
            animals.insert(new_id, live.clone());
            spawned_animals.push(live);
        }
        drop(animals);
        if !spawned_animals.is_empty() {
            self.db
                .incr_counter("dinos_spawned_total", spawned_animals.len() as i64, now);
        }

        (removed_ids, spawned_animals)
    }

    pub async fn list_animals_in_region(&self, region_id: &str) -> Vec<LiveAnimal> {
        let animals = self.animals.read().await;
        let mut out: Vec<LiveAnimal> = animals
            .values()
            .filter(|a| a.region_id == region_id && !a.butchered)
            .cloned()
            .collect();
        out.sort_by(|a, b| a.entity_id.cmp(&b.entity_id));
        out
    }

    /// Seeds a curated catalog of steeply priced common-to-rare items on the Island Market
    /// so players can browse and buy useful supplies without bypassing gathering/crafting progression.
    pub fn ensure_system_market_listings(&self) {
        let now = Self::now_unix_secs();
        let expires_at = now + 7.0 * 86_400.0;
        // (slug, prototype_id, fallback_name, level, default_size, max_durability, price_tstone)
        const CURATED_LISTINGS: &[(&str, &str, &str, i32, i32, f32, i64)] = &[
            ("rope-15", "rope", "Twisted Rope", 15, 2, 100.0, 3_500),
            ("charcoal-15", "charcoal", "Charcoal", 15, 2, 100.0, 3_800),
            ("board-wood-18", "board_wood", "Wooden Plank", 18, 3, 100.0, 4_200),
            ("fish-big-18", "fish_big", "Large Fish", 18, 2, 100.0, 4_500),
            ("herbal-tea-18", "medicine_tea_01", "Herbal Tea", 18, 1, 100.0, 5_200),
            ("clay-gray-20", "clay_gray", "Gray Clay", 20, 2, 100.0, 5_500),
            ("leather-tan-20", "leather_tan", "Tanned Leather", 20, 2, 100.0, 6_800),
            ("glue-set-20", "glue_set", "Adhesive", 20, 1, 100.0, 7_200),
            ("nail-metal-22", "nail_metal", "Metal Nail", 22, 1, 100.0, 9_500),
            ("straw-hat-15", "hat_straw", "Straw Hat", 15, 2, 120.0, 11_000),
            ("tool-kit-1", "tool_repair_kit_01", "Basic Tool Repair Kit", 20, 2, 100.0, 12_500),
            ("clothes-kit-1", "clothes_repair_kit_01", "Basic Outfit Repair Kit", 20, 2, 100.0, 12_500),
            ("metal-ingot-25", "metal_ingot", "Metal Ingot", 25, 2, 100.0, 14_500),
            ("artifact-kit-1", "artifact_repair_kit_01", "Basic Building Repair Kit", 20, 2, 100.0, 15_000),
            ("fabric-bag-20", "bag_fabric", "Cloth Satchel", 20, 3, 120.0, 16_500),
            ("stone-sword-20", "sword_onehand_stone_01", "Stone One-handed Sword", 20, 3, 160.0, 18_000),
            ("stone-axe-20", "axe_onehand_stone_01", "Stone Handaxe", 20, 3, 160.0, 18_500),
            ("modern-med-25", "medicine_modern_01", "First-Aid Kit", 25, 2, 100.0, 19_500),
            ("obsidian-30", "stone_obsidian", "Obsidian", 30, 2, 100.0, 24_000),
            ("marble-30", "stone_marble", "Marble", 30, 3, 100.0, 26_500),
            ("tool-kit-2", "tool_repair_kit_02", "Intermediate Tool Repair Kit", 30, 2, 100.0, 29_000),
            ("ruby-35", "jewel_ruby", "Ruby", 35, 1, 100.0, 34_000),
            ("emerald-35", "jewel_emerald", "Emerald", 35, 1, 100.0, 36_000),
            ("cross-bag-30", "bag_cross", "Crossbody Bag", 30, 3, 150.0, 38_500),
            ("diamond-40", "jewel_diamond", "Diamond", 40, 1, 100.0, 45_000),
        ];
        for &(slug, proto_id, fallback_name, level, default_size, max_dur, price) in CURATED_LISTINGS {
            let (proto_name, proto_icon, proto_size) = self.catalog.prototype_info(proto_id);
            let name = if !proto_name.is_empty() {
                proto_name
            } else {
                fallback_name.to_string()
            };
            let icon = if !proto_icon.is_empty() {
                proto_icon
            } else {
                format!("icon_{proto_id}")
            };
            let size = if proto_size > 0 { proto_size } else { default_size };
            let item = ItemRecord {
                item_id: String::new(),
                entity_id: "system-island-market".to_string(),
                prototype_id: proto_id.to_string(),
                name,
                icon,
                level,
                size,
                durability: max_dur,
                max_durability: max_dur,
                locked: false,
                collectible_id: None,
                generator_id: None,
                created_at: now,
            };
            let product_id = format!("sys-mkt-{slug}");
            if let Err(err) = self.db.upsert_system_market_listing(
                &product_id,
                "tamed-grassland-lv10-01",
                &item,
                price,
                now,
                expires_at,
            ) {
                tracing::warn!(%err, %product_id, "failed to seed system market listing");
            }
        }
    }
}

fn clothes_prototype_to_fbx(proto: &str, is_male: bool) -> Option<String> {
    let (dir, pfx) = if is_male {
        ("Male", "m")
    } else {
        ("Female", "f")
    };
    let suffix = match proto {
        "clothes_engineer" => "engineer",
        "clothes_officeworker" => "officelook",
        "clothes_student" => "school",
        "clothes_farmer" => "farmer",
        "clothes_waiter" => "waiter",
        "clothes_soldier" => "soldier",
        "clothes_homeworker" | "clothes_jobless" => "hoody",
        _ => return None,
    };
    Some(format!("Models/PC/{dir}/Body/{pfx}_body_{suffix}.FBX"))
}
