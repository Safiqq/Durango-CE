use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

pub const WORLD_UNITS_PER_TILE: f32 = 200.0;
/// Maximum bot speed stays well below `LiveClient::accept_move`'s 1800 units/s threshold.
pub const MAX_BOT_SPEED_UNITS_PER_SEC: f32 = 1300.0;
pub const MIN_BOT_SPEED_UNITS_PER_SEC: f32 = 700.0;

/// Terrain walkability query interface implemented by synthetic test grids and `LoadedTerrain`.
pub trait WalkableGrid: Send + Sync {
    fn width(&self) -> u16;
    fn height(&self) -> u16;
    fn is_dry_land(&self, tx: u16, ty: u16) -> bool;
}

/// Simple fully-dry rectangular grid useful when no terrain zip is loaded locally.
#[derive(Debug, Clone, Copy)]
pub struct OpenGrid {
    pub width: u16,
    pub height: u16,
}

impl Default for OpenGrid {
    fn default() -> Self {
        Self {
            width: 512,
            height: 512,
        }
    }
}

impl WalkableGrid for OpenGrid {
    fn width(&self) -> u16 {
        self.width
    }

    fn height(&self) -> u16 {
        self.height
    }

    fn is_dry_land(&self, tx: u16, ty: u16) -> bool {
        tx >= 2 && ty >= 2 && tx + 2 < self.width && ty + 2 < self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Waypoint {
    pub x: f32,
    pub y: f32,
    pub tile_x: u16,
    pub tile_y: u16,
    pub dt_secs: f32,
    pub sprint: bool,
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct OpenNode {
    f_cost: u32,
    g_cost: u32,
    x: u16,
    y: u16,
}

impl Ord for OpenNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f_cost
            .cmp(&self.f_cost)
            .then_with(|| other.g_cost.cmp(&self.g_cost))
            .then_with(|| self.x.cmp(&other.x))
            .then_with(|| self.y.cmp(&other.y))
    }
}

impl PartialOrd for OpenNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn world_to_tile(grid: &dyn WalkableGrid, wx: f32, wy: f32) -> (u16, u16) {
    let w = grid.width().max(1);
    let h = grid.height().max(1);
    let tx = (wx / WORLD_UNITS_PER_TILE)
        .round()
        .clamp(0.0, f32::from(w - 1)) as u16;
    let ty = (wy / WORLD_UNITS_PER_TILE)
        .round()
        .clamp(0.0, f32::from(h - 1)) as u16;
    (tx, ty)
}

pub fn tile_to_world(tx: u16, ty: u16) -> (f32, f32) {
    (
        f32::from(tx) * WORLD_UNITS_PER_TILE,
        f32::from(ty) * WORLD_UNITS_PER_TILE,
    )
}

/// Finds the closest dry-land tile within `max_radius` tiles using concentric ring scan.
pub fn find_nearest_dry_tile(
    grid: &dyn WalkableGrid,
    origin: (u16, u16),
    max_radius: u16,
) -> Option<(u16, u16)> {
    let w = grid.width();
    let h = grid.height();
    if origin.0 < w && origin.1 < h && grid.is_dry_land(origin.0, origin.1) {
        return Some(origin);
    }
    let ox = i32::from(origin.0);
    let oy = i32::from(origin.1);
    for r in 1..=i32::from(max_radius) {
        let mut best: Option<((u16, u16), i32)> = None;
        for dx in -r..=r {
            for dy in -r..=r {
                if dx.abs().max(dy.abs()) != r {
                    continue;
                }
                let nx = ox + dx;
                let ny = oy + dy;
                if nx < 0 || ny < 0 || nx >= i32::from(w) || ny >= i32::from(h) {
                    continue;
                }
                let (ux, uy) = (nx as u16, ny as u16);
                if !grid.is_dry_land(ux, uy) {
                    continue;
                }
                let d2 = dx * dx + dy * dy;
                if best.is_none_or(|(_, bd2)| d2 < bd2) {
                    best = Some(((ux, uy), d2));
                }
            }
        }
        if let Some((pt, _)) = best {
            return Some(pt);
        }
    }
    None
}

fn octile_heuristic(ax: u16, ay: u16, bx: u16, by: u16) -> u32 {
    let dx = ax.abs_diff(bx) as u32;
    let dy = ay.abs_diff(by) as u32;
    let (mn, mx) = if dx < dy { (dx, dy) } else { (dy, dx) };
    mx * 100 + mn * 41
}

/// Checks whether a straight line in world coordinates passes solely over dry tiles.
pub fn line_is_dry(grid: &dyn WalkableGrid, ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    let dist = (bx - ax).hypot(by - ay);
    let steps = ((dist / (WORLD_UNITS_PER_TILE * 0.4)).ceil() as usize).max(1);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let px = ax + (bx - ax) * t;
        let py = ay + (by - ay) * t;
        let (tx, ty) = world_to_tile(grid, px, py);
        if !grid.is_dry_land(tx, ty) {
            return false;
        }
    }
    true
}

