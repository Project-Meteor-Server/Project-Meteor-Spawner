// What the inspector says: a region in a sentence, and a zone in totals.

use crate::data::LegacySpawn;
use crate::regions::{Issue, Region};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Plain,
    Strong,
    Mention,
    Danger,
}

// A run of the sentence in one tone.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Span {
    pub text: String,
    pub tone: Tone,
}

fn span(tone: Tone, text: impl Into<String>) -> Span {
    Span {
        text: text.into(),
        tone,
    }
}

// What the region does, in words. A problem that stops it spawning is said in place of the rest.
// `class` is the class's name, or None when the catalog does not have the class.
pub fn sentence(region: &Region, class: Option<&str>) -> Vec<Span> {
    use Tone::{Danger, Mention, Plain, Strong};
    let issues = region.issues();
    let mut out = Vec::new();
    if issues.contains(&Issue::FewPoints) {
        out.push(span(Danger, "Its outline needs at least 3 points. "));
    }
    if issues.contains(&Issue::NoMaxUp) {
        out.push(span(Danger, "Nothing spawns while max up is 0."));
        return out;
    }
    let class = class.filter(|name| !name.trim().is_empty()).map_or_else(
        || format!("of class {}", region.actor_class_id),
        str::to_owned,
    );
    out.push(span(Plain, "Up to "));
    out.push(span(Strong, format!("{} {class}", region.max_up)));
    out.push(span(Plain, " at once"));
    let (min, max) = (region.min_level, region.max_level);
    if issues.contains(&Issue::LevelsCrossed) {
        out.push(span(Plain, ". "));
        let text = format!("Level {min} to {max} can't spawn anything.");
        out.push(span(Danger, text));
        return out;
    }
    out.push(span(Plain, ", level "));
    let levels = if min == max {
        min.to_string()
    } else {
        format!("{min} to {max}")
    };
    out.push(span(Strong, levels));
    out.push(span(Plain, ". Each comes back "));
    let wait = match region.respawn {
        0 => "at once".to_owned(),
        secs => duration(secs),
    };
    out.push(span(Strong, wait));
    out.push(span(Plain, " after it dies."));

    if issues.contains(&Issue::ChancesOver) {
        // A sum a hair over the whole would round to "100%", which is not a problem.
        let sum = match percent(region.nm_share()) {
            sum if sum == "100" => "more than 100".to_owned(),
            sum => sum,
        };
        out.push(span(Danger, format!(" NM chances add up to {sum}%.")));
        return out;
    }
    for (i, nm) in region.nm.iter().enumerate() {
        let (odds, verb) = odds(nm.chance.0);
        let odds = if i == 0 { capital(&odds) } else { odds };
        let name = if nm.name.trim().is_empty() {
            format!("class {}", nm.actor_class_id)
        } else {
            nm.name.clone()
        };
        out.push(span(Plain, if i == 0 { " " } else { ", " }));
        out.push(span(Mention, odds));
        let tail = if i == 0 {
            format!(" {verb} back as {name}")
        } else {
            format!(" as {name}")
        };
        out.push(span(Plain, tail));
    }
    if !region.nm.is_empty() {
        out.push(span(Plain, "."));
    }
    out
}

// Seconds as a person says them: "45 s", "5 min", "1.5 h".
pub fn duration(secs: u32) -> String {
    let secs = f64::from(secs);
    let minutes = tenths(secs / 60.0);
    if secs < 60.0 {
        format!("{secs} s")
    } else if minutes == "60" || secs >= 3600.0 {
        // Just under the hour rounds up to it.
        format!("{} h", tenths(secs / 3600.0))
    } else {
        format!("{minutes} min")
    }
}

// A share of 1 as a percentage to one decimal place, without the sign.
pub fn percent(share: f64) -> String {
    tenths(share * 100.0)
}

