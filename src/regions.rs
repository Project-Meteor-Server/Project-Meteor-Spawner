// Spawn region files, one zone each, as Meteor loads them from Data/spawn_regions.

use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

// A number written the way the files already have it: whole values without ".0".
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(transparent)]
pub struct Num(pub f64);

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.fract() == 0.0 && self.0.abs() < 1e15 {
            s.serialize_i64(self.0 as i64)
        } else {
            s.serialize_f64(self.0)
        }
    }
}

pub type Point = [Num; 2];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Nm {
    pub actor_class_id: u32,
    #[serde(default)]
    pub pool_id: Option<u32>,
    pub name: String,
    pub chance: Num,
    pub min_level: u32,
    pub max_level: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    pub id: String,
    pub name: String,
    pub actor_class_id: u32,
    #[serde(default)]
    pub pool_id: Option<u32>,
    pub polygon: Vec<Point>,
    #[serde(default)]
    pub y_range: Option<[Num; 2]>,
    pub max_up: u32,
    pub min_level: u32,
    pub max_level: u32,
    pub respawn: u32,
    #[serde(default)]
    pub nm: Vec<Nm>,
    // Where the region came from. Kept as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Doc {
    pub version: u32,
    pub zone_id: u32,
    pub zone_name: String,
    pub regions: Vec<Region>,
}

impl Doc {
    pub fn empty(zone_id: u32, zone_name: &str) -> Doc {
        Doc {
            version: 1,
            zone_id,
            zone_name: zone_name.to_string(),
            regions: Vec::new(),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Doc, String> {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    }

    // One space of indent and a final newline, matching the files already in the repo.
    #[allow(
        clippy::expect_used,
        reason = "writing these plain fields to memory cannot fail"
    )]
    pub fn to_json(&self) -> String {
        let mut out = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
        self.serialize(&mut ser).expect("region doc serializes");
        out.push(b'\n');
        String::from_utf8(out).expect("json is utf-8")
    }
}

impl Region {
    pub fn new(
        id: String,
        name: &str,
        actor_class_id: u32,
        pool_id: Option<u32>,
        polygon: Vec<[f64; 2]>,
        y_range: [f64; 2],
    ) -> Region {
        Region {
            id,
            name: name.to_string(),
            actor_class_id,
            pool_id,
            polygon: polygon
                .into_iter()
                .map(|p| [Num(round2(p[0])), Num(round2(p[1]))])
                .collect(),
            y_range: Some([Num(round2(y_range[0])), Num(round2(y_range[1]))]),
            max_up: 3,
            min_level: 1,
            max_level: 1,
            respawn: 90,
            nm: Vec::new(),
            source: None,
        }
    }

    pub fn points(&self) -> Vec<[f64; 2]> {
        self.polygon.iter().map(|p| [p[0].0, p[1].0]).collect()
    }

    // The height the region sits near, for picking a floor where several overlap.
    pub fn y_hint(&self) -> Option<f64> {
        self.y_range.map(|r| f64::midpoint(r[0].0, r[1].0))
    }

    // The height band, unless it is the "unknown" 0..0.
    pub fn band(&self) -> Option<[f64; 2]> {
        self.y_range
            .map(|r| [r[0].0, r[1].0])
            .filter(|r| r[0] != 0.0 || r[1] != 0.0)
    }

    // Spawn rows the region was built from.
    pub fn source_bnpc_ids(&self) -> Vec<u32> {
        self.source
            .as_ref()
            .and_then(|s| s.get("bnpcIds"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_u64().map(|n| n as u32))
                    .collect()
            })
            .unwrap_or_default()
    }

    // Every NM's chance added up, 1 being every spawn.
    pub fn nm_share(&self) -> f64 {
        self.nm.iter().map(|n| n.chance.0).sum()
    }

    pub fn issues(&self) -> Vec<Issue> {
        let found = [
            (self.polygon.len() < 3, Issue::FewPoints),
            (self.max_up < 1, Issue::NoMaxUp),
            (self.min_level > self.max_level, Issue::LevelsCrossed),
            (self.nm_share() > 1.0, Issue::ChancesOver),
        ];
        let found = found.into_iter().filter(|(is, _)| *is);
        found.map(|(_, issue)| issue).collect()
    }
}

// A problem the server would trip on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Issue {
    FewPoints,
    NoMaxUp,
    LevelsCrossed,
    ChancesOver,
}

impl Issue {
    // How many things a region is checked for.
    pub const COUNT: usize = 4;

    pub fn text(self) -> &'static str {
        match self {
            Issue::FewPoints => "needs at least 3 points",
            Issue::NoMaxUp => "max up must be at least 1",
            Issue::LevelsCrossed => "min level is above max level",
            Issue::ChancesOver => "NM chances add up to more than 100%",
        }
    }
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn point_in_polygon(x: f64, z: f64, poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        let [xi, zi] = poly[i];
        let [xj, zj] = poly[j];
        if (zi > z) != (zj > z) && x < (xj - xi) * (z - zi) / (zj - zi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn polygon_area(poly: &[[f64; 2]]) -> f64 {
    let mut a = 0.0;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        a += (poly[j][0] + poly[i][0]) * (poly[j][1] - poly[i][1]);
        j = i;
    }
    (a / 2.0).abs()
}

// x0, x1, z0, z1
pub fn polygon_bounds(poly: &[[f64; 2]]) -> [f64; 4] {
    let mut b = [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in poly {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].max(p[0]);
        b[2] = b[2].min(p[1]);
        b[3] = b[3].max(p[1]);
    }
    b
}

pub fn centroid(poly: &[[f64; 2]]) -> [f64; 2] {
    let n = poly.len().max(1) as f64;
    let (x, z) = poly
        .iter()
        .fold((0.0, 0.0), |(x, z), p| (x + p[0], z + p[1]));
    [x / n, z / n]
}

// Closest point on segment ab to p, and its squared distance.
pub fn closest_on_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> ([f64; 2], f64) {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let len = dx * dx + dz * dz;
    let t = if len > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dz) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = [a[0] + dx * t, a[1] + dz * t];
    (q, (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2))
}

