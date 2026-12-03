use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Bytes;
use serde_json::{json, Value};
use tokio::sync::RwLock;

pub const DEFAULT_TERRAIN_ID: &str = "pe10gr_1";
pub const MIN_TERRAIN_DIM: usize = 16;
pub const MAX_TERRAIN_DIM: usize = 4096;
pub const MAX_ZIP_ENTRY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct TerrainPois {
    pub port_points: Vec<(u16, u16)>,
    pub warpholes: Vec<(u16, u16)>,
    pub rifts: Vec<(u16, u16)>,
    pub craters: Vec<(u16, u16)>,
}

impl TerrainPois {
    /// Parses `pois.yml` from a Durango terrain zip (supports both `- - x\n  - y` and `- [x, y]`).
    pub fn parse_yaml(raw: &str) -> Self {
        let mut pois = Self::default();
        let mut section: Option<&str> = None;
        let mut pending_x: Option<u16> = None;

        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if !line.starts_with(' ') && !line.starts_with('-') && trimmed.contains(':') {
                pending_x = None;
                let key = trimmed.split(':').next().unwrap_or("").trim();
                section = match key {
                    "port_points" => Some("port_points"),
                    "warpholes" => Some("warpholes"),
                    "rifts" => Some("rifts"),
                    "craters" => Some("craters"),
                    _ => None,
                };
                continue;
            }
            let Some(sec) = section else {
                continue;
            };
            // Inline pair: `- [63, 71]`
            if let Some(bracket) = trimmed.strip_prefix("- [").and_then(|s| s.strip_suffix(']')) {
                let mut parts = bracket.split(',').filter_map(|p| p.trim().parse::<u16>().ok());
                if let (Some(x), Some(y)) = (parts.next(), parts.next()) {
                    Self::push_point(&mut pois, sec, (x, y));
                }
                pending_x = None;
                continue;
            }
            // Nested YAML pair: `- - 63` followed by `- 71`
            if let Some(rest) = trimmed.strip_prefix("- -") {
                if let Ok(x) = rest.trim().parse::<u16>() {
                    pending_x = Some(x);
                }
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix('-') {
                if let Ok(val) = rest.trim().parse::<u16>() {
                    if let Some(x) = pending_x.take() {
                        Self::push_point(&mut pois, sec, (x, val));
                    } else {
                        pending_x = Some(val);
                    }
                }
            }
        }
        pois
    }

