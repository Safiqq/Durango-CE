use std::path::{Path, PathBuf};

use durango_server::datapack::DataPack;
use durango_server::start_server;
use durango_server::state::{ServerConfig, ServerRole};

enum CliAction {
    RunServer(Option<ServerRole>),
    ValidateDatapack(PathBuf),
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
    if arg == "--ca-only" {
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::RunServer(Some(ServerRole::CaOnly)));
    }
    if arg == "--server-only" {
        if let Some(extra) = args.next() {
            return Err(format!("unexpected argument: {extra}"));
        }
        return Ok(CliAction::RunServer(Some(ServerRole::GameServerOnly)));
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
                "durango-server [OPTIONS]\n\nOPTIONS:\n  --ca-only                   Run dedicated Durango CA & Trusted Server Directory only (no TCP game server)\n  --server-only               Run playable Durango Game Server only (no CA endpoints)\n  --validate-datapack <dir>   Validate datapack.json manifest, paths, and SHA-256 digests\n  -h, --help                  Show this help message"
            );
            return Ok(());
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
    let ca_base_url = std::env::var("DURANGO_CA_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| durango_server::OFFICIAL_CA_BASE_URL.to_string());
    if cfg.role != ServerRole::CaOnly && cfg.public_host.trim() != durango_server::OFFICIAL_CA_HOST {
        cfg.upstream_servers_urls = vec![format!("{ca_base_url}/servers.json")];
        if cfg.directory_secret.is_some() || cfg.attestation_key.is_some() {
            cfg.directory_url = Some(ca_base_url);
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
