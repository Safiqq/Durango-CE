#!/usr/bin/env python3
"""
Prepare the Durango-CE client in gitignored `.work/client/` without ever
extracting `DurangoLauncher.exe`.

Once `.work/client/` exists (with `Assembly-CSharp.dll.upstream` cached), this
script has zero dependency on `Durango-OffServer-Client-v3.3.6.zip`.

When bootstrapping `.work/client/` for the first time (or with `--force`), it
prefers an already-extracted client directory (via `--source-dir`,
`DURANGO_CLIENT_SOURCE_DIR`, `~/.local/share/durango-ce/client`, or a sibling
`*/.work/client`) and only falls back to a zip archive (`--zip`,
`DURANGO_CLIENT_ZIP`, or `release/Durango-OffServer-Client-v3.3.6.zip`) if no
extracted client directory is available.

Usage:
    python3 scripts/setup-client.py [--force] [--mod-only] [--source-dir DIR] [--zip PATH]
"""
import argparse
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path
from typing import Optional

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
WORK_DIR = REPO_ROOT / ".work"
CLIENT_DIR = WORK_DIR / "client"
SANITIZER = REPO_ROOT / "scripts" / "client" / "sanitize_client.py"
DEFAULT_ZIP_NAME = "Durango-OffServer-Client-v3.3.6.zip"

SKIP_NAMES = {"DurangoLauncher.exe"}
SKIP_COPY_TOP_LEVEL = {"home", "offserver.servers.cache.json"}
SKIP_COPY_SUFFIXES = {".modded", ".hooked", ".sanitized", ".log"}


def _xdg_data_dir() -> Path:
    xdg = os.environ.get("XDG_DATA_HOME")
    if xdg:
        return Path(xdg) / "durango-ce"
    return Path.home() / ".local" / "share" / "durango-ce"


def find_source_client_dir(explicit_dir: Optional[str] = None) -> Optional[Path]:
    candidates: list[Path] = []
    if explicit_dir:
        candidates.append(Path(explicit_dir).expanduser())
    env_dir = os.environ.get("DURANGO_CLIENT_SOURCE_DIR")
    if env_dir:
        candidates.append(Path(env_dir).expanduser())

    candidates.append(_xdg_data_dir() / "client")
    # Check sibling workspaces (e.g., ../Durango-CE/.work/client)
    parent = REPO_ROOT.parent
    if parent.exists():
        for sibling in sorted(parent.iterdir()):
            if sibling.is_dir() and sibling.resolve() != REPO_ROOT.resolve():
                candidates.append(sibling / ".work" / "client")

    client_resolved = CLIENT_DIR.resolve()
    for cand in candidates:
        if not cand.exists() or not cand.is_dir():
            continue
        if cand.resolve() == client_resolved:
            continue
        if (cand / "DurangoV2.exe").exists():
            return cand
    return None


def find_release_zip(explicit_zip: Optional[str] = None) -> Optional[Path]:
    candidates: list[Path] = []
    if explicit_zip:
        candidates.append(Path(explicit_zip).expanduser())
    env_zip = os.environ.get("DURANGO_CLIENT_ZIP")
    if env_zip:
        candidates.append(Path(env_zip).expanduser())

    candidates.extend([
        REPO_ROOT / "release" / DEFAULT_ZIP_NAME,
        _xdg_data_dir() / DEFAULT_ZIP_NAME,
    ])
    parent = REPO_ROOT.parent
    if parent.exists():
        for sibling in sorted(parent.iterdir()):
            if sibling.is_dir() and sibling.resolve() != REPO_ROOT.resolve():
                candidates.append(sibling / "release" / DEFAULT_ZIP_NAME)

    for cand in candidates:
        if cand.is_file():
            return cand
    return None


