use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use durango_wire::{
    encode_frame, pack_empty_struct, try_decode_frame, AcceptMissionMsg, ActivateFactionMsg,
    AdvisorTargetsMsg, AppearAnimalMsg, AppearArtifactMsg, AppearPlayerMsg, ArchipelagoMsg,
    ArchipelagoRouteMsg, Auth, BattleBegunMsg, BuildArtifactMsg, CancelCraftingMsg, CollectMsg,
    CompleteArtifactMsg, CraftMsg, CustomQuestEventMsg, DamagedMsg,
    DeclareEstateMsg, DisappearEntity, DumpItemsMsg, EntityRevivedMsg, EquipMsg, EquipmentsMsg, ExpGainedMsg,
    FactionsMsg, GetClock, GetQuestStateMsg, GetQuestsMsg, InventoryMsg, InventoryUpdatedMsg, ItemMsg,
    Location, MemoCollectedMsg, MemosMsg, MissionInfosMsg, MissionMsg, MountAirBalloonMsg,
    MoveMsg, Movement, NotifyQuestProceedMsg, OccupyArtifactSiteMsg, PioneerGradeInfoMsg,
    PointOfInterestMsg, QuestCategoriesMsg, QuestRewardResultsMsg, QuestStartedMsg,
    QuestStateMsg, QuestToDoMsg, QuestsMsg, RawFrame, ReceiveAdvisorRewardMsg,
    RecommendArchipelagoMsg, RecommendMissionsMsg, RegionMsg, RequestQuestRewardMsg, RestOnMsg,
    ReturnToEstateMsg, ReviveMsg, RoutesOfArchipelagoMsg, RunDownMsg, RunUpMsg, SayInExclusiveChannelMsg,
    SelectBattleTargetMsg, SingleStringMsg, StatisticsMsg, SurvivalMsg, TeleportedMsg, TouchMsg,
    TouchedMsg, TravelByRegionInArchipelagoMsg, TravelByRegionMsg, TravelToStableRegionMsg,
    UseBattleActionMsg, UseItemMsg, WalletUpdatedMsg, TC_ABORT, TC_ACCEPT_MISSION,
    TC_ACTIVATE_FACTION, TC_ADVISOR_TARGETS, TC_APPEAR_ANIMAL, TC_APPEAR_ARTIFACT,
    TC_APPEAR_PLAYER, TC_ARCHIPELAGO, TC_AUTH, TC_BATTLE_BEGUN, TC_BATTLE_ENDED,
    TC_BUILD_ARTIFACT, TC_CANCEL, TC_CANCEL_CRAFTING, TC_COLLECT, TC_COLLECTED,
    TC_COMPLETE_ARTIFACT, TC_CRAFT, TC_CRAFTED, TC_CUSTOM_QUEST_EVENT, TC_DAMAGED,
    TC_DECLARE_ESTATE, TC_DISAPPEAR_ENTITY, TC_DISCOVER_ANIMAL, TC_DUMP_ITEMS, TC_EMIGRATED, TC_ENTER_BATTLE,
    TC_ENTITY_DIED, TC_ENTITY_REVIVED, TC_EQUIP, TC_EQUIPMENTS, TC_EXIT_BATTLE, TC_EXPLORE_POI, TC_EXP_GAINED,
    TC_FACTIONS, TC_GET_ADVISOR_TARGETS, TC_GET_ARCHIPELAGO, TC_GET_CLOCK, TC_GET_FACTIONS,
    TC_GET_MEMOS, TC_GET_MISSIONS, TC_GET_QUESTS, TC_GET_QUEST_CATEGORIES, TC_GET_QUEST_STATE,
    TC_GET_ROUTE_OF_ARCHIPELAGO, TC_INVENTORY, TC_INVENTORY_UPDATED, TC_KEEPALIVE, TC_MEMOS,
    TC_MEMO_COLLECTED, TC_MISSION_INFOS, TC_MOVE, TC_NOTIFY_QUEST_PROCEED,
    TC_OCCUPY_ARTIFACT_SITE, TC_OK, TC_PIONEER_GRADE_INFO, TC_QUESTS, TC_QUEST_CATEGORIES,
    TC_QUEST_REWARD_RESULTS, TC_QUEST_STARTED, TC_QUEST_STATE, TC_READY, TC_RECEIVE_ADVISOR_REWARD,
    TC_RECOMMEND_ARCHIPELAGO, TC_RECOMMEND_MISSIONS, TC_REGION, TC_REQUEST_QUEST_REWARD,
    TC_REST_ON, TC_RETURN_TO_ESTATE, TC_RETURN_TO_HOME, TC_REVIVE, TC_REVIVED, TC_ROUTES_OF_ARCHIPELAGO, TC_RUN_DOWN,
    TC_RUN_UP, TC_SAY_IN_EXCLUSIVE_CHANNEL, TC_SELECT_BATTLE_TARGET, TC_SET_AS_HOME, TC_STATISTICS,
    TC_SURVIVAL, TC_TELEPORTED, TC_TOUCH, TC_TOUCHED, TC_TRAVEL_BY_REGION,
    TC_TRAVEL_BY_REGION_IN_ARCHIPELAGO, TC_TRAVEL_TO_STABLE_REGION, TC_UNMOUNT_AIR_BALLOON,
    TC_USE_BATTLE_ACTION, TC_USE_ITEM, TC_WALLET_UPDATED, TC_WELCOME,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::nav::{plan_human_waypoints, tile_to_world, world_to_tile, WalkableGrid};

#[derive(Debug)]
pub enum BotError {
    Http(String),
    Io(std::io::Error),
    Wire(durango_wire::WireError),
    Timeout(&'static str),
    Protocol(String),
}

impl std::fmt::Display for BotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BotError::Http(s) => write!(f, "http error: {s}"),
            BotError::Io(e) => write!(f, "io error: {e}"),
            BotError::Wire(e) => write!(f, "wire error: {e}"),
            BotError::Timeout(ctx) => write!(f, "timeout waiting for {ctx}"),
            BotError::Protocol(s) => write!(f, "protocol error: {s}"),
        }
    }
}

impl std::error::Error for BotError {}

impl From<std::io::Error> for BotError {
    fn from(e: std::io::Error) -> Self {
        BotError::Io(e)
    }
}

