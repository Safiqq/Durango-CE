use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};

use durango_wire::{
    encode_frame, AdvisorTargetsMsg, FactionMsg, FactionsMsg, MemoCollectedMsg, MemosMsg,
    MissionCompletedEffectMsg, MissionInfosMsg, MissionMsg, MissionToDoMsg,
    NotifyQuestProceedMsg, QuestCategoriesMsg, QuestCategoryMsg, QuestRewardResultsMsg,
    QuestScoreInfosMsg, QuestStartedMsg, QuestStateMsg, QuestToDoMsg, QuestsMsg, RewardInfoMsg,
    MEMO_TYPE_COLLECT, MISSION_TODO_COLLECT, MISSION_TODO_HUNT, MISSION_TODO_POI_FOUND,
    QUEST_STATE_FINISHED, QUEST_STATE_NOT_ACTIVATED, QUEST_STATE_REACH_GOAL, QUEST_STATE_WIP,
    TC_ADVISOR_TARGETS, TC_FACTIONS, TC_INVENTORY_UPDATED, TC_MEMOS, TC_MEMO_COLLECTED,
    TC_MISSION_COMPLETED_EFFECT, TC_MISSION_INFOS, TC_NOTIFY_QUEST_PROCEED, TC_QUEST_STARTED,
    TC_WALLET_UPDATED,
};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::db::{ItemRecord, PlayerAdvisorRecord, PlayerMissionRecord, PlayerQuestRecord};
use crate::state::{lookup_region_template, ServerState};

#[derive(Debug, Clone)]
pub enum QuestEvent {
    EnterRegion {
        region_id: String,
    },
    LevelUp {
        level: i32,
    },
    Gather {
        region_id: String,
        natural_type: u16,
        prototype_id: String,
    },
    KillAnimal {
        region_id: String,
        entity_type: u16,
    },
    DiscoverAnimal {
        region_id: String,
        entity_type: u16,
    },
    Craft {
        recipe_id: String,
    },
    BuildComplete {
        blueprint_id: String,
    },
    DeclareEstate {
        region_id: String,
    },
    ExplorePoi {
        region_id: String,
        poi_type: i32,
    },
    InteractArtifact {
        region_id: String,
        entity_type: u16,
        blueprint_id: String,
    },
    UseItem {
        prototype_id: String,
    },
    CustomEvent {
        keyword: String,
    },
    MissionCompleted {
        faction_type: i32,
    },
    AdvisorCompleted,
    PioneerGrade {
        grade: i32,
    },
    TechSupport,
}

#[derive(Debug, Clone, Copy)]
struct QuestDef {
    id: &'static str,
    category: &'static str,
    goal_count: i32,
    exp_reward: i32,
    t_stone_reward: i64,
    r_piece_reward: i64,
    prereq: &'static [&'static str],
}

const fn qdef(
    id: &'static str,
    category: &'static str,
    goal_count: i32,
    exp_reward: i32,
    t_stone_reward: i64,
    prereq: &'static [&'static str],
) -> QuestDef {
    QuestDef {
        id,
        category,
        goal_count,
        exp_reward,
        t_stone_reward,
        r_piece_reward: 0,
        prereq,
    }
}

const SECS_PER_WEEK: i64 = 7 * 86_400;
const UNIX_THU_MONDAY_OFFSET_SECS: i64 = 3 * 86_400;

/// Returns the UTC Monday 00:00:00 Unix timestamp for the week containing `now_secs`.
fn current_week_start_utc(now_secs: i64) -> i64 {
    let week_idx = (now_secs + UNIX_THU_MONDAY_OFFSET_SECS).div_euclid(SECS_PER_WEEK);
    week_idx * SECS_PER_WEEK - UNIX_THU_MONDAY_OFFSET_SECS
}

/// Returns the next UTC Monday 00:00:00 Unix timestamp (when weekly tasks reset).
fn next_weekly_reset_utc(now_secs: i64) -> f64 {
    (current_week_start_utc(now_secs) + SECS_PER_WEEK) as f64
}

const SLICE_QUEST_DEFS: &[QuestDef] = &[
    // Track 2: Story milestones & radio quests (23 quests)
    qdef("story_custom_event_meet_k", "story", 1, 10, 50, &[]),
    qdef("story_enter_safehouse", "story", 1, 15, 50, &["story_custom_event_meet_k"]),
    qdef("story_enter_personal", "story", 1, 25, 100, &["story_enter_safehouse"]),
    qdef("story_enter_risky", "story", 1, 50, 150, &["story_enter_personal"]),
    qdef("story_level_16", "story", 1, 100, 200, &["story_enter_risky"]),
    qdef("story_level_21", "story", 1, 150, 250, &["story_level_16"]),
    qdef("story_level_26", "story", 1, 200, 300, &["story_level_21"]),
    qdef("story_enter_urban", "story", 1, 250, 350, &[]),
    qdef("story_level_31", "story", 1, 300, 400, &["story_level_26"]),
    qdef("story_level_36", "story", 1, 400, 500, &["story_level_31"]),
    qdef("story_level_56", "story", 1, 600, 750, &["story_level_36"]),
    qdef("story_enter_outpost", "story", 1, 800, 900, &[]),
    qdef("story_level_60", "story", 1, 1000, 1500, &["story_level_56"]),
    qdef("story_pioneer_grade_03", "story", 1, 200, 300, &[]),
    qdef("story_try_tech_support", "story", 1, 200, 300, &[]),
    qdef("storyquest_01", "story", 1, 20, 50, &[]),
    qdef("storyquest_02", "story", 1, 40, 100, &["storyquest_01"]),
    qdef("storyquest_03", "story", 1, 80, 150, &["storyquest_02"]),
    qdef("storyquest_04", "story", 1, 150, 250, &["storyquest_03"]),
    qdef("storyquest_05", "story", 1, 250, 400, &["storyquest_04"]),
    qdef("storyquest_06", "story", 1, 400, 600, &["storyquest_05"]),
    qdef("storyquest_07", "story", 1, 600, 800, &["storyquest_06"]),
    qdef("storyquest_08", "story", 1, 900, 1200, &["storyquest_07"]),

    // Track 3 Vertical Slice: Sunset Main Story (Lv.20 start + Ch.1 1..6 + Ch.2 1..18)
    qdef("mainstory_start", "sunset", 1, 100, 200, &[]),
    qdef("mainstory_chapter1_1", "sunset", 1, 80, 150, &["mainstory_start"]),
    qdef("mainstory_chapter1_2", "sunset", 1, 80, 150, &["mainstory_chapter1_1"]),
    qdef("mainstory_chapter1_3", "sunset", 1, 100, 200, &["mainstory_chapter1_2"]),
    qdef("mainstory_chapter1_4", "sunset", 10, 250, 400, &["mainstory_chapter1_3"]),
    qdef("mainstory_chapter1_5", "sunset", 3, 200, 300, &["mainstory_chapter1_4"]),
    qdef("mainstory_chapter1_6", "sunset", 1, 150, 250, &["mainstory_chapter1_5"]),
    qdef("mainstory_chapter2_1", "sunset", 1, 100, 200, &["mainstory_chapter1_6"]),
    qdef("mainstory_chapter2_2", "sunset", 1, 100, 200, &["mainstory_chapter2_1"]),
    qdef("mainstory_chapter2_3", "sunset", 1, 100, 200, &["mainstory_chapter2_2"]),
    qdef("mainstory_chapter2_4", "sunset", 1, 120, 250, &["mainstory_chapter2_3"]),
    qdef("mainstory_chapter2_5", "sunset", 1, 150, 250, &["mainstory_chapter2_4"]),
    qdef("mainstory_chapter2_6", "sunset", 4, 220, 350, &["mainstory_chapter2_5"]),
    qdef("mainstory_chapter2_7", "sunset", 1, 150, 250, &["mainstory_chapter2_6"]),
    qdef("mainstory_chapter2_8", "sunset", 1, 150, 300, &["mainstory_chapter2_7"]),
    qdef("mainstory_chapter2_9", "sunset", 3, 220, 350, &["mainstory_chapter2_8"]),
    qdef("mainstory_chapter2_10", "sunset", 4, 280, 450, &["mainstory_chapter2_9"]),
    qdef("mainstory_chapter2_11", "sunset", 1, 180, 300, &["mainstory_chapter2_10"]),
    qdef("mainstory_chapter2_12", "sunset", 1, 180, 300, &["mainstory_chapter2_11"]),
    qdef("mainstory_chapter2_13", "sunset", 1, 180, 300, &["mainstory_chapter2_12"]),
    qdef("mainstory_chapter2_14", "sunset", 1, 180, 300, &["mainstory_chapter2_13"]),
    qdef("mainstory_chapter2_15", "sunset", 1, 180, 300, &["mainstory_chapter2_14"]),
    qdef("mainstory_chapter2_16", "sunset", 1, 220, 350, &["mainstory_chapter2_15"]),
    qdef("mainstory_chapter2_17", "sunset", 1, 250, 400, &["mainstory_chapter2_16"]),
    qdef("mainstory_chapter2_18", "sunset", 1, 400, 800, &["mainstory_chapter2_17"]),

    // Weekly Tasks granting Code Snippets (CURRENCY_R_PIECE = 4)
    QuestDef { id: "unstable_mission_01", category: "weekly", goal_count: 1, exp_reward: 300, t_stone_reward: 500, r_piece_reward: 25, prereq: &[] },
    QuestDef { id: "great_succes_cook_01", category: "weekly", goal_count: 1, exp_reward: 150, t_stone_reward: 250, r_piece_reward: 15, prereq: &[] },
    QuestDef { id: "great_succes_craft_01", category: "weekly", goal_count: 1, exp_reward: 150, t_stone_reward: 250, r_piece_reward: 15, prereq: &[] },
    QuestDef { id: "great_succes_farm_01", category: "weekly", goal_count: 1, exp_reward: 150, t_stone_reward: 250, r_piece_reward: 15, prereq: &[] },
    QuestDef { id: "great_succes_process_01", category: "weekly", goal_count: 1, exp_reward: 150, t_stone_reward: 250, r_piece_reward: 15, prereq: &[] },
    QuestDef { id: "warp_acc_allo", category: "weekly", goal_count: 10, exp_reward: 400, t_stone_reward: 600, r_piece_reward: 30, prereq: &[] },
];

