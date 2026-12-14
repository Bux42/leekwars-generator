//! The fight record (`fight/get` format) of a scenario fight, as the oracle's runner builds it
//! around the official generator's fight JSON.

use std::collections::BTreeMap;

use leekwars_data::{ChipId, EntityType, FightContext, FightType, ItemId};
use leekwars_engine::entity::Entity as EngineEntity;
use leekwars_engine::fight::Fight;
use leekwars_engine::stat::FightStat;
use leekwars_fightlog::{
    Action, Entity, Equipment, Extra, FarmerSummary, Farmers, FightData, FightMap, FightRecord,
    LeekSummary, Report, ReportLeek,
};
use leekwars_ls::FightOutput;
use serde_json::{Value, json};

use crate::scenario::Prepared;

/// Width and height parameters of the standard map.
const MAP_SIZE: u16 = 18;

fn extra(pairs: &[(&str, Value)]) -> Extra {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

/// An entity of `data.leeks`: its starting characteristics and where it appeared.
fn entity(e: &EngineEntity, cell: Option<u32>) -> Entity {
    let s = |stat| e.base[stat];
    let mut more = vec![
        ("skin", json!(e.summon_template.unwrap_or(0))),
        ("hat", Value::Null),
        ("metal", json!(false)),
        ("face", json!(0)),
        ("orientation", json!(if e.summon { -1 } else { 0 })),
    ];
    if e.summon {
        more.push(("critical", json!(e.critical_summon)));
    }
    Entity {
        id: i32::from(e.id.0),
        name: e.name.clone(),
        kind: i64::from(e.kind) as i32 - 1,
        team: e.team as i32 + 1,
        farmer: e.farmer,
        level: e.level.clamp(0, i32::from(u16::MAX)) as u16,
        summon: e.summon,
        owner: e.owner.map(|o| i32::from(o.0)),
        cell,
        life: s(FightStat::Life),
        strength: s(FightStat::Strength),
        wisdom: s(FightStat::Wisdom),
        agility: s(FightStat::Agility),
        resistance: s(FightStat::Resistance),
        science: s(FightStat::Science),
        magic: s(FightStat::Magic),
        frequency: s(FightStat::Frequency),
        cores: s(FightStat::Cores),
        ram: s(FightStat::Ram),
        tp: s(FightStat::Tp),
        mp: s(FightStat::Mp),
        equipment: (!e.summon).then(|| Equipment {
            weapons: e.weapons.iter().map(|&w| ItemId::new(w as u16)).collect(),
            // The official generator lists them by id.
            chips: {
                let mut chips: Vec<ChipId> =
                    e.chips.iter().map(|&c| ChipId::new(c as u16)).collect();
                chips.sort_unstable();
                chips
            },
            components: Vec::new(),
            loadout: None,
            extra: Extra::new(),
        }),
        extra: extra(&more),
    }
}

/// One side of the record: its leeks, their results, their farmers.
type Side = (
    Vec<LeekSummary>,
    Vec<ReportLeek>,
    BTreeMap<String, FarmerSummary>,
);

/// Builds the record of a fight played from `prepared`.
pub fn build(prepared: &Prepared<'_>, out: &FightOutput) -> FightRecord {
    let spec = &prepared.setup.spec;
    // The fight's start again (deterministic): map, start cells and start order.
    let start = Fight::setup(spec);
    let initial = start.entities.len();

    // data.leeks: the starting entities in start order, then the summons in creation order.
    let summon_cells: BTreeMap<i32, u32> = out
        .actions
        .iter()
        .filter_map(|a| match a {
            Action::Summon { summon, cell, .. } => Some((*summon, *cell as u32)),
            _ => None,
        })
        .collect();
    let mut leeks: Vec<Entity> = start
        .initial_order
        .iter()
        .map(|&id| {
            let e = out
                .entities
                .get(usize::from(id.0))
                .unwrap_or(start.entity(id));
            let mut r = entity(e, start.entity(id).cell.map(|c| u32::from(c.0)));
            // A chest's skin is its kind.
            if e.kind == EntityType::Chest {
                let skin = prepared
                    .setup
                    .info
                    .entities
                    .get(usize::from(id.0))
                    .map_or(0, |i| i.skin);
                r.extra.insert("skin".to_owned(), json!(skin));
            }
            // Dead at start (a boss fight's sleeping mobs): the site shows no life.
            if !start.entity(id).is_alive() {
                r.life = 0;
            }
            r
        })
        .collect();
    leeks.extend(out.entities.iter().skip(initial).map(|e| {
        let fid = i32::from(e.id.0);
        entity(e, summon_cells.get(&fid).copied())
    }));

    // Operations by fid, a summon's going to its summoner.
    let mut ops: BTreeMap<String, u64> = BTreeMap::new();
    for &[_, fid, n] in &out.turn_ops {
        let owner = out
            .entities
            .get(fid as usize)
            .and_then(|e| e.owner)
            .map_or(fid, |o| i64::from(o.0));
        *ops.entry(owner.to_string()).or_default() += n.max(0) as u64;
    }

    let mut dead = BTreeMap::new();
    for e in out.entities.iter().take(initial) {
        dead.insert(e.real_id.to_string(), !e.is_alive());
    }

    // A fixed map lists its obstacles by obstacle id, as the site's records do.
    let fixed = prepared.setup.spec.fixed_map.as_ref();
    let obstacles = match fixed {
        Some(m) => m
            .obstacles
            .iter()
            .map(|(cell, id)| (cell.0.to_string(), *id))
            .collect(),
        None => start
            .map
            .obstacle_anchors()
            .map(|(cell, size)| (cell.0.to_string(), i32::from(size)))
            .collect(),
    };
    let data = FightData {
        version: 1,
        map: FightMap {
            id: fixed.map(|m| u64::from(m.id)),
            width: MAP_SIZE,
            height: MAP_SIZE,
            kind: start.map.theme,
            obstacles,
            pattern: None,
            extra: Extra::new(),
        },
        leeks,
        actions: out.actions.clone(),
        dead,
        ops,
        extra: Extra::new(),
    };

    let win = if out.winner >= 0 { out.winner + 1 } else { 0 };
    let mut sides: [Side; 2] = Default::default();
    // Chests and turrets are on neither side, as on the site.
    for (fid, e) in spec.entities.iter().enumerate() {
        if matches!(e.kind, EntityType::Chest | EntityType::Turret) {
            continue;
        }
        let side = &mut sides[usize::from(prepared.teams[fid] != 0)];
        let level = e.level.clamp(0, i32::from(u16::MAX)) as u16;
        side.0.push(LeekSummary {
            id: e.real_id,
            name: e.name.clone(),
            level,
            farmer: (e.farmer > 0).then_some(e.farmer),
            extra: Extra::new(),
        });
        side.1.push(ReportLeek {
            id: e.real_id,
            name: e.name.clone(),
            level,
            dead: data
                .dead
                .get(&e.real_id.to_string())
                .copied()
                .unwrap_or(false),
            extra: Extra::new(),
        });
        if let Some(name) = prepared.farmer_names.get(&e.farmer) {
            side.2.insert(
                e.farmer.to_string(),
                FarmerSummary {
                    id: e.farmer,
                    name: name.clone(),
                    extra: Extra::new(),
                },
            );
        }
    }
    let [(leeks1, report1, farmers1), (leeks2, report2, farmers2)] = sides;
    let [team1_name, team2_name] = prepared.side_names.clone();
    FightRecord {
        id: u64::try_from(prepared.setup.info.fight_id).unwrap_or(0),
        fight_type: FightType::from(i64::from(spec.fight_type)),
        context: FightContext::from(i64::from(spec.context)),
        status: 2,
        winner: win,
        starter: None,
        seed: i64::from(spec.seed),
        date: 0,
        year: 0,
        tournament: -1,
        views: 0,
        leeks1,
        leeks2,
        farmers1: Farmers::ById(farmers1),
        farmers2: Farmers::ById(farmers2),
        team1_name,
        team2_name,
        farmer1: None,
        farmer2: None,
        team1: None,
        team2: None,
        boss_name: None,
        report: Report {
            duration: out.duration.max(0) as u32,
            win,
            leeks1: Some(report1),
            leeks2: Some(report2),
            extra: Extra::new(),
        },
        data,
        trophies: Vec::new(),
        comments: Vec::new(),
        extra: Extra::new(),
    }
}
