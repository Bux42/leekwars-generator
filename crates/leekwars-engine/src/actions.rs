//! What an AI can do during its turn: move, use weapons and chips, equip, summon, resurrect,
//! talk. Rules: `docs/rules/attacks.md` §6-11 and `docs/rules/turns.md` §5.4, §7.1, §8.3.

use leekwars_data::{
    EffectModifiers, EffectTargets, EffectType, EntityState, EntityType, UseResult,
};
use leekwars_fightlog::Action;

use crate::catalog::{Attack, AttackKind};
use crate::effect::ItemRef;
use crate::entity::{Entity, States};
use crate::fight::{Fight, NewEffect};
use crate::geometry::{self, AttackGeometry};
use crate::grid::CellId;
use crate::map::EntityId;
use crate::numeric::jround;
use crate::stat::{FightStat, StatVec};
use crate::turn::Controller;
use smallvec::SmallVec;

/// Maximum living summons per team.
pub const SUMMON_LIMIT: usize = 8;

fn fid(id: EntityId) -> i32 {
    i32::from(id.0)
}

pub(crate) fn geometry_of(attack: &Attack) -> AttackGeometry {
    AttackGeometry {
        launch: attack.launch,
        min_range: attack.min_range,
        max_range: attack.max_range,
        needs_los: attack.los,
        area: attack.area,
    }
}

fn code(result: UseResult) -> i32 {
    i64::from(result) as i32
}

/// Teams and names of the fight's entities, for entity-based areas.
pub(crate) struct FightRoster<'a>(pub(crate) &'a [Entity]);

impl geometry::Roster for FightRoster<'_> {
    fn team(&self, entity: EntityId) -> usize {
        self.0[usize::from(entity.0)].team
    }

    /// The graal mob's ally area skips the crystals (attacks spec §5.6).
    fn excluded_from_allies(&self, caster: EntityId, entity: EntityId) -> bool {
        self.0[usize::from(caster.0)].name == "graal"
            && self.0[usize::from(entity.0)].name.contains("crystal")
    }
}