pub const VERTICAL_SLICE_QUEST_IDS: &[&str] = &[
    "story_custom_event_meet_k",
    "story_enter_safehouse",
    "story_enter_personal",
    "story_enter_risky",
    "story_level_16",
    "story_level_21",
    "story_level_26",
    "story_enter_urban",
    "story_level_31",
    "story_level_36",
    "story_level_56",
    "story_enter_outpost",
    "story_level_60",
    "story_pioneer_grade_03",
    "story_try_tech_support",
    "storyquest_01",
    "storyquest_02",
    "storyquest_03",
    "storyquest_04",
    "storyquest_05",
    "storyquest_06",
    "storyquest_07",
    "storyquest_08",
    "mainstory_start",
    "mainstory_chapter1_1",
    "mainstory_chapter1_2",
    "mainstory_chapter1_3",
    "mainstory_chapter1_4",
    "mainstory_chapter1_5",
    "mainstory_chapter1_6",
    "mainstory_chapter2_1",
    "mainstory_chapter2_2",
    "mainstory_chapter2_3",
    "mainstory_chapter2_4",
    "mainstory_chapter2_5",
    "mainstory_chapter2_6",
    "mainstory_chapter2_7",
    "mainstory_chapter2_8",
    "mainstory_chapter2_9",
    "mainstory_chapter2_10",
    "mainstory_chapter2_11",
    "mainstory_chapter2_12",
    "mainstory_chapter2_13",
    "mainstory_chapter2_14",
    "mainstory_chapter2_15",
    "mainstory_chapter2_16",
    "mainstory_chapter2_17",
    "mainstory_chapter2_18",
];

pub fn vertical_slice_quest_ids() -> &'static [&'static str] {
    VERTICAL_SLICE_QUEST_IDS
}

fn find_quest_def(quest_id: &str) -> Option<&'static QuestDef> {
    SLICE_QUEST_DEFS.iter().find(|d| d.id == quest_id)
}

fn build_reward_info(def: &QuestDef) -> RewardInfoMsg {
    let mut rew = RewardInfoMsg::default();
    if def.exp_reward > 0 {
        rew.exp = Some(def.exp_reward);
    }
    if def.t_stone_reward > 0 {
        rew.currency.insert(durango_wire::CURRENCY_T_STONE, def.t_stone_reward);
    }
    if def.r_piece_reward > 0 {
        rew.currency.insert(durango_wire::CURRENCY_R_PIECE, def.r_piece_reward);
    }
    rew.quest_score = Some(10);
    rew
}

fn quest_to_todo(rec: &PlayerQuestRecord) -> QuestToDoMsg {
    let def = find_quest_def(&rec.quest_id);
    let end_at = if rec.category == "weekly" {
        next_weekly_reset_utc(ServerState::now_unix_secs() as i64)
    } else {
        0.0
    };
    QuestToDoMsg {
        id: rec.quest_id.clone(),
        progress: rec.progress,
        goal_count: rec.goal_count,
        finished: rec.state == QUEST_STATE_FINISHED,
        end_at,
        reward: def.map(build_reward_info),
    }
}

fn is_finished(by_id: &HashMap<String, PlayerQuestRecord>, qid: &str) -> bool {
    by_id
        .get(qid)
        .is_some_and(|r| r.state == QUEST_STATE_FINISHED)
}

fn prereqs_met(def: &QuestDef, by_id: &HashMap<String, PlayerQuestRecord>) -> bool {
    def.prereq.iter().all(|p| is_finished(by_id, p))
}

fn region_info(region_id: &str) -> (i32, i32, durango_wire::RegionRole) {
    if let Some(meta) = lookup_region_template(region_id) {
        return (meta.level, meta.biome, meta.role);
    }
    let (lv, biome_slug, is_safe) = crate::state::ServerState::region_ecology(region_id);
    let biome = match biome_slug {
        "temperate" => 0,
        "tropical" => 1,
        "desert" => 2,
        "tundra" => 3,
        "snow" => 4,
        "savanna" | "grassland" => 5,
        "swamp" => 6,
        "volcanic" => 7,
        _ => 5,
    };
    let role = if is_safe {
        durango_wire::RegionRole::Personal
    } else {
        durango_wire::RegionRole::Risky
    };
    (lv, biome, role)
}

