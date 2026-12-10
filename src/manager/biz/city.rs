//! Focus City (Life OS M6b): the building a focus session makes, and where it stands.
//! Pure: no IO. The catalog is data (`catalog/buildings.json`), built into the binary.

use std::collections::HashSet;
use std::sync::OnceLock;

use serde::Deserialize;

/// Sessions planned shorter than this build nothing and leave no ruin.
pub const MIN_PLANNED_MINUTES: i32 = 10;
/// Giving up within this grace (a misclick) leaves no ruin.
pub const RUIN_GRACE_SECONDS: i64 = 60;
/// City blocks are this many lots wide; roads run between blocks, so no building straddles one.
pub const BLOCK: i32 = 3;
/// The ruin a given-up session leaves.
pub const RUIN: &str = "ruin";
/// Pauses a focus session may take while the city is on, and how long each may last before the
/// timer resumes by itself (a pause can't be a way around "no early finish").
pub const MAX_PAUSES: i32 = 1;
pub const MAX_PAUSE_SECONDS: i64 = 5 * 60;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Template {
    pub key: String,
    pub tier: i32,
    pub min_minutes: i32,
    pub width: i32,
    pub depth: i32,
    pub unlock_minutes: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Group {
    pub key: String,
    pub tiers: Vec<Template>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    pub version: i32,
    pub groups: Vec<Group>,
}

pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../../catalog/buildings.json"))
            .expect("catalog/buildings.json is valid")
    })
}

impl Catalog {
    pub fn group(&self, key: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.key == key)
    }

    /// A known group, or the first one ("home").
    pub fn group_or_default(&self, key: &str) -> &Group {
        self.group(key).unwrap_or(&self.groups[0])
    }

    pub fn template(&self, key: &str) -> Option<(&Group, &Template)> {
        self.groups
            .iter()
            .find_map(|g| g.tiers.iter().find(|t| t.key == key).map(|t| (g, t)))
    }
}

/// The largest building of `group` that `elapsed_minutes` of focus pays for, among those unlocked
/// by `total_minutes` of earlier focus. None under the minimum.
pub fn pick(group: &Group, elapsed_minutes: i32, total_minutes: i32) -> Option<&Template> {
    group
        .tiers
        .iter()
        .filter(|t| t.min_minutes <= elapsed_minutes && t.unlock_minutes <= total_minutes)
        .max_by_key(|t| t.tier)
}

/// The n-th lot of a square spiral around (0, 0): rings outwards, each walked clockwise.
pub fn spiral(n: u32) -> (i32, i32) {
    if n == 0 {
        return (0, 0);
    }
    // Ring r holds 8r lots; rings 1..r hold (2r+1)^2 - 1.
    let mut r = 1i32;
    while ((2 * r + 1) * (2 * r + 1) - 1) < n as i32 {
        r += 1;
    }
    let before = (2 * r - 1) * (2 * r - 1) - 1;
    let k = n as i32 - before - 1; // 0..8r
    let side = 2 * r;
    match k / side {
        0 => (-r + 1 + k, -r),             // top edge, left → right
        1 => (r, -r + 1 + (k - side)),     // right edge, top → bottom
        2 => (r - 1 - (k - 2 * side), r),  // bottom edge, right → left
        _ => (-r, r - 1 - (k - 3 * side)), // left edge, bottom → top
    }
}

/// The cells a building of `w`×`d` covers from (x, y).
pub fn cells(x: i32, y: i32, w: i32, d: i32) -> Vec<(i32, i32)> {
    (0..w)
        .flat_map(|i| (0..d).map(move |j| (x + i, y + j)))
        .collect()
}

/// Inside one block (roads run between blocks).
pub fn within_block(x: i32, y: i32, w: i32, d: i32) -> bool {
    x.div_euclid(BLOCK) == (x + w - 1).div_euclid(BLOCK)
        && y.div_euclid(BLOCK) == (y + d - 1).div_euclid(BLOCK)
}

/// Whether a building fits at (x, y) given the occupied cells.
pub fn fits(occupied: &HashSet<(i32, i32)>, x: i32, y: i32, w: i32, d: i32) -> bool {
    within_block(x, y, w, d) && cells(x, y, w, d).iter().all(|c| !occupied.contains(c))
}