impl Fight<'_> {
    /// Whether an entity may act now: it is the current entity, or the awakening plant.
    pub fn can_act(&self, id: EntityId) -> bool {
        self.order.current() == Some(id)
            || (self.awakening == Some(id) && self.entity(id).is_alive())
    }

    fn critical_roll(&mut self, id: EntityId) -> bool {
        let agility = f64::from(self.entity(id).stat(FightStat::Agility));
        self.rng.next_f64() < agility / 1000.0
    }

    fn can_use_attack(&self, attack: &Attack, from: CellId, to: CellId) -> bool {
        geometry::can_target(&self.map, &geometry_of(attack), from, to)
    }

    pub(crate) fn on_cooldown(&self, id: EntityId, attack: &Attack) -> bool {
        let entity = self.entity(id);
        if attack.team_cooldown {
            self.teams[entity.team]
                .cooldowns
                .iter()
                .any(|&(c, _)| c == attack.item)
        } else {
            entity.cooldown(attack.item).is_some()
        }
    }

    fn set_chip_cooldown(&mut self, id: EntityId, attack: &Attack) {
        if attack.cooldown == 0 {
            return;
        }
        let value = if attack.cooldown == -1 {
            66
        } else {
            attack.cooldown
        };
        if attack.team_cooldown {
            let team = self.entity(id).team;
            let cooldowns = &mut self.teams[team].cooldowns;
            match cooldowns.binary_search_by_key(&attack.item, |&(c, _)| c) {
                Ok(i) => cooldowns[i].1 = value,
                Err(i) => cooldowns.insert(i, (attack.item, value)),
            }
        } else {
            self.entity_mut(id)
                .set_cooldown(attack.item, attack.cooldown);
        }
    }

    /// Equips a weapon (item id) for 1 TP.
    pub fn set_weapon(&mut self, id: EntityId, weapon: i32) -> bool {
        if !self.can_act(id)
            || self.has_state(id, EntityState::Amputated)
            || self.entity(id).tp() <= 0
        {
            return false;
        }
        let Some(template) = self.catalog.weapon(weapon).map(|w| w.template) else {
            return false;
        };
        let entity = self.entity_mut(id);
        entity.weapon = Some(weapon);
        entity.used_tp += 1;
        self.log(Action::SetWeapon { weapon: template });
        true
    }

    /// Uses the equipped weapon on a cell.
    pub fn use_weapon(&mut self, id: EntityId, target: CellId, ctl: &mut dyn Controller) -> i32 {
        if !self.can_act(id) {
            return code(UseResult::InvalidTarget);
        }
        if self.has_state(id, EntityState::Amputated) {
            return code(UseResult::InvalidState);
        }
        let Some(weapon) = self.entity(id).weapon else {
            return code(UseResult::InvalidTarget);
        };
        let catalog = self.catalog;
        let Some(attack) = catalog.weapon(weapon) else {
            return code(UseResult::InvalidTarget);
        };
        let entity = self.entity(id);
        if attack.cost > entity.tp() {
            return code(UseResult::NotEnoughTp);
        }
        if attack.max_uses != -1 && entity.uses(attack.item) >= attack.max_uses {
            return code(UseResult::MaxUses);
        }
        let Some(from) = entity.cell else {
            return code(UseResult::InvalidPosition);
        };
        // Like a chip, a weapon does not target an obstacle (upstream 0fb4fd6).
        if !self.can_use_attack(attack, from, target) || !self.map.is_walkable(target) {
            return code(UseResult::InvalidPosition);
        }
        let critical = self.critical_roll(id);
        let result = if critical {
            UseResult::Critical
        } else {
            UseResult::Success
        };
        self.log(Action::UseWeapon {
            cell: i32::from(target.0),
            result,
        });
        if critical {
            self.critical_passives(id);
        }
        self.apply_attack(id, attack, target, critical, ctl);
        let entity = self.entity_mut(id);
        entity.used_tp += attack.cost;
        entity.add_use(attack.item);
        code(result)
    }

    /// Uses a chip on a cell (summon chips summon, see turns spec §7.1).
    pub fn use_chip(
        &mut self,
        id: EntityId,
        chip: i32,
        target: CellId,
        ctl: &mut dyn Controller,
    ) -> i32 {
        let catalog = self.catalog;
        let Some(attack) = catalog.chip(chip) else {
            return code(UseResult::InvalidTarget);
        };
        if attack.has_effect(EffectType::Summon) {
            return self.summon(id, attack, target, ctl);
        }
        if !self.can_act(id) {
            return code(UseResult::InvalidTarget);
        }
        let entity = self.entity(id);
        if attack.cost > 0 && attack.cost > entity.tp() {
            return code(UseResult::NotEnoughTp);
        }
        if self.on_cooldown(id, attack) {
            return code(UseResult::InvalidCooldown);
        }
        if attack.max_uses != -1 && entity.uses(attack.item) >= attack.max_uses {
            return code(UseResult::MaxUses);
        }
        let Some(from) = entity.cell else {
            return code(UseResult::InvalidPosition);
        };
        if !self.map.is_walkable(target) || !self.can_use_attack(attack, from, target) {
            return code(UseResult::InvalidPosition);
        }
        let teleport = attack.has_effect(EffectType::Teleport);
        if teleport && !self.map.is_available(target) {
            return code(UseResult::InvalidTarget);
        }
        if self.density_blocked(id, attack, target) {
            return code(UseResult::InvalidState);
        }
        let critical = self.critical_roll(id);
        let result = if critical {
            UseResult::Critical
        } else {
            UseResult::Success
        };
        self.log(Action::UseChip {
            chip: attack.template,
            cell: i32::from(target.0),
            result,
        });
        if critical {
            self.critical_passives(id);
        }
        self.apply_attack(id, attack, target, critical, ctl);
        self.set_chip_cooldown(id, attack);
        let entity = self.entity_mut(id);
        entity.used_tp += attack.cost;
        entity.add_use(attack.item);
        code(result)
    }

    pub(crate) fn density_blocked(&self, id: EntityId, attack: &Attack, target: CellId) -> bool {
        let permutation = attack.effects.iter().find(|e| e.kind == EffectType::Invert);
        if !attack.has_effect(EffectType::Teleport) && permutation.is_none() {
            return false;
        }
        if self.has_state(id, EntityState::Dense) {
            return true;
        }
        match (self.map.occupant(target), permutation) {
            (Some(other), Some(p)) => {
                self.has_state(other, EntityState::Dense) && self.accepts(p.targets, id, other)
            }
            _ => false,
        }
    }

    /// Target filter (spec §9.2).
    pub fn accepts(&self, mask: EffectTargets, caster: EntityId, target: EntityId) -> bool {
        let (c, t) = (self.entity(caster), self.entity(target));
        let ally = c.team == t.team;
        !((!mask.contains(EffectTargets::ENEMIES) && !ally)
            || (!mask.contains(EffectTargets::ALLIES) && ally)
            || (!mask.contains(EffectTargets::CASTER) && caster == target)
            || (!mask.contains(EffectTargets::NON_SUMMONS) && !t.summon)
            || (!mask.contains(EffectTargets::SUMMONS) && t.summon))
    }

    /// Applies a weapon or chip on a cell (spec §9).
    fn apply_attack(
        &mut self,
        caster: EntityId,
        attack: &Attack,
        target: CellId,
        critical: bool,
        ctl: &mut dyn Controller,
    ) {
        let Some(launch) = self.entity(caster).cell else {
            return;
        };
        let geometry = geometry_of(attack);
        let cells = geometry::area_cells(
            &self.map,
            &geometry,
            launch,
            target,
            Some(caster),
            &FightRoster(&self.entities),
        );
        let mut targets: SmallVec<[(EntityId, f64); 8]> = SmallVec::new();
        for cell in cells {
            if let Some(e) = self.map.occupant(cell)
                && self.entity(e).is_alive()
            {
                let aoe = geometry::area_factor(attack.area, target, cell, self.map.grid());
                targets.push((e, aoe));
            }
        }
        let jet = self.rng.next_f64();
        let item = Some(ItemRef {
            id: attack.item,
            weapon: attack.kind == AttackKind::Weapon,
        });
        let mut previous_total = 0;
        let mut propagate = 0;
        for params in &attack.effects {
            if !self.entity(caster).is_alive() {
                continue;
            }
            match params.kind {
                EffectType::Attract | EffectType::Push => {
                    for &(e, _) in &targets {
                        let Some(cell) = self.entity(e).cell.filter(|_| self.entity(e).is_alive())
                        else {
                            continue;
                        };
                        let Some(from) = self.entity(caster).cell else {
                            continue;
                        };
                        let destination = if params.kind == EffectType::Attract {
                            geometry::attract_destination(&self.map, cell, target, from)
                        } else {
                            geometry::push_destination(&self.map, cell, target, from)
                        };
                        self.slide(e, destination, caster, ctl);
                    }
                }
                EffectType::Repel => {
                    let distance = jround(params.value1 * if critical { 1.3 } else { 1.0 });
                    for &(e, _) in &targets {
                        if e == caster {
                            continue;
                        }
                        let Some(cell) = self.entity(e).cell.filter(|_| self.entity(e).is_alive())
                        else {
                            continue;
                        };
                        let Some(from) = self.entity(caster).cell else {
                            continue;
                        };
                        let destination =
                            geometry::repel_destination(&self.map, cell, from, distance);
                        self.slide(e, destination, caster, ctl);
                    }
                }
                _ => {}
            }
            match params.kind {
                EffectType::Teleport => {
                    self.teleport(caster, target, ctl);
                    continue;
                }
                EffectType::Propagation => {
                    propagate = params.value1 as i32;
                    continue;
                }
                _ => {}
            }
            let modifiers = params.modifiers;
            let on_caster = modifiers.contains(EffectModifiers::ON_CASTER);
            let not_replaceable = modifiers.contains(EffectModifiers::NOT_REPLACEABLE);
            let effect_targets: SmallVec<[(EntityId, f64); 8]> = targets
                .iter()
                .copied()
                .filter(|&(e, _)| {
                    self.entity(e).is_alive()
                        && self.accepts(params.targets, caster, e)
                        && !(on_caster && e == caster)
                        && !(not_replaceable && self.has_item_effect(e, attack.item))
                })
                .collect();
            let count = if modifiers.contains(EffectModifiers::MULTIPLIED_BY_TARGETS) {
                effect_targets.len() as i32
            } else {
                1
            };
            let base = NewEffect {
                kind: params.kind,
                turns: params.turns,
                aoe: 1.0,
                v1: params.value1,
                v2: params.value2,
                critical,
                target: caster,
                caster,
                item,
                jet,
                stackable: modifiers.contains(EffectModifiers::STACKABLE),
                previous_total,
                target_count: count,
                propagate,
                modifiers,
            };
            let mut total = 0i32;
            if on_caster {
                self.create_effect(base);
                self.flush_deferred_moves(ctl);
            } else {
                for (e, aoe) in effect_targets {
                    total = total.wrapping_add(self.create_effect(NewEffect {
                        target: e,
                        aoe,
                        ..base
                    }));
                    self.flush_deferred_moves(ctl);
                }
            }
            previous_total = total;
        }
    }

    fn has_item_effect(&self, id: EntityId, item: i32) -> bool {
        self.entity(id).effects.iter().any(|&k| {
            self.effects
                .get(k)
                .is_some_and(|e| e.item.map(|i| i.id) == Some(item))
        })
    }

    fn relocate(&mut self, id: EntityId, to: CellId) {
        if let Some(from) = self.entity(id).cell {
            self.map.vacate(from);
        }
        self.map.place(id, to);
        self.entity_mut(id).cell = Some(to);
    }

    /// Forced move (spec §10.4).
    fn slide(&mut self, id: EntityId, to: CellId, mover: EntityId, ctl: &mut dyn Controller) {
        if self.has_state(id, EntityState::Static) || self.has_state(id, EntityState::Rooted) {
            return;
        }
        let Some(from) = self.entity(id).cell else {
            return;
        };
        if from == to {
            return;
        }
        self.relocate(id, to);
        if mover != id {
            self.passive(id, EffectType::MovedToMp, 0);
        }
        self.slide_triggers(id, from, to, ctl);
    }

    /// Teleport (spec §10.5).
    fn teleport(&mut self, id: EntityId, to: CellId, ctl: &mut dyn Controller) {
        let from = self.entity(id).cell;
        if from == Some(to) {
            return;
        }
        self.relocate(id, to);
        self.plant_triggers(id, from, to, ctl);
    }

    /// Permutation (spec §10.6).
    pub(crate) fn permutation(&mut self, caster: EntityId, target: EntityId) {
        if self.has_state(target, EntityState::Static) {
            return;
        }
        let (Some(a), Some(b)) = (self.entity(caster).cell, self.entity(target).cell) else {
            return;
        };
        self.map.place(caster, b);
        self.map.place(target, a);
        self.entity_mut(caster).cell = Some(b);
        self.entity_mut(target).cell = Some(a);
        self.passive(target, EffectType::MovedToMp, 0);
        self.deferred_moves.push((caster, Some(a), b));
        self.deferred_moves.push((target, Some(b), a));
    }

    /// Walks a path (cells after the start). Returns MP used. The walk is logged in pieces,
    /// cut where it enters the zone of an awakening plant (attacks spec §11.1).
    pub fn move_entity(&mut self, id: EntityId, path: &[CellId], ctl: &mut dyn Controller) -> i32 {
        if !self.can_act(id) {
            return 0;
        }
        if self.has_state(id, EntityState::Static) || self.has_state(id, EntityState::Rooted) {
            return 0;
        }
        if path.is_empty() || path.len() as i32 > self.entity(id).mp() {
            return 0;
        }
        self.entity_mut(id).used_mp += path.len() as i32;
        let mut done = 0;
        for i in 0..path.len() {
            let from = if i == 0 {
                self.entity(id).cell
            } else {
                Some(path[i - 1])
            };
            let to = path[i];
            if i + 1 < path.len() && !self.step_wakes_a_plant(id, from, to) {
                continue;
            }
            if self.log_enabled {
                self.log(Action::Move {
                    entity: fid(id),
                    to: i32::from(to.0),
                    path: path[done..=i].iter().map(|c| i32::from(c.0)).collect(),
                });
            }
            self.relocate(id, to);
            done = i + 1;
            self.plant_triggers(id, from, to, ctl);
            if !self.entity(id).is_alive() {
                return done as i32;
            }
        }
        path.len() as i32
    }

    /// Summons with a chip (turns spec §7.1, attacks spec §7).
    fn summon(
        &mut self,
        id: EntityId,
        attack: &Attack,
        target: CellId,
        ctl: &mut dyn Controller,
    ) -> i32 {
        let Some(summon_params) = attack.effects.iter().find(|e| e.kind == EffectType::Summon)
        else {
            return code(UseResult::InvalidTarget);
        };
        if !self.can_act(id) {
            return code(UseResult::InvalidTarget);
        }
        let entity = self.entity(id);
        if attack.cost > entity.tp() {
            return code(UseResult::NotEnoughTp);
        }
        if self.on_cooldown(id, attack) {
            return code(UseResult::InvalidCooldown);
        }
        // Summons count their uses per turn like chips (upstream 0fb4fd6).
        if attack.max_uses != -1 && entity.uses(attack.item) >= attack.max_uses {
            return code(UseResult::MaxUses);
        }
        let Some(from) = entity.cell else {
            return code(UseResult::InvalidPosition);
        };
        if !self.can_use_attack(attack, from, target) || !self.map.is_available(target) {
            return code(UseResult::InvalidPosition);
        }
        let team = entity.team;
        let alive_summons = self.teams[team]
            .members
            .iter()
            .filter(|&&m| self.entity(m).summon && self.entity(m).is_alive())
            .count();
        if alive_summons >= SUMMON_LIMIT {
            return code(UseResult::TooManySummons);
        }
        if self.has_state(id, EntityState::Sterile) {
            return code(UseResult::InvalidState);
        }
        let critical = self.critical_roll(id);
        let result = if critical {
            UseResult::Critical
        } else {
            UseResult::Success
        };
        self.log(Action::UseChip {
            chip: attack.template,
            cell: i32::from(target.0),
            result,
        });
        if critical {
            self.critical_passives(id);
        }
        let template = summon_params.value1 as i32;
        let summon = self.create_summon(id, template, attack.level, target, critical);
        self.log(Action::Summon {
            caster: fid(id),
            summon: fid(summon),
            cell: i32::from(target.0),
            result,
        });
        self.apply_permanent_states(summon);
        if self.colossus > 0 && self.entity(summon).team == 1 {
            self.apply_colossus(summon);
        }
        self.set_chip_cooldown(id, attack);
        self.entity_mut(id).used_tp += attack.cost;
        self.entity_mut(id).add_use(attack.item);
        self.summon_triggers(summon, target, ctl);
        code(result)
    }

    fn create_summon(
        &mut self,
        owner: EntityId,
        template_id: i32,
        level: i32,
        cell: CellId,
        critical: bool,
    ) -> EntityId {
        let id = EntityId(self.entities.len() as u16);
        let template = self.catalog.summon(template_id);
        let owner_entity = self.entity(owner);
        let c = f64::from(owner_entity.level.min(300)) / 300.0;
        let m = if critical { 1.2 } else { 1.0 };
        let mut base = StatVec::ZERO;
        let (mut chips, mut states_zone, mut name, mut kind) =
            (Vec::new(), (Vec::new(), 0), String::new(), EntityType::Bulb);
        if let Some(t) = template {
            for stat in [
                FightStat::Life,
                FightStat::Strength,
                FightStat::Wisdom,
                FightStat::Agility,
                FightStat::Resistance,
                FightStat::Science,
                FightStat::Magic,
                FightStat::Tp,
                FightStat::Mp,
            ] {
                let (lo, hi) = (t.min[stat], t.max[stat]);
                base[stat] = ((f64::from(lo) + (f64::from(hi - lo) * c).floor()) * m) as i32;
            }
            chips = t.chips.iter().copied().take(6).collect();
            states_zone = (t.states.clone(), t.zone);
            name = t.name.clone();
            if t.states.contains(&EntityState::Rooted) {
                kind = EntityType::Plant;
            }
        }
        let _ = states_zone;
        base[FightStat::Frequency] = 0;
        base[FightStat::Cores] = 1;
        base[FightStat::Ram] = 6;
        let team = owner_entity.team;
        let farmer = owner_entity.farmer;
        let life = base[FightStat::Life];
        self.entities.push(Entity {
            id,
            real_id: -i64::from(id.0),
            kind,
            team,
            level,
            name,
            farmer,
            summon: true,
            owner: Some(owner),
            summon_template: Some(template_id),
            base,
            buff: StatVec::ZERO,
            life,
            max_life: life,
            used_tp: 0,
            used_mp: 0,
            cell: Some(cell),
            weapons: Vec::new(),
            weapon: None,
            chips,
            cooldowns: Vec::new(),
            effects: Vec::new(),
            launched: Vec::new(),
            states: States::default(),
            item_uses: Vec::new(),
            says: 0,
            shows: 0,
            resurrections: 0,
            critical_summon: critical,
            birth_turn: self.order.turn(),
        });
        self.teams[team].members.push(id);
        self.order.insert_after(owner, id);
        // Remaining initial cooldowns.
        let turn = self.order.turn();
        let chips: Vec<(i32, i32)> = self
            .catalog
            .initial_cooldown_chips()
            .filter(|c| !c.team_cooldown && c.initial_cooldown >= turn)
            .map(|c| (c.item, c.initial_cooldown + 2 - turn))
            .collect();
        for (chip, value) in chips {
            self.entity_mut(id).set_cooldown(chip, value);
        }
        self.map.place(id, cell);
        id
    }

    /// Permanent states of an entity: turret STATIC, summon template states.
    pub(crate) fn apply_permanent_states(&mut self, id: EntityId) {
        let entity = self.entity(id);
        let states: Vec<EntityState> = if entity.kind == EntityType::Turret {
            vec![EntityState::Static]
        } else if let Some(t) = entity.summon_template.and_then(|t| self.catalog.summon(t)) {
            t.states.clone()
        } else {
            Vec::new()
        };
        for state in states {
            self.create_effect(NewEffect::engine(
                EffectType::AddState,
                id,
                i64::from(state) as f64,
                false,
            ));
        }
    }

    /// Applies the current colossus multiplier to an entity (turns spec §7.6).
    pub(crate) fn apply_colossus(&mut self, id: EntityId) {
        let k = self.colossus;
        self.create_effect(NewEffect::engine(
            EffectType::MultiplyStats,
            id,
            f64::from(k),
            false,
        ));
    }

    /// `say`: costs 1 TP, at most two per turn.
    pub fn say(&mut self, id: EntityId, message: &str) -> bool {
        if !self.can_act(id) || self.entity(id).tp() < 1 {
            return false;
        }
        let entity = self.entity_mut(id);
        entity.used_tp += 1;
        if entity.says >= 2 {
            return false;
        }
        entity.says += 1;
        let units: Vec<u16> = message.encode_utf16().take(100).collect();
        let text = String::from_utf16_lossy(&units);
        self.log(Action::Say { message: text });
        true
    }

    /// `show`: costs 1 TP, at most five per turn.
    pub fn show(&mut self, id: EntityId, cell: CellId, color: &str) -> bool {
        if !self.can_act(id) || self.entity(id).tp() < 1 || self.entity(id).shows >= 5 {
            return false;
        }
        let entity = self.entity_mut(id);
        entity.used_tp += 1;
        entity.shows += 1;
        self.log(Action::ShowCell {
            cell: i32::from(cell.0),
            color: color.to_owned(),
        });
        true
    }

    /// `lama`: costs 1 TP.
    pub fn lama(&mut self, id: EntityId) -> bool {
        if !self.can_act(id) || self.entity(id).tp() < 1 {
            return false;
        }
        self.entity_mut(id).used_tp += 1;
        self.log(Action::Lama);
        true
    }

    /// Logs an AI error of an entity.
    pub fn ai_error(&mut self, id: EntityId) {
        self.log(Action::Bug { entity: fid(id) });
    }
}
