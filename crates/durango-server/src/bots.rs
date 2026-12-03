use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use durango_bot::{
    create_fresh_character, resume_character, run_bot_loop, BotArchetype, BotBrainConfig,
    BotCharacterConfig, BotClient, GridProvider, WalkableGrid,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{watch, RwLock};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::db::BotProfileRecord;
use crate::state::ServerState;
use crate::terrain::{LoadedTerrain, TerrainStore};

const BOT_NAME_POOL: &[&str] = &[
    "Kai", "Nora", "Tariq", "Mina", "Kuro", "Sora", "Vex", "Elena", "Darius", "Hana", "Jace",
    "Yuna",
];

pub struct TerrainWalkableGrid(pub Arc<LoadedTerrain>);

impl WalkableGrid for TerrainWalkableGrid {
    fn width(&self) -> u16 {
        self.0.width as u16
    }

    fn height(&self) -> u16 {
        self.0.height as u16
    }

    fn is_dry_land(&self, tx: u16, ty: u16) -> bool {
        self.0.is_dry_land(tx, ty)
    }
}

pub struct ServerGridProvider {
    terrains: Arc<TerrainStore>,
}

impl ServerGridProvider {
    pub fn new(terrains: Arc<TerrainStore>) -> Self {
        Self { terrains }
    }
}

impl GridProvider for ServerGridProvider {
    fn grid_for_region<'a>(
        &'a self,
        region_id: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Arc<dyn WalkableGrid>> + Send + 'a>>
    {
        Box::pin(async move {
            let terrain = self.terrains.get_or_load(region_id).await;
            let grid: Arc<dyn WalkableGrid> = Arc::new(TerrainWalkableGrid(terrain));
            grid
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpawnBotRequest {
    pub name: Option<String>,
    pub archetype: Option<String>,
    pub gender: Option<String>,
    pub job: Option<i32>,
    pub starter_outfit: Option<i32>,
    pub model_info: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BotSummary {
    pub bot_id: String,
    pub entity_id: String,
    pub owner_key: String,
    pub display_name: String,
    pub archetype: String,
    pub gender: String,
    pub job: i32,
    pub starter_outfit: i32,
    pub active: bool,
    pub online: bool,
    pub level: i32,
    pub region_id: String,
    pub t_stone: i64,
    pub last_active_at: f64,
}

struct RunningBotHandle {
    entity_id: String,
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

pub struct BotManager {
    active: Mutex<HashMap<String, RunningBotHandle>>,
    gateway_url: RwLock<String>,
    pace_multiplier: Mutex<f32>,
    pub max_bots: usize,
    pub hibernate_empty_regions: bool,
}

impl BotManager {
    pub fn new(max_bots: usize, hibernate_empty_regions: bool) -> Self {
        Self {
            active: Mutex::new(HashMap::new()),
            gateway_url: RwLock::new("http://127.0.0.1:8190".to_string()),
            pace_multiplier: Mutex::new(1.0),
            max_bots: max_bots.clamp(0, 64),
            hibernate_empty_regions,
        }
    }

    pub async fn set_gateway_url(&self, url: &str) {
        *self.gateway_url.write().await = url.trim_end_matches('/').to_string();
    }

    pub fn set_pace_multiplier(&self, pace: f32) {
        if let Ok(mut g) = self.pace_multiplier.lock() {
            *g = pace.clamp(0.02, 2.0);
        }
    }

    fn current_pace(&self) -> f32 {
        self.pace_multiplier.lock().map_or(1.0, |g| *g)
    }

    fn prune_finished_locked(map: &mut HashMap<String, RunningBotHandle>) {
        map.retain(|_, h| !h.task.is_finished());
    }

    pub fn active_count(&self) -> usize {
        let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_finished_locked(&mut g);
        g.len()
    }

    /// Creates a brand-new persistent AI survivor starting from real HTTP character creation (`POST /accounts` -> `POST /sessions` -> `POST /players`), marks `is_bot = 1`, persists `BotProfileRecord`, and starts autonomous play.
    pub async fn spawn_new_bot(
        &self,
        state: &ServerState,
        req: SpawnBotRequest,
    ) -> Result<BotSummary, String> {
        if self.max_bots == 0 {
            return Err("bot manager disabled (max_bots=0)".into());
        }
        if self.active_count() >= self.max_bots {
            return Err(format!("max active bots reached ({})", self.max_bots));
        }

        let arch = BotArchetype::parse(req.archetype.as_deref().unwrap_or("Gatherer"));
        let existing = state.db.list_bot_profiles().unwrap_or_default();
        let idx = existing.len();

        let base_raw = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                let pick = BOT_NAME_POOL[idx % BOT_NAME_POOL.len()];
                if idx < BOT_NAME_POOL.len() {
                    pick.to_string()
                } else {
                    format!("{pick}{idx}")
                }
            });
        let stripped = base_raw
            .strip_prefix("[Bot]")
            .or_else(|| base_raw.strip_prefix("[bot]"))
            .unwrap_or(&base_raw)
            .trim();
        let mut display_name = format!("[Bot] {stripped}");
        if display_name.chars().count() > 24 {
            display_name = display_name.chars().take(24).collect();
        }
        if state
            .db
            .character_name_exists(&display_name)
            .unwrap_or(false)
        {
            let tag = &Uuid::new_v4().simple().to_string()[..4];
            let stem: String = stripped.chars().take(13).collect();
            display_name = format!("[Bot] {stem}-{tag}");
        }

        let gender = match req.gender.as_deref().map(str::trim) {
            Some(g) if g.eq_ignore_ascii_case("female") => "female".to_string(),
            Some(g) if g.eq_ignore_ascii_case("male") => "male".to_string(),
            _ if idx % 2 == 1 => "female".to_string(),
            _ => "male".to_string(),
        };
        let job = req
            .job
            .unwrap_or_else(|| arch.recommended_job())
            .clamp(0, 7);
        let starter_outfit = req.starter_outfit.unwrap_or(job).clamp(0, 7);
        let model_info = req
            .model_info
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                serde_json::json!({
                    "hair_id": (idx % 6) + 1,
                    "starter_outfit": starter_outfit,
                    "is_bot": true
                })
                .to_string()
            });

        let bot_id = format!("bot-{}", &Uuid::new_v4().simple().to_string()[..10]);
        let owner_secret = format!("durango-bot-{bot_id}-{}", Uuid::new_v4().simple());
        let join_password = state.effective_join_password();
        let gw = self.gateway_url.read().await.clone();

        let char_cfg = BotCharacterConfig {
            display_name: display_name.clone(),
            owner_secret: owner_secret.clone(),
            gender: gender.clone(),
            job,
            starter_outfit,
            model_info: model_info.clone(),
            join_password,
        };
        let sess = create_fresh_character(&gw, &char_cfg)
            .await
            .map_err(|e| e.to_string())?;
        let _ = state.db.set_character_is_bot(&sess.entity_id, true);

        let now = ServerState::now_unix_secs();
        let gender_code = if gender == "female" { 1 } else { 0 };
        let prof = BotProfileRecord {
            bot_id: bot_id.clone(),
            owner_secret,
            owner_key: sess.owner_key.clone(),
            entity_id: sess.entity_id.clone(),
            display_name: display_name.clone(),
            archetype: arch.as_str().to_string(),
            gender: gender_code,
            job,
            starter_outfit,
            model_info,
            active: true,
            region_hint: crate::state::DEFAULT_REGION_CODE.to_string(),
            created_at: now,
            last_active_at: now,
        };
        state
            .db
            .upsert_bot_profile(&prof)
            .map_err(|e| format!("failed to persist bot profile: {e}"))?;

        let client = BotClient::connect_and_ready(&sess)
            .await
            .map_err(|e| e.to_string())?;
        self.launch_bot_task(state, &prof, client);

        state.db.log_audit(
            now,
            "WORLD",
            &display_name,
            "127.0.0.1",
            crate::state::DEFAULT_REGION_CODE,
            &format!(
                "Spawned new AI bot {} (archetype={}, job={}, gender={})",
                prof.bot_id, prof.archetype, prof.job, prof.gender
            ),
        );
        self.summary_for_profile(state, &prof).await
    }

    /// Reconnects and resumes a previously created persisted bot character (preserving level, gear, inventory, and quests).
    pub async fn respawn_bot(
        &self,
        state: &ServerState,
        id_or_name: &str,
    ) -> Result<BotSummary, String> {
        let prof = state
            .db
            .find_bot_profile(id_or_name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("bot not found: {id_or_name}"))?;

        let already_running = {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            Self::prune_finished_locked(&mut g);
            g.contains_key(&prof.bot_id)
        };
        if already_running {
            return self.summary_for_profile(state, &prof).await;
        }
        if self.active_count() >= self.max_bots {
            return Err(format!("max active bots reached ({})", self.max_bots));
        }

        if let Ok(Some(ch)) = state.db.get_by_entity_id(&prof.entity_id) {
            if ch.life <= 0.0 {
                let _ = state.db.update_survival(
                    &prof.entity_id,
                    100.0,
                    ch.stamina.max(100.0),
                    ch.energy.max(100.0),
                    ch.fatigue.min(50.0),
                );
            }
        }

        let gw = self.gateway_url.read().await.clone();
        let join_password = state.effective_join_password();
        let sess = resume_character(&gw, &prof.owner_secret, &prof.entity_id, join_password.as_deref())
            .await
            .map_err(|e| e.to_string())?;
        let _ = state.db.set_character_is_bot(&sess.entity_id, true);

        let now = ServerState::now_unix_secs();
        let _ = state.db.set_bot_profile_active(&prof.bot_id, true, now);
        let client = BotClient::connect_and_ready(&sess)
            .await
            .map_err(|e| e.to_string())?;
        self.launch_bot_task(state, &prof, client);

        state.db.log_audit(
            now,
            "WORLD",
            &prof.display_name,
            "127.0.0.1",
            &prof.region_hint,
            &format!("Respawned persisted AI bot {} ({})", prof.bot_id, prof.archetype),
        );
        let updated = state
            .db
            .find_bot_profile(&prof.bot_id)
            .ok()
            .flatten()
            .unwrap_or(prof);
        self.summary_for_profile(state, &updated).await
    }

    /// Gracefully disconnects an active bot while keeping its character/gear persisted in SQLite for future `/respawn`.
    pub async fn despawn_bot(
        &self,
        state: &ServerState,
        id_or_name: &str,
    ) -> Result<BotSummary, String> {
        let prof = state
            .db
            .find_bot_profile(id_or_name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("bot not found: {id_or_name}"))?;

        let handle_opt = {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            g.remove(&prof.bot_id)
        };
        if let Some(h) = handle_opt {
            let _ = h.shutdown_tx.send(true);
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            h.task.abort();
            let _ = state.kick_by_entity(&h.entity_id).await;
        } else {
            let _ = state.kick_by_entity(&prof.entity_id).await;
        }
        let now = ServerState::now_unix_secs();
        let _ = state.db.set_bot_profile_active(&prof.bot_id, false, now);
        state.db.log_audit(
            now,
            "WORLD",
            &prof.display_name,
            "127.0.0.1",
            &prof.region_hint,
            &format!("Despawned AI bot {} (character preserved in SQLite)", prof.bot_id),
        );
        let updated = state
            .db
            .find_bot_profile(&prof.bot_id)
            .ok()
            .flatten()
            .unwrap_or(prof);
        self.summary_for_profile(state, &updated).await
    }

    pub async fn auto_respawn_active_bots(&self, state: &ServerState) {
        let profiles = state.db.list_bot_profiles().unwrap_or_default();
        for prof in profiles.into_iter().filter(|p| p.active) {
            if self.active_count() >= self.max_bots {
                break;
            }
            if let Err(err) = self.respawn_bot(state, &prof.bot_id).await {
                tracing::warn!(bot_id = %prof.bot_id, %err, "failed to auto-respawn persisted bot");
            }
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }
    }

    pub fn shutdown_all(&self) {
        let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        for (_, h) in g.drain() {
            let _ = h.shutdown_tx.send(true);
            h.task.abort();
        }
    }

    pub async fn list_bots(&self, state: &ServerState) -> Vec<BotSummary> {
        let profiles = state.db.list_bot_profiles().unwrap_or_default();
        let mut out = Vec::with_capacity(profiles.len());
        for prof in profiles {
            if let Ok(sum) = self.summary_for_profile(state, &prof).await {
                out.push(sum);
            }
        }
        out
    }

    fn launch_bot_task(&self, state: &ServerState, prof: &BotProfileRecord, client: BotClient) {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let cfg = BotBrainConfig {
            bot_id: prof.bot_id.clone(),
            archetype: BotArchetype::parse(&prof.archetype),
            hibernate_empty_regions: self.hibernate_empty_regions,
            pace_multiplier: self.current_pace(),
        };
        let provider = ServerGridProvider::new(state.terrains.clone());
        let eid = prof.entity_id.clone();
        let eid_log = eid.clone();
        let bot_id_log = prof.bot_id.clone();
        let exit_rx = shutdown_rx.clone();
        let task = tokio::spawn(async move {
            run_bot_loop(client, cfg, &provider, shutdown_rx).await;
            if !*exit_rx.borrow() {
                tracing::warn!(
                    bot_id = %bot_id_log,
                    entity_id = %eid_log,
                    "bot loop exited unexpectedly"
                );
            }
        });

        let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune_finished_locked(&mut g);
        if let Some(old) = g.insert(
            prof.bot_id.clone(),
            RunningBotHandle {
                entity_id: eid,
                shutdown_tx,
                task,
            },
        ) {
            let _ = old.shutdown_tx.send(true);
            old.task.abort();
        }
    }

    async fn summary_for_profile(
        &self,
        state: &ServerState,
        prof: &BotProfileRecord,
    ) -> Result<BotSummary, String> {
        let online = {
            let live = state.live_clients.read().await;
            live.contains_key(&prof.entity_id)
        } || {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            Self::prune_finished_locked(&mut g);
            g.contains_key(&prof.bot_id)
        };
        let ch_opt = state.resolve_character(&prof.entity_id).await;
        let t_stone = state
            .db
            .get_t_stone(&prof.entity_id)
            .unwrap_or(crate::state::DEFAULT_STARTING_T_STONE);
        Ok(BotSummary {
            bot_id: prof.bot_id.clone(),
            entity_id: prof.entity_id.clone(),
            owner_key: prof.owner_key.clone(),
            display_name: prof.display_name.clone(),
            archetype: prof.archetype.clone(),
            gender: if prof.gender == 1 {
                "female".to_string()
            } else {
                "male".to_string()
            },
            job: prof.job,
            starter_outfit: prof.starter_outfit,
            active: prof.active,
            online,
            level: ch_opt.as_ref().map_or(1, |c| c.level),
            region_id: ch_opt.map_or_else(|| prof.region_hint.clone(), |c| c.region_id),
            t_stone,
            last_active_at: prof.last_active_at,
        })
    }
}
