use std::io::{self, Write};
use std::path::{Path, PathBuf};

use durango_server::datapack::DataPack;
use durango_server::start_server;
use durango_server::state::{
    normalize_canonical_region, ServerConfig, ServerRole, MAX_COMMUNITY_MAX_PLAYERS,
    MIN_COMMUNITY_MAX_PLAYERS, SERVER_VERSION,
};

enum CliAction {
    RunServer(Option<ServerRole>),
    ValidateDatapack(PathBuf),
    EstimateCapacity,
    SetupWizard,
    Help,
}

fn parse_cli_args() -> Result<CliAction, String> {
    let mut args = std::env::args().skip(1);
    let Some(arg) = args.next() else {
        return Ok(CliAction::RunServer(None));
    };
    if arg == "--help" || arg == "-h" {
        return Ok(CliAction::Help);
    }
    #[cfg(feature = "ca")]
    if arg == "--ca-only" {
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::RunServer(Some(ServerRole::CaOnly)));
    }
    #[cfg(not(feature = "ca"))]
    if arg == "--ca-only" {
        return Err("this Community Server build was compiled without CA support".to_string());
    }
    if arg == "--server-only" {
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::RunServer(Some(ServerRole::GameServerOnly)));
    }
    if arg == "--estimate-capacity" {
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::EstimateCapacity);
    }
    if arg == "--setup" {
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::SetupWizard);
    }
    if arg == "--validate-datapack" {
        let dir = args
            .next()
            .ok_or_else(|| "--validate-datapack requires a <dir> argument".to_string())?;
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::ValidateDatapack(PathBuf::from(dir)));
    }
    if let Some(dir) = arg.strip_prefix("--validate-datapack=") {
        if dir.is_empty() {
            return Err("--validate-datapack= requires a non-empty <dir>".to_string());
        }
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::ValidateDatapack(PathBuf::from(dir)));
    }
    Err(format!("unknown argument: {arg}"))
}

struct CapacityEstimate {
    cpu_cores: usize,
    total_ram_mb: u64,
    avail_ram_mb: u64,
    cpu_limit: usize,
    ram_limit: usize,
    egress_limit_1tb: usize,
    recommended_max_players: usize,
}

fn detect_host_capacity(monthly_egress_tb: f64, avg_hours_per_day: f64) -> CapacityEstimate {
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);

    let mut total_ram_mb: u64 = 2048;
    let mut avail_ram_mb: u64 = 1024;
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()) {
                    total_ram_mb = kb / 1024;
                }
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()) {
                    avail_ram_mb = kb / 1024;
                }
            }
        }
    }

    // Reserve 25% of cores (min 0.4) for OS / co-hosted services; ~1.5% vCPU per active player
    let usable_cores = (cpu_cores as f64 * 0.75).max(0.5);
    let cpu_limit = (usable_cores * 55.0).round() as usize;

    // Reserve 256 MB safety headroom for OS/spikes; ~6 MB RAM per concurrent player + cached island chunks
    let usable_ram_mb = avail_ram_mb.saturating_sub(256);
    let ram_limit = ((usable_ram_mb as f64) / 6.0).floor().max(1.0) as usize;

    // ~35 MB/player-hour egress average; 1 TB = 1_000_000 MB
    let monthly_mb = (monthly_egress_tb.max(0.1)) * 1_000_000.0;
    let player_hours_per_month = monthly_mb / 35.0;
    let avg_concurrent_24h = player_hours_per_month / 720.0;
    // Peak concurrency is ~24 / avg_hours_per_day * avg_concurrent (capped at 3x)
    let peak_multiplier = (24.0 / avg_hours_per_day.clamp(2.0, 24.0)).min(3.0);
    let egress_limit = (avg_concurrent_24h * peak_multiplier).floor().max(1.0) as usize;

    let raw_rec = cpu_limit.min(ram_limit).min(egress_limit);
    // Round down to nearest 5 for clean display, clamp to CA bounds
    let rounded = if raw_rec >= 10 { (raw_rec / 5) * 5 } else { raw_rec };
    let recommended_max_players = rounded.clamp(MIN_COMMUNITY_MAX_PLAYERS, MAX_COMMUNITY_MAX_PLAYERS);

    CapacityEstimate {
        cpu_cores,
        total_ram_mb,
        avail_ram_mb,
        cpu_limit,
        ram_limit,
        egress_limit_1tb: egress_limit,
        recommended_max_players,
    }
}

