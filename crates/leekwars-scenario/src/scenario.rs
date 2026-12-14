//! The scenario format (`oracle/README.md`) and its translation into a [`FightSetup`].

use std::collections::BTreeMap;

use leekwars_controller::api::{EntityInfo, FightInfo, TeamInfo};
use leekwars_data::{EntityType, FightContext, FightType};
use leekwars_engine::catalog::Catalog;
use leekwars_engine::grid::Grid;
use leekwars_engine::setup::{EntitySpec, FightSpec};
use leekwars_engine::stat::{FightStat, StatVec};
use leekwars_ls::{AiSource, EntitySetup, FightSetup};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Error;
use crate::chest::{self, ChestKind};

/// Fight type names, by code.
const FIGHT_TYPES: [&str; 8] = [
    "solo",
    "farmer",
    "team",
    "battle_royale",
    "boss",
    "war",
    "chest_hunt",
    "colossus",
];

/// Fight context names, by code.
const CONTEXTS: [&str; 6] = [
    "test",
    "challenge",
    "garden",
    "tournament",
    "ai_tournament",
    "battle_royale",
];

/// A numeric game code given by number or by name (`"solo"` or `0`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Code {
    /// The code itself.
    Number(i64),
    /// Its name.
    Name(String),
}

impl Code {
    fn resolve(&self, names: &[&str], what: &str) -> Result<i64, Error> {
        match self {
            Code::Number(n) => Ok(*n),
            Code::Name(s) => names
                .iter()
                .position(|n| n == s)
                .map(|i| i as i64)
                .ok_or_else(|| Error::BadRequest(format!("unknown {what} `{s}`"))),
        }
    }
}

/// A fight to run: teams of leeks with their builds and LeekScript AIs.
///
/// Every field has a default. Unknown fields are rejected.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scenario {
    /// Anything; echoed in the result.
    pub id: Value,
    /// Fight type (`solo`, `farmer`, `team`, `battle_royale`, …, or the code). Default solo.
    #[serde(rename = "type")]
    pub fight_type: Code,
    /// Fight context (`test`, `challenge`, `garden`, …, or the code). Default garden.
    pub context: Code,
    /// Random seed. Default 1.
    pub seed: i32,
    /// Turn limit. Default 64.
    pub max_turns: i32,
    /// Life tie-break for draws.
    pub draw_check_life: bool,
    /// Fight id (`getFightID`, the record's id). Default 0.
    pub fight_id: i64,
    /// Accepted for compatibility with the oracle; not used.
    pub timeout_ms: Option<u64>,
    /// A fixed map: not supported yet, must be absent or null.
    pub map: Value,
    /// Farmers (names and countries); one named `Farmer <id>` is made for every other farmer
    /// id an entity uses.
    pub farmers: Vec<Farmer>,
    /// The teams, in order (the first team is side 1 of the record).
    pub teams: Vec<Team>,
    /// A boss fight (`1`, `"nasu_samurai"`, `"fennel_king"`, `"evil_pumpkin"`,
    /// `"fennel_pumpkin"`, …): the scenario's single team fights the boss's mob team on the
    /// boss's fixed map, from the arena's start cells (an entity's `cell` overrides its
    /// slot's); the fight type is boss, the mobs are played by `leekwars-boss`'s AIs. Not part
    /// of the oracle's format (the official generator has no mob AIs).
    pub boss: Option<Code>,
}

impl Default for Scenario {
    fn default() -> Self {
        Scenario {
            id: Value::Null,
            fight_type: Code::Number(0),
            context: Code::Number(2),
            seed: 1,
            max_turns: 64,
            draw_check_life: false,
            fight_id: 0,
            timeout_ms: None,
            map: Value::Null,
            farmers: Vec::new(),
            teams: Vec::new(),
            boss: None,
        }
    }
}

/// A farmer of the scenario.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Farmer {
    /// Farmer id.
    pub id: i64,
    /// Name (default `Farmer <id>`).
    pub name: Option<String>,
    /// Country code (default `fr`).
    pub country: Option<String>,
}

