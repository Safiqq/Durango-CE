use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use durango_wire::{BOARDING_ON_AIR_BALLOON, BUILDING_STATE_COMPLETED};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::client::BotClient;
use crate::nav::{find_nearest_dry_tile, tile_to_world, world_to_tile, WalkableGrid};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BotArchetype {
    Gatherer,
    Hunter,
    Builder,
    Explorer,
    Crafter,
}

impl BotArchetype {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hunter" | "combat" => Self::Hunter,
            "builder" | "architect" => Self::Builder,
            "explorer" | "scout" => Self::Explorer,
            "crafter" | "smith" => Self::Crafter,
            _ => Self::Gatherer,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gatherer => "Gatherer",
            Self::Hunter => "Hunter",
            Self::Builder => "Builder",
            Self::Explorer => "Explorer",
            Self::Crafter => "Crafter",
        }
    }

    pub fn recommended_job(self) -> i32 {
        match self {
            Self::Gatherer => 5, // Farmer
            Self::Hunter => 0,   // Soldier
            Self::Builder => 4,  // Engineer
            Self::Explorer => 2, // Student
            Self::Crafter => 3,  // Homemaker
        }
    }
}

#[derive(Debug, Clone)]
pub struct BotBrainConfig {
    pub bot_id: String,
    pub archetype: BotArchetype,
    /// When `true` (default on VPS), bots enter low-rate keepalive hibernation in regions with 0 human players.
    pub hibernate_empty_regions: bool,
    /// Multiplies inter-waypoint sleep time (`1.0` = real human speed, `< 1.0` = fast integration test cadence).
    pub pace_multiplier: f32,
}

pub trait GridProvider: Send + Sync {
    fn grid_for_region<'a>(
        &'a self,
        region_id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Arc<dyn WalkableGrid>> + Send + 'a>>;
}

pub struct OpenGridProvider {
    pub width: u16,
    pub height: u16,
}

impl Default for OpenGridProvider {
    fn default() -> Self {
        Self {
            width: 256,
            height: 256,
        }
    }
}

impl GridProvider for OpenGridProvider {
    fn grid_for_region<'a>(
        &'a self,
        _region_id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Arc<dyn WalkableGrid>> + Send + 'a>> {
        let grid: Arc<dyn WalkableGrid> = Arc::new(crate::nav::OpenGrid {
            width: self.width,
            height: self.height,
        });
        Box::pin(async move { grid })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BotState {
    UnmountBalloon,
    RestAndRecover,
    GatherNearby,
    HuntWildlife,
    CraftGear,
    BuildCamp,
    ExploreIsland,
    Hibernate,
}

/// Compact SplitMix64 PRNG so each bot exhibits reproducible yet varied behavior without heavy RNG deps.
struct Rng(u64);

impl Rng {
    fn from_seed_str(s: &str) -> Self {
        let mut h = 0x9E37_79B9_7F4A_7C15u64;
        for b in s.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            h ^= h >> 27;
        }
        Self(h.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64);
        lo + (hi - lo) * (unit as f32)
    }

    fn range_i32(&mut self, lo: i32, hi_inclusive: i32) -> i32 {
        if hi_inclusive <= lo {
            return lo;
        }
        let span = (hi_inclusive - lo + 1) as u64;
        lo + (self.next_u64() % span) as i32
    }
}

fn has_human_in_region(client: &BotClient) -> bool {
    client
        .world
        .players
        .values()
        .any(|p| p.entity_id != client.world.entity_id && !p.name.starts_with("[Bot]"))
}

fn near_human(client: &BotClient, wx: f32, wy: f32, min_dist: f32) -> bool {
    client.world.players.values().any(|p| {
        p.entity_id != client.world.entity_id
            && !p.name.starts_with("[Bot]")
            && (p.pos_x - wx).hypot(p.pos_y - wy) < min_dist
    })
}

fn near_harbor_or_warphole(client: &BotClient, wx: f32, wy: f32) -> bool {
    client.world.artifacts.values().any(|a| {
        (a.entity_type == 7001 || a.entity_type == 9450)
            && (f32::from(a.tile_x) * 200.0 - wx).hypot(f32::from(a.tile_y) * 200.0 - wy) < 800.0
    })
}

