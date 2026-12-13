//! The turn loop (turns spec §4, §6; effects spec §6).

use leekwars_data::{EffectModifiers, EffectType, EntityType, FightType};
use leekwars_fightlog::Action;

use smallvec::SmallVec;

use crate::effect::EffectKey;
use crate::fight::{Fight, NewEffect};
use crate::map::EntityId;
use crate::stat::FightStat;

/// Plays the AI part of entities' turns.
pub trait Controller {
    /// Plays the AI turn of `entity` (it is the current entity).
    fn play_turn(&mut self, fight: &mut Fight<'_>, entity: EntityId);

    /// Plays the AI of an awakening plant woken by `trigger` (mid-move or mid-attack).
    fn awaken(&mut self, fight: &mut Fight<'_>, plant: EntityId, trigger: EntityId) {
        let _ = (fight, plant, trigger);
    }
}

/// How an entity's turn starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TurnStart {
    /// It died during its turn start: the turn stops there.
    Dead,
    /// An awakening plant: no AI on its own turn, the turn ends at once.
    Asleep,
    /// Its AI plays.
    Play,
}

/// A controller that never acts.
#[derive(Clone, Copy, Debug, Default)]
pub struct Passive;

impl Controller for Passive {
    fn play_turn(&mut self, _fight: &mut Fight<'_>, _entity: EntityId) {}
}

fn fid(id: EntityId) -> i32 {
    i32::from(id.0)
}

impl Fight<'_> {
    /// Runs the fight to its end. A turn started by the step API ([`Fight::advance`]) is
    /// handed to `controller` first, then finished.
    pub fn run(&mut self, controller: &mut dyn Controller) {
        if std::mem::take(&mut self.stepping)
            && let Some(entity) = self.in_turn
        {
            controller.play_turn(self, entity);
            self.in_turn = None;
            self.finish_entity_turn(entity);
            self.end_entity_turn();
        }
        while !self.finished && self.order.turn() <= self.max_turns {
            let Some(entity) = self.order.current() else {
                self.finished = true;
                break;
            };
            self.play_entity_turn(entity, controller);
            self.end_entity_turn();
        }
        self.finished = true;
    }

    pub(crate) fn is_awakening_plant(&self, id: EntityId) -> bool {
        let e = self.entity(id);
        e.kind == EntityType::Plant
            && e.summon_template
                .and_then(|t| self.catalog.summon(t))
                .is_some_and(|t| t.zone > 0)
    }

    /// One entity's turn (turns spec §4.3).
    pub fn play_entity_turn(&mut self, id: EntityId, controller: &mut dyn Controller) {
        match self.begin_entity_turn(id) {
            TurnStart::Dead => return,
            TurnStart::Asleep => {}
            TurnStart::Play => {
                self.in_turn = Some(id);
                controller.play_turn(self, id);
                self.in_turn = None;
            }
        }
        self.finish_entity_turn(id);
    }

    /// The start of an entity's turn, up to its AI (turns spec §4.3): `ENTITY_TURN`, cooldowns,
    /// periodic effects, expiry of the effects it cast.
    pub(crate) fn begin_entity_turn(&mut self, id: EntityId) -> TurnStart {
        self.log(Action::EntityTurn { entity: fid(id) });
        self.woken.retain(|&(mover, _)| mover != id);
        let awakening_plant = self.is_awakening_plant(id);
        if !awakening_plant {
            self.entity_mut(id).tick_cooldowns();
        }
        // Periodic effects on the entity.
        let snapshot: SmallVec<[EffectKey; 16]> = SmallVec::from_slice(&self.entity(id).effects);
        for key in snapshot {
            let Some(effect) = self.effects.get(key) else {
                continue;
            };
            if !effect.is_periodic() {
                continue;
            }
            self.tick_effect(key);
            if !self.entity(id).is_alive() {
                break;
            }
            let Some(effect) = self.effects.get_mut(key) else {
                continue;
            };
            if effect.turns != -1 {
                effect.turns -= 1;
                if effect.turns <= 0 {
                    self.expire_effect(key);
                }
            }
        }
        if self.entity(id).is_alive() {
            // Non-periodic effects the entity cast.
            let launched: SmallVec<[EffectKey; 16]> =
                SmallVec::from_slice(&self.entity(id).launched);
            for key in launched {
                let Some(effect) = self.effects.get_mut(key) else {
                    continue;
                };
                if effect.is_periodic() {
                    continue;
                }
                if effect.turns != -1 {
                    effect.turns -= 1;
                }
                if effect.turns == 0 {
                    let target = effect.target;
                    self.remove_effect(target, key);
                    self.entity_mut(id).launched.retain(|&k| k != key);
                }
            }
        }
        if !self.entity(id).is_alive() {
            TurnStart::Dead
        } else if awakening_plant {
            TurnStart::Asleep
        } else {
            TurnStart::Play
        }
    }

