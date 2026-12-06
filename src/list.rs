// The region list: which regions it shows, in what order and under which headings.

use crate::regions::Region;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    // Under a heading for each class, the lowest levels first.
    #[default]
    ByClass,
    // As the regions are in the file.
    File,
}

// Which regions the chips under the filter let through.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Show {
    #[default]
    All,
    Nm,
    Problems,
}

impl Show {
    // A click on the chip that is on turns it off again.
    pub fn toggled(self, chip: Show) -> Show {
        if self == chip {
            Show::All
        } else {
            chip
        }
    }

    fn takes(self, region: &Region) -> bool {
        match self {
            Show::All => true,
            Show::Nm => !region.nm.is_empty(),
            Show::Problems => !region.issues().is_empty(),
        }
    }
}

// How many regions have an NM lottery, and how many have problems.
pub fn marks(regions: &[Region]) -> (usize, usize) {
    let nm = regions.iter().filter(|r| Show::Nm.takes(r)).count();
    let problems = regions.iter().filter(|r| Show::Problems.takes(r)).count();
    (nm, problems)
}

// The number each region shows after its name, so regions that share a name can be told apart:
// 1 for the first, which shows none, then 2, 3 and on in file order. A number that would spell
// another region's own name is skipped.
pub fn numbers(regions: &[Region]) -> Vec<u32> {
    let own: HashSet<&str> = regions.iter().map(|r| r.name.as_str()).collect();
    let mut last: HashMap<&str, u32> = HashMap::new();
    regions
        .iter()
        .map(|r| {
            let n = last.entry(r.name.as_str()).or_insert(0);
            *n += 1;
            while *n > 1 && own.contains(format!("{} {n}", r.name).as_str()) {
                *n += 1;
            }
            *n
        })
        .collect()
}

pub fn shown_name(region: &Region, number: u32) -> String {
    if number > 1 {
        format!("{} {number}", region.name)
    } else {
        region.name.clone()
    }
}

// What a class is called in the list. `name` is "" for a class the catalog does not have.
pub fn class_label(class: u32, name: &str) -> String {
    if name.is_empty() {
        format!("Class {class}")
    } else {
        name.to_owned()
    }
}

// What is typed in the filter. Every word has to match.
#[derive(Default, Debug, PartialEq)]
pub struct Query(Vec<Word>);

#[derive(Debug, PartialEq)]
enum Word {
    // Kept in lower case.
    Text(String),
    // A whole number: a level, the number after a name, or part of a class id.
    Number(u32, String),
    // "20-30": any level from the first to the second.
    Levels(u32, u32),
}

const DASHES: [char; 2] = ['-', '–'];

impl Query {
    pub fn new(text: &str) -> Query {
        let mut words: Vec<Word> = Vec::new();
        // A dash came since the last word, so a number now ends the range the last number began.
        // That reads "20 - 30" as "20-30", and "20-" as 20 while the rest is still being typed.
        let mut dash = false;
        for token in text.split_whitespace() {
            let core = token.trim_matches(DASHES);
            if !core.is_empty() {
                let word = Word::read(core);
                let range = match (words.last(), &word) {
                    (Some(Word::Number(a, _)), Word::Number(b, _))
                        if dash || token.starts_with(DASHES) =>
                    {
                        Some((*a.min(b), *a.max(b)))
                    }
                    _ => None,
                };
                if let Some((from, to)) = range {
                    words.pop();
                    words.push(Word::Levels(from, to));
                } else {
                    words.push(word);
                }
            }
            dash = token.ends_with(DASHES);
        }
        Query(words)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn takes(&self, region: &Region, shown: &str, class: &str) -> bool {
        self.0.iter().all(|w| w.takes(region, shown, class))
    }
}

impl Word {
    fn read(word: &str) -> Word {
        if let Ok(n) = word.parse() {
            return Word::Number(n, word.to_owned());
        }
        if let Some((a, b)) = word.split_once(DASHES) {
            if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) {
                return Word::Levels(a.min(b), a.max(b));
            }
        }
        Word::Text(word.to_lowercase())
    }

