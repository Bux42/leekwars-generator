//! The four boss arenas: map, player start cells and mob team, as real records show them
//! (`data/bosses.json`, built from `fight/get` records of boss fights; `docs/rules/bosses.md`).

use std::sync::OnceLock;

use leekwars_data::EntityType;
use leekwars_engine::grid::{CellId, Grid};
use leekwars_engine::mapgen::FixedMap;
use leekwars_engine::rng::FightRng;
use leekwars_engine::setup::EntitySpec;
use leekwars_engine::stat::{FightStat, StatVec};
use num_enum::{IntoPrimitive, TryFromPrimitive};
use serde::Deserialize;

/// A boss, by its site id (`BOSS_*`, `getFightBoss`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, IntoPrimitive, TryFromPrimitive)]
#[repr(i64)]
pub enum Boss {
    /// Nasu Samurai (level 100).
    NasuSamurai = 1,
    /// Fennel King (level 200): the Graal and its crystals.
    FennelKing = 2,
    /// Evil Pumpkin (level 300): the cipher.
    EvilPumpkin = 3,
    /// Fennel & Pumpkin (level 300, event boss): both mechanics.
    FennelPumpkin = 1023,
}

impl Boss {
    /// Every boss.
    pub const ALL: [Boss; 4] = [
        Boss::NasuSamurai,
        Boss::FennelKing,
        Boss::EvilPumpkin,
        Boss::FennelPumpkin,
    ];

    /// The site's name (`boss/get-all`).
    pub fn name(self) -> &'static str {
        match self {
            Boss::NasuSamurai => "nasu_samurai",
            Boss::FennelKing => "fennel_king",
            Boss::EvilPumpkin => "evil_pumpkin",
            Boss::FennelPumpkin => "fennel_pumpkin",
        }
    }

    /// A boss by name (`nasu_samurai`, …, short forms `nasu`, `fennel`, `pumpkin`,
    /// `fennel_pumpkin`) or id.
    pub fn parse(s: &str) -> Option<Boss> {
        if let Ok(n) = s.parse::<i64>() {
            return Boss::try_from(n).ok();
        }
        match s {
            "nasu_samurai" | "nasu" | "samurai" => Some(Boss::NasuSamurai),
            "fennel_king" | "fennel" | "king" => Some(Boss::FennelKing),
            "evil_pumpkin" | "pumpkin" => Some(Boss::EvilPumpkin),
            "fennel_pumpkin" | "fennel&pumpkin" => Some(Boss::FennelPumpkin),
            _ => None,
        }
    }

    /// Whether the Graal and its crystals are in the arena.
    pub fn has_graal(self) -> bool {
        matches!(self, Boss::FennelKing | Boss::FennelPumpkin)
    }

    /// Whether the cipher (awakenings on spoken cells) is played.
    pub fn has_cipher(self) -> bool {
        matches!(self, Boss::EvilPumpkin | Boss::FennelPumpkin)
    }

    /// The arena.
    pub fn arena(self) -> &'static Arena {
        arenas()
            .iter()
            .find(|a| a.boss == i64::from(self))
            .expect("every boss has an arena")
    }
}

/// One mob of an arena.
#[derive(Clone, Debug, Deserialize)]
pub struct MobSpec {
    /// Name (`graal`, `red_crystal`, `fennel_king`…; `getName`).
    pub name: String,
    /// Skin (`getMobType`, `MOB_*`).
    pub skin: i64,
    /// Level.
    pub level: i32,
    /// Life (max life when awakened, for those dead at start).
    pub life: i32,
    /// Turn points.
    pub tp: i32,
    /// Movement points.
    pub mp: i32,
    /// Strength.
    pub strength: i32,
    /// Wisdom.
    pub wisdom: i32,
    /// Agility.
    pub agility: i32,
    /// Resistance.
    pub resistance: i32,
    /// Science.
    pub science: i32,
    /// Magic.
    pub magic: i32,
    /// Frequency.
    pub frequency: i32,
    /// Cores.
    pub cores: i32,
    /// RAM.
    pub ram: i32,
    /// Start cell; `None` for the crystals (random cells) and the mobs dead at start.
    pub cell: Option<i32>,
    /// Dead at start (awakened later by the cipher).
    pub dead: bool,
    /// Weapons (item ids) seen in records.
    pub weapons: Vec<i32>,
    /// Chips seen in records (and, on the pumpkin side, awakening and exasperation).
    pub chips: Vec<i32>,
    /// Share of its turns in which the real mob used each item (item id → rate), from the
    /// records checked by `boss-check`.
    #[serde(default)]
    pub rates: std::collections::BTreeMap<i32, f64>,
    /// The chip sets real instances of this mob used over a whole fight (instances that played
    /// at least 8 turns), with how many showed each: the server draws a mob's chips per fight
    /// and instance (`docs/rules/bosses.md` §7). Empty: every instance has `chips`.
    #[serde(default)]
    pub kits: Vec<Kit>,
    /// Share of its turns in which the real mob spoke a cipher number (pumpkin side; records of
    /// this boss, won and lost): mobs do not speak on every turn (`docs/rules/bosses.md` §6).
    /// `None`: every turn.
    #[serde(default)]
    pub speak: Option<f64>,
}