/// Ensures baseline quest rows exist for a character (including auto-completing
/// unreachable Ancora prologue quests `story_custom_event_meet_k` & `story_enter_safehouse`)
/// and unlocks any quests whose prerequisites are already met.
pub async fn sync_and_unlock_quests(
    state: &ServerState,
    entity_id: &str,
    tx: Option<&mpsc::Sender<Vec<u8>>>,
    next_seq: &AtomicU32,
) {
    let now = ServerState::now_unix_secs();
    let now_i = now as i64;
    let Ok(existing) = state.db.list_player_quests(entity_id) else {
        return;
    };
    let mut by_id: HashMap<String, PlayerQuestRecord> = existing
        .into_iter()
        .map(|r| (r.quest_id.clone(), r))
        .collect();

    // Gracefully complete Ancora-prologue-only quests on Personal Island start
    for prologue_id in ["story_custom_event_meet_k", "story_enter_safehouse"] {
        let needs_done = by_id
            .get(prologue_id)
            .is_none_or(|r| r.state != QUEST_STATE_FINISHED);
        if needs_done {
            let rec = PlayerQuestRecord {
                entity_id: entity_id.to_string(),
                quest_id: prologue_id.to_string(),
                category: "story".to_string(),
                state: QUEST_STATE_FINISHED,
                progress: 1,
                goal_count: 1,
                rewarded: true,
                updated_at: now_i,
            };
            let _ = state.db.upsert_player_quest(&rec);
            by_id.insert(prologue_id.to_string(), rec);
        }
    }

    let week_start = current_week_start_utc(now_i);
    for rec in by_id.values_mut() {
        if rec.category == "weekly" && rec.updated_at < week_start {
            rec.state = QUEST_STATE_WIP;
            rec.progress = 0;
            rec.rewarded = false;
            rec.updated_at = now_i;
            let _ = state.db.upsert_player_quest(rec);
        }
    }

    let mut newly_started_by_cat: BTreeMap<String, Vec<QuestToDoMsg>> = BTreeMap::new();
    for def in SLICE_QUEST_DEFS {
        if by_id.contains_key(def.id) {
            continue;
        }
        if prereqs_met(def, &by_id) {
            let rec = PlayerQuestRecord {
                entity_id: entity_id.to_string(),
                quest_id: def.id.to_string(),
                category: def.category.to_string(),
                state: QUEST_STATE_WIP,
                progress: 0,
                goal_count: def.goal_count,
                rewarded: false,
                updated_at: now_i,
            };
            let _ = state.db.upsert_player_quest(&rec);
            newly_started_by_cat
                .entry(def.category.to_string())
                .or_default()
                .push(quest_to_todo(&rec));
            by_id.insert(def.id.to_string(), rec);
        }
    }

    if let Some(sender) = tx {
        for (cat, quests) in newly_started_by_cat {
            let msg = QuestStartedMsg {
                category: cat,
                quests,
            };
            if let Ok(packed) = msg.pack() {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_QUEST_STARTED,
                    &packed,
                ) {
                    let _ = sender.try_send(f);
                }
            }
        }
    }
}

/// Evaluates an in-game event during `TC_READY` without pushing mid-handshake frames.
pub async fn sync_on_ready(state: &ServerState, entity_id: &str, region_id: &str) {
    let dummy_seq = AtomicU32::new(0);
    on_event_inner(
        state,
        entity_id,
        None,
        &dummy_seq,
        QuestEvent::EnterRegion {
            region_id: region_id.to_string(),
        },
        true,
    )
    .await;
}

/// Evaluates an in-game event against active quests, faction missions, memos, and Pioneer Grade.
pub async fn on_event(
    state: &ServerState,
    entity_id: &str,
    tx: Option<&mpsc::Sender<Vec<u8>>>,
    next_seq: &AtomicU32,
    event: QuestEvent,
) {
    Box::pin(on_event_inner(state, entity_id, tx, next_seq, event, false)).await;
}