/// A team of the scenario.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Team {
    /// Team id: above 0, a real team (`getTeamID`, `getTeamName`). Default 0.
    pub id: i64,
    /// Team name (default `Team <id>`; teams with id 0 have no name).
    pub name: Option<String>,
    /// Its leeks.
    pub entities: Vec<Entity>,
}

/// Entity types a scenario can hold, by name, from code 1 (the LeekScript `ENTITY_*`
/// constants).
const ENTITY_TYPES: [&str; 5] = ["leek", "bulb", "turret", "chest", "mob"];

/// An entity of the scenario: a leek, a turret, or a chest.
///
/// A turret (`"type": "turret"`) is a team fight's turret, as the site's server gives it to the
/// generator: its level, characteristics, weapons, chips and AI (the team's) are the entity's
/// fields, like a leek's; it belongs to no farmer (`farmer` −1 unless given) and is named
/// `turret`. The engine gives it the permanent STATIC state, and a team whose turret dies
/// loses. On the site a team fight has one turret per team.
///
/// A chest (`"type": "chest"`, with its kind in `chest`) takes its kind's level,
/// characteristics and chips ([`crate::chest::CHEST_KINDS`]) whatever the build fields say,
/// belongs to no farmer (`farmer` −1 unless given), is named after its kind and plays the
/// built-in chest AI ([`crate::chest::CHEST_AI`]) unless `ai` gives one. Put each chest alone
/// in its own team, after the players' teams: it is then everyone's enemy, as on the site,
/// and the engine places it as far from the nearest leek of the first team as from the
/// nearest leek of the second.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Entity {
    /// Entity type: `leek` (default), `turret` or `chest` (or the `ENTITY_*` code: 1, 3, 4).
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<Code>,
    /// A chest's kind: `wood`, `iron`, `diamond` (or the `CHEST_*` code: 1, 2, 3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chest: Option<Code>,
    /// A chest's loot, as the site's host gives it (logged when it is opened); default `{}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loot: Option<Value>,
    /// Leek id (default: rank in the scenario, from 1).
    pub id: Option<i64>,
    /// Name (default `Leek <id>`; `turret` for a turret, the kind's name for a chest).
    pub name: Option<String>,
    /// Farmer id (default: team rank + 1; −1 for a turret or a chest).
    pub farmer: Option<i64>,
    /// Level. Default 1.
    pub level: i32,
    /// Life. Default 100.
    pub life: i32,
    /// Turn points. Default 10.
    pub tp: i32,
    /// Movement points. Default 3.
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
    /// Frequency. Default 100.
    pub frequency: i32,
    /// Cores. Default 1.
    pub cores: i32,
    /// RAM. Default 6.
    pub ram: i32,
    /// Weapons (item ids, 37 = pistol).
    pub weapons: Vec<i32>,
    /// Chips (chip ids).
    pub chips: Vec<i32>,
    /// Start cell (honoured on fixed maps only).
    pub cell: Option<i32>,
    /// Its LeekScript AI (none: no AI equipped).
    pub ai: Option<Ai>,
    /// Stored registers (values that are not strings are stored as their JSON text).
    pub registers: Option<BTreeMap<String, Value>>,
}

impl Default for Entity {
    fn default() -> Self {
        Entity {
            kind: None,
            chest: None,
            loot: None,
            id: None,
            name: None,
            farmer: None,
            level: 1,
            life: 100,
            tp: 10,
            mp: 3,
            strength: 0,
            wisdom: 0,
            agility: 0,
            resistance: 0,
            science: 0,
            magic: 0,
            frequency: 100,
            cores: 1,
            ram: 6,
            weapons: Vec::new(),
            chips: Vec::new(),
            cell: None,
            ai: None,
            registers: None,
        }
    }
}

/// What a scenario entity is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityKind {
    /// A leek.
    Leek,
    /// A team fight's turret.
    Turret,
    /// A chest of this kind.
    Chest(&'static ChestKind),
}

