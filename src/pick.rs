// What the class picker lists, in what order and in what words, and what a pick does to a region.

use crate::data::{ActorClass, LegacySpawn};
use crate::inspect::count;
use crate::regions::{Nm, Num, Region};
use std::collections::HashMap;

// How many classes Recent keeps.
pub const RECENT_MAX: usize = 8;
// The chance a class joins an NM lottery at.
pub const NM_CHANCE: f64 = 0.05;
// The lowest and highest level a region's fields take.
pub const LEVELS: (u32, u32) = (1, 99);
// The genera listed before the rest are asked for.
pub const GENERA_SHOWN: usize = 10;

// Which classes are listed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Here,
    Recent,
    Pools,
    Nm,
    All,
}

impl Scope {
    pub const EVERY: [Scope; 5] = [
        Scope::Here,
        Scope::Recent,
        Scope::Pools,
        Scope::Nm,
        Scope::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Scope::Here => "In this zone",
            Scope::Recent => "Recent",
            Scope::Pools => "In pools",
            Scope::Nm => "NMs",
            Scope::All => "All classes",
        }
    }
}

// What the open zone has of one class.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Here {
    // Its legacy spawns, and their lowest and highest level. With no spawns the levels mean
    // nothing.
    pub spawns: usize,
    pub levels: [u32; 2],
    // Regions that spawn it, and regions that have it in their NM lottery.
    pub regions: usize,
    pub lotteries: usize,
}

// Every class the zone's legacy spawns or regions have, by class id.
pub fn here(legacy: &[LegacySpawn], regions: &[Region]) -> HashMap<u32, Here> {
    let mut all: HashMap<u32, Here> = HashMap::new();
    for spawn in legacy {
        let (low, high) = (spawn.lv[0].min(spawn.lv[1]), spawn.lv[0].max(spawn.lv[1]));
        let class = all.entry(spawn.c).or_default();
        class.levels = if class.spawns == 0 {
            [low, high]
        } else {
            [class.levels[0].min(low), class.levels[1].max(high)]
        };
        class.spawns += 1;
    }
    for region in regions {
        all.entry(region.actor_class_id).or_default().regions += 1;
        // A lottery that lists a class twice still counts once.
        for (i, nm) in region.nm.iter().enumerate() {
            let class = nm.actor_class_id;
            if !region.nm[..i].iter().any(|n| n.actor_class_id == class) {
                all.entry(class).or_default().lotteries += 1;
            }
        }
    }
    all
}

// The levels a new region of a class starts at: those of its legacy spawns in the zone, or 1 to 1
// when it has none there.
pub fn start_levels(here: Option<&Here>) -> [u32; 2] {
    match here {
        Some(here) if here.spawns > 0 => here.levels.map(|lv| lv.clamp(LEVELS.0, LEVELS.1)),
        _ => [LEVELS.0, LEVELS.0],
    }
}

// What narrows the list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Filter<'a> {
    pub scope: Scope,
    pub genus: Option<&'a str>,
    // What is typed in the search. Every word has to be in the name, id, model or genus.
    pub query: &'a str,
}

// What the picker chooses from.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub classes: &'a [ActorClass],
    pub here: &'a HashMap<u32, Here>,
    // Classes picked since the app started, the last one first.
    pub recent: &'a [u32],
}