async fn on_event_inner(
    state: &ServerState,
    entity_id: &str,
    tx: Option<&mpsc::Sender<Vec<u8>>>,
    next_seq: &AtomicU32,
    event: QuestEvent,
    suppress_push: bool,
) {
    let owned_tx = if !suppress_push && tx.is_none() {
        state
            .live_clients
            .read()
            .await
            .get(entity_id)
            .map(|c| c.tx.clone())
    } else {
        None
    };
    let sender = if suppress_push {
        None
    } else {
        tx.or(owned_tx.as_ref())
    };

    sync_and_unlock_quests(state, entity_id, sender, next_seq).await;

    let now = ServerState::now_unix_secs();
    let now_i = now as i64;
    let char_rec = state.resolve_character(entity_id).await;
    let level = char_rec.as_ref().map_or(1, |c| c.level);
    let cur_region = char_rec
        .as_ref()
        .map(|c| c.region_id.clone())
        .unwrap_or_else(|| crate::state::DEFAULT_REGION_CODE.to_string());

    // 1. Handle guaranteed Sunset Ch.2 Memo drops on Gather & advance active Faction Missions
    match &event {
        QuestEvent::Gather {
            region_id,
            natural_type,
            prototype_id,
        } => {
            maybe_grant_story_memo_on_gather(state, entity_id, region_id, sender, next_seq, now).await;
            advance_missions(
                state,
                entity_id,
                region_id,
                MISSION_TODO_COLLECT,
                &format!("{natural_type}:{prototype_id}"),
                sender,
                next_seq,
                now,
            )
            .await;
        }
        QuestEvent::KillAnimal {
            region_id,
            entity_type,
        } => {
            advance_missions(
                state,
                entity_id,
                region_id,
                MISSION_TODO_HUNT,
                &entity_type.to_string(),
                sender,
                next_seq,
                now,
            )
            .await;
        }
        QuestEvent::ExplorePoi { region_id, poi_type } => {
            advance_missions(
                state,
                entity_id,
                region_id,
                MISSION_TODO_POI_FOUND,
                &poi_type.to_string(),
                sender,
                next_seq,
                now,
            )
            .await;
        }
        QuestEvent::InteractArtifact {
            region_id,
            entity_type,
            blueprint_id,
        } => {
            if *entity_type == 9100
                || *entity_type == 9450
                || blueprint_id.contains("camp_radio_station")
                || blueprint_id.contains("warphole")
            {
                advance_missions(
                    state,
                    entity_id,
                    region_id,
                    MISSION_TODO_POI_FOUND,
                    blueprint_id,
                    sender,
                    next_seq,
                    now,
                )
                .await;
            }
        }
        _ => {}
    }

    // 2. Load current quest map + environmental counts (factions, advisors, pioneer grade)
    let Ok(existing) = state.db.list_player_quests(entity_id) else {
        return;
    };
    let mut by_id: HashMap<String, PlayerQuestRecord> = existing
        .into_iter()
        .map(|r| (r.quest_id.clone(), r))
        .collect();

    let max_faction_pts = state
        .db
        .list_player_factions(entity_id)
        .unwrap_or_default()
        .into_iter()
        .map(|f| f.points)
        .max()
        .unwrap_or(0);
    let advisor_rewarded_cnt = state
        .db
        .list_player_advisors(entity_id)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.rewarded)
        .count();
    let pioneer_pts = state.db.get_pioneer_points(entity_id).unwrap_or(0);
    let pioneer_grade = state.catalog.pioneer_grade_for_points(pioneer_pts, level);
    let (reg_lv, reg_biome, reg_role) = region_info(&cur_region);
    let has_estate = !state
        .db
        .list_estates_by_owner(entity_id)
        .unwrap_or_default()
        .is_empty();

    let mut proceeds: Vec<NotifyQuestProceedMsg> = Vec::new();
    let mut any_finished = false;

    // Evaluate all currently WIP slice quests
    let wip_ids: Vec<String> = by_id
        .values()
        .filter(|r| r.state == QUEST_STATE_WIP)
        .map(|r| r.quest_id.clone())
        .collect();

    for qid in wip_ids {
        let Some(rec) = by_id.get_mut(&qid) else {
            continue;
        };
        let prev_prog = rec.progress;
        let prev_state = rec.state;
        let mut next_prog = rec.progress;

        match qid.as_str() {
            // --- Track 2 (`story`) ---
            "story_enter_personal" => {
                if reg_role == durango_wire::RegionRole::Risky
                    || reg_role == durango_wire::RegionRole::Urban
                    || (reg_role == durango_wire::RegionRole::Personal
                        && (has_estate
                            || matches!(
                                event,
                                QuestEvent::DeclareEstate { .. }
                                    | QuestEvent::BuildComplete { .. }
                                    | QuestEvent::EnterRegion { .. }
                            )))
                {
                    next_prog = 1;
                }
            }
            "story_enter_risky" => {
                if reg_role == durango_wire::RegionRole::Risky {
                    next_prog = 1;
                }
            }
            "story_level_16" => {
                if level >= 16 && (max_faction_pts >= 10 || matches!(event, QuestEvent::MissionCompleted { .. })) {
                    next_prog = 1;
                }
            }
            "story_level_21" => {
                if level >= 21 && (advisor_rewarded_cnt > 0 || matches!(event, QuestEvent::AdvisorCompleted)) {
                    next_prog = 1;
                }
            }
            "story_level_26" => {
                if level >= 26 {
                    next_prog = 1;
                }
            }
            "story_enter_urban" => {
                if reg_role == durango_wire::RegionRole::Urban
                    || cur_region == "urban-temperate-lv40-01"
                {
                    next_prog = 1;
                }
            }
            "story_level_31" => {
                if level >= 31 {
                    next_prog = 1;
                }
            }
            "story_level_36" => {
                if level >= 36 {
                    next_prog = 1;
                }
            }
            "story_level_56" => {
                if level >= 56 {
                    next_prog = 1;
                }
            }
            "story_enter_outpost" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_lv >= 60 {
                    next_prog = 1;
                }
            }
            "story_level_60" => {
                if level >= 60 {
                    next_prog = 1;
                }
            }
            "story_pioneer_grade_03" => {
                if pioneer_grade >= 3 {
                    next_prog = 1;
                }
            }
            "story_try_tech_support" => {
                if matches!(event, QuestEvent::TechSupport)
                    || matches!(&event, QuestEvent::CustomEvent { keyword } if keyword.contains("tech_support"))
                    || matches!(&event, QuestEvent::InteractArtifact { blueprint_id, .. } if blueprint_id.contains("radio") || blueprint_id.contains("comm"))
                {
                    next_prog = 1;
                }
            }
            "storyquest_01" => {
                if matches!(
                    reg_role,
                    durango_wire::RegionRole::Personal
                        | durango_wire::RegionRole::Risky
                        | durango_wire::RegionRole::Urban
                ) {
                    next_prog = 1;
                }
            }
            "storyquest_02" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_lv >= 15 {
                    next_prog = 1;
                }
            }
            "storyquest_03" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_lv >= 20 {
                    next_prog = 1;
                }
            }
            "storyquest_04" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_lv >= 30 {
                    next_prog = 1;
                }
            }
            "storyquest_05" => {
                if reg_role == durango_wire::RegionRole::Urban
                    || cur_region == "urban-temperate-lv40-01"
                {
                    next_prog = 1;
                }
            }
            "storyquest_06" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_lv >= 50 {
                    next_prog = 1;
                }
            }
            "storyquest_07" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_lv >= 55 {
                    next_prog = 1;
                }
            }
            "storyquest_08" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_lv >= 60 {
                    next_prog = 1;
                }
            }

            // --- Track 3 (`sunset`: mainstory_start + Ch.1 + Ch.2) ---
            "mainstory_start" => {
                if level >= 20 {
                    next_prog = 1;
                }
            }
            "mainstory_chapter1_1" | "mainstory_chapter2_2" | "mainstory_chapter2_3" => {
                if is_k_talk_event(&event, reg_role) {
                    next_prog = 1;
                }
            }
            "mainstory_chapter1_2" => {
                if cur_region == "unstable-tropical-story-ch1"
                    || (reg_role == durango_wire::RegionRole::Risky && reg_biome == 1 && reg_lv == 18)
                {
                    next_prog = 1;
                }
            }
            "mainstory_chapter1_3" => {
                match &event {
                    QuestEvent::DiscoverAnimal { entity_type, .. }
                    | QuestEvent::KillAnimal { entity_type, .. }
                        if *entity_type == 2138 || *entity_type == 2088 =>
                    {
                        next_prog = 1;
                    }
                    _ => {}
                }
            }
            "mainstory_chapter1_4" => {
                if let QuestEvent::KillAnimal { entity_type, .. } = &event {
                    if *entity_type == 2138 || *entity_type == 2088 {
                        next_prog = (rec.progress + 1).min(rec.goal_count);
                    }
                }
            }
            "mainstory_chapter1_5" => {
                match &event {
                    QuestEvent::Gather { natural_type, .. }
                        if matches!(natural_type, 11226 | 11227 | 11228) =>
                    {
                        next_prog = (rec.progress + 1).min(rec.goal_count);
                    }
                    QuestEvent::InteractArtifact {
                        entity_type,
                        blueprint_id,
                        ..
                    } if matches!(entity_type, 11226 | 11227 | 11228)
                        || blueprint_id == "fallen_survivor" =>
                    {
                        next_prog = (rec.progress + 1).min(rec.goal_count);
                    }
                    _ => {}
                }
            }
            "mainstory_chapter1_6" => {
                if let QuestEvent::Gather { region_id, .. } = &event {
                    if region_id == "unstable-tropical-story-ch1" || reg_biome == 1 {
                        next_prog = 1;
                    }
                }
            }
            "mainstory_chapter2_1" | "mainstory_chapter2_18" => {
                if reg_role == durango_wire::RegionRole::Personal {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_4" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_biome == 1 && reg_lv >= 20 {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_5" | "mainstory_chapter2_6" => {
                let target_range = if qid == "mainstory_chapter2_5" {
                    0..=0
                } else {
                    1..=4
                };
                let count = state
                    .db
                    .list_player_memos(entity_id)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|&(mt, num)| mt == MEMO_TYPE_COLLECT && target_range.contains(&i32::from(num)))
                    .count() as i32;
                next_prog = count.min(rec.goal_count);
            }
            "mainstory_chapter2_7" => {
                if reg_role == durango_wire::RegionRole::Risky && reg_biome == 2 {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_8" | "mainstory_chapter2_9" | "mainstory_chapter2_10" => {
                let target_range = match qid.as_str() {
                    "mainstory_chapter2_8" => 5..=5,
                    "mainstory_chapter2_9" => 6..=8,
                    _ => 9..=12,
                };
                let count = state
                    .db
                    .list_player_memos(entity_id)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|&(mt, num)| mt == MEMO_TYPE_COLLECT && target_range.contains(&i32::from(num)))
                    .count() as i32;
                next_prog = count.min(rec.goal_count);
            }
            "mainstory_chapter2_11" => {
                if is_warp_accelerator_event(&event, 2) {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_12" => {
                if is_warp_accelerator_event(&event, 3) {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_13" => {
                if is_warp_accelerator_event(&event, 1) {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_14" => {
                if is_warp_accelerator_event(&event, 4) {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_15" => {
                if is_warp_accelerator_event(&event, 6) {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_16" => {
                if is_warp_accelerator_event(&event, 7) {
                    next_prog = 1;
                }
            }
            "mainstory_chapter2_17" => {
                match &event {
                    QuestEvent::CustomEvent { keyword } if keyword.contains("inducer") => {
                        next_prog = 1;
                    }
                    QuestEvent::UseItem { prototype_id } if prototype_id.contains("inducer") => {
                        next_prog = 1;
                    }
                    QuestEvent::InteractArtifact { entity_type, blueprint_id, .. }
                        if *entity_type == 6282 || blueprint_id.contains("warp_accelerator") =>
                    {
                        next_prog = 1;
                    }
                    _ => {}
                }
            }
            // --- Weekly Tasks (`weekly`, grant Code Snippets / RPiece) ---
            "unstable_mission_01" => {
                if matches!(event, QuestEvent::MissionCompleted { .. })
                    && reg_lv >= 15
                    && matches!(
                        reg_role,
                        durango_wire::RegionRole::Risky | durango_wire::RegionRole::Urban
                    )
                {
                    next_prog = (rec.progress + 1).min(rec.goal_count);
                }
            }
            "great_succes_cook_01" => {
                if let QuestEvent::Craft { recipe_id } = &event {
                    let is_cook = state
                        .catalog
                        .resolve_recipe(recipe_id)
                        .is_some_and(|r| r.skill_category == durango_wire::SKILL_CAT_COOKING)
                        || ["cook", "roast", "boil", "steam", "fry", "bake", "soup", "stew", "tea", "juice", "salad", "dish", "skewer"]
                            .iter()
                            .any(|kw| recipe_id.to_ascii_lowercase().contains(kw));
                    if is_cook {
                        next_prog = (rec.progress + 1).min(rec.goal_count);
                    }
                }
            }
            "great_succes_craft_01" => {
                let is_craft = match &event {
                    QuestEvent::BuildComplete { .. } => true,
                    QuestEvent::Craft { recipe_id } => state
                        .catalog
                        .resolve_recipe(recipe_id)
                        .is_some_and(|r| {
                            matches!(
                                r.skill_category,
                                durango_wire::SKILL_CAT_WEAPONCRAFTING
                                    | durango_wire::SKILL_CAT_ARMORCRAFTING
                                    | durango_wire::SKILL_CAT_CONSTRUCTING
                            )
                        }),
                    _ => false,
                };
                if is_craft {
                    next_prog = (rec.progress + 1).min(rec.goal_count);
                }
            }
            "great_succes_farm_01" => {
                let is_farm = match &event {
                    QuestEvent::Craft { recipe_id } => state
                        .catalog
                        .resolve_recipe(recipe_id)
                        .is_some_and(|r| r.skill_category == durango_wire::SKILL_CAT_FARMING),
                    QuestEvent::Gather { prototype_id, .. } => {
                        let lower = prototype_id.to_ascii_lowercase();
                        ["flax", "corn", "grain", "wheat", "cotton", "potato", "onion", "cabbage", "pumpkin"]
                            .iter()
                            .any(|kw| lower.contains(kw))
                    }
                    _ => false,
                };
                if is_farm {
                    next_prog = (rec.progress + 1).min(rec.goal_count);
                }
            }
            "great_succes_process_01" => {
                if let QuestEvent::Craft { recipe_id } = &event {
                    if state
                        .catalog
                        .resolve_recipe(recipe_id)
                        .is_some_and(|r| r.skill_category == durango_wire::SKILL_CAT_PROCESS)
                    {
                        next_prog = (rec.progress + 1).min(rec.goal_count);
                    }
                }
            }
            "warp_acc_allo" => {
                if let QuestEvent::KillAnimal { entity_type, .. } = &event {
                    let spec = state.catalog.resolve_animal(*entity_type);
                    let is_allo = *entity_type == 2012
                        || *entity_type == 2013
                        || spec.raw_id.to_ascii_lowercase().contains("allo")
                        || spec.name.to_ascii_lowercase().contains("allosaurus")
                        || (spec.is_aggressive && reg_lv >= 40);
                    if is_allo {
                        next_prog = (rec.progress + 1).min(rec.goal_count);
                    }
                }
            }
            _ => {}
        }

        if next_prog != prev_prog || (next_prog >= rec.goal_count && prev_state != QUEST_STATE_FINISHED) {
            rec.progress = next_prog.min(rec.goal_count);
            let done = rec.progress >= rec.goal_count;
            rec.state = if done {
                any_finished = true;
                QUEST_STATE_FINISHED
            } else {
                QUEST_STATE_WIP
            };
            rec.updated_at = now_i;
            let _ = state.db.upsert_player_quest(rec);
            proceeds.push(NotifyQuestProceedMsg {
                quest_id: rec.quest_id.clone(),
                progress: rec.progress,
                goal_count: rec.goal_count,
                finished: done,
            });
        }
    }

    if let Some(s) = sender {
        for nqp in proceeds {
            if let Ok(packed) = nqp.pack() {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_NOTIFY_QUEST_PROCEED,
                    &packed,
                ) {
                    let _ = s.try_send(f);
                }
            }
        }
    }

    if any_finished {
        let _ = state.db.add_pioneer_points(entity_id, 100);
        // Recursively unlock downstream quests & evaluate invariant level/region/grade conditions
        let _ = Box::pin(on_event_inner(
            state,
            entity_id,
            sender,
            next_seq,
            QuestEvent::LevelUp { level },
            suppress_push,
        ))
        .await;
    }
}

fn is_k_talk_event(event: &QuestEvent, reg_role: durango_wire::RegionRole) -> bool {
    match event {
        QuestEvent::CustomEvent { keyword } => {
            let kl = keyword.to_ascii_lowercase();
            kl.contains("talk_k") || kl.contains("story_k") || kl.contains("radio")
        }
        QuestEvent::InteractArtifact { blueprint_id, entity_type, .. } => {
            reg_role == durango_wire::RegionRole::Personal
                && (*entity_type == 6352
                    || *entity_type == 6301
                    || *entity_type == 9100
                    || *entity_type == 6040
                    || blueprint_id.contains("k_contact")
                    || blueprint_id.contains("radio"))
        }
        _ => false,
    }
}

fn is_warp_accelerator_event(event: &QuestEvent, expected_biome: i32) -> bool {
    match event {
        QuestEvent::InteractArtifact {
            region_id,
            entity_type,
            blueprint_id,
        } => {
            let (_, biome, _) = region_info(region_id);
            biome == expected_biome
                && (*entity_type == 6282 || blueprint_id.contains("warp_accelerator"))
        }
        QuestEvent::CustomEvent { keyword } => keyword == "inspect_warp_accelerator",
        _ => false,
    }
}

async fn maybe_grant_story_memo_on_gather(
    state: &ServerState,
    entity_id: &str,
    region_id: &str,
    sender: Option<&mpsc::Sender<Vec<u8>>>,
    next_seq: &AtomicU32,
    now: f64,
) {
    let (_, biome, role) = region_info(region_id);
    if role != durango_wire::RegionRole::Risky {
        return;
    }
    let active_quests = state.db.list_player_quests(entity_id).unwrap_or_default();
    let is_wip = |id: &str| {
        active_quests
            .iter()
            .any(|q| q.quest_id == id && q.state == QUEST_STATE_WIP)
    };

    let candidate_range: Option<std::ops::RangeInclusive<u16>> = if biome == 1
        && (is_wip("mainstory_chapter2_5") || is_wip("mainstory_chapter2_6"))
    {
        if is_wip("mainstory_chapter2_5") {
            Some(0..=0)
        } else {
            Some(1..=4)
        }
    } else if biome == 2
        && (is_wip("mainstory_chapter2_8")
            || is_wip("mainstory_chapter2_9")
            || is_wip("mainstory_chapter2_10"))
    {
        if is_wip("mainstory_chapter2_8") {
            Some(5..=5)
        } else if is_wip("mainstory_chapter2_9") {
            Some(6..=8)
        } else {
            Some(9..=12)
        }
    } else {
        None
    };

    let Some(range) = candidate_range else {
        return;
    };
    let existing = state.db.list_player_memos(entity_id).unwrap_or_default();
    let collected: HashSet<u16> = existing
        .iter()
        .filter(|&&(mt, _)| mt == MEMO_TYPE_COLLECT)
        .map(|&(_, num)| num)
        .collect();
    let Some(next_num) = range.into_iter().find(|n| !collected.contains(n)) else {
        return;
    };
    if state
        .db
        .insert_player_memo(entity_id, MEMO_TYPE_COLLECT, i32::from(next_num), now)
        .unwrap_or(false)
    {
        if let Some(s) = sender {
            let mc = MemoCollectedMsg {
                memo_type: MEMO_TYPE_COLLECT,
                number: i32::from(next_num),
            };
            if let Ok(packed) = mc.pack() {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_MEMO_COLLECTED,
                    &packed,
                ) {
                    let _ = s.try_send(f);
                }
            }
            let memos_msg = build_memos_msg(state, entity_id);
            if let Ok(packed) = memos_msg.pack() {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_MEMOS,
                    &packed,
                ) {
                    let _ = s.try_send(f);
                }
            }
        }
    }
}