impl Entity {
    /// What the entity is. Errors on an unknown or unsupported type, a chest without a known
    /// kind, another entity with one.
    pub fn entity_kind(&self) -> Result<EntityKind, Error> {
        let kind = match &self.kind {
            None => 1,
            Some(code) => {
                code.resolve(&ENTITY_TYPES, "entity type")?
                    + i64::from(matches!(code, Code::Name(_)))
            }
        };
        match (kind, &self.chest) {
            (1, None) => Ok(EntityKind::Leek),
            (3, None) => Ok(EntityKind::Turret),
            (1 | 3, Some(_)) => Err(Error::BadRequest(
                "`chest` is for entities of type `chest`".into(),
            )),
            (4, Some(code)) => {
                let kind = match code {
                    Code::Number(n) => ChestKind::from_code(*n),
                    Code::Name(s) => ChestKind::from_name(s),
                };
                kind.map(EntityKind::Chest).ok_or_else(|| {
                    Error::BadRequest(format!(
                        "unknown chest kind {} (wood, iron, diamond or 1 to 3)",
                        serde_json::to_string(code).unwrap_or_default()
                    ))
                })
            }
            (4, None) => Err(Error::BadRequest(
                "a chest needs its kind: `chest`: wood, iron or diamond".into(),
            )),
            (k, _) => Err(Error::BadRequest(format!(
                "entity type {k} is not supported in scenarios (leek 1, turret 3, chest 4)"
            ))),
        }
    }

    /// The kind of a chest entity, `None` for a leek or a turret. Errors as
    /// [`Entity::entity_kind`].
    pub fn chest_kind(&self) -> Result<Option<&'static ChestKind>, Error> {
        Ok(match self.entity_kind()? {
            EntityKind::Chest(c) => Some(c),
            EntityKind::Leek | EntityKind::Turret => None,
        })
    }
}

/// A LeekScript AI: its files (in its farmer's root folder) and entry file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ai {
    /// Entry file (default: the only file, else `main.leek`).
    pub entry: Option<String>,
    /// Files by path (`main.leek`, `lib/u.leek`).
    pub files: BTreeMap<String, String>,
    /// A one-file AI's code, stored as the entry file.
    pub code: Option<String>,
    /// Language version. Default 4.
    pub version: u8,
    /// Strict mode.
    pub strict: bool,
}

impl Default for Ai {
    fn default() -> Self {
        Ai {
            entry: None,
            files: BTreeMap::new(),
            code: None,
            version: 4,
            strict: false,
        }
    }
}

impl Ai {
    /// The AI as the controller compiles it. Errors when the entry is not among the files.
    pub fn source(&self) -> Result<AiSource, Error> {
        let mut files = BTreeMap::new();
        if let Some(code) = &self.code {
            let entry = self.entry.as_deref().unwrap_or("main.leek");
            files.insert(entry.to_owned(), code.clone());
        }
        for (k, v) in &self.files {
            files.insert(k.clone(), v.clone());
        }
        let entry = match &self.entry {
            Some(e) => e.clone(),
            None if files.len() == 1 => files.keys().next().cloned().unwrap_or_default(),
            None => "main.leek".to_owned(),
        };
        if !files.contains_key(&entry) {
            return Err(Error::BadRequest(format!(
                "AI entry `{entry}` is not among its files"
            )));
        }
        Ok(AiSource {
            files,
            entry,
            version: self.version,
            strict: self.strict,
        })
    }
}

/// The id the oracle's in-memory file system gives an AI's entry file (`getAIID`): Java's
/// `String.hashCode` of `"<farmer>:<path>:<code>"`, masked to 28 bits.
fn file_id(farmer: i64, ai: &AiSource) -> i64 {
    let code = ai.files.get(&ai.entry).map_or("", String::as_str);
    let key = format!("{farmer}:{}:{code}", ai.entry);
    let hash = key
        .encode_utf16()
        .fold(0i32, |h, u| h.wrapping_mul(31).wrapping_add(i32::from(u)));
    i64::from(hash & 0xfff_ffff)
}