/// A chip set seen on real instances of a mob.
#[derive(Clone, Debug, Deserialize)]
pub struct Kit {
    /// Chip ids.
    pub chips: Vec<i32>,
    /// Instances seen with it.
    pub n: u32,
}

/// The boss mechanics' chips, which every instance keeps whatever its kit.
const MECHANICS: [i32; 7] = [413, 415, 417, 418, 419, 425, 448];

impl MobSpec {
    /// The chips of one instance: a kit drawn by its share of the records (the boss
    /// mechanics' chips always kept), or every chip seen when there is no kit.
    pub fn draw_chips(&self, rng: &mut FightRng) -> Vec<i32> {
        let total: u32 = self.kits.iter().map(|k| k.n).sum();
        if total == 0 {
            return self.chips.clone();
        }
        let mut pick = rng.int(0, total as i32 - 1);
        let kit = self
            .kits
            .iter()
            .find(|k| {
                pick -= k.n as i32;
                pick < 0
            })
            .unwrap_or(&self.kits[0]);
        let mut chips = kit.chips.clone();
        for &c in &self.chips {
            if MECHANICS.contains(&c) && !chips.contains(&c) {
                chips.push(c);
            }
        }
        chips
    }

    /// How often the real mob uses `item` (0 when never seen).
    pub fn rate(&self, item: i32) -> f64 {
        self.rates.get(&item).copied().unwrap_or(0.0)
    }
}

impl MobSpec {
    /// One of the Graal's crystals.
    pub fn is_crystal(&self) -> bool {
        self.name.ends_with("_crystal")
    }
}

/// The fixed map of an arena.
#[derive(Clone, Debug, Deserialize)]
pub struct ArenaMap {
    /// Map id.
    pub id: u32,
    /// Theme.
    pub theme: i32,
    /// Obstacles: anchor cell and obstacle id, in the records' order.
    pub obstacles: Vec<(i32, i32)>,
}

/// A boss arena.
#[derive(Clone, Debug, Deserialize)]
pub struct Arena {
    /// Boss id.
    pub boss: i64,
    /// Boss name.
    pub name: String,
    /// Records the facts were read from (fights since 2026-08, the current rules).
    pub records: u32,
    /// The record the map and characteristics come from.
    pub reference_record: u64,
    /// The map.
    pub map: ArenaMap,
    /// Player start cells, by slot (players in fight-id order).
    pub player_cells: Vec<i32>,
    /// The mob team, in fight-id order (after the players).
    pub mobs: Vec<MobSpec>,
    /// The cells the records' crystals started on (Fennel King: inside the castle); empty:
    /// any free cell.
    #[serde(default)]
    pub crystal_cells: Vec<i32>,
}

fn arenas() -> &'static [Arena] {
    static ARENAS: OnceLock<Vec<Arena>> = OnceLock::new();
    ARENAS.get_or_init(|| {
        serde_json::from_str(include_str!("../data/bosses.json")).expect("bosses.json is valid")
    })
}

impl Arena {
    /// The boss.
    pub fn boss(&self) -> Boss {
        Boss::try_from(self.boss).expect("known boss")
    }

    /// The engine's fixed map.
    pub fn fixed_map(&self) -> FixedMap {
        let grid = Grid::standard();
        FixedMap {
            id: self.map.id,
            obstacles: self
                .map
                .obstacles
                .iter()
                .filter_map(|&(c, o)| Some((grid.cell(c)?, o)))
                .collect(),
            theme: self.map.theme,
        }
    }

    /// Start cell of player slot `slot` (0–7).
    pub fn player_cell(&self, slot: usize) -> Option<CellId> {
        self.player_cells
            .get(slot)
            .and_then(|&c| Grid::standard().cell(c))
    }