pub fn build_quest_categories_msg(state: &ServerState, entity_id: &str) -> QuestCategoriesMsg {
    let rows = state.db.list_player_quests(entity_id).unwrap_or_default();
    let unreceived_for = |cat: &str| -> i32 {
        rows.iter()
            .filter(|q| {
                q.category == cat
                    && (q.state == QUEST_STATE_REACH_GOAL
                        || (q.state == QUEST_STATE_FINISHED && !q.rewarded))
            })
            .count() as i32
    };
    let has_sunset = rows.iter().any(|q| q.category == "sunset");
    QuestCategoriesMsg {
        categories: vec![
            QuestCategoryMsg {
                category: "story".into(),
                name: "Story".into(),
                faction: None,
                season: String::new(),
                unreceived_count: unreceived_for("story"),
            },
            QuestCategoryMsg {
                category: "weekly".into(),
                name: "Weekly".into(),
                faction: None,
                season: String::new(),
                unreceived_count: unreceived_for("weekly"),
            },
        ],
        epic: if has_sunset {
            Some(QuestCategoryMsg {
                category: "sunset".into(),
                name: "Sunset".into(),
                faction: Some(6),
                season: String::new(),
                unreceived_count: unreceived_for("sunset"),
            })
        } else {
            None
        },
    }
}