impl Source<'_> {
    fn has(&self, scope: Scope, class: &ActorClass) -> bool {
        match scope {
            Scope::Here => self.here.contains_key(&class.id),
            Scope::Recent => self.recent.contains(&class.id),
            Scope::Pools => !class.pools.is_empty(),
            Scope::Nm => class.nm,
            Scope::All => true,
        }
    }

    // How many classes each scope has, in the order of `Scope::EVERY`.
    pub fn counts(&self) -> [usize; 5] {
        Scope::EVERY.map(|scope| self.classes.iter().filter(|c| self.has(scope, c)).count())
    }

    // The genera a scope has and how many classes each, the biggest first. Classes with no genus
    // are left out.
    pub fn genera(&self, scope: Scope) -> Vec<(String, usize)> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        let named = |c: &&ActorClass| self.has(scope, c) && !c.genus.is_empty();
        for class in self.classes.iter().filter(named) {
            *counts.entry(class.genus.as_str()).or_default() += 1;
        }
        let mut genera: Vec<(String, usize)> = counts
            .into_iter()
            .map(|(genus, classes)| (genus.to_owned(), classes))
            .collect();
        genera.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        genera
    }

    // The classes to list, as places in `classes`. Recent is in the order picked. The rest have
    // the classes with legacy spawns in the zone first, lowest level first, then the classes its
    // regions use, then the others by name.
    pub fn listed(&self, filter: &Filter<'_>) -> Vec<usize> {
        let classes = self.classes;
        let words: Vec<String> = filter
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut rows: Vec<usize> = (0..classes.len())
            .filter(|&i| self.has(filter.scope, &classes[i]))
            .filter(|&i| filter.genus.is_none_or(|genus| classes[i].genus == genus))
            .filter(|&i| words.iter().all(|word| matches(&classes[i], word)))
            .collect();
        if filter.scope == Scope::Recent {
            rows.sort_by_key(|&i| self.recent.iter().position(|&id| id == classes[i].id));
        } else {
            rows.sort_by_key(|&i| {
                let class = &classes[i];
                let (group, levels) = match self.here.get(&class.id) {
                    Some(here) if here.spawns > 0 => (0, here.levels),
                    Some(_) => (1, [0, 0]),
                    None => (2, [0, 0]),
                };
                (group, levels, class.name.as_str(), class.id)
            });
        }
        rows
    }
}

// Whether a word of the search is in the class's name, id, model or genus. `word` is lower case.
fn matches(class: &ActorClass, word: &str) -> bool {
    class.name.to_lowercase().contains(word)
        || class.id.to_string().contains(word)
        || class.model.to_lowercase().contains(word)
        || class.genus.to_lowercase().contains(word)
}

// The row the arrow keys light next: `by` rows on from `at`, stopping at the ends. With no row lit
// it is the first.
pub fn step(at: Option<usize>, by: isize, rows: usize) -> Option<usize> {
    let last = rows.checked_sub(1)?;
    Some(at.map_or(0, |at| at.saturating_add_signed(by).min(last)))
}

// Puts a class at the front of Recent, once.
pub fn remember(recent: &mut Vec<u32>, class: u32) {
    recent.retain(|&id| id != class);
    recent.insert(0, class);
    recent.truncate(RECENT_MAX);
}

// The columns after the name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Column {
    Id,
    Model,
    Genus,
    Pools,
    Legacy,
    Regions,
}

// The gap between two columns, and the narrowest the name is left.
pub const COLUMN_GAP: f32 = 12.0;
const NAME_MIN: f32 = 180.0;

impl Column {
    const EVERY: [Column; 6] = [
        Column::Id,
        Column::Model,
        Column::Genus,
        Column::Pools,
        Column::Legacy,
        Column::Regions,
    ];
    // The first to go when the dialog is narrow. The line under the list says these anyway.
    const SPARED: [Column; 4] = [Column::Pools, Column::Genus, Column::Model, Column::Id];

    pub fn title(self) -> &'static str {
        match self {
            Column::Id => "Id",
            Column::Model => "Model",
            Column::Genus => "Genus",
            Column::Pools => "Pools",
            Column::Legacy => "Legacy here",
            Column::Regions => "Regions here",
        }
    }

    pub fn width(self) -> f32 {
        match self {
            Column::Id => 82.0,
            Column::Model => 58.0,
            Column::Genus => 104.0,
            Column::Pools => 130.0,
            Column::Legacy => 112.0,
            Column::Regions => 92.0,
        }
    }
}

// The columns a row `room` wide shows after the name, left to right.
pub fn columns(room: f32) -> Vec<Column> {
    let mut shown = Column::EVERY.to_vec();
    let taken =
        |shown: &[Column]| -> f32 { shown.iter().map(|column| column.width() + COLUMN_GAP).sum() };
    for spare in Column::SPARED {
        if room - taken(&shown) >= NAME_MIN {
            break;
        }
        shown.retain(|&column| column != spare);
    }
    shown
}

fn levels(low: u32, high: u32) -> String {
    if low == high {
        format!("Lv {low}")
    } else {
        format!("Lv {low}–{high}")
    }
}

fn lotteries(n: usize) -> String {
    if n == 1 {
        "1 lottery".to_owned()
    } else {
        format!("{n} lotteries")
    }
}

// A class's pools as the list shows them. Empty for a class in none.
pub fn pools(class: &ActorClass) -> String {
    let ids: Vec<String> = class.pools.iter().map(u32::to_string).collect();
    ids.join(", ")
}

