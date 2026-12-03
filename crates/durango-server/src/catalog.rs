use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

pub const BIOME_GRASSLAND: u16 = 1 << 0;
pub const BIOME_TEMPERATE: u16 = 1 << 1;
pub const BIOME_SAVANNA: u16 = 1 << 2;
pub const BIOME_TROPICAL: u16 = 1 << 3;
pub const BIOME_DESERT: u16 = 1 << 4;
pub const BIOME_SWAMP: u16 = 1 << 5;
pub const BIOME_TUNDRA: u16 = 1 << 6;
pub const BIOME_SNOW: u16 = 1 << 7;
pub const BIOME_VOLCANIC: u16 = 1 << 8;
pub const BIOME_ANY: u16 = 0x01FF;

pub fn biome_slug_to_mask(slug: &str) -> u16 {
    match slug.trim().to_ascii_lowercase().as_str() {
        "grassland" => BIOME_GRASSLAND,
        "temperate" | "forest" => BIOME_TEMPERATE,
        "savanna" => BIOME_SAVANNA,
        "tropical" => BIOME_TROPICAL,
        "desert" => BIOME_DESERT,
        "swamp" => BIOME_SWAMP,
        "tundra" => BIOME_TUNDRA,
        "snow" | "snowfield" => BIOME_SNOW,
        "volcanic" => BIOME_VOLCANIC,
        _ => BIOME_TEMPERATE | BIOME_SAVANNA | BIOME_TROPICAL,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeasonalEvent {
    Halloween,
    Christmas,
    LunarNewYear,
    SpringBlossom,
    AprilFools,
    SummerOcean,
    TreasureWeekend,
}

impl SeasonalEvent {
    pub fn all() -> &'static [Self] {
        &[
            Self::Halloween,
            Self::Christmas,
            Self::LunarNewYear,
            Self::SpringBlossom,
            Self::AprilFools,
            Self::SummerOcean,
            Self::TreasureWeekend,
        ]
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Halloween => "halloween",
            Self::Christmas => "christmas",
            Self::LunarNewYear => "lunar_new_year",
            Self::SpringBlossom => "spring",
            Self::AprilFools => "april_fools",
            Self::SummerOcean => "summer",
            Self::TreasureWeekend => "treasure",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "halloween" | "hallow" | "witch" | "pumpkin" => Some(Self::Halloween),
            "christmas" | "xmas" | "winter" | "santa" => Some(Self::Christmas),
            "lunar" | "lny" | "lunar_new_year" | "seollal" | "newyear" | "hanbok" => {
                Some(Self::LunarNewYear)
            }
            "spring" | "spring_blossom" | "blossom" | "bee" | "bumblebee" => {
                Some(Self::SpringBlossom)
            }
            "april" | "aprilfools" | "april_fools" | "paper" => Some(Self::AprilFools),
            "summer" | "summer_ocean" | "ocean" | "clownfish" => Some(Self::SummerOcean),
            "treasure" | "bonus" | "weekend" | "watermelon" => Some(Self::TreasureWeekend),
            _ => None,
        }
    }
}

/// Converts civil (year, month, day) to days since Unix epoch 1970-01-01 (Howard Hinnant algorithm).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let d = day as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Returns `(year, month, day, weekday_sun0)` in UTC for a Unix timestamp.
pub fn utc_date_from_unix(unix_secs: f64) -> (i32, u32, u32, u32) {
    let secs = if unix_secs.is_finite() {
        unix_secs.floor() as i64
    } else {
        0
    };
    let z = secs.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    let days_since_epoch = secs.div_euclid(86_400);
    // 1970-01-01 was Thursday (4)
    let weekday_sun0 = (days_since_epoch + 4).rem_euclid(7) as u32;
    (year, m as u32, d as u32, weekday_sun0)
}

/// Formats a Unix timestamp as `HH:mm:ss UTC`.
pub fn format_utc_hms(unix_secs: f64) -> String {
    let secs = if unix_secs.is_finite() {
        unix_secs.floor() as i64
    } else {
        0
    };
    let sod = secs.rem_euclid(86_400);
    let h = sod / 3_600;
    let m = (sod % 3_600) / 60;
    let s = sod % 60;
    format!("{h:02}:{m:02}:{s:02} UTC")
}

/// Formats a Unix timestamp as `YYYY-MM-DD HH:mm:ss UTC`.
pub fn format_utc_datetime(unix_secs: f64) -> String {
    let (y, mo, d, _) = utc_date_from_unix(unix_secs);
    let hms = format_utc_hms(unix_secs);
    format!("{y:04}-{mo:02}-{d:02} {hms}")
}