/// Computes an 8-directional A* tile path preventing diagonal corner cutting.
pub fn find_tile_path(
    grid: &dyn WalkableGrid,
    start: (u16, u16),
    goal: (u16, u16),
    max_expansions: usize,
) -> Option<Vec<(u16, u16)>> {
    let s = find_nearest_dry_tile(grid, start, 16)?;
    let g = find_nearest_dry_tile(grid, goal, 16)?;
    if s == g {
        return Some(vec![s]);
    }
    let w = i32::from(grid.width());
    let h = i32::from(grid.height());

    let mut open = BinaryHeap::new();
    let mut g_scores: HashMap<(u16, u16), u32> = HashMap::new();
    let mut came_from: HashMap<(u16, u16), (u16, u16)> = HashMap::new();

    g_scores.insert(s, 0);
    open.push(OpenNode {
        f_cost: octile_heuristic(s.0, s.1, g.0, g.1),
        g_cost: 0,
        x: s.0,
        y: s.1,
    });

    const DIRS: [(i32, i32, u32); 8] = [
        (1, 0, 100),
        (-1, 0, 100),
        (0, 1, 100),
        (0, -1, 100),
        (1, 1, 141),
        (1, -1, 141),
        (-1, 1, 141),
        (-1, -1, 141),
    ];

    let mut expansions = 0usize;
    let mut closest = s;
    let mut closest_h = octile_heuristic(s.0, s.1, g.0, g.1);

    while let Some(cur) = open.pop() {
        let cur_pt = (cur.x, cur.y);
        if cur_pt == g {
            return Some(reconstruct_path(&came_from, s, g));
        }
        if cur.g_cost > *g_scores.get(&cur_pt).unwrap_or(&u32::MAX) {
            continue;
        }
        expansions += 1;
        if expansions > max_expansions {
            return Some(reconstruct_path(&came_from, s, closest));
        }
        let h_cur = octile_heuristic(cur.x, cur.y, g.0, g.1);
        if h_cur < closest_h {
            closest_h = h_cur;
            closest = cur_pt;
        }

        for (dx, dy, step_cost) in DIRS {
            let nx = i32::from(cur.x) + dx;
            let ny = i32::from(cur.y) + dy;
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let (ux, uy) = (nx as u16, ny as u16);
            if !grid.is_dry_land(ux, uy) {
                continue;
            }
            // Prevent cutting diagonally across water/blocked corners
            if dx != 0 && dy != 0 {
                let Ok(ax1) = u16::try_from(i32::from(cur.x) + dx) else {
                    continue;
                };
                let Ok(ay2) = u16::try_from(i32::from(cur.y) + dy) else {
                    continue;
                };
                if !grid.is_dry_land(ax1, cur.y) || !grid.is_dry_land(cur.x, ay2) {
                    continue;
                }
            }
            let tentative_g = cur.g_cost + step_cost;
            let nxt = (ux, uy);
            if tentative_g < *g_scores.get(&nxt).unwrap_or(&u32::MAX) {
                came_from.insert(nxt, cur_pt);
                g_scores.insert(nxt, tentative_g);
                open.push(OpenNode {
                    f_cost: tentative_g + octile_heuristic(ux, uy, g.0, g.1),
                    g_cost: tentative_g,
                    x: ux,
                    y: uy,
                });
            }
        }
    }
    None
}

fn reconstruct_path(
    came_from: &HashMap<(u16, u16), (u16, u16)>,
    start: (u16, u16),
    end: (u16, u16),
) -> Vec<(u16, u16)> {
    let mut rev = vec![end];
    let mut cur = end;
    while cur != start {
        if let Some(&prev) = came_from.get(&cur) {
            rev.push(prev);
            cur = prev;
        } else {
            break;
        }
    }
    rev.reverse();
    rev
}

