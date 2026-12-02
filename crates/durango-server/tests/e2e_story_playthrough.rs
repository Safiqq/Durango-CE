use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use durango_bot::{
    create_fresh_character, BotCharacterConfig, BotClient, OpenGrid,
};
use durango_server::quests::vertical_slice_quest_ids;
use durango_server::start_server;
use durango_server::state::{ServerConfig, KNOWN_REGION_TEMPLATES};
use durango_wire::{
    PointOfInterestMsg, EQUIP_SLOT_1, POI_WARPHOLE, QUEST_STATE_FINISHED,
};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn http_call(
    http_addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    admin_token: Option<&str>,
    body: Option<&Value>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(http_addr).await.expect("connect http");
    let body_bytes = body
        .map(|v| serde_json::to_vec(v).unwrap())
        .unwrap_or_default();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {http_addr}\r\nAccept: application/json, text/plain\r\nConnection: close\r\n"
    );
    if let Some(tok) = admin_token {
        req.push_str(&format!("X-Admin-Token: {tok}\r\n"));
    }
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", body_bytes.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).await.unwrap();
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..sep]);
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    let body_slice = &raw[sep + 4..];
    let text = String::from_utf8_lossy(body_slice).into_owned();
    (status, text)
}

fn pick_unequipped_material(client: &BotClient) -> Option<String> {
    client
        .world
        .inventory
        .iter()
        .find(|it| {
            !client.world.equipments.values().any(|eq| eq.id == it.id)
                && !it.prototype.starts_with("clothes_")
        })
        .map(|it| it.id.clone())
}

async fn level_up_via_crafting(client: &mut BotClient, target_level: i32) {
    let mut i = 0usize;
    while client.world.level < target_level && i < 1400 {
        i += 1;
        // Gather occasionally too and dump overflow so inventory stays well below 200
        if client.world.inventory.len() > 140 {
            let rm_ids: Vec<String> = client
                .world
                .inventory
                .iter()
                .filter(|it| {
                    !client.world.equipments.values().any(|eq| eq.id == it.id)
                        && it.prototype != "clothes_engineer"
                })
                .skip(2)
                .take(80)
                .map(|it| it.id.clone())
                .collect();
            if !rm_ids.is_empty() {
                let _ = client.dump_items(rm_ids).await;
            }
        }
        let Some(mat_id) = pick_unequipped_material(client) else {
            break;
        };
        let mats = BTreeMap::from([("material".to_string(), vec![mat_id])]);
        let ok = client.craft("stone_knife", mats, None).await.unwrap_or(false);
        if !ok {
            break;
        }
        let _ = client.drain_for(Duration::from_millis(2)).await;
    }
}

async fn claim_all_finished_unrewarded(
    srv: &durango_server::RunningServer,
    client: &mut BotClient,
    eid: &str,
) {
    let rows = srv.state.db.list_player_quests(eid).unwrap_or_default();
    for q in rows {
        if q.state == QUEST_STATE_FINISHED && !q.rewarded {
            let _ = client.claim_quest_reward(&q.quest_id).await;
        }
    }
}