// The class's legacy spawns in the zone and their levels: "11 · Lv 1–7". Empty with none.
pub fn legacy(here: &Here) -> String {
    if here.spawns == 0 {
        return String::new();
    }
    let [low, high] = here.levels;
    format!("{} · {}", here.spawns, levels(low, high))
}

// How many of the zone's regions spawn the class, and how many lotteries have it. Empty with
// neither.
pub fn used(here: &Here) -> String {
    match (here.regions, here.lotteries) {
        (0, 0) => String::new(),
        (regions, 0) => regions.to_string(),
        (0, n) => lotteries(n),
        (regions, n) => format!("{regions} · {}", lotteries(n)),
    }
}

// The lit class in two sentences: what it is, and what the zone has of it.
pub fn detail(class: &ActorClass, here: &Here) -> String {
    let mut what = Vec::new();
    if !class.model.is_empty() {
        what.push(if class.variant.is_empty() {
            format!("model {}", class.model)
        } else {
            format!("model {} / {}", class.model, class.variant)
        });
    }
    if !class.genus.is_empty() {
        what.push(format!("genus {}", class.genus));
    }
    what.push(match class.pools.len() {
        0 => "in no pool".to_owned(),
        1 => format!("pool {}", pools(class)),
        _ => format!("pools {}", pools(class)),
    });
    let spawns = if here.spawns == 0 {
        "no legacy spawns".to_owned()
    } else {
        let [low, high] = here.levels;
        let spawns = count(here.spawns, "legacy spawn");
        format!("{spawns} at {}", levels(low, high))
    };
    let used = match (here.regions, here.lotteries) {
        (0, 0) => "not used by a region".to_owned(),
        (regions, 0) => format!("used by {}", count(regions, "region")),
        (0, n) => format!("in {}", lotteries(n)),
        (regions, n) => format!(
            "used by {} and in {}",
            count(regions, "region"),
            lotteries(n)
        ),
    };
    let what = crate::inspect::capital(&what.join(", "));
    format!("{what}. Here: {spawns}, {used}.")
}

// What is being picked for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Target {
    // A region not drawn yet.
    NewRegion,
    // The class of the region with this id.
    Class(String),
    // A place in that region's NM lottery.
    Lottery(String),
}

// What the top of the dialog says: what the pick is for, and what picking does. `region` is the
// region's name as the list shows it, and `drawing` whether a region is being drawn already.
pub fn purpose(target: &Target, region: &str, drawing: bool) -> (String, &'static str) {
    match target {
        Target::NewRegion if drawing => (
            "New region".to_owned(),
            "The region you are drawing takes the class you pick.",
        ),
        Target::NewRegion => (
            "New region".to_owned(),
            "Drawing starts as soon as you pick.",
        ),
        Target::Class(_) => (
            format!("{region} › Actor class"),
            "The region takes the name and pool of the class you pick.",
        ),
        Target::Lottery(_) => (
            format!("{region} › NM lottery"),
            "The class you pick joins the lottery at 5%.",
        ),
    }
}

// What picking the lit class would do.
#[derive(PartialEq, Eq, Debug)]
pub struct Offer {
    // The button's words.
    pub action: String,
    // What the pick sets, or why it can't be made.
    pub note: String,
    pub can: bool,
}

// `region` is the one the target names, and `here` what the zone has of the class.
pub fn offer(
    target: &Target,
    region: Option<&Region>,
    class: &ActorClass,
    here: Option<&Here>,
) -> Offer {
    let (verb, note, can) = match (target, region) {
        (Target::NewRegion, _) => {
            let [low, high] = start_levels(here);
            let note = format!("The new region starts at {}", levels(low, high));
            ("Draw with", note, true)
        }
        (Target::Class(_), Some(region)) if region.actor_class_id == class.id => {
            ("Use", "Already this region's class".to_owned(), false)
        }
        (Target::Class(_), Some(_)) => ("Use", "Its levels stay as they are".to_owned(), true),
        (Target::Lottery(_), Some(region)) => {
            if region.nm.iter().any(|n| n.actor_class_id == class.id) {
                ("Add", "Already in this lottery".to_owned(), false)
            } else {
                let level = levels(region.max_level, region.max_level);
                ("Add", format!("Joins at 5%, {level}"), true)
            }
        }
        (Target::Class(_), None) => ("Use", "That region is gone".to_owned(), false),
        (Target::Lottery(_), None) => ("Add", "That region is gone".to_owned(), false),
    };
    let name = crate::list::class_label(class.id, &class.name);
    Offer {
        action: format!("{verb} {name}"),
        note,
        can,
    }
}