    /// The mob team as engine entities on engine team `team`, for a fight with `players`
    /// players (their start cells are kept free). Each mob's chips are a kit drawn from
    /// `seed` ([`MobSpec::draw_chips`]).
    /// Crystals get distinct random free cells drawn from `seed` (the server draws them; they
    /// are anywhere on the map in records), away from the other start cells.
    pub fn mob_entities(&self, team: usize, players: usize, seed: i32) -> Vec<EntitySpec> {
        let grid = Grid::standard();
        let map = {
            let mut m = leekwars_engine::map::Map::new();
            for &(cell, id) in &self.map.obstacles {
                if let Some(c) = grid.cell(cell) {
                    m.place_fixed_obstacle(c, id);
                }
            }
            m
        };
        let mut taken: Vec<CellId> = self
            .player_cells
            .iter()
            .take(players)
            .chain(self.mobs.iter().filter_map(|m| m.cell.as_ref()))
            .filter_map(|&c| grid.cell(c))
            .collect();
        let mut rng = FightRng::new(seed ^ 0x5eed_b055);
        // Fennel King: the records' crystals start inside the castle (`crystal_cells`, the 216
        // cells seen over 2,481 starts), within 18 cells of the Graal; Fennel & Pumpkin's
        // anywhere.
        let graal = self
            .mobs
            .iter()
            .find(|m| m.name == "graal")
            .and_then(|m| m.cell)
            .and_then(|c| grid.cell(c));
        let castle = self.boss == i64::from(Boss::FennelKing);
        let mut kits = FightRng::new(seed ^ 0x6b17_5eed);
        self.mobs
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let mut base = StatVec::ZERO;
                for (stat, value) in [
                    (FightStat::Life, m.life),
                    (FightStat::Tp, m.tp),
                    (FightStat::Mp, m.mp),
                    (FightStat::Frequency, m.frequency),
                    (FightStat::Cores, m.cores),
                    (FightStat::Ram, m.ram),
                    (FightStat::Strength, m.strength),
                    (FightStat::Wisdom, m.wisdom),
                    (FightStat::Agility, m.agility),
                    (FightStat::Resistance, m.resistance),
                    (FightStat::Science, m.science),
                    (FightStat::Magic, m.magic),
                ] {
                    base[stat] = value;
                }
                let cell = if m.is_crystal() {
                    let mut pick = None;
                    for _ in 0..10_000 {
                        let c = grid.cell(rng.int(0, grid.len() as i32 - 1));
                        if let Some(c) = c
                            && map.is_available(c)
                            && !taken.contains(&c)
                            && (self.crystal_cells.is_empty()
                                || self.crystal_cells.contains(&i32::from(c.0)))
                            && (!castle
                                || (c.0 <= 415 && graal.is_some_and(|g| grid.distance(c, g) <= 18)))
                        {
                            pick = Some(c);
                            break;
                        }
                    }
                    if let Some(c) = pick {
                        taken.push(c);
                    }
                    pick
                } else {
                    m.cell.and_then(|c| grid.cell(c))
                };
                EntitySpec {
                    real_id: -(i as i64) - 1,
                    kind: EntityType::Mob,
                    team,
                    level: m.level,
                    name: m.name.clone(),
                    farmer: 0,
                    base,
                    weapons: m.weapons.clone(),
                    chips: m.draw_chips(&mut kits),
                    dead: m.dead,
                    loot: None,
                    cell,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_boss_has_an_arena() {
        for b in Boss::ALL {
            let a = b.arena();
            assert_eq!(a.boss(), b);
            assert!(a.player_cells.len() >= 8, "{}", a.name);
            assert!(!a.mobs.is_empty());
        }
        assert_eq!(Boss::FennelKing.arena().mobs.len(), 13);
        assert_eq!(Boss::parse("pumpkin"), Some(Boss::EvilPumpkin));
        assert_eq!(Boss::parse("1023"), Some(Boss::FennelPumpkin));
    }

    #[test]
    fn crystals_get_distinct_free_cells() {
        let a = Boss::FennelKing.arena();
        let mobs = a.mob_entities(1, 4, 7);
        let crystals: Vec<_> = mobs
            .iter()
            .filter(|m| m.name.ends_with("_crystal"))
            .map(|m| m.cell.expect("placed"))
            .collect();
        assert_eq!(crystals.len(), 4);
        for (i, c) in crystals.iter().enumerate() {
            assert!(!crystals[i + 1..].contains(c));
        }
    }
}
