use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::attestation::{compute_file_sha256, ct_eq_hex};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
pub const DATA_PACK_ENV: &str = "DURANGO_DATA_PACK_DIR";
pub const MANIFEST_FILENAME: &str = "datapack.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DataPackManifest {
    pub pack_id: String,
    pub version: String,
    pub schema_version: u32,
    pub assets_dir: String,
    pub terrains_dir: String,
    #[serde(default)]
    pub locales_dir: String,
    #[serde(default)]
    pub sha256: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPackReport {
    pub pack_id: String,
    pub version: String,
    pub schema_version: u32,
    pub verified_files: usize,
    pub assets_json_files: usize,
    pub terrain_zip_files: usize,
    pub locale_mo_files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataPackError {
    InvalidPackDir(String),
    ManifestRead(String),
    ManifestParse(String),
    InvalidManifest(String),
    PathTraversal(String),
    MissingDirectory { role: &'static str, path: PathBuf },
    MissingFile(PathBuf),
    InvalidHashFormat { path: String, value: String },
    HashMismatch { path: String, expected: String, actual: String },
}

impl fmt::Display for DataPackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPackDir(msg) => write!(f, "invalid data pack directory: {msg}"),
            Self::ManifestRead(msg) => write!(f, "failed to read {MANIFEST_FILENAME}: {msg}"),
            Self::ManifestParse(msg) => write!(f, "failed to parse {MANIFEST_FILENAME}: {msg}"),
            Self::InvalidManifest(msg) => write!(f, "invalid {MANIFEST_FILENAME}: {msg}"),
            Self::PathTraversal(rel) => write!(f, "unsafe path outside data pack root: {rel}"),
            Self::MissingDirectory { role, path } => {
                write!(f, "missing {role} directory: {}", path.display())
            }
            Self::MissingFile(path) => {
                write!(f, "missing sha256-tracked file: {}", path.display())
            }
            Self::InvalidHashFormat { path, value } => {
                write!(f, "invalid sha256 hex digest for {path}: '{value}'")
            }
            Self::HashMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "sha256 mismatch for {path}: expected {expected}, got {actual}"
            ),
        }
    }
}

impl std::error::Error for DataPackError {}

#[derive(Debug, Clone)]
pub struct DataPack {
    pub root_dir: PathBuf,
    pub manifest: DataPackManifest,
}

impl DataPack {
    pub fn load(pack_dir: &Path) -> Result<Self, DataPackError> {
        if !pack_dir.is_dir() {
            return Err(DataPackError::InvalidPackDir(format!(
                "{} is not a directory",
                pack_dir.display()
            )));
        }
        let canon_root = fs::canonicalize(pack_dir)
            .map_err(|e| DataPackError::InvalidPackDir(format!("{}: {e}", pack_dir.display())))?;
        let manifest_path = canon_root.join(MANIFEST_FILENAME);
        let raw = fs::read_to_string(&manifest_path)
            .map_err(|e| DataPackError::ManifestRead(format!("{}: {e}", manifest_path.display())))?;
        let manifest: DataPackManifest = serde_json::from_str(&raw)
            .map_err(|e| DataPackError::ManifestParse(format!("{}: {e}", manifest_path.display())))?;
        Ok(Self {
            root_dir: canon_root,
            manifest,
        })
    }

