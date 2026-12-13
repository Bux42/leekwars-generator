//! Weapon and chip functions (fight functions §4, §5).

use leekwars_data::{EffectType, UseResult};
use leekwars_engine::catalog::Attack;
use leekwars_engine::geometry;
use leekwars_engine::grid::CellId;
use leekwars_engine::map::EntityId;

use super::{Api, Billing, Env, Interrupt, Level, Meter, Outcome, Warning, codes, fid};
use crate::search;

/// The chip that resurrects (default of `resurrect`).
pub const CHIP_RESURRECTION: i32 = 84;
/// The awakening chip.
pub const CHIP_AWAKENING: i32 = 415;

fn code(r: UseResult) -> i32 {
    i64::from(r) as i32
}

/// A target given by entity or by cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// An entity's cell.
    Entity(i32),
    /// A cell.
    Cell(i32),
}

impl<'c> Api<'_, 'c> {
    /// A weapon by item id; `None` or −1 = the held weapon.
    pub fn weapon_data(&self, w: Option<i32>) -> Option<&'c Attack> {
        let item = match w {
            None | Some(-1) => self.fight.entity(self.actor.me).weapon?,
            Some(w) => w,
        };
        self.fight.catalog.weapon(item)
    }

    /// A weapon by item id, `None` = the held weapon (no −1 shorthand).
    pub fn weapon_or_held(&self, w: Option<i32>) -> Option<&'c Attack> {
        let item = match w {
            None => self.fight.entity(self.actor.me).weapon?,
            Some(w) => w,
        };
        self.fight.catalog.weapon(item)
    }

    /// A chip of the game by id.
    pub fn chip_data(&self, chip: i32) -> Option<&'c Attack> {
        self.fight.catalog.chip(chip)
    }

    /// A target's cell: an existing entity with a cell, or a valid cell.
    pub fn target_cell(&self, t: Target) -> Option<CellId> {
        match t {
            Target::Entity(e) => self.fight.entity(self.entity_id(e)?).cell,
            Target::Cell(c) => self.cell(c),
        }
    }

    fn after_use(&self, result: i32) -> Outcome<i32> {
        if self.fight.entity(self.actor.me).is_alive() {
            Outcome::Done(result)
        } else {
            Outcome::SelfDied
        }
    }

    fn use_weapon_at(
        &mut self,
        cell: CellId,
        env: &mut dyn Env,
    ) -> Result<Outcome<i32>, Interrupt> {
        if self.fight.entity(self.actor.me).weapon.is_none() {
            env.warn(Warning {
                action: self.last_action(),
                level: Level::Warning,
                code: codes::NO_WEAPON_EQUIPPED,
                params: None,
                billing: Billing::Unchecked,
            })?;
        }
        let r = self.fight.use_weapon(self.actor.me, cell, env);
        Ok(self.after_use(r))
    }

    /// `useWeapon(entity)`.
    pub fn use_weapon(&mut self, e: i32, env: &mut dyn Env) -> Result<Outcome<i32>, Interrupt> {
        if self.deny_in_hook("useWeapon", env)? {
            return Ok(Outcome::Done(-1));
        }
        let Some(id) = self.entity_id(e) else {
            return Ok(Outcome::Done(-1));
        };
        let target = self.fight.entity(id);
        let (Some(cell), true, true) = (target.cell, target.is_alive(), id != self.actor.me) else {
            return Ok(Outcome::Done(-1));
        };
        self.use_weapon_at(cell, env)
    }

    /// `useWeaponOnCell(cell)`.
    pub fn use_weapon_on_cell(
        &mut self,
        c: i32,
        env: &mut dyn Env,
    ) -> Result<Outcome<i32>, Interrupt> {
        if self.deny_in_hook("useWeaponOnCell", env)? {
            return Ok(Outcome::Done(-1));
        }
        let Some(cell) = self.cell(c) else {
            return Ok(Outcome::Done(-1));
        };
        if self.fight.entity(self.actor.me).cell == Some(cell) {
            return Ok(Outcome::Done(-1));
        }
        self.use_weapon_at(cell, env)
    }

    /// Range + line of sight from self's cell (`canUseWeapon`, `canUseChip` after their own
    /// checks).
    pub fn can_attack(&self, attack: &Attack, target: CellId) -> bool {
        let Some(from) = self.fight.entity(self.actor.me).cell else {
            return false;
        };
        geometry::can_target(&self.fight.map, &search::geometry_of(attack), from, target)
    }

    /// `canUseWeapon[OnCell]([weapon,] target)`; `weapon = None`: the held one.
    pub fn can_use_weapon(&self, w: Option<i32>, t: Target) -> bool {
        let Some(attack) = self.weapon_or_held(w) else {
            return false;
        };
        let Some(cell) = self.target_cell(t) else {
            return false;
        };
        // `canUseWeaponOnCell`: never an obstacle, like a chip (upstream 0fb4fd6).
        if matches!(t, Target::Cell(_)) && !self.fight.map.is_walkable(cell) {
            return false;
        }
        self.can_attack(attack, cell)
    }

    /// The area of an item cast from `from` (default self's cell) on `cell`, with no caster
    /// (`get{Weapon,Chip}EffectiveArea`).
    pub fn effective_area(
        &self,
        attack: &Attack,
        cell: i32,
        from: Option<i32>,
    ) -> Option<Vec<i32>> {
        let target = self.cell(cell)?;
        let from = match from {
            Some(f) => self.cell(f)?,
            None => self.fight.entity(self.actor.me).cell?,
        };
        let roster = |e: EntityId| self.fight.entity(e).team;
        Some(
            geometry::area_cells(
                &self.fight.map,
                &search::geometry_of(attack),
                from,
                target,
                None,
                &roster,
            )
            .into_iter()
            .map(|c| i32::from(c.0))
            .collect(),
        )
    }

    fn owned_chip(
        &self,
        chip: i32,
        meter: &mut dyn Meter,
    ) -> Result<Option<&'c Attack>, Interrupt> {
        let attack = self.fight.catalog.chip(chip);
        if attack.is_some() && self.fight.entity(self.actor.me).chips.contains(&chip) {
            return Ok(attack);
        }
        meter.warn(Warning {
            action: self.last_action(),
            level: Level::Warning,
            code: if attack.is_none() {
                codes::CHIP_NOT_EXISTS
            } else {
                codes::CHIP_NOT_EQUIPPED
            },
            params: Some(match attack {
                None => vec![chip.to_string()],
                Some(a) => vec![chip.to_string(), a.name.clone()],
            }),
            billing: Billing::Unchecked,
        })?;
        Ok(None)
    }

    /// The fight's chip use: a summon chip summons without AI (with its warnings).
    fn chip_at(
        &mut self,
        attack: &Attack,
        cell: CellId,
        env: &mut dyn Env,
    ) -> Result<Outcome<i32>, Interrupt> {
        if let Some(s) = attack.effects.iter().find(|e| e.kind == EffectType::Summon) {
            let template = self.fight.catalog.summon(s.value1 as i32);
            let can_act = template.is_none_or(|t| {
                !t.chips.is_empty() || t.max[leekwars_engine::stat::FightStat::Tp] > 0
            });
            if can_act {
                env.warn(Warning {
                    action: self.last_action(),
                    level: Level::Warning,
                    code: codes::BULB_WITHOUT_AI,
                    params: None,
                    billing: Billing::Unchecked,
                })?;
                env.warn(Warning {
                    action: self.last_action(),
                    level: Level::Standard,
                    code: codes::HELP_PAGE_LINK,
                    params: Some(vec!["summons".to_owned()]),
                    billing: Billing::Unchecked,
                })?;
            }
        }
        let r = self.fight.use_chip(self.actor.me, attack.item, cell, env);
        Ok(self.after_use(r))
    }

    /// `useChip(chip[, entity])`, `entity = None`: self.
    pub fn use_chip(
        &mut self,
        chip: i32,
        e: Option<i32>,
        env: &mut dyn Env,
    ) -> Result<Outcome<i32>, Interrupt> {
        if self.deny_in_hook("useChip", env)? {
            return Ok(Outcome::Done(-1));
        }
        let Some(attack) = self.owned_chip(chip, env)? else {
            return Ok(Outcome::Done(-1));
        };
        let Some(id) = self.plain(e) else {
            return Ok(Outcome::Done(-1));
        };
        let target = self.fight.entity(id);
        let (Some(cell), true) = (target.cell, target.is_alive()) else {
            return Ok(Outcome::Done(-1));
        };
        self.chip_at(attack, cell, env)
    }

    /// `useChipOnCell(chip, cell)`.
    pub fn use_chip_on_cell(
        &mut self,
        chip: i32,
        c: i32,
        env: &mut dyn Env,
    ) -> Result<Outcome<i32>, Interrupt> {
        if self.deny_in_hook("useChipOnCell", env)? {
            return Ok(Outcome::Done(-1));
        }
        let Some(attack) = self.owned_chip(chip, env)? else {
            return Ok(Outcome::Done(-1));
        };
        let Some(cell) = self.cell(c) else {
            return Ok(Outcome::Done(-1));
        };
        self.chip_at(attack, cell, env)
    }

    /// The checks of `summon(chip, cell, f)` before the engine call: `Ok(Some(cell))` when the
    /// summon must be attempted with [`Api::summon`].
    pub fn summon_check(
        &self,
        chip: i32,
        c: i32,
        meter: &mut dyn Meter,
    ) -> Result<Option<CellId>, Interrupt> {
        if self.deny_in_hook("summon", meter)? {
            return Ok(None);
        }
        let Some(cell) = self.cell(c) else {
            return Ok(None);
        };
        if self.owned_chip(chip, meter)?.is_none() {
            return Ok(None);
        }
        Ok(Some(cell))
    }

    /// The engine summon (after [`Api::summon_check`]): the result code and the new summon.
    pub fn summon(
        &mut self,
        chip: i32,
        cell: CellId,
        name: Option<&str>,
        env: &mut dyn Env,
    ) -> (i32, Option<EntityId>) {
        let catalog = self.fight.catalog;
        let Some(attack) = catalog.chip(chip) else {
            return (-1, None);
        };
        if !attack.has_effect(EffectType::Summon) {
            return (code(UseResult::InvalidTarget), None);
        }
        let before = self.fight.entities.len();
        let r = self.fight.use_chip(self.actor.me, chip, cell, env);
        let summon = (self.fight.entities.len() > before).then_some(EntityId(before as u16));
        if let (Some(s), Some(name)) = (summon, name) {
            let units: Vec<u16> = name.encode_utf16().take(20).collect();
            self.fight.entity_mut(s).name = String::from_utf16_lossy(&units);
        }
        (r, summon)
    }

    /// `resurrect(entity, cell[, chip])`.
    pub fn resurrect(
        &mut self,
        e: i32,
        c: i32,
        chip: Option<i32>,
        env: &mut dyn Env,
    ) -> Result<i32, Interrupt> {
        let me = self.actor.me;
        let chip = chip.unwrap_or_else(|| {
            let chips = &self.fight.entity(me).chips;
            if chips.contains(&CHIP_AWAKENING) && !chips.contains(&CHIP_RESURRECTION) {
                CHIP_AWAKENING
            } else {
                CHIP_RESURRECTION
            }
        });
        if self.deny_in_hook("resurrect", env)? {
            return Ok(-1);
        }
        let Some(cell) = self.cell(c) else {
            return Ok(-1);
        };
        let Some(target) = self
            .entity_id(e)
            .filter(|&t| !self.fight.entity(t).is_alive())
        else {
            return Ok(code(UseResult::ResurrectInvalidEntity));
        };
        if self.owned_chip(chip, env)?.is_none() {
            return Ok(-1);
        }
        Ok(self.fight.resurrect(me, target, cell, chip, env))
    }

    /// `canUseChip`, `canUseChipOnCell`.
    pub fn can_use_chip(&self, chip: i32, t: Target) -> bool {
        if !self.fight.entity(self.actor.me).chips.contains(&chip) {
            return false;
        }
        let (Some(attack), Some(cell)) = (self.chip_data(chip), self.target_cell(t)) else {
            return false;
        };
        self.can_attack(attack, cell)
    }

    /// `getCooldown(chip[, entity])`: the raw entry, 0 if none; `None` for an unknown entity.
    pub fn get_cooldown(&self, chip: i32, e: Option<i32>) -> Option<i32> {
        let id = self.plain(e)?;
        let Some(attack) = self.chip_data(chip) else {
            return Some(0);
        };
        let entity = self.fight.entity(id);
        Some(if attack.team_cooldown {
            self.fight.teams[entity.team]
                .cooldowns
                .iter()
                .find(|&&(c, _)| c == chip)
                .map_or(0, |&(_, n)| n)
        } else {
            entity.cooldown(chip).unwrap_or(0)
        })
    }

    /// `getWeaponTargets` / `getChipTargets`: the preview from self's cell.
    pub fn targets(&self, attack: &Attack, cell: i32) -> Option<Vec<i32>> {
        let target = self.cell(cell)?;
        let from = self.fight.entity(self.actor.me).cell?;
        Some(
            search::target_preview(self.fight, attack, self.actor.me, from, target)
                .into_iter()
                .map(fid)
                .collect(),
        )
    }
}