/// A scenario resolved against a catalog: the fight setup plus what the record needs.
pub struct Prepared<'c> {
    /// The fight with its LeekScript controllers.
    pub setup: FightSetup<'c>,
    /// Engine team of each starting entity, by fid.
    pub teams: Vec<usize>,
    /// Farmers by id: name.
    pub farmer_names: BTreeMap<i64, String>,
    /// Team names of sides 1 and 2, when their team has an id.
    pub side_names: [Option<String>; 2],
    /// Leek id → fid.
    pub fight_ids: BTreeMap<String, usize>,
    /// The boss of a boss fight (its mobs follow the scenario's entities).
    pub boss: Option<leekwars_boss::Boss>,
}

impl Prepared<'_> {
    /// Plays the fight (`plugins`: the AIs' compiled plugins, if any); a boss fight's mobs are
    /// played by their native AIs.
    pub fn play(&self, plugins: Option<&leekwars_ls::AiPlugins>) -> leekwars_ls::FightOutput {
        match self.boss {
            Some(boss) => {
                let mut mobs = leekwars_boss::MobAis::new(
                    boss,
                    &self.setup.spec.entities,
                    self.setup.spec.seed,
                );
                leekwars_ls::run_fight_with_natives(&self.setup, plugins, &mut mobs)
            }
            None => match plugins {
                Some(p) => leekwars_ls::run_fight_with_plugins(&self.setup, p),
                None => leekwars_ls::run_fight(&self.setup),
            },
        }
    }

    /// [`Prepared::play`] profiling the operations of the AIs of the starting entities
    /// `profiled` (fids; see [`leekwars_ls::run_fight_profiled`]): the same fight, with one
    /// profile per profiled entity that has an AI.
    pub fn play_profiled(
        &self,
        plugins: Option<&leekwars_ls::AiPlugins>,
        profiled: &[usize],
    ) -> (leekwars_ls::FightOutput, Vec<leekwars_ls::AiProfile>) {
        match self.boss {
            Some(boss) => {
                let mut mobs = leekwars_boss::MobAis::new(
                    boss,
                    &self.setup.spec.entities,
                    self.setup.spec.seed,
                );
                leekwars_ls::run_fight_profiled(&self.setup, plugins, Some(&mut mobs), profiled)
            }
            None => leekwars_ls::run_fight_profiled(&self.setup, plugins, None, profiled),
        }
    }
}

impl Scenario {
    /// Parses a scenario from JSON.
    pub fn from_json(text: &str) -> Result<Self, Error> {
        serde_json::from_str(text).map_err(|e| Error::BadRequest(format!("scenario: {e}")))
    }