pub fn build_quests_msg(state: &ServerState, entity_id: &str, category: &str) -> QuestsMsg {
    let rows = state.db.list_player_quests(entity_id).unwrap_or_default();
    let todos = rows
        .into_iter()
        .filter(|q| q.category == category)
        .map(|q| quest_to_todo(&q))
        .collect();
    QuestsMsg {
        category: category.to_string(),
        todos,
    }
}

pub fn build_quest_states_msg(
    state: &ServerState,
    entity_id: &str,
    quest_ids: &[String],
) -> QuestStateMsg {
    let rows = state.db.list_player_quests(entity_id).unwrap_or_default();
    let by_id: HashMap<String, i32> = rows.into_iter().map(|q| (q.quest_id, q.state)).collect();
    let mut states = BTreeMap::new();
    for id in quest_ids {
        states.insert(
            id.clone(),
            by_id.get(id).copied().unwrap_or(QUEST_STATE_NOT_ACTIVATED),
        );
    }
    QuestStateMsg { states }
}

pub async fn handle_claim_quest_reward(
    state: &ServerState,
    entity_id: &str,
    quest_id: &str,
    tx: &mpsc::Sender<Vec<u8>>,
    next_seq: &AtomicU32,
) -> Option<QuestRewardResultsMsg> {
    let now = ServerState::now_unix_secs();
    let now_i = now as i64;
    let rows = state.db.list_player_quests(entity_id).unwrap_or_default();
    let mut rec = rows.into_iter().find(|r| r.quest_id == quest_id)?;
    if rec.state != QUEST_STATE_FINISHED && rec.state != QUEST_STATE_REACH_GOAL {
        return None;
    }
    let def = find_quest_def(quest_id);
    let reward = def.map(build_reward_info);
    let already_rewarded = rec.rewarded;
    if !already_rewarded {
        rec.rewarded = true;
        rec.state = QUEST_STATE_FINISHED;
        rec.updated_at = now_i;
        let _ = state.db.upsert_player_quest(&rec);
        if let Some(d) = def {
            let mut wallet_changed = false;
            if d.t_stone_reward > 0 {
                wallet_changed = state.db.credit_t_stone(entity_id, d.t_stone_reward).is_ok();
            }
            if d.r_piece_reward > 0 {
                wallet_changed |= state.db.add_r_piece(entity_id, d.r_piece_reward).is_ok();
            }
            if wallet_changed {
                let t_stone = state.db.get_t_stone(entity_id).unwrap_or(50_000);
                let r_piece = state.db.get_r_piece(entity_id).unwrap_or(0);
                let wu = durango_wire::WalletUpdatedMsg {
                    entity_id: entity_id.to_string(),
                    t_stone,
                    r_piece,
                };
                if let Ok(packed) = wu.pack() {
                    if let Ok(f) = encode_frame(
                        now,
                        next_seq.fetch_add(1, Ordering::Relaxed),
                        0,
                        TC_WALLET_UPDATED,
                        &packed,
                    ) {
                        let _ = tx.try_send(f);
                    }
                }
            }
            if d.exp_reward > 0 {
                crate::tcp::award_xp(
                    state,
                    tx,
                    next_seq,
                    entity_id,
                    d.exp_reward,
                    Some((durango_wire::SKILL_CAT_SURVIVAL, d.exp_reward)),
                )
                .await;
            }
        }
    }
    let finished_count = state
        .db
        .list_player_quests(entity_id)
        .unwrap_or_default()
        .into_iter()
        .filter(|q| q.category == rec.category && q.rewarded)
        .count() as i32;
    let res = QuestRewardResultsMsg {
        category: rec.category.clone(),
        quest_id: rec.quest_id,
        reward,
        quest_score_infos: QuestScoreInfosMsg {
            category: rec.category,
            cur_quest_score: finished_count * 10,
            quest_score_rewards: Vec::new(),
        },
    };
    Some(res)
}