    fn push_point(&mut self, sec: &str, pt: (u16, u16)) {
        match sec {
            "port_points" => self.port_points.push(pt),
            "warpholes" => self.warpholes.push(pt),
            "rifts" => self.rifts.push(pt),
            "craters" => self.craters.push(pt),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TerrainHerds {
    pub beach: Vec<(u16, u16)>,
    pub land: Vec<(u16, u16)>,
}

impl TerrainHerds {
    pub fn is_empty(&self) -> bool {
        self.beach.is_empty() && self.land.is_empty()
    }

    pub fn all_points(&self) -> Vec<(u16, u16)> {
        let mut out = Vec::with_capacity(self.beach.len() + self.land.len());
        out.extend_from_slice(&self.beach);
        out.extend_from_slice(&self.land);
        out
    }

    /// Parses `herds.yml` (`herds: -> beach/land -> - id: ... tile: - x - y`).
    pub fn parse_yaml(raw: &str) -> Self {
        let mut out = Self::default();
        let mut in_herds = false;
        let mut group: Option<&str> = None;
        let mut reading_tile = false;
        let mut pending_x: Option<u16> = None;

        for line in raw.lines() {
            let trimmed_end = line.trim_end();
            let trimmed = trimmed_end.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = trimmed_end.len() - trimmed_end.trim_start_matches(' ').len();
            if indent == 0 && trimmed.ends_with(':') {
                in_herds = trimmed.eq_ignore_ascii_case("herds:");
                group = None;
                reading_tile = false;
                pending_x = None;
                continue;
            }
            if !in_herds {
                continue;
            }
            if indent == 2 && trimmed.ends_with(':') {
                let k = trimmed.trim_end_matches(':').trim();
                group = match k {
                    "beach" => Some("beach"),
                    "land" => Some("land"),
                    _ => None,
                };
                reading_tile = false;
                pending_x = None;
                continue;
            }
            if trimmed.starts_with("tile:") {
                reading_tile = true;
                pending_x = None;
                if let Some(inline) = trimmed
                    .strip_prefix("tile:")
                    .map(str::trim)
                    .and_then(|s| s.strip_prefix('['))
                    .and_then(|s| s.strip_suffix(']'))
                {
                    let mut nums = inline.split(',').filter_map(|p| p.trim().parse::<u16>().ok());
                    if let (Some(x), Some(y)) = (nums.next(), nums.next()) {
                        match group {
                            Some("beach") => out.beach.push((x, y)),
                            Some("land") => out.land.push((x, y)),
                            _ => {}
                        }
                    }
                    reading_tile = false;
                }
                continue;
            }
            if reading_tile {
                if let Some(rest) = trimmed.strip_prefix('-') {
                    if let Ok(val) = rest.trim().parse::<u16>() {
                        if let Some(x) = pending_x.take() {
                            match group {
                                Some("beach") => out.beach.push((x, val)),
                                Some("land") => out.land.push((x, val)),
                                _ => {}
                            }
                            reading_tile = false;
                        } else {
                            pending_x = Some(val);
                        }
                        continue;
                    }
                }
                reading_tile = false;
                pending_x = None;
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct LoadedTerrain {
    pub id: String,
    pub template_id: String,
    pub width: usize,
    pub height: usize,
    pub entry_tile: (u16, u16),
    pub pois: TerrainPois,
    pub herds: TerrainHerds,
    pub info_json: Bytes,
    pub biomes: Bytes,
    pub ocean: Vec<u8>,
    pub rivers: Vec<u8>,
    pub chunk_gardens: HashMap<(u8, u8), Vec<u8>>,
    pub chunk_landmarks: HashMap<(u8, u8), Vec<u8>>,
    pub natural_tiles: HashMap<(u16, u16), u16>,
}

impl LoadedTerrain {
    fn index_natural_tiles(bytes: &[u8]) -> HashMap<(u16, u16), u16> {
        let mut tiles = HashMap::new();
        if !bytes.len().is_multiple_of(6) {
            return tiles;
        }
        for rec in bytes.as_chunks::<6>().0 {
            let x = u16::from_le_bytes([rec[0], rec[1]]);
            let y = u16::from_le_bytes([rec[2], rec[3]]);
            let et = u16::from_le_bytes([rec[4], rec[5]]);
            if et != 0 {
                tiles.insert((x, y), et);
            }
        }
        tiles
    }

    fn bucket_by_chunk(bytes: &[u8], stride: usize, chunks_x: usize, chunks_y: usize) -> HashMap<(u8, u8), Vec<u8>> {
        let mut map: HashMap<(u8, u8), Vec<u8>> = HashMap::new();
        if stride < 4 || !bytes.len().is_multiple_of(stride) {
            return map;
        }
        for rec in bytes.chunks_exact(stride) {
            let x = u16::from_le_bytes([rec[0], rec[1]]) as usize;
            let y = u16::from_le_bytes([rec[2], rec[3]]) as usize;
            let cx = x / 16;
            let cy = y / 16;
            if cx < chunks_x && cy < chunks_y {
                map.entry((cx as u8, cy as u8))
                    .or_default()
                    .extend_from_slice(rec);
            }
        }
        map
    }

    pub fn fallback(id: &str) -> Self {
        let width = 256usize;
        let height = 256usize;
        let edges = (width + 1) * (height + 1);
        let info = json!({
            "tile_count": [width, height],
            "lake_biome": "grassland",
            "ocean_biome": "warm_ocean",
            "river_biome": "temperate_forest",
            "color_set": "grassland",
            "region_template": id,
            "tile_set": "grassland",
            "entry_points": [[63, 71]],
            "landmarks": []
        });
        // Provide deterministic starter natural nodes right beside spawn in synthetic fallback mode
        let mut fallback_garden = Vec::with_capacity(6 * 11);
        let mut natural_tiles = HashMap::new();
        for nx in 64u16..75u16 {
            fallback_garden.extend_from_slice(&nx.to_le_bytes());
            fallback_garden.extend_from_slice(&71u16.to_le_bytes());
            fallback_garden.extend_from_slice(&16048u16.to_le_bytes());
            natural_tiles.insert((nx, 71), 16048);
        }
        let mut chunk_gardens = HashMap::new();
        chunk_gardens.insert((4u8, 4u8), fallback_garden);

        let mut loaded = Self {
            id: id.to_string(),
            template_id: id.to_string(),
            width,
            height,
            entry_tile: (63, 71),
            pois: TerrainPois {
                port_points: vec![(63, 71)],
                warpholes: if id.starts_with("pe") {
                    Vec::new()
                } else {
                    vec![(110, 110)]
                },
                craters: if id.starts_with("pe") {
                    Vec::new()
                } else {
                    vec![(140, 140)]
                },
                ..Default::default()
            },
            herds: TerrainHerds::default(),
            info_json: Bytes::from(info.to_string().into_bytes()),
            biomes: Bytes::from(vec![1u8; width * height]),
            ocean: vec![0u8; edges],
            rivers: vec![0u8; edges * 3],
            chunk_gardens,
            chunk_landmarks: HashMap::new(),
            natural_tiles,
        };
        loaded.inject_poi_naturals();
        loaded
    }

    pub fn load_from_zip(id: &str, zip_path: &Path) -> Result<Self, String> {
        let file = File::open(zip_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

        let read_entry = |arch: &mut zip::ZipArchive<File>, name: &str| -> Result<Option<Vec<u8>>, String> {
            let f = match arch.by_name(name) {
                Ok(entry) => entry,
                Err(zip::result::ZipError::FileNotFound) => return Ok(None),
                Err(e) => return Err(format!("failed reading {name} in {}: {e}", zip_path.display())),
            };
            if f.size() > MAX_ZIP_ENTRY_BYTES as u64 {
                return Err(format!(
                    "zip entry {name} in {} exceeds max size ({} > {MAX_ZIP_ENTRY_BYTES})",
                    zip_path.display(),
                    f.size()
                ));
            }
            let prealloc = (f.size() as usize).min(MAX_ZIP_ENTRY_BYTES).min(1024 * 1024);
            let mut buf = Vec::with_capacity(prealloc);
            f.take(MAX_ZIP_ENTRY_BYTES as u64 + 1)
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed decompressing {name} in {}: {e}", zip_path.display()))?;
            if buf.len() > MAX_ZIP_ENTRY_BYTES {
                return Err(format!(
                    "zip entry {name} decompressed beyond {MAX_ZIP_ENTRY_BYTES} bytes in {}",
                    zip_path.display()
                ));
            }
            Ok(Some(buf))
        };

        let info_bytes = read_entry(&mut archive, "info.yml")?
            .ok_or_else(|| format!("missing info.yml in {}", zip_path.display()))?;
        let info_str = String::from_utf8_lossy(&info_bytes).into_owned();
        let parsed: Value = serde_json::from_str(&info_str)
            .map_err(|e| format!("invalid info.yml json in {}: {e}", zip_path.display()))?;

        let width = parsed["tile_count"][0].as_u64().unwrap_or(256) as usize;
        let height = parsed["tile_count"][1].as_u64().unwrap_or(256) as usize;
        if !(MIN_TERRAIN_DIM..=MAX_TERRAIN_DIM).contains(&width)
            || !(MIN_TERRAIN_DIM..=MAX_TERRAIN_DIM).contains(&height)
        {
            return Err(format!(
                "terrain dimensions {width}x{height} out of bounds ({MIN_TERRAIN_DIM}..={MAX_TERRAIN_DIM}) in {}",
                zip_path.display()
            ));
        }
        let template_id = parsed["region_template"]
            .as_str()
            .unwrap_or(id)
            .to_string();
        let entry_x = (parsed["entry_points"][0][0].as_u64().unwrap_or(63) as usize)
            .min(width.saturating_sub(1)) as u16;
        let entry_y = (parsed["entry_points"][0][1].as_u64().unwrap_or(71) as usize)
            .min(height.saturating_sub(1)) as u16;

        let biomes = read_entry(&mut archive, "whole.biomes")?
            .unwrap_or_else(|| vec![1u8; width * height]);
        let edges = (width + 1) * (height + 1);
        let ocean = read_entry(&mut archive, "whole.ocean")?.unwrap_or_else(|| vec![0u8; edges]);
        let rivers =
            read_entry(&mut archive, "whole.rivers")?.unwrap_or_else(|| vec![0u8; edges * 3]);

        let chunks_x = (width / 16).max(1);
        let chunks_y = (height / 16).max(1);
        let raw_garden = read_entry(&mut archive, "whole.garden")?;
        let natural_tiles = raw_garden
            .as_deref()
            .map(Self::index_natural_tiles)
            .unwrap_or_default();
        let chunk_gardens = raw_garden
            .as_deref()
            .map(|b| Self::bucket_by_chunk(b, 6, chunks_x, chunks_y))
            .unwrap_or_default();
        let chunk_landmarks = read_entry(&mut archive, "whole.landmarks")?
            .map(|b| Self::bucket_by_chunk(&b, 16, chunks_x, chunks_y))
            .unwrap_or_default();
        let mut pois = read_entry(&mut archive, "pois.yml")?
            .map(|b| TerrainPois::parse_yaml(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();
        if pois.port_points.is_empty() {
            pois.port_points.push((entry_x, entry_y));
        }
        let elevations = read_entry(&mut archive, "whole.elevations")?.unwrap_or_default();
        let herds = read_entry(&mut archive, "herds.yml")?
            .map(|b| TerrainHerds::parse_yaml(&String::from_utf8_lossy(&b)))
            .unwrap_or_default();

        let mut loaded = Self {
            id: id.to_string(),
            template_id,
            width,
            height,
            entry_tile: (entry_x, entry_y),
            pois,
            herds,
            info_json: Bytes::from(info_str.into_bytes()),
            biomes: Bytes::from(biomes),
            ocean,
            rivers,
            chunk_gardens,
            chunk_landmarks,
            natural_tiles,
        };
        loaded.synthesize_unstable_warpholes(&elevations);
        loaded.synthesize_unstable_craters(&elevations);
        loaded.inject_poi_naturals();
        Ok(loaded)
    }

    pub fn num_chunks_x(&self) -> usize {
        (self.width / 16).max(1)
    }

    pub fn num_chunks_y(&self) -> usize {
        (self.height / 16).max(1)
    }

    /// Exact Durango `World.CopyChunk` byte-for-byte slicing.
    fn copy_chunk(
        chunk_x: i32,
        chunk_y: i32,
        src: &[u8],
        dst: &mut [u8],
        count: usize,
        prev_offset: i32,
        post_offset: i32,
    ) {
        if src.is_empty() || count == 0 {
            return;
        }
        let base_x = chunk_x * 16;
        let base_y = chunk_y * 16;
        let dim = ((src.len() / count) as f64).sqrt() as i32;
        if dim <= 0 {
            return;
        }
        let dst_side = (16 + prev_offset + post_offset) as usize;
        for i in -prev_offset..(16 + post_offset) {
            for j in -prev_offset..(16 + post_offset) {
                let sx = (base_x + i).clamp(0, dim - 1) as usize;
                let sy = (base_y + j).clamp(0, dim - 1) as usize;
                let src_idx = (sx + sy * (dim as usize)) * count;
                let dx = (i + prev_offset) as usize;
                let dy = (j + prev_offset) as usize;
                let dst_idx = (dx + dy * dst_side) * count;
                if src_idx + count <= src.len() && dst_idx + count <= dst.len() {
                    dst[dst_idx..dst_idx + count].copy_from_slice(&src[src_idx..src_idx + count]);
                }
            }
        }
    }

    pub fn chunk_biomes(&self, cx: i32, cy: i32) -> Vec<u8> {
        let mut dst = vec![0u8; 324];
        Self::copy_chunk(cx, cy, &self.biomes, &mut dst, 1, 1, 1);
        dst
    }

    pub fn chunk_ocean(&self, cx: i32, cy: i32) -> Vec<u8> {
        let mut dst = vec![0u8; 289];
        Self::copy_chunk(cx, cy, &self.ocean, &mut dst, 1, 0, 1);
        dst
    }

    pub fn chunk_rivers(&self, cx: i32, cy: i32) -> Vec<u8> {
        let mut dst = vec![0u8; 867];
        Self::copy_chunk(cx, cy, &self.rivers, &mut dst, 3, 0, 1);
        dst
    }

    pub fn chunk_garden(&self, cx: u8, cy: u8) -> Vec<u8> {
        self.chunk_gardens
            .get(&(cx, cy))
            .cloned()
            .unwrap_or_default()
    }

    #[inline]
    pub fn is_permanent_poi_natural(entity_type: u16) -> bool {
        matches!(entity_type, 15001 | 15002 | 15004 | 15005 | 15006)
    }

    pub fn chunk_garden_excluding(
        &self,
        cx: u8,
        cy: u8,
        removed: &HashSet<(u16, u16)>,
    ) -> Vec<u8> {
        let Some(raw) = self.chunk_gardens.get(&(cx, cy)) else {
            return Vec::new();
        };
        if removed.is_empty() {
            return raw.clone();
        }
        let mut out = Vec::with_capacity(raw.len());
        for rec in raw.as_chunks::<6>().0 {
            let x = u16::from_le_bytes([rec[0], rec[1]]);
            let y = u16::from_le_bytes([rec[2], rec[3]]);
            let et = u16::from_le_bytes([rec[4], rec[5]]);
            if Self::is_permanent_poi_natural(et) || !removed.contains(&(x, y)) {
                out.extend_from_slice(rec);
            }
        }
        out
    }

    pub fn natural_at(&self, tile_x: u16, tile_y: u16) -> Option<u16> {
        self.natural_tiles.get(&(tile_x, tile_y)).copied()
    }

    /// Returns `true` if `b` from `whole.ocean` is dry walkable/buildable land.
    ///
    /// Matches Durango's exact `WaterData::ByteToDepth` + `WaterData::CreateWaterMask` formula:
    /// - `0..=127`: ocean depth `b / 127.0` (`CreateWaterMask` ocean threshold `0.30` -> `b <= 38` is dry)
    /// - `128..=255`: inland lake depth `(b - 128) / 127.0` (`CreateWaterMask` lake threshold `0.10` -> `128..=140` is dry)
    #[inline]
    pub fn is_dry_ocean_corner(b: u8) -> bool {
        b <= 38 || (128..=140).contains(&b)
    }

    /// Returns `true` if all 4 corners of `(tile_x, tile_y)` are dry land.
    pub fn is_dry_land(&self, tile_x: u16, tile_y: u16) -> bool {
        let tx = usize::from(tile_x);
        let ty = usize::from(tile_y);
        if tx >= self.width || ty >= self.height {
            return false;
        }
        let stride = self.width + 1;
        let corners = [
            tx + ty * stride,
            (tx + 1) + ty * stride,
            tx + (ty + 1) * stride,
            (tx + 1) + (ty + 1) * stride,
        ];
        corners
            .iter()
            .all(|&idx| Self::is_dry_ocean_corner(self.ocean.get(idx).copied().unwrap_or(0)))
    }

    /// Returns `true` if `(tile_x, tile_y)` and its 4 cardinal neighbors are all dry land,
    /// keeping wildlife spawns and wandering paths safely inland away from deep-water edges.
    pub fn is_safe_inland_land(&self, tile_x: u16, tile_y: u16) -> bool {
        if tile_x < 2
            || tile_y < 2
            || usize::from(tile_x) + 2 >= self.width
            || usize::from(tile_y) + 2 >= self.height
        {
            return false;
        }
        self.is_dry_land(tile_x, tile_y)
            && self.is_dry_land(tile_x - 1, tile_y)
            && self.is_dry_land(tile_x + 1, tile_y)
            && self.is_dry_land(tile_x, tile_y - 1)
            && self.is_dry_land(tile_x, tile_y + 1)
    }

    /// Finds the nearest safe dry-land tile around `origin` (for example the harbor `entry_tile`),
    /// preferring `is_safe_inland_land` outside the exact dock tile so fresh arrivals do not spawn
    /// standing ankle-deep in coastal water or hovering over unlandable ocean waves.
    pub fn find_nearest_dry_tile(&self, origin: (u16, u16), max_radius: i32) -> (u16, u16) {
        let mut best_inland: Option<(i32, u16, u16)> = None;
        let mut best_dry: Option<(i32, u16, u16)> = None;
        let ox = i32::from(origin.0);
        let oy = i32::from(origin.1);
        for r in 0..=max_radius {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let tx = ox + dx;
                    let ty = oy + dy;
                    if tx < 1
                        || ty < 1
                        || tx >= self.width as i32 - 1
                        || ty >= self.height as i32 - 1
                    {
                        continue;
                    }
                    let ux = tx as u16;
                    let uy = ty as u16;
                    if (ux, uy) == origin {
                        continue;
                    }
                    let dist2 = dx * dx + dy * dy;
                    if self.is_safe_inland_land(ux, uy) {
                        if best_inland.is_none_or(|(bd, _, _)| dist2 < bd) {
                            best_inland = Some((dist2, ux, uy));
                        }
                    } else if self.is_dry_land(ux, uy)
                        && best_dry.is_none_or(|(bd, _, _)| dist2 < bd) {
                            best_dry = Some((dist2, ux, uy));
                        }
                }
            }
            if let Some((_, bx, by)) = best_inland {
                return (bx, by);
            }
        }
        if let Some((_, bx, by)) = best_dry {
            return (bx, by);
        }
        origin
    }

    fn is_flat_dry_camp_site(&self, cx: u16, cy: u16, half_extent: u16, elevations: &[u8]) -> bool {
        if cx < half_extent + 8
            || cy < half_extent + 8
            || usize::from(cx + half_extent + 8) >= self.width
            || usize::from(cy + half_extent + 8) >= self.height
        {
            return false;
        }
        let stride = self.width + 1;
        let has_elev = elevations.len() >= stride * (self.height + 1);
        let has_rivers = self.rivers.len() >= stride * (self.height + 1) * 3;
        let mut min_e = u8::MAX;
        let mut max_e = 0u8;
        for ty in (cy - half_extent)..=(cy + half_extent) {
            for tx in (cx - half_extent)..=(cx + half_extent) {
                if !self.is_dry_land(tx, ty) {
                    return false;
                }
                let corner_idx = usize::from(ty) * stride + usize::from(tx);
                if has_rivers {
                    let r_off = corner_idx * 3;
                    if self.rivers[r_off] != 0
                        || self.rivers[r_off + 1] != 0
                        || self.rivers[r_off + 2] != 0
                    {
                        return false;
                    }
                }
                if has_elev {
                    let e = elevations[corner_idx];
                    min_e = min_e.min(e);
                    max_e = max_e.max(e);
                    if max_e.saturating_sub(min_e) > 6 {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn is_unstable_poi_eligible(&self) -> bool {
        !self.id.starts_with("pe")
            && !self.template_id.starts_with("pe")
            && self.width >= 128
            && self.height >= 128
    }

    fn find_dry_site_near(
        &self,
        anchor: (u16, u16),
        port: (u16, u16),
        avoid: &[((u16, u16), i32)],
        half_extents: &[u16],
        allow_nearest_fallback: bool,
        elevations: &[u8],
    ) -> Option<(u16, u16)> {
        let px = i32::from(port.0);
        let py = i32::from(port.1);
        let axi = i32::from(anchor.0);
        let ayi = i32::from(anchor.1);
        for &half_ext in half_extents {
            for r in (0_i32..=48).step_by(2) {
                for dy in (-r..=r).step_by(2) {
                    for dx in (-r..=r).step_by(2) {
                        if dx.abs() != r && dy.abs() != r {
                            continue;
                        }
                        let cx = axi + dx;
                        let cy = ayi + dy;
                        if cx < 16
                            || cy < 16
                            || cx >= self.width as i32 - 16
                            || cy >= self.height as i32 - 16
                        {
                            continue;
                        }
                        let ucx = cx as u16;
                        let ucy = cy as u16;
                        if (cx - px).abs().max((cy - py).abs()) < 20 {
                            continue;
                        }
                        if avoid.iter().any(|&((ax, ay), min_d)| {
                            (cx - i32::from(ax)).abs().max((cy - i32::from(ay)).abs()) < min_d
                        }) {
                            continue;
                        }
                        if self.is_flat_dry_camp_site(ucx, ucy, half_ext, elevations) {
                            return Some((ucx, ucy));
                        }
                    }
                }
            }
        }
        if allow_nearest_fallback {
            let fallback = self.find_nearest_dry_tile(anchor, 48);
            if self.is_dry_land(fallback.0, fallback.1) {
                return Some(fallback);
            }
        }
        None
    }

    /// Deterministically synthesizes 2–3 inland Communication Center / Camp Warphole sites on
    /// Unstable/Savage islands whose `pois.yml` shipped with `warpholes: {}`.
    fn synthesize_unstable_warpholes(&mut self, elevations: &[u8]) {
        if !self.pois.warpholes.is_empty() || !self.is_unstable_poi_eligible() {
            return;
        }
        let mid_x = (self.width / 2) as i32;
        let mid_y = (self.height / 2) as i32;
        let port = self
            .pois
            .port_points
            .first()
            .copied()
            .unwrap_or((mid_x as u16, mid_y as u16));
        let px = i32::from(port.0);
        let py = i32::from(port.1);

        let anchors = [
            ((px + ((mid_x - px) * 2) / 5) as u16, (py + ((mid_y - py) * 2) / 5) as u16),
            (
                (mid_x - (self.width as i32) / 6).clamp(16, self.width as i32 - 17) as u16,
                (mid_y + (self.height as i32) / 6).clamp(16, self.height as i32 - 17) as u16,
            ),
            (
                (mid_x + (self.width as i32) / 6).clamp(16, self.width as i32 - 17) as u16,
                (mid_y - (self.height as i32) / 6).clamp(16, self.height as i32 - 17) as u16,
            ),
        ];

        for (anchor_idx, &anchor) in anchors.iter().enumerate() {
            let avoid: Vec<((u16, u16), i32)> =
                self.pois.warpholes.iter().map(|&p| (p, 40)).collect();
            let extents: &[u16] = if anchor_idx == 0 { &[6, 3] } else { &[6] };
            if let Some(pos) = self.find_dry_site_near(
                anchor,
                port,
                &avoid,
                extents,
                anchor_idx == 0,
                elevations,
            ) {
                if !self.pois.warpholes.contains(&pos) {
                    self.pois.warpholes.push(pos);
                }
            }
        }
    }

    /// Deterministically synthesizes 2–3 inland Crater POI sites on Unstable/Savage islands
    /// whose `pois.yml` shipped with `craters: []` so "Find a Crater" missions resolve.
    fn synthesize_unstable_craters(&mut self, elevations: &[u8]) {
        if !self.pois.craters.is_empty() || !self.is_unstable_poi_eligible() {
            return;
        }
        let mid_x = (self.width / 2) as i32;
        let mid_y = (self.height / 2) as i32;
        let port = self
            .pois
            .port_points
            .first()
            .copied()
            .unwrap_or((mid_x as u16, mid_y as u16));
        let clamp_coord = |v: i32, lim: usize| v.clamp(16, lim as i32 - 17) as u16;
        let anchors = [
            (clamp_coord(mid_x + (self.width as i32) / 8, self.width), clamp_coord(mid_y + (self.height as i32) / 8, self.height)),
            (clamp_coord(mid_x - (self.width as i32) / 5, self.width), clamp_coord(mid_y - (self.height as i32) / 6, self.height)),
            (clamp_coord(mid_x, self.width), clamp_coord(mid_y - (self.height as i32) / 5, self.height)),
        ];

        for (anchor_idx, &anchor) in anchors.iter().enumerate() {
            let mut avoid: Vec<((u16, u16), i32)> =
                self.pois.warpholes.iter().map(|&p| (p, 24)).collect();
            avoid.extend(self.pois.craters.iter().map(|&p| (p, 30)));
            if let Some(pos) = self.find_dry_site_near(
                anchor,
                port,
                &avoid,
                &[3],
                anchor_idx == 0,
                elevations,
            ) {
                if !self.pois.craters.contains(&pos) {
                    self.pois.craters.push(pos);
                }
            }
        }
    }

    fn inject_natural(&mut self, tx: u16, ty: u16, entity_type: u16) {
        if usize::from(tx) >= self.width || usize::from(ty) >= self.height {
            return;
        }
        let cx = (tx / 16) as u8;
        let cy = (ty / 16) as u8;
        let entry = self.chunk_gardens.entry((cx, cy)).or_default();
        let mut cleaned = Vec::with_capacity(entry.len() + 6);
        for rec in entry.as_chunks::<6>().0 {
            let rx = u16::from_le_bytes([rec[0], rec[1]]);
            let ry = u16::from_le_bytes([rec[2], rec[3]]);
            if (rx, ry) != (tx, ty) {
                cleaned.extend_from_slice(rec);
            }
        }
        cleaned.extend_from_slice(&tx.to_le_bytes());
        cleaned.extend_from_slice(&ty.to_le_bytes());
        cleaned.extend_from_slice(&entity_type.to_le_bytes());
        *entry = cleaned;
        self.natural_tiles.insert((tx, ty), entity_type);
    }

    /// Injects authentic `NaturalObject` POI props (`15002` Crater, `15001` Warphole) into chunk
    /// gardens alongside synthesized/loaded POI sites so Unity's `FindImmovable` PlayGuide ToDos
    /// (`"Explore: Find a Crater"` id `15002|15004`, `"Find a Warphole"` id `15001`) and
    /// `POIUpdater::SearchPOIProp` trigger reliably when walking up to them.
    fn inject_poi_naturals(&mut self) {
        let pick_free_dry = |this: &Self, candidates: &[(u16, u16)], fallback: (u16, u16)| {
            candidates
                .iter()
                .copied()
                .find(|&(nx, ny)| {
                    usize::from(nx) < this.width
                        && usize::from(ny) < this.height
                        && this.is_dry_land(nx, ny)
                        && !this.natural_tiles.contains_key(&(nx, ny))
                })
                .or_else(|| {
                    candidates.iter().copied().find(|&(nx, ny)| {
                        usize::from(nx) < this.width
                            && usize::from(ny) < this.height
                            && this.is_dry_land(nx, ny)
                    })
                })
                .unwrap_or(fallback)
        };

        let craters = self.pois.craters.clone();
        for (cx, cy) in craters {
            let candidates = [
                (cx.saturating_sub(1), cy),
                (cx, cy.saturating_sub(1)),
                (cx.saturating_sub(2), cy),
                (cx, cy.saturating_sub(2)),
                (cx.saturating_add(4), cy),
                (cx, cy.saturating_add(4)),
                (cx, cy),
            ];
            let chosen = pick_free_dry(self, &candidates, (cx, cy));
            self.inject_natural(chosen.0, chosen.1, 15002);
        }

        let warpholes = self.pois.warpholes.clone();
        for (wx, wy) in warpholes {
            let candidates = [
                (wx.saturating_sub(1), wy),
                (wx, wy.saturating_sub(1)),
                (wx.saturating_sub(2), wy),
                (wx, wy.saturating_sub(2)),
                (wx.saturating_add(6), wy),
                (wx, wy.saturating_add(6)),
                (wx, wy),
            ];
            let chosen = pick_free_dry(self, &candidates, (wx, wy));
            self.inject_natural(chosen.0, chosen.1, 15001);
        }
    }

    pub fn chunk_combined(&self, cx: i32, cy: i32) -> Vec<u8> {
        let b = self.chunk_biomes(cx, cy);
        let o = self.chunk_ocean(cx, cy);
        let r = self.chunk_rivers(cx, cy);
        let lm = if cx >= 0
            && cy >= 0
            && (cx as usize) < self.num_chunks_x()
            && (cy as usize) < self.num_chunks_y()
            && cx <= 255
            && cy <= 255
        {
            self.chunk_landmarks.get(&(cx as u8, cy as u8))
        } else {
            None
        };
        let extra = lm.map_or(0, Vec::len);
        let mut out = Vec::with_capacity(b.len() + o.len() + r.len() + extra);
        out.extend_from_slice(&b);
        out.extend_from_slice(&o);
        out.extend_from_slice(&r);
        if let Some(lm_bytes) = lm {
            out.extend_from_slice(lm_bytes);
        }
        out
    }
}

pub struct TerrainStore {
    terrains_dir: Option<PathBuf>,
    cache: RwLock<HashMap<String, Arc<LoadedTerrain>>>,
    fallback_shared: Arc<LoadedTerrain>,
    available_terrains: Vec<String>,
}

impl TerrainStore {
    pub fn from_datapack(pack: &crate::datapack::DataPack) -> Self {
        Self::new(pack.terrains_dir())
    }

    pub fn new(terrains_dir: Option<PathBuf>) -> Self {
        let mut ids = Vec::new();
        if let Some(dir) = &terrains_dir {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.extension().and_then(|e| e.to_str()) == Some("zip") {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            ids.push(stem.to_string());
                        }
                    }
                }
            }
        }
        if ids.is_empty() {
            ids.push(DEFAULT_TERRAIN_ID.to_string());
            ids.push("pe10tr_1".to_string());
            for meta in crate::state::KNOWN_REGION_TEMPLATES {
                ids.push(meta.terrain_id.to_string());
            }
        }
        ids.sort();
        ids.dedup();
        Self {
            terrains_dir,
            cache: RwLock::new(HashMap::new()),
            fallback_shared: Arc::new(LoadedTerrain::fallback(DEFAULT_TERRAIN_ID)),
            available_terrains: ids,
        }
    }

    pub async fn get_or_load(&self, raw_id: &str) -> Arc<LoadedTerrain> {
        let resolved = crate::state::terrain_id_for_region(raw_id);
        let id = resolved.as_str();
        if let Some(hit) = self.cache.read().await.get(id) {
            return hit.clone();
        }
        let safe = !id.is_empty()
            && id.len() <= 64
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !safe {
            return self.fallback_shared.clone();
        }
        if let Some(dir) = &self.terrains_dir {
            let candidate = dir.join(format!("{id}.zip"));
            if candidate.is_file() {
                let id_owned = id.to_string();
                let loaded = tokio::task::spawn_blocking(move || {
                    LoadedTerrain::load_from_zip(&id_owned, &candidate)
                })
                .await;
                match loaded {
                    Ok(Ok(t)) => {
                        tracing::info!(
                            terrain = %t.id,
                            width = t.width,
                            height = t.height,
                            "loaded terrain archive"
                        );
                        let arc = Arc::new(t);
                        self.cache.write().await.insert(id.to_string(), arc.clone());
                        return arc;
                    }
                    Ok(Err(err)) => {
                        tracing::warn!(%id, %err, "terrain zip load failed; using shared fallback");
                    }
                    Err(err) => {
                        tracing::warn!(%id, %err, "terrain zip task panicked; using shared fallback");
                    }
                }
            }
        }
        // Do NOT insert fallback/nonexistent IDs into `cache` so untrusted strings cannot grow memory.
        self.fallback_shared.clone()
    }

    pub fn list_available_terrains(&self) -> Vec<String> {
        self.available_terrains.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn load_from_zip_rejects_out_of_bounds_dimensions() {
        let path = std::env::temp_dir().join(format!(
            "durango_terrain_dim_{}.zip",
            uuid::Uuid::new_v4().simple()
        ));
        {
            let file = File::create(&path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            zw.start_file("info.yml", SimpleFileOptions::default()).unwrap();
            zw.write_all(br#"{"tile_count":[8192,8192],"entry_points":[[10,10]]}"#)
                .unwrap();
            zw.finish().unwrap();
        }
        let err = LoadedTerrain::load_from_zip("huge", &path).unwrap_err();
        assert!(err.contains("out of bounds"), "unexpected err: {err}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn load_from_zip_accepts_valid_minimal_archive() {
        let path = std::env::temp_dir().join(format!(
            "durango_terrain_ok_{}.zip",
            uuid::Uuid::new_v4().simple()
        ));
        {
            let file = File::create(&path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            zw.start_file("info.yml", SimpleFileOptions::default()).unwrap();
            zw.write_all(br#"{"tile_count":[64,64],"entry_points":[[12,14]]}"#)
                .unwrap();
            zw.finish().unwrap();
        }
        let loaded = LoadedTerrain::load_from_zip("small_ok", &path).unwrap();
        assert_eq!(loaded.width, 64);
        assert_eq!(loaded.height, 64);
        assert_eq!(loaded.entry_tile, (12, 14));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unstable_terrain_has_craters_in_fallback_and_zip() {
        let fb = LoadedTerrain::fallback("unstable-savanna-lv15-01");
        assert!(!fb.pois.craters.is_empty(), "synthetic unstable terrain must have >=1 crater");
        let tamed = LoadedTerrain::fallback("pe10gr_1");
        assert!(tamed.pois.craters.is_empty(), "pe* starter terrain should not inject craters");

        let zip_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.work/data/terrains/ri15sv01.zip");
        if zip_path.is_file() {
            let ri15 = LoadedTerrain::load_from_zip("ri15sv01", &zip_path).unwrap();
            assert!(!ri15.pois.craters.is_empty(), "ri15sv01 must synthesize craters when empty");
            for &(cx, cy) in &ri15.pois.craters {
                assert!(ri15.is_dry_land(cx, cy), "crater at ({cx}, {cy}) must be on dry land");
            }
        }
    }

    #[test]
    fn unstable_terrain_injects_crater_15002_and_warphole_15001_naturals() {
        let verify = |t: &LoadedTerrain, label: &str| {
            for &(cx, cy) in &t.pois.craters {
                let hit = t.natural_tiles.iter().find(|(&(nx, ny), &et)| {
                    et == 15002
                        && (i32::from(nx) - i32::from(cx)).abs() <= 4
                        && (i32::from(ny) - i32::from(cy)).abs() <= 4
                });
                let (nx, ny) = *hit.unwrap_or_else(|| {
                    panic!("{label}: missing 15002 crater natural near crater ({cx}, {cy})")
                }).0;
                let garden = t.chunk_garden((nx / 16) as u8, (ny / 16) as u8);
                assert!(
                    garden.as_chunks::<6>().0.iter().any(|r| {
                        u16::from_le_bytes([r[0], r[1]]) == nx
                            && u16::from_le_bytes([r[2], r[3]]) == ny
                            && u16::from_le_bytes([r[4], r[5]]) == 15002
                    }),
                    "{label}: chunk_garden missing 15002 record at ({nx}, {ny})"
                );
                let mut removed = HashSet::new();
                removed.insert((nx, ny));
                let filtered = t.chunk_garden_excluding((nx / 16) as u8, (ny / 16) as u8, &removed);
                assert!(
                    filtered.as_chunks::<6>().0.iter().any(|r| {
                        u16::from_le_bytes([r[0], r[1]]) == nx
                            && u16::from_le_bytes([r[2], r[3]]) == ny
                            && u16::from_le_bytes([r[4], r[5]]) == 15002
                    }),
                    "{label}: chunk_garden_excluding must never strip permanent 15002 POI natural"
                );
            }
            for &(wx, wy) in &t.pois.warpholes {
                let hit = t.natural_tiles.iter().find(|(&(nx, ny), &et)| {
                    et == 15001
                        && (i32::from(nx) - i32::from(wx)).abs() <= 6
                        && (i32::from(ny) - i32::from(wy)).abs() <= 6
                });
                let (nx, ny) = *hit.unwrap_or_else(|| {
                    panic!("{label}: missing 15001 warphole natural near warphole ({wx}, {wy})")
                }).0;
                let garden = t.chunk_garden((nx / 16) as u8, (ny / 16) as u8);
                assert!(
                    garden.as_chunks::<6>().0.iter().any(|r| {
                        u16::from_le_bytes([r[0], r[1]]) == nx
                            && u16::from_le_bytes([r[2], r[3]]) == ny
                            && u16::from_le_bytes([r[4], r[5]]) == 15001
                    }),
                    "{label}: chunk_garden missing 15001 record at ({nx}, {ny})"
                );
            }
        };

        let fb = LoadedTerrain::fallback("unstable-tropical-story-ch1");
        verify(&fb, "fallback");

        let zip_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.work/data/terrains/ri18tp01.zip");
        if zip_path.is_file() {
            let ri18 = LoadedTerrain::load_from_zip("ri18tp01", &zip_path).unwrap();
            assert!(!ri18.pois.craters.is_empty());
            assert!(!ri18.pois.warpholes.is_empty());
            verify(&ri18, "ri18tp01");
        }
    }
}
