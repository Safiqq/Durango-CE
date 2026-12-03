# Durango: Community Edition

Survive, craft, tame dinosaurs, and build clans solo in your own local world or on verified Community Servers. Step back into an uncharted prehistoric archipelago — available for Windows, Linux, and Android.

- **Official Website**: https://durango-ce.com
- **Survival Encyclopedia (Wiki)**: https://durango-ce.com/wiki
- **Official Downloads**: https://durango-ce.com/#downloads
- **GitHub Releases**: https://github.com/Safiqq/Durango-CE/releases/latest

---

## Quick Start: Play Now

Download the latest release for your platform from **[the official website](https://durango-ce.com/#downloads)** or **[GitHub Releases](https://github.com/Safiqq/Durango-CE/releases/latest)**:

| Platform | Package | How to Launch |
|---|---|---|
| **Windows (64-bit)** | `Durango-CE-Windows-x64.zip` | Extract the archive and run `Play Durango.bat` (or `Durango.exe`) |
| **Linux (64-bit)** | `Durango-CE-Linux-x64.tar.gz` | Extract (`tar -xzf Durango-CE-Linux-x64.tar.gz`) and run `./Durango.sh` |
| **Android (ARM64)** | `Durango-CE-Android-arm64.apk` | Install the APK directly on Android 8.0+ |

- **Local Worlds (Windows & Linux)**: Play solo or offline with a local server running automatically on your machine.
- **Community Servers (Windows, Linux & Android)**: Open the lobby to browse and join verified Community Servers via the Official Authority (`https://api.durango-ce.com/servers.json`).

---

## Host a Community Server

Anyone can host a persistent world for their clan or community on Linux (or any platform with Rust installed).

### 1. Build `durango-server` and `durango-setup`
```bash
git clone https://github.com/Safiqq/Durango-CE.git
cd Durango-CE
cargo build --release --bin durango-server --bin durango-setup
```

### 2. Configure & Launch
Run the interactive setup wizard:
```bash
./target/release/durango-setup
```
Or estimate your host's player capacity and start directly (default ports: HTTP Gateway `8190`, TCP Game Server `8191`):
```bash
./target/release/durango-server --estimate-capacity
./target/release/durango-server --server-only
```

### 3. Manage & Monitor
While `durango-server` is running:
- **Admin & Statistics Console**: `http://<your-host>:8190/admin` (protected by `DURANGO_ADMIN_TOKEN`)
- **Prometheus Metrics**: `http://<your-host>:8190/metrics`
- **Server Status**: `http://<your-host>:8190/status`

See [`docs/OPERATIONS.md`](docs/OPERATIONS.md) for all environment variables, registering with the Official Authority (`https://api.durango-ce.com`), backups, and hosting tips.

---

## Project Structure

| Component | Path | Description |
|---|---|---|
| **Game Server** | [`crates/durango-server`](crates/durango-server/src/lib.rs) | HTTP Gateway (`:8190`), TCP Game Server (`:8191`), SQLite persistence, `DataPack` loader, `/admin` dashboard, `/metrics`, and `durango-setup` |
| **Wire Protocol** | [`crates/durango-wire`](crates/durango-wire/src/lib.rs) | Binary framing and MessagePack/Snappy wire codecs |
| **AI Survivors** | [`crates/durango-bot`](crates/durango-bot/src/lib.rs) | Autonomous AI survivor bots (`Gatherer`, `Hunter`, `Builder`, `Explorer`, `Crafter`) with A* pathfinding |
| **Documentation** | [`docs/OPERATIONS.md`](docs/OPERATIONS.md) | Community server hosting & administration runbook |

---

## Documentation

- [`CHANGELOG.md`](CHANGELOG.md) — Release notes
- [`docs/OPERATIONS.md`](docs/OPERATIONS.md) — Community server hosting, ports, environment variables, `/admin`, `/metrics`, and backups