pub fn build_factions_msg(state: &ServerState, entity_id: &str) -> FactionsMsg {
    let rows = state.db.list_player_factions(entity_id).unwrap_or_default();
    let by_type: HashMap<i32, (i32, i32)> = rows
        .into_iter()
        .map(|f| (f.faction_type, (f.points, f.level)))
        .collect();
    let factions = (0..=6)
        .map(|t| {
            let (point, level) = by_type.get(&t).copied().unwrap_or((0, 1));
            FactionMsg {
                faction_type: t,
                point,
                level,
                available_at: 0.0,
                point_before: None,
                starts_at: 0.0,
                ends_at: 0.0,
            }
        })
        .collect();
    FactionsMsg {
        factions,
        daily_mission_available_at: 0.0,
    }
}

pub fn build_memos_msg(state: &ServerState, entity_id: &str) -> MemosMsg {
    let rows = state.db.list_player_memos(entity_id).unwrap_or_default();
    let mut collected_memos: BTreeMap<i32, Vec<u16>> = BTreeMap::new();
    for (mt, num) in rows {
        collected_memos.entry(mt).or_default().push(num);
    }
    MemosMsg { collected_memos }
}

pub fn evaluate_advisors(state: &ServerState, entity_id: &str) -> AdvisorTargetsMsg {
    let learned = state.db.list_player_skills(entity_id).unwrap_or_default();
    let learned_map: HashMap<(String, String), i32> = learned
        .into_iter()
        .map(|s| ((s.skill_id, s.sub_id), s.level))
        .collect();
    let stored: HashMap<String, PlayerAdvisorRecord> = state
        .db
        .list_player_advisors(entity_id)
        .unwrap_or_default()
        .into_iter()
        .map(|a| (a.advice_id.clone(), a))
        .collect();
    let now = ServerState::now_unix_secs();

    let mut titles = BTreeMap::new();
    let mut remaining_rewards = Vec::new();
    for (aid, spec) in state.catalog.all_advices() {
        let ratio = if spec.skills.is_empty() {
            1.0f32
        } else {
            let met = spec
                .skills
                .iter()
                .filter(|req| {
                    learned_map
                        .get(&(req.skill_id.clone(), req.sub_id.clone()))
                        .copied()
                        .unwrap_or(0)
                        >= req.level
                })
                .count();
            (met as f32) / (spec.skills.len() as f32)
        };
        let rewarded = stored.get(aid).is_some_and(|s| s.rewarded);
        titles.insert(aid.clone(), ratio);
        if ratio >= 0.999 && !rewarded {
            remaining_rewards.push(aid.clone());
        }
        if let Some(prev) = stored.get(aid) {
            if (prev.progress - ratio).abs() > 0.01 {
                let _ = state.db.upsert_player_advisor(&PlayerAdvisorRecord {
                    entity_id: entity_id.to_string(),
                    advice_id: aid.clone(),
                    progress: ratio,
                    rewarded,
                    updated_at: now,
                });
            }
        }
    }
    AdvisorTargetsMsg {
        titles,
        remaining_rewards,
    }
}

pub async fn handle_claim_advisor_reward(
    state: &ServerState,
    entity_id: &str,
    advice_id: &str,
    tx: &mpsc::Sender<Vec<u8>>,
    next_seq: &AtomicU32,
) -> bool {
    let now = ServerState::now_unix_secs();
    let Some(spec) = state.catalog.advice_spec(advice_id).cloned() else {
        return false;
    };
    let already_rewarded = state
        .db
        .list_player_advisors(entity_id)
        .unwrap_or_default()
        .into_iter()
        .any(|a| a.advice_id == advice_id && a.rewarded);
    if !already_rewarded {
        let _ = state.db.upsert_player_advisor(&PlayerAdvisorRecord {
            entity_id: entity_id.to_string(),
            advice_id: advice_id.to_string(),
            progress: 1.0,
            rewarded: true,
            updated_at: now,
        });
        let mut added_items = Vec::new();
        for ri in &spec.reward_items {
            let (p_name, p_icon, p_size) = state.catalog.prototype_info(&ri.prototype_id);
            for _ in 0..ri.count.min(4) {
                let item = ItemRecord {
                    item_id: Uuid::new_v4().to_string(),
                    entity_id: entity_id.to_string(),
                    prototype_id: ri.prototype_id.clone(),
                    name: p_name.clone(),
                    icon: p_icon.clone(),
                    level: ri.level,
                    size: p_size,
                    durability: 100.0,
                    max_durability: 100.0,
                    locked: false,
                    collectible_id: None,
                    generator_id: None,
                    created_at: now,
                };
                if state.db.insert_items(std::slice::from_ref(&item)).is_ok() {
                    added_items.push(item);
                }
            }
        }
        if !added_items.is_empty() {
            let wire_items: Vec<durango_wire::ItemMsg> = added_items
                .iter()
                .map(|it| crate::tcp::item_record_to_msg(it, &state.catalog, now))
                .collect();
            let inv_upd = durango_wire::InventoryUpdatedMsg {
                entity_id: entity_id.to_string(),
                items: wire_items,
                removed_item_ids: Vec::new(),
                item_order: None,
            };
            if let Ok(packed) = inv_upd.pack() {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_INVENTORY_UPDATED,
                    &packed,
                ) {
                    let _ = tx.try_send(f);
                }
            }
        }
    }
    let msg = evaluate_advisors(state, entity_id);
    if let Ok(packed) = msg.pack() {
        if let Ok(f) = encode_frame(
            now,
            next_seq.fetch_add(1, Ordering::Relaxed),
            0,
            TC_ADVISOR_TARGETS,
            &packed,
        ) {
            let _ = tx.try_send(f);
        }
    }
    on_event(
        state,
        entity_id,
        Some(tx),
        next_seq,
        QuestEvent::AdvisorCompleted,
    )
    .await;
    true
}

