//! Authentic Nexon *Durango: Wild Lands* Gameplay Parity Subsystems:
//! - Phase 1: Dinosaur Taming, Capture, Animal Pens, Riding & Combat Pets
//! - Phase 2: Farming & Agriculture (Plots, Seeds, Watering, Fertilizing, Mutated Harvests)
//! - Phase 3: Dynamic Weather & Climate Illnesses (Biome Weather Cycles + Cures)
//! - Phase 4: Savage Islands, Clan Outposts & Territory Wars

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

// ============================================================================
// Phase 1: Dinosaur Taming, Pets, Riding & Animal Pens
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TamedPet {
    pub pet_id: String,
    pub owner_entity_id: String,
    pub entity_type: u16,
    pub species_name: String,
    pub nickname: String,
    pub level: i32,
    pub hp: f32,
    pub max_hp: f32,
    pub attack_damage: i32,
    pub size_level: i32,
    pub energy: f32,
    pub max_energy: f32,
    pub saddlebag_capacity: usize,
    pub is_summoned: bool,
    pub is_riding: bool,
    pub in_pen_artifact_id: Option<String>,
    pub captured_at: f64,
}

impl TamedPet {
    /// Returns true if a wild dinosaur is weakened enough (<= 35% HP) to be captured.
    pub fn can_capture(hp: f32, max_hp: f32) -> bool {
        max_hp > 0.0 && hp > 0.0 && (hp / max_hp) <= 0.35
    }

    /// Authentic Nexon saddlebag slot capacity scaled by dinosaur `size_level` (1..=7).
    pub fn saddlebag_slots_for_size(size_level: i32) -> usize {
        match size_level.clamp(1, 7) {
            1 => 8,
            2 => 16,
            3 => 28,
            4 => 40,
            5 => 56,
            6 => 72,
            _ => 90,
        }
    }

    /// Riding movement speed multiplier (1.45x when mounted and pet has energy).
    pub fn mount_speed_multiplier(&self) -> f32 {
        if self.is_riding && self.energy > 1.0 {
            1.45
        } else {
            1.0
        }
    }

    /// Feeds the pet to restore HP and Energy.
    pub fn feed(&mut self, nutrition: f32) {
        let amt = nutrition.clamp(5.0, 200.0);
        self.energy = (self.energy + amt).min(self.max_energy);
        self.hp = (self.hp + amt * 1.5).min(self.max_hp);
    }

    /// Passive Animal Pen recovery & training tick.
    pub fn tick_animal_pen(&mut self, elapsed_secs: f64) {
        if self.in_pen_artifact_id.is_some() && elapsed_secs > 0.0 {
            let mins = (elapsed_secs / 60.0) as f32;
            self.energy = (self.energy + mins * 8.0).min(self.max_energy);
            self.hp = (self.hp + mins * 12.0).min(self.max_hp);
        }
    }
}

// ============================================================================
// Phase 2: Farming & Agriculture
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FarmPlot {
    pub plot_id: String,
    pub region_id: String,
    pub owner_entity_id: String,
    pub tile_x: u16,
    pub tile_y: u16,
    pub crop_id: String,
    pub seed_level: i32,
    pub planted_at: f64,
    pub base_growth_secs: f64,
    pub watered: bool,
    pub fertilized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarvestResult {
    pub crop_id: String,
    pub level: i32,
    pub quantity: i32,
    pub mutated: bool,
}

impl FarmPlot {
    /// Effective growth duration in seconds (watering accelerates growth by 35%).
    pub fn effective_growth_secs(&self) -> f64 {
        let mult = if self.watered { 1.0 / 1.35 } else { 1.0 };
        (self.base_growth_secs * mult).max(10.0)
    }

    /// Growth progress `0.0..=1.0` at timestamp `now`.
    pub fn progress(&self, now: f64) -> f32 {
        let elapsed = (now - self.planted_at).max(0.0);
        (elapsed / self.effective_growth_secs()).clamp(0.0, 1.0) as f32
    }

    pub fn is_ready(&self, now: f64) -> bool {
        self.progress(now) >= 1.0
    }

    /// Harvests the crop if mature, applying fertilizer yield & mutation bonus.
    pub fn harvest(&self, now: f64, roll_0_to_99: u32) -> Result<HarvestResult, &'static str> {
        if !self.is_ready(now) {
            return Err("crop_not_ready");
        }
        let base_qty = if self.watered { 3 } else { 2 };
        let bonus_qty = if self.fertilized { 2 } else { 0 };
        let mutation_threshold = if self.fertilized { 25 } else { 8 };
        let mutated = (roll_0_to_99 % 100) < mutation_threshold;
        Ok(HarvestResult {
            crop_id: self.crop_id.clone(),
            level: self.seed_level + if mutated { 5 } else { 0 },
            quantity: base_qty + bonus_qty,
            mutated,
        })
    }
}