    /// The end of an entity's turn after its AI: counters reset, propagation, `END_TURN`.
    pub(crate) fn finish_entity_turn(&mut self, id: EntityId) {
        let entity = self.entity_mut(id);
        entity.used_tp = 0;
        entity.used_mp = 0;
        entity.says = 0;
        entity.shows = 0;
        entity.item_uses.clear();
        self.propagate_effects(id);
        let entity = self.entity(id);
        let (tp, mp) = (entity.tp(), entity.mp());
        self.log(Action::EndTurn {
            entity: fid(id),
            tp,
            mp,
        });
    }

    /// Propagation at the end of a turn (effects spec §6.3).
    fn propagate_effects(&mut self, id: EntityId) {
        let carried: SmallVec<[EffectKey; 16]> = SmallVec::from_slice(&self.entity(id).effects);
        for key in carried {
            let Some(effect) = self.effects.get(key).cloned() else {
                continue;
            };
            if effect.propagate <= 0 {
                continue;
            }
            let jet = self.rng.next_f64();
            let catalog = self.catalog;
            let Some(attack) = effect.item.and_then(|i| catalog.item(i.id)) else {
                continue;
            };
            let (Some(prop), Some(orig)) = (attack.effects.first(), attack.effects.get(1)) else {
                continue;
            };
            let Some(center) = self.entity(id).cell else {
                continue;
            };
            let grid = self.map.grid();
            let near: Vec<EntityId> = (0..self.entities.len())
                .map(|i| EntityId(i as u16))
                .filter(|&e| e != id && self.entity(e).is_alive())
                .filter(|&e| {
                    self.entity(e)
                        .cell
                        .is_some_and(|c| grid.distance(c, center) <= effect.propagate as u32)
                })
                .collect();
            for target in near {
                if prop.modifiers.contains(EffectModifiers::NOT_REPLACEABLE)
                    && self.entity(target).effects.iter().any(|&k| {
                        self.effects
                            .get(k)
                            .is_some_and(|e| e.item.map(|i| i.id) == Some(attack.item))
                    })
                {
                    continue;
                }
                self.create_effect(NewEffect {
                    kind: effect.kind,
                    turns: orig.turns,
                    aoe: 1.0,
                    v1: orig.value1,
                    v2: orig.value2,
                    critical: effect.critical,
                    target,
                    caster: effect.caster,
                    item: effect.item,
                    jet,
                    stackable: prop.modifiers.contains(EffectModifiers::STACKABLE),
                    previous_total: 0,
                    target_count: 0,
                    propagate: effect.propagate,
                    modifiers: effect.modifiers,
                });
            }
        }
    }

    /// After an entity's turn: end check, next entity, new round (turns spec §4.2).
    pub(crate) fn end_entity_turn(&mut self) {
        if self.is_over() {
            self.finished = true;
            return;
        }
        if self.order.advance() {
            let turn = self.order.turn();
            if turn <= self.max_turns && turn != self.last_turn_logged {
                self.log(Action::NewTurn { turn });
                self.last_turn_logged = turn;
                if self.fight_type == FightType::BattleRoyale {
                    let alive = self.all_entities_by_team();
                    for e in alive {
                        if self.entity(e).is_alive() {
                            self.create_effect(NewEffect::engine(
                                EffectType::RawBuffPower,
                                e,
                                2.0,
                                true,
                            ));
                        }
                    }
                }
                if self.fight_type == FightType::Colossus && turn % 5 == 1 {
                    self.colossus += 1;
                    let team1: Vec<EntityId> = self
                        .teams
                        .get(1)
                        .map(|t| t.members.clone())
                        .unwrap_or_default();
                    for e in team1 {
                        if self.entity(e).is_alive() {
                            self.apply_colossus(e);
                        }
                    }
                }
            }
            for team in &mut self.teams {
                team.cooldowns.retain_mut(|(_, n)| {
                    if *n <= 1 {
                        false
                    } else {
                        *n -= 1;
                        true
                    }
                });
            }
        }
    }

