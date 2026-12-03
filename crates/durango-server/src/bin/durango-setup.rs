//! Standalone Desktop Setup & Capacity Estimator (`durango-setup`)
//!
//! Launches a self-contained local web wizard (automatically opening the system browser)
//! so server hosts can estimate hardware/egress player capacity and generate a CA-compliant
//! `durango-ce.env` without touching CLI flags. Pass `--cli` for headless terminal mode.

use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::{Json, Router};
use durango_server::state::{
    normalize_canonical_region, ISO_3166_ALPHA2, MAX_COMMUNITY_MAX_PLAYERS,
    MIN_COMMUNITY_MAX_PLAYERS, SERVER_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

#[derive(Debug, Clone, Serialize)]
struct HostStats {
    server_version: String,
    cpu_cores: usize,
    total_ram_mb: u64,
    avail_ram_mb: u64,
    regions: Vec<String>,
    min_players: usize,
    max_players_cap: usize,
}

#[derive(Debug, Clone, Serialize)]
struct CapacityResult {
    cpu_limit: usize,
    ram_limit: usize,
    egress_limit: usize,
    recommended_max_players: usize,
    bottleneck: String,
}

#[derive(Debug, Deserialize)]
struct EstimateReq {
    egress_tb: f64,
    avg_hours_per_day: Option<f64>,
    reserved_ram_mb: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct GenerateEnvReq {
    role: String,
    server_name: String,
    region: String,
    public_host: String,
    http_port: u16,
    tcp_port: u16,
    max_players: usize,
    directory_url: String,
    join_password: String,
    output_path: String,
}

fn read_host_stats() -> HostStats {
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    let mut total_ram_mb: u64 = 2048;
    let mut avail_ram_mb: u64 = 1024;
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok())
                {
                    total_ram_mb = kb / 1024;
                }
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok())
                {
                    avail_ram_mb = kb / 1024;
                }
            }
        }
    }
    let mut regions = vec!["Global".to_string()];
    regions.extend(ISO_3166_ALPHA2.iter().map(|s| (*s).to_string()));
    HostStats {
        server_version: SERVER_VERSION.to_string(),
        cpu_cores,
        total_ram_mb,
        avail_ram_mb,
        regions,
        min_players: MIN_COMMUNITY_MAX_PLAYERS,
        max_players_cap: MAX_COMMUNITY_MAX_PLAYERS,
    }
}

fn compute_capacity(
    host: &HostStats,
    egress_tb: f64,
    avg_hours_per_day: f64,
    reserved_ram_mb: u64,
) -> CapacityResult {
    let usable_cores = (host.cpu_cores as f64 * 0.75).max(0.5);
    let cpu_limit = (usable_cores * 55.0).round() as usize;

    let usable_ram = host.avail_ram_mb.saturating_sub(reserved_ram_mb.max(256));
    let ram_limit = ((usable_ram as f64) / 6.0).floor().max(1.0) as usize;

    let monthly_mb = egress_tb.clamp(0.1, 200.0) * 1_000_000.0;
    let player_hours = monthly_mb / 35.0;
    let avg_concurrent = player_hours / 720.0;
    let peak_mult = (24.0 / avg_hours_per_day.clamp(1.5, 24.0)).min(3.0);
    let egress_limit = (avg_concurrent * peak_mult).floor().max(1.0) as usize;

    let raw = cpu_limit.min(ram_limit).min(egress_limit);
    let bottleneck = if raw == ram_limit {
        "RAM".to_string()
    } else if raw == cpu_limit {
        "CPU".to_string()
    } else {
        "Monthly Egress".to_string()
    };
    let rounded = if raw >= 10 { (raw / 5) * 5 } else { raw };
    let recommended_max_players = rounded.clamp(MIN_COMMUNITY_MAX_PLAYERS, MAX_COMMUNITY_MAX_PLAYERS);

    CapacityResult {
        cpu_limit,
        ram_limit,
        egress_limit,
        recommended_max_players,
        bottleneck,
    }
}