/// Returns the active seasonal events for a given UTC Unix timestamp.
pub fn active_seasonal_events_at(unix_secs: f64) -> HashSet<SeasonalEvent> {
    let mut active = HashSet::new();
    let (year, month, day, weekday_sun0) = utc_date_from_unix(unix_secs);
    let days_now = days_from_civil(year, month, day);

    // Halloween: Oct 24 - Nov 7
    if (month == 10 && day >= 24) || (month == 11 && day <= 7) {
        active.insert(SeasonalEvent::Halloween);
    }
    // Winter / Christmas: Dec 18 - Jan 4
    if (month == 12 && day >= 18) || (month == 1 && day <= 4) {
        active.insert(SeasonalEvent::Christmas);
    }
    // Lunar New Year (Seollal): 14-day window starting on lunar new year day
    let lny_dates: &[(i32, u32, u32)] = &[
        (2025, 1, 29),
        (2026, 2, 17),
        (2027, 2, 6),
        (2028, 1, 26),
        (2029, 2, 13),
        (2030, 2, 3),
        (2031, 1, 23),
        (2032, 2, 11),
        (2033, 1, 31),
        (2034, 2, 19),
        (2035, 2, 8),
    ];
    let (ly, lm, ld) = lny_dates
        .iter()
        .copied()
        .find(|&(y, _, _)| y == year)
        .unwrap_or((year, 1, 25));
    let lny_start = days_from_civil(ly, lm, ld);
    if days_now >= lny_start && days_now < lny_start + 14 {
        active.insert(SeasonalEvent::LunarNewYear);
    }
    // April Fools: Mar 30 - Apr 6
    if (month == 3 && day >= 30) || (month == 4 && day <= 6) {
        active.insert(SeasonalEvent::AprilFools);
    }
    // Spring Blossom & Pollinator: Apr 1 - Apr 21
    if month == 4 && (1..=21).contains(&day) {
        active.insert(SeasonalEvent::SpringBlossom);
    }
    // Summer Ocean Festival: Jul 15 - Aug 15
    if (month == 7 && day >= 15) || (month == 8 && day <= 15) {
        active.insert(SeasonalEvent::SummerOcean);
    }
    // Treasure / Bonus Weekends: Saturday (6) & Sunday (0) UTC
    if weekday_sun0 == 0 || weekday_sun0 == 6 {
        active.insert(SeasonalEvent::TreasureWeekend);
    }
    active
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimalSpawnRole {
    Excluded,
    StarterTamed,
    WildAdult,
    HerdCompanion,
    Seasonal {
        event: SeasonalEvent,
        tamed_visitor_ok: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct WildlifePool {
    pub peaceful: Vec<AnimalSpec>,
    pub aggressive: Vec<AnimalSpec>,
    pub seasonal_tamed: Vec<AnimalSpec>,
    pub seasonal_wild: Vec<AnimalSpec>,
}

#[derive(Debug, Clone)]
pub struct GeneratorSpec {
    pub id: String,
    pub prototype_id: String,
    pub name: String,
    pub icon: String,
    pub level: i32,
    pub amount: i32,
    pub effort: f32,
    pub duration: f32,
    pub tool_requirements: BTreeMap<String, i32>,
}

#[derive(Debug, Clone)]
pub struct NaturalSpec {
    pub entity_type: u16,
    pub collectible_id: String,
    pub display_name: String,
    pub generators: Vec<GeneratorSpec>,
}

#[derive(Debug, Clone)]
pub struct TitleSpec {
    pub id: String,
    pub abilities: BTreeMap<i32, i32>,
}

#[derive(Debug, Clone)]
pub struct TagModifierSpec {
    pub stat_key: String,
    pub function: String,
    pub formula: String,
}

#[derive(Debug, Clone)]
pub struct TagMeta {
    pub id: String,
    pub is_minor: bool,
    pub max_level: i32,
    pub modifiers: Vec<TagModifierSpec>,
}

#[derive(Debug, Clone)]
pub struct RecipeSlotSpec {
    pub slot_id: String,
    pub count_min: usize,
    pub count_max: usize,
    pub weight: i32,
    pub required_tags: Vec<String>,
    pub required_materials: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RecipeSpec {
    pub id: String,
    pub prototype_id: String,
    pub duration: f32,
    pub energy: f32,
    pub skill_category: i32,
    pub deduct_modifiable_count: bool,
    pub slots: Vec<RecipeSlotSpec>,
}

#[derive(Debug, Clone)]
pub struct ArtifactSpec {
    pub entity_type: u16,
    pub blueprint_id: String,
    pub display_name: String,
    pub category: String,
    pub min_level: i32,
    pub work_time_secs: f32,
    pub size_x: u16,
    pub size_y: u16,
    pub height: i32,
    pub can_rest: bool,
    pub is_craft: bool,
    pub is_workbench: bool,
    pub is_home: bool,
    pub is_port: bool,
    pub is_burnable: bool,
    pub is_gate: bool,
    pub is_container: bool,
    pub is_warehouse: bool,
    pub is_washable: bool,
    pub is_warphole: bool,
    pub default_parts: BTreeMap<String, String>,
    pub workbench_tags: Vec<(String, i32)>,
    pub slots: Vec<RecipeSlotSpec>,
}

#[derive(Debug, Clone)]
pub struct AnimalSpec {
    pub entity_type: u16,
    pub raw_id: String,
    pub name: String,
    pub max_hp: f32,
    pub base_scale: f32,
    pub size_level: i32,
    pub difficulty: f32,
    pub min_island_level: i32,
    pub min_level: i32,
    pub max_level: i32,
    pub is_aggressive: bool,
    pub wild_eligible: bool,
    pub spawn_role: AnimalSpawnRole,
    pub biome_mask: u16,
    pub herd_parent_raw: Option<String>,
    pub attack_cooltime: f32,
    pub stand_motion: String,
    pub move_motion: String,
    pub dead_motion: String,
    pub battle_stand_motion: String,
    pub attack_motion: String,
    pub attacks: Vec<String>,
    pub attack_damage: i32,
    pub life_max_formula: Option<String>,
    pub attack_formula: Option<String>,
}

impl AnimalSpec {
    /// Computes authentic Nexon HP and ATK for a spawned dinosaur at `level` on an island
    /// with `unstable_factor` (1.0 on tamed islands, >1.0 on unstable islands).
    pub fn scaled_stats(&self, level: i32, unstable_factor: f32) -> (f32, i32) {
        let lv = level.clamp(1, 80);
        let uf = unstable_factor.clamp(0.5, 4.0);
        let hp = self
            .life_max_formula
            .as_deref()
            .and_then(|f| eval_perf_formula_with_factor(f, lv, uf))
            .filter(|&v| v >= 10.0)
            .map(|v| v.clamp(20.0, 25000.0))
            .unwrap_or_else(|| (self.max_hp * uf).clamp(20.0, 25000.0));
        let atk = self
            .attack_formula
            .as_deref()
            .and_then(|f| eval_perf_formula_with_factor(f, lv, uf))
            .map(|v| v.round() as i32)
            .unwrap_or_else(|| ((self.attack_damage as f32) * uf).round() as i32)
            .clamp(5, 300);
        (hp, atk)
    }
}

#[derive(Debug, Clone)]
pub struct PerformanceTemplate {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub min_level: i32,
    pub max_level: i32,
    pub num_exprs: BTreeMap<String, String>,
    pub strs: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct BattleActionSpec {
    pub id: String,
    pub stamina: i32,
    pub cooltime: f32,
    pub damage: i32,
    pub is_dodge: bool,
    pub use_range: f32,
}

#[derive(Debug, Clone)]
pub struct SkillNodeSpec {
    pub category: i32,
    pub skill_id: String,
    pub sub_id: String,
    pub level: i32,
    pub category_level: i32,
    pub skill_point: i32,
    pub untrain_disabled: bool,
    pub rewards: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SkillRewardSpec {
    pub recipe_ids: Vec<String>,
    pub blueprint_ids: Vec<String>,
}

/// Official Durango cumulative `level_thresholds` from `assets/statistics/player.json`.
/// Index `i` is the cumulative XP required to reach level `i + 2` (so Lv 1 = 0, Lv 2 = 11, Lv 15 = 1784).
pub const DEFAULT_LEVEL_THRESHOLDS: &[i32] = &[
    11, 25, 44, 70, 107, 158, 225, 304, 402, 524, 733, 1006, 1351, 1784, 2324, 2991, 3811, 4812,
    6028, 7498, 9268, 11391, 13926, 16944, 20525, 24760, 29753, 35622, 42501, 50541, 59911, 70804,
    83434, 98043, 114900, 134306, 156594, 182134, 211334, 244643, 282557, 325624, 374446, 429684,
    492062, 562374, 641485, 730338, 829963, 941480, 1066104, 1205147, 1360031, 1532287, 1723567,
    1935648, 2170435, 2430067, 2716826, 3033146,
];

#[derive(Debug, Clone, Default)]
pub struct SkillCategoryTable {
    pub exp_needed: BTreeMap<i32, i32>,
    pub research_times: BTreeMap<i32, i32>,
}

#[derive(Debug, Clone)]
struct ProtoMeta {
    name: String,
    icon: String,
    size: i32,
    category: String,
    eatable: bool,
    tags: Vec<(String, i32)>,
    colors: [String; 3],
}

#[derive(Debug, Clone)]
pub struct QuestCatalogEntry {
    pub id: String,
    pub category: String,
    pub order: i32,
    pub quest_type: i32,
    pub auto_finish: bool,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct AdviceSkillReq {
    pub skill_id: String,
    pub sub_id: String,
    pub level: i32,
}

#[derive(Debug, Clone)]
pub struct AdviceRewardItem {
    pub prototype_id: String,
    pub level: i32,
    pub count: i32,
}

#[derive(Debug, Clone)]
pub struct AdviceSpec {
    pub id: String,
    pub category: String,
    pub reward_title_id: String,
    pub skills: Vec<AdviceSkillReq>,
    pub reward_items: Vec<AdviceRewardItem>,
}

#[derive(Debug, Clone, Default)]
pub struct StoryValidationReport {
    pub checked_quests: usize,
    pub validated_regions: usize,
    pub validated_animals: usize,
    pub warnings: Vec<String>,
}

pub struct GameCatalog {
    naturals: HashMap<u16, (String, String)>,
    official_natural_generators: HashMap<String, Vec<String>>,
    prototypes: HashMap<String, ProtoMeta>,
    gen_meta: HashMap<String, (String, String)>,
    recipes: HashMap<String, RecipeSpec>,
    artifacts_by_type: HashMap<u16, ArtifactSpec>,
    blueprint_to_type: HashMap<String, u16>,
    animals_by_type: HashMap<u16, AnimalSpec>,
    battle_actions: HashMap<String, BattleActionSpec>,
    tag_allow_actions: HashMap<String, Vec<String>>,
    skills_by_key: HashMap<String, HashMap<String, HashMap<i32, SkillNodeSpec>>>,
    free_skill_nodes: Vec<SkillNodeSpec>,
    skill_rewards: HashMap<String, SkillRewardSpec>,
    skill_categories: HashMap<i32, SkillCategoryTable>,
    level_thresholds: Vec<i32>,
    performances_by_proto: HashMap<String, Vec<PerformanceTemplate>>,
    quests_meta: HashMap<String, QuestCatalogEntry>,
    advices: BTreeMap<String, AdviceSpec>,
    pioneer_grade_points: BTreeMap<i32, i32>,
    tags_meta: HashMap<String, TagMeta>,
    titles: HashMap<String, TitleSpec>,
    memo_count: usize,
}

impl GameCatalog {
    pub fn load(assets_dir: Option<&Path>) -> Self {
        Self::load_with_locales(assets_dir, None)
    }

    pub fn from_datapack(pack: &crate::datapack::DataPack) -> Self {
        Self::load_with_locales(pack.assets_dir().as_deref(), pack.locales_dir().as_deref())
    }

    pub fn load_with_locales(assets_dir: Option<&Path>, locales_dir: Option<&Path>) -> Self {
        let mut naturals = HashMap::new();
        let mut official_natural_gen_sets: HashMap<String, std::collections::BTreeSet<String>> =
            HashMap::new();
        let mut prototypes = HashMap::new();
        let mut gen_meta = HashMap::new();
        let mut recipes = HashMap::new();
        let mut artifacts_by_type = HashMap::new();
        let mut blueprint_to_type = HashMap::new();
        let mut animals_by_type = HashMap::new();
        let mut battle_actions = HashMap::new();
        let mut tag_allow_actions: HashMap<String, Vec<String>> = HashMap::new();
        let mut skills_by_key: HashMap<String, HashMap<String, HashMap<i32, SkillNodeSpec>>> =
            HashMap::new();
        let mut free_skill_nodes = Vec::new();
        let mut skill_rewards: HashMap<String, SkillRewardSpec> = HashMap::new();
        let mut skill_categories: HashMap<i32, SkillCategoryTable> = HashMap::new();
        let mut color_tables: HashMap<String, String> = HashMap::new();
        let mut level_thresholds: Vec<i32> = DEFAULT_LEVEL_THRESHOLDS.to_vec();
        let mut performances_by_proto: HashMap<String, Vec<PerformanceTemplate>> = HashMap::new();
        let mut quests_meta: HashMap<String, QuestCatalogEntry> = HashMap::new();
        let mut advices: BTreeMap<String, AdviceSpec> = BTreeMap::new();
        let mut pioneer_grade_points: BTreeMap<i32, i32> = BTreeMap::new();
        let mut tags_meta: HashMap<String, TagMeta> = HashMap::new();
        let mut titles: HashMap<String, TitleSpec> = HashMap::new();
        let mut memo_count = 0usize;
        let en_mo = load_english_mo(assets_dir, locales_dir);

        if let Some(dir) = assets_dir {
            if let Ok(raw) = std::fs::read_to_string(dir.join("entity_types/natural.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (k, v) in map {
                        if let Ok(et) = k.parse::<u16>() {
                            let cid = v["collectible_id"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .or_else(|| v["sprite_name"].as_str())
                                .unwrap_or("natural_resource")
                                .to_string();
                            let disp = translate_name(
                                &en_mo,
                                extract_gettext_key(&v["name"]).as_deref(),
                                &cid,
                            );
                            naturals.insert(et, (cid, disp));
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("colortable.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (cname, arr) in map {
                        if let Some(first_hex) = arr
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(Value::as_str)
                        {
                            let clean = first_hex.trim().trim_start_matches('#');
                            if !clean.is_empty() {
                                color_tables.insert(cname, clean.to_string());
                            }
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("item/prototype_data.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (proto_id, arr) in map {
                        if let Some(first) = arr.as_array().and_then(|a| a.first()) {
                            let name = translate_name(
                                &en_mo,
                                extract_gettext_key(&first["name"]).as_deref(),
                                &proto_id,
                            );
                            let icon = first["icon"]
                                .as_str()
                                .unwrap_or("icon_nat_wood_log")
                                .to_string();
                            let size = first["size"].as_i64().unwrap_or(1).max(1) as i32;
                            let mut tags = Vec::new();
                            if let Some(tag_obj) = first["tags"].as_object() {
                                for (k, v) in tag_obj {
                                    let lv = v
                                        .as_i64()
                                        .or_else(|| v.as_f64().map(|f| f.round() as i64))
                                        .or_else(|| {
                                            v.as_str().and_then(|s| {
                                                s.parse::<i64>().ok().or_else(|| {
                                                    eval_perf_formula(s, 1)
                                                        .map(|f| f.round() as i64)
                                                })
                                            })
                                        })
                                        .unwrap_or(1)
                                        .max(1) as i32;
                                    tags.push((k.clone(), lv));
                                }
                            }
                            let category = first["category"].as_str().unwrap_or("").to_string();
                            let eatable = tags.iter().any(|(k, _)| k == "eatable")
                                || category.contains("food")
                                || category.contains("medicine");
                            let resolve_color = |field: &str| -> String {
                                first[field]
                                    .as_str()
                                    .and_then(|key| {
                                        color_tables.get(key).cloned().or_else(|| {
                                            let trimmed = key.trim().trim_start_matches('#');
                                            if trimmed.len() == 6
                                                && trimmed.chars().all(|c| c.is_ascii_hexdigit())
                                            {
                                                Some(trimmed.to_string())
                                            } else {
                                                None
                                            }
                                        })
                                    })
                                    .unwrap_or_else(|| "FFFFFF".to_string())
                            };
                            let colors = [
                                resolve_color("color_r"),
                                resolve_color("color_g"),
                                resolve_color("color_b"),
                            ];
                            prototypes.insert(
                                proto_id,
                                ProtoMeta {
                                    name,
                                    icon,
                                    size,
                                    category,
                                    eatable,
                                    tags,
                                    colors,
                                },
                            );
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("item/generator_client_data.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (gid, obj) in map {
                        let name = translate_name(
                            &en_mo,
                            extract_gettext_key(&obj["name"]).as_deref(),
                            &gid,
                        );
                        let icon = obj["icon"]
                            .as_str()
                            .unwrap_or("icon_nat_wood_log")
                            .to_string();
                        gen_meta.insert(gid, (name, icon));
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("item/recipes.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (rid, obj) in map {
                        // Extract official Nexon collectible -> generator links (`source_info` type == 2)
                        // across ALL recipes (craft + process + cooking + construction).
                        if let Some(arr) = obj["slots"].as_array() {
                            for s in arr {
                                if let Some(sources) = s["source_info"].as_array() {
                                    for si in sources {
                                        if si["type"].as_i64() == Some(2) {
                                            if let (Some(cid), Some(gid)) = (
                                                si["collectible_id"].as_str().filter(|x| !x.is_empty()),
                                                si["generator_id"].as_str().filter(|x| !x.is_empty()),
                                            ) {
                                                official_natural_gen_sets
                                                    .entry(cid.to_string())
                                                    .or_default()
                                                    .insert(gid.to_string());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if obj["type"].as_i64().unwrap_or(-1) != 0 {
                            continue;
                        }
                        let Some(proto) = obj["prototype_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                        else {
                            continue;
                        };
                        let duration = obj["duration"].as_f64().unwrap_or(1.0) as f32;
                        let energy = obj["energy"]
                            .as_str()
                            .and_then(|s| s.parse::<f32>().ok())
                            .or_else(|| obj["energy"].as_f64().map(|v| v as f32))
                            .unwrap_or(5.0);
                        let category_str = obj["category"].as_str().unwrap_or("");
                        let subcat_str = obj["subcategory"].as_str().unwrap_or("");
                        let skill_category = match category_str {
                            "cook" | "cook_season2" => durango_wire::SKILL_CAT_COOKING,
                            "clothing" => durango_wire::SKILL_CAT_ARMORCRAFTING,
                            "material_process" | "process_season2" => {
                                if subcat_str == "process_build" {
                                    durango_wire::SKILL_CAT_CONSTRUCTING
                                } else {
                                    durango_wire::SKILL_CAT_PROCESS
                                }
                            }
                            _ => durango_wire::SKILL_CAT_WEAPONCRAFTING,
                        };
                        let mut slots = Vec::new();
                        if let Some(arr) = obj["slots"].as_array() {
                            for s in arr {
                                let slot_id = s["slot_id"]
                                    .as_str()
                                    .unwrap_or("base")
                                    .to_string();
                                let count_min = s["count_min"].as_u64().unwrap_or(1) as usize;
                                let count_max =
                                    s["count_max"].as_u64().unwrap_or(count_min as u64) as usize;
                                let weight = s["weight"].as_i64().unwrap_or(1).max(1) as i32;
                                let required_tags = s["required_tags"]
                                    .as_object()
                                    .map(|m| m.keys().cloned().collect())
                                    .unwrap_or_default();
                                let required_materials = s["required_materials"]
                                    .as_object()
                                    .map(|m| m.keys().cloned().collect())
                                    .unwrap_or_default();
                                slots.push(RecipeSlotSpec {
                                    slot_id,
                                    count_min,
                                    count_max: count_max.max(count_min),
                                    weight,
                                    required_tags,
                                    required_materials,
                                });
                            }
                        }
                        let deduct_modifiable_count =
                            obj["deduct_modifiable_count"].as_bool().unwrap_or(true);
                        recipes.insert(
                            rid.clone(),
                            RecipeSpec {
                                id: rid,
                                prototype_id: proto.to_string(),
                                duration,
                                energy,
                                skill_category,
                                deduct_modifiable_count,
                                slots,
                            },
                        );
                    }
                }
            }
            if let Ok(raw) = std::fs::read_to_string(dir.join("tags.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (tid, v) in map {
                        let is_minor = v["type"].as_str().unwrap_or("") == "minor";
                        let max_level = v["max_level"].as_i64().unwrap_or(100).max(1) as i32;
                        let mut modifiers = Vec::new();
                        if let Some(mods) = v["modifiers"].as_object() {
                            for (stat_key, mv) in mods {
                                let function = mv["function"].as_str().unwrap_or("incr").to_string();
                                let formula = mv["formula"].as_str().unwrap_or("").to_string();
                                if !formula.is_empty() {
                                    modifiers.push(TagModifierSpec {
                                        stat_key: stat_key.clone(),
                                        function,
                                        formula,
                                    });
                                }
                            }
                        }
                        tags_meta.insert(
                            tid.clone(),
                            TagMeta {
                                id: tid,
                                is_minor,
                                max_level,
                                modifiers,
                            },
                        );
                    }
                }
            }
            if let Ok(raw) = std::fs::read_to_string(dir.join("titles.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (tid, v) in map {
                        let mut abilities = BTreeMap::new();
                        if let Some(ab) = v["abilities"].as_object() {
                            for (ak, av) in ab {
                                if let (Ok(idx), Some(val)) = (ak.parse::<i32>(), av.as_i64()) {
                                    if val != 0 {
                                        abilities.insert(idx, val as i32);
                                    }
                                }
                            }
                        }
                        titles.insert(tid.clone(), TitleSpec { id: tid, abilities });
                    }
                }
            }
            let mut valid_models: std::collections::HashSet<String> = std::collections::HashSet::new();
            if let Ok(raw) = std::fs::read_to_string(dir.join("building/artifact_models.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for k in map.keys() {
                        valid_models.insert(k.clone());
                    }
                }
            }
            let mut blueprint_parts_map: HashMap<String, BTreeMap<String, String>> = HashMap::new();
            let mut blueprint_meta_map: HashMap<String, (String, i32, f32, Vec<RecipeSlotSpec>)> =
                HashMap::new();
            if let Ok(raw) = std::fs::read_to_string(dir.join("building/blueprints.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (bp_id, v) in map {
                        let mut parts = BTreeMap::new();
                        let mut bp_slots: Vec<RecipeSlotSpec> = Vec::new();
                        let bp_cat = v["subcategory"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .or_else(|| v["category"].as_str().filter(|s| !s.is_empty()))
                            .unwrap_or("")
                            .to_string();
                        let bp_min_lv = v["min_level"].as_i64().unwrap_or(1).max(1) as i32;
                        let bp_effort = v["effort"]
                            .as_str()
                            .and_then(|s| s.parse::<f32>().ok())
                            .or_else(|| v["effort"].as_f64().map(|f| f as f32))
                            .unwrap_or(4.0);
                        let bp_work_secs = (bp_effort * 0.25).clamp(1.0, 12.0);
                        if let Some(slots) = v["slots"].as_array() {
                            for (s_idx, slot) in slots.iter().enumerate() {
                                let sid = slot["slot_id"]
                                    .as_str()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("main");
                                let default_tag = slot["default_look_tag"].as_str().unwrap_or("");
                                let model_key = slot["looks"]
                                    .get(default_tag)
                                    .and_then(|l| l["model_key"].as_str())
                                    .or_else(|| {
                                        slot["looks"]
                                            .as_object()
                                            .and_then(|m| m.values().next())
                                            .and_then(|l| l["model_key"].as_str())
                                    });
                                if let Some(mk) = model_key.filter(|s| !s.is_empty()) {
                                    if valid_models.is_empty() || valid_models.contains(mk) {
                                        parts.insert(sid.to_string(), mk.to_string());
                                    }
                                }
                                let count = slot["count"].as_u64().unwrap_or(1).max(1) as usize;
                                let weight = slot["weight"].as_i64().unwrap_or(1).max(1) as i32;
                                let mut req_tags: Vec<String> = slot["required_tags"]
                                    .as_object()
                                    .map(|m| m.keys().cloned().collect())
                                    .unwrap_or_default();
                                req_tags.sort();
                                let mut req_mats: Vec<String> = slot["required_materials"]
                                    .as_object()
                                    .map(|m| m.keys().cloned().collect())
                                    .unwrap_or_default();
                                req_mats.sort();
                                let slot_name = if sid == "main" && s_idx > 0 {
                                    format!("slot_{s_idx}")
                                } else {
                                    sid.to_string()
                                };
                                bp_slots.push(RecipeSlotSpec {
                                    slot_id: slot_name,
                                    count_min: count,
                                    count_max: count,
                                    weight,
                                    required_tags: req_tags,
                                    required_materials: req_mats,
                                });
                            }
                        }
                        blueprint_meta_map.insert(
                            bp_id.clone(),
                            (bp_cat, bp_min_lv, bp_work_secs, bp_slots),
                        );
                        if parts.is_empty() {
                            if let Some(dl) = v["default_look"].as_str().filter(|s| !s.is_empty()) {
                                if valid_models.is_empty() || valid_models.contains(dl) {
                                    // Unity Building.Blueprint.cs:375-377 & Cheats.cs:295 resolve
                                    // default_look via Display.Parts["common"] (e.g. dock -> dock_01_wood,
                                    // bonfire -> bonfire_01_burning).
                                    let burning_key = format!("{dl}_burning");
                                    let chosen = if (bp_id.contains("bonfire")
                                        || bp_id.contains("furnace")
                                        || bp_id.contains("kiln"))
                                        && valid_models.contains(&burning_key)
                                    {
                                        burning_key
                                    } else {
                                        dl.to_string()
                                    };
                                    parts.insert("common".to_string(), chosen);
                                }
                            }
                        }
                        if parts.is_empty() && valid_models.contains(&bp_id) {
                            parts.insert("common".to_string(), bp_id.clone());
                        }
                        if !parts.is_empty() {
                            blueprint_parts_map.insert(bp_id, parts);
                        }
                    }
                }
            }

            let mut workbench_tags_map: HashMap<String, Vec<(String, i32)>> = HashMap::new();
            if let Ok(raw) = std::fs::read_to_string(dir.join("derived/workbench_tags.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    let entries = map
                        .get("โต๊ะ")
                        .and_then(|v| v.as_object())
                        .unwrap_or(&map);
                    for (bp_id, v) in entries {
                        let mut tags = Vec::new();
                        if let Some(obj) = v.as_object() {
                            for (tid, lv_val) in obj {
                                let lv = lv_val.as_i64().unwrap_or(1).max(1) as i32;
                                tags.push((tid.clone(), lv));
                            }
                        }
                        if !tags.is_empty() {
                            workbench_tags_map.insert(bp_id.clone(), tags);
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("entity_types/artifact.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (k, v) in map {
                        if let Ok(et) = k.parse::<u16>() {
                            let bp = v["__name__"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("artifact_{et}"));
                            let display_name = translate_name(
                                &en_mo,
                                extract_gettext_key(&v["name"]).as_deref(),
                                &bp,
                            );
                            let size_x = v["size"][0].as_u64().unwrap_or(1).max(1) as u16;
                            let size_y = v["size"][1].as_u64().unwrap_or(1).max(1) as u16;
                            let height = v["height"].as_i64().unwrap_or(1).max(1) as i32;
                            let comps_arr = v["components"]
                                .as_array()
                                .or_else(|| v["Components"].as_array());
                            let has_comp = |needle: &str| {
                                comps_arr.is_some_and(|arr| {
                                    arr.iter()
                                        .any(|c| c.as_str().is_some_and(|s| s.eq_ignore_ascii_case(needle)))
                                })
                            };
                            let has_workbench_entry = workbench_tags_map.contains_key(&bp);
                            let comps_rest =
                                has_comp("Shelter") || has_comp("Rest") || has_comp("Bed");
                            let is_craft = v["is_craft"].as_bool().unwrap_or(false);
                            let is_workbench = has_comp("Workbench") || has_workbench_entry;
                            let is_home = has_comp("Home");
                            let is_port = et == 7001 || bp == "dock" || has_comp("Port");
                            let is_burnable = has_comp("Burnable");
                            let is_gate = has_comp("Gate");
                            let is_container = has_comp("Inventory");
                            let is_warehouse =
                                has_comp("Warehouse") || has_comp("ClanWarehouse");
                            let is_washable = has_comp("Washable") || bp.starts_with("well_");
                            let is_warphole = et == 9450
                                || has_comp("Warphole")
                                || has_comp("PersonalRegionWarphole")
                                || has_comp("CargoWarphole")
                                || has_comp("NeutralCargoWarphole");
                            let can_rest = comps_rest || is_home;
                            let default_parts = blueprint_parts_map
                                .remove(&bp)
                                .unwrap_or_else(|| {
                                    let mut m = BTreeMap::new();
                                    if valid_models.contains(&bp) {
                                        m.insert("common".to_string(), bp.clone());
                                    }
                                    m
                                });
                            let workbench_tags = workbench_tags_map
                                .remove(&bp)
                                .unwrap_or_else(|| {
                                    if is_workbench {
                                        fallback_workbench_tags(&bp)
                                    } else {
                                        Vec::new()
                                    }
                                });
                            let (category, min_level, work_time_secs, slots) = blueprint_meta_map
                                .remove(&bp)
                                .unwrap_or_else(|| (String::new(), 1, 2.0, Vec::new()));
                            blueprint_to_type.insert(bp.clone(), et);
                            artifacts_by_type.insert(
                                et,
                                ArtifactSpec {
                                    entity_type: et,
                                    blueprint_id: bp,
                                    display_name,
                                    category,
                                    min_level,
                                    work_time_secs,
                                    size_x,
                                    size_y,
                                    height,
                                    can_rest,
                                    is_craft,
                                    is_workbench,
                                    is_home,
                                    is_port,
                                    is_burnable,
                                    is_gate,
                                    is_container,
                                    is_warehouse,
                                    is_washable,
                                    is_warphole,
                                    default_parts,
                                    workbench_tags,
                                    slots,
                                },
                            );
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("performance.json")) {
                if let Ok(Value::Object(cats)) = serde_json::from_str::<Value>(&raw) {
                    for (perf_id, proto_map) in cats {
                        let Some(proto_obj) = proto_map.as_object() else {
                            continue;
                        };
                        for (proto_id, ranges) in proto_obj {
                            let Some(range_obj) = ranges.as_object() else {
                                continue;
                            };
                            for (range_key, spec_val) in range_obj {
                                let Some(spec_obj) = spec_val.as_object() else {
                                    continue;
                                };
                                let (min_lv, max_lv) = parse_level_range_key(range_key);
                                let name = translate_name(
                                    &en_mo,
                                    spec_obj
                                        .get("name")
                                        .and_then(extract_gettext_key)
                                        .as_deref(),
                                    &perf_id,
                                );
                                let icon = spec_obj
                                    .get("icon")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let mut num_exprs = BTreeMap::new();
                                let mut strs = BTreeMap::new();
                                for (fk, fv) in spec_obj {
                                    if fk == "name" || fk == "icon" {
                                        continue;
                                    }
                                    match fv {
                                        Value::Number(n) => {
                                            if let Some(f) = n.as_f64() {
                                                num_exprs.insert(fk.clone(), format!("{f}"));
                                            }
                                        }
                                        Value::String(s) => {
                                            let trimmed = s.trim();
                                            if looks_like_numeric_formula(trimmed) {
                                                num_exprs.insert(fk.clone(), trimmed.to_string());
                                            } else if !trimmed.is_empty() && trimmed != "None" {
                                                strs.insert(fk.clone(), trimmed.to_string());
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                performances_by_proto
                                    .entry(proto_id.clone())
                                    .or_default()
                                    .push(PerformanceTemplate {
                                        id: perf_id.clone(),
                                        name,
                                        icon,
                                        min_level: min_lv,
                                        max_level: max_lv,
                                        num_exprs,
                                        strs,
                                    });
                            }
                        }
                    }
                }
            }
            let mut animal_motions: HashMap<
                u16,
                (String, String, String, String, String, Vec<String>),
            > = HashMap::new();
            if let Ok(raw) =
                std::fs::read_to_string(dir.join("derived/animal_motions.json"))
            {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (k, v) in map {
                        if let Ok(et) = k.parse::<u16>() {
                            let stand = v["stand"]
                                .as_str()
                                .or_else(|| v["idle"].as_str())
                                .or_else(|| v["battle_stand"].as_str())
                                .unwrap_or("Stand")
                                .to_string();
                            let mv = v["move"]
                                .as_str()
                                .unwrap_or(&stand)
                                .to_string();
                            let dead = v["dead"]
                                .as_str()
                                .unwrap_or(&stand)
                                .to_string();
                            let battle_stand = v["battle_stand"]
                                .as_str()
                                .or_else(|| v["battle_idle"].as_str())
                                .unwrap_or(&stand)
                                .to_string();
                            let mut attacks: Vec<String> = v["attacks"]
                                .as_array()
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|x| x.as_str().map(str::to_string))
                                        .collect()
                                })
                                .unwrap_or_default();
                            let attack = v["attack_normal"]
                                .as_str()
                                .map(str::to_string)
                                .or_else(|| attacks.first().cloned())
                                .unwrap_or_else(|| battle_stand.clone());
                            if attacks.is_empty() {
                                attacks.push(attack.clone());
                            }
                            animal_motions
                                .insert(et, (stand, mv, dead, battle_stand, attack, attacks));
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("entity_types/animal.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (k, v) in map {
                        if let Ok(et) = k.parse::<u16>() {
                            let raw_id = v["__name__"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("animal_{et}"));
                            let name = translate_name(
                                &en_mo,
                                extract_gettext_key(&v["name"]).as_deref(),
                                &raw_id,
                            );
                            let base_scale = v["represent_scale"]
                                .as_f64()
                                .map(|f| f as f32)
                                .filter(|&f| f > 0.1)
                                .unwrap_or(1.0);
                            let size_level = v["size_level"].as_i64().unwrap_or(2).clamp(1, 7) as i32;
                            let difficulty = v["difficulty"].as_f64().unwrap_or(1.0) as f32;
                            let rep_lv = v["represent_combat_level"].as_i64().unwrap_or(1).clamp(1, 80) as i32;
                            let min_level = v["combat_level_ranges"][0]
                                .as_i64()
                                .unwrap_or(rep_lv as i64)
                                .max(rep_lv as i64)
                                .clamp(1, 80) as i32;
                            let max_level = v["combat_level_ranges"][1]
                                .as_i64()
                                .unwrap_or(min_level as i64)
                                .clamp(min_level as i64, 80) as i32;
                            let kind_str = v["type"].as_str().unwrap_or("");
                            let (
                                spawn_role,
                                biome_mask,
                                min_island_level,
                                is_aggressive,
                                herd_parent_raw,
                            ) = classify_animal_ecology(
                                &raw_id,
                                kind_str,
                                size_level,
                                difficulty,
                                min_level,
                            );
                            let wild_eligible = matches!(
                                spawn_role,
                                AnimalSpawnRole::StarterTamed | AnimalSpawnRole::WildAdult
                            );
                            let attack_cooltime = v["attack_cooltime"]
                                .as_f64()
                                .map(|f| (f as f32).clamp(1.2, 5.0))
                                .unwrap_or(2.2);
                            let max_hp = v["life_max"]
                                .as_f64()
                                .map(|f| f as f32)
                                .or_else(|| {
                                    v["life_max"]
                                        .as_str()
                                        .and_then(|s| eval_perf_formula(s, min_level))
                                })
                                .or_else(|| {
                                    v["body_parts"]["body"]["max_hp"].as_f64().map(|f| f as f32)
                                })
                                .filter(|&f| f >= 10.0)
                                .map(|f| f.clamp(20.0, 25000.0))
                                .unwrap_or(60.0);
                            let attack_damage = v["attack"]
                                .as_f64()
                                .map(|f| f.round() as i32)
                                .or_else(|| {
                                    v["attack"].as_str().and_then(|s| {
                                        eval_perf_formula(s, min_level).map(|f| f.round() as i32)
                                    })
                                })
                                .unwrap_or_else(|| (max_hp * 0.22).round() as i32)
                                .clamp(5, 300);
                            let (
                                stand_motion,
                                move_motion,
                                dead_motion,
                                battle_stand_motion,
                                attack_motion,
                                attacks,
                            ) = animal_motions.remove(&et).unwrap_or_else(|| {
                                (
                                    "Para_Stand".into(),
                                    "Para_Walk".into(),
                                    "Para_Die".into(),
                                    "Para_BattleStand".into(),
                                    "Para_Attack_Stamp".into(),
                                    vec!["Para_Attack_Stamp".into()],
                                )
                            });
                            animals_by_type.insert(
                                et,
                                AnimalSpec {
                                    entity_type: et,
                                    raw_id,
                                    name,
                                    max_hp,
                                    base_scale,
                                    size_level,
                                    difficulty,
                                    min_island_level,
                                    min_level,
                                    max_level,
                                    is_aggressive,
                                    wild_eligible,
                                    spawn_role,
                                    biome_mask,
                                    herd_parent_raw,
                                    attack_cooltime,
                                    stand_motion,
                                    move_motion,
                                    dead_motion,
                                    battle_stand_motion,
                                    attack_motion,
                                    attacks,
                                    attack_damage,
                                    life_max_formula: v["life_max"].as_str().map(ToString::to_string),
                                    attack_formula: v["attack"].as_str().map(ToString::to_string),
                                },
                            );
                        }
                    }
                }
            }

            if let Ok(raw) =
                std::fs::read_to_string(dir.join("player/player_battle_actions.json"))
            {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (aid, v) in map {
                        let stamina = v["meta"]["stamina"].as_i64().unwrap_or(10) as i32;
                        let cooltime = v["meta"]["cooltime"].as_f64().unwrap_or(0.8) as f32;
                        let has_atk = v["attack_info"]
                            .as_array()
                            .is_some_and(|a| !a.is_empty());
                        let bonus = v["attack_info"][0]["damage_bonus"]
                            .as_f64()
                            .unwrap_or(1.0) as f32;
                        let is_dodge = !has_atk || aid.ends_with("_dodge");
                        let damage = if is_dodge {
                            0
                        } else {
                            ((30.0 * bonus).round() as i32).max(15)
                        };
                        let is_ranged = aid.starts_with("ranged_");
                        let default_range = if is_ranged { 2400.0 } else { 600.0 };
                        let use_range = v["meta"]["use_range"]
                            .as_f64()
                            .map(|r| {
                                if is_ranged {
                                    (r as f32).max(default_range)
                                } else {
                                    ((r as f32) + 220.0).clamp(320.0, 600.0)
                                }
                            })
                            .unwrap_or(default_range);
                        battle_actions.insert(
                            aid.clone(),
                            BattleActionSpec {
                                id: aid,
                                stamina,
                                cooltime,
                                damage,
                                is_dodge,
                                use_range,
                            },
                        );
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("tag_allow_actions.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (tag_id, v) in map {
                        let mut list = Vec::new();
                        for field in ["default_actions", "skill_actions"] {
                            if let Some(arr) = v[field].as_array() {
                                for item in arr {
                                    if let Some(aid) = item.as_str() {
                                        if !list.iter().any(|x| x == aid) {
                                            list.push(aid.to_string());
                                        }
                                    }
                                }
                            }
                        }
                        if !list.is_empty() {
                            tag_allow_actions.insert(tag_id, list);
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("skill/skills.json")) {
                if let Ok(Value::Object(cat_map)) = serde_json::from_str::<Value>(&raw) {
                    for (cat_key, cat_val) in cat_map {
                        let Ok(cat_id) = cat_key.parse::<i32>() else {
                            continue;
                        };
                        let Some(skills_obj) = cat_val.as_object() else {
                            continue;
                        };
                        for (skill_id, sub_val) in skills_obj {
                            let Some(subs_obj) = sub_val.as_object() else {
                                continue;
                            };
                            for (sub_id, levels_val) in subs_obj {
                                let Some(levels_arr) = levels_val.as_array() else {
                                    continue;
                                };
                                for (idx, entry) in levels_arr.iter().enumerate() {
                                    let level = (idx as i32) + 1;
                                    let category = entry["category"]
                                        .as_i64()
                                        .map(|v| v as i32)
                                        .unwrap_or(cat_id);
                                    let category_level = entry["category_level"]
                                        .as_i64()
                                        .unwrap_or(1)
                                        as i32;
                                    let skill_point = entry["skill_point"]
                                        .as_i64()
                                        .unwrap_or(1)
                                        .max(0)
                                        as i32;
                                    let untrain_disabled = entry["untrain_disabled"]
                                        .as_bool()
                                        .unwrap_or(false);
                                    let rewards: Vec<String> = entry["rewards"]
                                        .as_array()
                                        .map(|arr| {
                                            arr.iter()
                                                .filter_map(|v| v.as_str().map(str::to_string))
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    let node = SkillNodeSpec {
                                        category,
                                        skill_id: skill_id.clone(),
                                        sub_id: sub_id.clone(),
                                        level,
                                        category_level,
                                        skill_point,
                                        untrain_disabled,
                                        rewards,
                                    };
                                    if skill_point == 0 {
                                        free_skill_nodes.push(node.clone());
                                    }
                                    skills_by_key
                                        .entry(skill_id.clone())
                                        .or_default()
                                        .entry(sub_id.clone())
                                        .or_default()
                                        .insert(level, node);
                                }
                            }
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("skill/rewards.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (rid, obj) in map {
                        let recipe_ids: Vec<String> = obj["recipe_ids"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let blueprint_ids: Vec<String> = obj["blueprint_ids"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        if !recipe_ids.is_empty() || !blueprint_ids.is_empty() {
                            skill_rewards.insert(
                                rid,
                                SkillRewardSpec {
                                    recipe_ids,
                                    blueprint_ids,
                                },
                            );
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("skill/categories.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (cat_key, obj) in map {
                        let Ok(cat_id) = cat_key.parse::<i32>() else {
                            continue;
                        };
                        let mut exp_needed = BTreeMap::new();
                        if let Some(em) = obj["exp_needed"].as_object() {
                            for (lk, lv) in em {
                                if let (Ok(k), Some(v)) = (lk.parse::<i32>(), lv.as_i64()) {
                                    exp_needed.insert(k, v as i32);
                                }
                            }
                        }
                        let mut research_times = BTreeMap::new();
                        if let Some(rm) = obj["research_times"].as_object() {
                            for (lk, lv) in rm {
                                if let (Ok(k), Some(v)) = (lk.parse::<i32>(), lv.as_i64()) {
                                    research_times.insert(k, v.max(0) as i32);
                                }
                            }
                        }
                        skill_categories.insert(
                            cat_id,
                            SkillCategoryTable {
                                exp_needed,
                                research_times,
                            },
                        );
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("statistics/player.json")) {
                if let Ok(obj) = serde_json::from_str::<Value>(&raw) {
                    if let Some(arr) = obj["level_thresholds"].as_array() {
                        let parsed: Vec<i32> = arr
                            .iter()
                            .filter_map(|v| v.as_i64().map(|n| n as i32))
                            .collect();
                        if parsed.len() >= 60 {
                            level_thresholds = parsed;
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("quests/quests_for_client.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (qid, v) in map {
                        let cat = v["category"].as_str().unwrap_or("story").to_string();
                        let order = v["order"].as_i64().unwrap_or(100) as i32;
                        let quest_type = v["quest_type"].as_i64().unwrap_or(2) as i32;
                        let auto_finish = v["auto_finish"].as_bool().unwrap_or(true);
                        let title = translate_name(
                            &en_mo,
                            extract_gettext_key(&v["subject"]).as_deref(),
                            &qid,
                        );
                        quests_meta.insert(
                            qid.clone(),
                            QuestCatalogEntry {
                                id: qid,
                                category: cat,
                                order,
                                quest_type,
                                auto_finish,
                                title,
                            },
                        );
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("advices.json")) {
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                    for (aid, v) in map {
                        let category = v["category"].as_str().unwrap_or("").to_string();
                        let reward_title_id = v["reward_title_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&aid)
                            .to_string();
                        let skills = v["skills"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|s| {
                                        let skill_id = s["skill_id"].as_str()?.to_string();
                                        let sub_id = s["sub_id"]
                                            .as_str()
                                            .filter(|x| !x.is_empty())
                                            .unwrap_or("__base__")
                                            .to_string();
                                        let level = s["level"].as_i64().unwrap_or(1).max(1) as i32;
                                        Some(AdviceSkillReq {
                                            skill_id,
                                            sub_id,
                                            level,
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let reward_items = v["reward_items"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|it| {
                                        let proto = it["prototype_id"].as_str()?.to_string();
                                        let level = it["level"].as_i64().unwrap_or(1).max(1) as i32;
                                        let count = it["count"].as_i64().unwrap_or(1).max(1) as i32;
                                        Some(AdviceRewardItem {
                                            prototype_id: proto,
                                            level,
                                            count,
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        advices.insert(
                            aid.clone(),
                            AdviceSpec {
                                id: aid,
                                category,
                                reward_title_id,
                                skills,
                                reward_items,
                            },
                        );
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("pioneer.json")) {
                if let Ok(obj) = serde_json::from_str::<Value>(&raw) {
                    if let Some(gp) = obj["grade_point"].as_object() {
                        for (k, v) in gp {
                            if let (Ok(grade), Some(pts)) = (k.parse::<i32>(), v.as_i64()) {
                                pioneer_grade_points.insert(grade, pts as i32);
                            }
                        }
                    }
                }
            }

            if let Ok(raw) = std::fs::read_to_string(dir.join("memos.json")) {
                if let Ok(obj) = serde_json::from_str::<Value>(&raw) {
                    if let Some(m) = obj["memos"].as_object() {
                        memo_count = m.len();
                    }
                }
            }
        }
        if pioneer_grade_points.is_empty() {
            for (g, pts) in [(2, 100), (3, 1458), (4, 2809), (5, 5305), (6, 7394)] {
                pioneer_grade_points.insert(g, pts);
            }
        }
        if advices.is_empty() {
            advices.insert(
                "combat_basic_1".into(),
                AdviceSpec {
                    id: "combat_basic_1".into(),
                    category: "combat".into(),
                    reward_title_id: "combat_basic_1".into(),
                    skills: Vec::new(),
                    reward_items: vec![AdviceRewardItem {
                        prototype_id: "stone_blade".into(),
                        level: 10,
                        count: 1,
                    }],
                },
            );
        }

        // Built-in starter fallbacks for headless unit tests
        recipes.entry("stone_knife".into()).or_insert_with(|| RecipeSpec {
            id: "stone_knife".into(),
            prototype_id: "tool_stone_knife".into(),
            duration: 1.0,
            energy: 5.0,
            skill_category: durango_wire::SKILL_CAT_WEAPONCRAFTING,
            deduct_modifiable_count: true,
            slots: vec![RecipeSlotSpec {
                slot_id: "material".into(),
                count_min: 1,
                count_max: 2,
                weight: 1,
                required_tags: Vec::new(),
                required_materials: Vec::new(),
            }],
        });
        blueprint_to_type.entry("tent".into()).or_insert(6151);
        artifacts_by_type.entry(6151).or_insert_with(|| ArtifactSpec {
            entity_type: 6151,
            blueprint_id: "tent".into(),
            display_name: "Camp Tent".into(),
            category: "temp_residence".into(),
            min_level: 1,
            work_time_secs: 3.0,
            size_x: 2,
            size_y: 2,
            height: 1,
            can_rest: true,
            is_craft: true,
            is_workbench: false,
            is_home: true,
            is_port: false,
            is_burnable: false,
            is_gate: false,
            is_container: false,
            is_warehouse: false,
            is_washable: false,
            is_warphole: false,
            default_parts: BTreeMap::from([("main".into(), "tent".into())]),
            workbench_tags: Vec::new(),
            slots: Vec::new(),
        });
        blueprint_to_type.entry("dock".into()).or_insert(7001);
        artifacts_by_type.entry(7001).or_insert_with(|| ArtifactSpec {
            entity_type: 7001,
            blueprint_id: "dock".into(),
            display_name: "Harbor".into(),
            category: "harbor".into(),
            min_level: 1,
            work_time_secs: 2.0,
            size_x: 3,
            size_y: 3,
            height: 1,
            can_rest: false,
            is_craft: false,
            is_workbench: false,
            is_home: false,
            is_port: true,
            is_burnable: false,
            is_gate: false,
            is_container: false,
            is_warehouse: false,
            is_washable: false,
            is_warphole: false,
            default_parts: BTreeMap::from([("common".into(), "dock_01_wood".into())]),
            workbench_tags: Vec::new(),
            slots: Vec::new(),
        });
        for (et, name, hp, sz, aggro, cd, stand, mv, dead, bstand, atk, dmg) in [
            (
                2048u16,
                "iguanodon",
                60.0f32,
                4i32,
                false,
                2.2f32,
                "Para_Stand",
                "Para_Walk",
                "Para_Die",
                "Para_BattleStand",
                "Para_Attack_Stamp",
                14i32,
            ),
            (
                2051u16,
                "raptor_coward",
                50.0f32,
                2i32,
                false,
                1.7f32,
                "Raptor_Stand",
                "Raptor_Walk",
                "Raptor_Die",
                "Raptor_BattleStand",
                "Raptor_Attack",
                12i32,
            ),
            (
                2001u16,
                "raptor",
                55.0f32,
                2i32,
                true,
                1.7f32,
                "Raptor_Stand",
                "Raptor_Walk",
                "Raptor_Die",
                "Raptor_BattleStand",
                "Raptor_Attack",
                15i32,
            ),
            (
                2056u16,
                "macrauchenia",
                70.0f32,
                2i32,
                false,
                2.5f32,
                "Macrau_Stand",
                "Macrau_Walk",
                "Macrau_Die",
                "Macrau_BattleStand",
                "Macrau_Attack_Kick",
                16i32,
            ),
            (
                2138u16,
                "white_smilodon",
                85.0f32,
                2i32,
                true,
                1.8f32,
                "Smilodon_Stand",
                "Smilodon_Walk",
                "Smilodon_Die",
                "Smilodon_BattleStand",
                "Smilodon_Attack",
                20i32,
            ),
        ] {
            animals_by_type.entry(et).or_insert_with(|| AnimalSpec {
                entity_type: et,
                raw_id: name.into(),
                name: name.into(),
                max_hp: hp,
                base_scale: 1.0,
                size_level: sz,
                difficulty: if aggro { 2.0 } else { 1.0 },
                min_island_level: if aggro { 15 } else { 1 },
                min_level: 1,
                max_level: 10,
                is_aggressive: aggro,
                wild_eligible: true,
                spawn_role: if sz <= 2 && !aggro {
                    AnimalSpawnRole::StarterTamed
                } else {
                    AnimalSpawnRole::WildAdult
                },
                biome_mask: BIOME_ANY,
                herd_parent_raw: None,
                attack_cooltime: cd,
                stand_motion: stand.into(),
                move_motion: mv.into(),
                dead_motion: dead.into(),
                battle_stand_motion: bstand.into(),
                attack_motion: atk.into(),
                attacks: vec![atk.into()],
                attack_damage: dmg,
                life_max_formula: None,
                attack_formula: None,
            });
        }
        for (id, stamina, cooltime, damage, is_dodge, use_range) in [
            ("barehand_default_a", 10, 0.8f32, 30, false, 600.0f32),
            ("barehand_default_b", 10, 0.8f32, 30, false, 600.0f32),
            ("barehand_kick_a", 12, 1.5f32, 24, false, 600.0f32),
            ("barehand_kick_b", 12, 1.5f32, 24, false, 600.0f32),
            ("barehand_smash", 18, 3.0f32, 45, false, 600.0f32),
            ("barehand_combination", 20, 4.0f32, 50, false, 600.0f32),
            ("barehand_dodge", 35, 1.0f32, 0, true, 600.0f32),
            ("melee_tackle", 15, 3.0f32, 30, false, 600.0f32),
            ("onehand_default_a", 12, 0.9f32, 45, false, 600.0f32),
            ("onehand_default_b", 12, 0.9f32, 45, false, 600.0f32),
            ("onehand_default_c", 12, 0.9f32, 45, false, 600.0f32),
            ("onehand_dodge", 35, 1.0f32, 0, true, 600.0f32),
            ("onehand_smash", 20, 3.5f32, 65, false, 600.0f32),
            ("onehand_flurry", 22, 4.0f32, 55, false, 600.0f32),
            ("onehand_stab", 18, 3.0f32, 55, false, 600.0f32),
        ] {
            battle_actions
                .entry(id.into())
                .or_insert_with(|| BattleActionSpec {
                    id: id.into(),
                    stamina,
                    cooltime,
                    damage,
                    is_dodge,
                    use_range,
                });
        }
        tag_allow_actions.entry("bare_hands".into()).or_insert_with(|| {
            vec![
                "barehand_default_a".into(),
                "barehand_default_b".into(),
                "barehand_dodge".into(),
                "barehand_kick_a".into(),
                "barehand_kick_b".into(),
                "barehand_smash".into(),
                "barehand_combination".into(),
                "melee_tackle".into(),
            ]
        });
        tag_allow_actions
            .entry("sword_onehand".into())
            .or_insert_with(|| {
                vec![
                    "onehand_default_a".into(),
                    "onehand_default_b".into(),
                    "onehand_default_c".into(),
                    "onehand_dodge".into(),
                    "onehand_smash".into(),
                    "onehand_flurry".into(),
                    "onehand_stab".into(),
                    "melee_tackle".into(),
                ]
            });

        if !naturals.is_empty() || recipes.len() > 1 || artifacts_by_type.len() > 1 {
            tracing::info!(
                naturals = naturals.len(),
                prototypes = prototypes.len(),
                generators = gen_meta.len(),
                recipes = recipes.len(),
                artifacts = artifacts_by_type.len(),
                animals = animals_by_type.len(),
                battle_actions = battle_actions.len(),
                tag_allow_actions = tag_allow_actions.len(),
                skills = skills_by_key
                    .values()
                    .map(|subs| subs.values().map(HashMap::len).sum::<usize>())
                    .sum::<usize>(),
                free_skills = free_skill_nodes.len(),
                skill_rewards = skill_rewards.len(),
                level_thresholds = level_thresholds.len(),
                "loaded game gathering, crafting, building, wildlife & skill catalog from assets"
            );
        }

        let official_natural_generators: HashMap<String, Vec<String>> = official_natural_gen_sets
            .into_iter()
            .map(|(k, set)| (k, set.into_iter().collect()))
            .collect();

        Self {
            naturals,
            official_natural_generators,
            prototypes,
            gen_meta,
            recipes,
            artifacts_by_type,
            blueprint_to_type,
            animals_by_type,
            battle_actions,
            tag_allow_actions,
            skills_by_key,
            free_skill_nodes,
            skill_rewards,
            skill_categories,
            level_thresholds,
            performances_by_proto,
            quests_meta,
            advices,
            pioneer_grade_points,
            tags_meta,
            titles,
            memo_count,
        }
    }

    pub fn quest_meta(&self, quest_id: &str) -> Option<&QuestCatalogEntry> {
        self.quests_meta.get(quest_id)
    }

    pub fn has_loaded_quests(&self) -> bool {
        !self.quests_meta.is_empty()
    }

    pub fn all_advices(&self) -> &BTreeMap<String, AdviceSpec> {
        &self.advices
    }

    pub fn advice_spec(&self, id: &str) -> Option<&AdviceSpec> {
        self.advices.get(id)
    }

    pub fn title_abilities(&self, title_id: &str) -> BTreeMap<i32, i32> {
        if let Some(t) = self.titles.get(title_id) {
            return t.abilities.clone();
        }
        // Headless fallback for unit tests without assets/titles.json
        let mut m = BTreeMap::new();
        match title_id {
            "level_2" => {
                m.insert(0, 1);
                m.insert(2, 1);
            }
            "level_5" => {
                m.insert(0, 2);
                m.insert(2, 2);
            }
            "level_10" => {
                m.insert(0, 3);
                m.insert(2, 3);
            }
            "grade_1" => {
                m.insert(2, 7);
                m.insert(6, 3);
            }
            _ => {}
        }
        m
    }

    pub fn titles_for_milestones(&self, level: i32, pioneer_grade: i32) -> Vec<&'static str> {
        let mut out = Vec::new();
        for (req, tid) in [(2, "level_2"), (5, "level_5"), (10, "level_10")] {
            if level >= req && (self.titles.is_empty() || self.titles.contains_key(tid)) {
                out.push(tid);
            }
        }
        for (req, tid) in [
            (1, "grade_1"),
            (2, "grade_2"),
            (3, "grade_3"),
            (4, "grade_4"),
        ] {
            if pioneer_grade >= req && (self.titles.is_empty() || self.titles.contains_key(tid)) {
                out.push(tid);
            }
        }
        out
    }

    /// Official Nexon `clan.json` Lv.2..25 XP thresholds (clamped 1..=25).
    pub fn clan_level_from_exp(&self, exp: i64) -> i32 {
        const CLAN_THRESHOLDS: [i64; 24] = [
            30_958, 140_728, 408_500, 968_964, 2_047_646, 4_016_401, 7_480_457, 13_414_311,
            23_372_897, 39_818_314, 66_623_441, 96_638_763, 129_945_627, 166_620_941, 206_737_717,
            250_365_521, 297_570_846, 348_417_413, 402_966_448, 461_276_896, 523_405_625,
            589_407_591, 659_335_988, 733_242_379,
        ];
        let mut lv = 1i32;
        for &req in &CLAN_THRESHOLDS {
            if exp >= req {
                lv += 1;
            } else {
                break;
            }
        }
        lv.clamp(1, 25)
    }

    pub fn clan_member_capacity(clan_level: i32) -> usize {
        match clan_level.clamp(1, 25) {
            1..=4 => 10,
            5..=9 => 20,
            10..=14 => 30,
            15..=19 => 40,
            20..=24 => 50,
            _ => 55,
        }
    }

    pub fn clan_research_effect(research_id: &str) -> Option<(&'static str, f64)> {
        match research_id {
            "plant" => Some(("clan_gathering_plant", 86_400.0)),
            "mine" => Some(("clan_gathering_mine", 86_400.0)),
            "animal" => Some(("clan_gathering_animal", 86_400.0)),
            "tool" => Some(("clan_craft_tool", 86_400.0)),
            "clothes" => Some(("clan_craft_clothes", 86_400.0)),
            "cook" => Some(("clan_craft_cook", 86_400.0)),
            "construction" => Some(("clan_craft_construction", 86_400.0)),
            "survival" => Some(("clan_adventure_survival", 86_400.0)),
            "ecology" => Some(("clan_adventure_ecology", 86_400.0)),
            "attack" => Some(("clan_combat_attack", 86_400.0)),
            "defense" => Some(("clan_combat_defense", 86_400.0)),
            "recovery" => Some(("clan_combat_recovery", 86_400.0)),
            "advancedbattle" => Some(("advanced_battle_research", 86_400.0)),
            "advancedcapture" => Some(("advanced_taming_research", 7_200.0)),
            "advancedgathering" => Some(("advanced_gathering_research", 7_200.0)),
            _ => None,
        }
    }

    pub fn pioneer_grade_for_points(&self, points: i32, level: i32) -> i32 {
        let mut grade = 1i32;
        for (&g, &req) in &self.pioneer_grade_points {
            if points >= req && g > grade {
                grade = g;
            }
        }
        grade.max(level.clamp(1, 60) / 10 + 1).clamp(1, 15)
    }

    pub fn next_pioneer_grade_points(&self, grade: i32) -> i32 {
        self.pioneer_grade_points
            .get(&(grade + 1))
            .copied()
            .unwrap_or_else(|| (grade + 1) * 1500)
    }

    pub fn has_animal(&self, entity_type: u16) -> bool {
        self.animals_by_type.contains_key(&entity_type)
    }

    pub fn has_natural(&self, entity_type: u16) -> bool {
        self.naturals.contains_key(&entity_type)
    }

    /// Static Quest Solvability Validator for Track 1 + Track 2 (`story`) + Track 3 Slice (`sunset` Ch.1-2).
    /// Verifies every required region template, story target animal/natural/artifact, advice, and memo exists.
    pub fn validate_story_solvability(
        &self,
        known_regions: &[crate::state::RegionTemplateMeta],
    ) -> Result<StoryValidationReport, Vec<String>> {
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        let slice_ids = crate::quests::vertical_slice_quest_ids();

        for &qid in slice_ids {
            if self.has_loaded_quests() && !self.quests_meta.contains_key(qid) {
                errors.push(format!("quest '{qid}' missing from quests_for_client.json"));
            }
        }

        // Verify required story & progression regions are registered in KNOWN_REGION_TEMPLATES
        let required_regions = [
            "tamed-grassland-lv10-01",
            "unstable-savanna-lv15-01",
            "unstable-tropical-story-ch1",
            "unstable-snow-lv20-01",
            "unstable-tropical-lv25-01",
            "unstable-tundra-lv30-01",
            "unstable-desert-lv35-01",
            "urban-temperate-lv40-01",
            "unstable-snow-lv50-01",
            "unstable-tundra-lv55-01",
            "unstable-swamp-lv60-01",
            "unstable-volcanic-lv60-01",
        ];
        let mut region_ok = 0usize;
        for &code in &required_regions {
            if known_regions.iter().any(|r| r.zone_code == code) {
                region_ok += 1;
            } else {
                errors.push(format!("required story region '{code}' missing from KNOWN_REGION_TEMPLATES"));
            }
        }

        // When full assets are loaded, verify Sunset Ch.1 animal/naturals and advices exist
        let mut animals_ok = 0usize;
        if self.has_loaded_quests() {
            if self.has_animal(2138) {
                animals_ok += 1;
            } else {
                errors.push("missing White-Furred Smilodon animal_type=2138 in catalog".into());
            }
            for nat_id in [11226u16, 11227, 11228] {
                if !self.has_natural(nat_id) {
                    warnings.push(format!("natural_type={nat_id} not in natural.json (using synthesized fallback)"));
                }
            }
            if self.advices.is_empty() {
                errors.push("advices.json loaded empty".into());
            }
            if self.memo_count == 0 {
                warnings.push("memos.json has 0 top-level memo series".into());
            }
        }

        if errors.is_empty() {
            Ok(StoryValidationReport {
                checked_quests: slice_ids.len(),
                validated_regions: region_ok,
                validated_animals: animals_ok,
                warnings,
            })
        } else {
            Err(errors)
        }
    }

    pub fn has_loaded_skills(&self) -> bool {
        !self.skills_by_key.is_empty()
    }

    pub fn free_skill_nodes(&self) -> &[SkillNodeSpec] {
        &self.free_skill_nodes
    }

    /// Official cumulative XP required to reach `level` (Lv 1 = 0, Lv 2 = 11, Lv 15 = 1784).
    pub fn exp_for_level(&self, level: i32) -> i32 {
        if level <= 1 {
            return 0;
        }
        let idx = (level - 2) as usize;
        self.level_thresholds
            .get(idx)
            .copied()
            .or_else(|| self.level_thresholds.last().copied())
            .unwrap_or(0)
    }

    /// Official level corresponding to cumulative `exp` (capped at 60).
    pub fn level_from_exp(&self, exp: i32) -> i32 {
        let mut lv = 1i32;
        for &threshold in self.level_thresholds.iter().take(59) {
            if exp >= threshold {
                lv += 1;
            } else {
                break;
            }
        }
        lv.clamp(1, 60)
    }

    /// Cumulative XP cap at Lv 60.
    pub fn exp_cap(&self) -> i32 {
        self.exp_for_level(60)
    }

    /// Action-weighted XP grant matching C# `Player.Skills.cs` (`~40 weighted actions per level`).
    pub fn exp_per_action(&self, current_level: i32, weight: i32) -> i32 {
        let lv = current_level.clamp(1, 59);
        let span = (self.exp_for_level(lv + 1) - self.exp_for_level(lv)).max(11);
        let per_unit = (span / 40).max(1);
        per_unit.saturating_mul(weight.max(1))
    }

    /// Resolves all recipe IDs unlocked by the player's learned skills (via `rewards.json`),
    /// always including starter fallback recipes when running without full assets.
    pub fn unlocked_recipe_ids(&self, learned: &[(String, String, i32)]) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for (skill_id, sub_id, max_lv) in learned {
            let norm_sub = if sub_id.is_empty() { "__base__" } else { sub_id.as_str() };
            for lv in 1..=(*max_lv) {
                if let Some(node) = self
                    .skills_by_key
                    .get(skill_id.as_str())
                    .and_then(|subs| subs.get(norm_sub))
                    .and_then(|lvs| lvs.get(&lv))
                {
                    for rid in &node.rewards {
                        if let Some(rew) = self.skill_rewards.get(rid) {
                            for rec_id in &rew.recipe_ids {
                                if self.recipes.contains_key(rec_id) {
                                    set.insert(rec_id.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
        if !self.has_loaded_skills() {
            for rid in self.recipes.keys() {
                set.insert(rid.clone());
            }
        }
        set.into_iter().collect()
    }

    /// Resolves all craftable building blueprint IDs unlocked by the player's learned skills
    /// (matching C# `Player.cs:HandleGetArtifactBlueprintsMsg`: `is_craft && unlocked`).
    pub fn unlocked_blueprint_ids(&self, learned: &[(String, String, i32)]) -> Vec<String> {
        let mut unlocked = std::collections::HashSet::new();
        for (skill_id, sub_id, max_lv) in learned {
            let norm_sub = if sub_id.is_empty() { "__base__" } else { sub_id.as_str() };
            for lv in 1..=(*max_lv) {
                if let Some(node) = self
                    .skills_by_key
                    .get(skill_id.as_str())
                    .and_then(|subs| subs.get(norm_sub))
                    .and_then(|lvs| lvs.get(&lv))
                {
                    for rid in &node.rewards {
                        if let Some(rew) = self.skill_rewards.get(rid) {
                            for bp_id in &rew.blueprint_ids {
                                unlocked.insert(bp_id.clone());
                            }
                        }
                    }
                }
            }
        }
        let mut out = std::collections::BTreeSet::new();
        if !self.has_loaded_skills() {
            for spec in self.artifacts_by_type.values() {
                if spec.is_craft {
                    out.insert(spec.blueprint_id.clone());
                }
            }
        } else {
            for spec in self.artifacts_by_type.values() {
                if spec.is_craft && unlocked.contains(&spec.blueprint_id) {
                    out.insert(spec.blueprint_id.clone());
                }
            }
        }
        out.into_iter().collect()
    }

    pub fn find_skill_node(&self, skill_id: &str, sub_id: &str, level: i32) -> Option<SkillNodeSpec> {
        let norm_sub = if sub_id.is_empty() { "__base__" } else { sub_id };
        self.skills_by_key
            .get(skill_id)
            .and_then(|subs| subs.get(norm_sub))
            .and_then(|lvs| lvs.get(&level))
            .cloned()
    }

    pub fn resolve_skill_node(&self, skill_id: &str, sub_id: &str, level: i32) -> SkillNodeSpec {
        let norm_sub = if sub_id.is_empty() { "__base__" } else { sub_id };
        if let Some(spec) = self
            .skills_by_key
            .get(skill_id)
            .and_then(|subs| subs.get(norm_sub))
            .and_then(|lvs| lvs.get(&level))
        {
            return spec.clone();
        }
        // Fallback for minimal test runs without assets_dir
        let cat = if skill_id.contains("gather") {
            7
        } else if skill_id.contains("construct") {
            12
        } else if skill_id.contains("butcher") {
            5
        } else if skill_id.contains("weapon") || skill_id.contains("craft") {
            9
        } else {
            0
        };
        SkillNodeSpec {
            category: cat,
            skill_id: skill_id.to_string(),
            sub_id: norm_sub.to_string(),
            level: level.max(1),
            category_level: 1,
            skill_point: 1,
            untrain_disabled: false,
            rewards: Vec::new(),
        }
    }

    pub fn skill_exp_needed(&self, category: i32, level: i32) -> i32 {
        let lv = level.clamp(1, 59);
        if let Some(tbl) = self.skill_categories.get(&category) {
            if let Some(&v) = tbl.exp_needed.get(&lv) {
                return v.max(1);
            }
        }
        // Official fallback curve matching assets/skill/categories.json
        match lv {
            1..=3 => 1,
            4..=9 => 2,
            10..=11 => 3,
            12..=13 => 4,
            14..=16 => 5,
            17..=19 => 6,
            20..=21 => 7,
            _ => (lv / 3).max(7),
        }
    }

    pub fn skill_research_time(&self, category: i32, level: i32) -> i32 {
        let lv = level.clamp(1, 59);
        if let Some(tbl) = self.skill_categories.get(&category) {
            if let Some(&v) = tbl.research_times.get(&lv) {
                return v.max(0);
            }
        }
        // Survival (0) and Oil/Poison (15) have 0 research wait times in Durango
        if category == 0 || category == 15 {
            return 0;
        }
        match lv {
            20 => 300,
            25 => 1200,
            30 => 3600,
            35 => 7200,
            40 => 14400,
            45 => 43200,
            50 => 86400,
            55 => 172800,
            59 => 259200,
            _ => 0,
        }
    }

    /// Resolves an official `recipes.json` natural `generator_id` to a verified `prototype_data.json` ID.
    fn generator_id_to_prototype_id<'a>(&'a self, gen_id: &'a str) -> Option<&'a str> {
        if self.prototypes.contains_key(gen_id) {
            return Some(gen_id);
        }
        let mapped = match gen_id {
            "almond" | "date" => "fruit_nut",
            "olive" => "fruit",
            "barley_crop" => "barley",
            "beehive" => "honey",
            "berry_black" | "feathertree_berry" => "fruit_berry",
            "bone_head_small_season2" => "bone_head",
            "bone_leg_thick_season2" => "bone_leg_thick",
            "cattail_reed_season2_week1" => "s02_cattail_flower",
            "centipede_season2_week1" => "s02_centipede",
            "cosmos_flower_crop" => "cosmos_seed",
            "dogrose_flower" | "flower_lilac" | "lavender_flower" | "wiregrass_flower" => "flower",
            "fish_harpoon" => "fish",
            "leaf_large_season2_week1" => "leaf_large",
            "leaf_small_season2_week1" => "leaf_small",
            "leather_raw_season2" | "leather_raw_season2_dead" => "leather_raw",
            "lotus_leaf_season2_week1" => "lotus_leaf",
            "marble" => "stone_marble",
            "moss_season2_week1" => "s02_moss",
            "obsidian" => "stone_obsidian",
            "petbottle_season2_week1" => "petbottle",
            "reed" | "reed_season2_week1" => "stem_fiber",
            "rock" => "stone_big",
            "root_birdsofparadise" => "root",
            "slug_c_season2_week1" => "s02_slug",
            "stone_season2" => "stone",
            "strong_bough_season2_week1" => "strong_bough",
            "taro" => "taro_infertility",
            "vine_thick_season2_week1" => "vine_thick",
            "wood_bough_ash" | "wood_bough_season2_week1" => "wood_bough",
            "wood_bough_long_season2_week1" => "wood_bough_long",
            "wood_log_ash" | "wood_log_ash_tree" | "wood_log_season2_week1" => "wood_log",
            other => {
                if self.prototypes.is_empty() {
                    return Some(other);
                }
                return None;
            }
        };
        if self.prototypes.is_empty() || self.prototypes.contains_key(mapped) {
            Some(mapped)
        } else {
            None
        }
    }

    pub fn resolve_natural(&self, entity_type: u16) -> NaturalSpec {
        let (collectible_id, display_name) = self
            .naturals
            .get(&entity_type)
            .cloned()
            .unwrap_or_else(|| {
                let id = format!("natural_{entity_type}");
                let disp = humanize_id(&id);
                (id, disp)
            });

        // 1. Official Nexon collectible -> generator links from `recipes.json` (`source_info` type == 2)
        //    are always retained first so every official drop is gatherable with authentic names/icons.
        let mut combined: Vec<(String, String)> = Vec::new();
        let mut seen_gens: HashSet<String> = HashSet::new();
        if let Some(official_gens) = self.official_natural_generators.get(&collectible_id) {
            for gid in official_gens {
                if let Some(proto) = self.generator_id_to_prototype_id(gid) {
                    if seen_gens.insert(gid.clone()) {
                        combined.push((gid.clone(), proto.to_string()));
                    }
                }
            }
        }
        // 2. Complement with exhaustive cleanroom pairs up to 4 total generators without dropping official links.
        for (gen_id, proto) in resolve_natural_pairs(&collectible_id) {
            if combined.len() >= 4 {
                break;
            }
            if seen_gens.insert(gen_id.to_string()) {
                combined.push((gen_id.to_string(), proto.to_string()));
            }
        }

        let generators = combined
            .into_iter()
            .enumerate()
            .map(|(idx, (gen_id, proto))| {
                let (name, icon) = self
                    .gen_meta
                    .get(gen_id.as_str())
                    .cloned()
                    .or_else(|| self.gen_meta.get(proto.as_str()).cloned())
                    .or_else(|| {
                        self.prototypes
                            .get(proto.as_str())
                            .map(|m| (m.name.clone(), m.icon.clone()))
                    })
                    .unwrap_or_else(|| {
                        (
                            humanize_id(&gen_id),
                            default_icon_for(&proto).to_string(),
                        )
                    });
                GeneratorSpec {
                    id: gen_id.clone(),
                    prototype_id: proto.clone(),
                    name,
                    icon,
                    level: 1,
                    amount: if idx == 0 { 3 } else { 2 },
                    effort: 10.0,
                    duration: 1.5,
                    tool_requirements: default_tool_requirements(&gen_id, &proto),
                }
            })
            .collect();

        NaturalSpec {
            entity_type,
            display_name,
            collectible_id,
            generators,
        }
    }

    pub fn prototype_info(&self, prototype_id: &str) -> (String, String, i32) {
        if let Some(m) = self.prototypes.get(prototype_id) {
            return (m.name.clone(), m.icon.clone(), m.size);
        }
        (
            humanize_id(prototype_id),
            default_icon_for(prototype_id).to_string(),
            1,
        )
    }

    pub fn prototype_tags(&self, prototype_id: &str) -> Vec<(String, i32)> {
        if let Some(m) = self.prototypes.get(prototype_id) {
            if !m.tags.is_empty() {
                return m.tags.clone();
            }
        }
        let lower = prototype_id.to_ascii_lowercase();
        let mut tags = Vec::new();
        if lower.contains("knife") {
            tags.push(("knife".into(), 1));
            tags.push(("blade".into(), 1));
            tags.push(("tool".into(), 1));
        } else if lower.contains("axe") && !lower.contains("pickaxe") {
            tags.push(("axe".into(), 1));
            tags.push(("blade".into(), 1));
            tags.push(("tool".into(), 1));
        } else if lower.contains("pickaxe") {
            tags.push(("pickaxe".into(), 1));
            tags.push(("tool".into(), 1));
        } else if lower.contains("hammer") {
            tags.push(("hammer".into(), 1));
            tags.push(("tool".into(), 1));
        } else if lower.contains("saw") {
            tags.push(("saw".into(), 1));
            tags.push(("blade".into(), 1));
            tags.push(("tool".into(), 1));
        } else if lower.contains("needle") {
            tags.push(("needle".into(), 1));
            tags.push(("tool".into(), 1));
        } else if lower.contains("bow") {
            tags.push(("bow".into(), 1));
            tags.push(("weapon".into(), 1));
        } else if lower.contains("spear") {
            tags.push(("spear".into(), 1));
            tags.push(("weapon".into(), 1));
        } else if lower.contains("sword") {
            tags.push(("sword".into(), 1));
            tags.push(("blade".into(), 1));
            tags.push(("weapon".into(), 1));
        } else if lower.contains("berry") || lower.contains("fruit") {
            tags.push(("fruit".into(), 1));
            tags.push(("eatable".into(), 1));
        } else if lower.contains("leaf") {
            tags.push(("leaf".into(), 1));
            tags.push(("burnable".into(), 1));
        } else if lower.contains("bough") || lower.contains("stick") || lower.contains("twig") || lower.contains("branch") {
            tags.push(("wood".into(), 1));
            tags.push(("stick_normal".into(), 1));
            tags.push(("burnable".into(), 1));
        } else if lower.contains("log") || lower.contains("wood") {
            tags.push(("wood".into(), 1));
            tags.push(("pillar_normal".into(), 1));
            tags.push(("burnable".into(), 1));
        } else if lower.contains("fiber") || lower.contains("stem") || lower.contains("reed") {
            tags.push(("stalk".into(), 1));
            tags.push(("fiber".into(), 1));
        } else if lower.contains("stone") || lower.contains("rock") || lower.contains("pebble") {
            tags.push(("stone".into(), 1));
            tags.push(("chunk_normal".into(), 1));
        } else if lower.contains("ore") || lower.contains("metal") {
            tags.push(("ore".into(), 1));
            tags.push(("mineral".into(), 1));
        } else if lower.contains("clay") {
            tags.push(("clay".into(), 1));
        } else if lower.contains("fabric") {
            tags.push(("fabric".into(), 1));
        } else if lower.contains("glass") {
            tags.push(("glass".into(), 1));
        } else if lower.contains("fish") || lower.contains("clam") || lower.contains("shrimp") {
            tags.push(("fish".into(), 1));
            tags.push(("eatable".into(), 1));
        } else if lower.contains("meat") {
            tags.push(("meat".into(), 1));
            tags.push(("eatable".into(), 1));
        } else if lower.contains("bone") {
            tags.push(("bone".into(), 1));
        } else if lower.contains("leather") || lower.contains("hide") {
            tags.push(("leather".into(), 1));
        } else if !lower.is_empty() {
            tags.push((lower, 1));
        }
        tags
    }

    pub fn is_consumable(&self, prototype_id: &str) -> bool {
        if let Some(m) = self.prototypes.get(prototype_id) {
            return m.eatable;
        }
        let lower = prototype_id.to_ascii_lowercase();
        lower.contains("berry")
            || lower.contains("fruit")
            || lower.contains("meat")
            || lower.contains("food")
            || lower.contains("water")
            || lower.contains("roast")
            || lower.contains("skewer")
            || lower.contains("medicine")
            || lower.contains("bandage")
    }

    pub fn is_item_equippable_in_slot(&self, prototype_id: &str, slot_name: &str) -> bool {
        let lower = prototype_id.to_ascii_lowercase();
        let slot = slot_name.to_ascii_lowercase();
        let is_weapon_slot =
            matches!(slot.as_str(), "weapon" | "main" | "sub" | "both" | "tool" | "shield");
        let is_clothing_slot = matches!(
            slot.as_str(),
            "body"
                | "clothes"
                | "hoody"
                | "head"
                | "helmet"
                | "hat"
                | "shoes"
                | "boots"
                | "gloves"
                | "hand"
        );
        let is_bag_slot = slot == "bag";

        let perfs = self.item_performances(prototype_id, 1);
        for p in &perfs {
            if let Some(req_slot) = p.strs.get("slot") {
                return req_slot.eq_ignore_ascii_case(&slot)
                    || (req_slot.eq_ignore_ascii_case("main")
                        && matches!(slot.as_str(), "weapon" | "main" | "sub"));
            }
            if matches!(p.id.as_str(), "weapon" | "tool") {
                return is_weapon_slot;
            }
            if p.id == "armor" {
                return is_clothing_slot;
            }
            if p.id == "bag" {
                return is_bag_slot;
            }
        }

        let looks_weapon = lower.starts_with("tool_")
            || lower.starts_with("weapon_")
            || lower.starts_with("blade_")
            || lower.contains("knife")
            || lower.contains("axe")
            || lower.contains("pickaxe")
            || lower.contains("hammer")
            || lower.contains("bow")
            || lower.contains("spear")
            || lower.contains("sword");
        let looks_clothing = lower.starts_with("clothes_")
            || lower.starts_with("armor_")
            || lower.contains("hood")
            || lower.contains("helmet")
            || lower.contains("hat")
            || lower.contains("boots")
            || lower.contains("shoes")
            || lower.contains("gloves")
            || lower.contains("suit")
            || lower.contains("outfit");
        let looks_bag =
            lower.starts_with("bag_") || lower.contains("backpack") || lower.contains("pouch");

        if let Some(m) = self.prototypes.get(prototype_id) {
            let cat = m.category.to_ascii_lowercase();
            let has_eq_tag = m.tags.iter().any(|(t, _)| {
                matches!(
                    t.as_str(),
                    "equippable" | "weapon" | "armor" | "tool" | "bag" | "clothes" | "accessory"
                )
            });
            if !has_eq_tag
                && !matches!(
                    cat.as_str(),
                    "weapon" | "tool" | "clothing" | "armor" | "bag" | "accessory" | "equipment"
                )
                && !looks_weapon
                && !looks_clothing
                && !looks_bag
            {
                return false;
            }
            if is_clothing_slot && (cat == "weapon" || cat == "tool" || looks_weapon) {
                return false;
            }
            if is_weapon_slot && (cat == "clothing" || cat == "armor" || looks_clothing) {
                return false;
            }
            return true;
        }

        if is_weapon_slot {
            looks_weapon
        } else if is_clothing_slot {
            looks_clothing
        } else if is_bag_slot {
            looks_bag
        } else {
            looks_weapon || looks_clothing || looks_bag
        }
    }

    pub fn weapon_framework_for(&self, prototype_id: &str, level: i32) -> Option<String> {
        for p in self.item_performances(prototype_id, level) {
            if let Some(wf) = p.strs.get("weapon_framework") {
                if !wf.is_empty() {
                    return Some(wf.clone());
                }
            }
        }
        let lower = prototype_id.to_ascii_lowercase();
        if lower.contains("twohand") || lower.contains("spear") || lower.contains("lance") {
            Some("twohand".into())
        } else if lower.contains("bow") {
            Some("bow".into())
        } else if lower.contains("sling") {
            Some("sling".into())
        } else if lower.contains("knife")
            || lower.contains("axe")
            || lower.contains("sword")
            || lower.contains("hammer")
            || lower.contains("pickaxe")
            || lower.contains("weapon")
        {
            Some("onehand".into())
        } else {
            None
        }
    }

    pub fn weapon_model_for(&self, prototype_id: &str, level: i32) -> Option<String> {
        for p in self.item_performances(prototype_id, level) {
            if let Some(model) = p.strs.get("model") {
                let trimmed = model.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none") {
                    return Some(trimmed.to_string());
                }
            }
        }
        let lower = prototype_id.to_ascii_lowercase();
        if lower.contains("crossbow") {
            Some("Models/Equipment/Bow/crossbow_hunt.FBX".into())
        } else if lower.contains("bow") {
            Some("Models/Equipment/Bow/bow_beginner.fbx".into())
        } else if lower.contains("spear") || lower.contains("lance") {
            Some("Models/Equipment/Melee/spear_stone.FBX".into())
        } else if lower.contains("twohand") && lower.contains("axe") {
            Some("Models/Equipment/Melee/axe_twohand_basic1.fbx".into())
        } else if lower.contains("axe") {
            Some("Models/Equipment/Melee/tier1x_axe_onehand_stone.fbx".into())
        } else if lower.contains("twohand") && lower.contains("hammer") {
            Some("Models/Equipment/Melee/hammer_twohand_wild.fbx".into())
        } else if lower.contains("hammer") || lower.contains("club") {
            Some("Models/Equipment/Melee/tier1_hammer_onehand_stone_2.fbx".into())
        } else if lower.contains("twohand") && lower.contains("sword") {
            Some("Models/Equipment/Melee/sword_twohand_basic1.fbx".into())
        } else if lower.contains("pickaxe") {
            Some("Models/Equipment/Tool/tier1_pickaxe_wooden.fbx".into())
        } else if lower.contains("shovel") {
            Some("Models/Equipment/Tool/tier1_shovel_wooden.fbx".into())
        } else if lower.contains("hoe") {
            Some("Models/Equipment/Tool/tier1_hoe_wooden_2.FBX".into())
        } else if lower.contains("saw") {
            Some("Models/Equipment/Tool/tier1_saw_stone_3.fbx".into())
        } else if lower.contains("harpoon") {
            Some("Models/Equipment/Tool/tier1_harpoon_wooden.fbx".into())
        } else if lower.contains("knife") || lower.contains("sword") || lower.contains("blade") || lower.contains("weapon") {
            Some("Models/Equipment/Melee/tier1_knife_onehand_stone_2.fbx".into())
        } else {
            None
        }
    }

    pub fn weapon_projectile_for(&self, prototype_id: &str, level: i32) -> (Option<String>, Option<f32>) {
        for p in self.item_performances(prototype_id, level) {
            if let Some(proj) = p.strs.get("projectile") {
                let trimmed = proj.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none") {
                    let speed = p.nums.get("projectile_speed").copied();
                    return (Some(trimmed.to_string()), speed);
                }
            }
        }
        (None, None)
    }

    pub fn armor_model_for(&self, prototype_id: &str, level: i32, is_male: bool) -> Option<String> {
        let key = if is_male { "male_model" } else { "female_model" };
        for p in self.item_performances(prototype_id, level) {
            if let Some(model) = p.strs.get(key) {
                let trimmed = model.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none") {
                    return Some(trimmed.to_string());
                }
            }
        }
        None
    }

    pub fn item_colors_for(&self, prototype_id: &str) -> [String; 3] {
        self.prototypes
            .get(prototype_id)
            .map(|m| m.colors.clone())
            .unwrap_or_else(|| ["FFFFFF".into(), "FFFFFF".into(), "FFFFFF".into()])
    }

    pub fn weapon_attack_bonus(&self, prototype_id: &str, level: i32) -> i32 {
        self.weapon_attack_bonus_with_tags(prototype_id, level, &[])
    }

    pub fn weapon_attack_bonus_with_tags(
        &self,
        prototype_id: &str,
        level: i32,
        tags: &[(String, i32)],
    ) -> i32 {
        let mut perfs = self.item_performances(prototype_id, level);
        self.apply_tag_modifiers_to_performances(&mut perfs, tags);
        for p in perfs {
            for key in ["attack", "damage", "melee_attack", "ranged_attack"] {
                if let Some(&val) = p.nums.get(key) {
                    if val > 0.0 {
                        return (val.round() as i32).max(5);
                    }
                }
            }
        }
        15 + ((level.clamp(1, 60) - 1) / 2)
    }

    /// Inherits minor attributes/buffs from weighted ingredient materials onto crafted product tags.
    pub fn inherit_material_tags(
        &self,
        proto_id: &str,
        weighted_materials: &[(i32, &[(String, i32)])],
    ) -> Vec<(String, i32)> {
        let base = self.prototype_tags(proto_id);
        let mut seen: BTreeMap<String, i32> = BTreeMap::new();
        for (tid, lv) in &base {
            seen.insert(tid.clone(), (*lv).max(1));
        }

        let mut minor_acc: BTreeMap<String, (i32, i32)> = BTreeMap::new();
        for &(weight, mat_tags) in weighted_materials {
            let w = weight.max(1);
            for (tid, lv) in mat_tags {
                if seen.contains_key(tid) {
                    continue;
                }
                if tid.starts_with("modern_") || tid.starts_with("quest_") || tid == "wet" {
                    continue;
                }
                let is_inheritable = self.tags_meta.get(tid).map_or_else(
                    || {
                        tid.contains("durable")
                            || tid.contains("resistant")
                            || tid.contains("attack")
                            || tid.contains("defense")
                            || tid.contains("accuracy")
                            || tid.contains("critical")
                            || tid == "pocket"
                            || tid == "savory"
                            || tid == "smoked"
                    },
                    |meta| meta.is_minor || !meta.modifiers.is_empty(),
                );
                if !is_inheritable {
                    continue;
                }
                let max_lv = self
                    .tags_meta
                    .get(tid)
                    .map_or(100, |m| m.max_level.max(1));
                let entry = minor_acc.entry(tid.clone()).or_insert((0, 0));
                entry.0 += w;
                entry.1 = entry.1.max((*lv).clamp(1, max_lv));
            }
        }

        let mut sorted_minor: Vec<(String, i32, i32)> = minor_acc
            .into_iter()
            .map(|(tid, (w, lv))| (tid, w, lv))
            .collect();
        sorted_minor.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let mut out = base;
        for (tid, _, lv) in sorted_minor.into_iter().take(6) {
            out.push((tid, lv));
        }
        out
    }

    /// Applies `durability` modifiers from `tags.json` (e.g. `durable_strong`, `durable_weak`, `smoked`, `preserve_power`).
    pub fn apply_tag_modifiers_to_durability(&self, base_max: f32, tags: &[(String, i32)]) -> f32 {
        let mut factor = 1.0f32;
        let mut flat = 0.0f32;
        for (tid, lv) in tags {
            let lvl = (*lv).max(1);
            if let Some(meta) = self.tags_meta.get(tid) {
                for m in &meta.modifiers {
                    if m.stat_key == "durability" {
                        if let Some(val) = eval_perf_formula(&m.formula, lvl) {
                            match m.function.as_str() {
                                "ratio" => factor *= val.max(0.1),
                                "incr" => flat += val,
                                "decr" => flat -= val,
                                _ => {}
                            }
                        }
                    }
                }
            } else if tid == "durable_strong" {
                factor *= 1.0 + (lvl as f32 / 8.0);
            } else if tid == "durable_weak" {
                factor *= (1.0 - (lvl as f32 / 11.0)).max(0.25);
            } else if tid == "durable_incr" {
                flat += (lvl * 10) as f32;
            }
        }
        (base_max * factor + flat).clamp(10.0, 2000.0)
    }

    /// Applies stat modifiers from `tags.json` (`attack*`, `defense*`, `accuracy*`, `critical*`, `bag_size`, resistances)
    /// directly onto `PerformanceMsg.nums`.
    pub fn apply_tag_modifiers_to_performances(
        &self,
        perfs: &mut [durango_wire::PerformanceMsg],
        tags: &[(String, i32)],
    ) {
        if tags.is_empty() || perfs.is_empty() {
            return;
        }
        for (tid, lv) in tags {
            let lvl = (*lv).max(1);
            let Some(meta) = self.tags_meta.get(tid) else {
                // Headless fallback support
                if tid == "durable_strong" {
                    continue;
                }
                if tid == "pocket" {
                    if let Some(p) = perfs.first_mut() {
                        *p.nums.entry("bag_size".into()).or_insert(0.0) += (lvl * 6) as f32;
                    }
                }
                continue;
            };
            for m in &meta.modifiers {
                if m.stat_key == "durability" {
                    continue;
                }
                let Some(val) = eval_perf_formula(&m.formula, lvl) else {
                    continue;
                };
                let target_key = match m.stat_key.as_str() {
                    "attack_plus" | "attack_plus_10" | "attack" => "attack",
                    "defense_plus" | "defense_plus_10" | "defense" => "defense",
                    "accuracy_plus" | "accuracy_plus_10" | "accuracy" => "accuracy",
                    "dodge_plus" => "dodge",
                    "critical_plus" => "critical",
                    other => other,
                };
                if let Some(p) = perfs.first_mut() {
                    let cur = p.nums.entry(target_key.to_string()).or_insert(0.0);
                    match m.function.as_str() {
                        "ratio" | "attack_amplifier" | "defense_amplifier" => {
                            *cur *= val.max(0.1);
                        }
                        "decr" => *cur -= val,
                        "set" => *cur = val,
                        _ => *cur += val,
                    }
                }
            }
        }
    }

    /// Computes crafting `(success_rate, great_success_rate)` matching `constants.json` difficulty vs craft skill level.
    pub fn craft_rates(&self, skill_lv: i32, target_lv: i32) -> (f32, f32) {
        let diff = (target_lv - skill_lv).max(0) as f32;
        let success = (1.0 - (diff / 100.0).powi(2)).clamp(0.5, 1.0);
        let great = (0.10 + (skill_lv - target_lv).max(0) as f32 * 0.005).clamp(0.10, 0.25);
        (success, great)
    }

    /// Computes total climate resistance tuple `(heat, cold, humid, gale)` from equipped item tags.
    pub fn climate_resistance_from_tags(&self, tags: &[(String, i32)]) -> (f32, f32, f32, f32) {
        let (mut heat, mut cold, mut humid, mut gale) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (tid, lv) in tags {
            let val = (*lv).max(1) as f32;
            if tid.contains("heat_resistant") || tid.contains("scorching_sun_resistant") {
                heat += val;
            }
            if tid.contains("cold_resistant") || tid.contains("snowstorm_resistant") {
                cold += val;
            }
            if tid.contains("humid_resistant") {
                humid += val;
            }
            if tid.contains("gale_resistant") {
                gale += val;
            }
        }
        (heat, cold, humid, gale)
    }

    /// Returns `(life_delta, energy_delta, fatigue_delta)` for consuming `prototype_id` at `level`.
    pub fn consumable_effects(&self, prototype_id: &str, level: i32) -> (f32, f32, f32) {
        let lv = level.clamp(1, 60) as f32;
        let lower = prototype_id.to_ascii_lowercase();
        let tags: Vec<String> = self
            .prototype_tags(prototype_id)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        let cat = self
            .prototypes
            .get(prototype_id)
            .map(|m| m.category.to_ascii_lowercase())
            .unwrap_or_default();

        if cat.contains("medicine")
            || lower.contains("medicine")
            || lower.contains("bandage")
            || lower.contains("potion")
            || lower.contains("salve")
            || tags.iter().any(|t| t.contains("medicine") || t == "bandage")
        {
            return (25.0 + lv * 0.8, 5.0, -5.0);
        }
        if lower.contains("water")
            || lower.contains("juice")
            || lower.contains("tea")
            || lower.contains("drink")
            || lower.contains("soup")
            || tags.iter().any(|t| t == "drink" || t == "beverage")
        {
            return (4.0, 12.0 + lv * 0.3, -(18.0 + lv * 0.3));
        }
        if cat.contains("cook")
            || lower.contains("roast")
            || lower.contains("skewer")
            || lower.contains("steak")
            || lower.contains("stew")
            || lower.contains("cooked")
            || tags.iter().any(|t| t == "cooked")
        {
            return (15.0 + lv * 0.4, 30.0 + lv * 0.8, -(12.0 + lv * 0.2));
        }
        (6.0, 22.0 + lv * 0.3, -4.0)
    }

    pub fn resolve_recipe(&self, recipe_id: &str) -> Option<&RecipeSpec> {
        self.recipes.get(recipe_id)
    }

    pub fn resolve_blueprint(&self, blueprint_id: &str) -> ArtifactSpec {
        if let Some(&et) = self.blueprint_to_type.get(blueprint_id) {
            if let Some(spec) = self.artifacts_by_type.get(&et) {
                return spec.clone();
            }
        }
        let lower = blueprint_id.to_ascii_lowercase();
        let can_rest = lower.contains("tent")
            || lower.contains("bed")
            || lower.contains("chair")
            || lower.contains("bonfire")
            || lower.contains("shelter");
        let workbench_tags = fallback_workbench_tags(blueprint_id);
        let is_workbench = !workbench_tags.is_empty();
        let is_home = lower.contains("tent") || lower.contains("bed");
        ArtifactSpec {
            entity_type: 6151,
            blueprint_id: blueprint_id.to_string(),
            display_name: blueprint_id.to_string(),
            category: String::new(),
            min_level: 1,
            work_time_secs: 2.0,
            size_x: 1,
            size_y: 1,
            height: 1,
            can_rest,
            is_craft: true,
            is_workbench,
            is_home,
            is_port: lower == "dock",
            is_burnable: lower.contains("bonfire") || lower.contains("kiln") || lower.contains("furnace"),
            is_gate: lower.contains("gate"),
            is_container: lower.contains("box") || lower.contains("basket"),
            is_warehouse: lower.contains("warehouse"),
            is_washable: lower.contains("well") || lower.contains("bath") || lower.contains("sauna"),
            is_warphole: lower.contains("warphole"),
            default_parts: {
                let mut m = BTreeMap::new();
                m.insert("common".to_string(), blueprint_id.to_string());
                m
            },
            workbench_tags,
            slots: Vec::new(),
        }
    }

    pub fn resolve_artifact_type(&self, entity_type: u16) -> Option<&ArtifactSpec> {
        self.artifacts_by_type.get(&entity_type)
    }

    pub fn artifact_default_parts(&self, entity_type: u16, blueprint_id: &str) -> BTreeMap<String, String> {
        if let Some(spec) = self.artifacts_by_type.get(&entity_type) {
            if !spec.default_parts.is_empty() {
                return spec.default_parts.clone();
            }
        }
        let mut m = BTreeMap::new();
        if !blueprint_id.is_empty() {
            m.insert("common".to_string(), blueprint_id.to_string());
        }
        m
    }

    pub fn artifact_workbench_tags(&self, entity_type: u16, blueprint_id: &str) -> Vec<(String, i32)> {
        if let Some(spec) = self.artifacts_by_type.get(&entity_type) {
            if !spec.workbench_tags.is_empty() {
                return spec.workbench_tags.clone();
            }
        }
        fallback_workbench_tags(blueprint_id)
    }

    pub fn item_performances(&self, prototype_id: &str, level: i32) -> Vec<durango_wire::PerformanceMsg> {
        let lv = level.max(1);
        let mut out = Vec::new();
        if let Some(list) = self.performances_by_proto.get(prototype_id) {
            for tpl in list {
                if lv < tpl.min_level || lv > tpl.max_level {
                    continue;
                }
                let mut nums = BTreeMap::new();
                for (k, expr) in &tpl.num_exprs {
                    if let Some(val) = eval_perf_formula(expr, lv) {
                        nums.insert(k.clone(), val);
                    }
                }
                out.push(durango_wire::PerformanceMsg {
                    id: tpl.id.clone(),
                    name: tpl.name.clone(),
                    icon: tpl.icon.clone(),
                    nums,
                    strs: tpl.strs.clone(),
                });
            }
        } else if prototype_id.starts_with("blade_")
            || prototype_id.starts_with("knife_")
            || prototype_id.starts_with("axe_")
            || prototype_id.starts_with("sword_")
            || prototype_id.contains("knife")
        {
            // Headless unit-test fallback when performance.json is not present
            let mut nums = BTreeMap::new();
            nums.insert("attack".into(), 14.0 + lv as f32 * 1.2);
            nums.insert("accuracy".into(), 2.0 + lv as f32 * 2.0);
            nums.insert("attack_cooltime".into(), 2.0);
            let mut strs = BTreeMap::new();
            strs.insert("slot".into(), "main".into());
            strs.insert("weapon_framework".into(), "onehand".into());
            strs.insert("attack_type".into(), "sword".into());
            out.push(durango_wire::PerformanceMsg {
                id: "weapon".into(),
                name: "Weapon".into(),
                icon: String::new(),
                nums,
                strs,
            });
        }
        out
    }

    /// Passive bag durability decay rate per real second (`0.0` for indestructible/quest items,
    /// `6.0 / 3600.0` for perishable food/ingredients, `1.0 / 3600.0` for regular tools/materials).
    pub fn item_decay_per_sec(&self, prototype_id: &str) -> f32 {
        let lower = prototype_id.to_ascii_lowercase();
        if lower.starts_with("blueprint_")
            || lower.starts_with("quest_")
            || lower.contains("t_stone")
            || lower.contains("r_piece")
            || lower.starts_with("doc_")
            || lower.starts_with("memo_")
        {
            return 0.0;
        }
        if let Some(meta) = self.prototypes.get(prototype_id) {
            let is_perishable = meta.eatable
                || meta.category.eq_ignore_ascii_case("food/medicine")
                || meta.tags.iter().any(|(t, _)| {
                    matches!(
                        t.as_str(),
                        "eatable" | "raw_food" | "meat" | "fish" | "fruit" | "vegetable" | "cook"
                    )
                });
            if is_perishable {
                return 6.0 / 3600.0;
            }
            return 1.0 / 3600.0;
        }
        if lower.contains("meat")
            || lower.contains("berry")
            || lower.contains("fish")
            || lower.contains("fruit")
            || lower.contains("roast")
            || lower.contains("stew")
            || lower.contains("soup")
        {
            return 6.0 / 3600.0;
        }
        1.0 / 3600.0
    }

    pub fn resolve_animal(&self, entity_type: u16) -> AnimalSpec {
        self.animals_by_type
            .get(&entity_type)
            .cloned()
            .unwrap_or_else(|| AnimalSpec {
                entity_type,
                raw_id: format!("dinosaur_{entity_type}"),
                name: format!("dinosaur_{entity_type}"),
                max_hp: 60.0,
                base_scale: 1.0,
                size_level: 2,
                difficulty: 1.0,
                min_island_level: 1,
                min_level: 1,
                max_level: 10,
                is_aggressive: false,
                wild_eligible: true,
                spawn_role: AnimalSpawnRole::StarterTamed,
                biome_mask: BIOME_ANY,
                herd_parent_raw: None,
                attack_cooltime: 2.2,
                stand_motion: "Para_Stand".into(),
                move_motion: "Para_Walk".into(),
                dead_motion: "Para_Die".into(),
                battle_stand_motion: "Para_BattleStand".into(),
                attack_motion: "Para_Attack_Stamp".into(),
                attacks: vec!["Para_Attack_Stamp".into()],
                attack_damage: 14,
                life_max_formula: None,
                attack_formula: None,
            })
    }

    /// Returns a curated, biome-, island-tier-, and seasonal-event-appropriate pool of valid wildlife species.
    /// - Option A (Hybrid): off-season returns 0 seasonal visitors; active holidays return peaceful
    ///   size_level=1 visitors in `seasonal_tamed` and full holiday fauna in `seasonal_wild`.
    /// - Herd companions (`_baby`, `_female`) are excluded from standalone random pools and co-spawned
    ///   strictly beside matching adult herds on Unstable Islands (Lv.15+).
    pub fn island_wildlife_pool_for(
        &self,
        island_level: i32,
        biome_slug: &str,
        is_safe_tamed_island: bool,
        active_events: &HashSet<SeasonalEvent>,
    ) -> WildlifePool {
        let biome_mask = biome_slug_to_mask(biome_slug);
        let mut pool = WildlifePool::default();

        for spec in self.animals_by_type.values() {
            if spec.move_motion == spec.stand_motion || spec.dead_motion == spec.stand_motion {
                continue;
            }
            match spec.spawn_role {
                AnimalSpawnRole::Excluded | AnimalSpawnRole::HerdCompanion => continue,
                AnimalSpawnRole::StarterTamed => {
                    if is_safe_tamed_island {
                        if !spec.is_aggressive && spec.size_level <= 2 && spec.difficulty <= 1.2 {
                            pool.peaceful.push(spec.clone());
                        }
                    } else if island_level <= 40 && (spec.biome_mask & biome_mask) != 0 {
                        if spec.is_aggressive {
                            pool.aggressive.push(spec.clone());
                        } else {
                            pool.peaceful.push(spec.clone());
                        }
                    }
                }
                AnimalSpawnRole::WildAdult => {
                    if is_safe_tamed_island {
                        continue;
                    }
                    if spec.min_island_level > island_level || spec.min_level > island_level + 2 {
                        continue;
                    }
                    if (spec.biome_mask & biome_mask) == 0 {
                        continue;
                    }
                    if spec.is_aggressive {
                        pool.aggressive.push(spec.clone());
                    } else {
                        pool.peaceful.push(spec.clone());
                    }
                }
                AnimalSpawnRole::Seasonal {
                    event,
                    tamed_visitor_ok,
                } => {
                    if !active_events.contains(&event) {
                        continue;
                    }
                    if is_safe_tamed_island {
                        if tamed_visitor_ok && !spec.is_aggressive && spec.size_level <= 1 {
                            pool.seasonal_tamed.push(spec.clone());
                        }
                    } else if spec.min_island_level <= island_level
                        && (spec.biome_mask & biome_mask) != 0
                    {
                        pool.seasonal_wild.push(spec.clone());
                    }
                }
            }
        }

        // Graceful fallback for minimal headless test catalogs or cold/arid starter islands.
        if !is_safe_tamed_island && pool.peaceful.is_empty() && pool.aggressive.is_empty() {
            for spec in self.animals_by_type.values() {
                if spec.move_motion == spec.stand_motion || spec.dead_motion == spec.stand_motion {
                    continue;
                }
                if matches!(
                    spec.spawn_role,
                    AnimalSpawnRole::StarterTamed | AnimalSpawnRole::WildAdult
                ) && spec.min_island_level <= island_level
                {
                    if spec.is_aggressive {
                        pool.aggressive.push(spec.clone());
                    } else {
                        pool.peaceful.push(spec.clone());
                    }
                }
            }
        }

        pool.peaceful.sort_by_key(|s| s.entity_type);
        pool.aggressive.sort_by_key(|s| s.entity_type);
        pool.seasonal_tamed.sort_by_key(|s| s.entity_type);
        pool.seasonal_wild.sort_by_key(|s| s.entity_type);
        pool
    }

    /// Backwards-compatible wrapper used by existing ecology tests (Tamed Grassland / default off-season).
    pub fn island_wildlife_pool(
        &self,
        island_level: i32,
        is_safe_tamed_island: bool,
    ) -> (Vec<AnimalSpec>, Vec<AnimalSpec>) {
        let pool = self.island_wildlife_pool_for(
            island_level,
            "grassland",
            is_safe_tamed_island,
            &HashSet::new(),
        );
        (pool.peaceful, pool.aggressive)
    }

    /// Returns sorted `_baby` / `_female` companions matching an adult herd species.
    pub fn herd_companions_for_parent(&self, parent_raw_id: &str) -> Vec<AnimalSpec> {
        let target = parent_raw_id.trim().to_ascii_lowercase();
        let mut out: Vec<AnimalSpec> = self
            .animals_by_type
            .values()
            .filter(|spec| {
                spec.spawn_role == AnimalSpawnRole::HerdCompanion
                    && spec.move_motion != spec.stand_motion
                    && spec.dead_motion != spec.stand_motion
                    && spec.herd_parent_raw.as_deref() == Some(target.as_str())
            })
            .cloned()
            .collect();
        out.sort_by_key(|s| s.entity_type);
        out
    }

    /// Validates whether an existing wild creature is ecologically allowed on this island right now.
    pub fn is_animal_valid_for_island(
        &self,
        entity_type: u16,
        island_level: i32,
        biome_slug: &str,
        is_safe_tamed_island: bool,
        active_events: &HashSet<SeasonalEvent>,
        present_adults: &HashSet<String>,
    ) -> bool {
        let Some(spec) = self.animals_by_type.get(&entity_type) else {
            return false;
        };
        if spec.move_motion == spec.stand_motion || spec.dead_motion == spec.stand_motion {
            return false;
        }
        let biome_mask = biome_slug_to_mask(biome_slug);
        match spec.spawn_role {
            AnimalSpawnRole::Excluded => false,
            AnimalSpawnRole::StarterTamed => {
                if is_safe_tamed_island {
                    !spec.is_aggressive && spec.size_level <= 2 && spec.difficulty <= 1.2
                } else {
                    island_level <= 40 && (spec.biome_mask & biome_mask) != 0
                }
            }
            AnimalSpawnRole::WildAdult => {
                !is_safe_tamed_island
                    && spec.min_island_level <= island_level
                    && spec.min_level <= island_level + 2
                    && (spec.biome_mask & biome_mask) != 0
            }
            AnimalSpawnRole::HerdCompanion => {
                !is_safe_tamed_island
                    && spec.min_island_level <= island_level
                    && (spec.biome_mask & biome_mask) != 0
                    && spec
                        .herd_parent_raw
                        .as_deref()
                        .is_some_and(|p| present_adults.contains(p))
            }
            AnimalSpawnRole::Seasonal {
                event,
                tamed_visitor_ok,
            } => {
                if !active_events.contains(&event) {
                    return false;
                }
                if is_safe_tamed_island {
                    tamed_visitor_ok && !spec.is_aggressive && spec.size_level <= 1
                } else {
                    spec.min_island_level <= island_level && (spec.biome_mask & biome_mask) != 0
                }
            }
        }
    }

    pub fn resolve_battle_action(&self, action_id: &str) -> Option<&BattleActionSpec> {
        self.battle_actions.get(action_id)
    }

    /// Resolves the exact Durango `Actions (315)` list for the player's equipped item tags
    /// using `tag_allow_actions.json` (falling back to `bare_hands` when no weapon tag matches).
    pub fn battle_actions_for_tags(&self, equipped_tags: &[String]) -> Vec<BattleActionSpec> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for tag in equipped_tags {
            if let Some(ids) = self.tag_allow_actions.get(tag) {
                for aid in ids {
                    if seen.insert(aid.clone()) {
                        if let Some(spec) = self.battle_actions.get(aid) {
                            out.push(spec.clone());
                        }
                    }
                }
            }
        }
        if out.is_empty() {
            if let Some(ids) = self.tag_allow_actions.get("bare_hands") {
                for aid in ids {
                    if seen.insert(aid.clone()) {
                        if let Some(spec) = self.battle_actions.get(aid) {
                            out.push(spec.clone());
                        }
                    }
                }
            }
        }
        out
    }

    pub fn butcher_generators(&self, level: i32) -> Vec<GeneratorSpec> {
        let protos = [
            ("meat", "Raw Meat", "icon_nat_meat"),
            ("leather", "Hide", "icon_nat_leather"),
            ("bone_leg", "Leg Bone", "icon_nat_bone"),
        ];
        protos
            .iter()
            .enumerate()
            .map(|(idx, &(proto, fallback_name, fallback_icon))| {
                let (name, icon) = self
                    .prototypes
                    .get(proto)
                    .map(|m| (m.name.clone(), m.icon.clone()))
                    .unwrap_or_else(|| (fallback_name.to_string(), fallback_icon.to_string()));
                GeneratorSpec {
                    id: proto.to_string(),
                    prototype_id: proto.to_string(),
                    name,
                    icon,
                    level: level.max(1),
                    amount: if idx == 0 { 3 } else { 2 },
                    effort: 10.0,
                    duration: 1.5,
                    tool_requirements: default_tool_requirements(proto, proto),
                }
            })
            .collect()
    }

    pub fn wiki_items(&self) -> Vec<Value> {
        let mut out: Vec<(&String, &ProtoMeta)> = self.prototypes.iter().collect();
        out.sort_by(|a, b| a.1.name.cmp(&b.1.name).then_with(|| a.0.cmp(b.0)));
        out.into_iter()
            .map(|(id, m)| {
                let perfs: Vec<&str> = self
                    .performances_by_proto
                    .get(id)
                    .map(|v| v.iter().map(|p| p.id.as_str()).collect())
                    .unwrap_or_default();
                serde_json::json!({
                    "id": id,
                    "name": m.name,
                    "category": m.category,
                    "size": m.size,
                    "eatable": m.eatable,
                    "decay_per_hour": (self.item_decay_per_sec(id) * 3600.0 * 100.0).round() / 100.0,
                    "tags": m.tags.iter().map(|(t, lv)| serde_json::json!({"tag": t, "level": lv})).collect::<Vec<_>>(),
                    "performances": perfs,
                })
            })
            .collect()
    }

    pub fn wiki_tags(&self) -> Vec<Value> {
        let mut keys: Vec<&String> = self.tags_meta.keys().collect();
        keys.sort();
        keys.into_iter()
            .filter_map(|k| self.tags_meta.get(k))
            .map(|t| {
                serde_json::json!({
                    "id": t.id,
                    "name": humanize_id(&t.id),
                    "is_minor": t.is_minor,
                    "max_level": t.max_level,
                    "modifiers": t.modifiers.iter().map(|m| serde_json::json!({
                        "stat_key": m.stat_key,
                        "function": m.function,
                        "formula": m.formula,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    pub fn wiki_recipes(&self) -> Vec<Value> {
        let mut rows: Vec<&RecipeSpec> = self.recipes.values().collect();
        rows.sort_by(|a, b| a.prototype_id.cmp(&b.prototype_id).then_with(|| a.id.cmp(&b.id)));
        rows.into_iter()
            .map(|r| {
                let (result_name, _, _) = self.prototype_info(&r.prototype_id);
                serde_json::json!({
                    "id": r.id,
                    "prototype_id": r.prototype_id,
                    "result_name": result_name,
                    "skill_category": r.skill_category,
                    "duration": r.duration,
                    "energy": r.energy,
                    "deduct_modifiable_count": r.deduct_modifiable_count,
                    "slots": r.slots.iter().map(|s| serde_json::json!({
                        "slot_id": s.slot_id,
                        "count_min": s.count_min,
                        "count_max": s.count_max,
                        "weight": s.weight,
                        "required_tags": s.required_tags,
                        "required_materials": s.required_materials,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    pub fn wiki_naturals(&self) -> Vec<Value> {
        let mut by_cid: BTreeMap<String, u16> = BTreeMap::new();
        for (&et, (_name, cid)) in &self.naturals {
            by_cid
                .entry(cid.clone())
                .and_modify(|cur| {
                    if et < *cur {
                        *cur = et;
                    }
                })
                .or_insert(et);
        }
        by_cid
            .into_values()
            .map(|et| {
                let spec = self.resolve_natural(et);
                serde_json::json!({
                    "entity_type": spec.entity_type,
                    "collectible_id": spec.collectible_id,
                    "display_name": spec.display_name,
                    "generators": spec.generators.iter().map(|g| serde_json::json!({
                        "id": g.id,
                        "prototype_id": g.prototype_id,
                        "name": g.name,
                        "amount": g.amount,
                        "duration": g.duration,
                        "tool_requirements": g.tool_requirements,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    pub fn wiki_blueprints(&self) -> Vec<Value> {
        let mut by_id: BTreeMap<String, &ArtifactSpec> = BTreeMap::new();
        for spec in self.artifacts_by_type.values() {
            if spec.is_craft {
                by_id.entry(spec.blueprint_id.clone()).or_insert(spec);
            }
        }
        let mut rows: Vec<&ArtifactSpec> = by_id.into_values().collect();
        rows.sort_by(|a, b| {
            a.min_level
                .cmp(&b.min_level)
                .then_with(|| a.display_name.cmp(&b.display_name))
                .then_with(|| a.blueprint_id.cmp(&b.blueprint_id))
        });
        rows.into_iter()
            .map(|bp| {
                serde_json::json!({
                    "id": bp.blueprint_id,
                    "entity_type": bp.entity_type,
                    "name": bp.display_name,
                    "category": bp.category,
                    "min_level": bp.min_level,
                    "size_x": bp.size_x,
                    "size_y": bp.size_y,
                    "work_time_secs": bp.work_time_secs,
                    "is_burnable": bp.is_burnable,
                    "can_rest": bp.can_rest,
                    "is_workbench": bp.is_workbench,
                    "is_container": bp.is_container,
                    "slots": bp.slots.iter().map(|s| serde_json::json!({
                        "slot_id": s.slot_id,
                        "count_min": s.count_min,
                        "count_max": s.count_max,
                        "weight": s.weight,
                        "required_tags": s.required_tags,
                        "required_materials": s.required_materials,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    pub fn wiki_animals(&self) -> Vec<Value> {
        let mut by_raw: BTreeMap<String, &AnimalSpec> = BTreeMap::new();
        for spec in self.animals_by_type.values() {
            by_raw.entry(spec.raw_id.clone()).or_insert(spec);
        }
        let mut rows: Vec<&AnimalSpec> = by_raw.into_values().collect();
        rows.sort_by(|a, b| {
            a.min_island_level
                .cmp(&b.min_island_level)
                .then_with(|| a.name.cmp(&b.name))
        });
        rows.into_iter()
            .map(|a| {
                serde_json::json!({
                    "id": a.raw_id,
                    "entity_type": a.entity_type,
                    "name": a.name,
                    "min_island_level": a.min_island_level,
                    "min_level": a.min_level,
                    "max_level": a.max_level,
                    "max_hp": a.max_hp,
                    "attack_damage": a.attack_damage,
                    "is_aggressive": a.is_aggressive,
                    "size_level": a.size_level,
                    "difficulty": a.difficulty,
                    "biome_mask": a.biome_mask,
                })
            })
            .collect()
    }

    pub fn wiki_titles(&self) -> Vec<Value> {
        let mut keys: Vec<&String> = self.titles.keys().collect();
        keys.sort();
        keys.into_iter()
            .filter_map(|k| self.titles.get(k))
            .map(|t| {
                serde_json::json!({
                    "id": t.id,
                    "name": humanize_id(&t.id),
                    "abilities": t.abilities,
                })
            })
            .collect()
    }

    pub fn wiki_skills(&self) -> Vec<Value> {
        let mut rows: Vec<&SkillNodeSpec> = Vec::new();
        for sub_map in self.skills_by_key.values() {
            for lv_map in sub_map.values() {
                rows.extend(lv_map.values());
            }
        }
        rows.sort_by(|a, b| {
            a.category
                .cmp(&b.category)
                .then_with(|| a.skill_id.cmp(&b.skill_id))
                .then_with(|| a.level.cmp(&b.level))
        });
        rows.into_iter()
            .map(|s| {
                serde_json::json!({
                    "category": s.category,
                    "skill_id": s.skill_id,
                    "sub_id": s.sub_id,
                    "level": s.level,
                    "category_level": s.category_level,
                    "skill_point": s.skill_point,
                    "rewards": s.rewards,
                })
            })
            .collect()
    }
}

/// Maps every `entity_types/natural.json` `collectible_id` to `(generator_id, prototype_id)` pairs
/// where every `prototype_id` is verified to exist in `item/prototype_data.json`.
fn resolve_natural_pairs(collectible_id: &str) -> Vec<(&'static str, &'static str)> {
    let lower = collectible_id.trim().to_ascii_lowercase();
    let has_tok = |tok: &str| lower.split('_').any(|t| t == tok);

    // 1. Fish & Seafood
    if lower == "harpoon_fishing_point_lake_spa" {
        return vec![("fish_harpoon_lake_spa", "fish_big"), ("fish_harpoon", "fish")];
    }
    if lower.starts_with("harpoon_fishing_point_ocean") {
        return vec![("fish_harpoon", "fish"), ("fish_big", "fish_big")];
    }
    if lower.starts_with("harpoon_fishing_point_") {
        return vec![("fish_harpoon", "fish"), ("fish_tropical_harpoon", "fish_tropical")];
    }
    if lower == "harpoon_shrimp_point_ocean" {
        return vec![("shrimp_big", "shrimp_big"), ("fish_harpoon", "fish")];
    }
    if lower.starts_with("seashell") {
        return vec![("clam", "clam"), ("clam_shell", "clam_shell"), ("pearl", "pearl")];
    }

    // 2. Craters & Warpholes
    if lower == "crater" {
        return vec![("ore_iron", "ore_iron"), ("ore_copper", "ore_copper"), ("rock", "stone_big")];
    }
    if lower == "warphole" {
        return vec![
            ("metal_chunk_normal", "metal_chunk_normal"),
            ("fabric_plastic", "fabric_plastic"),
            ("glass_piece", "glass_piece"),
        ];
    }

    // 3. Rocks, Ores, Minerals, Gems, Mud, Lava, Geyser, Ice
    if lower.starts_with("ore_iron_black") {
        return vec![("ore_iron_black", "ore_iron_black"), ("stone", "stone")];
    }
    if lower == "ore_iron" {
        return vec![("ore_iron", "ore_iron"), ("stone", "stone")];
    }
    if lower == "ore_copper" {
        return vec![("ore_copper", "ore_copper"), ("stone", "stone")];
    }
    if lower == "ore_tin" {
        return vec![("ore_tin", "ore_tin"), ("stone", "stone")];
    }
    if lower == "ore_zinc" {
        return vec![("ore_zinc", "ore_zinc"), ("stone", "stone")];
    }
    if lower == "silver" {
        return vec![("ore_silver", "ore_silver"), ("stone", "stone")];
    }
    if lower == "gold" {
        return vec![("ore_gold", "ore_gold"), ("stone", "stone")];
    }
    if lower.contains("sulphur") || lower.contains("sulfur") {
        return vec![("sulphur", "sulphur"), ("stone", "stone")];
    }
    if lower == "jewel_ruby" {
        return vec![("jewel_ruby", "jewel_ruby"), ("stone", "stone")];
    }
    if lower == "jewel_sapphire" {
        return vec![("jewel_sapphire", "jewel_sapphire"), ("stone", "stone")];
    }
    if lower == "jewel_emerald" {
        return vec![("jewel_emerald", "jewel_emerald"), ("stone", "stone")];
    }
    if lower == "jewel_amethyst" {
        return vec![("jewel_ore_amethyst", "jewel_amethyst"), ("stone", "stone")];
    }
    if lower == "jewel_diamond" {
        return vec![("jewel_ore_diamond", "jewel_diamond"), ("stone", "stone")];
    }
    if lower == "jewel_topaz" {
        return vec![("jewel_ore_topaz", "jewel_topaz"), ("stone", "stone")];
    }
    if lower.starts_with("basalt") {
        return vec![("basalt", "basalt"), ("stone", "stone")];
    }
    if lower.starts_with("granite") {
        return vec![("granite", "granite"), ("stone", "stone")];
    }
    if lower == "marble" {
        return vec![("marble", "stone_marble"), ("stone", "stone")];
    }
    if lower == "obsidian" {
        return vec![("obsidian", "stone_obsidian"), ("stone", "stone")];
    }
    if lower.starts_with("rock") || lower == "pvp_rock" {
        return vec![("rock", "stone_big"), ("stone", "stone"), ("alum", "alum")];
    }
    if lower == "stone_season2_week1" {
        return vec![("stone", "stone"), ("moss", "moss")];
    }
    if lower.starts_with("stone") {
        return vec![("stone", "stone")];
    }
    if lower == "clay_gray" {
        return vec![("clay_gray", "clay_gray"), ("stone", "stone")];
    }
    if lower == "mud_ice" {
        return vec![("clay_ice", "clay_ice"), ("ice", "ice")];
    }
    if lower.starts_with("mud_") {
        return vec![("clay", "clay"), ("stone", "stone")];
    }
    if lower == "lava_dried" {
        return vec![("lava_dried", "lava_dried"), ("basalt", "basalt")];
    }
    if lower == "lava" {
        return vec![("lava", "lava"), ("lava_dried", "lava_dried")];
    }
    if lower == "lake_spa_water" {
        return vec![("water", "water"), ("salt_water", "salt_water")];
    }
    if lower == "bush_ice" || lower == "tree_ice" {
        return vec![("ice", "ice"), ("wood_bough", "wood_bough")];
    }
    if lower.starts_with("faction_material_season2_") {
        return vec![("ore_iron_black", "ore_iron_black"), ("rock", "stone_big")];
    }

    // 4. Bones, Carcasses, Droppings, Eggs, Mushrooms, Tunnels
    if lower == "bonepile_large_saltpeter" {
        return vec![("saltpeter", "saltpeter"), ("bone_leg_thick", "bone_leg_thick")];
    }
    if lower.starts_with("bonepile_large") {
        return vec![
            ("bone_leg_thick", "bone_leg_thick"),
            ("bone_rib", "bone_rib"),
            ("bone_head", "bone_head"),
        ];
    }
    if lower.starts_with("bonepile_medium") {
        return vec![("bone_leg", "bone_leg"), ("bone_rib", "bone_rib")];
    }
    if lower.starts_with("bonepile_small") {
        return vec![("bone_leg", "bone_leg"), ("bone_tooth", "bone_tooth")];
    }
    if lower == "dead_triceratops" || lower == "dead_brachio" {
        return vec![("bone_leg_thick", "bone_leg_thick"), ("leather_raw", "leather")];
    }
    if lower == "dead_dimetrodon" || lower == "dead_skunkodus" {
        return vec![("leather_raw", "leather"), ("bone_leg", "bone_leg")];
    }
    if lower.starts_with("dead_") {
        return vec![("bone_head", "bone_head"), ("bone_leg", "bone_leg")];
    }
    if lower.starts_with("dump_") {
        return vec![("dump", "dump")];
    }
    if lower == "egg" {
        return vec![("egg", "egg")];
    }
    if lower.starts_with("mushroom") {
        return vec![("mushroom", "mushroom"), ("worm", "worm"), ("worm_silk", "worm_silk")];
    }
    if lower == "volcanic_iguana_tunnel" {
        return vec![("worm", "worm"), ("stone", "stone")];
    }

    // 5. Trees (specific species before generic tree_)
    if lower.starts_with("tree_coconut") || lower == "pvp_tree_coconut" {
        return vec![("coconut", "coconut"), ("leaf_large", "leaf_large"), ("wood_log", "wood_log")];
    }
    if lower.starts_with("tree_orange") || lower == "pvp_tree_orange" {
        return vec![("orange", "fruit"), ("wood_bough", "wood_bough"), ("leaf_small", "leaf_small")];
    }
    if lower.starts_with("tree_mango") || lower == "pvp_tree_mango" {
        return vec![("mango", "fruit"), ("wood_bough", "wood_bough"), ("leaf_small", "leaf_small")];
    }
    if lower.starts_with("tree_banana") || lower == "pvp_tree_banana" {
        return vec![("banana", "fruit"), ("leaf_large", "leaf_large"), ("wood_bough", "wood_bough")];
    }
    if lower.starts_with("tree_date") {
        return vec![("date", "fruit"), ("leaf_large", "leaf_large"), ("wood_log", "wood_log")];
    }
    if lower.starts_with("tree_olive") {
        return vec![("olive", "fruit"), ("wood_bough", "wood_bough"), ("leaf_small", "leaf_small")];
    }
    if lower == "tree_almond" {
        return vec![("almond", "fruit"), ("wood_bough", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower == "persimmontree" {
        return vec![("persimmon", "persimmon"), ("wood_log", "wood_log"), ("wood_bough", "wood_bough")];
    }
    if lower == "tree_bamboo" {
        return vec![("bamboo", "bamboo"), ("leaf_small", "leaf_small")];
    }
    if lower == "tree_pine" || lower == "tree_redfir" || lower == "tree_whitefir"
        || lower == "tree_cypress" || lower == "tree_sequoia"
    {
        return vec![("resin", "resin"), ("wood_log", "wood_log"), ("wood_bough", "wood_bough")];
    }
    if lower.starts_with("tree_rubber") {
        return vec![
            ("rubber_solution", "rubber_solution"),
            ("rubber_solid", "rubber_solid"),
            ("wood_log", "wood_log"),
            ("leaf_small", "leaf_small"),
        ];
    }
    if lower.starts_with("tree_mahogany") {
        return vec![("beehive", "honey"), ("wood_log", "wood_log"), ("wood_bough", "wood_bough")];
    }
    if lower.starts_with("tree_moss") || lower == "moss_tree_lake_spa" {
        return vec![("moss", "moss"), ("wood_bough", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower == "tree_cabbagepalm" || lower == "tree_morichepalm" || lower == "tree_screwpine" {
        return vec![("leaf_large", "leaf_large"), ("wood_log", "wood_log"), ("wood_bough", "wood_bough")];
    }
    if lower.starts_with("tree_deadlog") {
        return vec![("wood_log", "wood_log"), ("worm", "worm"), ("wood_bough", "wood_bough")];
    }
    if lower == "tree_ash" || lower == "tree_ember" || lower == "tree_dried" {
        return vec![("wood_bough_ash", "wood_bough"), ("wood_log_ash", "wood_log"), ("charcoal", "charcoal")];
    }
    if lower == "tree_nail" {
        return vec![("wood_bough_nail", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower.starts_with("tree_bughouse") || lower.starts_with("tree_birdnest") {
        return vec![("worm", "worm"), ("wood_bough", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower == "tree_ivy" || lower == "tree_vine" {
        return vec![("vine_thick", "vine_thick"), ("wood_bough", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower.starts_with("tree_chinaberry") || lower == "pvp_tree_chinaberry" {
        return vec![("chinaberry_fruit", "fruit"), ("wood_bough", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower == "tree_yellowwood" {
        return vec![("fruit_berry", "fruit_berry"), ("wood_bough", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower == "tree_teatree" {
        return vec![("leaf_small", "leaf_small"), ("wood_bough", "wood_bough")];
    }
    if lower == "mapletree" {
        return vec![("mapletree_leaf", "leaf_small"), ("wood_log", "wood_log"), ("wood_bough", "wood_bough")];
    }
    if lower == "ginkgotree" {
        return vec![("ginkgotree_leaf", "leaf_small"), ("wood_log", "wood_log"), ("wood_bough", "wood_bough")];
    }
    if lower.starts_with("cherryblossom") {
        return vec![("flower", "flower"), ("wood_bough", "wood_bough"), ("wood_log", "wood_log")];
    }
    if lower.starts_with("tree_mangrove") || lower == "tree_bracken" || lower == "tree_baobab" {
        return vec![("wood_log", "wood_log"), ("wood_bough", "wood_bough"), ("leaf_large", "leaf_large")];
    }
    if lower.starts_with("tree_") || lower.starts_with("pvp_tree_") {
        return vec![("wood_bough", "wood_bough"), ("wood_log", "wood_log"), ("leaf_small", "leaf_small")];
    }

    // 6. Bushes & Shrubs
    if lower.starts_with("bush_wildberry") || lower == "bush_raspberry" {
        return vec![("wildberry", "wildberry"), ("leaf_small", "leaf_small"), ("root", "root")];
    }
    if lower == "bush_blackberry" {
        return vec![("berry_black", "fruit_berry"), ("leaf_small", "leaf_small"), ("wood_bough", "wood_bough")];
    }
    if lower == "bush_cranberry" {
        return vec![("cranberry", "fruit_berry"), ("leaf_small", "leaf_small")];
    }
    if lower.starts_with("bush_feathertree") || lower == "pvp_bush_feathertree" {
        return vec![
            ("feathertree_berry", "fruit_berry"),
            ("wood_bough", "wood_bough"),
            ("leaf_small", "leaf_small"),
            ("root", "root"),
        ];
    }
    if lower == "bush_fig" {
        return vec![("fig", "fruit"), ("wood_bough", "wood_bough"), ("leaf_small", "leaf_small")];
    }
    if lower == "bush_hazel" {
        return vec![("hazelnut", "fruit"), ("wood_bough", "wood_bough"), ("leaf_small", "leaf_small")];
    }
    if lower == "bush_coffee" {
        return vec![("coffee", "coffee"), ("leaf_small", "leaf_small"), ("wood_bough", "wood_bough")];
    }
    if lower == "bush_chilipepper" || lower == "bush_pepper" || lower == "bush_curry" {
        return vec![("fruit", "fruit"), ("leaf_small", "leaf_small")];
    }
    if lower == "bush_mopane" {
        return vec![("worm_silk", "worm_silk"), ("wood_bough", "wood_bough"), ("leaf_small", "leaf_small")];
    }
    if lower == "bush_dogrose" {
        return vec![("dogrose_flower", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "bush_lilac" {
        return vec![("flower_lilac", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "bush_lavender" {
        return vec![("lavender_flower", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower.starts_with("bush_birdnestfern") || lower == "pvp_bush_birdnestfern" {
        return vec![("leaf_bud", "leaf_small"), ("root", "root")];
    }
    if lower.starts_with("bush_dry") || lower.starts_with("bush_dried") {
        return vec![("wood_bush", "wood_bush"), ("wood_bough", "wood_bough")];
    }
    if lower.starts_with("bush_") || lower.starts_with("pvp_bush_") {
        return vec![("wood_bough", "wood_bough"), ("leaf_small", "leaf_small"), ("root", "root")];
    }

    // 7. Cacti
    if lower == "cactus_desertagave" || lower == "cactus_centuryplant" {
        return vec![("desertagave_flesh", "desertagave_flesh"), ("stem", "stem")];
    }
    if lower.starts_with("cactus_") {
        return vec![("fruit", "fruit"), ("stem", "stem"), ("wood_bough", "wood_bough")];
    }

    // 8. Grasses, Reeds, Vines, Flowers, Crops
    if lower.starts_with("grass_cattail") {
        return vec![("cattail_reed", "stem_fiber"), ("leaf_small", "leaf_small")];
    }
    if lower.starts_with("grass_flax") {
        return vec![("flax", "flax"), ("stem", "stem")];
    }
    if lower == "grass_cotton" {
        return vec![("cotton", "cotton"), ("stem", "stem")];
    }
    if lower.starts_with("grass_sugarcane") {
        return vec![("sugarcane", "sugarcane"), ("stem", "stem")];
    }
    if lower.starts_with("grass_ring_vine") {
        return vec![("vine_thick", "vine_thick"), ("stem", "stem")];
    }
    if lower == "grass_taro" {
        return vec![("root", "root"), ("leaf_large", "leaf_large")];
    }
    if lower == "grass_onion" {
        return vec![("onion", "root"), ("leaf_small", "leaf_small")];
    }
    if lower.starts_with("grass_lotus") {
        return vec![
            ("lotus_flower", "lotus_flower"),
            ("lotus_root", "lotus_root"),
            ("leaf_large", "leaf_large"),
        ];
    }
    if lower.starts_with("grass_birdofparadise") || lower == "pvp_grass_birdofparadise" {
        return vec![("birdsofparadise", "flower"), ("root", "root"), ("leaf_large", "leaf_large")];
    }
    if lower == "grass_insect_eating_lantern" {
        return vec![("resin", "resin"), ("leaf_small", "leaf_small")];
    }
    if lower == "grass_oxalis_yellow" {
        return vec![("flower_oxalis_yellow", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "grass_oxalis_red" {
        return vec![("flower_oxalis_red", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "grass_oxalis_blue" {
        return vec![("flower_oxalis_blue", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower.starts_with("flower_blacken") {
        return vec![("flower_blacken", "flower"), ("charcoal", "charcoal")];
    }
    if lower == "cosmos" {
        return vec![("cosmos_flower", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "rafflesia" {
        return vec![("rafflesia", "flower"), ("leaf_large", "leaf_large")];
    }
    if lower.starts_with("grass_flamingsword") {
        return vec![("flamingsword", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "grass_guzmania" {
        return vec![("guzmania", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "grass_heliconia" {
        return vec![("heliconia", "flower"), ("leaf_large", "leaf_large")];
    }
    if lower == "grass_zebra" {
        return vec![("zebra", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "grass_violettulip" {
        return vec![("flower", "flower"), ("leaf_small", "leaf_small")];
    }
    if lower == "grass_wiregrass_flowered" {
        return vec![("wiregrass_flower", "flower"), ("reed", "stem_fiber")];
    }
    if lower.starts_with("grass_") || lower == "algae_salicornia" {
        return vec![("reed", "stem_fiber"), ("leaf_small", "leaf_small")];
    }
    if lower == "watermelon" {
        return vec![("fruit", "fruit"), ("stem", "stem")];
    }
    if lower == "barley_crop" {
        return vec![("stem", "stem"), ("fruit", "fruit")];
    }

    // 9. Modern / Urban Salvage & Packages
    if lower == "paperbox_season2" {
        return vec![
            ("petbottle", "petbottle"),
            ("s02_shoes_highheel", "s02_shoes_highheel"),
            ("fabric_plastic", "fabric_plastic"),
        ];
    }
    if lower.starts_with("paperbox_")
        || lower.starts_with("woodenbox_")
        || lower.starts_with("box_")
        || lower.starts_with("epic_box_")
        || lower.starts_with("epic_bank_")
        || lower.starts_with("medicinebox_")
    {
        return vec![
            ("fabric_plastic", "fabric_plastic"),
            ("petbottle", "petbottle"),
            ("glue_set", "glue_set"),
        ];
    }
    if lower == "vehicle"
        || lower.starts_with("s_car_")
        || lower.starts_with("s_truck_")
        || lower.starts_with("epic_gas_station_")
        || lower == "tire"
    {
        return vec![
            ("tire", "tire"),
            ("metal_chunk_normal", "metal_chunk_normal"),
            ("glass_piece", "glass_piece"),
            ("fabric_plastic", "fabric_plastic"),
        ];
    }
    if lower == "timber_01_army"
        || lower.starts_with("barrel_oak_")
        || lower.starts_with("cat_tower_")
        || lower.starts_with("classroom_desk")
        || lower == "classroom_chair"
        || lower.starts_with("worktable_warp_")
        || lower == "epic_coded_document_desk"
        || lower == "epic_silo_desk"
    {
        return vec![
            ("board_wood", "board_wood"),
            ("nail_metal", "nail_metal"),
            ("wood_bough", "wood_bough"),
        ];
    }
    if lower == "barrier" || lower == "overpass" {
        return vec![("barrier_rock", "stone_big"), ("metal_chunk_normal", "metal_chunk_normal")];
    }
    if lower.starts_with("sleepingbag_")
        || lower.starts_with("tent_")
        || lower.starts_with("curtain_")
        || lower.starts_with("parasol_")
        || lower == "airmat"
        || lower.starts_with("2018_summer_")
    {
        return vec![("fabric_plastic", "fabric_plastic"), ("rope", "rope")];
    }
    if has_tok("ore") || has_tok("rock") || has_tok("stone") || has_tok("mineral") {
        return vec![("stone", "stone"), ("ore_iron", "ore_iron")];
    }
    if lower.starts_with("natural_") {
        return vec![("wood_bough", "wood_bough"), ("leaf_small", "leaf_small")];
    }
    if has_tok("wood") || has_tok("tree") || has_tok("bush") {
        return vec![("wood_bough", "wood_bough"), ("wood_log", "wood_log"), ("leaf_small", "leaf_small")];
    }
    // Remaining urban / modern / outpost / unnamed props
    vec![
        ("metal_chunk_normal", "metal_chunk_normal"),
        ("fabric_plastic", "fabric_plastic"),
        ("glass_piece", "glass_piece"),
    ]
}

fn fallback_workbench_tags(blueprint_id: &str) -> Vec<(String, i32)> {
    let lower = blueprint_id.to_ascii_lowercase();
    if lower.contains("bonfire") || lower.contains("stove") {
        vec![("fireplace".into(), 1)]
    } else if lower.contains("kiln") {
        vec![("kiln".into(), 1)]
    } else if lower.contains("furnace") {
        vec![("furnace".into(), 1)]
    } else if lower.contains("kitchen") || lower.contains("cooking") {
        vec![("table_cooking".into(), 1), ("fireplace".into(), 1)]
    } else if lower.contains("sewing") || lower.contains("loom") || lower.contains("clothes") {
        vec![("table_clothes".into(), 1)]
    } else if lower.contains("workbench") || lower.contains("worktable") {
        vec![("table".into(), 1)]
    } else if lower.contains("drying") {
        vec![("drying_rack".into(), 1)]
    } else if lower.contains("tanning") {
        vec![("tanning_stand".into(), 1)]
    } else {
        Vec::new()
    }
}

fn default_tool_requirements(gen_id: &str, proto: &str) -> BTreeMap<String, i32> {
    // Always include "bare_hands": 1 so Unity's GatheringData.FindBestTool sets
    // BestPerformance > 0 — required for full-brightness radial icons, predict timers,
    // and ReservationQueue stacked activity queuing (e.g. 3 berries + 2 leaves).
    // All remaining tags come strictly from official Nexon `assets/tags.json`.
    let mut reqs = BTreeMap::new();
    reqs.insert("bare_hands".to_string(), 1);
    let g_low = gen_id.to_ascii_lowercase();
    let lower = proto.to_ascii_lowercase();
    if g_low.contains("fish") || g_low.contains("shrimp") || lower.contains("fish") || lower.contains("shrimp") {
        reqs.insert("harpoon".to_string(), 1);
    } else if lower.contains("wood")
        || lower.contains("log")
        || lower.contains("bough")
        || lower.contains("bamboo")
        || lower.contains("resin")
        || lower.contains("rubber")
    {
        reqs.insert("axe_onehand_tool".to_string(), 1);
        reqs.insert("axe_twohand_tool".to_string(), 1);
        reqs.insert("saw".to_string(), 1);
        reqs.insert("knife".to_string(), 1);
    } else if lower.contains("ore")
        || lower.contains("stone")
        || lower.contains("rock")
        || lower.contains("jewel")
        || lower.contains("basalt")
        || lower.contains("granite")
        || lower.contains("alum")
        || lower.contains("sulphur")
        || lower.contains("marble")
        || lower.contains("obsidian")
        || lower.contains("metal")
    {
        reqs.insert("pickaxe".to_string(), 1);
        reqs.insert("hammer_onehand".to_string(), 1);
    } else if lower.contains("clay")
        || lower.contains("mud")
        || lower.contains("sand")
        || lower.contains("soil")
        || lower.contains("salt")
        || lower.contains("ice")
        || lower.contains("root")
        || lower.contains("taro")
        || lower.contains("worm")
        || lower.contains("slug")
        || lower.contains("centipede")
    {
        reqs.insert("shovel".to_string(), 1);
    } else if lower.contains("meat") || lower.contains("leather") || lower.contains("bone") {
        reqs.insert("knife".to_string(), 1);
        reqs.insert("blade".to_string(), 1);
    } else {
        reqs.insert("knife".to_string(), 1);
        reqs.insert("blade".to_string(), 1);
    }
    reqs
}

/// Classifies all 214 species from `entity_types/animal.json` into ecology role, biome mask,
/// minimum island tier, aggression, and optional parent herd link.
fn classify_animal_ecology(
    raw_id: &str,
    kind_str: &str,
    size_level: i32,
    difficulty: f32,
    min_level: i32,
) -> (AnimalSpawnRole, u16, i32, bool, Option<String>) {
    let raw_lower = raw_id.trim().to_ascii_lowercase();
    let base_aggressive = !raw_lower.contains("coward")
        && !raw_lower.contains("timid")
        && (kind_str.eq_ignore_ascii_case("carnivore")
            || kind_str.eq_ignore_ascii_case("predator")
            || raw_lower.contains("raptor")
            || raw_lower.contains("wolf")
            || raw_lower.contains("smilodon")
            || raw_lower.contains("sabertooth")
            || raw_lower.contains("allosaur")
            || raw_lower.contains("carno")
            || raw_lower.contains("tarbo")
            || raw_lower.contains("tyranno")
            || raw_lower.contains("rex")
            || raw_lower.contains("spino")
            || raw_lower.contains("deinonychus")
            || raw_lower.contains("dilopho")
            || raw_lower.contains("andrewsarchus"));

    // Step A: Strict exclusions (cash-shop pets, expedition unknowns, season-2 polluted, factor-6,
    // recruiter/retriever NPCs, test dummies, dodo event birds, story/dev duplicates, Ancora tutorial).
    if raw_lower.contains("_for_pet")
        || raw_lower.contains("_unknown")
        || raw_lower.contains("_season")
        || raw_lower.contains("_factor")
        || raw_lower.contains("_boss")
        || raw_lower.contains("_test")
        || raw_lower.contains("dummy")
        || raw_lower.contains("sandbag")
        || raw_lower.starts_with("recruiter_")
        || raw_lower.starts_with("retriever_")
        || raw_lower.contains("dodo")
        || raw_lower.contains("_epic")
        || raw_lower.contains("_junior")
        || raw_lower == "sabertooth_snow_s01"
        || raw_lower == "direwolf_snow_sunset"
        || raw_lower.ends_with("_02")
        || raw_lower == "compso_ancora"
    {
        return (AnimalSpawnRole::Excluded, 0, 60, base_aggressive, None);
    }

    // Step B: Exact seasonal/holiday & weekend treasure species (checked before generic `_elite` rule).
    let seasonal = match raw_lower.as_str() {
        "phenacodus_witch" | "phenacodus_pumpkinwitch" => Some((
            SeasonalEvent::Halloween,
            true,
            BIOME_GRASSLAND
                | BIOME_TEMPERATE
                | BIOME_SAVANNA
                | BIOME_TROPICAL
                | BIOME_SWAMP
                | BIOME_TUNDRA,
            10,
        )),
        "phenacodus_xmas" => Some((SeasonalEvent::Christmas, true, BIOME_ANY, 10)),
        "megaloceros_xmas" | "megaloceros_xmas_elite_store" => Some((
            SeasonalEvent::Christmas,
            false,
            BIOME_TUNDRA | BIOME_SNOW | BIOME_TEMPERATE,
            20,
        )),
        "phenacodus_hanbok" => Some((SeasonalEvent::LunarNewYear, true, BIOME_ANY, 10)),
        "magpie_gastornis" => Some((
            SeasonalEvent::LunarNewYear,
            false,
            BIOME_TEMPERATE | BIOME_SAVANNA | BIOME_TROPICAL,
            15,
        )),
        "phenacodus_bee" => Some((
            SeasonalEvent::SpringBlossom,
            true,
            BIOME_GRASSLAND | BIOME_TEMPERATE | BIOME_SAVANNA | BIOME_TROPICAL,
            10,
        )),
        "protoceratops_pink" => Some((
            SeasonalEvent::SpringBlossom,
            false,
            BIOME_GRASSLAND | BIOME_TEMPERATE | BIOME_SAVANNA | BIOME_TROPICAL,
            15,
        )),
        "compsognathus_paper" | "phenacodus_paper" => {
            Some((SeasonalEvent::AprilFools, true, BIOME_ANY, 10))
        }
        "compsognathus_paper_elite" | "phenacodus_paper_elite" => {
            Some((SeasonalEvent::AprilFools, false, BIOME_ANY, 15))
        }
        "compsognathus_clownfish" => Some((
            SeasonalEvent::SummerOcean,
            true,
            BIOME_TROPICAL | BIOME_SAVANNA | BIOME_GRASSLAND | BIOME_TEMPERATE,
            10,
        )),
        "bonusaurus" | "bonusaurus_elite" | "watermelon" => {
            Some((SeasonalEvent::TreasureWeekend, false, BIOME_ANY, 15))
        }
        _ => None,
    };
    if let Some((event, tamed_visitor_ok, biome_mask, min_island_lv)) = seasonal {
        return (
            AnimalSpawnRole::Seasonal {
                event,
                tamed_visitor_ok,
            },
            biome_mask,
            min_island_lv,
            false,
            None,
        );
    }

    // Step C: Generic alpha/elite & generic event variants stay off normal wild spawns.
    if raw_lower.contains("_elite") || raw_lower.contains("_event") {
        return (AnimalSpawnRole::Excluded, 0, 60, base_aggressive, None);
    }

    // Step D: Wild juvenile/female variants (`_baby`, `_female`) spawn strictly alongside adult herds.
    if raw_lower.contains("_baby") || raw_lower.contains("_female") {
        let companion = match raw_lower.as_str() {
            "megaloceros_female" | "megaloceros_baby" => Some((
                "megaloceros",
                BIOME_TUNDRA | BIOME_SNOW | BIOME_TEMPERATE,
                25,
                false,
            )),
            "megaloceros_snowy_female" | "megaloceros_snowy_baby" => {
                Some(("megaloceros_snowy", BIOME_TUNDRA | BIOME_SNOW, 25, false))
            }
            "direwolf_baby" => Some(("direwolf", BIOME_TUNDRA | BIOME_SNOW, 25, true)),
            "triceratops_baby" => Some((
                "triceratops",
                BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA,
                40,
                false,
            )),
            "brachio_baby" => Some((
                "brachio",
                BIOME_TROPICAL | BIOME_TEMPERATE | BIOME_SWAMP,
                45,
                false,
            )),
            "ankylosaurus_baby" => {
                Some(("ankylosaurus", BIOME_DESERT | BIOME_SAVANNA, 35, false))
            }
            "euoplocephalus_baby" => {
                Some(("euoplocephalus", BIOME_DESERT | BIOME_SAVANNA, 35, false))
            }
            "chasmosaurus_baby" => Some((
                "chasmosaurus",
                BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA,
                40,
                false,
            )),
            "styracosaurus_baby" => Some((
                "styracosaurus",
                BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA,
                25,
                false,
            )),
            "tuojiangosaurus_baby" => Some((
                "tuojiangosaurus",
                BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA,
                25,
                false,
            )),
            "stegosaurus_baby" => Some((
                "stegosaurus",
                BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA,
                25,
                false,
            )),
            "kentrosaurus_baby" => Some((
                "kentrosaurus",
                BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA | BIOME_DESERT,
                25,
                false,
            )),
            "gallimimus_baby" => Some((
                "gallimimus",
                BIOME_SAVANNA | BIOME_TEMPERATE | BIOME_TROPICAL,
                15,
                false,
            )),
            "ornithomimus_baby" => Some((
                "ornithomimus",
                BIOME_SAVANNA | BIOME_TEMPERATE | BIOME_TROPICAL,
                15,
                base_aggressive,
            )),
            _ => None,
        };
        if let Some((parent, biome_mask, min_island_lv, agg)) = companion {
            return (
                AnimalSpawnRole::HerdCompanion,
                biome_mask,
                min_island_lv,
                agg,
                Some(parent.to_string()),
            );
        }
        return (AnimalSpawnRole::Excluded, 0, 60, base_aggressive, None);
    }

    // Step E: Peaceful starter fauna safe for Tamed Island Lv.10 & low Unstable Islands.
    if matches!(
        raw_lower.as_str(),
        "phenacodus"
            | "protoceratops"
            | "macrauchenia"
            | "zebraceratops"
            | "skunkodus"
            | "compsognathus"
            | "elephantulus"
            | "rat"
    ) {
        return (
            AnimalSpawnRole::StarterTamed,
            BIOME_GRASSLAND | BIOME_TEMPERATE | BIOME_SAVANNA | BIOME_TROPICAL,
            1,
            false,
            None,
        );
    }

    // Step F: Unstable Island wild adult species mapped to biome & progression tier.
    let (biome_mask, min_island_lv) = match raw_lower.as_str() {
        // Tundra & Snowfield
        "mammoth" => (BIOME_TUNDRA | BIOME_SNOW, 50),
        "tarbosaurus_snowy" => (BIOME_TUNDRA | BIOME_SNOW, 45),
        "sabertooth" => (BIOME_TUNDRA | BIOME_SNOW, 35),
        "megaloceros" => (BIOME_TUNDRA | BIOME_SNOW | BIOME_TEMPERATE, 25),
        "megaloceros_snowy" | "direwolf" | "direwolf_black" | "direwolf_snow" => {
            (BIOME_TUNDRA | BIOME_SNOW, 25)
        }
        "oviraptor_snowy" | "coelophysis_snowy" => (BIOME_TUNDRA | BIOME_SNOW, 20),

        // Volcanic & Crater
        "chasmosaurus_volcanic" => (BIOME_VOLCANIC, 50),
        "hadrosaurus_volcanic" => (BIOME_VOLCANIC, 45),
        "iguana_volcanic" | "iguana_rock" | "utahraptor_volcanic" | "lizard_poisonous_volcanic" => {
            (BIOME_VOLCANIC, 40)
        }
        "skunkodus_sulphur" => (BIOME_VOLCANIC, 35),
        "amargasaurus" => (BIOME_VOLCANIC | BIOME_SWAMP | BIOME_TROPICAL, 50),
        "andrewsarchus" => (BIOME_VOLCANIC | BIOME_DESERT | BIOME_SAVANNA, 40),

        // Swamp & Humid Tropical
        "dimetrodon" | "lizard_poisonous" | "coelophysis_swamp" => {
            (BIOME_SWAMP | BIOME_TROPICAL, 25)
        }
        "horseshoecrab" => (BIOME_SWAMP | BIOME_TROPICAL | BIOME_GRASSLAND, 20),

        // Desert & Arid Savanna
        "ceratosaurus" => (BIOME_DESERT | BIOME_SAVANNA | BIOME_VOLCANIC, 45),
        "tarbosaurus" => (BIOME_DESERT | BIOME_SAVANNA | BIOME_TEMPERATE, 45),
        "ankylosaurus" | "euoplocephalus" | "tortoise_ankylosaurus" | "sabertooth_golden" => {
            (BIOME_DESERT | BIOME_SAVANNA, 35)
        }
        "lizard_sand" => (BIOME_DESERT | BIOME_SAVANNA, 25),

        // Colossal Sauropods & Apex Predators
        "brachio" | "apatosaurus" => (BIOME_TROPICAL | BIOME_TEMPERATE | BIOME_SWAMP, 45),
        "trex" | "allosaurus" => (
            BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA | BIOME_VOLCANIC,
            45,
        ),
        "deinotherium" => (BIOME_SAVANNA | BIOME_TEMPERATE | BIOME_TROPICAL, 45),
        "elephant_small" | "elephant_albino_small" => (BIOME_SAVANNA | BIOME_TROPICAL, 35),

        // Mid/High-Tier Grazers
        "triceratops" | "chasmosaurus" | "corythosaurus" => {
            (BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA, 40)
        }
        "stegosaurus"
        | "parasaurolophus"
        | "styracosaurus"
        | "pachycephalosaurus"
        | "tuojiangosaurus"
        | "saurolophus"
        | "edmontosaurus"
        | "hadrosaurus"
        | "iguanodon"
        | "kentrosaurus"
        | "sabertooth_tem" => (BIOME_TEMPERATE | BIOME_TROPICAL | BIOME_SAVANNA, 25),

        // Biome-specific pack/grazers
        "oviraptor_tropical" => (BIOME_TROPICAL, 15),
        "deinonychus_savana" => (BIOME_SAVANNA, 15),
        "lizard_savana" => (BIOME_SAVANNA | BIOME_TROPICAL, 15),

        // General Unstable Temperate / Savanna / Tropical fauna
        _ => {
            let lv = if size_level >= 5 || difficulty >= 8.0 {
                45
            } else if size_level >= 4 || difficulty >= 3.5 {
                25
            } else {
                15
            };
            (BIOME_TEMPERATE | BIOME_SAVANNA | BIOME_TROPICAL, lv)
        }
    };

    (
        AnimalSpawnRole::WildAdult,
        biome_mask,
        min_island_lv.max(min_level),
        base_aggressive,
        None,
    )
}

fn extract_gettext_key(v: &Value) -> Option<String> {
    v.as_object()
        .and_then(|m| m.keys().next())
        .filter(|s| !s.is_empty())
        .cloned()
}

/// Cleanroom GNU gettext `.mo` parser for official English `locales/en_US/LC_MESSAGES/messages.mo`.
fn load_english_mo(assets_dir: Option<&Path>, locales_dir: Option<&Path>) -> HashMap<String, String> {
    let mut candidates = Vec::new();
    let push_locale_dir = |out: &mut Vec<std::path::PathBuf>, dir: &Path| {
        out.push(dir.join("en_US/LC_MESSAGES/messages.mo"));
        out.push(dir.join("en/LC_MESSAGES/messages.mo"));
        out.push(dir.join("messages.mo"));
    };
    if let Some(loc) = locales_dir {
        push_locale_dir(&mut candidates, loc);
    }
    if let Some(dp_loc) = crate::datapack::locales_dir_from_env() {
        push_locale_dir(&mut candidates, &dp_loc);
    }
    if let Some(dir) = assets_dir {
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join("locales/en_US/LC_MESSAGES/messages.mo"));
            candidates.push(parent.join("locales/en/LC_MESSAGES/messages.mo"));
        }
    }
    candidates.push(Path::new(".work/data/locales/en_US/LC_MESSAGES/messages.mo").to_path_buf());
    candidates.push(
        Path::new("_backup_2026-11-19/workspace-artifacts/build/server/data/locales/en_US/LC_MESSAGES/messages.mo")
            .to_path_buf(),
    );

    for path in candidates {
        if let Ok(bytes) = std::fs::read(&path) {
            let map = parse_mo_bytes(&bytes);
            if !map.is_empty() {
                tracing::info!(entries = map.len(), path = %path.display(), "loaded English localization (.mo)");
                return map;
            }
        }
    }
    HashMap::new()
}

fn parse_mo_bytes(bytes: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if bytes.len() < 28 {
        return out;
    }
    let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let little = match magic {
        0x9504_12de => true,
        0xde12_0495 => false,
        _ => return out,
    };
    let read_u32 = |off: usize| -> u32 {
        let s = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
        if little {
            u32::from_le_bytes(s)
        } else {
            u32::from_be_bytes(s)
        }
    };
    let count = read_u32(8) as usize;
    let orig_tab = read_u32(12) as usize;
    let trans_tab = read_u32(16) as usize;
    let Some(tab_bytes) = count.checked_mul(8) else {
        return out;
    };
    let Some(orig_end) = orig_tab.checked_add(tab_bytes) else {
        return out;
    };
    let Some(trans_end) = trans_tab.checked_add(tab_bytes) else {
        return out;
    };
    if orig_end > bytes.len() || trans_end > bytes.len() {
        return out;
    }
    out.reserve(count.min(4096));
    for i in 0..count {
        let entry_off = i * 8;
        let olen = read_u32(orig_tab + entry_off) as usize;
        let ooff = read_u32(orig_tab + entry_off + 4) as usize;
        let tlen = read_u32(trans_tab + entry_off) as usize;
        let toff = read_u32(trans_tab + entry_off + 4) as usize;
        let (Some(o_end), Some(t_end)) = (ooff.checked_add(olen), toff.checked_add(tlen)) else {
            continue;
        };
        if olen == 0 || tlen == 0 || o_end > bytes.len() || t_end > bytes.len() {
            continue;
        }
        if let (Ok(k), Ok(v)) = (
            std::str::from_utf8(&bytes[ooff..ooff + olen]),
            std::str::from_utf8(&bytes[toff..toff + tlen]),
        ) {
            if !k.is_empty() && !v.is_empty() {
                let normalized = normalize_mo_escapes(v);
                out.insert(k.to_string(), normalized);
            }
        }
    }
    out
}

fn normalize_mo_escapes(v: &str) -> String {
    if !v.contains('\\') {
        return v.to_string();
    }
    let mut s = v
        .replace("\\\\n", "\n")
        .replace("\\\n", "\n")
        .replace("\\n", "\n")
        .replace("\\\\\"", "\"")
        .replace("\\\"", "\"")
        .replace("\\\\'", "'")
        .replace("\\'", "'");
    if s.contains("\\\\") {
        s = s.replace("\\\\", "");
    }
    if s.contains('\\') {
        s = s.replace('\\', "");
    }
    s
}

fn translate_name(mo: &HashMap<String, String>, key: Option<&str>, fallback_id: &str) -> String {
    if let Some(k) = key {
        if let Some(en) = mo.get(k) {
            let clean = en.trim();
            if !clean.is_empty() {
                return clean.to_string();
            }
        }
        // Only pass raw key through if it is ASCII-renderable in Linux/Wine UI fonts
        if k.is_ascii() && !k.contains('_') && !k.trim().is_empty() {
            return k.trim().to_string();
        }
    }
    humanize_id(fallback_id)
}

fn humanize_id(id: &str) -> String {
    match id {
        "wood_bough" => return "Branch".into(),
        "wood_log" => return "Log".into(),
        "leaf_small" => return "Leaf".into(),
        "fruit_berry" => return "Wild Berry".into(),
        "stem_fiber" | "reed" => return "Reed Stem".into(),
        "ore_iron" => return "Iron Ore".into(),
        "ore_iron_black" => return "Black Iron Ore".into(),
        "ore_copper" => return "Copper Ore".into(),
        "stone" => return "Stone".into(),
        "stone_big" | "rock" => return "Boulder".into(),
        "fish_harpoon" | "fish" => return "Minnow".into(),
        "fish_harpoon_lake_spa" | "fish_big" => return "Large Fish".into(),
        "fish_tropical_harpoon" | "fish_tropical" => return "Tropical Fish".into(),
        "shrimp_big" => return "King Prawn".into(),
        "clam" => return "Clam Meat".into(),
        "clam_shell" => return "Clam Shell".into(),
        "meat" => return "Raw Meat".into(),
        "leather" | "leather_raw" => return "Hide".into(),
        "bone" => return "Bone".into(),
        "metal_chunk_normal" => return "Scrap Metal".into(),
        "fabric_plastic" => return "Plastic Fiber".into(),
        "glass_piece" => return "Glass Shard".into(),
        _ => {}
    }
    let parts: Vec<String> = id
        .split('_')
        .filter(|s| !s.is_empty())
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + cs.as_str(),
            }
        })
        .collect();
    if parts.is_empty() {
        "Resource".into()
    } else {
        parts.join(" ")
    }
}

pub fn default_icon_for(proto: &str) -> &'static str {
    if proto.contains("knife") || proto.contains("axe") || proto.contains("tool") {
        "blade_stone"
    } else if proto.contains("fish") || proto.contains("shrimp") {
        "icon_nat_fish"
    } else if proto.contains("clam") || proto == "pearl" {
        "icon_nat_clam"
    } else if proto.contains("jewel") {
        "icon_nat_mine_jewel"
    } else if proto.contains("stone")
        || proto.contains("ore")
        || proto.contains("basalt")
        || proto.contains("granite")
        || proto.contains("alum")
        || proto.contains("sulphur")
        || proto.contains("lava")
        || proto.contains("clay")
        || proto.contains("metal")
    {
        "icon_nat_mine_stone"
    } else if proto == "wildberry" {
        "icon_nat_fruit_wildberry"
    } else if proto.contains("berry") || proto.contains("fruit") || proto == "coconut" || proto == "persimmon" {
        "tag_material_fruit"
    } else if proto.contains("leaf") || proto.contains("stem") || proto.contains("flax") || proto.contains("cotton") {
        "icon_nat_leaf"
    } else if proto.contains("bone") {
        "icon_nat_bone"
    } else if proto.contains("meat") {
        "icon_nat_meat"
    } else if proto.contains("leather") || proto.contains("hide") {
        "icon_nat_leather"
    } else if proto.contains("branch") || proto.contains("bough") {
        "icon_nat_wood_branch"
    } else {
        "icon_nat_wood_log"
    }
}

fn parse_level_range_key(key: &str) -> (i32, i32) {
    let trimmed = key.trim().trim_start_matches('[').trim_end_matches(']');
    if let Some((a, b)) = trimmed.split_once(',') {
        let min_lv = a.trim().parse::<i32>().unwrap_or(1);
        let max_lv = b.trim().parse::<i32>().unwrap_or(60);
        return (min_lv, max_lv);
    }
    (1, 60)
}

fn looks_like_numeric_formula(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let cleaned = s
        .replace("range_lookup", "")
        .replace("level", "1")
        .replace("int", "")
        .replace("min", "")
        .replace("max", "");
    cleaned.chars().all(|c| {
        c.is_ascii_digit()
            || matches!(
                c,
                '.' | '+' | '-' | '*' | '/' | '(' | ')' | '[' | ']' | ',' | ' '
            )
    }) && (cleaned.chars().any(|c| c.is_ascii_digit()) || s.contains("level"))
}

fn eval_perf_formula(expr: &str, level: i32) -> Option<f32> {
    eval_perf_formula_with_factor(expr, level, 1.0)
}

fn eval_perf_formula_with_factor(expr: &str, level: i32, unstable_factor: f32) -> Option<f32> {
    let s = expr.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<f32>() {
        return Some(v);
    }
    if s == "level" || s == "combat_level" {
        return Some(level as f32);
    }
    let lvl_str = format!("{}", level as f32);
    let uf_str = format!("{unstable_factor}");
    let replaced = s
        .replace("combat_level", &lvl_str)
        .replace("unstable_factor", &uf_str)
        .replace("level", &lvl_str);
    let bytes = replaced.as_bytes();
    let mut pos = 0usize;

    fn skip_ws(b: &[u8], p: &mut usize) {
        while *p < b.len() && b[*p].is_ascii_whitespace() {
            *p += 1;
        }
    }
    fn parse_expr(b: &[u8], p: &mut usize) -> Option<f32> {
        let mut lhs = parse_term(b, p)?;
        loop {
            skip_ws(b, p);
            if *p >= b.len() {
                break;
            }
            match b[*p] {
                b'+' => {
                    *p += 1;
                    lhs += parse_term(b, p)?;
                }
                b'-' => {
                    *p += 1;
                    lhs -= parse_term(b, p)?;
                }
                _ => break,
            }
        }
        Some(lhs)
    }
    fn parse_term(b: &[u8], p: &mut usize) -> Option<f32> {
        let mut lhs = parse_power(b, p)?;
        loop {
            skip_ws(b, p);
            if *p >= b.len() {
                break;
            }
            match b[*p] {
                b'*' if !b[*p..].starts_with(b"**") => {
                    *p += 1;
                    lhs *= parse_power(b, p)?;
                }
                b'/' => {
                    *p += 1;
                    let r = parse_power(b, p)?;
                    if r.abs() < 1e-6 {
                        return Some(0.0);
                    }
                    lhs /= r;
                }
                _ => break,
            }
        }
        Some(lhs)
    }
    fn parse_power(b: &[u8], p: &mut usize) -> Option<f32> {
        let lhs = parse_factor(b, p)?;
        skip_ws(b, p);
        if b[*p..].starts_with(b"**") {
            *p += 2;
            let rhs = parse_power(b, p)?;
            let out = lhs.powf(rhs);
            return if out.is_finite() { Some(out) } else { None };
        }
        Some(lhs)
    }
    fn parse_range_lookup(b: &[u8], p: &mut usize) -> Option<f32> {
        skip_ws(b, p);
        if *p >= b.len() || b[*p] != b'[' {
            return None;
        }
        *p += 1;
        let mut pairs: Vec<(f32, f32)> = Vec::new();
        loop {
            skip_ws(b, p);
            if *p >= b.len() {
                return None;
            }
            if b[*p] == b']' {
                *p += 1;
                break;
            }
            if b[*p] == b',' {
                *p += 1;
                continue;
            }
            if b[*p] != b'(' {
                return None;
            }
            *p += 1;
            let thresh = parse_expr(b, p)?;
            skip_ws(b, p);
            if *p >= b.len() || b[*p] != b',' {
                return None;
            }
            *p += 1;
            let val = parse_expr(b, p)?;
            skip_ws(b, p);
            if *p < b.len() && b[*p] == b')' {
                *p += 1;
            }
            pairs.push((thresh, val));
        }
        skip_ws(b, p);
        if *p >= b.len() || b[*p] != b',' {
            return None;
        }
        *p += 1;
        let key = parse_expr(b, p)?;
        skip_ws(b, p);
        if *p < b.len() && b[*p] == b')' {
            *p += 1;
        }
        let mut best = 0.0f32;
        for (thresh, val) in pairs {
            if key >= thresh - 1e-5 {
                best = val;
            }
        }
        Some(best)
    }
    fn parse_factor(b: &[u8], p: &mut usize) -> Option<f32> {
        skip_ws(b, p);
        if *p >= b.len() {
            return None;
        }
        if b[*p] == b'-' {
            *p += 1;
            return Some(-parse_factor(b, p)?);
        }
        if b[*p] == b'+' {
            *p += 1;
            return parse_factor(b, p);
        }
        if b[*p] == b'(' {
            *p += 1;
            let v = parse_expr(b, p)?;
            skip_ws(b, p);
            if *p < b.len() && b[*p] == b')' {
                *p += 1;
            }
            return Some(v);
        }
        if b[*p].is_ascii_alphabetic() || b[*p] == b'_' {
            let start = *p;
            while *p < b.len() && (b[*p].is_ascii_alphanumeric() || b[*p] == b'_') {
                *p += 1;
            }
            let ident = std::str::from_utf8(&b[start..*p]).ok()?;
            skip_ws(b, p);
            if *p >= b.len() || b[*p] != b'(' {
                return None;
            }
            *p += 1;
            match ident {
                "range_lookup" => return parse_range_lookup(b, p),
                "int" => {
                    let v = parse_expr(b, p)?;
                    skip_ws(b, p);
                    if *p < b.len() && b[*p] == b')' {
                        *p += 1;
                    }
                    return Some((v as i64) as f32);
                }
                "min" | "max" => {
                    let mut best = parse_expr(b, p)?;
                    loop {
                        skip_ws(b, p);
                        if *p >= b.len() {
                            break;
                        }
                        if b[*p] == b',' {
                            *p += 1;
                            let next = parse_expr(b, p)?;
                            best = if ident == "min" {
                                best.min(next)
                            } else {
                                best.max(next)
                            };
                        } else {
                            if b[*p] == b')' {
                                *p += 1;
                            }
                            break;
                        }
                    }
                    return Some(best);
                }
                _ => return None,
            }
        }
        let start = *p;
        while *p < b.len() && (b[*p].is_ascii_digit() || b[*p] == b'.') {
            *p += 1;
        }
        if *p == start {
            return None;
        }
        std::str::from_utf8(&b[start..*p]).ok()?.parse::<f32>().ok()
    }
    let out = parse_expr(bytes, &mut pos)?;
    skip_ws(bytes, &mut pos);
    if pos == bytes.len() && out.is_finite() {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod formula_tests {
    use super::*;

    #[test]
    fn eval_perf_formula_supports_range_lookup_int_min_and_power() {
        let rl = "range_lookup([(50, 3),(55, 4),(60, 5)], level)";
        assert_eq!(eval_perf_formula(rl, 10), Some(0.0));
        assert_eq!(eval_perf_formula(rl, 50), Some(3.0));
        assert_eq!(eval_perf_formula(rl, 57), Some(4.0));
        assert_eq!(eval_perf_formula(rl, 60), Some(5.0));

        assert_eq!(
            eval_perf_formula("min(0.18, 0.015 + 0.01 * int(level/10))", 25),
            Some(0.035)
        );
        assert_eq!(
            eval_perf_formula("min(0.18, 0.015 + 0.01 * int(level/10))", 200),
            Some(0.18)
        );
        let groggy = eval_perf_formula("int((135 + (level - 1) * 9 + ((0.5 * level) ** 1.8)) * 2)", 10).unwrap();
        assert!((groggy - 468.0).abs() < 1.0, "groggy={groggy}");
        assert!(looks_like_numeric_formula(rl));

        let dino_hp = eval_perf_formula("(1.06 * ((combat_level + 24) ** 2)) * unstable_factor", 1).unwrap();
        assert!((dino_hp - 662.5).abs() < 0.1, "dino_hp={dino_hp}");
        let dino_atk = eval_perf_formula("(21.5 + combat_level * 0.9) * unstable_factor", 10).unwrap();
        assert!((dino_atk - 30.5).abs() < 0.1, "dino_atk={dino_atk}");
    }

    #[test]
    fn parse_mo_bytes_decodes_literal_newlines() {
        let key = b"k";
        let val = br#"line1\nline2\\nline3\\\n\"Domains\"? \\"Quoted\\""#;
        let header_len = 28u32;
        let orig_tab_off = header_len;
        let trans_tab_off = orig_tab_off + 8;
        let key_off = trans_tab_off + 8;
        let val_off = key_off + key.len() as u32 + 1;

        let mut mo = Vec::new();
        for word in [
            0x9504_12deu32,
            0,
            1,
            orig_tab_off,
            trans_tab_off,
            0,
            0,
            key.len() as u32,
            key_off,
            val.len() as u32,
            val_off,
        ] {
            mo.extend_from_slice(&word.to_le_bytes());
        }
        mo.extend_from_slice(key);
        mo.push(0);
        mo.extend_from_slice(val);
        mo.push(0);

        let parsed = parse_mo_bytes(&mo);
        assert_eq!(
            parsed.get("k").map(String::as_str),
            Some("line1\nline2\nline3\n\"Domains\"? \"Quoted\"")
        );
    }

    #[test]
    fn all_natural_resources_resolve_to_valid_prototypes_and_non_generic_generators() {
        let assets_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.work/data/assets");
        if !assets_dir.is_dir() {
            return;
        }
        let locales_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.work/data/locales");
        let cat = GameCatalog::load_with_locales(
            Some(&assets_dir),
            locales_dir.is_dir().then_some(locales_dir.as_path()),
        );
        let raw = std::fs::read_to_string(assets_dir.join("entity_types/natural.json")).unwrap();
        let map: serde_json::Map<String, Value> = serde_json::from_str(&raw).unwrap();
        assert!(map.len() >= 700);

        for (k, _) in &map {
            let et: u16 = k.parse().unwrap();
            let spec = cat.resolve_natural(et);
            assert!(
                !spec.generators.is_empty(),
                "entity_type {et} ({}) has no generators",
                spec.collectible_id
            );
            for g in &spec.generators {
                assert!(
                    cat.prototypes.contains_key(&g.prototype_id),
                    "entity_type {et} ({}) produced missing prototype '{}'",
                    spec.collectible_id,
                    g.prototype_id
                );
                assert!(
                    !g.icon.is_empty(),
                    "entity_type {et} ({}) produced empty icon for '{}'",
                    spec.collectible_id,
                    g.id
                );
            }
            let cid = spec.collectible_id.to_ascii_lowercase();
            if cid.contains("harpoon_fishing") || cid.contains("shrimp") {
                assert!(
                    spec.generators.iter().any(|g| g.prototype_id.contains("fish") || g.prototype_id.contains("shrimp")),
                    "fishing node {et} ({}) did not yield fish/shrimp: {:?}",
                    spec.collectible_id,
                    spec.generators.iter().map(|g| &g.prototype_id).collect::<Vec<_>>()
                );
            }
            if cid == "crater" {
                assert!(
                    spec.generators.iter().any(|g| g.prototype_id.starts_with("ore_")),
                    "crater {et} should yield ore"
                );
            }
        }

        // Verify ALL official recipes.json (`source_info` type == 2) natural links resolve cleanly
        // and ALL tool requirement tags exist in official tags.json (besides bare_hands).
        let tags_raw = std::fs::read_to_string(assets_dir.join("tags.json")).unwrap();
        let tags_map: serde_json::Map<String, Value> = serde_json::from_str(&tags_raw).unwrap();
        let mut by_cid: std::collections::HashMap<String, u16> = std::collections::HashMap::new();
        for (k, _) in &map {
            let et: u16 = k.parse().unwrap();
            let spec = cat.resolve_natural(et);
            by_cid.entry(spec.collectible_id).or_insert(et);
            for g in &spec.generators {
                for tag in g.tool_requirements.keys() {
                    assert!(
                        tag == "bare_hands" || tags_map.contains_key(tag),
                        "natural {et} tool_requirement tag '{tag}' missing from official tags.json"
                    );
                }
            }
        }
        assert!(
            cat.official_natural_generators.len() >= 80,
            "expected >= 80 official recipes.json natural collectibles, got {}",
            cat.official_natural_generators.len()
        );
        for (cid, expected_gens) in &cat.official_natural_generators {
            if let Some(&et) = by_cid.get(cid) {
                let spec = cat.resolve_natural(et);
                for exp in expected_gens {
                    assert!(
                        spec.generators.iter().any(|g| &g.id == exp),
                        "natural '{cid}' (et={et}) missing official generator '{exp}' from recipes.json"
                    );
                }
            }
        }
    }
}