// Gives a region another class. Its name and pool follow the class.
pub fn use_class(region: &mut Region, class: &ActorClass) {
    region.actor_class_id = class.id;
    region.pool_id = class.pools.first().copied();
    region.name = class.name.clone();
}

// Adds a class to a region's NM lottery, at the region's highest level. False when the lottery
// has it already.
pub fn add_nm(region: &mut Region, class: &ActorClass) -> bool {
    if region.nm.iter().any(|n| n.actor_class_id == class.id) {
        return false;
    }
    region.nm.push(Nm {
        actor_class_id: class.id,
        pool_id: class.pools.first().copied(),
        name: class.name.clone(),
        chance: Num(NM_CHANCE),
        min_level: region.max_level,
        max_level: region.max_level,
        source: None,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEETLE: u32 = 2_103_901;
    const RAT: u32 = 2_104_001;
    const GLOWFLY: u32 = 2_105_802;
    const DODO: u32 = 2_102_003;
    const GERTRUDE: u32 = 2_102_010;
    const WOLF: u32 = 2_101_407;

    fn class(id: u32, name: &str, genus: &str, pools: &[u32], nm: bool) -> ActorClass {
        ActorClass {
            id,
            name: name.to_owned(),
            class_path: format!("/Chara/Npc/Monster/{genus}/{name}"),
            model: format!("m{}", id % 1000),
            variant: "e001".to_owned(),
            genus: genus.to_owned(),
            pools: pools.to_vec(),
            nm,
        }
    }

    fn catalog() -> Vec<ActorClass> {
        vec![
            class(WOLF, "Rabid Jackal", "Wolf", &[100_122], false),
            class(GERTRUDE, "Gluttonous Gertrude", "Dodo", &[100_065], true),
            class(DODO, "Fat Dodo", "Dodo", &[100_057], false),
            class(GLOWFLY, "Glowfly", "Firefly", &[100_064], false),
            class(RAT, "Wharf Rat", "Rodent", &[1, 100_174], false),
            class(BEETLE, "Bumble Beetle", "Beetle", &[], false),
        ]
    }

    fn spawn(class: u32, low: u32, high: u32) -> LegacySpawn {
        LegacySpawn {
            b: 0,
            c: class,
            p: [0.0; 3],
            lv: [low, high],
            ..Default::default()
        }
    }

    fn region(id: &str, class: u32, levels: (u32, u32)) -> Region {
        let mut region = Region::new(
            id.to_owned(),
            id,
            class,
            None,
            vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            [0.0, 0.0],
        );
        (region.min_level, region.max_level) = levels;
        region
    }

    fn names(classes: &[ActorClass], rows: &[usize]) -> Vec<String> {
        rows.iter().map(|&i| classes[i].name.clone()).collect()
    }

    fn all(scope: Scope) -> Filter<'static> {
        Filter {
            scope,
            genus: None,
            query: "",
        }
    }

    #[test]
    fn the_zone_is_summed_by_class() {
        let legacy = [
            spawn(GLOWFLY, 12, 14),
            spawn(GLOWFLY, 10, 11),
            spawn(RAT, 9, 1),
        ];
        let mut dodo = region("a", DODO, (26, 33));
        let gertrude = class(GERTRUDE, "Gluttonous Gertrude", "Dodo", &[], true);
        assert!(add_nm(&mut dodo, &gertrude));
        // Written by hand, a lottery can hold a class twice.
        dodo.nm.push(dodo.nm[0].clone());
        let regions = [
            dodo,
            region("b", GLOWFLY, (10, 14)),
            region("c", GLOWFLY, (1, 1)),
        ];
        let zone = here(&legacy, &regions);
        assert_eq!(zone.len(), 4);
        assert_eq!(
            zone[&GLOWFLY],
            Here {
                spawns: 2,
                levels: [10, 14],
                regions: 2,
                lotteries: 0
            }
        );
        // Levels written high to low are read low to high.
        assert_eq!(zone[&RAT].levels, [1, 9]);
        assert_eq!((zone[&DODO].spawns, zone[&DODO].regions), (0, 1));
        assert_eq!((zone[&GERTRUDE].regions, zone[&GERTRUDE].lotteries), (0, 1));
    }

    #[test]
    fn a_new_region_starts_at_the_levels_of_its_legacy_spawns_here() {
        let zone = here(&[spawn(GLOWFLY, 10, 14), spawn(RAT, 0, 120)], &[]);
        assert_eq!(start_levels(zone.get(&GLOWFLY)), [10, 14]);
        // Kept to what the level fields take.
        assert_eq!(start_levels(zone.get(&RAT)), [1, 99]);
        assert_eq!(start_levels(zone.get(&DODO)), [1, 1]);
        // A class the zone only has regions of has no legacy levels to start from.
        let zone = here(&[], &[region("a", DODO, (26, 33))]);
        assert_eq!(start_levels(zone.get(&DODO)), [1, 1]);
    }

    #[test]
    fn each_scope_counts_its_own_classes() {
        let classes = catalog();
        let zone = here(&[spawn(GLOWFLY, 10, 14)], &[region("a", DODO, (26, 33))]);
        let source = Source {
            classes: &classes,
            here: &zone,
            recent: &[RAT, 7],
        };
        // In this zone, recent, in pools, NMs, all. A recent class the catalog lost is not one.
        assert_eq!(source.counts(), [2, 1, 5, 1, 6]);
    }

    #[test]
    fn the_zones_own_classes_come_first_lowest_level_first() {
        let classes = catalog();
        let legacy = [
            spawn(WOLF, 54, 59),
            spawn(GLOWFLY, 10, 14),
            spawn(RAT, 1, 9),
        ];
        let zone = here(&legacy, &[region("a", DODO, (26, 33))]);
        let source = Source {
            classes: &classes,
            here: &zone,
            recent: &[],
        };
        assert_eq!(
            names(&classes, &source.listed(&all(Scope::All))),
            [
                "Wharf Rat",
                "Glowfly",
                "Rabid Jackal",
                "Fat Dodo",
                "Bumble Beetle",
                "Gluttonous Gertrude"
            ]
        );
        assert_eq!(
            names(&classes, &source.listed(&all(Scope::Here))),
            ["Wharf Rat", "Glowfly", "Rabid Jackal", "Fat Dodo"]
        );
        assert_eq!(
            names(&classes, &source.listed(&all(Scope::Nm))),
            ["Gluttonous Gertrude"]
        );
        assert_eq!(source.listed(&all(Scope::Pools)).len(), 5);
    }

    #[test]
    fn recent_lists_the_last_pick_first() {
        let classes = catalog();
        let zone = here(&[spawn(DODO, 26, 33)], &[]);
        let mut recent = Vec::new();
        for class in [DODO, GLOWFLY, RAT, GLOWFLY] {
            remember(&mut recent, class);
        }
        assert_eq!(recent, [GLOWFLY, RAT, DODO]);
        let source = Source {
            classes: &classes,
            here: &zone,
            recent: &recent,
        };
        assert_eq!(
            names(&classes, &source.listed(&all(Scope::Recent))),
            ["Glowfly", "Wharf Rat", "Fat Dodo"]
        );
        for class in 0..20 {
            remember(&mut recent, class);
        }
        assert_eq!(recent.len(), RECENT_MAX);
        assert_eq!(recent[0], 19);
    }

    #[test]
    fn every_word_of_the_search_has_to_match() {
        let classes = catalog();
        let zone = HashMap::new();
        let source = Source {
            classes: &classes,
            here: &zone,
            recent: &[],
        };
        let found = |query| {
            let filter = Filter {
                query,
                ..all(Scope::All)
            };
            names(&classes, &source.listed(&filter))
        };
        assert_eq!(found("dodo"), ["Fat Dodo", "Gluttonous Gertrude"]);
        assert_eq!(found("DODO fat"), ["Fat Dodo"]);
        assert_eq!(found("21058"), ["Glowfly"]);
        assert_eq!(found("m802"), ["Glowfly"]);
        assert_eq!(found("rodent"), ["Wharf Rat"]);
        assert_eq!(found("  "), found(""));
        assert_eq!(found("dodo wolf"), [] as [String; 0]);
        let dodos = Filter {
            genus: Some("Dodo"),
            ..all(Scope::Nm)
        };
        assert_eq!(
            names(&classes, &source.listed(&dodos)),
            ["Gluttonous Gertrude"]
        );
    }

    #[test]
    fn genera_are_counted_inside_the_scope_biggest_first() {
        let mut classes = catalog();
        classes.push(class(7, "Nameless", "", &[5], false));
        let zone = here(&[spawn(DODO, 26, 33), spawn(GLOWFLY, 10, 14)], &[]);
        let source = Source {
            classes: &classes,
            here: &zone,
            recent: &[],
        };
        let pools = source.genera(Scope::Pools);
        assert_eq!(pools[0], ("Dodo".to_owned(), 2));
        // The same size: by name. No genus: not listed.
        let rest: Vec<&str> = pools[1..].iter().map(|(genus, _)| genus.as_str()).collect();
        assert_eq!(rest, ["Firefly", "Rodent", "Wolf"]);
        assert_eq!(
            source.genera(Scope::Here),
            [("Dodo".to_owned(), 1), ("Firefly".to_owned(), 1)]
        );
    }

    #[test]
    fn the_arrow_keys_stop_at_the_ends_of_the_list() {
        assert_eq!(step(None, 1, 0), None);
        assert_eq!(step(Some(3), -1, 0), None);
        assert_eq!(step(None, 1, 5), Some(0));
        assert_eq!(step(None, -1, 5), Some(0));
        assert_eq!(step(Some(0), 1, 5), Some(1));
        assert_eq!(step(Some(0), -1, 5), Some(0));
        assert_eq!(step(Some(4), 3, 5), Some(4));
        assert_eq!(step(Some(2), -2, 5), Some(0));
        // A row lit before the list got shorter.
        assert_eq!(step(Some(9), 1, 5), Some(4));
    }

    #[test]
    fn a_narrow_list_keeps_what_this_zone_has() {
        assert_eq!(columns(900.0), Column::EVERY);
        let taken =
            |shown: &[Column]| -> f32 { shown.iter().map(|c| c.width() + COLUMN_GAP).sum() };
        let every = taken(&Column::EVERY);
        assert_eq!(columns(every + NAME_MIN), Column::EVERY);
        assert_eq!(
            columns(every + NAME_MIN - 1.0),
            [
                Column::Id,
                Column::Model,
                Column::Genus,
                Column::Legacy,
                Column::Regions
            ]
        );
        assert_eq!(
            columns(580.0),
            [Column::Id, Column::Model, Column::Legacy, Column::Regions]
        );
        assert_eq!(columns(0.0), [Column::Legacy, Column::Regions]);
    }

    #[test]
    fn a_row_says_what_the_zone_has_of_the_class() {
        let classes = catalog();
        let rat = &classes[4];
        assert_eq!(pools(rat), "1, 100174");
        assert_eq!(pools(&classes[5]), "");
        let mut has = Here::default();
        assert_eq!((legacy(&has), used(&has)), (String::new(), String::new()));
        has = Here {
            spawns: 11,
            levels: [1, 7],
            regions: 4,
            lotteries: 0,
        };
        assert_eq!(
            (legacy(&has).as_str(), used(&has).as_str()),
            ("11 · Lv 1–7", "4")
        );
        has = Here {
            spawns: 1,
            levels: [42, 42],
            regions: 0,
            lotteries: 1,
        };
        assert_eq!(
            (legacy(&has).as_str(), used(&has).as_str()),
            ("1 · Lv 42", "1 lottery")
        );
        has.regions = 2;
        has.lotteries = 3;
        assert_eq!(used(&has), "2 · 3 lotteries");
    }

    #[test]
    fn the_lit_class_is_said_in_full() {
        let classes = catalog();
        let glowfly = Here {
            spawns: 3,
            levels: [10, 14],
            regions: 1,
            lotteries: 0,
        };
        assert_eq!(
            detail(&classes[3], &glowfly),
            "Model m802 / e001, genus Firefly, pool 100064. Here: 3 legacy spawns at Lv 10–14, \
             used by 1 region."
        );
        assert_eq!(
            detail(&classes[4], &Here::default()),
            "Model m1 / e001, genus Rodent, pools 1, 100174. Here: no legacy spawns, not used by \
             a region."
        );
        let gertrude = Here {
            spawns: 1,
            levels: [42, 42],
            regions: 2,
            lotteries: 1,
        };
        assert_eq!(
            detail(&classes[1], &gertrude),
            "Model m10 / e001, genus Dodo, pool 100065. Here: 1 legacy spawn at Lv 42, used by 2 \
             regions and in 1 lottery."
        );
        let bare = ActorClass {
            model: String::new(),
            genus: String::new(),
            ..classes[5].clone()
        };
        let lottery = Here {
            lotteries: 2,
            ..Here::default()
        };
        assert_eq!(
            detail(&bare, &lottery),
            "In no pool. Here: no legacy spawns, in 2 lotteries."
        );
    }

    #[test]
    fn the_dialog_says_what_the_pick_is_for() {
        let class = Target::Class("a".to_owned());
        let lottery = Target::Lottery("a".to_owned());
        assert_eq!(purpose(&Target::NewRegion, "", false).0, "New region");
        assert_ne!(
            purpose(&Target::NewRegion, "", false).1,
            purpose(&Target::NewRegion, "", true).1
        );
        assert_eq!(
            purpose(&class, "Fat Dodo 2", false).0,
            "Fat Dodo 2 › Actor class"
        );
        assert_eq!(
            purpose(&lottery, "Fat Dodo", false).0,
            "Fat Dodo › NM lottery"
        );
    }

    #[test]
    fn the_button_says_what_a_pick_does_before_it_is_made() {
        let classes = catalog();
        let (gertrude, dodo, glowfly) = (&classes[1], &classes[2], &classes[3]);
        let zone = here(&[spawn(GLOWFLY, 10, 14)], &[]);

        let new = offer(&Target::NewRegion, None, glowfly, zone.get(&GLOWFLY));
        assert_eq!(new.action, "Draw with Glowfly");
        assert_eq!(new.note, "The new region starts at Lv 10–14");
        assert!(new.can);
        let new = offer(&Target::NewRegion, None, dodo, zone.get(&DODO));
        assert_eq!(new.note, "The new region starts at Lv 1");

        let mut fat = region("a", DODO, (26, 33));
        let class = Target::Class("a".to_owned());
        let same = offer(&class, Some(&fat), dodo, None);
        assert_eq!((same.action.as_str(), same.can), ("Use Fat Dodo", false));
        assert_eq!(same.note, "Already this region's class");
        assert!(offer(&class, Some(&fat), glowfly, None).can);
        assert!(!offer(&class, None, glowfly, None).can);

        let lottery = Target::Lottery("a".to_owned());
        let add = offer(&lottery, Some(&fat), gertrude, None);
        assert_eq!(add.action, "Add Gluttonous Gertrude");
        assert_eq!(add.note, "Joins at 5%, Lv 33");
        assert!(add.can);
        assert!(add_nm(&mut fat, gertrude));
        let again = offer(&lottery, Some(&fat), gertrude, None);
        assert_eq!(
            (again.note.as_str(), again.can),
            ("Already in this lottery", false)
        );
        assert!(!offer(&lottery, None, gertrude, None).can);
    }

    #[test]
    fn a_region_given_another_class_takes_its_name_and_pool() {
        let classes = catalog();
        let mut fat = region("a", DODO, (26, 33));
        fat.pool_id = Some(100_057);
        use_class(&mut fat, &classes[4]);
        assert_eq!((fat.actor_class_id, fat.pool_id), (RAT, Some(1)));
        assert_eq!(fat.name, "Wharf Rat");
        assert_eq!((fat.min_level, fat.max_level), (26, 33));
        use_class(&mut fat, &classes[5]);
        assert_eq!(fat.pool_id, None);
    }

    #[test]
    fn an_nm_joins_a_lottery_once_at_the_regions_highest_level() {
        let classes = catalog();
        let mut fat = region("a", DODO, (26, 33));
        assert!(add_nm(&mut fat, &classes[1]));
        assert!(!add_nm(&mut fat, &classes[1]));
        assert_eq!(fat.nm.len(), 1);
        let nm = &fat.nm[0];
        assert_eq!((nm.actor_class_id, nm.pool_id), (GERTRUDE, Some(100_065)));
        assert_eq!((nm.min_level, nm.max_level), (33, 33));
        assert!((nm.chance.0 - NM_CHANCE).abs() < f64::EPSILON);
        assert_eq!(nm.name, "Gluttonous Gertrude");
    }
}