fn is_bot_social_crowded(client: &BotClient, wx: f32, wy: f32) -> bool {
    client.world.players.values().any(|p| {
        p.entity_id != client.world.entity_id
            && p.name.starts_with("[Bot]")
            && (p.pos_x - wx).hypot(p.pos_y - wy) < 500.0
    })
}

/// Runs the autonomous Utility AI + HFSM loop until `shutdown_rx` becomes `true` or TCP disconnects.
pub async fn run_bot_loop(
    mut client: BotClient,
    cfg: BotBrainConfig,
    grid_provider: &dyn GridProvider,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut rng = Rng::from_seed_str(&cfg.bot_id);
    let mut current_state = BotState::ExploreIsland;
    let mut commit_until = Instant::now();
    let mut built_camp = false;
    let mut claimed_estate = false;
    let mut sailed_unstable = false;
    let mut steps: u64 = 0;

    loop {
        steps = steps.saturating_add(1);
        if *shutdown_rx.borrow() {
            break;
        }
        let region_id = client.world.region_id.clone();
        let grid = grid_provider.grid_for_region(&region_id).await;

        // Pump any inbound broadcasts briefly
        if client.drain_for(Duration::from_millis(80)).await.is_err() {
            break;
        }
        if *shutdown_rx.borrow() {
            break;
        }

        // Priority 0: Revive immediately if unconscious so bots never stay frozen dead
        if !client.world.is_alive || client.world.life <= 0.0 {
            let _ = client.revive_nearby().await;
            tokio::time::sleep(Duration::from_millis(
                (600.0 * cfg.pace_multiplier).clamp(40.0, 800.0) as u64,
            ))
            .await;
            continue;
        }

        // Priority 1: Region hibernation when no human players are present (after initial roam/departure steps)
        let human_present = has_human_in_region(&client);
        if cfg.hibernate_empty_regions
            && steps >= 6
            && !human_present
            && !client.world.riding_balloon
        {
            if current_state != BotState::Hibernate {
                current_state = BotState::Hibernate;
                let _ = client.cancel_action().await;
            }
            if client.keepalive().await.is_err() {
                break;
            }
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis((2200.0 * cfg.pace_multiplier).clamp(80.0, 2500.0) as u64)) => {}
            }
            continue;
        }

        // Priority 2: Unmount arrival air-balloon onto dry land before doing anything else
        if client.world.riding_balloon
            || client
                .world
                .players
                .get(&client.world.entity_id)
                .is_some_and(|p| p.appearance.boarding_on == BOARDING_ON_AIR_BALLOON)
        {
            current_state = BotState::UnmountBalloon;
            let _ = client.unmount_balloon().await;
            let ui_pause = (rng.range_f32(0.5, 1.0) * cfg.pace_multiplier).clamp(0.03, 1.2);
            tokio::time::sleep(Duration::from_secs_f32(ui_pause)).await;
            continue;
        }

        // Explorer / Hunter bots organically sail from Tamed Island out to Unstable Savanna
        if !sailed_unstable
            && client.world.region_id == "tamed-grassland-lv10-01"
            && matches!(cfg.archetype, BotArchetype::Explorer | BotArchetype::Hunter)
            && steps >= 3
        {
            if let Some((dock_id, dock_tile)) = client
                .world
                .artifacts
                .values()
                .find(|a| a.entity_type == 7001)
                .map(|a| (a.entity_id.clone(), (a.tile_x, a.tile_y)))
            {
                let _ = client
                    .walk_to(
                        grid.as_ref(),
                        (f32::from(dock_tile.0) * 200.0, f32::from(dock_tile.1) * 200.0),
                        rng.next_u64(),
                        cfg.pace_multiplier,
                    )
                    .await;
                if client
                    .travel_by_archipelago("unstable-savanna-lv15-01", &dock_id, dock_tile)
                    .await
                    .is_ok()
                {
                    sailed_unstable = true;
                    steps = 0;
                    continue;
                }
            }
        }

        // Utility evaluation when commitment timer expires or resting recovers
        if Instant::now() >= commit_until
            || (current_state == BotState::RestAndRecover && client.world.fatigue <= 15.0 && client.world.life >= 85.0)
            || current_state == BotState::Hibernate
        {
            if current_state == BotState::RestAndRecover && client.world.is_resting {
                let _ = client.cancel_action().await;
            }
            current_state = pick_next_state(&client, cfg.archetype, built_camp, current_state);
            let commit_secs = rng.range_f32(6.0, 15.0) * cfg.pace_multiplier;
            commit_until = Instant::now() + Duration::from_secs_f32(commit_secs.clamp(0.4, 16.0));
        }

        let pace = cfg.pace_multiplier;
        let res = match current_state {
            BotState::UnmountBalloon => client.unmount_balloon().await,
            BotState::RestAndRecover => {
                // Move slightly clear of harbor/warphole before resting, or use own completed tent if near
                let tent = client
                    .world
                    .artifacts
                    .values()
                    .find(|a| {
                        a.founder_entity_id == client.world.entity_id
                            && a.entity_type == 11062
                            && a.building_state == BUILDING_STATE_COMPLETED
                    })
                    .cloned();
                if let Some(t) = tent {
                    let goal = tile_to_world(t.tile_x, t.tile_y);
                    let _ = client.walk_to(grid.as_ref(), goal, rng.next_u64(), pace).await;
                    let _ = client.rest_on(&t.entity_id, t.tile_x, t.tile_y).await;
                } else {
                    let (sx, sy) = world_to_tile(grid.as_ref(), client.world.pos_x, client.world.pos_y);
                    if let Some((dx, dy)) = find_nearest_dry_tile(grid.as_ref(), (sx, sy), 6) {
                        let _ = client.rest_on("ground", dx, dy).await;
                    }
                }
                Ok(())
            }
            BotState::GatherNearby => {
                let (cx, cy) = world_to_tile(grid.as_ref(), client.world.pos_x, client.world.pos_y);
                let mut gathered = false;
                for attempt in 0..4u16 {
                    let dx = rng.range_i32(-6, 6);
                    let dy = rng.range_i32(-6, 6);
                    let tx = (i32::from(cx) + dx).clamp(2, i32::from(grid.width()) - 3) as u16;
                    let ty = (i32::from(cy) + dy).clamp(2, i32::from(grid.height()) - 3) as u16;
                    let target_w = tile_to_world(tx, ty);
                    if !grid.is_dry_land(tx, ty)
                        || near_human(&client, target_w.0, target_w.1, 1000.0)
                        || is_bot_social_crowded(&client, target_w.0, target_w.1)
                        || near_harbor_or_warphole(&client, target_w.0, target_w.1)
                    {
                        continue;
                    }
                    let _ = client.walk_to(grid.as_ref(), target_w, rng.next_u64(), pace).await;
                    let etype = if attempt % 2 == 0 { 16048 } else { 16001 };
                    if let Ok(touched) = client.touch_tile(tx, ty, etype).await {
                        if let Some(gen) = touched.collectible.generators.first() {
                            let _ = client
                                .collect(&touched.collectible.entity_id, tx, ty, &gen.id, gen.level.max(1), "")
                                .await;
                            gathered = true;
                            break;
                        }
                    }
                }
                if !gathered {
                    let _ = wander_step(&mut client, grid.as_ref(), &mut rng, pace).await;
                }
                Ok(())
            }
            BotState::CraftGear => {
                if let Some(knife) = client.world.find_item("stone_knife").map(|i| i.id.clone()) {
                    let _ = client.equip_item("main", durango_wire::EQUIP_SLOT_1, &knife).await;
                } else if let Some(mat) = client
                    .world
                    .inventory
                    .iter()
                    .find(|it| {
                        !client.world.equipments.values().any(|eq| eq.id == it.id)
                            && !it.prototype.starts_with("clothes_")
                    })
                    .map(|i| i.id.clone())
                {
                    let mats = BTreeMap::from([("material".to_string(), vec![mat])]);
                    let _ = client.craft("stone_knife", mats, None).await;
                }
                Ok(())
            }
            BotState::BuildCamp => {
                if !claimed_estate {
                    let (cx, cy) = world_to_tile(grid.as_ref(), client.world.pos_x, client.world.pos_y);
                    let cell_x = (cx / 8).min(255) as u8;
                    let cell_y = (cy / 8).min(255) as u8;
                    if client.declare_estate(cell_x, cell_y).await.is_ok() {
                        claimed_estate = true;
                    }
                }
                if !built_camp {
                    let (cx, cy) = world_to_tile(grid.as_ref(), client.world.pos_x, client.world.pos_y);
                    if let Some((bx, by)) = find_nearest_dry_tile(grid.as_ref(), (cx + 2, cy + 2), 10) {
                        let bw = tile_to_world(bx, by);
                        if !near_human(&client, bw.0, bw.1, 600.0)
                            && !near_harbor_or_warphole(&client, bw.0, bw.1)
                        {
                            let _ = client.walk_to(grid.as_ref(), bw, rng.next_u64(), pace).await;
                            if client.occupy_build_complete("tent", bx, by, 2, 2, "").await.is_ok() {
                                built_camp = true;
                            }
                        }
                    }
                }
                Ok(())
            }
            BotState::HuntWildlife => {
                let target = client
                    .world
                    .animals
                    .values()
                    .filter(|a| a.is_alive && !near_human(&client, a.pos_x, a.pos_y, 600.0))
                    .min_by(|a, b| {
                        let da = (a.pos_x - client.world.pos_x).hypot(a.pos_y - client.world.pos_y);
                        let db = (b.pos_x - client.world.pos_x).hypot(b.pos_y - client.world.pos_y);
                        da.total_cmp(&db)
                    })
                    .cloned();
                if let Some(ani) = target {
                    let _ = client.hunt_animal(grid.as_ref(), &ani.entity_id, rng.next_u64()).await;
                } else {
                    let _ = wander_step(&mut client, grid.as_ref(), &mut rng, pace).await;
                }
                Ok(())
            }
            BotState::ExploreIsland => wander_step(&mut client, grid.as_ref(), &mut rng, pace).await,
            BotState::Hibernate => Ok(()),
        };

        if res.is_err() {
            break;
        }

        // Human UI micro-pause between tasks
        let pause_secs = (rng.range_f32(0.8, 2.2) * cfg.pace_multiplier).clamp(0.05, 2.5);
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = tokio::time::sleep(Duration::from_secs_f32(pause_secs)) => {}
        }
    }
}