def ensure_wine_fonts() -> None:
    if not sys.platform.startswith("linux"):
        return
    prefix = Path(os.environ.get("WINEPREFIX", str(Path.home() / ".wine")))
    wine_fonts = prefix / "drive_c" / "windows" / "Fonts"
    if not wine_fonts.parent.exists():
        return
    wine_fonts.mkdir(parents=True, exist_ok=True)
    candidates = [
        ("arial.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        ("arialbd.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
    ]
    for dst_name, src_path in candidates:
        src = Path(src_path)
        dst = wine_fonts / dst_name
        if src.exists():
            if dst.is_symlink() or dst.exists():
                dst.unlink()
            dst.symlink_to(src)


def _copy_client_dir(src_dir: Path, dst_dir: Path) -> None:
    print(f"[setup] Copying client files from {src_dir} -> {dst_dir}...")
    copied = 0
    skipped = 0
    for root, dirs, files in os.walk(src_dir):
        rel_root = Path(root).relative_to(src_dir)
        # Filter skipped top-level directories
        dirs[:] = [
            d for d in dirs
            if d not in SKIP_NAMES and not (rel_root == Path(".") and d in SKIP_COPY_TOP_LEVEL)
        ]
        target_dir = dst_dir / rel_root
        target_dir.mkdir(parents=True, exist_ok=True)
        for fname in files:
            if fname in SKIP_NAMES:
                skipped += 1
                continue
            if rel_root == Path(".") and fname in SKIP_COPY_TOP_LEVEL:
                skipped += 1
                continue
            if any(fname.endswith(sfx) for sfx in SKIP_COPY_SUFFIXES):
                skipped += 1
                continue
            src_file = Path(root) / fname
            dst_file = target_dir / fname
            shutil.copy2(src_file, dst_file)
            copied += 1
    print(f"[setup] Copied {copied} client files ({skipped} transient/excluded files skipped).")


def extract_client(force: bool, source_dir: Optional[str] = None, zip_path: Optional[str] = None) -> None:
    exe_path = CLIENT_DIR / "DurangoV2.exe"
    if exe_path.exists() and not force:
        print(f"[setup] Existing client found at {CLIENT_DIR} (pass --force to refresh).")
        return

    src_dir = find_source_client_dir(source_dir) if not zip_path else None
    archive = find_release_zip(zip_path) if src_dir is None else None

    if src_dir is None and archive is None:
        raise SystemExit(
            "[error] No local client directory or archive found.\n"
            "  Provide an existing client directory via --source-dir / DURANGO_CLIENT_SOURCE_DIR\n"
            "  (or place one at ~/.local/share/durango-ce/client), or pass --zip / DURANGO_CLIENT_ZIP."
        )

    if CLIENT_DIR.exists():
        shutil.rmtree(CLIENT_DIR)
    CLIENT_DIR.mkdir(parents=True, exist_ok=True)

    if src_dir is not None:
        _copy_client_dir(src_dir, CLIENT_DIR)
        return

    assert archive is not None
    print(f"[setup] Extracting {archive} -> {CLIENT_DIR} (skipping {sorted(SKIP_NAMES)})...")
    extracted = 0
    skipped = 0
    client_root = CLIENT_DIR.resolve()
    with zipfile.ZipFile(archive, "r") as zf:
        for info in zf.infolist():
            name = info.filename
            if name.startswith("Durango-OffServer/"):
                rel = name[len("Durango-OffServer/"):]
            else:
                rel = name
            if not rel:
                continue
            rel_path = Path(rel)
            parts = rel_path.parts
            if rel_path.is_absolute() or ".." in parts or any(p in SKIP_NAMES for p in parts):
                skipped += 1
                continue
            target = (CLIENT_DIR / rel_path).resolve()
            if target != client_root and client_root not in target.parents:
                skipped += 1
                continue
            if info.is_dir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with zf.open(info, "r") as src, open(target, "wb") as dst:
                    shutil.copyfileobj(src, dst)
                extracted += 1
    # Cache clean base Assembly-CSharp.dll immediately so the zip is never needed again.
    dll = CLIENT_DIR / "DurangoV2_Data" / "Managed" / "Assembly-CSharp.dll"
    orig = dll.with_suffix(".dll.upstream")
    if dll.exists() and not orig.exists():
        shutil.copy2(dll, orig)
    print(f"[setup] Extracted {extracted} files ({skipped} skipped).")


def ensure_upstream_assembly(source_dir: Optional[str] = None, zip_path: Optional[str] = None) -> Path:
    dll = CLIENT_DIR / "DurangoV2_Data" / "Managed" / "Assembly-CSharp.dll"
    orig = dll.with_suffix(".dll.upstream")
    if orig.exists():
        return orig

    src_dir = find_source_client_dir(source_dir)
    if src_dir is not None:
        cand = src_dir / "DurangoV2_Data" / "Managed" / "Assembly-CSharp.dll.upstream"
        if cand.exists():
            orig.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(cand, orig)
            print(f"[setup] Copied base Assembly-CSharp.dll -> {orig.name}")
            return orig

    archive = find_release_zip(zip_path)
    if archive is not None:
        with zipfile.ZipFile(archive, "r") as zf:
            for info in zf.infolist():
                if info.filename.endswith("DurangoV2_Data/Managed/Assembly-CSharp.dll"):
                    orig.parent.mkdir(parents=True, exist_ok=True)
                    with zf.open(info, "r") as src, open(orig, "wb") as dst:
                        shutil.copyfileobj(src, dst)
                    print(f"[setup] Cached base Assembly-CSharp.dll -> {orig.name}")
                    return orig

    if dll.exists():
        shutil.copy2(dll, orig)
        print(f"[setup] Cached existing Assembly-CSharp.dll -> {orig.name}")
        return orig
    raise SystemExit("[error] Could not locate base Assembly-CSharp.dll")


def build_and_hook_client_mod(base_dll: Path, hooked_dll: Path) -> Path:
    import json

    csproj = REPO_ROOT / "client-mod" / "DurangoCE.ClientMod.csproj"
    if not csproj.exists():
        return base_dll
    dotnet_bin = shutil.which("dotnet") or str(Path.home() / ".dotnet" / "dotnet")
    if not Path(dotnet_bin).exists():
        print("[setup] dotnet SDK not found — skipping optional DurangoCE.ClientMod build.")
        return base_dll

    managed_dir = CLIENT_DIR / "DurangoV2_Data" / "Managed"
    obj_dir = WORK_DIR / "build" / "client-mod-obj"
    print("[setup] Building cleanroom DurangoCE.ClientMod.dll...")
    subprocess.run(
        [
            dotnet_bin,
            "build",
            str(csproj),
            "-c",
            "Release",
            "--nologo",
            "-v",
            "minimal",
            f"-p:ManagedDir={managed_dir}",
            f"-p:BaseIntermediateOutputPath={obj_dir}/",
        ],
        check=True,
    )

    sa_path = CLIENT_DIR / "DurangoV2_Data" / "ScriptingAssemblies.json"
    if sa_path.exists():
        sa = json.loads(sa_path.read_text(encoding="utf-8"))
        mod_name = "DurangoCE.ClientMod.dll"
        if mod_name not in sa.get("names", []):
            sa["names"].append(mod_name)
            sa["types"].append(16)
            sa_path.write_text(json.dumps(sa, separators=(",", ":")), encoding="utf-8")
            print(f"[setup] Registered {mod_name} in {sa_path.name}")

    cecil_candidates = [
        *Path.home().glob(".nuget/packages/microsoft.net.illink.tasks/*/tools/net9.0/Mono.Cecil.dll"),
        *Path.home().glob(".dotnet/tools/.store/ilspycmd/*/ilspycmd/*/tools/net8.0/any/Mono.Cecil.dll"),
    ]
    injector_proj = REPO_ROOT / "client-mod" / "inject" / "DurangoCE.ModInjector.csproj"
    if not cecil_candidates or not injector_proj.exists():
        print("[setup] Mono.Cecil.dll not found in local dotnet/nuget cache — skipping bootstrap hook.")
        return base_dll

    cecil_dll = sorted(cecil_candidates)[-1]
    inj_obj = WORK_DIR / "build" / "mod-injector-obj"
    inj_bin = WORK_DIR / "build" / "mod-injector-bin" / "DurangoCE.ModInjector.dll"
    subprocess.run(
        [
            dotnet_bin,
            "build",
            str(injector_proj),
            "-c",
            "Release",
            "--nologo",
            "-v",
            "minimal",
            f"-p:CecilDll={cecil_dll}",
            f"-p:BaseIntermediateOutputPath={inj_obj}/",
        ],
        check=True,
    )
    subprocess.run(
        [
            dotnet_bin,
            str(inj_bin),
            str(managed_dir),
            str(base_dll),
            str(hooked_dll),
            str(managed_dir / "DurangoCE.ClientMod.dll"),
        ],
        check=True,
    )
    return hooked_dll


OFFICIAL_CA_SERVERS_URL = "http://43.134.94.253:8190/servers.json"


def patch_assembly(source_dir: Optional[str] = None, zip_path: Optional[str] = None) -> None:
    dll = CLIENT_DIR / "DurangoV2_Data" / "Managed" / "Assembly-CSharp.dll"
    if not dll.exists():
        raise SystemExit(f"[error] Managed assembly not found: {dll}")

    orig = ensure_upstream_assembly(source_dir=source_dir, zip_path=zip_path)
    hooked = dll.with_suffix(".dll.hooked")
    src_for_patcher = build_and_hook_client_mod(orig, hooked)

    tmp_out = dll.with_suffix(".dll.patched")
    print(f"[setup] Patching {dll.name}...")
    cmd = [sys.executable, str(SANITIZER), str(src_for_patcher), str(tmp_out)]
    subprocess.run(cmd, check=True)
    shutil.move(str(tmp_out), str(dll))
    if hooked.exists():
        hooked.unlink()
    print(f"[setup] Patched {dll} successfully.")


def write_local_config(gateway: str, name: str, servers_url: str) -> None:
    reborn_dir = CLIENT_DIR / "DurangoV2_Data" / "StreamingAssets" / "Reborn"
    if reborn_dir.exists():
        shutil.rmtree(reborn_dir)
        print(f"[setup] Removed third-party Reborn splash assets: {reborn_dir}")
    offserver = CLIENT_DIR / "offserver.txt"
    offserver.write_text(
        "# Durango-CE client configuration\n"
        f"gateway={gateway}\n"
        f"name={name}\n"
        f"servers_url={servers_url}\n",
        encoding="utf-8",
    )
    shutil.copy2(REPO_ROOT / "config" / "servers.json", CLIENT_DIR / "servers.json")
    print(f"[setup] Wrote client config -> {offserver} (gateway={gateway}, servers_url={servers_url or '<default>'})")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--force", action="store_true", help="Refresh .work/client from discovered client directory or archive")
    parser.add_argument(
        "--mod-only",
        action="store_true",
        help="Rebuild DurangoCE.ClientMod.dll & re-patch Assembly-CSharp.dll without refreshing assets",
    )
    parser.add_argument(
        "--source-dir",
        default=None,
        help="Path to an existing extracted client directory (env: DURANGO_CLIENT_SOURCE_DIR)",
    )
    parser.add_argument(
        "--zip",
        default=None,
        help="Optional path to client archive (env: DURANGO_CLIENT_ZIP)",
    )
    parser.add_argument(
        "--gateway",
        default="http://127.0.0.1:8190",
        help="Default community server gateway URL (default: http://127.0.0.1:8190)",
    )
    parser.add_argument(
        "--name",
        default="Durango-CE Local Server",
        help="Default server display name",
    )
    args = parser.parse_args()

    if args.mod_only and (CLIENT_DIR / "DurangoV2.exe").exists():
        patch_assembly(source_dir=args.source_dir, zip_path=args.zip)
        print("[setup] Updated DurangoCE.ClientMod.dll & Assembly-CSharp.dll cleanly.")
        return

    extract_client(args.force, source_dir=args.source_dir, zip_path=args.zip)
    patch_assembly(source_dir=args.source_dir, zip_path=args.zip)
    write_local_config(gateway=args.gateway, name=args.name, servers_url=OFFICIAL_CA_SERVERS_URL)
    ensure_wine_fonts()
    print("[setup] Ready. Launch via ./scripts/play-linux.sh")


if __name__ == "__main__":
    main()