#[tokio::test]
async fn full_story_vertical_slice_playthrough_no_seeding() {
    // 0. If full .work/data/assets is present locally, verify Static Quest Solvability against real JSON + terrains too!
    let real_assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.work/data/assets");
    if real_assets.is_dir() {
        let real_cat = durango_server::catalog::GameCatalog::load(Some(&real_assets));
        let rep = real_cat
            .validate_story_solvability(KNOWN_REGION_TEMPLATES)
            .expect("full .work/data/assets must pass static quest solvability");
        assert_eq!(rep.checked_quests, 48);
    }

    let cfg = ServerConfig {
        http_bind: "127.0.0.1:0".into(),
        tcp_bind: "127.0.0.1:0".into(),
        collect_delay_ms: 1,
        craft_delay_ms: 1,
        build_delay_ms: 1,
        wildlife_wander_interval_ms: None,
        bot_hibernate: false,
        auto_respawn_bots: false,
        ..Default::default()
    };
    let srv = start_server(cfg).await.expect("start_server");
    let sol = srv
        .state
        .catalog
        .validate_story_solvability(KNOWN_REGION_TEMPLATES)
        .expect("synthetic catalog must validate all 48 slice quests");
    assert_eq!(sol.checked_quests, 48);

    // 1. Fresh unseeded character created authentically via HTTP -> TCP
    let gw = format!("http://{}", srv.http_addr);
    let sess = create_fresh_character(
        &gw,
        &BotCharacterConfig {
            display_name: "StoryTester".into(),
            owner_secret: "e2e-story-secret-01".into(),
            gender: "female".into(),
            job: 4,
            starter_outfit: 4,
            model_info: "{}".into(),
            join_password: None,
        },
    )
    .await
    .expect("create_fresh_character");
    let eid = sess.entity_id.clone();

    let mut client = BotClient::connect_and_ready(&sess)
        .await
        .expect("connect_and_ready");
    assert_eq!(client.world.level, 1);
    assert_eq!(client.world.region_id, "tamed-grassland-lv10-01");

    // Ancora prologue quests auto-reconciled finished cleanly
    client.refresh_quests("story").await.unwrap();
    assert_eq!(client.world.quest_state("story_custom_event_meet_k"), Some(QUEST_STATE_FINISHED));
    assert_eq!(client.world.quest_state("story_enter_safehouse"), Some(QUEST_STATE_FINISHED));

    let grid = OpenGrid { width: 256, height: 256 };

    // 2. Track 1 (Onboarding PlayGuide)
    client.unmount_balloon().await.unwrap();
    let touched = client.touch_tile(64, 71, 16048).await.unwrap();
    if let Some(gen) = touched.collectible.generators.first() {
        assert!(client.collect(&touched.collectible.entity_id, 64, 71, &gen.id, gen.level.max(1), "").await.unwrap());
    }
    let mat1 = pick_unequipped_material(&client).expect("gathered material before crafting stone_knife");
    assert!(
        client
            .craft(
                "stone_knife",
                BTreeMap::from([("material".to_string(), vec![mat1])]),
                None
            )
            .await
            .unwrap()
    );
    // Craft a second unequipped stone_knife so equipping the first still leaves material for crafting Lv.60
    if let Some(knife_id) = client.world.find_item("stone_knife").map(|i| i.id.clone()) {
        client.equip_item("main", EQUIP_SLOT_1, &knife_id).await.unwrap();
    }
    let t2 = client.touch_tile(65, 71, 16048).await.unwrap();
    if let Some(gen) = t2.collectible.generators.first() {
        let _ = client.collect(&t2.collectible.entity_id, 65, 71, &gen.id, gen.level.max(1), "").await;
    }
    client.declare_estate(16, 17).await.unwrap();
    let tent_id = client.occupy_build_complete("tent", 66, 72, 2, 2, "").await.unwrap();
    client.set_as_home(&tent_id, 66, 72).await.unwrap();
    client.rest_on(&tent_id, 66, 72).await.unwrap();
    client.cancel_action().await.unwrap();

    // Find Harbor dock (7001) and sail to Unstable Savanna Lv.15
    let (dock_id, dock_tile) = client
        .world
        .artifacts
        .values()
        .find(|a| a.entity_type == 7001)
        .map(|a| (a.entity_id.clone(), (a.tile_x, a.tile_y)))
        .expect("harbor dock on tamed island");
    client
        .travel_by_archipelago("unstable-savanna-lv15-01", &dock_id, dock_tile)
        .await
        .unwrap();
    assert_eq!(client.world.region_id, "unstable-savanna-lv15-01");

    // Explore Communication Center (POI_WARPHOLE)
    client
        .explore_poi(&PointOfInterestMsg {
            tile_x: 120,
            tile_y: 120,
            poi_type: POI_WARPHOLE,
            icon: Some("poi_warphole".into()),
            title: Some("Communication Center".into()),
            entity_type: Some(9450),
            is_explored: true,
        })
        .await
        .unwrap();

    // 3. Track 2 (`story` quests): Faction + Missions + Advisor + Leveling + Island Milestones
    client.refresh_factions().await.unwrap();
    client.activate_faction(0).await.unwrap();
    client.refresh_missions().await.unwrap();
    if let Some(m_id) = client
        .world
        .missions
        .iter()
        .find(|m| m.id.contains("gather"))
        .or_else(|| client.world.missions.first())
        .map(|m| m.id.clone())
    {
        client.accept_mission(&dock_id, 120, 120, &m_id).await.unwrap();
    }
    // Complete active gather mission (3 gathers on Unstable Savanna) to earn faction points (>=100)
    for g_idx in 0..3 {
        let t = client.touch_tile(64 + g_idx, 71, 16048).await.unwrap();
        if let Some(gen) = t.collectible.generators.first() {
            let collected = client
                .collect(&t.collectible.entity_id, 64 + g_idx, 71, &gen.id, gen.level.max(1), "")
                .await
                .unwrap();
            assert!(
                collected,
                "gather mission collect {g_idx} failed; last abort: {:?}",
                client.world.abort_messages.last()
            );
        }
    }

    // Claim Advisor reward cleanly
    client.refresh_advisors().await.unwrap();
    client.claim_advisor_reward("combat_basic_1").await.unwrap();

    // Level up naturally through crafting to Lv.60 cleanly via protocol (with inventory room kept tidy)
    // Wait: remove craft limit worry by clearing excess crafted items above 120 slots via DB? NO — keep strictly no-seeding via real crafting/hunting! Check crafting cap: MAX_INVENTORY is 200; Wait: does server enforce inventory cap on craft? Let's check!
    level_up_via_crafting(&mut client, 60).await;
    assert!(
        client.world.level >= 60,
        "expected unseeded crafting progression to reach Lv.60, got {}",
        client.world.level
    );

    // Traverse remaining Track 2 milestone islands
    for reg in [
        "unstable-snow-lv20-01",
        "unstable-tundra-lv30-01",
        "urban-temperate-lv40-01",
        "unstable-snow-lv50-01",
        "unstable-tundra-lv55-01",
        "unstable-swamp-lv60-01",
    ] {
        client.travel_to_stable_region(reg).await.unwrap();
        assert_eq!(client.world.region_id, reg);
    }

    // Return home for K Contact Radio + Tech Support
    client.return_to_home().await.unwrap();
    assert_eq!(client.world.region_id, "tamed-grassland-lv10-01");
    let k_radio = client
        .world
        .artifacts
        .values()
        .find(|a| a.entity_type == 6352)
        .cloned()
        .expect("K Contact Radio (6352) on home island");
    client.touch_entity(&k_radio.entity_id, k_radio.tile_x, k_radio.tile_y).await.unwrap();
    client.send_custom_quest_event("tech_support").await.unwrap();

    // Verify all 23 Track 2 `story` quests finished cleanly!
    claim_all_finished_unrewarded(&srv, &mut client, &eid).await;

    // 4. Track 3 Vertical Slice (`sunset`: mainstory_start + Ch.1 1..6 + Ch.2 1..18)
    // Talk to K on home island -> mainstory_chapter1_1
    client.touch_entity(&k_radio.entity_id, k_radio.tile_x, k_radio.tile_y).await.unwrap();
    claim_all_finished_unrewarded(&srv, &mut client, &eid).await;

    // Sail to unstable-tropical-story-ch1 -> mainstory_chapter1_2
    let (dock_id, dock_tile) = client
        .world
        .artifacts
        .values()
        .find(|a| a.entity_type == 7001)
        .map(|a| (a.entity_id.clone(), (a.tile_x, a.tile_y)))
        .unwrap();
    client
        .travel_by_archipelago("unstable-tropical-story-ch1", &dock_id, dock_tile)
        .await
        .unwrap();
    assert_eq!(client.world.region_id, "unstable-tropical-story-ch1");

    // Discover 1st White-Furred Smilodon (2138) -> mainstory_chapter1_3
    let smilodon_ids: Vec<String> = client
        .world
        .animals
        .values()
        .filter(|a| a.entity_type == 2138 && a.is_alive)
        .map(|a| a.entity_id.clone())
        .collect();
    assert!(
        smilodon_ids.len() >= 10,
        "expected >=10 White-Furred Smilodons on story ch1, got {}",
        smilodon_ids.len()
    );
    client.discover_animal(&smilodon_ids[0]).await.unwrap();

    // Hunt 10 White-Furred Smilodons -> mainstory_chapter1_4
    let mut kills = 0usize;
    for sid in smilodon_ids.iter().take(12) {
        if kills >= 10 {
            break;
        }
        if client.hunt_animal(&grid, sid, kills as u64 + 7).await.unwrap_or(false) {
            kills += 1;
        }
        if client.world.life < 60.0 {
            let (tx, ty) = client.tile_of_self(&grid);
            let _ = client.rest_on("ground", tx, ty).await;
            let _ = client.drain_for(Duration::from_millis(60)).await;
            let _ = client.cancel_action().await;
        }
    }
    assert!(kills >= 10, "expected >=10 Smilodon kills, got {kills}");

    // Interact with 3 Fallen Survivors (11226..=11228) -> mainstory_chapter1_5
    let mut survivors: Vec<_> = client
        .world
        .artifacts
        .values()
        .filter(|a| matches!(a.entity_type, 11226 | 11227 | 11228))
        .cloned()
        .collect();
    survivors.sort_by(|a, b| a.entity_id.cmp(&b.entity_id));
    assert_eq!(survivors.len(), 3, "expected 3 Fallen Survivors on story ch1");
    for s in survivors {
        client.walk_to(&grid, (f32::from(s.tile_x) * 200.0, f32::from(s.tile_y) * 200.0), 1, 0.05).await.unwrap();
        client.touch_entity(&s.entity_id, s.tile_x, s.tile_y).await.unwrap();
    }

    // Gather once on story ch1 -> mainstory_chapter1_6
    client
        .walk_to(&grid, (64.0 * 200.0, 71.0 * 200.0), 42, 0.05)
        .await
        .unwrap();
    let tg = client.touch_tile(64, 71, 16048).await.unwrap();
    if let Some(gen) = tg.collectible.generators.first() {
        let collected = client
            .collect(&tg.collectible.entity_id, 64, 71, &gen.id, gen.level.max(1), "")
            .await
            .unwrap();
        assert!(
            collected,
            "story ch1 gather failed; last abort: {:?}",
            client.world.abort_messages.last()
        );
    }
    client.refresh_quests("sunset").await.unwrap();
    assert_eq!(
        client.world.quest_state("mainstory_chapter1_6"),
        Some(QUEST_STATE_FINISHED),
        "mainstory_chapter1_6 should finish before return_to_home"
    );

    // Return home -> mainstory_chapter2_1, then talk to K twice -> chapter2_2 & chapter2_3
    client.return_to_home().await.unwrap();
    assert_eq!(client.world.region_id, "tamed-grassland-lv10-01");
    let k_radio = client
        .world
        .artifacts
        .values()
        .find(|a| a.entity_type == 6352)
        .cloned()
        .unwrap();
    client.touch_entity(&k_radio.entity_id, k_radio.tile_x, k_radio.tile_y).await.unwrap();
    client.touch_entity(&k_radio.entity_id, k_radio.tile_x, k_radio.tile_y).await.unwrap();

    // Travel to Tropical Lv.25 -> chapter2_4, gather 5 times -> Ostrich memos 0..=4 -> chapter2_5 & chapter2_6
    client.travel_to_stable_region("unstable-tropical-lv25-01").await.unwrap();
    for g_idx in 0..5u16 {
        let t = client.touch_tile(64 + g_idx, 71, 16048).await.unwrap();
        if let Some(gen) = t.collectible.generators.first() {
            assert!(
                client
                    .collect(&t.collectible.entity_id, 64 + g_idx, 71, &gen.id, gen.level.max(1), "")
                    .await
                    .unwrap()
            );
        }
    }

    // Travel to Desert Lv.35 -> chapter2_7, gather 8 times -> Broker memos 5..=12 -> chapter2_8..10
    client.travel_to_stable_region("unstable-desert-lv35-01").await.unwrap();
    for g_idx in 0..8u16 {
        let t = client.touch_tile(64 + g_idx, 71, 16048).await.unwrap();
        if let Some(gen) = t.collectible.generators.first() {
            assert!(
                client
                    .collect(&t.collectible.entity_id, 64 + g_idx, 71, &gen.id, gen.level.max(1), "")
                    .await
                    .unwrap()
            );
        }
    }
    client.refresh_memos().await.unwrap();
    assert!(
        client.world.memo_count(durango_wire::MEMO_TYPE_COLLECT) >= 13,
        "expected >=13 story memos (0..=12), got {}",
        client.world.memo_count(durango_wire::MEMO_TYPE_COLLECT)
    );

    // Activate Warp Accelerators (6282) across the 6 biomes in exact order (chapter2_11..16)
    for biome_region in [
        "unstable-desert-lv35-01",
        "unstable-tundra-lv30-01",
        "unstable-tropical-lv25-01",
        "unstable-snow-lv50-01",
        "unstable-swamp-lv60-01",
        "unstable-volcanic-lv60-01",
    ] {
        if client.world.region_id != biome_region {
            client.travel_to_stable_region(biome_region).await.unwrap();
        }
        let wa = client
            .world
            .artifacts
            .values()
            .find(|a| a.entity_type == 6282)
            .cloned()
            .unwrap_or_else(|| panic!("expected Warp Accelerator (6282) in {biome_region}"));
        client.touch_entity(&wa.entity_id, wa.tile_x, wa.tile_y).await.unwrap();
    }

    // Trigger Resource Inducer on Volcanic (chapter2_17) and Return Home (chapter2_18)
    client.send_custom_quest_event("resource_inducer").await.unwrap();
    client.return_to_home().await.unwrap();

    // Claim all remaining rewards and verify EVERY ONE of the 48 vertical-slice quests finished cleanly!
    claim_all_finished_unrewarded(&srv, &mut client, &eid).await;

    let all_ids: Vec<String> = vertical_slice_quest_ids()
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let states = client.refresh_quest_states(all_ids).await.unwrap();
    for &qid in vertical_slice_quest_ids() {
        assert_eq!(
            states.get(qid).copied(),
            Some(QUEST_STATE_FINISHED),
            "quest '{qid}' did not reach QUEST_STATE_FINISHED"
        );
    }

    let db_quests = srv.state.db.list_player_quests(&eid).unwrap();
    for &qid in vertical_slice_quest_ids() {
        let rec = db_quests
            .iter()
            .find(|r| r.quest_id == qid)
            .unwrap_or_else(|| panic!("missing quest row for {qid}"));
        assert_eq!(rec.state, QUEST_STATE_FINISHED);
        assert!(rec.rewarded, "quest '{qid}' was not claimed/rewarded");
    }
    assert_eq!(client.world.move_reject_count, 0, "expected 0 move rejections during playthrough");

    drop(client);
    srv.abort();
}