/// The first spiral lot where a `w`×`d` building fits.
pub fn allocate(occupied: &HashSet<(i32, i32)>, w: i32, d: i32) -> (i32, i32) {
    (0u32..)
        .map(spiral)
        .find(|&(x, y)| fits(occupied, x, y, w, d))
        .expect("the plane is infinite")
}

/// What a closed focus session leaves in the city (owner's decision, 2026-12-02): a building only
/// when it ran its full planned time (no early finish), a ruin when it was given up or cut short
/// after the grace minute, nothing otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Build,
    Ruin,
}

pub fn outcome(kind: &str, status: &str, planned_minutes: i32, elapsed_seconds: i64) -> Outcome {
    if kind != "focus" || planned_minutes < MIN_PLANNED_MINUTES {
        return Outcome::Nothing;
    }
    let complete = elapsed_seconds >= planned_minutes as i64 * 60;
    match status {
        "done" if complete => Outcome::Build,
        "done" | "cancelled" if elapsed_seconds >= RUIN_GRACE_SECONDS => Outcome::Ruin,
        _ => Outcome::Nothing,
    }
}

/// A stable 32-bit seed from a session id (FNV-1a): the same session always looks the same.
pub fn seed_of(id: &str) -> u32 {
    id.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ b as u32).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        let c = catalog();
        assert!(c.groups.len() >= 5);
        let mut keys = HashSet::new();
        for g in &c.groups {
            assert_eq!(
                g.tiers.iter().filter(|t| t.min_minutes == 10).count(),
                1,
                "{}",
                g.key
            );
            assert!(g.tiers.iter().any(|t| t.unlock_minutes == 0 && t.tier == 1));
            for t in &g.tiers {
                assert!(keys.insert(t.key.clone()), "duplicate {}", t.key);
                assert!(t.width <= BLOCK && t.depth <= BLOCK);
            }
        }
        assert!(!keys.contains(RUIN));
    }

    #[test]
    fn picks_by_minutes_and_unlocks() {
        let home = catalog().group_or_default("home");
        let key = |m, total| pick(home, m, total).map(|t| t.key.as_str());
        assert_eq!(key(9, 0), None);
        assert_eq!(key(10, 0), Some("hut"));
        assert_eq!(key(24, 0), Some("hut"));
        assert_eq!(key(25, 0), Some("townhouse"));
        assert_eq!(key(120, 0), Some("apartment"), "big ones need hours first");
        assert_eq!(key(120, 6000), Some("skyscraper"));
        assert_eq!(key(119, 99_999), Some("tower"));
        assert_eq!(catalog().group_or_default("nope").key, "home");
    }

    #[test]
    fn spiral_visits_every_lot_once() {
        let lots: Vec<_> = (0..121).map(spiral).collect();
        let set: HashSet<_> = lots.iter().copied().collect();
        assert_eq!(set.len(), 121);
        assert!(set.iter().all(|(x, y)| x.abs() <= 5 && y.abs() <= 5));
        assert_eq!(&lots[..3], &[(0, 0), (0, -1), (1, -1)]);
    }

    #[test]
    fn big_buildings_stay_in_a_block_and_never_overlap() {
        let mut occ = HashSet::new();
        for (w, d) in [(1, 1), (2, 2), (2, 1), (2, 2), (1, 1), (2, 2)] {
            let (x, y) = allocate(&occ, w, d);
            assert!(within_block(x, y, w, d));
            for c in cells(x, y, w, d) {
                assert!(occ.insert(c), "overlap at {c:?}");
            }
        }
        assert!(!within_block(2, 0, 2, 1), "crosses the road at x = 3");
        assert!(within_block(-3, -3, 2, 2));
        assert_eq!(seed_of("abc"), seed_of("abc"));
        use Outcome::*;
        assert_eq!(outcome("focus", "done", 25, 1500), Build);
        assert_eq!(
            outcome("focus", "done", 25, 1499),
            Ruin,
            "a stale pause cut it short"
        );
        assert_eq!(outcome("focus", "cancelled", 25, 61), Ruin);
        assert_eq!(
            outcome("focus", "cancelled", 25, 59),
            Nothing,
            "grace minute"
        );
        assert_eq!(outcome("focus", "done", 9, 540), Nothing);
        assert_eq!(outcome("short_break", "done", 10, 600), Nothing);
        assert_ne!(seed_of("abc"), seed_of("abd"));
        // The web draws construction sites with the same seed (web/lib/focus/city/prng.ts).
        assert_eq!(seed_of("abc"), 0x1a47_e90b);
    }
}
