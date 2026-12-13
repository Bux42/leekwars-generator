//! Awakening plants (turns spec §7.3, attacks spec §12.7) and resurrection (turns spec §5.4).

use leekwars_data::{EffectModifiers, EffectType, EntityState, UseResult};
use leekwars_fightlog::Action;

use crate::effect::ItemRef;
use crate::fight::{Fight, NewEffect};
use crate::grid::CellId;
use crate::map::EntityId;
use crate::numeric::jround;
use crate::turn::Controller;

/// The chip that resurrects at full life (and grants invincibility).
pub const AWAKENING_CHIP: i32 = 415;

fn fid(id: EntityId) -> i32 {
    i32::from(id.0)
}

impl Fight<'_> {
    /// Zone radius of an awakening plant.
    fn plant_zone(&self, plant: EntityId) -> i32 {
        self.entity(plant)
            .summon_template
            .and_then(|t| self.catalog.summon(t))
            .map_or(0, |t| t.zone)
    }

    /// Whether any plant exists (awakening checks are skipped otherwise: most fights have none).
    fn has_plants(&self) -> bool {
        self.entities
            .iter()
            .any(|e| e.kind == leekwars_data::EntityType::Plant)
    }

    /// Living awakening plants with a cell, other than `mover`, in all-entities order.
    fn awake_candidates(&self, mover: EntityId) -> Vec<EntityId> {
        if !self.has_plants() {
            return Vec::new();
        }
        self.all_entities_by_team()
            .into_iter()
            .filter(|&p| {
                p != mover
                    && self.entity(p).is_alive()
                    && self.entity(p).cell.is_some()
                    && self.is_awakening_plant(p)
            })
            .collect()
    }

    /// Whether the step `from → to` enters the zone of `plant`.
    fn enters(&self, plant: EntityId, from: Option<CellId>, to: CellId) -> bool {
        let Some(at) = self.entity(plant).cell else {
            return false;
        };
        let zone = self.plant_zone(plant) as u32;
        let grid = self.map.grid();
        grid.distance(to, at) <= zone && from.is_none_or(|f| grid.distance(f, at) > zone)
    }

    /// Whether the step enters the zone of a plant this mover has not woken yet.
    pub(crate) fn step_wakes_a_plant(
        &self,
        mover: EntityId,
        from: Option<CellId>,
        to: CellId,
    ) -> bool {
        self.awakening.is_none()
            && self
                .awake_candidates(mover)
                .into_iter()
                .any(|p| !self.woken.contains(&(mover, p)) && self.enters(p, from, to))
    }

    /// Plant triggers for a step (attacks spec §12.7).
    pub(crate) fn plant_triggers(
        &mut self,
        mover: EntityId,
        from: Option<CellId>,
        to: CellId,
        ctl: &mut dyn Controller,
    ) {
        if self.awakening.is_some() {
            return;
        }
        for plant in self.awake_candidates(mover) {
            if !self.woken.contains(&(mover, plant)) && self.enters(plant, from, to) {
                self.awaken(plant, mover, ctl);
            }
        }
    }

    /// Plant triggers along a slide: every step of the straight line, or only the final step
    /// when the line does not land on the destination.
    pub(crate) fn slide_triggers(
        &mut self,
        mover: EntityId,
        from: CellId,
        to: CellId,
        ctl: &mut dyn Controller,
    ) {
        let grid = self.map.grid();
        let (a, b) = (grid.geometry(from), grid.geometry(to));
        let (dx, dy) = ((b.x - a.x).signum(), (b.y - a.y).signum());
        let mut steps = Vec::new();
        let mut current = from;
        while current != to {
            match grid.offset(current, i32::from(dx), i32::from(dy)) {
                Some(next) if steps.len() < 64 => {
                    steps.push((current, next));
                    current = next;
                }
                _ => break,
            }
        }
        if current != to {
            steps = vec![(from, to)];
        }
        for (f, t) in steps {
            self.plant_triggers(mover, Some(f), t, ctl);
        }
    }

    /// Runs the plant triggers of moves made inside effects (permutation).
    pub(crate) fn flush_deferred_moves(&mut self, ctl: &mut dyn Controller) {
        for (mover, from, to) in std::mem::take(&mut self.deferred_moves) {
            self.plant_triggers(mover, from, to, ctl);
        }
    }

    /// A new summon appeared on `cell`: it wakes plants it enters; a new awakening plant is
    /// woken by every entity already in its zone.
    pub(crate) fn summon_triggers(
        &mut self,
        summon: EntityId,
        cell: CellId,
        ctl: &mut dyn Controller,
    ) {
        self.plant_triggers(summon, None, cell, ctl);
        if self.is_awakening_plant(summon) && self.awakening.is_none() {
            let zone = self.plant_zone(summon) as u32;
            let grid = self.map.grid();
            for e in self.all_entities_by_team() {
                if e == summon || !self.entity(e).is_alive() || self.woken.contains(&(e, summon)) {
                    continue;
                }
                if self
                    .entity(e)
                    .cell
                    .is_some_and(|c| grid.distance(c, cell) <= zone)
                {
                    self.awaken(summon, e, ctl);
                }
            }
        }
    }

    /// Wakes a plant: cooldown tick, TP refill, `PLANT_AWAKE`, its AI, `PLANT_ASLEEP`.
    fn awaken(&mut self, plant: EntityId, trigger: EntityId, ctl: &mut dyn Controller) {
        self.woken.push((trigger, plant));
        let entity = self.entity_mut(plant);
        entity.tick_cooldowns();
        entity.used_tp = 0;
        let tp = entity.tp();
        self.log(Action::PlantAwake {
            plant: fid(plant),
            arg: fid(trigger),
            tp,
        });
        self.awakening = Some(plant);
        ctl.awaken(self, plant, trigger);
        self.awakening = None;
        self.log(Action::PlantAsleep { plant: fid(plant) });
    }

    /// Resurrects a dead entity with a chip (turns spec §5.4, attacks spec §7.4).
    pub fn resurrect(
        &mut self,
        caster: EntityId,
        target: EntityId,
        cell: CellId,
        chip: i32,
        ctl: &mut dyn Controller,
    ) -> i32 {
        let code = |r: UseResult| i64::from(r) as i32;
        let catalog = self.catalog;
        let Some(attack) = catalog.chip(chip) else {
            return code(UseResult::InvalidTarget);
        };
        if !self.can_act(caster) {
            return code(UseResult::InvalidTarget);
        }
        if attack.cost > self.entity(caster).tp() {
            return code(UseResult::NotEnoughTp);
        }
        let Some(from) = self.entity(caster).cell else {
            return code(UseResult::InvalidPosition);
        };
        if !crate::geometry::can_target(
            &self.map,
            &crate::geometry::AttackGeometry {
                launch: attack.launch,
                min_range: attack.min_range,
                max_range: attack.max_range,
                needs_los: attack.los,
                area: attack.area,
            },
            from,
            cell,
        ) {
            return code(UseResult::InvalidPosition);
        }
        if self.entity(caster).cooldown(attack.item).is_some() {
            return code(UseResult::InvalidCooldown);
        }
        // Resurrections count their uses per turn like chips (upstream 0fb4fd6).
        if attack.max_uses != -1 && self.entity(caster).uses(attack.item) >= attack.max_uses {
            return code(UseResult::MaxUses);
        }
        if !attack.has_effect(EffectType::Resurrect)
            || !self.map.is_available(cell)
            || self.entity(target).is_alive()
        {
            return code(UseResult::InvalidTarget);
        }
        let team = self.entity(target).team;
        if self.entity(target).summon
            && self.teams[team]
                .members
                .iter()
                .filter(|&&m| self.entity(m).summon && self.entity(m).is_alive())
                .count()
                >= crate::actions::SUMMON_LIMIT
        {
            return code(UseResult::TooManySummons);
        }
        let agility = f64::from(self.entity(caster).stat(crate::stat::FightStat::Agility));
        let critical = self.rng.next_f64() < agility / 1000.0;
        let result = if critical {
            UseResult::Critical
        } else {
            UseResult::Success
        };
        self.log(Action::UseChip {
            chip: attack.template,
            cell: i32::from(cell.0),
            result,
        });
        if critical {
            self.critical_passives(caster);
        }
        // Play order slot.
        let owner = self
            .entity(target)
            .owner
            .filter(|&o| self.order.contains(o));
        if let (true, Some(owner)) = (self.entity(target).summon, owner) {
            self.order.insert_after(owner, target);
        } else {
            let after = self
                .initial_order
                .iter()
                .skip_while(|&&e| e != target)
                .skip(1)
                .find(|&&e| self.entity(e).is_alive())
                .and_then(|&e| self.order.index_of(e));
            let index = after.unwrap_or(self.order.entities().len());
            self.order.insert_at(index, target);
        }
        // Life.
        let entity = self.entity_mut(target);
        if chip == AWAKENING_CHIP {
            entity.life = entity.max_life;
        } else {
            let factor = if critical { 1.3 } else { 1.0 };
            entity.max_life = 10.max(jround(f64::from(entity.max_life) * 0.5 * factor));
            entity.life = entity.max_life / 2;
        }
        entity.resurrections += 1;
        entity.used_tp = 0;
        entity.used_mp = 0;
        entity.says = 0;
        entity.shows = 0;
        entity.item_uses.clear();
        entity.cell = Some(cell);
        let (life, max_life) = (entity.life, entity.max_life);
        self.map.place(target, cell);
        self.log(Action::Resurrection {
            caster: fid(caster),
            target: fid(target),
            cell: i32::from(cell.0),
            life: i64::from(life),
            max_life: i64::from(max_life),
        });
        self.apply_permanent_states(target);
        if attack.cooldown != 0 {
            self.entity_mut(caster)
                .set_cooldown(attack.item, attack.cooldown);
        }
        if chip == AWAKENING_CHIP {
            self.create_effect(NewEffect {
                kind: EffectType::AddState,
                turns: -1,
                aoe: 1.0,
                v1: i64::from(EntityState::Invincible) as f64,
                v2: 0.0,
                critical: false,
                target,
                caster,
                item: Some(ItemRef {
                    id: attack.item,
                    weapon: false,
                }),
                jet: 0.0,
                stackable: true,
                previous_total: 0,
                target_count: 1,
                propagate: 0,
                modifiers: EffectModifiers::IRREDUCTIBLE,
            });
        }
        self.entity_mut(caster).used_tp += attack.cost;
        self.entity_mut(caster).add_use(attack.item);
        let _ = ctl;
        i64::from(result) as i32
    }
}
