//! Where an entity stands, measured on the engine state (shadow play, D-042): how exposed
//! the cell is to the enemies' next turns, how much it lets the entity hit next turn, cover.
//!
//! Estimates, made the same way for a real turn and for ours on the same state so they
//! compare: an enemy threatens a cell when, from a cell it can walk to with its full MP, one
//! of its damaging items (a chip usable by then) targets it (range, launch pattern, line of
//! sight); its damage is that item's average damage (strength or magic and power, the
//! target's shields), used as many times as its TP and use limit allow. Areas hitting the
//! cell without targeting it, and swap costs, are left out.

use std::collections::VecDeque;

use leekwars_data::EffectType;
use leekwars_engine::catalog::Attack;
use leekwars_engine::entity::Entity;
use leekwars_engine::fight::Fight;
use leekwars_engine::geometry;
use leekwars_engine::grid::CellId;
use leekwars_engine::map::EntityId;
use leekwars_engine::stat::FightStat;
use serde::{Deserialize, Serialize};

/// An entity's position.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    /// Its cell.
    pub cell: Option<i32>,
    /// Life, and the most it can have.
    pub life: i32,
    /// Max life.
    pub max_life: i32,
    /// MP it has left.
    pub mp: i32,
    /// Distance (cells, as moves count them) to the nearest living enemy.
    pub nearest_enemy: Option<u32>,
    /// Living enemies in line of sight.
    pub enemies_seeing: u32,
    /// Enemies able to hit it next turn.
    pub threats: u32,
    /// Their estimated damage on it, summed.
    pub threat_damage: f64,
    /// Enemies it can hit next turn from here.
    pub targets: u32,
    /// Its best estimated damage next turn, on one of them.
    pub pressure: f64,
    /// Obstacles and map edges among its four neighbours.
    pub cover: u32,
}

const STEPS: [(i32, i32); 4] = [(0, 1), (-1, 0), (0, -1), (1, 0)];

/// Cells `mover` can end on with `mp` moves (its own cell included).
fn reach(fight: &Fight<'_>, from: CellId, mp: i32) -> Vec<CellId> {
    let map = &fight.map;
    let grid = map.grid();
    let mut dist = vec![i32::MAX; grid.cells().count()];
    dist[from.index()] = 0;
    let mut queue = VecDeque::from([from]);
    let mut out = vec![from];
    while let Some(u) = queue.pop_front() {
        let d = dist[u.index()];
        if d >= mp {
            continue;
        }
        for (dx, dy) in STEPS {
            let Some(c) = grid.offset(u, dx, dy) else {
                continue;
            };
            if dist[c.index()] != i32::MAX || !map.is_available(c) {
                continue;
            }
            dist[c.index()] = d + 1;
            out.push(c);
            queue.push_back(c);
        }
    }
    out
}

/// Average damage of one use of `attack` by `by` on `on` (0: no damage).
fn damage(attack: &Attack, by: &Entity, on: &Entity) -> f64 {
    let power = 1.0 + f64::from(by.stat(FightStat::Power).max(0)) / 100.0;
    let mut total = 0.0;
    for e in &attack.effects {
        let avg = e.value1 + e.value2 / 2.0;
        match e.kind {
            EffectType::Damage => {
                let raw =
                    avg * (1.0 + f64::from(by.stat(FightStat::Strength).max(0)) / 100.0) * power;
                let rel = f64::from(on.stat(FightStat::RelativeShield)) / 100.0;
                let abs = f64::from(on.stat(FightStat::AbsoluteShield));
                total += (raw * (1.0 - rel) - abs).max(0.0);
            }
            EffectType::Poison => {
                let per_turn =
                    avg * (1.0 + f64::from(by.stat(FightStat::Magic).max(0)) / 100.0) * power;
                total += per_turn * f64::from(e.turns.max(1));
            }
            _ => {}
        }
    }
    total
}

/// The damaging items `by` can use next turn.
fn attacks<'c>(fight: &Fight<'c>, by: &Entity) -> Vec<&'c Attack> {
    let catalog = fight.catalog;
    let weapons = by.weapons.iter().filter_map(|&w| catalog.weapon(w));
    let chips = by.chips.iter().filter(|&&c| {
        by.cooldowns
            .iter()
            .find(|(id, _)| *id == c)
            .is_none_or(|&(_, left)| left <= 1)
    });
    weapons
        .chain(chips.filter_map(|&c| catalog.chip(c)))
        .filter(|a| {
            a.effects
                .iter()
                .any(|e| matches!(e.kind, EffectType::Damage | EffectType::Poison))
        })
        .collect()
}

/// `by`'s estimated damage on `on` next turn, if it can reach it (by its best item, used as
/// often as allowed).
fn threat(fight: &Fight<'_>, by: EntityId, on: EntityId) -> Option<f64> {
    let (b, o) = (fight.entity(by), fight.entity(on));
    let (Some(from), Some(target)) = (b.cell, o.cell) else {
        return None;
    };
    let grid = fight.map.grid();
    let cells = reach(fight, from, b.stat(FightStat::Mp).max(0));
    let tp = b.stat(FightStat::Tp).max(0);
    let mut best: Option<f64> = None;
    for a in attacks(fight, b) {
        if a.cost <= 0 || a.cost > tp {
            continue;
        }
        let g = geometry::AttackGeometry {
            launch: a.launch,
            min_range: a.min_range,
            max_range: a.max_range,
            needs_los: a.los,
            area: a.area,
        };
        let hits = cells.iter().any(|&c| {
            grid.distance(c, target) <= u32::from(a.max_range)
                && geometry::can_target(&fight.map, &g, c, target)
        });
        if !hits {
            continue;
        }
        let uses = if a.max_uses > 0 {
            (tp / a.cost).min(a.max_uses)
        } else {
            tp / a.cost
        };
        let d = damage(a, b, o) * f64::from(uses);
        best = Some(best.map_or(d, |x: f64| x.max(d)));
    }
    best
}

fn enemies(fight: &Fight<'_>, of: EntityId) -> Vec<EntityId> {
    let team = fight.entity(of).team;
    (0..fight.entities.len())
        .map(|i| EntityId(i as u16))
        .filter(|&id| {
            let e = fight.entity(id);
            e.team != team && e.is_alive() && e.cell.is_some()
        })
        .collect()
}

/// `entity`'s position in `fight`.
pub fn position(fight: &Fight<'_>, entity: EntityId) -> Position {
    let me = fight.entity(entity);
    let mut p = Position {
        cell: me.cell.map(|c| i32::from(c.0)),
        life: me.life,
        max_life: me.max_life,
        mp: me.mp(),
        ..Position::default()
    };
    let Some(cell) = me.cell else { return p };
    let map = &fight.map;
    let grid = map.grid();
    p.cover = STEPS
        .iter()
        .filter(|&&(dx, dy)| {
            grid.offset(cell, dx, dy)
                .is_none_or(|c| !map.is_walkable(c))
        })
        .count() as u32;
    for e in enemies(fight, entity) {
        let Some(ec) = fight.entity(e).cell else {
            continue;
        };
        let d = grid.distance(cell, ec);
        p.nearest_enemy = Some(p.nearest_enemy.map_or(d, |n| n.min(d)));
        if geometry::line_of_sight(map, ec, cell, &[ec, cell]) {
            p.enemies_seeing += 1;
        }
        if let Some(t) = threat(fight, e, entity) {
            p.threats += 1;
            p.threat_damage += t;
        }
        if let Some(t) = threat(fight, entity, e) {
            p.targets += 1;
            p.pressure = p.pressure.max(t);
        }
    }
    p
}