// To one decimal place, and none when it would be 0.
fn tenths(value: f64) -> String {
    let value = (value * 10.0).round() / 10.0;
    if value == 0.0 {
        // Not "-0".
        "0".to_owned()
    } else if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

// How often an NM comes, in lower case, and the verb that goes with it: "1 in 20" comes,
// "30%" come.
fn odds(chance: f64) -> (String, &'static str) {
    if chance <= 0.0 {
        return ("none".to_owned(), "come");
    }
    if let Some(n) = one_in(chance) {
        return (format!("1 in {n}"), "comes");
    }
    let share = match percent(chance) {
        share if share == "0" => "under 0.1".to_owned(),
        share => share,
    };
    (format!("{share}%"), "come")
}

// The n of "1 in n", when the chance is one and n is a number a person would say.
fn one_in(chance: f64) -> Option<u32> {
    const MOST: f64 = 10_000.0;
    if chance <= 0.0 || chance > 0.5 {
        return None;
    }
    let n = (1.0 / chance).round();
    (n <= MOST && (n * chance - 1.0).abs() < 1e-9).then_some(n as u32)
}

// The line under an NM lottery that adds up to too much: what is wrong and how much to take off.
pub fn chances_over(share: f64) -> String {
    let off = match percent(share - 1.0) {
        off if off == "0" => "a little".to_owned(),
        off => off,
    };
    format!("{}. Take {off} off.", capital(Issue::ChancesOver.text()))
}

// A whole number with commas between its thousands.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

// The old spawn group the region was made from, when the file says.
pub fn made_from(region: &Region) -> Option<String> {
    let group = region.source.as_ref()?.get("groupId")?;
    let spawns = region.source_bnpc_ids().len();
    Some(format!("Legacy group {group}, {}", count(spawns, "spawn")))
}

// The same words with a capital first letter, to stand as a line of their own.
pub fn capital(text: &str) -> String {
    let mut rest = text.chars();
    let first = rest.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(rest).collect()
}

// "1 spawn", "2 spawns".
pub fn count(n: usize, thing: &str) -> String {
    if n == 1 {
        format!("1 {thing}")
    } else {
        format!("{n} {thing}s")
    }
}

#[derive(Default, PartialEq, Eq, Debug)]
pub struct Totals {
    pub regions: usize,
    // Monsters alive when every region is full.
    pub up: u64,
    pub nm: usize,
    pub problems: usize,
}

pub fn totals(regions: &[Region]) -> Totals {
    Totals {
        regions: regions.len(),
        up: regions.iter().map(|r| u64::from(r.max_up)).sum(),
        nm: regions.iter().filter(|r| !r.nm.is_empty()).count(),
        problems: regions.iter().filter(|r| !r.issues().is_empty()).count(),
    }
}

// A class the zone's old spawns have that no region spawns yet.
#[derive(PartialEq, Eq, Debug)]
pub struct Unplaced {
    pub class: u32,
    pub spawns: usize,
    pub levels: [u32; 2],
}

// Those classes, lowest levels first, and how many classes the old spawns have in all. A class
// that is only an NM in a region's lottery counts as placed.
pub fn unplaced(legacy: &[LegacySpawn], regions: &[Region]) -> (Vec<Unplaced>, usize) {
    let mut classes: BTreeMap<u32, Unplaced> = BTreeMap::new();
    for spawn in legacy {
        let [low, high] = [spawn.lv[0].min(spawn.lv[1]), spawn.lv[0].max(spawn.lv[1])];
        let class = classes.entry(spawn.c).or_insert(Unplaced {
            class: spawn.c,
            spawns: 0,
            levels: [low, high],
        });
        class.spawns += 1;
        class.levels = [class.levels[0].min(low), class.levels[1].max(high)];
    }
    let all = classes.len();
    let placed: HashSet<u32> = regions
        .iter()
        .flat_map(|r| {
            std::iter::once(r.actor_class_id).chain(r.nm.iter().map(|n| n.actor_class_id))
        })
        .collect();
    let mut left: Vec<Unplaced> = classes
        .into_values()
        .filter(|c| !placed.contains(&c.class))
        .collect();
    left.sort_by_key(|c| (c.levels[0], c.class));
    (left, all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::{Nm, Num};
    use serde_json::json;

    const DODO: u32 = 2_102_003;
    const GERTRUDE: u32 = 2_102_010;

    fn dodos() -> Region {
        let mut region = Region::new(
            "r1".into(),
            "Fat Dodo",
            DODO,
            None,
            vec![[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]],
            [1.8, 6.4],
        );
        region.max_up = 6;
        region.min_level = 26;
        region.max_level = 33;
        region.respawn = 300;
        region
    }

    fn nm(name: &str, chance: f64) -> Nm {
        Nm {
            actor_class_id: GERTRUDE,
            pool_id: None,
            name: name.to_owned(),
            chance: Num(chance),
            min_level: 42,
            max_level: 42,
            source: None,
        }
    }

    fn said(region: &Region, class: Option<&str>) -> String {
        let spans = sentence(region, class);
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn toned(region: &Region, tone: Tone) -> Vec<String> {
        let spans = sentence(region, Some("Fat Dodo"));
        let of_tone = spans.into_iter().filter(|s| s.tone == tone);
        of_tone.map(|s| s.text).collect()
    }

    #[test]
    fn a_region_reads_as_a_sentence() {
        let region = dodos();
        assert_eq!(
            said(&region, Some("Fat Dodo")),
            "Up to 6 Fat Dodo at once, level 26 to 33. Each comes back 5 min after it dies."
        );
        assert_eq!(
            toned(&region, Tone::Strong),
            ["6 Fat Dodo", "26 to 33", "5 min"]
        );
        assert_eq!(toned(&region, Tone::Danger), [] as [String; 0]);
    }

    #[test]
    fn one_level_is_said_once_and_no_wait_is_at_once() {
        let mut region = dodos();
        region.max_level = 26;
        region.respawn = 0;
        assert_eq!(
            said(&region, Some("Fat Dodo")),
            "Up to 6 Fat Dodo at once, level 26. Each comes back at once after it dies."
        );
    }

    #[test]
    fn a_class_the_catalog_lacks_is_named_by_its_id() {
        assert!(said(&dodos(), None).starts_with("Up to 6 of class 2102003 at once"));
    }

    #[test]
    fn nms_are_said_as_odds_where_the_chance_is_one_in_some() {
        let mut region = dodos();
        region.nm.push(nm("Gluttonous Gertrude", 0.05));
        assert!(said(&region, Some("Fat Dodo"))
            .ends_with("after it dies. 1 in 20 comes back as Gluttonous Gertrude."));
        assert_eq!(toned(&region, Tone::Mention), ["1 in 20"]);

        region.nm.push(nm("Old Six-Arms", 0.3));
        assert!(said(&region, Some("Fat Dodo"))
            .ends_with("1 in 20 comes back as Gluttonous Gertrude, 30% as Old Six-Arms."));

        region.nm.remove(0);
        assert!(said(&region, Some("Fat Dodo")).ends_with("30% come back as Old Six-Arms."));
    }

    #[test]
    fn a_problem_that_stops_spawning_is_said_in_place_of_the_rest() {
        let mut region = dodos();
        region.min_level = 49;
        region.max_level = 30;
        assert_eq!(
            said(&region, Some("Fat Dodo")),
            "Up to 6 Fat Dodo at once. Level 49 to 30 can't spawn anything."
        );
        assert_eq!(
            toned(&region, Tone::Danger),
            ["Level 49 to 30 can't spawn anything."]
        );

        let mut region = dodos();
        region.max_up = 0;
        assert_eq!(
            said(&region, Some("Fat Dodo")),
            "Nothing spawns while max up is 0."
        );

        let mut region = dodos();
        region.polygon.truncate(2);
        assert!(said(&region, Some("Fat Dodo"))
            .starts_with("Its outline needs at least 3 points. Up to 6 Fat Dodo"));
    }

    #[test]
    fn chances_over_the_whole_are_said_as_their_sum() {
        let mut region = dodos();
        region.nm.push(nm("Gluttonous Gertrude", 0.6));
        region.nm.push(nm("Old Six-Arms", 0.5));
        assert!(
            said(&region, Some("Fat Dodo")).ends_with("after it dies. NM chances add up to 110%.")
        );
    }

    #[test]
    fn each_problem_on_its_own_is_said_in_red() {
        let mut region = dodos();
        region.polygon.truncate(2);
        region.max_up = 0;
        region.min_level = 50;
        region.nm.push(nm("Gluttonous Gertrude", 1.5));
        assert_eq!(region.issues().len(), Issue::COUNT);
        for issue in region.issues() {
            let mut one = dodos();
            match issue {
                Issue::FewPoints => one.polygon.truncate(2),
                Issue::NoMaxUp => one.max_up = 0,
                Issue::LevelsCrossed => one.min_level = 50,
                Issue::ChancesOver => one.nm.push(nm("Gluttonous Gertrude", 1.5)),
            }
            assert_eq!(one.issues(), [issue]);
            assert_eq!(toned(&one, Tone::Danger).len(), 1, "{issue}");
        }
    }

    #[test]
    fn a_sum_a_hair_over_is_not_said_as_100() {
        let mut region = dodos();
        region.nm.push(nm("Gluttonous Gertrude", 0.5));
        region.nm.push(nm("Old Six-Arms", 0.5004));
        assert_eq!(region.issues(), [Issue::ChancesOver]);
        assert!(said(&region, Some("Fat Dodo")).ends_with("NM chances add up to more than 100%."));
        assert_eq!(
            chances_over(region.nm_share()),
            "NM chances add up to more than 100%. Take a little off."
        );
        assert_eq!(
            chances_over(1.1),
            "NM chances add up to more than 100%. Take 10 off."
        );
    }

    #[test]
    fn odd_chances_and_missing_names_still_read() {
        let mut region = dodos();
        region.nm.push(nm("", 0.0));
        region.nm.push(nm("Old Six-Arms", -0.2));
        region.nm.push(nm("Tiny", 1e-10));
        assert!(said(&region, Some("")).starts_with("Up to 6 of class 2102003 at once"));
        assert!(said(&region, Some("Fat Dodo")).ends_with(
            "None come back as class 2102010, none as Old Six-Arms, under 0.1% as Tiny."
        ));
    }

    #[test]
    fn time_is_said_in_the_unit_that_fits() {
        assert_eq!(duration(0), "0 s");
        assert_eq!(duration(45), "45 s");
        assert_eq!(duration(60), "1 min");
        assert_eq!(duration(90), "1.5 min");
        assert_eq!(duration(100), "1.7 min");
        assert_eq!(duration(3596), "59.9 min");
        assert_eq!(duration(3599), "1 h");
        assert_eq!(duration(3600), "1 h");
        assert_eq!(duration(5400), "1.5 h");
        assert_eq!(duration(86_400), "24 h");
    }

    #[test]
    fn shares_and_counts_read_plainly() {
        assert_eq!(percent(0.05), "5");
        assert_eq!(percent(0.125), "12.5");
        assert_eq!(percent(1.1), "110");
        assert_eq!(percent(-0.0004), "0");
        assert_eq!(one_in(0.05), Some(20));
        assert_eq!(one_in(0.5), Some(2));
        assert_eq!(one_in(0.3), None);
        assert_eq!(one_in(1.0), None);
        assert_eq!(one_in(0.0), None);
        assert_eq!(one_in(1.0 / 3.0), Some(3));
        assert_eq!(one_in(1e-10), None);
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(2282), "2,282");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(count(1, "spawn"), "1 spawn");
        assert_eq!(count(7, "spawn"), "7 spawns");
        assert_eq!(
            capital("min level is above max level"),
            "Min level is above max level"
        );
        assert_eq!(capital("NM chances"), "NM chances");
        assert_eq!(capital(""), "");
    }

    #[test]
    fn where_a_region_came_from_is_read_from_its_source() {
        let mut region = dodos();
        assert_eq!(made_from(&region), None);
        region.source = Some(json!({ "groupId": 1_021_034, "bnpcIds": [1, 2, 3, 4, 5, 6, 7] }));
        assert_eq!(
            made_from(&region).as_deref(),
            Some("Legacy group 1021034, 7 spawns")
        );
    }

    #[test]
    fn a_zone_adds_up() {
        let mut crossed = dodos();
        crossed.min_level = 50;
        let mut lottery = dodos();
        lottery.nm.push(nm("Gluttonous Gertrude", 0.05));
        lottery.max_up = 3;
        assert_eq!(
            totals(&[dodos(), crossed, lottery]),
            Totals {
                regions: 3,
                up: 15,
                nm: 1,
                problems: 1,
            }
        );
        assert_eq!(totals(&[]), Totals::default());
    }

    #[test]
    fn old_classes_without_a_region_are_listed_lowest_level_first() {
        const MOLE: u32 = 2_105_701;
        const SPRIGGAN: u32 = 2_106_215;
        let spawn = |c, lv| LegacySpawn {
            b: 0,
            c,
            p: [0.0; 3],
            lv,
            ..Default::default()
        };
        let legacy = [
            spawn(SPRIGGAN, [8, 9]),
            spawn(DODO, [26, 33]),
            spawn(MOLE, [5, 9]),
            spawn(MOLE, [1, 3]),
            spawn(GERTRUDE, [42, 42]),
        ];
        let mut region = dodos();
        let (left, all) = unplaced(&legacy, &[region.clone()]);
        assert_eq!(all, 4);
        let seen: Vec<_> = left.iter().map(|c| (c.class, c.spawns, c.levels)).collect();
        assert_eq!(
            seen,
            [
                (MOLE, 2, [1, 9]),
                (SPRIGGAN, 1, [8, 9]),
                (GERTRUDE, 1, [42, 42]),
            ]
        );

        // An NM in a lottery is placed too.
        region.nm.push(nm("Gluttonous Gertrude", 0.05));
        let (left, _) = unplaced(&legacy, &[region]);
        assert_eq!(
            left.iter().map(|c| c.class).collect::<Vec<_>>(),
            [MOLE, SPRIGGAN]
        );
        assert_eq!(unplaced(&[], &[]), (Vec::new(), 0));
    }
}