fn print_capacity_report(est: &CapacityEstimate, monthly_egress_tb: f64) {
    println!("=== Durango-CE v{SERVER_VERSION} Host Capacity Estimate ===");
    println!("  CPU cores detected : {} vCPU  -> ~{} players max", est.cpu_cores, est.cpu_limit);
    println!(
        "  RAM detected       : {} MB total ({} MB available) -> ~{} players max",
        est.total_ram_mb, est.avail_ram_mb, est.ram_limit
    );
    println!(
        "  Egress ({:.1} TB/mo)  : ~35 MB/player-hr -> ~{} peak concurrent players",
        monthly_egress_tb, est.egress_limit_1tb
    );
    println!(
        "  Recommended cap    : DURANGO_MAX_PLAYERS={} (CA allowed range: {}..={})",
        est.recommended_max_players, MIN_COMMUNITY_MAX_PLAYERS, MAX_COMMUNITY_MAX_PLAYERS
    );
}

fn prompt_line(label: &str, default: &str) -> String {
    print!("{label} [{default}]: ");
    let _ = io::stdout().flush();
    let mut buf = String::new();
    if io::stdin().read_line(&mut buf).is_ok() {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    default.to_string()
}

fn run_setup_wizard() -> i32 {
    println!("=== Durango-CE Community Server Setup (v{SERVER_VERSION}) ===");
    let egress_str = prompt_line("Monthly egress budget in TB (e.g. 1.0, 2.0)", "1.0");
    let egress_tb = egress_str.parse::<f64>().unwrap_or(1.0).clamp(0.1, 100.0);
    let est = detect_host_capacity(egress_tb, 4.0);
    println!();
    print_capacity_report(&est, egress_tb);
    println!();

    let server_name = prompt_line("Server display name", "Durango-CE Community Server");
    let region = loop {
        let raw = prompt_line("Region ('Global' or ISO 3166-1 Alpha-2 code, e.g. ID, KR, TH, US)", "Global");
        if let Some(canon) = normalize_canonical_region(&raw) {
            break canon.to_string();
        }
        println!("  Invalid region '{raw}'. Use 'Global' or an official ISO 3166-1 Alpha-2 code (https://www.iban.com/country-codes).");
    };
    let public_host = prompt_line("Public IP or domain (for TCP game connections)", "127.0.0.1");
    let http_port = prompt_line("HTTP Gateway port", "8190");
    let tcp_port = prompt_line("TCP Game Server port", "8191");
    let max_players = loop {
        let raw = prompt_line(
            &format!("Max players ({MIN_COMMUNITY_MAX_PLAYERS}..={MAX_COMMUNITY_MAX_PLAYERS})"),
            &est.recommended_max_players.to_string(),
        );
        if let Ok(n) = raw.parse::<usize>() {
            if (MIN_COMMUNITY_MAX_PLAYERS..=MAX_COMMUNITY_MAX_PLAYERS).contains(&n) {
                break n;
            }
        }
        println!(
            "  Please enter a number between {MIN_COMMUNITY_MAX_PLAYERS} and {MAX_COMMUNITY_MAX_PLAYERS}."
        );
    };
    let directory_url = prompt_line(
        "Official CA Directory URL (blank for standalone)",
        "https://api.durango-ce.com",
    );
    let join_pw = prompt_line("Optional Join Password (leave blank for open)", "");
    let out_path = prompt_line("Output env file path", "durango-ce.env");

    let mut content = format!(
        "# Generated by durango-server --setup (Durango-CE v{SERVER_VERSION})\n\
         RUST_LOG=info\n\
         DURANGO_HTTP_ADDR=0.0.0.0:{http_port}\n\
         DURANGO_TCP_ADDR=0.0.0.0:{tcp_port}\n\
         DURANGO_PUBLIC_HOST={public_host}\n\
         DURANGO_SERVER_NAME={server_name}\n\
         DURANGO_REGION={region}\n\
         DURANGO_MAX_PLAYERS={max_players}\n\
         DURANGO_DB_PATH=./state/durango.db\n"
    );
    if !directory_url.is_empty() {
        content.push_str(&format!("DURANGO_DIRECTORY_URL={directory_url}\n"));
    }
    if !join_pw.is_empty() {
        content.push_str(&format!("DURANGO_JOIN_PASSWORD={join_pw}\n"));
    }
    match std::fs::write(&out_path, content) {
        Ok(()) => {
            println!("\nWrote CA-compliant configuration to {out_path}");
            println!("Start your server with: set -a && source {out_path} && set +a && durango-server --server-only");
            0
        }
        Err(e) => {
            eprintln!("Failed to write {out_path}: {e}");
            1
        }
    }
}

fn validate_datapack_cli(dir: &Path) -> i32 {
    match DataPack::load(dir).and_then(|pack| pack.validate().map(|rep| (pack, rep))) {
        Ok((pack, rep)) => {
            println!(
                "VALID datapack: pack_id={} version={} schema_version={} verified_sha256={} assets_json={} terrain_zips={} locale_mo={} root={}",
                rep.pack_id,
                rep.version,
                rep.schema_version,
                rep.verified_files,
                rep.assets_json_files,
                rep.terrain_zip_files,
                rep.locale_mo_files,
                pack.root_dir.display()
            );
            0
        }
        Err(err) => {
            eprintln!("INVALID datapack ({}): {err}", dir.display());
            1
        }
    }
}

fn discover_dir(env_var: &str, candidates: &[&str]) -> Option<PathBuf> {
    if let Ok(v) = std::env::var(env_var) {
        let p = PathBuf::from(v);
        if p.is_dir() {
            return Some(p);
        }
    }
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn parse_rust_log_level() -> tracing::Level {
    let raw = std::env::var("RUST_LOG").unwrap_or_default();
    for token in raw.split(',').rev() {
        let level_str = token.rsplit('=').next().unwrap_or(token).trim();
        if level_str.eq_ignore_ascii_case("trace") {
            return tracing::Level::TRACE;
        } else if level_str.eq_ignore_ascii_case("debug") {
            return tracing::Level::DEBUG;
        } else if level_str.eq_ignore_ascii_case("info") {
            return tracing::Level::INFO;
        } else if level_str.eq_ignore_ascii_case("warn") || level_str.eq_ignore_ascii_case("warning") {
            return tracing::Level::WARN;
        } else if level_str.eq_ignore_ascii_case("error") || level_str.eq_ignore_ascii_case("off") {
            return tracing::Level::ERROR;
        }
    }
    tracing::Level::INFO
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("received SIGINT; flushing live player state...");
            }
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                tracing::info!("received SIGTERM; flushing live player state...");
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("received Ctrl-C; flushing live player state...");
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let cli_role_override = match parse_cli_args() {
        Ok(CliAction::Help) => {
            println!(
                "durango-server v{SERVER_VERSION} [OPTIONS]\n\nOPTIONS:\n  --ca-only                   Run dedicated Durango CA & Trusted Server Directory only (no TCP game server)\n  --server-only               Run playable Durango Game Server only (no CA endpoints)\n  --setup                     Interactive Community Server setup wizard (generates CA-compliant durango-ce.env)\n  --estimate-capacity         Inspect host CPU/RAM/egress and print recommended DURANGO_MAX_PLAYERS\n  --validate-datapack <dir>   Validate datapack.json manifest, paths, and SHA-256 digests\n  -h, --help                  Show this help message"
            );
            return Ok(());
        }
        Ok(CliAction::EstimateCapacity) => {
            let est = detect_host_capacity(1.0, 4.0);
            print_capacity_report(&est, 1.0);
            return Ok(());
        }
        Ok(CliAction::SetupWizard) => {
            std::process::exit(run_setup_wizard());
        }
        Ok(CliAction::ValidateDatapack(dir)) => {
            std::process::exit(validate_datapack_cli(&dir));
        }
        Ok(CliAction::RunServer(role_opt)) => role_opt,
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(2);
        }
    };

    tracing_subscriber::fmt()
        .with_max_level(parse_rust_log_level())
        .init();

    let mut cfg = ServerConfig::default();
    if let Ok(v) = std::env::var("DURANGO_ROLE") {
        if let Some(parsed) = ServerRole::parse_str(&v) {
            cfg.role = parsed;
        }
    }
    if let Some(cli_role) = cli_role_override {
        cfg.role = cli_role;
    }
    if let Ok(v) = std::env::var("DURANGO_HTTP_ADDR") {
        cfg.http_bind = v;
    }
    if let Ok(v) = std::env::var("DURANGO_TCP_ADDR") {
        cfg.tcp_bind = v;
    }
    if let Ok(v) = std::env::var("DURANGO_PUBLIC_HOST") {
        cfg.public_host = v;
    }
    if let Ok(v) = std::env::var("DURANGO_SERVER_NAME") {
        if !v.trim().is_empty() {
            cfg.server_name = v.trim().to_string();
        }
    }
    if let Ok(v) = std::env::var("DURANGO_SERVER_MODE") {
        if !v.trim().is_empty() {
            cfg.server_mode = v.trim().to_string();
        }
    }
    if let Ok(v) = std::env::var("DURANGO_REGION") {
        if !v.trim().is_empty() {
            cfg.region_tag = v.trim().to_string();
        }
    }
    if let Ok(v) = std::env::var("DURANGO_MAX_PLAYERS") {
        if let Ok(n) = v.trim().parse::<usize>() {
            cfg.max_players = n.clamp(1, 5000);
        }
    }
    if let Ok(v) = std::env::var("DURANGO_DIRECTORY_SECRET") {
        let trimmed = v.trim().to_string();
        if !trimmed.is_empty() {
            cfg.directory_secret = Some(trimmed);
        }
    }
    if let Ok(v) = std::env::var("DURANGO_ATTESTATION_KEY") {
        let trimmed = v.trim().to_string();
        if !trimmed.is_empty() {
            cfg.attestation_key = Some(trimmed);
        }
    }
    let explicit_dir_url = std::env::var("DURANGO_DIRECTORY_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());
    let ca_base_url = std::env::var("DURANGO_CA_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| durango_server::OFFICIAL_CA_BASE_URL.to_string());
    if cfg.role == ServerRole::GameServerOnly {
        let dir_target = explicit_dir_url.unwrap_or_else(|| ca_base_url.clone());
        cfg.upstream_servers_urls = vec![format!("{dir_target}/servers.json")];
        cfg.directory_url = Some(dir_target);
    } else if cfg.role != ServerRole::CaOnly && cfg.public_host.trim() != durango_server::OFFICIAL_CA_HOST {
        let dir_target = explicit_dir_url.unwrap_or_else(|| ca_base_url.clone());
        cfg.upstream_servers_urls = vec![format!("{dir_target}/servers.json")];
        if cfg.directory_secret.is_some() || cfg.attestation_key.is_some() {
            cfg.directory_url = Some(dir_target);
        }
    }
    if let Ok(v) = std::env::var("DURANGO_CA_ALLOWLIST_FILE") {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            cfg.ca_allowlist_path = Some(PathBuf::from(trimmed));
        }
    }
    if let Ok(v) = std::env::var("DURANGO_CA_REQUIRE_ATTESTATION") {
        let t = v.trim().to_ascii_lowercase();
        cfg.ca_require_attestation = matches!(t.as_str(), "1" | "true" | "yes");
    }
    if let Ok(v) = std::env::var("DURANGO_CA_AUTO_APPROVE_ATTESTED") {
        let t = v.trim().to_ascii_lowercase();
        cfg.ca_auto_approve_attested = matches!(t.as_str(), "1" | "true" | "yes");
    }
    if let Ok(v) = std::env::var("DURANGO_CA_REQUIRE_APPROVAL") {
        let t = v.trim().to_ascii_lowercase();
        cfg.ca_require_approval = matches!(t.as_str(), "1" | "true" | "yes");
    }
    if let Ok(v) = std::env::var("DURANGO_CA_OFFICIAL_GATEWAYS") {
        cfg.ca_official_gateways = v
            .split(',')
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Ok(v) = std::env::var("DURANGO_JOIN_PASSWORD") {
        let trimmed = v.trim().to_string();
        if !trimmed.is_empty() {
            cfg.join_password = Some(trimmed);
        }
    }
    if let Ok(v) = std::env::var("DURANGO_ADMIN_TOKEN") {
        let trimmed = v.trim().to_string();
        if !trimmed.is_empty() {
            cfg.admin_token = Some(trimmed);
        }
    }
    if let Ok(v) = std::env::var("DURANGO_ADMIN_KEYS") {
        cfg.admin_keys = v
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
    }
    if let Ok(v) = std::env::var("DURANGO_NOTICE") {
        cfg.notice_text = v;
    }
    if let Ok(v) = std::env::var("DURANGO_MAX_BOTS") {
        if let Ok(n) = v.trim().parse::<usize>() {
            cfg.max_bots = n.clamp(0, 64);
        }
    }
    if let Ok(v) = std::env::var("DURANGO_BOT_HIBERNATE") {
        let t = v.trim().to_ascii_lowercase();
        cfg.bot_hibernate = !matches!(t.as_str(), "0" | "false" | "no");
    }
    cfg.auto_respawn_bots = std::env::var("DURANGO_BOT_AUTO_RESPAWN")
        .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no"))
        .unwrap_or(true);
    let active_pack = match DataPack::load_from_env() {
        Ok(Some(pack)) => {
            let report = pack.validate().map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("DURANGO_DATA_PACK_DIR validation failed: {e}"),
                )
            })?;
            tracing::info!(
                pack_id = %report.pack_id,
                version = %report.version,
                schema_version = report.schema_version,
                verified_sha256 = report.verified_files,
                assets_json = report.assets_json_files,
                terrain_zips = report.terrain_zip_files,
                locale_mo = report.locale_mo_files,
                "validated DURANGO_DATA_PACK_DIR"
            );
            Some(pack)
        }
        Ok(None) => None,
        Err(err) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("DURANGO_DATA_PACK_DIR load failed: {err}"),
            )
            .into());
        }
    };

    let explicit_assets = std::env::var("DURANGO_ASSETS_DIR")
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir());
    let explicit_terrains = std::env::var("DURANGO_TERRAINS_DIR")
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir());

    cfg.assets_dir = explicit_assets
        .or_else(|| active_pack.as_ref().and_then(DataPack::assets_dir))
        .or_else(|| {
            discover_dir(
                "DURANGO_ASSETS_DIR",
                &[
                    ".work/data/assets",
                    "_backup_2026-11-19/workspace-artifacts/build/server/data/assets",
                ],
            )
        });
    cfg.terrains_dir = explicit_terrains
        .or_else(|| active_pack.as_ref().and_then(DataPack::terrains_dir))
        .or_else(|| {
            discover_dir(
                "DURANGO_TERRAINS_DIR",
                &[
                    ".work/data/terrains",
                    "_backup_2026-11-19/workspace-artifacts/build/server/data/terrains",
                ],
            )
        });
    cfg.db_path = Some(
        std::env::var("DURANGO_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(".work/durango.db")),
    );

    let running = start_server(cfg.clone()).await?;
    running.state.ensure_system_market_listings();
    tracing::info!(
        http = %running.http_addr,
        tcp = %running.tcp_addr,
        assets = ?cfg.assets_dir,
        terrains = ?cfg.terrains_dir,
        db = ?cfg.db_path,
        "Durango-CE Rust Server ready (HTTP Gateway + TCP Game Server + SQLite)"
    );

    wait_for_shutdown_signal().await;
    let flushed = running.state.flush_all_live_clients().await;
    tracing::info!(flushed, "flushed connected players; shutting down Durango-CE Rust Server...");
    running.abort();
    Ok(())
}