pub struct Sample {
    pub x: f64,
    pub z: f64,
}

// Seeded so preview mobs keep their spots between frames and reloads.
struct Rng(u32);

impl Rng {
    fn new(seed: &str) -> Rng {
        let mut s = 0u32;
        for c in seed.encode_utf16() {
            s = (s ^ u32::from(c)).wrapping_mul(2_654_435_761);
        }
        Rng(s)
    }

    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

// `count` points inside the region, spread apart.
pub fn sample_points(region: &Region, count: usize) -> Vec<Sample> {
    let poly = region.points();
    if poly.len() < 3 || count == 0 {
        return Vec::new();
    }
    let b = polygon_bounds(&poly);
    let mut rng = Rng::new(&format!(
        "{}:{}:{:.1}:{:.1}",
        region.id,
        poly.len(),
        b[0],
        b[2]
    ));
    let min_gap = (polygon_area(&poly) / count as f64).sqrt() * 0.5;
    let mut out: Vec<Sample> = Vec::new();
    let mut tries = 0;
    while out.len() < count && tries < count * 60 {
        let x = b[0] + rng.next() * (b[1] - b[0]);
        let z = b[2] + rng.next() * (b[3] - b[2]);
        let gap = if tries < count * 30 { min_gap } else { 0.0 };
        tries += 1;
        if !point_in_polygon(x, z, &poly)
            || out
                .iter()
                .any(|p| (p.x - x).powi(2) + (p.z - z).powi(2) < gap * gap)
        {
            continue;
        }
        out.push(Sample { x, z });
    }
    out
}

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "these values are exact")]
mod tests {
    use super::*;

    const FILE: &str = "{\n \"version\": 1,\n \"zoneId\": 128,\n \"zoneName\": \"sea0Field01\",\n \"regions\": [\n  {\n   \"id\": \"b1\",\n   \"name\": \"Chigoe\",\n   \"actorClassId\": 2105601,\n   \"poolId\": null,\n   \"polygon\": [\n    [\n     90,\n     -52.5\n    ],\n    [\n     94.5,\n     -52.5\n    ],\n    [\n     94.5,\n     -51\n    ]\n   ],\n   \"yRange\": [\n    51.25,\n    62.14\n   ],\n   \"maxUp\": 13,\n   \"minLevel\": 30,\n   \"maxLevel\": 32,\n   \"respawn\": 60,\n   \"nm\": [\n    {\n     \"actorClassId\": 2102010,\n     \"poolId\": 100394,\n     \"name\": \"Gluttonous Gertrude\",\n     \"chance\": 0.05,\n     \"minLevel\": 42,\n     \"maxLevel\": 47\n    }\n   ],\n   \"source\": {\n    \"groupId\": 7,\n    \"bnpcIds\": [\n     3,\n     4\n    ],\n    \"navmeshCoverage\": 1\n   }\n  }\n ]\n}\n";

    #[test]
    fn a_file_comes_back_out_byte_for_byte() {
        let doc = Doc::parse(FILE.as_bytes()).unwrap();
        assert_eq!(doc.to_json(), FILE);
        assert_eq!(doc.regions[0].source_bnpc_ids(), vec![3, 4]);
    }

    #[test]
    fn polygon_helpers() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert!(point_in_polygon(5.0, 5.0, &square));
        assert!(!point_in_polygon(11.0, 5.0, &square));
        assert_eq!(polygon_area(&square), 100.0);
        assert_eq!(centroid(&square), [5.0, 5.0]);
        assert_eq!(
            closest_on_segment([5.0, -3.0], square[0], square[1]),
            ([5.0, 0.0], 9.0)
        );
    }

    #[test]
    fn samples_stay_inside_and_repeat() {
        let r = Region::new(
            "r1".into(),
            "x",
            1,
            None,
            vec![[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]],
            [0.0, 1.0],
        );
        let a = sample_points(&r, 8);
        let b = sample_points(&r, 8);
        assert_eq!(a.len(), 8);
        assert!(a.iter().all(|p| point_in_polygon(p.x, p.z, &r.points())));
        assert!(a.iter().zip(&b).all(|(p, q)| p.x == q.x && p.z == q.z));
    }

    #[test]
    fn issues_name_what_the_server_would_reject() {
        let mut r = Region::new(
            "r1".into(),
            "x",
            1,
            None,
            vec![[0.0, 0.0], [1.0, 0.0]],
            [0.0, 0.0],
        );
        r.min_level = 5;
        assert_eq!(r.issues(), [Issue::FewPoints, Issue::LevelsCrossed]);
        assert_eq!(
            r.issues()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["needs at least 3 points", "min level is above max level"]
        );
        assert_eq!(r.band(), None);
    }
}