    /// Entities team by team, each team in insertion order.
    pub fn all_entities_by_team(&self) -> Vec<EntityId> {
        self.teams
            .iter()
            .flat_map(|t| t.members.iter().copied())
            .collect()
    }

    fn team_alive(&self, team: usize) -> bool {
        let members = &self.teams[team].members;
        if members
            .iter()
            .any(|&m| self.entity(m).kind == EntityType::Turret && !self.entity(m).is_alive())
        {
            return false;
        }
        members
            .iter()
            .any(|&m| self.entity(m).kind != EntityType::Turret && self.entity(m).is_alive())
    }

    fn team_has_chest(&self, team: usize) -> bool {
        self.teams[team]
            .members
            .iter()
            .any(|&m| self.entity(m).kind == EntityType::Chest)
    }

    /// Whether the fight is over (turns spec §6.1).
    pub fn is_over(&self) -> bool {
        let teams = 0..self.teams.len();
        if self.fight_type == FightType::ChestHunt {
            let chests_alive = teams
                .clone()
                .any(|t| self.team_has_chest(t) && self.team_alive(t));
            let players_alive = teams
                .clone()
                .any(|t| !self.team_has_chest(t) && self.team_alive(t));
            return !chests_alive || !players_alive;
        }
        teams
            .filter(|&t| !self.team_has_chest(t) && self.team_alive(t))
            .count()
            < 2
    }

    /// The winner once the fight is over (turns spec §6.2): an engine team, −1 for a draw, −2
    /// for a chest hunt where every surviving player wins. Summons are left out, as the
    /// reference removes them before computing it.
    pub fn compute_winner(&self, draw_check_life: bool) -> i32 {
        let alive = |team: usize| {
            let members = || {
                self.teams[team]
                    .members
                    .iter()
                    .map(|&m| self.entity(m))
                    .filter(|e| !e.summon)
            };
            !members().any(|e| e.kind == EntityType::Turret && !e.is_alive())
                && members().any(|e| e.kind != EntityType::Turret && e.is_alive())
        };
        let chest = |team: usize| {
            self.teams[team]
                .members
                .iter()
                .any(|&m| self.entity(m).kind == EntityType::Chest)
        };
        let teams = 0..self.teams.len();
        if self.fight_type == FightType::ChestHunt {
            return if teams.clone().any(|t| chest(t) && alive(t)) {
                -1
            } else {
                -2
            };
        }
        let winners: Vec<usize> = teams.clone().filter(|&t| !chest(t) && alive(t)).collect();
        if winners.len() == 1 {
            return winners[0] as i32;
        }
        if !draw_check_life {
            return -1;
        }
        let life = |team: usize| -> i64 {
            self.teams[team]
                .members
                .iter()
                .map(|&m| self.entity(m))
                .filter(|e| !e.summon && e.kind != EntityType::Turret)
                .map(|e| i64::from(e.life.max(0)))
                .sum()
        };
        // A chest team never wins: left out of the tie-break as of the count (upstream 0fb4fd6).
        let lives: Vec<(usize, i64)> = teams.filter(|&t| !chest(t)).map(|t| (t, life(t))).collect();
        let Some(&best) = lives.iter().map(|(_, l)| l).max() else {
            return -1;
        };
        let mut best_teams = lives.iter().filter(|&&(_, l)| l == best);
        match (best_teams.next(), best_teams.next()) {
            (Some(&(t, _)), None) => t as i32,
            _ => -1,
        }
    }

    /// Current TP of an entity as logged by `END_TURN` (full, not remaining).
    pub fn full_tp(&self, id: EntityId) -> i32 {
        self.entity(id).stat(FightStat::Tp)
    }
}