    /// Resolves the scenario: the fight setup (`jit`: run the AIs with the JIT where
    /// available) and the facts the fight record needs.
    pub fn prepare<'c>(&self, catalog: &'c Catalog, jit: bool) -> Result<Prepared<'c>, Error> {
        if !self.map.is_null() {
            return Err(Error::BadRequest("fixed maps are not supported yet".into()));
        }
        if self.teams.is_empty() {
            return Err(Error::BadRequest(
                "`teams` must be a non-empty array".into(),
            ));
        }
        let boss = match &self.boss {
            None => None,
            Some(code) => {
                let text = match code {
                    Code::Number(n) => n.to_string(),
                    Code::Name(s) => s.clone(),
                };
                let boss = leekwars_boss::Boss::parse(&text)
                    .ok_or_else(|| Error::BadRequest(format!("unknown boss `{text}`")))?;
                if self.teams.len() != 1 {
                    return Err(Error::BadRequest(
                        "a boss fight has one team (the mobs are added)".into(),
                    ));
                }
                if self.teams[0].entities.len() > 8 {
                    return Err(Error::BadRequest("a boss fight has at most 8 leeks".into()));
                }
                Some(boss)
            }
        };
        let fight_type = if boss.is_some() {
            4
        } else {
            self.fight_type.resolve(&FIGHT_TYPES, "fight type")?
        };
        let context = self.context.resolve(&CONTEXTS, "context")?;

        let mut farmers: BTreeMap<i64, (String, String)> = BTreeMap::new();
        for f in &self.farmers {
            farmers.insert(
                f.id,
                (
                    f.name.clone().unwrap_or_else(|| format!("Farmer {}", f.id)),
                    f.country.clone().unwrap_or_else(|| "fr".to_owned()),
                ),
            );
        }
        let mut next_id = 1;
        let mut resolved = Vec::new();
        for (t, team) in self.teams.iter().enumerate() {
            for e in &team.entities {
                let id = e.id.unwrap_or(next_id);
                next_id += 1;
                let kind = e.entity_kind()?;
                if boss.is_some() {
                    match kind {
                        EntityKind::Leek => {}
                        EntityKind::Turret => {
                            return Err(Error::BadRequest("boss fights have no turrets".into()));
                        }
                        EntityKind::Chest(_) => {
                            return Err(Error::BadRequest("boss fights have no chests".into()));
                        }
                    }
                }
                let farmer = e.farmer.unwrap_or(match kind {
                    EntityKind::Leek => t as i64 + 1,
                    EntityKind::Turret | EntityKind::Chest(_) => -1,
                });
                if farmer > 0 {
                    farmers
                        .entry(farmer)
                        .or_insert_with(|| (format!("Farmer {farmer}"), "fr".to_owned()));
                }
                let ai = match (&e.ai, kind) {
                    (Some(ai), _) => Some(ai.source()?),
                    (None, EntityKind::Chest(_)) => Some(chest::chest_ai()),
                    (None, EntityKind::Leek | EntityKind::Turret) => None,
                };
                resolved.push((t, team, e, id, farmer, ai, kind));
            }
        }
        // Two leeks of a farmer may share files, not disagree on one.
        let mut farmer_files: BTreeMap<(i64, &str), &str> = BTreeMap::new();
        for (_, _, _, _, farmer, ai, _) in &resolved {
            for (path, text) in ai.iter().flat_map(|a| a.files.iter()) {
                let prev = farmer_files.entry((*farmer, path)).or_insert(text);
                if prev != text {
                    return Err(Error::BadRequest(format!(
                        "farmer {farmer} has two different files `{path}`"
                    )));
                }
            }
        }

        let team_infos = self
            .teams
            .iter()
            .map(|team| TeamInfo {
                id: team.id,
                name: Some(if team.id > 0 {
                    team.name
                        .clone()
                        .unwrap_or_else(|| format!("Team {}", team.id))
                } else {
                    String::new()
                }),
                composition: None,
            })
            .collect();
        let mut entities = Vec::new();
        let mut infos = Vec::new();
        let mut setups = Vec::new();
        let mut teams = Vec::new();
        let mut fight_ids = BTreeMap::new();
        for (t, _, e, id, farmer, ai, entity_kind) in resolved {
            let chest = match entity_kind {
                EntityKind::Chest(c) => Some(c),
                EntityKind::Leek | EntityKind::Turret => None,
            };
            let mut base = StatVec::ZERO;
            for (stat, value) in [
                (FightStat::Life, e.life),
                (FightStat::Tp, e.tp),
                (FightStat::Mp, e.mp),
                (FightStat::Frequency, e.frequency),
                (FightStat::Cores, e.cores),
                (FightStat::Ram, e.ram),
                (FightStat::Strength, e.strength),
                (FightStat::Wisdom, e.wisdom),
                (FightStat::Agility, e.agility),
                (FightStat::Resistance, e.resistance),
                (FightStat::Science, e.science),
                (FightStat::Magic, e.magic),
            ] {
                base[stat] = value;
            }
            let (kind, level, weapons, chips) = match entity_kind {
                EntityKind::Chest(c) => {
                    base = c.stats();
                    (EntityType::Chest, c.level, Vec::new(), c.chips.to_vec())
                }
                EntityKind::Turret => (
                    EntityType::Turret,
                    e.level,
                    e.weapons.clone(),
                    e.chips.clone(),
                ),
                EntityKind::Leek => (
                    EntityType::Leek,
                    e.level,
                    e.weapons.clone(),
                    e.chips.clone(),
                ),
            };
            let default_name = || match entity_kind {
                EntityKind::Chest(c) => c.name.to_owned(),
                EntityKind::Turret => "turret".to_owned(),
                EntityKind::Leek => format!("Leek {id}"),
            };
            fight_ids.insert(id.to_string(), entities.len());
            teams.push(t);
            entities.push(EntitySpec {
                real_id: id,
                kind,
                team: t,
                level,
                name: e.name.clone().unwrap_or_else(default_name),
                farmer,
                base,
                weapons,
                chips,
                dead: false,
                loot: chest.and(e.loot.clone()),
                cell: match (e.cell, boss) {
                    (Some(c), _) => Grid::standard().cell(c),
                    (None, Some(b)) => b.arena().player_cell(entities.len()),
                    (None, None) => None,
                },
            });
            let (farmer_name, country) = farmers.get(&farmer).cloned().unzip();
            let farmerless = entity_kind != EntityKind::Leek && farmer <= 0;
            infos.push(EntityInfo {
                ai_name: ai.as_ref().map(|a| a.entry.clone()),
                // As the oracle's: paths start at the farmer's root folder.
                ai_path: ai.as_ref().map(|a| format!("/{}", a.entry)),
                ai_id: ai.as_ref().map_or(0, |a| file_id(farmer, a)),
                ai_owner: farmer,
                farmer_name: (!farmerless)
                    .then(|| farmer_name.unwrap_or_else(|| format!("Farmer {farmer}"))),
                farmer_country: (!farmerless).then(|| country.unwrap_or_else(|| "fr".to_owned())),
                skin: chest.map_or(0, |c| c.code),
            });
            let registers = e.registers.as_ref().map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                        )
                    })
                    .collect()
            });
            setups.push(EntitySetup {
                ai,
                ai_owner: farmer,
                registers,
                leek_id: id,
            });
        }
        let mut fixed_map = None;
        let mut boss_id = 0;
        if let Some(b) = boss {
            let arena = b.arena();
            fixed_map = Some(arena.fixed_map());
            boss_id = i64::from(b);
            let players = entities.len();
            for mob in arena.mob_entities(1, players, self.seed) {
                let skin = arena
                    .mobs
                    .iter()
                    .find(|m| m.name == mob.name)
                    .map_or(0, |m| m.skin);
                teams.push(1);
                setups.push(EntitySetup {
                    ai: None,
                    ai_owner: 0,
                    registers: None,
                    leek_id: mob.real_id,
                });
                infos.push(EntityInfo {
                    ai_name: None,
                    ai_path: None,
                    ai_id: 0,
                    ai_owner: 0,
                    farmer_name: Some("Leek Wars".to_owned()),
                    farmer_country: Some("fr".to_owned()),
                    skin,
                });
                entities.push(mob);
            }
        }
        let side_name = |side: usize| {
            self.teams
                .get(side)
                .filter(|t| t.id > 0)
                .map(|t| t.name.clone().unwrap_or_else(|| format!("Team {}", t.id)))
        };
        Ok(Prepared {
            setup: FightSetup {
                spec: FightSpec {
                    catalog,
                    seed: self.seed,
                    fight_type: FightType::from(fight_type),
                    context: FightContext::from(context),
                    entities,
                    redraw_start_order: false,
                    fixed_map,
                },
                info: FightInfo {
                    fight_id: self.fight_id,
                    boss: boss_id,
                    batch: false,
                    anonymous: false,
                    loadouts: true,
                    teams: team_infos,
                    entities: infos,
                    winner: -1,
                },
                entities: setups,
                max_turns: self.max_turns,
                draw_check_life: self.draw_check_life,
                jit,
            },
            teams,
            farmer_names: farmers.into_iter().map(|(id, (n, _))| (id, n)).collect(),
            side_names: [side_name(0), side_name(1)],
            fight_ids,
            boss,
        })
    }
}