    pub fn load_from_env() -> Result<Option<Self>, DataPackError> {
        let Ok(raw) = std::env::var(DATA_PACK_ENV) else {
            return Ok(None);
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        Self::load(Path::new(trimmed)).map(Some)
    }

    pub fn validate(&self) -> Result<DataPackReport, DataPackError> {
        let pack_id = self.manifest.pack_id.trim();
        if pack_id.is_empty()
            || pack_id.len() > 64
            || !pack_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Err(DataPackError::InvalidManifest(
                "pack_id must be 1..=64 ASCII alphanumeric, '.', '_', or '-' characters".into(),
            ));
        }

        let version = self.manifest.version.trim();
        if version.is_empty() || version.len() > 64 {
            return Err(DataPackError::InvalidManifest(
                "version must be 1..=64 characters".into(),
            ));
        }

        if self.manifest.schema_version != CURRENT_SCHEMA_VERSION {
            return Err(DataPackError::InvalidManifest(format!(
                "unsupported schema_version {} (expected {CURRENT_SCHEMA_VERSION})",
                self.manifest.schema_version
            )));
        }

        let assets_path = self.resolve_safe_subpath(&self.manifest.assets_dir)?;
        if !assets_path.is_dir() {
            return Err(DataPackError::MissingDirectory {
                role: "assets_dir",
                path: assets_path,
            });
        }

        let terrains_path = self.resolve_safe_subpath(&self.manifest.terrains_dir)?;
        if !terrains_path.is_dir() {
            return Err(DataPackError::MissingDirectory {
                role: "terrains_dir",
                path: terrains_path,
            });
        }

        let locales_path = if !self.manifest.locales_dir.trim().is_empty() {
            let p = self.resolve_safe_subpath(&self.manifest.locales_dir)?;
            if !p.is_dir() {
                return Err(DataPackError::MissingDirectory {
                    role: "locales_dir",
                    path: p,
                });
            }
            Some(p)
        } else {
            let default_locales = self.root_dir.join("locales");
            if default_locales.is_dir() {
                Some(default_locales)
            } else {
                None
            }
        };

        let mut verified_files = 0usize;
        for (rel, expected_hex) in &self.manifest.sha256 {
            let trimmed_hex = expected_hex.trim();
            if trimmed_hex.len() != 64 || !trimmed_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(DataPackError::InvalidHashFormat {
                    path: rel.clone(),
                    value: expected_hex.clone(),
                });
            }
            let target = self.resolve_safe_subpath(rel)?;
            if !target.is_file() {
                return Err(DataPackError::MissingFile(target));
            }
            let actual = compute_file_sha256(&target)
                .ok_or_else(|| DataPackError::MissingFile(target.clone()))?;
            if !ct_eq_hex(&actual, trimmed_hex) {
                return Err(DataPackError::HashMismatch {
                    path: rel.clone(),
                    expected: trimmed_hex.to_ascii_lowercase(),
                    actual,
                });
            }
            verified_files += 1;
        }

        let assets_json_files = count_files_with_ext(&assets_path, "json");
        let terrain_zip_files = count_files_with_ext(&terrains_path, "zip");
        let locale_mo_files = locales_path
            .as_deref()
            .map_or(0, |p| count_files_with_ext(p, "mo"));

        Ok(DataPackReport {
            pack_id: pack_id.to_string(),
            version: version.to_string(),
            schema_version: self.manifest.schema_version,
            verified_files,
            assets_json_files,
            terrain_zip_files,
            locale_mo_files,
        })
    }

    pub fn assets_dir(&self) -> Option<PathBuf> {
        let p = self.resolve_safe_subpath(&self.manifest.assets_dir).ok()?;
        p.is_dir().then_some(p)
    }

    pub fn terrains_dir(&self) -> Option<PathBuf> {
        let p = self.resolve_safe_subpath(&self.manifest.terrains_dir).ok()?;
        p.is_dir().then_some(p)
    }

    pub fn locales_dir(&self) -> Option<PathBuf> {
        let raw = self.manifest.locales_dir.trim();
        let rel = if raw.is_empty() { "locales" } else { raw };
        let p = self.resolve_safe_subpath(rel).ok()?;
        p.is_dir().then_some(p)
    }

    fn resolve_safe_subpath(&self, raw_rel: &str) -> Result<PathBuf, DataPackError> {
        let rel = raw_rel.trim();
        if rel.is_empty() || rel.contains('\0') {
            return Err(DataPackError::PathTraversal(raw_rel.to_string()));
        }
        let mut clean = PathBuf::new();
        for comp in Path::new(rel).components() {
            match comp {
                Component::Normal(seg) => clean.push(seg),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(DataPackError::PathTraversal(raw_rel.to_string()));
                }
            }
        }
        if clean.as_os_str().is_empty() {
            return Err(DataPackError::PathTraversal(raw_rel.to_string()));
        }
        let candidate = self.root_dir.join(&clean);
        if candidate.exists() {
            let canon = fs::canonicalize(&candidate)
                .map_err(|_| DataPackError::PathTraversal(raw_rel.to_string()))?;
            if !canon.starts_with(&self.root_dir) {
                return Err(DataPackError::PathTraversal(raw_rel.to_string()));
            }
            return Ok(canon);
        }
        Ok(candidate)
    }
}