const SETUP_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Durango-CE Server Setup</title>
<style>
  :root{--bg:#0d1117;--card:#161b22;--bd:#30363d;--tx:#e6edf3;--mut:#8b949e;--acc:#3fb950;--blue:#58a6ff;--warn:#d29922}
  body{margin:0;font-family:system-ui,-apple-system,sans-serif;background:var(--bg);color:var(--tx);padding:24px}
  .wrap{max-width:780px;margin:0 auto}
  h1{margin:0 0 6px;font-size:24px}
  .sub{color:var(--mut);margin-bottom:20px;font-size:14px}
  .card{background:var(--card);border:1px solid var(--bd);border-radius:10px;padding:18px;margin-bottom:16px}
  .grid{display:grid;grid-template-columns:1fr 1fr;gap:12px}
  label{display:block;font-size:12px;color:var(--mut);margin-bottom:4px}
  input,select{width:100%;box-sizing:border-box;background:#0d1117;color:var(--tx);border:1px solid var(--bd);border-radius:6px;padding:8px 10px;font-size:14px}
  .stats{display:grid;grid-template-columns:repeat(4,1fr);gap:10px;margin-top:12px}
  .stat{background:#0d1117;border:1px solid var(--bd);border-radius:8px;padding:10px;text-align:center}
  .stat .v{font-size:20px;font-weight:700;color:var(--acc)}
  .stat .k{font-size:11px;color:var(--mut);margin-top:2px}
  button{background:var(--acc);color:#061209;border:0;border-radius:8px;padding:10px 18px;font-weight:700;font-size:14px;cursor:pointer}
  button:hover{filter:brightness(1.1)}
  pre{background:#0d1117;border:1px solid var(--bd);border-radius:8px;padding:12px;overflow:auto;font-size:12px;color:#a5d6ff}
  .ok{color:var(--acc);font-weight:600;margin-left:12px}
</style>
</head>
<body>
<div class="wrap">
  <h1>Durango-CE Desktop Server Setup</h1>
  <div class="sub" id="sub">Detecting host hardware & CA consistency rules...</div>

  <div class="card">
    <strong>1. Host Capacity Estimator</strong>
    <div class="grid" style="margin-top:10px">
      <div><label>Monthly Egress Budget (TB)</label><input id="egress" type="number" step="0.5" min="0.1" value="1.0" oninput="recalc()"></div>
      <div><label>Reserved RAM for OS / Other Apps (MB)</label><input id="resram" type="number" step="64" min="256" value="256" oninput="recalc()"></div>
    </div>
    <div class="stats">
      <div class="stat"><div class="v" id="sCpu">-</div><div class="k">CPU Max Players</div></div>
      <div class="stat"><div class="v" id="sRam">-</div><div class="k">RAM Max Players</div></div>
      <div class="stat"><div class="v" id="sEgr">-</div><div class="k">Egress Peak Cap</div></div>
      <div class="stat"><div class="v" id="sRec" style="color:var(--blue)">-</div><div class="k">Recommended Cap</div></div>
    </div>
    <div id="bn" style="font-size:12px;color:var(--warn);margin-top:8px"></div>
  </div>

  <div class="card">
    <strong>2. CA-Compliant Server Configuration</strong>
    <div class="grid" style="margin-top:10px">
      <div>
        <label>Server Role (CA and Community Server are always separate)</label>
        <select id="role" onchange="onRoleChange()">
          <option value="server-only">Community Game Server (--server-only)</option>
          <option value="ca-only">Official CA Directory (--ca-only)</option>
        </select>
      </div>
      <div><label>Server Display Name</label><input id="name" value="Durango-CE Community Server"></div>
      <div>
        <label>Region ('Global' or ISO 3166-1 Alpha-2, e.g. ID, KR, TH, SG, US)</label>
        <input id="region" list="isoRegions" value="Global" placeholder="Global or 2-letter ISO code">
        <datalist id="isoRegions">
          <option value="Global">Global</option>
          <option value="ID">Indonesia (ID)</option>
          <option value="KR">South Korea (KR)</option>
          <option value="TH">Thailand (TH)</option>
          <option value="SG">Singapore (SG)</option>
          <option value="MY">Malaysia (MY)</option>
          <option value="PH">Philippines (PH)</option>
          <option value="VN">Vietnam (VN)</option>
          <option value="JP">Japan (JP)</option>
          <option value="US">United States (US)</option>
          <option value="GB">United Kingdom (GB)</option>
          <option value="DE">Germany (DE)</option>
          <option value="FR">France (FR)</option>
          <option value="BR">Brazil (BR)</option>
          <option value="AU">Australia (AU)</option>
        </datalist>
      </div>
      <div><label>Max Players (CA bounds: 1..500)</label><input id="maxp" type="number" min="1" max="500" value="50"></div>
      <div><label>Public IP or Domain (for TCP game socket)</label><input id="pubhost" value="127.0.0.1"></div>
      <div><label>Official CA URL</label><input id="dirurl" value="https://api.durango-ce.com"></div>
      <div><label>HTTP Gateway Port</label><input id="http_port" type="number" value="8192"></div>
      <div><label>TCP Game Port</label><input id="tcp_port" type="number" value="8193"></div>
      <div><label>Optional Join Password</label><input id="jpw" type="password" placeholder="Leave blank for open"></div>
      <div><label>Output File Path</label><input id="outpath" value="durango-ce.env"></div>
    </div>
    <div style="margin-top:16px">
      <button onclick="saveEnv()">Generate durango-ce.env</button>
      <span id="msg" class="ok"></span>
    </div>
    <pre id="preview" style="display:none;margin-top:12px"></pre>
  </div>
</div>
<script>
const $=id=>document.getElementById(id);
let host=null;
async function init(){
  host=await (await fetch('/api/host')).json();
  $('sub').textContent=`Durango-CE v${host.server_version} · Detected ${host.cpu_cores} vCPU, ${host.total_ram_mb} MB RAM (${host.avail_ram_mb} MB available)`;
  await recalc();
}
async function recalc(){
  const r=await (await fetch('/api/estimate',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({egress_tb:parseFloat($('egress').value)||1.0,reserved_ram_mb:parseInt($('resram').value)||256})})).json();
  $('sCpu').textContent=r.cpu_limit;
  $('sRam').textContent=r.ram_limit;
  $('sEgr').textContent=r.egress_limit;
  $('sRec').textContent=r.recommended_max_players;
  $('maxp').value=r.recommended_max_players;
  $('bn').textContent=`Primary bottleneck on this host: ${r.bottleneck}`;
}
function onRoleChange(){
  if($('role').value==='ca-only'){
    $('http_port').value='8190';
    $('outpath').value='durango-ce-ca.env';
  }else{
    $('http_port').value='8192';
    $('tcp_port').value='8193';
    $('outpath').value='durango-ce.env';
  }
}
async function saveEnv(){
  const body={
    role:$('role').value,server_name:$('name').value,region:$('region').value,
    public_host:$('pubhost').value,http_port:parseInt($('http_port').value)||8192,
    tcp_port:parseInt($('tcp_port').value)||8193,max_players:parseInt($('maxp').value)||50,
    directory_url:$('dirurl').value,join_password:$('jpw').value,output_path:$('outpath').value
  };
  const r=await (await fetch('/api/generate',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(body)})).json();
  if(r.ok){
    $('msg').textContent=`Saved ${r.path}!`;
    $('preview').style.display='block';
    $('preview').textContent=r.content;
  }else{
    $('msg').textContent=`Error: ${r.error}`;
  }
}
init();
</script>
</body>
</html>"#;

fn open_browser(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
}

fn run_cli_mode(host: &HostStats) {
    let est = compute_capacity(host, 1.0, 4.0, 256);
    println!("=== Durango-CE v{} Setup & Capacity Estimator ===", host.server_version);
    println!(
        "  Host: {} vCPU, {} MB RAM ({} MB avail)",
        host.cpu_cores, host.total_ram_mb, host.avail_ram_mb
    );
    println!(
        "  Limits: CPU ~{}, RAM ~{}, Egress(1TB/mo) ~{} -> Recommended DURANGO_MAX_PLAYERS={} (bottleneck: {})",
        est.cpu_limit, est.ram_limit, est.egress_limit, est.recommended_max_players, est.bottleneck
    );
    print!("Press Enter to exit...");
    let _ = io::stdout().flush();
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = Arc::new(read_host_stats());
    if args.iter().any(|a| a == "--cli" || a == "--estimate") {
        run_cli_mode(&host);
        return;
    }

    let app = Router::new()
        .route("/", get(|| async { Html(SETUP_HTML) }))
        .route(
            "/api/host",
            get(|State(h): State<Arc<HostStats>>| async move { Json((*h).clone()) }),
        )
        .route(
            "/api/estimate",
            post(
                |State(h): State<Arc<HostStats>>, Json(req): Json<EstimateReq>| async move {
                    Json(compute_capacity(
                        &h,
                        req.egress_tb,
                        req.avg_hours_per_day.unwrap_or(4.0),
                        req.reserved_ram_mb.unwrap_or(256),
                    ))
                },
            ),
        )
        .route(
            "/api/generate",
            post(|Json(req): Json<GenerateEnvReq>| async move {
                let Some(region) = normalize_canonical_region(&req.region) else {
                    return Json(serde_json::json!({
                        "ok": false,
                        "error": format!("Invalid region '{}'. Use 'Global' or an official ISO 3166-1 Alpha-2 country code (e.g. ID, KR, TH, US).", req.region)
                    }))
                    .into_response();
                };
                let max_p = req
                    .max_players
                    .clamp(MIN_COMMUNITY_MAX_PLAYERS, MAX_COMMUNITY_MAX_PLAYERS);
                let out = PathBuf::from(req.output_path.trim());
                let mut content = format!(
                    "# Generated by durango-setup (Durango-CE v{SERVER_VERSION})\n\
                     RUST_LOG=info\n\
                     DURANGO_HTTP_ADDR=0.0.0.0:{}\n",
                    req.http_port
                );
                if req.role == "ca-only" {
                    content.push_str(
                        "DURANGO_DB_PATH=./state/ca.db\n\
                         DURANGO_CA_AUTO_APPROVE_ATTESTED=true\n",
                    );
                } else {
                    content.push_str(&format!(
                        "DURANGO_TCP_ADDR=0.0.0.0:{}\n\
                         DURANGO_PUBLIC_HOST={}\n\
                         DURANGO_SERVER_NAME={}\n\
                         DURANGO_REGION={region}\n\
                         DURANGO_MAX_PLAYERS={max_p}\n\
                         DURANGO_DB_PATH=./state/durango.db\n",
                        req.tcp_port,
                        req.public_host.trim(),
                        req.server_name.trim(),
                    ));
                    if !req.directory_url.trim().is_empty() {
                        content.push_str(&format!(
                            "DURANGO_DIRECTORY_URL={}\n",
                            req.directory_url.trim()
                        ));
                    }
                    if !req.join_password.trim().is_empty() {
                        content.push_str(&format!(
                            "DURANGO_JOIN_PASSWORD={}\n",
                            req.join_password.trim()
                        ));
                    }
                }
                match std::fs::write(&out, &content) {
                    Ok(()) => Json(serde_json::json!({
                        "ok": true,
                        "path": out.display().to_string(),
                        "content": content
                    }))
                    .into_response(),
                    Err(e) => Json(serde_json::json!({
                        "ok": false,
                        "error": e.to_string()
                    }))
                    .into_response(),
                }
            }),
        )
        .with_state(host);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local setup port");
    let addr: SocketAddr = listener.local_addr().expect("local addr");
    let url = format!("http://{addr}");
    println!("Durango-CE Desktop Setup running at {url} (Ctrl+C to close)");
    open_browser(&url);
    axum::serve(listener, app).await.expect("serve setup UI");
}