/// Line-of-sight string-pulling on tile path to eliminate staircase zig-zags.
fn string_pull(grid: &dyn WalkableGrid, path: &[(u16, u16)]) -> Vec<(f32, f32)> {
    if path.is_empty() {
        return Vec::new();
    }
    let world_pts: Vec<(f32, f32)> = path.iter().map(|&(tx, ty)| tile_to_world(tx, ty)).collect();
    if world_pts.len() <= 2 {
        return world_pts;
    }
    let mut pulled = vec![world_pts[0]];
    let mut i = 0usize;
    while i + 1 < world_pts.len() {
        let mut furthest = i + 1;
        for j in (i + 2)..world_pts.len() {
            if line_is_dry(grid, world_pts[i].0, world_pts[i].1, world_pts[j].0, world_pts[j].1) {
                furthest = j;
            }
        }
        pulled.push(world_pts[furthest]);
        i = furthest;
    }
    pulled
}

/// Plans human-like smoothed dry-land waypoints between two world positions.
/// Includes string-pulling, quadratic Bezier corner rounding, bounded meadow drift,
/// and stamina-paced sampling guaranteed to stay <= `MAX_BOT_SPEED_UNITS_PER_SEC` (1300 u/s).
pub fn plan_human_waypoints(
    grid: &dyn WalkableGrid,
    start_world: (f32, f32),
    goal_world: (f32, f32),
    stamina: f32,
    seed: u64,
) -> Vec<Waypoint> {
    let start_tile = world_to_tile(grid, start_world.0, start_world.1);
    let goal_tile = world_to_tile(grid, goal_world.0, goal_world.1);
    let Some(tile_path) = find_tile_path(grid, start_tile, goal_tile, 24_000) else {
        return Vec::new();
    };
    let anchor_pts = string_pull(grid, &tile_path);
    if anchor_pts.is_empty() {
        return Vec::new();
    }

    // Apply quadratic Bezier corner smoothing at vertices, validating dry land before accepting
    let mut smooth_pts: Vec<(f32, f32)> = Vec::new();
    smooth_pts.push(start_world);
    if anchor_pts.len() == 1 {
        smooth_pts.push(anchor_pts[0]);
    } else {
        for idx in 1..anchor_pts.len() {
            let p_prev = anchor_pts[idx - 1];
            let p_cur = anchor_pts[idx];
            if idx + 1 < anchor_pts.len() {
                let p_next = anchor_pts[idx + 1];
                let d1 = (p_cur.0 - p_prev.0).hypot(p_cur.1 - p_prev.1);
                let d2 = (p_next.0 - p_cur.0).hypot(p_next.1 - p_cur.1);
                let radius = d1.min(d2).min(240.0) * 0.35;
                if radius > 20.0 && d1 > 1.0 && d2 > 1.0 {
                    let q0 = (
                        p_cur.0 - (p_cur.0 - p_prev.0) / d1 * radius,
                        p_cur.1 - (p_cur.1 - p_prev.1) / d1 * radius,
                    );
                    let q2 = (
                        p_cur.0 + (p_next.0 - p_cur.0) / d2 * radius,
                        p_cur.1 + (p_next.1 - p_cur.1) / d2 * radius,
                    );
                    let mut bez_ok = true;
                    let mut samples = Vec::with_capacity(3);
                    for s in [0.25f32, 0.5, 0.75] {
                        let inv = 1.0 - s;
                        let bx = inv * inv * q0.0 + 2.0 * inv * s * p_cur.0 + s * s * q2.0;
                        let by = inv * inv * q0.1 + 2.0 * inv * s * p_cur.1 + s * s * q2.1;
                        let (tx, ty) = world_to_tile(grid, bx, by);
                        if !grid.is_dry_land(tx, ty) {
                            bez_ok = false;
                            break;
                        }
                        samples.push((bx, by));
                    }
                    if bez_ok {
                        smooth_pts.extend(samples);
                        continue;
                    }
                }
            }
            smooth_pts.push(p_cur);
        }
    }

    // Stamina-driven speed selection (sprint if stamina > 40, walk conservatively otherwise)
    let sprint = stamina > 42.0;
    let speed = if sprint {
        1120.0f32 // 5.6 tiles/s (safely under 1800 u/s)
    } else {
        760.0f32 // 3.8 tiles/s
    }
    .clamp(MIN_BOT_SPEED_UNITS_PER_SEC, MAX_BOT_SPEED_UNITS_PER_SEC);

    // Resample polyline into regular ~0.22s steps with bounded natural lateral sway (validated on dry land)
    let total_dist: f32 = smooth_pts
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum();
    if total_dist < 15.0 {
        let (tx, ty) = world_to_tile(grid, anchor_pts.last().copied().unwrap_or(start_world).0, anchor_pts.last().copied().unwrap_or(start_world).1);
        return vec![Waypoint {
            x: anchor_pts.last().copied().unwrap_or(start_world).0,
            y: anchor_pts.last().copied().unwrap_or(start_world).1,
            tile_x: tx,
            tile_y: ty,
            dt_secs: 0.2,
            sprint: false,
        }];
    }

    let step_dist = speed * 0.22;
    let drift_phase = ((seed & 0xff) as f32 / 255.0) * std::f32::consts::TAU;
    let sway_amp = if total_dist > 1000.0 { 70.0 } else { 25.0 };

    let mut waypoints = Vec::new();
    let mut prev = smooth_pts[0];
    let mut walked = 0.0f32;

    for seg in smooth_pts.windows(2) {
        let a = seg[0];
        let b = seg[1];
        let seg_len = (b.0 - a.0).hypot(b.1 - a.1);
        if seg_len < 1.0 {
            continue;
        }
        let ux = (b.0 - a.0) / seg_len;
        let uy = (b.1 - a.1) / seg_len;
        let nx = -uy;
        let ny = ux;
        let sub_steps = ((seg_len / step_dist).ceil() as usize).max(1);
        for s in 1..=sub_steps {
            let t = (s as f32) / (sub_steps as f32);
            let raw_x = a.0 + (b.0 - a.0) * t;
            let raw_y = a.1 + (b.1 - a.1) * t;
            walked += seg_len / (sub_steps as f32);
            let progress = (walked / total_dist).clamp(0.0, 1.0);
            // Taper sway to 0 at start & finish so target alignment stays exact
            let envelope = (progress * std::f32::consts::PI).sin();
            let sway = (walked * 0.004 + drift_phase).sin() * sway_amp * envelope;
            let cand = (raw_x + nx * sway, raw_y + ny * sway);
            let (ctx, cty) = world_to_tile(grid, cand.0, cand.1);
            let (fx, fy, ftx, fty) = if grid.is_dry_land(ctx, cty) {
                (cand.0, cand.1, ctx, cty)
            } else {
                let (rtx, rty) = world_to_tile(grid, raw_x, raw_y);
                if grid.is_dry_land(rtx, rty) {
                    (raw_x, raw_y, rtx, rty)
                } else {
                    continue;
                }
            };
            let d = (fx - prev.0).hypot(fy - prev.1);
            let dt = (d / speed).max(0.16);
            prev = (fx, fy);
            waypoints.push(Waypoint {
                x: fx,
                y: fy,
                tile_x: ftx,
                tile_y: fty,
                dt_secs: dt,
                sprint,
            });
        }
    }

    waypoints
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RiverGrid {
        w: u16,
        h: u16,
        bridge_y: u16,
    }

    impl WalkableGrid for RiverGrid {
        fn width(&self) -> u16 {
            self.w
        }
        fn height(&self) -> u16 {
            self.h
        }
        fn is_dry_land(&self, tx: u16, ty: u16) -> bool {
            if tx < 2 || ty < 2 || tx + 2 >= self.w || ty + 2 >= self.h {
                return false;
            }
            // Water barrier along x = 20..=21 except narrow bridge around bridge_y..=bridge_y+1
            if (tx == 20 || tx == 21) && !(ty >= self.bridge_y && ty <= self.bridge_y + 1) {
                return false;
            }
            true
        }
    }

    #[test]
    fn astar_routes_around_water_via_bridge_and_keeps_all_waypoints_dry_and_bounded() {
        let grid = RiverGrid {
            w: 48,
            h: 48,
            bridge_y: 30,
        };
        let start = tile_to_world(10, 12);
        let goal = tile_to_world(34, 12);
        let wps = plan_human_waypoints(&grid, start, goal, 85.0, 42);
        assert!(!wps.is_empty());

        let mut prev = start;
        let mut crossed_bridge = false;
        for wp in &wps {
            assert!(
                grid.is_dry_land(wp.tile_x, wp.tile_y),
                "waypoint ({}, {}) stepped into water",
                wp.tile_x,
                wp.tile_y
            );
            if (wp.tile_x == 20 || wp.tile_x == 21)
                && wp.tile_y >= 29
                && wp.tile_y <= 32
            {
                crossed_bridge = true;
            }
            let dist = (wp.x - prev.0).hypot(wp.y - prev.1);
            let eff_speed = dist / wp.dt_secs.max(0.05);
            assert!(
                eff_speed <= 1650.0,
                "bot speed {eff_speed} exceeded safe cap (<1800)"
            );
            prev = (wp.x, wp.y);
        }
        assert!(crossed_bridge, "path should cross the dry bridge");
        let last = wps.last().unwrap();
        assert!((last.x - goal.0).hypot(last.y - goal.1) <= 260.0);
    }
}