pub fn build_mission_infos_msg(
    state: &ServerState,
    entity_id: &str,
    region_id: &str,
) -> MissionInfosMsg {
    let mut existing = state.db.list_player_missions(entity_id).unwrap_or_default();
    let now = ServerState::now_unix_secs();
    let (_, _, role) = region_info(region_id);

    // Ensure every Unstable Island has 3 clear faction missions ready (Gather, Hunt, Explore POI),
    // and regenerate them cleanly once all region missions are finished.
    if role == durango_wire::RegionRole::Risky
        && existing
            .iter()
            .all(|m| m.region_id != region_id || m.state == QUEST_STATE_FINISHED)
    {
        let templates = [
            (
                format!("miss-{region_id}-gather"),
                0,
                MISSION_TODO_COLLECT,
                "gather_any",
                "Gather 3 Resources on this Island",
                3,
            ),
            (
                format!("miss-{region_id}-hunt"),
                1,
                MISSION_TODO_HUNT,
                "hunt_any",
                "Defeat 2 Wild Dinosaurs",
                2,
            ),
            (
                format!("miss-{region_id}-explore"),
                3,
                MISSION_TODO_POI_FOUND,
                "poi_warphole",
                "Locate the Communication Center",
                1,
            ),
        ];
        for (mid, fac, otype, tkey, _lbl, goal) in templates {
            let rec = PlayerMissionRecord {
                entity_id: entity_id.to_string(),
                mission_id: mid,
                region_id: region_id.to_string(),
                faction_type: fac,
                objective_type: otype,
                target_key: tkey.to_string(),
                progress: 0,
                goal_count: goal,
                state: QUEST_STATE_NOT_ACTIVATED,
                started_at: now,
            };
            let _ = state.db.upsert_player_mission(&rec);
        }
        existing = state.db.list_player_missions(entity_id).unwrap_or_default();
    }

    let missions = existing
        .into_iter()
        .filter(|m| m.state != QUEST_STATE_FINISHED)
        .map(|m| {
            let mut rew = RewardInfoMsg::default();
            rew.exp = Some(120);
            rew.currency.insert(0, 250);
            rew.friendship_point.insert(m.faction_type, 25);
            let label = match m.objective_type {
                MISSION_TODO_HUNT => "Defeat Wild Dinosaurs".to_string(),
                MISSION_TODO_POI_FOUND => "Locate Communication Center".to_string(),
                _ => "Gather Resources".to_string(),
            };
            MissionMsg {
                id: m.mission_id.clone(),
                region_id: m.region_id,
                faction: m.faction_type,
                subject: label.clone(),
                description: label.clone(),
                todos: vec![MissionToDoMsg {
                    id: format!("{}-todo", m.mission_id),
                    todo_type: m.objective_type,
                    label,
                    order: 0,
                    progress: m.progress,
                    goal_count: m.goal_count,
                    tooltip: String::new(),
                    destination: None,
                }],
                reward: Some(rew),
                started_at: if m.state == QUEST_STATE_WIP {
                    Some(m.started_at)
                } else {
                    None
                },
                time_limit: Some(1800),
            }
        })
        .collect();

    MissionInfosMsg {
        missions,
        mission_activates_at: BTreeMap::new(),
        recommend_fail_reasons: BTreeMap::new(),
        shuffle_count: 1,
        shuffle_at: None,
    }
}

pub fn accept_mission(state: &ServerState, entity_id: &str, mission_id: &str, region_id: &str) -> bool {
    let _ = build_mission_infos_msg(state, entity_id, region_id);
    let now = ServerState::now_unix_secs();
    let rows = state.db.list_player_missions(entity_id).unwrap_or_default();
    if let Some(mut rec) = rows.into_iter().find(|m| m.mission_id == mission_id) {
        rec.state = QUEST_STATE_WIP;
        rec.started_at = now;
        let _ = state.db.upsert_player_mission(&rec);
        return true;
    }
    false
}

pub fn shuffle_missions(state: &ServerState, entity_id: &str, region_id: &str, faction_type: i32) {
    let _ = build_mission_infos_msg(state, entity_id, region_id);
    let now = ServerState::now_unix_secs();
    let rows = state.db.list_player_missions(entity_id).unwrap_or_default();
    for mut rec in rows {
        if rec.region_id != region_id {
            continue;
        }
        if rec.state == QUEST_STATE_FINISHED
            || (rec.state == QUEST_STATE_NOT_ACTIVATED && rec.faction_type == faction_type)
        {
            rec.progress = 0;
            rec.state = QUEST_STATE_NOT_ACTIVATED;
            rec.started_at = now;
            let _ = state.db.upsert_player_mission(&rec);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn advance_missions(
    state: &ServerState,
    entity_id: &str,
    region_id: &str,
    objective_type: i32,
    _target_key: &str,
    sender: Option<&mpsc::Sender<Vec<u8>>>,
    next_seq: &AtomicU32,
    now: f64,
) {
    let (updated, completed) = state
        .db
        .advance_wip_missions_atomic(
            entity_id,
            objective_type,
            QUEST_STATE_WIP,
            QUEST_STATE_FINISHED,
        )
        .unwrap_or((false, Vec::new()));
    for (mid, fac) in completed {
        let _ = state.db.add_faction_points(entity_id, fac, 25, now);
        let _ = state.db.add_pioneer_points(entity_id, 120);
        if let Ok(bal) = state.db.credit_t_stone(entity_id, 250) {
            if let Some(s) = sender {
                let r_piece = state.db.get_r_piece(entity_id).unwrap_or(0);
                if let Ok(packed) = (durango_wire::WalletUpdatedMsg {
                    entity_id: entity_id.to_string(),
                    t_stone: bal,
                    r_piece,
                })
                .pack()
                {
                    if let Ok(f) = encode_frame(
                        now,
                        next_seq.fetch_add(1, Ordering::Relaxed),
                        0,
                        TC_WALLET_UPDATED,
                        &packed,
                    ) {
                        let _ = s.try_send(f);
                    }
                }
            }
        }
        if let Some(s) = sender {
            Box::pin(crate::tcp::award_xp(
                state,
                s,
                next_seq,
                entity_id,
                120,
                Some((durango_wire::SKILL_CAT_SURVIVAL, 120)),
            ))
            .await;
            if let Ok(packed) = (MissionCompletedEffectMsg {
                effect_type: 0,
                mission_id: mid,
                faction_type: fac,
            })
            .pack()
            {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_MISSION_COMPLETED_EFFECT,
                    &packed,
                ) {
                    let _ = s.try_send(f);
                }
            }
            if let Ok(packed) = build_factions_msg(state, entity_id).pack() {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_FACTIONS,
                    &packed,
                ) {
                    let _ = s.try_send(f);
                }
            }
        }
        let rows = state.db.list_player_quests(entity_id).unwrap_or_default();
        if rows.iter().any(|q| q.quest_id == "story_level_16" && q.state == QUEST_STATE_WIP) {
            let _ = Box::pin(on_event(
                state,
                entity_id,
                sender,
                next_seq,
                QuestEvent::MissionCompleted { faction_type: fac },
            ))
            .await;
        }
    }
    if updated {
        if let Some(s) = sender {
            if let Ok(packed) = build_mission_infos_msg(state, entity_id, region_id).pack() {
                if let Ok(f) = encode_frame(
                    now,
                    next_seq.fetch_add(1, Ordering::Relaxed),
                    0,
                    TC_MISSION_INFOS,
                    &packed,
                ) {
                    let _ = s.try_send(f);
                }
            }
        }
    }
}