pub fn locales_dir_from_env() -> Option<PathBuf> {
    DataPack::load_from_env()
        .ok()
        .flatten()
        .and_then(|pack| pack.locales_dir())
}

fn count_files_with_ext(dir: &Path, ext: &str) -> usize {
    let mut count = 0usize;
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            count += count_files_with_ext(&path, ext);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attestation::sha256_hex;
    use crate::catalog::GameCatalog;
    use crate::terrain::TerrainStore;

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "durango_datapack_{label}_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn datapack_load_validate_and_wire_into_catalog_and_terrain() {
        let root = make_temp_dir("valid");
        let assets = root.join("custom_assets");
        let terrains = root.join("custom_terrains");
        let locales = root.join("custom_locales/en_US/LC_MESSAGES");
        fs::create_dir_all(assets.join("entity_types")).unwrap();
        fs::create_dir_all(&terrains).unwrap();
        fs::create_dir_all(&locales).unwrap();

        let natural_json = br#"{"16048":{"collectible_id":"berry_bush","name":{"k_berry":""}}}"#;
        let natural_path = assets.join("entity_types/natural.json");
        fs::write(&natural_path, natural_json).unwrap();

        let mo_bytes = build_test_mo("k_berry", "Starlight Berry Bush");
        let mo_path = locales.join("messages.mo");
        fs::write(&mo_path, &mo_bytes).unwrap();

        let mut sha_map = BTreeMap::new();
        sha_map.insert(
            "custom_assets/entity_types/natural.json".to_string(),
            sha256_hex(natural_json),
        );
        sha_map.insert(
            "custom_locales/en_US/LC_MESSAGES/messages.mo".to_string(),
            sha256_hex(&mo_bytes),
        );

        let manifest = DataPackManifest {
            pack_id: "phase2-test-pack".into(),
            version: "0.1.0".into(),
            schema_version: CURRENT_SCHEMA_VERSION,
            assets_dir: "custom_assets".into(),
            terrains_dir: "custom_terrains".into(),
            locales_dir: "custom_locales".into(),
            sha256: sha_map,
        };
        fs::write(
            root.join(MANIFEST_FILENAME),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let pack = DataPack::load(&root).unwrap();
        let report = pack.validate().unwrap();
        assert_eq!(report.pack_id, "phase2-test-pack");
        assert_eq!(report.verified_files, 2);
        assert_eq!(report.assets_json_files, 1);
        assert_eq!(report.locale_mo_files, 1);

        let catalog = GameCatalog::from_datapack(&pack);
        let nat = catalog.resolve_natural(16048);
        assert_eq!(nat.display_name, "Starlight Berry Bush");

        let terrain_store = TerrainStore::from_datapack(&pack);
        assert!(!terrain_store.list_available_terrains().is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn datapack_rejects_hash_mismatch_missing_file_traversal_and_bad_schema() {
        let root = make_temp_dir("invalid");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("terrains")).unwrap();
        fs::write(root.join("assets/a.json"), b"{}").unwrap();

        // 1. Hash mismatch
        let mut bad_hash = BTreeMap::new();
        bad_hash.insert("assets/a.json".into(), "0".repeat(64));
        let pack_bad_hash = DataPack {
            root_dir: fs::canonicalize(&root).unwrap(),
            manifest: DataPackManifest {
                pack_id: "bad-hash".into(),
                version: "0.1.0".into(),
                schema_version: 1,
                assets_dir: "assets".into(),
                terrains_dir: "terrains".into(),
                locales_dir: String::new(),
                sha256: bad_hash,
            },
        };
        assert!(matches!(
            pack_bad_hash.validate(),
            Err(DataPackError::HashMismatch { .. })
        ));

        // 2. Missing sha256 file
        let mut missing_file = BTreeMap::new();
        missing_file.insert("assets/missing.json".into(), "a".repeat(64));
        let pack_missing = DataPack {
            root_dir: fs::canonicalize(&root).unwrap(),
            manifest: DataPackManifest {
                pack_id: "missing-file".into(),
                version: "0.1.0".into(),
                schema_version: 1,
                assets_dir: "assets".into(),
                terrains_dir: "terrains".into(),
                locales_dir: String::new(),
                sha256: missing_file,
            },
        };
        assert!(matches!(
            pack_missing.validate(),
            Err(DataPackError::MissingFile(_))
        ));

        // 3. Path traversal
        let pack_trav = DataPack {
            root_dir: fs::canonicalize(&root).unwrap(),
            manifest: DataPackManifest {
                pack_id: "trav".into(),
                version: "0.1.0".into(),
                schema_version: 1,
                assets_dir: "../escape".into(),
                terrains_dir: "terrains".into(),
                locales_dir: String::new(),
                sha256: BTreeMap::new(),
            },
        };
        assert!(matches!(
            pack_trav.validate(),
            Err(DataPackError::PathTraversal(_))
        ));

        // 4. Bad schema version
        let pack_schema = DataPack {
            root_dir: fs::canonicalize(&root).unwrap(),
            manifest: DataPackManifest {
                pack_id: "bad-schema".into(),
                version: "0.1.0".into(),
                schema_version: 99,
                assets_dir: "assets".into(),
                terrains_dir: "terrains".into(),
                locales_dir: String::new(),
                sha256: BTreeMap::new(),
            },
        };
        assert!(matches!(
            pack_schema.validate(),
            Err(DataPackError::InvalidManifest(_))
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sample_datapack_manifest_parses_cleanly() {
        let raw = r#"{
            "pack_id": "durango-ce-starter",
            "version": "1.0.0",
            "schema_version": 1,
            "assets_dir": "assets",
            "terrains_dir": "terrains",
            "locales_dir": "locales",
            "sha256": {}
        }"#;
        let parsed: DataPackManifest = serde_json::from_str(raw).expect("valid DataPackManifest");
        assert_eq!(parsed.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(!parsed.pack_id.is_empty());
        assert!(!parsed.assets_dir.is_empty());
        assert!(!parsed.terrains_dir.is_empty());
    }

    fn build_test_mo(key: &str, val: &str) -> Vec<u8> {
        let kb = key.as_bytes();
        let vb = val.as_bytes();
        let header_len = 28u32;
        let orig_tab_off = header_len;
        let trans_tab_off = orig_tab_off + 8;
        let key_off = trans_tab_off + 8;
        let val_off = key_off + kb.len() as u32 + 1;
        let mut mo = Vec::new();
        for w in [
            0x9504_12deu32,
            0,
            1,
            orig_tab_off,
            trans_tab_off,
            0,
            0,
            kb.len() as u32,
            key_off,
            vb.len() as u32,
            val_off,
        ] {
            mo.extend_from_slice(&w.to_le_bytes());
        }
        mo.extend_from_slice(kb);
        mo.push(0);
        mo.extend_from_slice(vb);
        mo.push(0);
        mo
    }
}