impl From<durango_wire::WireError> for BotError {
    fn from(e: durango_wire::WireError) -> Self {
        BotError::Wire(e)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotCharacterConfig {
    pub display_name: String,
    pub owner_secret: String,
    /// `"male"` or `"female"` (matching `POST /players` HTTP schema).
    pub gender: String,
    pub job: i32,
    pub starter_outfit: i32,
    pub model_info: String,
    pub join_password: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BotSession {
    pub owner_key: String,
    pub entity_id: String,
    pub session_token: String,
    pub tcp_addr: String,
}

/// Live client-side mirror of everything streamed to a connected survivor.
#[derive(Debug, Default, Clone)]
pub struct BotWorldState {
    pub entity_id: String,
    pub name: String,
    pub region_id: String,
    pub terrain_id: String,
    pub pos_x: f32,
    pub pos_y: f32,
    pub level: i32,
    pub exp: i32,
    pub life: f32,
    pub max_life: f32,
    pub is_alive: bool,
    pub stamina: f32,
    pub energy: f32,
    pub fatigue: f32,
    pub is_resting: bool,
    pub riding_balloon: bool,
    pub t_stone: i64,
    pub pioneer_grade: i32,
    pub pioneer_points: f32,
    pub in_battle: bool,
    pub battle_target_id: Option<String>,
    pub inventory: Vec<ItemMsg>,
    pub equipments: BTreeMap<String, ItemMsg>,
    pub players: HashMap<String, AppearPlayerMsg>,
    pub artifacts: HashMap<String, AppearArtifactMsg>,
    pub animals: HashMap<String, AppearAnimalMsg>,
    pub quest_categories: Option<QuestCategoriesMsg>,
    pub quests_by_cat: HashMap<String, Vec<QuestToDoMsg>>,
    pub quest_states: BTreeMap<String, i32>,
    pub quest_rewards_claimed: Vec<QuestRewardResultsMsg>,
    pub factions: Option<FactionsMsg>,
    pub missions: Vec<MissionMsg>,
    pub advisors: Option<AdvisorTargetsMsg>,
    pub memos: BTreeMap<i32, Vec<u16>>,
    pub archipelago_routes: Vec<ArchipelagoRouteMsg>,
    pub current_archipelago: Option<ArchipelagoMsg>,
    pub last_touched: Option<TouchedMsg>,
    pub move_reject_count: u64,
    pub abort_messages: Vec<String>,
    expecting_teleport: bool,
}

impl BotWorldState {
    pub fn find_item(&self, proto_or_substr: &str) -> Option<&ItemMsg> {
        self.inventory
            .iter()
            .find(|i| i.prototype.eq_ignore_ascii_case(proto_or_substr))
            .or_else(|| {
                let needle = proto_or_substr.to_ascii_lowercase();
                self.inventory
                    .iter()
                    .find(|i| i.prototype.to_ascii_lowercase().contains(&needle))
            })
    }

    pub fn count_items(&self, proto_or_substr: &str) -> usize {
        let needle = proto_or_substr.to_ascii_lowercase();
        self.inventory
            .iter()
            .filter(|i| {
                i.prototype.eq_ignore_ascii_case(proto_or_substr)
                    || i.prototype.to_ascii_lowercase().contains(&needle)
            })
            .count()
    }

    pub fn quest_state(&self, quest_id: &str) -> Option<i32> {
        if let Some(&st) = self.quest_states.get(quest_id) {
            return Some(st);
        }
        for todos in self.quests_by_cat.values() {
            if let Some(q) = todos.iter().find(|q| q.id == quest_id) {
                return Some(if q.finished {
                    durango_wire::QUEST_STATE_FINISHED
                } else {
                    durango_wire::QUEST_STATE_WIP
                });
            }
        }
        None
    }

    pub fn memo_count(&self, memo_type: i32) -> usize {
        self.memos.get(&memo_type).map_or(0, |v| v.len())
    }
}

fn unix_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn parse_http_base(gateway_url: &str) -> Result<(String, String), BotError> {
    let stripped = gateway_url
        .trim()
        .trim_end_matches('/')
        .strip_prefix("http://")
        .unwrap_or_else(|| gateway_url.trim().trim_end_matches('/'));
    let host_port = match stripped.split_once('/') {
        Some((hp, _)) => hp.to_string(),
        None => stripped.to_string(),
    };
    if host_port.is_empty() {
        return Err(BotError::Http(format!("invalid gateway url: {gateway_url}")));
    }
    let connect_addr = if host_port.contains(':') {
        host_port.clone()
    } else {
        format!("{host_port}:80")
    };
    Ok((connect_addr, host_port))
}

async fn http_json(
    gateway_url: &str,
    method: &str,
    path: &str,
    bearer_token: Option<&str>,
    join_password: Option<&str>,
    json_body: Option<&Value>,
) -> Result<(u16, Value), BotError> {
    let (connect_addr, host_header) = parse_http_base(gateway_url)?;
    let mut stream = TcpStream::connect(&connect_addr).await?;
    let body_bytes = match json_body {
        Some(v) => serde_json::to_vec(v).map_err(|e| BotError::Http(e.to_string()))?,
        None => Vec::new(),
    };
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nConnection: close\r\n"
    );
    if let Some(tok) = bearer_token {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    if let Some(pw) = join_password {
        if !pw.is_empty() {
            req.push_str(&format!("x-durango-join-password: {pw}\r\n"));
        }
    }
    if json_body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await?;
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await?;
    }
    let mut raw = Vec::with_capacity(2048);
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
        .await
        .map_err(|_| BotError::Timeout("HTTP response"))??;

    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| BotError::Http("malformed HTTP response".into()))?;
    let head = String::from_utf8_lossy(&raw[..sep]);
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    let is_chunked = head.lines().any(|l| {
        let low = l.to_ascii_lowercase();
        low.contains("transfer-encoding:") && low.contains("chunked")
    });
    let body_slice = &raw[sep + 4..];
    let decoded = if is_chunked {
        let mut out = Vec::new();
        let mut cur = body_slice;
        while let Some(crlf) = cur.windows(2).position(|w| w == b"\r\n") {
            let sz_str = std::str::from_utf8(&cur[..crlf])
                .unwrap_or("0")
                .split(';')
                .next()
                .unwrap_or("0")
                .trim();
            let sz = usize::from_str_radix(sz_str, 16).unwrap_or(0);
            cur = &cur[crlf + 2..];
            if sz == 0 || cur.len() < sz {
                break;
            }
            out.extend_from_slice(&cur[..sz]);
            cur = cur.get(sz + 2..).unwrap_or(&[]);
        }
        out
    } else {
        body_slice.to_vec()
    };
    let val = serde_json::from_slice::<Value>(&decoded).unwrap_or(Value::Null);
    Ok((status, val))
}

/// Runs the authentic player onboarding HTTP flow from scratch:
/// `POST /accounts` -> `POST /sessions` -> `POST /players` (with gender/job/outfit/model_info) -> `GET /entry`.
pub async fn create_fresh_character(
    gateway_url: &str,
    cfg: &BotCharacterConfig,
) -> Result<BotSession, BotError> {
    let jp = cfg.join_password.as_deref();
    let (st_acc, acc_val) = http_json(
        gateway_url,
        "POST",
        "/accounts",
        None,
        jp,
        Some(&serde_json::json!({ "account_id": cfg.owner_secret })),
    )
    .await?;
    if st_acc != 200 {
        return Err(BotError::Http(format!("POST /accounts -> {st_acc} {acc_val}")));
    }
    let owner_key = acc_val["account_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let (st_sess, sess_val) = http_json(
        gateway_url,
        "POST",
        "/sessions",
        None,
        jp,
        Some(&serde_json::json!({ "account_id": cfg.owner_secret })),
    )
    .await?;
    if st_sess != 200 {
        return Err(BotError::Http(format!("POST /sessions -> {st_sess} {sess_val}")));
    }
    let session_token = sess_val["session_token"]
        .as_str()
        .ok_or_else(|| BotError::Http("missing session_token".into()))?
        .to_string();

    let (st_pl, pl_val) = http_json(
        gateway_url,
        "POST",
        "/players",
        Some(&session_token),
        jp,
        Some(&serde_json::json!({
            "name": cfg.display_name,
            "gender": cfg.gender,
            "job": cfg.job,
            "starter_outfit": cfg.starter_outfit,
            "model_info": cfg.model_info,
        })),
    )
    .await?;
    if st_pl != 200 {
        return Err(BotError::Http(format!("POST /players -> {st_pl} {pl_val}")));
    }
    let entity_id = pl_val["entity_id"]
        .as_str()
        .ok_or_else(|| BotError::Http("missing entity_id".into()))?
        .to_string();

    let (st_adm, _) = http_json(gateway_url, "GET", "/admission", Some(&session_token), jp, None).await?;
    if st_adm != 200 {
        return Err(BotError::Http(format!("GET /admission -> {st_adm}")));
    }
    let (st_ent, ent_val) = http_json(
        gateway_url,
        "GET",
        &format!("/entry?entity_id={entity_id}"),
        Some(&session_token),
        jp,
        None,
    )
    .await?;
    if st_ent != 200 {
        return Err(BotError::Http(format!("GET /entry -> {st_ent} {ent_val}")));
    }
    let tcp_addr = ent_val["frontend_addresses"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .ok_or_else(|| BotError::Http("missing frontend_addresses".into()))?
        .to_string();

    Ok(BotSession {
        owner_key,
        entity_id,
        session_token,
        tcp_addr,
    })
}

/// Resumes a previously created character using its persisted `owner_secret` + `entity_id`.
pub async fn resume_character(
    gateway_url: &str,
    owner_secret: &str,
    entity_id: &str,
    join_password: Option<&str>,
) -> Result<BotSession, BotError> {
    let (st_sess, sess_val) = http_json(
        gateway_url,
        "POST",
        "/sessions",
        None,
        join_password,
        Some(&serde_json::json!({ "account_id": owner_secret })),
    )
    .await?;
    if st_sess != 200 {
        return Err(BotError::Http(format!("POST /sessions -> {st_sess} {sess_val}")));
    }
    let session_token = sess_val["session_token"]
        .as_str()
        .ok_or_else(|| BotError::Http("missing session_token".into()))?
        .to_string();

    let (st_acc, acc_val) = http_json(
        gateway_url,
        "POST",
        "/accounts",
        None,
        join_password,
        Some(&serde_json::json!({ "account_id": owner_secret })),
    )
    .await?;
    if st_acc != 200 {
        return Err(BotError::Http(format!("POST /accounts -> {st_acc} {acc_val}")));
    }
    let owner_key = acc_val["account_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let (st_ent, ent_val) = http_json(
        gateway_url,
        "GET",
        &format!("/entry?entity_id={entity_id}"),
        Some(&session_token),
        join_password,
        None,
    )
    .await?;
    if st_ent != 200 {
        return Err(BotError::Http(format!("GET /entry -> {st_ent} {ent_val}")));
    }
    let tcp_addr = ent_val["frontend_addresses"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .ok_or_else(|| BotError::Http("missing frontend_addresses".into()))?
        .to_string();

    Ok(BotSession {
        owner_key,
        entity_id: entity_id.to_string(),
        session_token,
        tcp_addr,
    })
}

/// Async protocol client for headless E2E tests and autonomous bot actors.
pub struct BotClient {
    session: BotSession,
    stream: TcpStream,
    read_buf: Vec<u8>,
    next_seq: u32,
    pub world: BotWorldState,
}

impl BotClient {
    pub async fn connect_and_ready(session: &BotSession) -> Result<Self, BotError> {
        let stream = TcpStream::connect(&session.tcp_addr).await?;
        let mut client = Self {
            session: session.clone(),
            stream,
            read_buf: Vec::with_capacity(16 * 1024),
            next_seq: 1,
            world: BotWorldState {
                entity_id: session.entity_id.clone(),
                is_alive: true,
                ..Default::default()
            },
        };
        client.handshake_and_ready().await?;
        Ok(client)
    }

    async fn handshake_and_ready(&mut self) -> Result<(), BotError> {
        self.send_frame(TC_GET_CLOCK, &GetClock { time: unix_secs() }.pack()?)
            .await?;
        self.pump_until(Duration::from_secs(4), |_, frames| {
            frames
                .iter()
                .any(|f| f.header.type_code == TC_OK || f.header.type_code == durango_wire::TC_CLOCK)
        })
        .await?;

        let auth = Auth {
            entity_id: self.session.entity_id.clone(),
            session_token: self.session.session_token.clone(),
            client_version: "3.3.6".into(),
            device_model: "DurangoBot".into(),
        };
        self.send_frame(TC_AUTH, &auth.pack()?).await?;
        let mut got_welcome = false;
        self.pump_until(Duration::from_secs(5), |_, frames| {
            if frames.iter().any(|f| f.header.type_code == TC_WELCOME) {
                got_welcome = true;
            }
            got_welcome
        })
        .await?;

        self.send_frame(TC_READY, &pack_empty_struct()?).await?;
        self.pump_until(Duration::from_secs(6), |w, _| {
            w.players.contains_key(&w.entity_id) || (!w.name.is_empty() && w.pos_x != 0.0)
        })
        .await?;
        self.drain_for(Duration::from_millis(120)).await?;
        Ok(())
    }

    /// Re-establishes TCP session cleanly after receiving `TC_EMIGRATED`.
    pub async fn reconnect(&mut self) -> Result<(), BotError> {
        let _ = self.stream.shutdown().await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        self.stream = TcpStream::connect(&self.session.tcp_addr).await?;
        self.read_buf.clear();
        self.next_seq = 1;
        self.world.name.clear();
        self.world.pos_x = 0.0;
        self.world.pos_y = 0.0;
        self.world.players.clear();
        self.world.artifacts.clear();
        self.world.animals.clear();
        self.world.in_battle = false;
        self.world.battle_target_id = None;
        self.handshake_and_ready().await
    }

    async fn send_frame(&mut self, tc: u32, msgpack: &[u8]) -> Result<u32, BotError> {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        let bytes = encode_frame(unix_secs(), seq, 0, tc, msgpack)?;
        self.stream.write_all(&bytes).await?;
        Ok(seq)
    }

    pub async fn read_next_frame(&mut self, timeout: Duration) -> Result<Option<RawFrame>, BotError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some((frame, consumed)) = try_decode_frame(&self.read_buf)? {
                self.read_buf.drain(..consumed);
                self.apply_frame(&frame);
                return Ok(Some(frame));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let mut tmp = [0u8; 8192];
            let rem = deadline - now;
            match tokio::time::timeout(rem, self.stream.read(&mut tmp)).await {
                Ok(Ok(0)) => return Err(BotError::Protocol("TCP stream closed by server".into())),
                Ok(Ok(n)) => self.read_buf.extend_from_slice(&tmp[..n]),
                Ok(Err(e)) => return Err(BotError::Io(e)),
                Err(_) => return Ok(None),
            }
        }
    }

    pub async fn drain_for(&mut self, duration: Duration) -> Result<Vec<RawFrame>, BotError> {
        let mut out = Vec::new();
        let deadline = Instant::now() + duration;
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            match self.read_next_frame(rem.min(Duration::from_millis(35))).await? {
                Some(f) => out.push(f),
                None => {
                    if Instant::now() >= deadline {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    pub async fn pump_until<F>(
        &mut self,
        timeout: Duration,
        mut pred: F,
    ) -> Result<Vec<RawFrame>, BotError>
    where
        F: FnMut(&BotWorldState, &[RawFrame]) -> bool,
    {
        let mut seen = Vec::new();
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred(&self.world, &seen) {
                return Ok(seen);
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if let Some(f) = self.read_next_frame(rem.min(Duration::from_millis(120))).await? {
                seen.push(f);
                if pred(&self.world, &seen) {
                    return Ok(seen);
                }
            }
        }
        if pred(&self.world, &seen) {
            Ok(seen)
        } else {
            Err(BotError::Timeout("predicate condition"))
        }
    }

    fn apply_frame(&mut self, frame: &RawFrame) {
        let now = unix_secs();
        match frame.header.type_code {
            TC_WELCOME => {
                if let Ok(w) = durango_wire::Welcome::unpack(&frame.msgpack) {
                    self.world.region_id = w.region.id.clone();
                    self.world.terrain_id = w.region.terrain_id.clone();
                }
            }
            TC_REGION => {
                if let Ok(r) = RegionMsg::unpack(&frame.msgpack) {
                    self.world.region_id = r.id;
                    self.world.terrain_id = r.terrain_id;
                    self.world.players.clear();
                    self.world.artifacts.clear();
                    self.world.animals.clear();
                    self.world.in_battle = false;
                    self.world.battle_target_id = None;
                }
            }
            TC_STATISTICS => {
                if let Ok(st) = StatisticsMsg::unpack(&frame.msgpack) {
                    self.world.level = st.level;
                    self.world.exp = st.exp;
                }
            }
            TC_EXP_GAINED => {
                if let Ok(eg) = ExpGainedMsg::unpack(&frame.msgpack) {
                    if eg.entity_id == self.world.entity_id {
                        self.world.exp += eg.exp + eg.bonus_exp;
                    }
                }
            }
            TC_SURVIVAL => {
                if let Ok(sv) = SurvivalMsg::unpack(&frame.msgpack) {
                    if sv.entity_id == self.world.entity_id {
                        self.world.life = sv.life.eval(now);
                        self.world.max_life = sv.life.max.max(100.0);
                        self.world.is_alive = self.world.life > 0.0;
                        if let Some(g) = sv.gauges.get("stamina") {
                            self.world.stamina = g.eval(now);
                        }
                        if let Some(g) = sv.gauges.get("energy") {
                            self.world.energy = g.eval(now);
                        }
                        if let Some(g) = sv.gauges.get("fatigue") {
                            self.world.fatigue = g.eval(now);
                        }
                    }
                }
            }
            TC_WALLET_UPDATED => {
                if let Ok(w) = WalletUpdatedMsg::unpack(&frame.msgpack) {
                    if w.entity_id == self.world.entity_id {
                        self.world.t_stone = w.t_stone;
                    }
                }
            }
            TC_PIONEER_GRADE_INFO => {
                if let Ok(p) = PioneerGradeInfoMsg::unpack(&frame.msgpack) {
                    if p.entity_id == self.world.entity_id {
                        self.world.pioneer_grade = p.grade;
                        self.world.pioneer_points = p.point;
                    }
                }
            }
            TC_INVENTORY => {
                if let Ok(inv) = InventoryMsg::unpack(&frame.msgpack) {
                    if inv.entity_id == self.world.entity_id {
                        self.world.inventory = inv.items;
                        self.world.t_stone = inv.t_stone;
                    }
                }
            }
            TC_INVENTORY_UPDATED => {
                if let Ok(upd) = InventoryUpdatedMsg::unpack(&frame.msgpack) {
                    if upd.entity_id == self.world.entity_id {
                        if !upd.removed_item_ids.is_empty() {
                            self.world
                                .inventory
                                .retain(|i| !upd.removed_item_ids.contains(&i.id));
                        }
                        for ni in upd.items {
                            if let Some(slot) = self.world.inventory.iter_mut().find(|x| x.id == ni.id) {
                                *slot = ni;
                            } else {
                                self.world.inventory.push(ni);
                            }
                        }
                    }
                }
            }
            TC_EQUIPMENTS => {
                if let Ok(eq) = EquipmentsMsg::unpack(&frame.msgpack) {
                    self.world.equipments = eq.slots;
                }
            }
            TC_APPEAR_PLAYER => {
                if let Ok(ap) = AppearPlayerMsg::unpack(&frame.msgpack) {
                    if ap.entity_id == self.world.entity_id {
                        self.world.name = ap.name.clone();
                        self.world.level = ap.level;
                        self.world.pos_x = ap.pos_x;
                        self.world.pos_y = ap.pos_y;
                        self.world.riding_balloon =
                            ap.appearance.boarding_on == durango_wire::BOARDING_ON_AIR_BALLOON;
                    }
                    self.world.players.insert(ap.entity_id.clone(), ap);
                }
            }
            TC_APPEAR_ARTIFACT => {
                if let Ok(aa) = AppearArtifactMsg::unpack(&frame.msgpack) {
                    self.world.artifacts.insert(aa.entity_id.clone(), aa);
                }
            }
            TC_APPEAR_ANIMAL => {
                if let Ok(ani) = AppearAnimalMsg::unpack(&frame.msgpack) {
                    self.world.animals.insert(ani.entity_id.clone(), ani);
                }
            }
            TC_DISAPPEAR_ENTITY => {
                if let Ok(d) = DisappearEntity::unpack(&frame.msgpack) {
                    self.world.players.remove(&d.entity_id);
                    self.world.artifacts.remove(&d.entity_id);
                    self.world.animals.remove(&d.entity_id);
                }
            }
            TC_MOVE => {
                if let Ok(m) = MoveMsg::unpack(&frame.msgpack) {
                    if let Some(last) = m.movements.last().and_then(|mv| mv.path.last()) {
                        if let Some(p) = self.world.players.get_mut(&m.entity_id) {
                            p.pos_x = last.x;
                            p.pos_y = last.y;
                        }
                        if let Some(a) = self.world.animals.get_mut(&m.entity_id) {
                            a.pos_x = last.x;
                            a.pos_y = last.y;
                        }
                    }
                }
            }
            TC_TELEPORTED => {
                if let Ok(tp) = TeleportedMsg::unpack(&frame.msgpack) {
                    self.world.pos_x = f32::from(tp.tile_x) * 200.0;
                    self.world.pos_y = f32::from(tp.tile_y) * 200.0;
                    if !self.world.expecting_teleport {
                        self.world.move_reject_count += 1;
                    }
                    self.world.expecting_teleport = false;
                }
            }
            TC_TOUCHED => {
                if let Ok(t) = TouchedMsg::unpack(&frame.msgpack) {
                    self.world.last_touched = Some(t);
                }
            }
            TC_DAMAGED => {
                if let Ok(d) = DamagedMsg::unpack(&frame.msgpack) {
                    if let Some(a) = self.world.animals.get_mut(&d.victim_id) {
                        a.hp = (a.hp - d.damage.value as f32).max(0.0);
                        if a.hp <= 0.0 {
                            a.is_alive = false;
                        }
                    }
                }
            }
            TC_ENTITY_DIED => {
                if let Ok(s) = SingleStringMsg::unpack(&frame.msgpack) {
                    if s.value == self.world.entity_id {
                        self.world.is_alive = false;
                        self.world.life = 0.0;
                        self.world.in_battle = false;
                        self.world.battle_target_id = None;
                    } else if let Some(a) = self.world.animals.get_mut(&s.value) {
                        a.is_alive = false;
                        a.hp = 0.0;
                    }
                }
            }
            TC_ENTITY_REVIVED => {
                if let Ok(er) = EntityRevivedMsg::unpack(&frame.msgpack) {
                    if er.entity_id == self.world.entity_id {
                        self.world.is_alive = true;
                        self.world.life = self.world.max_life.max(100.0);
                    } else if let Some(a) = self.world.animals.get_mut(&er.entity_id) {
                        a.is_alive = true;
                        a.hp = a.max_hp;
                    }
                }
            }
            TC_REVIVED => {
                self.world.is_alive = true;
                self.world.life = self.world.max_life.max(100.0);
            }
            TC_BATTLE_BEGUN => {
                if let Ok(b) = BattleBegunMsg::unpack(&frame.msgpack) {
                    if b.entity_id == self.world.entity_id {
                        self.world.in_battle = true;
                        self.world.battle_target_id = Some(b.enemy_id);
                    }
                }
            }
            TC_BATTLE_ENDED => {
                self.world.in_battle = false;
                self.world.battle_target_id = None;
            }
            TC_QUEST_CATEGORIES => {
                if let Ok(qc) = QuestCategoriesMsg::unpack(&frame.msgpack) {
                    self.world.quest_categories = Some(qc);
                }
            }
            TC_QUESTS => {
                if let Ok(qs) = QuestsMsg::unpack(&frame.msgpack) {
                    for q in &qs.todos {
                        let st = if q.finished {
                            durango_wire::QUEST_STATE_FINISHED
                        } else {
                            durango_wire::QUEST_STATE_WIP
                        };
                        self.world.quest_states.insert(q.id.clone(), st);
                    }
                    self.world.quests_by_cat.insert(qs.category, qs.todos);
                }
            }
            TC_QUEST_STATE => {
                if let Ok(st) = QuestStateMsg::unpack(&frame.msgpack) {
                    self.world.quest_states.extend(st.states);
                }
            }
            TC_QUEST_STARTED => {
                if let Ok(qs) = QuestStartedMsg::unpack(&frame.msgpack) {
                    let entry = self.world.quests_by_cat.entry(qs.category).or_default();
                    for q in qs.quests {
                        let st = if q.finished {
                            durango_wire::QUEST_STATE_FINISHED
                        } else {
                            durango_wire::QUEST_STATE_WIP
                        };
                        self.world.quest_states.insert(q.id.clone(), st);
                        if let Some(ex) = entry.iter_mut().find(|x| x.id == q.id) {
                            *ex = q;
                        } else {
                            entry.push(q);
                        }
                    }
                }
            }
            TC_NOTIFY_QUEST_PROCEED => {
                if let Ok(np) = NotifyQuestProceedMsg::unpack(&frame.msgpack) {
                    let new_state = if np.finished {
                        durango_wire::QUEST_STATE_FINISHED
                    } else {
                        durango_wire::QUEST_STATE_WIP
                    };
                    self.world.quest_states.insert(np.quest_id.clone(), new_state);
                    for todos in self.world.quests_by_cat.values_mut() {
                        if let Some(q) = todos.iter_mut().find(|x| x.id == np.quest_id) {
                            q.progress = np.progress;
                            q.finished = np.finished;
                        }
                    }
                }
            }
            TC_QUEST_REWARD_RESULTS => {
                if let Ok(qr) = QuestRewardResultsMsg::unpack(&frame.msgpack) {
                    self.world.quest_rewards_claimed.push(qr);
                }
            }
            TC_FACTIONS => {
                if let Ok(fs) = FactionsMsg::unpack(&frame.msgpack) {
                    self.world.factions = Some(fs);
                }
            }
            TC_MISSION_INFOS => {
                if let Ok(mi) = MissionInfosMsg::unpack(&frame.msgpack) {
                    self.world.missions = mi.missions;
                }
            }
            TC_ADVISOR_TARGETS => {
                if let Ok(adv) = AdvisorTargetsMsg::unpack(&frame.msgpack) {
                    self.world.advisors = Some(adv);
                }
            }
            TC_MEMOS => {
                if let Ok(ms) = MemosMsg::unpack(&frame.msgpack) {
                    self.world.memos = ms.collected_memos;
                }
            }
            TC_MEMO_COLLECTED => {
                if let Ok(mc) = MemoCollectedMsg::unpack(&frame.msgpack) {
                    let list = self.world.memos.entry(mc.memo_type).or_default();
                    if let Ok(num) = u16::try_from(mc.number) {
                        if !list.contains(&num) {
                            list.push(num);
                        }
                    }
                }
            }
            TC_ROUTES_OF_ARCHIPELAGO => {
                if let Ok(r) = RoutesOfArchipelagoMsg::unpack(&frame.msgpack) {
                    self.world.archipelago_routes = r.archipelago_routes;
                }
            }
            TC_ARCHIPELAGO => {
                if let Ok(a) = ArchipelagoMsg::unpack(&frame.msgpack) {
                    self.world.current_archipelago = Some(a);
                }
            }
            TC_ABORT => {
                if let Ok(a) = durango_wire::AbortMsg::unpack(&frame.msgpack) {
                    self.world.abort_messages.push(a.text);
                }
            }
            _ => {}
        }
    }

    pub async fn keepalive(&mut self) -> Result<(), BotError> {
        self.send_frame(TC_KEEPALIVE, &pack_empty_struct()?).await?;
        self.drain_for(Duration::from_millis(50)).await?;
        Ok(())
    }

    pub async fn unmount_balloon(&mut self) -> Result<(), BotError> {
        let on_balloon = self.world.riding_balloon
            || self
                .world
                .players
                .get(&self.world.entity_id)
                .is_some_and(|p| p.appearance.boarding_on == durango_wire::BOARDING_ON_AIR_BALLOON);
        if !on_balloon {
            return Ok(());
        }
        self.send_frame(
            TC_UNMOUNT_AIR_BALLOON,
            &MountAirBalloonMsg { with_voucher: None }.pack()?,
        )
        .await?;
        self.drain_for(Duration::from_millis(250)).await?;
        self.world.riding_balloon = false;
        if let Some(me) = self.world.players.get_mut(&self.world.entity_id) {
            me.appearance.boarding_on = durango_wire::BOARDING_ON_NONE;
        }
        Ok(())
    }

    /// Walks along a smooth terrain-aware path to `goal_world`, pacing steps deterministically
    /// so server speed verification (`accept_move`) never rejects any step.
    pub async fn walk_to(
        &mut self,
        grid: &dyn WalkableGrid,
        goal_world: (f32, f32),
        seed: u64,
        pace_multiplier: f32,
    ) -> Result<(), BotError> {
        let start = (self.world.pos_x, self.world.pos_y);
        let wps = plan_human_waypoints(grid, start, goal_world, self.world.stamina, seed);
        if wps.is_empty() {
            return Ok(());
        }
        let armed = self.world.equipments.contains_key("main")
            || self.world.equipments.contains_key("both")
            || self.world.equipments.contains_key("weapon");
        let run_motion = if armed { "Onehand_Run" } else { "Barehand_Run" };
        let walk_motion = if armed { "Onehand_Walk" } else { "Barehand_Walk" };
        let stand_motion = if armed { "Onehand_Stand" } else { "Barehand_Stand" };
        let sprinting = wps.first().is_some_and(|w| w.sprint);
        if sprinting {
            let _ = self.send_frame(TC_RUN_UP, &RunUpMsg { kind: 0, on: 1 }.pack()?).await;
        }
        for wp in wps {
            let step_dist = (wp.x - self.world.pos_x).hypot(wp.y - self.world.pos_y);
            let yaw = (wp.y - self.world.pos_y).atan2(wp.x - self.world.pos_x);
            let now = unix_secs();
            let mv = MoveMsg {
                entity_id: self.world.entity_id.clone(),
                movements: vec![Movement {
                    motion_name: if wp.sprint { run_motion.into() } else { walk_motion.into() },
                    motion_option: 1,
                    playback_rate: 1.0,
                    rot_speed: 6.0,
                    path: vec![Location {
                        x: wp.x,
                        y: wp.y,
                        yaw,
                        time: now,
                        floor: 0,
                        height: 0.0,
                    }],
                }],
            };
            self.send_frame(TC_MOVE, &mv.pack()?).await?;
            self.world.pos_x = wp.x;
            self.world.pos_y = wp.y;
            self.world.is_resting = false;
            // Respect server accept_move speed cap (1800 u/s) even at fast pace_multiplier
            let min_secs_for_speed = step_dist / 1100.0;
            let wait_secs = (wp.dt_secs * pace_multiplier).max(min_secs_for_speed);
            let wait_ms = (wait_secs * 1000.0).ceil().clamp(20.0, 2500.0) as u64;
            self.drain_for(Duration::from_millis(wait_ms)).await?;
        }
        if sprinting {
            let _ = self
                .send_frame(
                    TC_RUN_DOWN,
                    &RunDownMsg {
                        kind: 0,
                        json: String::new(),
                    }
                    .pack()?,
                )
                .await;
        }
        let stand_mv = MoveMsg {
            entity_id: self.world.entity_id.clone(),
            movements: vec![Movement {
                motion_name: stand_motion.into(),
                motion_option: 1,
                playback_rate: 1.0,
                rot_speed: 0.0,
                path: vec![Location {
                    x: self.world.pos_x,
                    y: self.world.pos_y,
                    yaw: 0.0,
                    time: unix_secs(),
                    floor: 0,
                    height: 0.0,
                }],
            }],
        };
        let _ = self.send_frame(TC_MOVE, &stand_mv.pack()?).await;
        Ok(())
    }

    pub async fn revive_nearby(&mut self) -> Result<(), BotError> {
        self.send_frame(TC_REVIVE, &ReviveMsg { warphole_tile: None }.pack()?)
            .await?;
        let mut rejected_already_alive = false;
        let _ = self
            .pump_until(Duration::from_secs(3), |w, frames| {
                if frames.iter().any(|f| f.header.type_code == TC_ABORT) {
                    rejected_already_alive = true;
                }
                w.is_alive
                    || rejected_already_alive
                    || frames.iter().any(|f| f.header.type_code == TC_REVIVED)
            })
            .await;
        if rejected_already_alive {
            self.world.is_alive = true;
        }
        Ok(())
    }

    pub async fn touch_tile(
        &mut self,
        tile_x: u16,
        tile_y: u16,
        entity_type: u16,
    ) -> Result<TouchedMsg, BotError> {
        let seq = self
            .send_frame(
                TC_TOUCH,
                &TouchMsg {
                    entity_id: String::new(),
                    tile_x,
                    tile_y,
                    entity_type,
                }
                .pack()?,
            )
            .await?;
        let frames = self
            .pump_until(Duration::from_secs(4), |_, fs| {
                fs.iter()
                    .any(|f| f.header.type_code == TC_TOUCHED && f.header.reply_of == seq)
            })
            .await?;
        for f in frames {
            if f.header.type_code == TC_TOUCHED && f.header.reply_of == seq {
                return Ok(TouchedMsg::unpack(&f.msgpack)?);
            }
        }
        Err(BotError::Timeout("TC_TOUCHED"))
    }

    pub async fn touch_entity(&mut self, entity_id: &str, tile_x: u16, tile_y: u16) -> Result<TouchedMsg, BotError> {
        let seq = self
            .send_frame(
                TC_TOUCH,
                &TouchMsg {
                    entity_id: entity_id.to_string(),
                    tile_x,
                    tile_y,
                    entity_type: 0,
                }
                .pack()?,
            )
            .await?;
        let frames = self
            .pump_until(Duration::from_secs(4), |_, fs| {
                fs.iter()
                    .any(|f| f.header.type_code == TC_TOUCHED && f.header.reply_of == seq)
            })
            .await?;
        for f in frames {
            if f.header.type_code == TC_TOUCHED && f.header.reply_of == seq {
                return Ok(TouchedMsg::unpack(&f.msgpack)?);
            }
        }
        Err(BotError::Timeout("TC_TOUCHED"))
    }

    pub async fn collect(
        &mut self,
        entity_id: &str,
        tile_x: u16,
        tile_y: u16,
        generator_id: &str,
        level: i32,
        tool_item_id: &str,
    ) -> Result<bool, BotError> {
        let before_aborts = self.world.abort_messages.len();
        self.send_frame(
            TC_COLLECT,
            &CollectMsg {
                entity_id: entity_id.to_string(),
                tile_x,
                tile_y,
                generator_id: generator_id.to_string(),
                level,
                tool_item_id: tool_item_id.to_string(),
            }
            .pack()?,
        )
        .await?;
        let frames = self
            .pump_until(Duration::from_secs(10), |w, fs| {
                (fs.iter().any(|f| f.header.type_code == TC_COLLECTED)
                    && fs.iter().any(|f| f.header.type_code == TC_EXP_GAINED))
                    || w.abort_messages.len() > before_aborts
            })
            .await?;
        let ok = frames.iter().any(|f| f.header.type_code == TC_COLLECTED);
        if ok {
            let _ = self.drain_for(Duration::from_millis(35)).await;
        }
        Ok(ok)
    }

    pub async fn craft(
        &mut self,
        recipe_id: &str,
        materials: BTreeMap<String, Vec<String>>,
        tool_item_id: Option<String>,
    ) -> Result<bool, BotError> {
        let before_aborts = self.world.abort_messages.len();
        self.send_frame(
            TC_CRAFT,
            &CraftMsg {
                recipe_id: recipe_id.to_string(),
                materials,
                tool_item_id,
                reform_slot_index: None,
            }
            .pack()?,
        )
        .await?;
        let frames = self
            .pump_until(Duration::from_secs(6), |w, fs| {
                fs.iter().any(|f| f.header.type_code == TC_CRAFTED || f.header.type_code == TC_OK)
                    || w.abort_messages.len() > before_aborts
            })
            .await?;
        Ok(frames.iter().any(|f| f.header.type_code == TC_CRAFTED))
    }

    pub async fn occupy_build_complete(
        &mut self,
        blueprint_id: &str,
        tile_x: u16,
        tile_y: u16,
        size_x: u16,
        size_y: u16,
        tool_item_id: &str,
    ) -> Result<String, BotError> {
        self.send_frame(
            TC_OCCUPY_ARTIFACT_SITE,
            &OccupyArtifactSiteMsg {
                blueprint_id: Some(blueprint_id.to_string()),
                item_id: None,
                tile_x,
                tile_y,
                floor: Some(0),
                size_x,
                size_y,
                stories: None,
                rotation: 0,
                modular_entity_id: String::new(),
            }
            .pack()?,
        )
        .await?;
        let frames = self
            .pump_until(Duration::from_secs(5), |_, fs| {
                fs.iter().any(|f| f.header.type_code == TC_APPEAR_ARTIFACT)
            })
            .await?;
        let art_id = frames
            .iter()
            .filter_map(|f| {
                if f.header.type_code == TC_APPEAR_ARTIFACT {
                    AppearArtifactMsg::unpack(&f.msgpack).ok().map(|a| a.entity_id)
                } else {
                    None
                }
            })
            .next_back()
            .ok_or(BotError::Timeout("TC_APPEAR_ARTIFACT"))?;

        self.send_frame(
            TC_BUILD_ARTIFACT,
            &BuildArtifactMsg {
                entity_id: art_id.clone(),
                tile_x,
                tile_y,
                tool_item_id: tool_item_id.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.pump_until(Duration::from_secs(6), |w, fs| {
            fs.iter().any(|f| f.header.type_code == durango_wire::TC_ARTIFACT_BUILT)
                || w.artifacts.get(&art_id).is_some_and(|a| a.building_state >= durango_wire::BUILDING_STATE_BUILT)
        })
        .await?;

        self.send_frame(
            TC_COMPLETE_ARTIFACT,
            &CompleteArtifactMsg {
                entity_id: art_id.clone(),
                tile_x,
                tile_y,
            }
            .pack()?,
        )
        .await?;
        self.pump_until(Duration::from_secs(4), |w, fs| {
            fs.iter().any(|f| f.header.type_code == durango_wire::TC_ARTIFACT_COMPLETED)
                || w.artifacts.get(&art_id).is_some_and(|a| a.building_state >= durango_wire::BUILDING_STATE_COMPLETED)
        })
        .await?;
        Ok(art_id)
    }

    pub async fn declare_estate(&mut self, cell_x: u8, cell_y: u8) -> Result<(), BotError> {
        self.send_frame(
            TC_DECLARE_ESTATE,
            &DeclareEstateMsg {
                owner_type: durango_wire::OWNER_TYPE_PLAYER,
                cell_x,
                cell_y,
            }
            .pack()?,
        )
        .await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == durango_wire::TC_ESTATE_LICENSE || f.header.type_code == durango_wire::TC_ESTATE_LICENSES)
        })
        .await?;
        Ok(())
    }

    pub async fn set_as_home(&mut self, artifact_id: &str, tile_x: u16, tile_y: u16) -> Result<(), BotError> {
        let seq = self
            .send_frame(
                TC_SET_AS_HOME,
                &durango_wire::EntityTileMsg {
                    entity_id: artifact_id.to_string(),
                    tile_x,
                    tile_y,
                }
                .pack()?,
            )
            .await?;
        self.pump_until(Duration::from_secs(3), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_OK && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn rest_on(&mut self, artifact_id: &str, tile_x: u16, tile_y: u16) -> Result<(), BotError> {
        let seq = self
            .send_frame(
                TC_REST_ON,
                &RestOnMsg {
                    entity_id: artifact_id.to_string(),
                    tile_x,
                    tile_y,
                }
                .pack()?,
            )
            .await?;
        self.pump_until(Duration::from_secs(3), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_SURVIVAL || (f.header.type_code == TC_OK && f.header.reply_of == seq))
        })
        .await?;
        self.world.is_resting = true;
        Ok(())
    }

    pub async fn cancel_action(&mut self) -> Result<(), BotError> {
        self.send_frame(TC_CANCEL, &pack_empty_struct()?).await?;
        self.world.is_resting = false;
        self.drain_for(Duration::from_millis(100)).await?;
        Ok(())
    }

    pub async fn cancel_crafting(&mut self, crafting_id: &str, tx: u16, ty: u16) -> Result<(), BotError> {
        self.send_frame(
            TC_CANCEL_CRAFTING,
            &CancelCraftingMsg {
                entity_id: self.world.entity_id.clone(),
                tile_x: tx,
                tile_y: ty,
                crafting_id: crafting_id.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.drain_for(Duration::from_millis(100)).await?;
        Ok(())
    }

    pub async fn equip_item(&mut self, slot_name: &str, slot_type: i32, item_id: &str) -> Result<(), BotError> {
        self.send_frame(
            TC_EQUIP,
            &EquipMsg {
                slot_name: slot_name.to_string(),
                slot_type,
                item_id: item_id.to_string(),
                action: "equip".into(),
            }
            .pack()?,
        )
        .await?;
        self.pump_until(Duration::from_secs(3), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_EQUIPMENTS)
        })
        .await?;
        Ok(())
    }

    pub async fn use_item(&mut self, item_id: &str) -> Result<(), BotError> {
        let seq = self
            .send_frame(
                TC_USE_ITEM,
                &UseItemMsg {
                    item_id: item_id.to_string(),
                    accept: true,
                }
                .pack()?,
            )
            .await?;
        self.pump_until(Duration::from_secs(3), |_, fs| {
            fs.iter()
                .any(|f| (f.header.type_code == TC_OK && f.header.reply_of == seq) || f.header.type_code == TC_SURVIVAL)
        })
        .await?;
        Ok(())
    }

    pub async fn dump_items(&mut self, item_ids: Vec<String>) -> Result<(), BotError> {
        if item_ids.is_empty() {
            return Ok(());
        }
        self.send_frame(TC_DUMP_ITEMS, &DumpItemsMsg { item_ids }.pack()?)
            .await?;
        self.drain_for(Duration::from_millis(60)).await?;
        Ok(())
    }

    pub async fn hunt_animal(
        &mut self,
        grid: &dyn WalkableGrid,
        animal_id: &str,
        seed: u64,
    ) -> Result<bool, BotError> {
        let Some(ani) = self.world.animals.get(animal_id).cloned() else {
            return Ok(false);
        };
        if !ani.is_alive {
            return Ok(true);
        }
        if (ani.pos_x - self.world.pos_x).hypot(ani.pos_y - self.world.pos_y) > 360.0 {
            self.walk_to(grid, (ani.pos_x, ani.pos_y), seed, 0.25).await?;
        }
        let tile = Some(world_to_tile(grid, ani.pos_x, ani.pos_y));
        self.send_frame(
            TC_SELECT_BATTLE_TARGET,
            &SelectBattleTargetMsg {
                entity_id: animal_id.to_string(),
                tile,
            }
            .pack()?,
        )
        .await?;
        self.send_frame(
            TC_ENTER_BATTLE,
            &durango_wire::EnterBattleMsg {
                entity_id: animal_id.to_string(),
                tile,
            }
            .pack()?,
        )
        .await?;
        self.drain_for(Duration::from_millis(80)).await?;

        for round in 0..24 {
            if !self.world.is_alive || self.world.life < 35.0 {
                break;
            }
            let still_alive = self
                .world
                .animals
                .get(animal_id)
                .is_some_and(|a| a.is_alive);
            if !still_alive {
                break;
            }
            if self.world.stamina < 15.0 {
                self.drain_for(Duration::from_millis(450)).await?;
            }
            let cur_pos = self
                .world
                .animals
                .get(animal_id)
                .map(|a| (a.pos_x, a.pos_y))
                .unwrap_or((ani.pos_x, ani.pos_y));
            if (cur_pos.0 - self.world.pos_x).hypot(cur_pos.1 - self.world.pos_y) > 420.0 {
                let _ = self.walk_to(grid, cur_pos, seed + round as u64, 0.2).await;
            }
            let armed = self.world.equipments.contains_key("main")
                || self.world.equipments.contains_key("both")
                || self.world.equipments.contains_key("weapon");
            let act_id = match (armed, round % 3) {
                (true, 0) => "onehand_smash",
                (true, 1) => "onehand_default_a",
                (true, _) => "onehand_default_b",
                (false, 0) => "barehand_smash",
                (false, 1) => "barehand_default_a",
                (false, _) => "barehand_default_b",
            };
            self.send_frame(
                TC_USE_BATTLE_ACTION,
                &UseBattleActionMsg {
                    action_id: act_id.into(),
                    start_at: unix_secs(),
                    target_entity_id: Some(animal_id.to_string()),
                    target_tile: Some(world_to_tile(grid, cur_pos.0, cur_pos.1)),
                    move_cancel_mode: None,
                }
                .pack()?,
            )
            .await?;
            let _ = self
                .pump_until(Duration::from_millis(780), |w, _| {
                    !w.animals.get(animal_id).is_some_and(|a| a.is_alive)
                })
                .await;
            if !self
                .world
                .animals
                .get(animal_id)
                .is_some_and(|a| a.is_alive)
            {
                break;
            }
            // Wait remaining cooltime before next battle action (~780ms window)
            self.drain_for(Duration::from_millis(780)).await?;
        }
        let _ = self.send_frame(TC_EXIT_BATTLE, &pack_empty_struct()?).await;
        self.drain_for(Duration::from_millis(80)).await?;
        Ok(!self
            .world
            .animals
            .get(animal_id)
            .is_some_and(|a| a.is_alive))
    }

    pub async fn discover_animal(&mut self, animal_id: &str) -> Result<(), BotError> {
        let seq = self
            .send_frame(
                TC_DISCOVER_ANIMAL,
                &SingleStringMsg {
                    value: animal_id.to_string(),
                }
                .pack()?,
            )
            .await?;
        self.pump_until(Duration::from_secs(3), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_OK && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn explore_poi(&mut self, poi: &PointOfInterestMsg) -> Result<(), BotError> {
        self.send_frame(TC_EXPLORE_POI, &poi.pack()?).await?;
        self.drain_for(Duration::from_millis(120)).await?;
        Ok(())
    }

    async fn finish_travel_or_teleport(
        &mut self,
        region_hint: Option<&str>,
        before_aborts: usize,
    ) -> Result<(), BotError> {
        let frames = self
            .pump_until(Duration::from_secs(6), |w, fs| {
                w.abort_messages.len() > before_aborts
                    || fs.iter().any(|f| {
                        f.header.type_code == TC_EMIGRATED
                            || f.header.type_code == TC_TELEPORTED
                            || f.header.type_code == TC_REGION
                    })
                    || region_hint.is_some_and(|r| {
                        w.region_id == r
                            && fs.iter().any(|f| f.header.type_code == TC_APPEAR_PLAYER)
                    })
            })
            .await?;
        self.world.expecting_teleport = false;
        if self.world.abort_messages.len() > before_aborts {
            let msg = self
                .world
                .abort_messages
                .last()
                .cloned()
                .unwrap_or_else(|| "travel aborted by server".into());
            return Err(BotError::Protocol(msg));
        }
        if frames.iter().any(|f| f.header.type_code == TC_EMIGRATED) {
            self.reconnect().await?;
        } else {
            self.drain_for(Duration::from_millis(120)).await?;
        }
        Ok(())
    }

    pub async fn travel_to_stable_region(&mut self, region_id: &str) -> Result<(), BotError> {
        let before_aborts = self.world.abort_messages.len();
        self.world.expecting_teleport = true;
        self.send_frame(
            TC_TRAVEL_TO_STABLE_REGION,
            &TravelToStableRegionMsg {
                region_id: region_id.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.finish_travel_or_teleport(Some(region_id), before_aborts)
            .await
    }

    pub async fn travel_by_archipelago(
        &mut self,
        arch_or_region: &str,
        dock_entity_id: &str,
        dock_tile: (u16, u16),
    ) -> Result<(), BotError> {
        let level = if arch_or_region.contains("60") {
            60
        } else if arch_or_region.contains("55") {
            55
        } else if arch_or_region.contains("50") {
            50
        } else if arch_or_region.contains("40") {
            40
        } else if arch_or_region.contains("30") {
            30
        } else if arch_or_region.contains("20") {
            20
        } else if arch_or_region.contains("18") || arch_or_region.contains("ch1") {
            18
        } else {
            15
        };
        let _ = self
            .send_frame(
                TC_RECOMMEND_ARCHIPELAGO,
                &RecommendArchipelagoMsg {
                    level,
                    biome: 0,
                    unstable_factor: 1,
                }
                .pack()?,
            )
            .await;
        self.drain_for(Duration::from_millis(80)).await?;

        let before_aborts = self.world.abort_messages.len();
        self.world.expecting_teleport = true;
        self.send_frame(
            TC_TRAVEL_BY_REGION_IN_ARCHIPELAGO,
            &TravelByRegionInArchipelagoMsg {
                entity_id: dock_entity_id.to_string(),
                tile_x: dock_tile.0,
                tile_y: dock_tile.1,
                region_id: arch_or_region.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.finish_travel_or_teleport(Some(arch_or_region), before_aborts)
            .await
    }

    pub async fn travel_by_region(
        &mut self,
        region_id: &str,
        port_id: &str,
        tile: (u16, u16),
    ) -> Result<(), BotError> {
        let before_aborts = self.world.abort_messages.len();
        self.world.expecting_teleport = true;
        self.send_frame(
            TC_TRAVEL_BY_REGION,
            &TravelByRegionMsg {
                entity_id: port_id.to_string(),
                tile_x: tile.0,
                tile_y: tile.1,
                region_id: region_id.to_string(),
                partier_id: None,
            }
            .pack()?,
        )
        .await?;
        self.finish_travel_or_teleport(Some(region_id), before_aborts)
            .await
    }

    pub async fn return_to_home(&mut self) -> Result<(), BotError> {
        let before_aborts = self.world.abort_messages.len();
        self.world.expecting_teleport = true;
        self.send_frame(TC_RETURN_TO_HOME, &pack_empty_struct()?).await?;
        self.finish_travel_or_teleport(None, before_aborts).await
    }

    pub async fn return_to_estate(&mut self) -> Result<(), BotError> {
        let before_aborts = self.world.abort_messages.len();
        self.world.expecting_teleport = true;
        self.send_frame(
            TC_RETURN_TO_ESTATE,
            &ReturnToEstateMsg {
                owner_type: durango_wire::OWNER_TYPE_PLAYER,
            }
            .pack()?,
        )
        .await?;
        self.finish_travel_or_teleport(None, before_aborts).await
    }

    pub async fn get_route_of_archipelago(&mut self) -> Result<Vec<ArchipelagoRouteMsg>, BotError> {
        let seq = self.send_frame(TC_GET_ROUTE_OF_ARCHIPELAGO, &pack_empty_struct()?).await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_ROUTES_OF_ARCHIPELAGO && f.header.reply_of == seq)
        })
        .await?;
        Ok(self.world.archipelago_routes.clone())
    }

    pub async fn get_archipelago(&mut self, arch_id: &str) -> Result<Option<ArchipelagoMsg>, BotError> {
        self.send_frame(
            TC_GET_ARCHIPELAGO,
            &SingleStringMsg {
                value: arch_id.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_ARCHIPELAGO)
        })
        .await?;
        Ok(self.world.current_archipelago.clone())
    }

    pub async fn refresh_quest_categories(&mut self) -> Result<(), BotError> {
        let seq = self.send_frame(TC_GET_QUEST_CATEGORIES, &pack_empty_struct()?).await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_QUEST_CATEGORIES && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn refresh_quests(&mut self, category: &str) -> Result<(), BotError> {
        let seq = self
            .send_frame(
                TC_GET_QUESTS,
                &GetQuestsMsg {
                    category: category.to_string(),
                }
                .pack()?,
            )
            .await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_QUESTS && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn refresh_quest_states(&mut self, quest_ids: Vec<String>) -> Result<BTreeMap<String, i32>, BotError> {
        let seq = self
            .send_frame(TC_GET_QUEST_STATE, &GetQuestStateMsg { quest_ids }.pack()?)
            .await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_QUEST_STATE && f.header.reply_of == seq)
        })
        .await?;
        Ok(self.world.quest_states.clone())
    }

    pub async fn claim_quest_reward(&mut self, quest_id: &str) -> Result<(), BotError> {
        let seq = self
            .send_frame(
                TC_REQUEST_QUEST_REWARD,
                &RequestQuestRewardMsg {
                    quest_id: quest_id.to_string(),
                }
                .pack()?,
            )
            .await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_QUEST_REWARD_RESULTS && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn send_custom_quest_event(&mut self, keyword: &str) -> Result<(), BotError> {
        self.send_frame(
            TC_CUSTOM_QUEST_EVENT,
            &CustomQuestEventMsg {
                keyword: keyword.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.drain_for(Duration::from_millis(120)).await?;
        Ok(())
    }

    pub async fn refresh_factions(&mut self) -> Result<(), BotError> {
        let seq = self.send_frame(TC_GET_FACTIONS, &pack_empty_struct()?).await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_FACTIONS && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn activate_faction(&mut self, faction: i32) -> Result<(), BotError> {
        let seq = self
            .send_frame(TC_ACTIVATE_FACTION, &ActivateFactionMsg { faction }.pack()?)
            .await?;
        self.pump_until(Duration::from_secs(3), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_OK && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn refresh_missions(&mut self) -> Result<(), BotError> {
        let seq = self.send_frame(TC_GET_MISSIONS, &pack_empty_struct()?).await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_MISSION_INFOS && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn recommend_missions(&mut self, entity_id: &str, tx: u16, ty: u16) -> Result<(), BotError> {
        let seq = self
            .send_frame(
                TC_RECOMMEND_MISSIONS,
                &RecommendMissionsMsg {
                    entity_id: entity_id.to_string(),
                    tile_x: tx,
                    tile_y: ty,
                }
                .pack()?,
            )
            .await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_MISSION_INFOS && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn accept_mission(&mut self, entity_id: &str, tx: u16, ty: u16, mission_id: &str) -> Result<(), BotError> {
        self.send_frame(
            TC_ACCEPT_MISSION,
            &AcceptMissionMsg {
                entity_id: entity_id.to_string(),
                tile_x: tx,
                tile_y: ty,
                mission_id: mission_id.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.drain_for(Duration::from_millis(120)).await?;
        Ok(())
    }

    pub async fn refresh_advisors(&mut self) -> Result<(), BotError> {
        let seq = self.send_frame(TC_GET_ADVISOR_TARGETS, &pack_empty_struct()?).await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_ADVISOR_TARGETS && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn claim_advisor_reward(&mut self, title_id: &str) -> Result<(), BotError> {
        self.send_frame(
            TC_RECEIVE_ADVISOR_REWARD,
            &ReceiveAdvisorRewardMsg {
                title_id: title_id.to_string(),
            }
            .pack()?,
        )
        .await?;
        self.drain_for(Duration::from_millis(150)).await?;
        Ok(())
    }

    pub async fn refresh_memos(&mut self) -> Result<(), BotError> {
        let seq = self.send_frame(TC_GET_MEMOS, &pack_empty_struct()?).await?;
        self.pump_until(Duration::from_secs(4), |_, fs| {
            fs.iter().any(|f| f.header.type_code == TC_MEMOS && f.header.reply_of == seq)
        })
        .await?;
        Ok(())
    }

    pub async fn say_chat(&mut self, text: &str) -> Result<(), BotError> {
        self.send_frame(
            TC_SAY_IN_EXCLUSIVE_CHANNEL,
            &SayInExclusiveChannelMsg {
                entity_id: self.world.entity_id.clone(),
                time: unix_secs(),
                text: text.to_string(),
                speaker_name: None,
                speaker_freq: 0,
                channel_type: 0,
            }
            .pack()?,
        )
        .await?;
        self.drain_for(Duration::from_millis(80)).await?;
        Ok(())
    }

    pub fn tile_of_self(&self, grid: &dyn WalkableGrid) -> (u16, u16) {
        world_to_tile(grid, self.world.pos_x, self.world.pos_y)
    }

    pub fn world_of_tile(tx: u16, ty: u16) -> (f32, f32) {
        tile_to_world(tx, ty)
    }
}