fn pick_next_state(
    client: &BotClient,
    archetype: BotArchetype,
    built_camp: bool,
    prev: BotState,
) -> BotState {
    // Urgent survival override with hysteresis
    if client.world.fatigue >= 65.0 || client.world.life < 45.0 {
        return BotState::RestAndRecover;
    }

    let mut scores: Vec<(BotState, f32)> = vec![
        (BotState::GatherNearby, 0.35),
        (BotState::ExploreIsland, 0.30),
        (BotState::CraftGear, 0.20),
        (BotState::HuntWildlife, if !client.world.animals.is_empty() { 0.25 } else { 0.05 }),
        (BotState::BuildCamp, if !built_camp { 0.25 } else { 0.05 }),
    ];

    for (st, sc) in &mut scores {
        match (archetype, *st) {
            (BotArchetype::Gatherer, BotState::GatherNearby) => *sc += 0.50,
            (BotArchetype::Hunter, BotState::HuntWildlife) => *sc += 0.55,
            (BotArchetype::Builder, BotState::BuildCamp) => *sc += 0.55,
            (BotArchetype::Explorer, BotState::ExploreIsland) => *sc += 0.55,
            (BotArchetype::Crafter, BotState::CraftGear) => *sc += 0.50,
            _ => {}
        }
        if *st == prev {
            *sc += 0.12; // hysteresis against rapid switching
        }
    }

    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores[0].0
}

async fn wander_step(
    client: &mut BotClient,
    grid: &dyn WalkableGrid,
    rng: &mut Rng,
    pace: f32,
) -> Result<(), crate::client::BotError> {
    let (cx, cy) = world_to_tile(grid, client.world.pos_x, client.world.pos_y);
    for _ in 0..8 {
        let dx = rng.range_i32(-14, 14);
        let dy = rng.range_i32(-14, 14);
        let tx = (i32::from(cx) + dx).clamp(3, i32::from(grid.width()) - 4) as u16;
        let ty = (i32::from(cy) + dy).clamp(3, i32::from(grid.height()) - 4) as u16;
        if let Some((gx, gy)) = find_nearest_dry_tile(grid, (tx, ty), 6) {
            let w = tile_to_world(gx, gy);
            if near_harbor_or_warphole(client, w.0, w.1) || is_bot_social_crowded(client, w.0, w.1) {
                continue;
            }
            return client.walk_to(grid, w, rng.next_u64(), pace).await;
        }
    }
    Ok(())
}