// ============================================================================
// Phase 3: Dynamic Weather & Climate Illnesses
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WeatherKind {
    Clear,
    Rain,
    Storm,
    Heatwave,
    Blizzard,
    Sandstorm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IllnessKind {
    Heatstroke,
    Hypothermia,
    Fever,
    Bleeding,
    Fracture,
    Indigestion,
}

impl WeatherKind {
    /// Deterministic 20-minute weather cycle per region & biome.
    pub fn for_region_at(region_id: &str, now_secs: f64) -> Self {
        let slot = (now_secs.max(0.0) as u64) / 1200;
        let mut h = slot.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for b in region_id.bytes() {
            h = h.wrapping_mul(31).wrapping_add(u64::from(b));
        }
        let lower = region_id.to_ascii_lowercase();
        let roll = h % 10;
        if lower.contains("tundra") || lower.contains("snow") {
            match roll {
                0..=4 => Self::Clear,
                5..=7 => Self::Rain,
                _ => Self::Blizzard,
            }
        } else if lower.contains("desert") || lower.contains("savanna") {
            match roll {
                0..=4 => Self::Clear,
                5..=7 => Self::Heatwave,
                _ => Self::Sandstorm,
            }
        } else if lower.contains("tropical") || lower.contains("swamp") {
            match roll {
                0..=3 => Self::Clear,
                4..=6 => Self::Rain,
                7..=8 => Self::Storm,
                _ => Self::Heatwave,
            }
        } else {
            match roll {
                0..=5 => Self::Clear,
                6..=8 => Self::Rain,
                _ => Self::Storm,
            }
        }
    }

    /// Evaluates whether an unsheltered player contracts a climate illness.
    pub fn exposure_illness(self, climate_resistance: i32, is_sheltered: bool) -> Option<IllnessKind> {
        if is_sheltered || climate_resistance >= 20 {
            return None;
        }
        match self {
            Self::Heatwave | Self::Sandstorm => Some(IllnessKind::Heatstroke),
            Self::Blizzard => Some(IllnessKind::Hypothermia),
            Self::Storm => Some(IllnessKind::Fever),
            Self::Clear | Self::Rain => None,
        }
    }
}

impl IllnessKind {
    /// Returns true if `item_prototype` cures this illness (authentic Nexon remedies).
    pub fn is_cured_by(self, item_prototype: &str) -> bool {
        let lower = item_prototype.to_ascii_lowercase();
        match self {
            Self::Bleeding => lower.contains("bandage") || lower.contains("hemostatic"),
            Self::Fracture => lower.contains("splint") || lower.contains("cast"),
            Self::Heatstroke => lower.contains("cold") || lower.contains("ice") || lower.contains("water"),
            Self::Hypothermia => lower.contains("warm") || lower.contains("tea") || lower.contains("soup"),
            Self::Fever | Self::Indigestion => {
                lower.contains("medicine") || lower.contains("herb") || lower.contains("pill")
            }
        }
    }
}

// ============================================================================
// Phase 4: Savage Islands, Clan Outposts & Territory Wars
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClanOutpost {
    pub outpost_id: String,
    pub region_id: String,
    pub clan_id: String,
    pub clan_name: String,
    pub index_level: i32,
    pub shield_until: f64,
    pub last_collected_at: f64,
}

impl ClanOutpost {
    pub fn is_savage_island(region_id: &str) -> bool {
        let lower = region_id.to_ascii_lowercase();
        lower.contains("savage") || lower.contains("pvp") || lower.contains("war")
    }

    pub fn can_contest(&self, attacker_clan_id: &str, now: f64, war_window_open: bool) -> Result<(), &'static str> {
        if !war_window_open {
            return Err("war_window_closed");
        }
        if self.clan_id == attacker_clan_id {
            return Err("already_owned_by_clan");
        }
        if now < self.shield_until {
            return Err("outpost_shield_active");
        }
        Ok(())
    }

    /// Transfers outpost ownership after a successful Savage Island raid and grants a 6-hour shield.
    pub fn capture_by(&mut self, clan_id: &str, clan_name: &str, now: f64) {
        self.clan_id = clan_id.to_string();
        self.clan_name = clan_name.to_string();
        self.shield_until = now + 21_600.0;
        self.last_collected_at = now;
    }

    /// Computes accrued T-Stone / Clan Index yield since `last_collected_at`.
    pub fn collect_yield(&mut self, now: f64) -> i64 {
        let hours = ((now - self.last_collected_at).max(0.0) / 3600.0).min(24.0);
        let rate_per_hour = 150.0 * (self.index_level.max(1) as f64);
        let accrued = (hours * rate_per_hour).floor() as i64;
        if accrued > 0 {
            self.last_collected_at = now;
        }
        accrued
    }
}