#[tokio::test]
async fn bot_lifecycle_persistence_spawn_despawn_respawn_and_concurrency() {
    let tok = "e2e-bot-admin-tok";
    let cfg = ServerConfig {
        http_bind: "127.0.0.1:0".into(),
        tcp_bind: "127.0.0.1:0".into(),
        admin_token: Some(tok.into()),
        collect_delay_ms: 10,
        craft_delay_ms: 10,
        build_delay_ms: 10,
        wildlife_wander_interval_ms: None,
        max_bots: 12,
        bot_hibernate: false,
        auto_respawn_bots: false,
        ..Default::default()
    };
    let srv = start_server(cfg).await.expect("start_server");
    srv.state.bot_manager.set_pace_multiplier(0.06);

    // 1. Spawn new bot via HTTP API with explicit character creation options
    let (st, body) = http_call(
        srv.http_addr,
        "POST",
        "/admin/bots/spawn",
        Some(tok),
        Some(&serde_json::json!({
            "name": "ScoutOne",
            "archetype": "Gatherer",
            "gender": "female",
            "job": 5,
            "starter_outfit": 5
        })),
    )
    .await;
    assert_eq!(st, 200, "spawn bot response: {body}");
    let spawned: Value = serde_json::from_str(&body).unwrap();
    let bot_id = spawned["bot"]["bot_id"].as_str().unwrap().to_string();
    let entity_id = spawned["bot"]["entity_id"].as_str().unwrap().to_string();
    assert_eq!(spawned["bot"]["display_name"], "[Bot] ScoutOne");
    assert_eq!(spawned["bot"]["gender"], "female");
    assert_eq!(spawned["bot"]["job"], 5);
    assert_eq!(spawned["bot"]["online"], true);
    assert!(srv.state.db.list_bot_entity_ids().unwrap().contains(&entity_id));

    // Let bot act autonomously briefly
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(srv.state.live_clients.read().await.contains_key(&entity_id));

    // 2. Despawn bot -> offline, character & profile persisted in SQLite
    let (st_d, body_d) = http_call(
        srv.http_addr,
        "POST",
        &format!("/admin/bots/{bot_id}/despawn"),
        Some(tok),
        None,
    )
    .await;
    assert_eq!(st_d, 200, "despawn failed: {body_d}");
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(!srv.state.live_clients.read().await.contains_key(&entity_id));
    assert!(srv.state.db.get_by_entity_id(&entity_id).unwrap().is_some());

    // 3. Respawn exact same persisted bot -> preserves entity_id
    let (st_r, body_r) = http_call(
        srv.http_addr,
        "POST",
        &format!("/admin/bots/{bot_id}/respawn"),
        Some(tok),
        None,
    )
    .await;
    assert_eq!(st_r, 200, "respawn failed: {body_r}");
    let resp_v: Value = serde_json::from_str(&body_r).unwrap();
    assert_eq!(resp_v["bot"]["entity_id"], entity_id);
    assert_eq!(resp_v["bot"]["online"], true);
    assert!(srv.state.live_clients.read().await.contains_key(&entity_id));

    // 4. Spawn 7 more bots across archetypes (8 concurrent bots) & verify /metrics
    let archetypes = ["Hunter", "Builder", "Explorer", "Crafter", "Gatherer", "Hunter", "Builder"];
    let mut all_bot_ids = vec![bot_id];
    for (idx, arch) in archetypes.iter().enumerate() {
        let (sc, b) = http_call(
            srv.http_addr,
            "POST",
            "/admin/bots/spawn",
            Some(tok),
            Some(&serde_json::json!({
                "name": format!("Squad{idx}"),
                "archetype": arch
            })),
        )
        .await;
        assert_eq!(sc, 200, "spawn squad bot {idx} failed: {b}");
        let v: Value = serde_json::from_str(&b).unwrap();
        all_bot_ids.push(v["bot"]["bot_id"].as_str().unwrap().to_string());
    }

    tokio::time::sleep(Duration::from_millis(700)).await;
    let (st_m, metrics_text) = http_call(srv.http_addr, "GET", "/metrics", Some(tok), None).await;
    assert_eq!(st_m, 200);
    assert!(
        metrics_text.contains("durango_players_online_by_kind{kind=\"bot\"} 8"),
        "expected 8 online bots in /metrics, got:\n{metrics_text}"
    );
    assert!(
        metrics_text.contains("durango_bots_persisted_total 8"),
        "expected 8 persisted bots in /metrics"
    );

    for bid in all_bot_ids {
        let (sc, _) = http_call(
            srv.http_addr,
            "POST",
            &format!("/admin/bots/{bid}/despawn"),
            Some(tok),
            None,
        )
        .await;
        assert_eq!(sc, 200);
    }

    srv.abort();
}