    fn takes(&self, region: &Region, shown: &str, class: &str) -> bool {
        // A region whose levels are the wrong way round is still found by the levels between them.
        let low = region.min_level.min(region.max_level);
        let high = region.min_level.max(region.max_level);
        match self {
            Word::Text(text) => {
                let has = |name: &str| name.to_lowercase().contains(text.as_str());
                has(shown) || has(class) || region.nm.iter().any(|n| has(&n.name))
            }
            Word::Number(n, digits) => {
                (low..=high).contains(n)
                    || shown.split_whitespace().any(|w| w == digits)
                    // A short number is in nearly every class id, so only a long one looks there.
                    || (digits.len() >= 4
                        && region.actor_class_id.to_string().contains(digits.as_str()))
            }
            Word::Levels(from, to) => low <= *to && *from <= high,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Line {
    // A class's heading: how many of its regions are listed, and whether they are folded away.
    Group {
        class: u32,
        count: usize,
        open: bool,
    },
    // A region, by its place in the file.
    Region(usize),
}

pub struct View<'a> {
    pub query: &'a Query,
    pub show: Show,
    pub order: Order,
    // Classes whose regions are folded away.
    pub folded: &'a HashSet<u32>,
}

struct Group {
    class: u32,
    // The lowest level any of the class's regions has, listed or not, so a filter does not move
    // the groups around.
    level: u32,
    rows: Vec<usize>,
}

// The list from top to bottom. `numbers` comes from `numbers`, and `class_name` gives a class's
// name, or "" when it is not known.
pub fn lines<'a>(
    regions: &[Region],
    numbers: &[u32],
    view: &View<'_>,
    class_name: impl Fn(u32) -> &'a str,
) -> Vec<Line> {
    let listed = |(i, r): &(usize, &Region)| {
        let number = numbers.get(*i).copied().unwrap_or(1);
        let class = r.actor_class_id;
        view.show.takes(r)
            && (view.query.is_empty()
                || view.query.takes(
                    r,
                    &shown_name(r, number),
                    &class_label(class, class_name(class)),
                ))
    };
    let listed = regions.iter().enumerate().filter(listed).map(|(i, _)| i);
    if view.order == Order::File {
        return listed.map(Line::Region).collect();
    }

    let mut groups: Vec<Group> = Vec::new();
    let mut place: HashMap<u32, usize> = HashMap::new();
    for r in regions {
        let at = *place.entry(r.actor_class_id).or_insert_with(|| {
            groups.push(Group {
                class: r.actor_class_id,
                level: u32::MAX,
                rows: Vec::new(),
            });
            groups.len() - 1
        });
        groups[at].level = groups[at].level.min(r.min_level).min(r.max_level);
    }
    for i in listed {
        groups[place[&regions[i].actor_class_id]].rows.push(i);
    }
    groups.sort_by_cached_key(|g| {
        let name = class_label(g.class, class_name(g.class)).to_lowercase();
        (g.level, name, g.class)
    });

    let mut lines = Vec::new();
    for group in groups.into_iter().filter(|g| !g.rows.is_empty()) {
        let open = !view.folded.contains(&group.class);
        lines.push(Line::Group {
            class: group.class,
            count: group.rows.len(),
            open,
        });
        if open {
            lines.extend(group.rows.into_iter().map(Line::Region));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::{Nm, Num};

    const BEETLE: u32 = 2_105_505;
    const DODO: u32 = 2_102_003;
    const GOAT: u32 = 2_102_303;

    fn region(name: &str, class: u32, levels: (u32, u32)) -> Region {
        Region {
            id: format!("{name}-{}-{}", levels.0, levels.1),
            name: name.to_owned(),
            actor_class_id: class,
            pool_id: None,
            polygon: vec![
                [Num(0.0), Num(0.0)],
                [Num(1.0), Num(0.0)],
                [Num(0.0), Num(1.0)],
            ],
            y_range: None,
            max_up: 3,
            min_level: levels.0,
            max_level: levels.1,
            respawn: 60,
            nm: Vec::new(),
            source: None,
        }
    }

    fn with_nm(mut region: Region, name: &str) -> Region {
        region.nm.push(Nm {
            actor_class_id: 2_102_010,
            pool_id: None,
            name: name.to_owned(),
            chance: Num(0.05),
            min_level: 42,
            max_level: 42,
            source: None,
        });
        region
    }

    // In file order: a dodo, two beetles, a goat whose levels are the wrong way round, a dodo.
    fn zone() -> Vec<Region> {
        vec![
            with_nm(region("Fat Dodo", DODO, (26, 33)), "Gluttonous Gertrude"),
            region("Bumble Beetle", BEETLE, (3, 7)),
            region("Bumble Beetle", BEETLE, (1, 5)),
            region("Ravenous Billygoat", GOAT, (49, 30)),
            region("Fat Dodo", DODO, (28, 33)),
        ]
    }

    fn class_name(id: u32) -> &'static str {
        match id {
            BEETLE => "Bumble Beetle",
            DODO => "Fat Dodo",
            GOAT => "Ravenous Billygoat",
            _ => "",
        }
    }

    fn listed(regions: &[Region], filter: &str, show: Show) -> Vec<usize> {
        let view = View {
            query: &Query::new(filter),
            show,
            order: Order::File,
            folded: &HashSet::new(),
        };
        lines(regions, &numbers(regions), &view, class_name)
            .into_iter()
            .map(|line| match line {
                Line::Region(i) => i,
                Line::Group { .. } => panic!("a heading in a list that is not grouped"),
            })
            .collect()
    }

    fn grouped(regions: &[Region], filter: &str, folded: &[u32]) -> Vec<Line> {
        let view = View {
            query: &Query::new(filter),
            show: Show::All,
            order: Order::ByClass,
            folded: &folded.iter().copied().collect(),
        };
        lines(regions, &numbers(regions), &view, class_name)
    }

    fn group(class: u32, count: usize, open: bool) -> Line {
        Line::Group { class, count, open }
    }

    #[test]
    fn regions_that_share_a_name_are_numbered_in_file_order() {
        let zone = zone();
        assert_eq!(numbers(&zone), [1, 1, 2, 1, 2]);
        assert_eq!(shown_name(&zone[1], 1), "Bumble Beetle");
        assert_eq!(shown_name(&zone[2], 2), "Bumble Beetle 2");
    }

    #[test]
    fn a_number_that_is_already_another_regions_name_is_skipped() {
        let zone = [
            region("Chigoe", BEETLE, (1, 1)),
            region("Chigoe 2", BEETLE, (1, 1)),
            region("Chigoe", BEETLE, (1, 1)),
            region("Chigoe", BEETLE, (1, 1)),
        ];
        assert_eq!(numbers(&zone), [1, 1, 3, 4]);
    }

    #[test]
    fn with_no_filter_the_list_is_the_file() {
        assert_eq!(listed(&zone(), "", Show::All), [0, 1, 2, 3, 4]);
        assert_eq!(listed(&zone(), "   ", Show::All), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn words_find_a_region_by_its_name_its_class_or_its_nm() {
        let mut zone = zone();
        zone[1].name = "North field".to_owned();
        assert_eq!(listed(&zone, "dodo", Show::All), [0, 4]);
        assert_eq!(listed(&zone, "BEETLE", Show::All), [1, 2]);
        assert_eq!(listed(&zone, "north", Show::All), [1]);
        assert_eq!(listed(&zone, "gertrude", Show::All), [0]);
        assert_eq!(listed(&zone, "sprite", Show::All), [] as [usize; 0]);
    }

    #[test]
    fn every_word_has_to_match() {
        assert_eq!(listed(&zone(), "fat dodo", Show::All), [0, 4]);
        assert_eq!(listed(&zone(), "fat beetle", Show::All), [] as [usize; 0]);
        assert_eq!(listed(&zone(), "dodo 27", Show::All), [0]);
    }

    #[test]
    fn a_number_finds_levels_the_number_after_a_name_and_long_class_ids() {
        let zone = zone();
        assert_eq!(listed(&zone, "4", Show::All), [1, 2]);
        assert_eq!(listed(&zone, "30", Show::All), [0, 3, 4]);
        // Level 2 is only in the second beetle's range; "2" is also after two names.
        assert_eq!(listed(&zone, "2", Show::All), [2, 4]);
        assert_eq!(listed(&zone, "2102", Show::All), [0, 3, 4]);
        // Too short to look in class ids, and no region reaches level 210.
        assert_eq!(listed(&zone, "210", Show::All), [] as [usize; 0]);

        // A number that is part of a region's own name counts as well.
        let rooms = [
            region("Room 2", BEETLE, (9, 9)),
            region("Hall", BEETLE, (9, 9)),
        ];
        assert_eq!(listed(&rooms, "2", Show::All), [0]);
    }

    #[test]
    fn two_numbers_with_a_dash_find_any_level_between_them() {
        let zone = zone();
        assert_eq!(listed(&zone, "6-10", Show::All), [1]);
        assert_eq!(listed(&zone, "10–6", Show::All), [1]);
        assert_eq!(listed(&zone, "34-48", Show::All), [3]);
        assert_eq!(listed(&zone, "8-25", Show::All), [] as [usize; 0]);
    }

    #[test]
    fn a_range_can_have_spaces_and_half_a_range_is_its_number() {
        let zone = zone();
        for range in ["6 - 10", "6- 10", "6 -10", "6 – 10"] {
            assert_eq!(listed(&zone, range, Show::All), [1], "{range}");
        }
        // Without the dash both levels have to be in the region.
        assert_eq!(listed(&zone, "6 10", Show::All), [] as [usize; 0]);
        assert_eq!(listed(&zone, "6-", Show::All), [1]);
        assert_eq!(listed(&zone, "-6", Show::All), [1]);
        assert_eq!(listed(&zone, "dodo - 27", Show::All), [0]);
        assert!(Query::new(" - ").is_empty());
    }

    #[test]
    fn the_chips_keep_regions_with_an_nm_or_with_problems() {
        let zone = zone();
        assert_eq!(marks(&zone), (1, 1));
        assert_eq!(listed(&zone, "", Show::Nm), [0]);
        assert_eq!(listed(&zone, "", Show::Problems), [3]);
        assert_eq!(listed(&zone, "dodo", Show::Problems), [] as [usize; 0]);
    }

    #[test]
    fn a_chip_turns_off_when_clicked_again_and_only_one_is_on() {
        assert_eq!(Show::All.toggled(Show::Nm), Show::Nm);
        assert_eq!(Show::Nm.toggled(Show::Nm), Show::All);
        assert_eq!(Show::Nm.toggled(Show::Problems), Show::Problems);
    }

    #[test]
    fn groups_come_lowest_level_first_with_their_regions_in_file_order() {
        assert_eq!(
            grouped(&zone(), "", &[]),
            [
                group(BEETLE, 2, true),
                Line::Region(1),
                Line::Region(2),
                group(DODO, 2, true),
                Line::Region(0),
                Line::Region(4),
                group(GOAT, 1, true),
                Line::Region(3),
            ]
        );
    }

    #[test]
    fn levels_the_wrong_way_round_sort_a_group_by_the_lower_one() {
        let zone = [
            region("Fat Dodo", DODO, (35, 35)),
            region("Ravenous Billygoat", GOAT, (49, 30)),
        ];
        assert_eq!(
            grouped(&zone, "", &[]),
            [
                group(GOAT, 1, true),
                Line::Region(1),
                group(DODO, 1, true),
                Line::Region(0),
            ]
        );
    }

    #[test]
    fn groups_that_start_at_the_same_level_go_by_name() {
        let zone = [
            region("Fat Dodo", DODO, (5, 9)),
            region("Bumble Beetle", BEETLE, (5, 6)),
        ];
        assert_eq!(
            grouped(&zone, "", &[]),
            [
                group(BEETLE, 1, true),
                Line::Region(1),
                group(DODO, 1, true),
                Line::Region(0),
            ]
        );
    }

    #[test]
    fn a_class_with_no_name_is_sorted_and_found_by_what_its_heading_says() {
        const UNKNOWN: u32 = 1_290_003;
        let zone = [
            region("Fat Dodo", DODO, (1, 1)),
            region("Ring", UNKNOWN, (1, 1)),
            region("Bumble Beetle", BEETLE, (1, 1)),
        ];
        assert_eq!(class_label(UNKNOWN, class_name(UNKNOWN)), "Class 1290003");
        assert_eq!(
            grouped(&zone, "", &[]),
            [
                group(BEETLE, 1, true),
                Line::Region(2),
                group(UNKNOWN, 1, true),
                Line::Region(1),
                group(DODO, 1, true),
                Line::Region(0),
            ]
        );
        assert_eq!(listed(&zone, "class", Show::All), [1]);
    }

    #[test]
    fn a_folded_group_keeps_its_heading_and_count() {
        assert_eq!(
            grouped(&zone(), "", &[DODO]),
            [
                group(BEETLE, 2, true),
                Line::Region(1),
                Line::Region(2),
                group(DODO, 2, false),
                group(GOAT, 1, true),
                Line::Region(3),
            ]
        );
    }

    #[test]
    fn a_filter_drops_empty_groups_and_leaves_the_rest_in_place() {
        assert_eq!(
            grouped(&zone(), "28-60", &[]),
            [
                group(DODO, 2, true),
                Line::Region(0),
                Line::Region(4),
                group(GOAT, 1, true),
                Line::Region(3),
            ]
        );
        assert_eq!(grouped(&zone(), "nothing", &[]), Vec::new());

        // The beetles stay first for their level 1 region, though only the level 50 one is listed.
        let zone = [
            region("Bumble Beetle", BEETLE, (1, 2)),
            region("Fat Dodo", DODO, (10, 20)),
            region("Bumble Beetle", BEETLE, (50, 60)),
        ];
        assert_eq!(
            grouped(&zone, "15-55", &[]),
            [
                group(BEETLE, 1, true),
                Line::Region(2),
                group(DODO, 1, true),
                Line::Region(1),
            ]
        );
    }
}