/// Unified runtime store for all 4 Nexon Gameplay Parity subsystems.
#[derive(Debug, Default)]
pub struct GameplayWorldState {
    pub pets_by_owner: HashMap<String, Vec<TamedPet>>,
    pub farm_plots: HashMap<String, FarmPlot>,
    pub outposts: HashMap<String, ClanOutpost>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase1_taming_capture_riding_and_animal_pen() {
        assert!(!TamedPet::can_capture(80.0, 100.0));
        assert!(TamedPet::can_capture(30.0, 100.0));
        assert_eq!(TamedPet::saddlebag_slots_for_size(4), 40);

        let mut pet = TamedPet {
            pet_id: "pet-1".into(),
            owner_entity_id: "player-1".into(),
            entity_type: 2048,
            species_name: "Triceratops".into(),
            nickname: "Trike".into(),
            level: 35,
            hp: 100.0,
            max_hp: 500.0,
            attack_damage: 42,
            size_level: 4,
            energy: 20.0,
            max_energy: 100.0,
            saddlebag_capacity: TamedPet::saddlebag_slots_for_size(4),
            is_summoned: true,
            is_riding: true,
            in_pen_artifact_id: Some("pen-1".into()),
            captured_at: 1000.0,
        };
        assert!((pet.mount_speed_multiplier() - 1.45).abs() < 0.01);
        pet.feed(50.0);
        assert_eq!(pet.energy, 70.0);
        pet.tick_animal_pen(300.0);
        assert_eq!(pet.energy, 100.0);
    }

    #[test]
    fn phase2_farming_watering_fertilizing_and_harvest() {
        let plot = FarmPlot {
            plot_id: "plot-1".into(),
            region_id: "tamed-grassland-lv10-01".into(),
            owner_entity_id: "player-1".into(),
            tile_x: 50,
            tile_y: 60,
            crop_id: "flax".into(),
            seed_level: 20,
            planted_at: 1000.0,
            base_growth_secs: 135.0,
            watered: true,
            fertilized: true,
        };
        assert!(!plot.is_ready(1050.0));
        assert!(plot.is_ready(1105.0)); // 135 / 1.35 = 100s
        let res = plot.harvest(1105.0, 10).unwrap();
        assert_eq!(res.quantity, 5); // 3 watered + 2 fertilized
        assert!(res.mutated); // roll 10 < 25 fertilized threshold
        assert_eq!(res.level, 25);
    }

    #[test]
    fn phase3_dynamic_weather_and_illness_cures() {
        let w = WeatherKind::for_region_at("unstable-tundra-lv45", 2400.0);
        assert!(matches!(w, WeatherKind::Clear | WeatherKind::Rain | WeatherKind::Blizzard));
        assert_eq!(
            WeatherKind::Blizzard.exposure_illness(5, false),
            Some(IllnessKind::Hypothermia)
        );
        assert_eq!(WeatherKind::Blizzard.exposure_illness(25, false), None);
        assert_eq!(WeatherKind::Blizzard.exposure_illness(0, true), None);
        assert!(IllnessKind::Hypothermia.is_cured_by("warm_herb_tea"));
        assert!(IllnessKind::Bleeding.is_cured_by("clean_bandage"));
        assert!(!IllnessKind::Fracture.is_cured_by("cold_water"));
    }

    #[test]
    fn phase4_savage_island_clan_outpost_war_and_yield() {
        assert!(ClanOutpost::is_savage_island("savage-tropical-lv60-01"));
        assert!(!ClanOutpost::is_savage_island("tamed-grassland-lv10-01"));

        let mut outpost = ClanOutpost {
            outpost_id: "op-1".into(),
            region_id: "savage-tropical-lv60-01".into(),
            clan_id: "clan-a".into(),
            clan_name: "Alpha".into(),
            index_level: 3,
            shield_until: 5000.0,
            last_collected_at: 1000.0,
        };
        assert_eq!(outpost.can_contest("clan-b", 4000.0, true), Err("outpost_shield_active"));
        assert_eq!(outpost.can_contest("clan-b", 6000.0, false), Err("war_window_closed"));
        assert!(outpost.can_contest("clan-b", 6000.0, true).is_ok());

        let yield_amt = outpost.collect_yield(4600.0); // 1 hour * 150 * 3 = 450
        assert_eq!(yield_amt, 450);

        outpost.capture_by("clan-b", "Bravo", 6000.0);
        assert_eq!(outpost.clan_id, "clan-b");
        assert_eq!(outpost.shield_until, 27_600.0);
    }
}
