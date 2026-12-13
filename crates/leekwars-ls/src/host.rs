//! The `HostFunctions` adapter: LeekScript calls → the catalogue (fight functions §2–§10).

use std::borrow::Cow;

use leekscript_host::FnId;
use leekscript_runtime::{ErrorCode, LStr, RuntimeError, Value, operators, render};
use leekscript_vm::{HostFunctions, HostVm, NoHost};
use leekwars_controller::FightFunction as F;
use leekwars_controller::api::{
    Actor, Api, Billing, Characteristic, Interrupt, Level, Life, LosIgnore, Message, Meter,
    MoveGoal, Outcome, Phase, Side, Target, Warning, codes,
};
use leekwars_data::{EntityType, LaunchType};
use leekwars_engine::catalog::Attack;
use leekwars_engine::fight::Fight;
use leekwars_engine::map::EntityId;
use leekwars_engine::stat::FightStat;
use leekwars_engine::turn::Controller;
use serde_json::{Value as Json, json};

use crate::compile::{DEBUG, DEBUG_C, DEBUG_E, DEBUG_W};

/// The characteristics of a loadout (`getCurrentLoadout`), by name.
const LOADOUT_STATS: [(&str, FightStat); 12] = [
    ("life", FightStat::Life),
    ("strength", FightStat::Strength),
    ("wisdom", FightStat::Wisdom),
    ("agility", FightStat::Agility),
    ("resistance", FightStat::Resistance),
    ("science", FightStat::Science),
    ("magic", FightStat::Magic),
    ("frequency", FightStat::Frequency),
    ("tp", FightStat::Tp),
    ("mp", FightStat::Mp),
    ("cores", FightStat::Cores),
    ("ram", FightStat::Ram),
];
use crate::convert::{self, Args, Opt, int_or_null};
use crate::logs::kinds;
use crate::runner::{State, awaken, last_action};

/// Parameter of the internal error that stops an AI whose entity died during its own action.
pub(crate) const ENTITY_DIED: &str = "ENTITY_DIED";

type R = Result<Value, RuntimeError>;

fn too_much(_: Interrupt) -> RuntimeError {
    RuntimeError::too_much_operations()
}

fn died() -> RuntimeError {
    RuntimeError::with_params(ErrorCode::UnknownError, vec![ENTITY_DIED.to_owned()])
}

fn outcome(o: Outcome<i32>) -> R {
    match o {
        Outcome::Done(v) => Ok(Value::Int(i64::from(v))),
        Outcome::SelfDied => Err(died()),
    }
}

fn hex(color: i64) -> String {
    format!("{:06x}", color & 0xFF_FFFF)
}

/// Renders a value with the string conversion.
fn render(vm: &mut dyn HostVm, v: &Value) -> Result<LStr, RuntimeError> {
    let mut out = LStr::empty();
    vm.with_runtime(&mut NoHost, &mut |h| {
        out = render::to_lstr(h, v)?;
        Ok(Value::Null)
    })?;
    Ok(out)
}

/// The current LeekScript trace.
fn trace(vm: &mut dyn HostVm) -> String {
    let mut out = String::new();
    let _ = vm.with_runtime(&mut NoHost, &mut |h| {
        out = h.trace();
        Ok(Value::Null)
    });
    out
}

/// The current source position `(line, file)`.
fn position(vm: &mut dyn HostVm) -> (i64, String) {
    let mut out = (0, String::new());
    let _ = vm.with_runtime(&mut NoHost, &mut |h| {
        if let Some(p) = h.source_position() {
            out = p;
        }
        Ok(Value::Null)
    });
    out
}

/// The host handed to a running AI.
pub(crate) struct LsHost<'a, 'c> {
    /// The fight.
    pub fight: &'a mut Fight<'c>,
    /// The controller's state.
    pub st: &'a mut State,
}

/// What actions need: the meter (the running AI's counter and log) and the controller that
/// wakes plants.
struct Bridge<'x> {
    st: &'x mut State,
    vm: &'x mut dyn HostVm,
    owner: usize,
}

impl Meter for Bridge<'_> {
    fn charge(&mut self, n: i64) -> Result<(), Interrupt> {
        self.vm.ctx().charge(n).map_err(|_| Interrupt)
    }

    fn charge_unchecked(&mut self, n: i64) {
        self.vm.ctx().charge_unchecked(n);
    }

    fn warn(&mut self, w: Warning) -> Result<(), Interrupt> {
        match w.billing {
            Billing::Unchecked => self.vm.ctx().charge_unchecked(10_000),
            Billing::Checked => self.charge(10_000)?,
            Billing::Free => {}
        }
        let kind = match w.level {
            Level::Standard => kinds::SSTANDARD,
            Level::Warning => kinds::SWARNING,
            Level::Error => kinds::SERROR,
        };
        let trace = trace(self.vm);
        self.st.logs.system(
            self.owner as i32,
            w.action,
            kind,
            &trace,
            i64::from(w.code),
            // Oracle: entries without parameters still carry an empty list.
            Some(
                w.params
                    .unwrap_or_default()
                    .into_iter()
                    .map(Json::String)
                    .collect(),
            ),
        );
        Ok(())
    }
}

impl Controller for Bridge<'_> {
    fn play_turn(&mut self, _: &mut Fight<'_>, _: EntityId) {}

    fn awaken(&mut self, fight: &mut Fight<'_>, plant: EntityId, trigger: EntityId) {
        awaken(
            fight,
            self.st,
            plant,
            trigger,
            Some((&mut *self.vm, self.owner)),
        );
    }
}

impl HostFunctions for LsHost<'_, '_> {
    fn call(&mut self, id: FnId, args: &[Value], vm: &mut dyn HostVm) -> R {
        let owner = self.owner();
        let at = last_action(self.fight);
        for e in std::mem::take(&mut vm.ctx().log.entries) {
            self.st.logs.language(owner as i32, at, e);
        }
        let a = Args(args);
        match id.0 {
            DEBUG | DEBUG_W | DEBUG_E | DEBUG_C => self.debug(id.0, &a, vm),
            _ => match F::from_id(id.0) {
                Some(f) => match normalize(f, args, vm)? {
                    Ok(args) => self.dispatch(f, &Args(&args[..]), vm),
                    Err(default) => Ok(default),
                },
                None => Ok(Value::Null),
            },
        }
    }
}

impl<'c> LsHost<'_, 'c> {
    fn owner(&self) -> usize {
        self.st.running.last().copied().unwrap_or(0)
    }

    fn actor(&self) -> Actor {
        match self.st.slots.get(self.owner()) {
            Some(Some(s)) => Actor {
                me: s.me,
                phase: s.phase,
                plant_trigger: s.trigger,
            },
            _ => Actor::new(EntityId(self.owner() as u16)),
        }
    }

    fn debug(&mut self, id: u32, a: &Args, vm: &mut dyn HostVm) -> R {
        let color = if id == DEBUG_C {
            Some(a.int(vm.ctx(), 1)?)
        } else {
            None
        };
        let text = render(vm, &a.get(0))?;
        vm.ctx().charge(text.len() as i64)?;
        let (line, file) = position(vm);
        let kind = match id {
            DEBUG_W => kinds::WARNING,
            DEBUG_E => kinds::ERROR,
            _ => kinds::STANDARD,
        };
        let at = last_action(self.fight);
        self.st.logs.console(
            self.owner() as i32,
            at,
            kind,
            text.to_string_lossy(),
            color.map_or(-1, i64::from),
            &file,
            line,
        );
        Ok(Value::Null)
    }

    #[allow(clippy::too_many_lines)]
    fn dispatch(&mut self, f: F, a: &Args, vm: &mut dyn HostVm) -> R {
        let actor = self.actor();
        let owner = self.owner();
        let info = self.st.info.clone();
        let me = actor.me;
        let v4 = vm.ctx().v(4);
        let LsHost { fight, st } = self;
        let mut api = Api::new(fight, &info, actor);
        let mut bridge = Bridge {
            st,
            vm: &mut *vm,
            owner,
        };
        let int = Value::Int;
        let null = Value::Null;

        // Entity reads taking an optional entity.
        let characteristic = |f: F| -> Option<Characteristic> {
            use Characteristic as C;
            use FightStat as S;
            Some(match f {
                F::GetLife => C::Life,
                F::GetTotalLife => C::TotalLife,
                F::GetForce | F::GetStrength => C::Stat(S::Strength),
                F::GetAgility => C::Stat(S::Agility),
                F::GetWisdom => C::Stat(S::Wisdom),
                F::GetResistance => C::Stat(S::Resistance),
                F::GetScience => C::Stat(S::Science),
                F::GetMagic => C::Stat(S::Magic),
                F::GetAbsoluteShield => C::Stat(S::AbsoluteShield),
                F::GetRelativeShield => C::Stat(S::RelativeShield),
                F::GetDamageReturn => C::Stat(S::DamageReturn),
                F::GetPower => C::Stat(S::Power),
                F::GetFrequency => C::Stat(S::Frequency),
                F::GetCores => C::Stat(S::Cores),
                F::GetRAM => C::Stat(S::Ram),
                F::GetTP => C::Tp,
                F::GetMP => C::Mp,
                F::GetTotalTP => C::Stat(S::Tp),
                F::GetTotalMP => C::Stat(S::Mp),
                _ => return None,
            })
        };
        if let Some(c) = characteristic(f) {
            return Ok(match a.opt(0).or_self() {
                None => null,
                Some(e) => int_or_null(api.characteristic(e, c).map(i64::from)),
            });
        }
        let ent = a.opt(0).or_self();
        let str_or_null = |s: Option<String>| s.map_or(Value::Null, |s| Value::from(s.as_str()));

        match f {
            // ---------------------------------------------------------------- Entity
            F::GetStat => {
                let (e, stat) = if a.len() >= 2 {
                    (a.opt(0).or_self(), a.int(bridge.vm.ctx(), 1)?)
                } else {
                    (Some(None), a.int(bridge.vm.ctx(), 0)?)
                };
                let Some(e) = e else { return Ok(null) };
                Ok(int_or_null(api.get_stat(e, stat).map(i64::from)))
            }
            F::GetStats => {
                let Some(Some(stats)) = ent.map(|e| api.get_stats(e)) else {
                    return Ok(null);
                };
                let entries = stats
                    .into_iter()
                    .map(|(k, v)| (int(i64::from(k)), int(i64::from(v))))
                    .collect();
                convert::map_v4(bridge.vm.ctx(), entries)
            }
            F::GetCell => Ok(int_or_null(
                ent.and_then(|e| api.get_cell(e)).map(i64::from),
            )),
            F::GetWeapon => Ok(int_or_null(
                ent.and_then(|e| api.get_weapon(e)).flatten().map(i64::from),
            )),
            F::GetWeapons | F::GetChips | F::GetComponents => {
                let list = ent.and_then(|e| match f {
                    F::GetWeapons => api.get_weapons(e),
                    F::GetChips => api.get_chips(e),
                    _ => api.get_components(e),
                });
                match list {
                    Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::GetEffects | F::GetLaunchedEffects => {
                let list = ent.and_then(|e| {
                    if f == F::GetEffects {
                        api.get_effects(e)
                    } else {
                        api.get_launched_effects(e)
                    }
                });
                match list {
                    Some(l) => convert::effects(bridge.vm.ctx(), &l),
                    None => Ok(null),
                }
            }
            F::GetPassiveEffects => match ent.and_then(|e| api.get_passive_effects(e)) {
                Some(l) => convert::templates(bridge.vm.ctx(), &l),
                None => Ok(null),
            },
            F::GetStates => match ent.and_then(|e| api.get_states(e)) {
                Some(l) => convert::int_set(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                None => Ok(null),
            },
            F::GetName => Ok(str_or_null(ent.and_then(|e| api.get_name(e)))),
            F::GetAIName => Ok(str_or_null(ent.and_then(|e| api.get_ai_name(e)))),
            F::GetAIPath => Ok(str_or_null(ent.and_then(|e| api.get_ai_path(e)))),
            F::GetFarmerName => Ok(str_or_null(ent.and_then(|e| api.get_farmer_name(e)))),
            F::GetFarmerCountry => Ok(str_or_null(ent.and_then(|e| api.get_farmer_country(e)))),
            F::GetTeamName | F::GetCompositionName => {
                Ok(str_or_null(ent.and_then(|e| {
                    api.get_team_name(e, f == F::GetCompositionName)
                })))
            }
            F::GetAIID => Ok(int_or_null(ent.and_then(|e| api.get_ai_id(e)))),
            F::GetFarmerID => Ok(int_or_null(ent.and_then(|e| api.get_farmer_id(e)))),
            F::GetTeamID => Ok(int_or_null(ent.and_then(|e| api.get_team_id(e)))),
            F::GetSide => Ok(int_or_null(
                ent.and_then(|e| api.get_side(e)).map(i64::from),
            )),
            F::GetLeekID => Ok(int_or_null(ent.and_then(|e| api.get_leek_id(e)))),
            F::GetLevel => Ok(int_or_null(
                ent.and_then(|e| api.get_level(e)).map(i64::from),
            )),
            F::GetType => Ok(int_or_null(ent.and_then(|e| api.get_type(e)))),
            F::GetBulbType | F::GetPlantType | F::GetMobType | F::GetChestType => {
                let kind = match f {
                    F::GetBulbType => EntityType::Bulb,
                    F::GetPlantType => EntityType::Plant,
                    F::GetMobType => EntityType::Mob,
                    _ => EntityType::Chest,
                };
                Ok(int_or_null(ent.and_then(|e| api.get_kind_skin(e, kind))))
            }
            F::IsSummon => Ok(ent.and_then(|e| api.is_summon(e)).map_or(null, Value::Bool)),
            F::GetSummoner => Ok(int_or_null(
                ent.and_then(|e| api.get_summoner(e)).map(i64::from),
            )),
            F::GetSummons => match ent.and_then(|e| api.get_summons(e)) {
                Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                None => Ok(null),
            },
            F::IsStatic => Ok(Value::Bool(ent.is_some_and(|e| api.is_static(e)))),
            F::GetBirthTurn => Ok(int_or_null(
                ent.and_then(|e| api.get_birth_turn(e)).map(i64::from),
            )),
            F::GetEntityTurnOrder => Ok(int_or_null(
                ent.and_then(|e| api.get_entity_turn_order(e))
                    .map(i64::from),
            )),
            F::GetAwakeningZone => Ok(int_or_null(
                ent.and_then(|e| api.get_awakening_zone(e)).map(i64::from),
            )),
            F::GetPlantTrigger => Ok(int(i64::from(api.get_plant_trigger()))),
            F::GetPlantTriggers => match ent.and_then(|e| api.get_plant_triggers(e)) {
                Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                None => Ok(null),
            },
            F::GetEntity | F::GetLeek => Ok(int(i64::from(me.0))),
            F::IsAlive | F::IsDead | F::IsAlly | F::IsEnemy => {
                let e = a.int(bridge.vm.ctx(), 0)?;
                Ok(Value::Bool(match f {
                    F::IsAlive => api.is_alive(e),
                    F::IsDead => api.is_dead(e),
                    F::IsAlly => api.is_ally(e),
                    _ => api.is_enemy(e),
                }))
            }
            F::GetItemUses => {
                let item = a.int(bridge.vm.ctx(), 0)?;
                Ok(int(i64::from(api.get_item_uses(item))))
            }
            F::SetWeapon => {
                let w = a.int(bridge.vm.ctx(), 0)?;
                Ok(Value::Bool(
                    api.set_weapon(w, &mut bridge).map_err(too_much)?,
                ))
            }
            F::Say => {
                if api.deny_in_hook("say", &mut bridge).map_err(too_much)? {
                    return Ok(Value::Bool(false));
                }
                if !api.say_pay() {
                    return Ok(Value::Bool(false));
                }
                let text = render(bridge.vm, &a.get(0))?.to_string_lossy();
                let logged = api.say_log(&text);
                let receivers: Vec<usize> = (0..api.fight.entities.len())
                    .filter(|&i| i != usize::from(me.0) && api.fight.entities[i].is_alive())
                    .collect();
                bridge.st.says.deliver(i32::from(me.0), &logged, receivers);
                Ok(Value::Bool(true))
            }
            F::Lama => {
                api.lama(&mut bridge).map_err(too_much)?;
                Ok(null)
            }
            F::Listen => {
                let heard: Vec<(i32, String)> = bridge.st.says.heard(usize::from(me.0)).to_vec();
                let ctx = bridge.vm.ctx();
                let mut out = Vec::with_capacity(heard.len());
                for (author, text) in heard {
                    out.push(convert::array(
                        ctx,
                        vec![int(i64::from(author)), Value::from(text.as_str())],
                    )?);
                }
                convert::array(ctx, out)
            }

            // ---------------------------------------------------------------- Weapon
            F::UseWeapon => {
                let e = a.int(bridge.vm.ctx(), 0)?;
                outcome(api.use_weapon(e, &mut bridge).map_err(too_much)?)
            }
            F::UseWeaponOnCell => {
                let c = a.int(bridge.vm.ctx(), 0)?;
                outcome(api.use_weapon_on_cell(c, &mut bridge).map_err(too_much)?)
            }
            F::GetWeaponMinScope
            | F::GetWeaponMaxScope
            | F::GetWeaponMinRange
            | F::GetWeaponMaxRange
            | F::GetWeaponCost
            | F::GetWeaponMaxUses
            | F::GetWeaponLaunchType
            | F::GetWeaponEffects
            | F::GetWeaponPassiveEffects
            | F::GetWeaponName
            | F::IsInlineWeapon
            | F::WeaponNeedLos
            | F::GetWeaponFailure => {
                let w = if a.has(0) {
                    Some(a.int(bridge.vm.ctx(), 0)?)
                } else {
                    None
                };
                let attack = api.weapon_data(w);
                weapon_getter(f, attack, bridge.vm)
            }
            F::GetWeaponArea => match a.opt(0) {
                Opt::Int(w) => Ok(api
                    .fight
                    .catalog
                    .weapon(w)
                    .map_or(null, |w| int(i64::from(w.area)))),
                _ => Ok(null),
            },
            F::CanUseWeapon | F::CanUseWeaponOnCell => {
                let (w, t) = held_form(a, bridge.vm)?;
                let target = if f == F::CanUseWeapon {
                    Target::Entity(t)
                } else {
                    Target::Cell(t)
                };
                Ok(Value::Bool(api.can_use_weapon(w, target)))
            }
            F::GetWeaponTargets => {
                let (w, cell) = held_form(a, bridge.vm)?;
                let Some(attack) = api.weapon_or_held(w) else {
                    return Ok(null);
                };
                match api.targets(attack, cell) {
                    Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::GetWeaponEffectiveArea => {
                let ctx = bridge.vm.ctx();
                let (w, cell, from) = if a.len() >= 3 {
                    (Some(a.int(ctx, 0)?), a.int(ctx, 1)?, Some(a.int(ctx, 2)?))
                } else if a.len() == 2 && !matches!(a.get(1), Value::Null) {
                    (Some(a.int(ctx, 0)?), a.int(ctx, 1)?, None)
                } else {
                    (None, a.int(ctx, 0)?, None)
                };
                let Some(attack) = api.weapon_or_held(w) else {
                    return Ok(null);
                };
                match api.effective_area(attack, cell, from) {
                    Some(l) => convert::ints(ctx, l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::IsWeapon => {
                let id = a.int(bridge.vm.ctx(), 0)?;
                Ok(Value::Bool(api.fight.catalog.weapon(id).is_some()))
            }
            F::GetAllWeapons => convert::ints(
                bridge.vm.ctx(),
                api.fight.catalog.weapons().map(|w| i64::from(w.item)),
            ),

            // ---------------------------------------------------------------- Chip
            F::GetCurrentCooldown => {
                bridge
                    .warn(Warning {
                        action: api.last_action(),
                        level: Level::Warning,
                        code: codes::DEPRECATED_FUNCTION,
                        params: Some(vec!["getCurrentCooldown".into(), "getCooldown".into()]),
                        billing: Billing::Unchecked,
                    })
                    .map_err(too_much)?;
                Ok(null)
            }
            F::GetCooldown => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                let Some(e) = a.opt(1).or_self() else {
                    return Ok(null);
                };
                Ok(int_or_null(api.get_cooldown(chip, e).map(i64::from)))
            }
            F::UseChip => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                let Some(e) = a.opt(1).or_self() else {
                    return Ok(int(-1));
                };
                outcome(api.use_chip(chip, e, &mut bridge).map_err(too_much)?)
            }
            F::UseChipOnCell => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                let c = a.int(bridge.vm.ctx(), 1)?;
                outcome(
                    api.use_chip_on_cell(chip, c, &mut bridge)
                        .map_err(too_much)?,
                )
            }
            F::GetChipName
            | F::GetChipMinScope
            | F::GetChipMaxScope
            | F::GetChipMinRange
            | F::GetChipMaxRange
            | F::GetChipCost
            | F::GetChipEffects
            | F::IsInlineChip
            | F::ChipNeedLos
            | F::GetChipCooldown
            | F::GetChipFailure
            | F::GetChipLaunchType
            | F::GetChipArea
            | F::GetChipMaxUses => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                chip_getter(f, api.chip_data(chip), bridge.vm)
            }
            F::CanUseChip | F::CanUseChipOnCell => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                let t = a.int(bridge.vm.ctx(), 1)?;
                let target = if f == F::CanUseChip {
                    Target::Entity(t)
                } else {
                    Target::Cell(t)
                };
                Ok(Value::Bool(api.can_use_chip(chip, target)))
            }
            F::GetChipTargets => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                let cell = a.int(bridge.vm.ctx(), 1)?;
                let Some(attack) = api.chip_data(chip) else {
                    return Ok(null);
                };
                match api.targets(attack, cell) {
                    Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::GetChipEffectiveArea => {
                let ctx = bridge.vm.ctx();
                let chip = a.int(ctx, 0)?;
                let cell = a.int(ctx, 1)?;
                let from = if a.has(2) { Some(a.int(ctx, 2)?) } else { None };
                if api.fight.entity(me).cell.is_none() {
                    return Ok(null);
                }
                let Some(attack) = api.chip_data(chip) else {
                    return Ok(null);
                };
                match api.effective_area(attack, cell, from) {
                    Some(l) => convert::ints(ctx, l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::IsChip => {
                let id = a.int(bridge.vm.ctx(), 0)?;
                Ok(Value::Bool(api.fight.catalog.chip(id).is_some()))
            }
            F::GetAllChips => convert::ints(
                bridge.vm.ctx(),
                api.fight.catalog.chips().map(|c| i64::from(c.item)),
            ),
            F::Resurrect => {
                let ctx = bridge.vm.ctx();
                let e = a.int(ctx, 0)?;
                let c = a.int(ctx, 1)?;
                let chip = if a.has(2) { Some(a.int(ctx, 2)?) } else { None };
                Ok(int(i64::from(
                    api.resurrect(e, c, chip, &mut bridge).map_err(too_much)?,
                )))
            }
            F::Summon => {
                let ctx = bridge.vm.ctx();
                let chip = a.int(ctx, 0)?;
                let c = a.int(ctx, 1)?;
                let function = a.get(2);
                if !matches!(function, Value::Function(_)) {
                    return Ok(int(-1));
                }
                let name = if a.has(3) {
                    Some(render(bridge.vm, &a.get(3))?.to_string_lossy())
                } else {
                    None
                };
                let Some(cell) = api.summon_check(chip, c, &mut bridge).map_err(too_much)? else {
                    return Ok(int(-1));
                };
                bridge.st.pending_summon = Some(function);
                let (r, summon) = api.summon(chip, cell, name.as_deref(), &mut bridge);
                if let Some(s) = summon {
                    bridge.st.attach(s);
                }
                bridge.st.pending_summon = None;
                Ok(int(i64::from(r)))
            }

            // ---------------------------------------------------------------- Field
            F::GetDistance => {
                let ctx = bridge.vm.ctx();
                let (x, y) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                Ok(Value::Real(api.get_distance(x, y)))
            }
            F::GetCellDistance => {
                let ctx = bridge.vm.ctx();
                let (x, y) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                Ok(int(i64::from(api.get_cell_distance(x, y))))
            }
            F::GetPathLength | F::GetPath => {
                let ctx = bridge.vm.ctx();
                let (x, y) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                let ignore = a.ints(ctx, 2)?;
                if f == F::GetPathLength {
                    let r = api
                        .get_path_length(x, y, ignore.as_deref(), &mut bridge)
                        .map_err(too_much)?;
                    Ok(int_or_null(r.map(i64::from)))
                } else {
                    match api
                        .get_path(x, y, ignore.as_deref(), &mut bridge)
                        .map_err(too_much)?
                    {
                        Some(p) => convert::ints(bridge.vm.ctx(), p.into_iter().map(i64::from)),
                        None => Ok(null),
                    }
                }
            }
            F::GetLeekOnCell | F::GetEntityOnCell => {
                let c = a.int(bridge.vm.ctx(), 0)?;
                Ok(int(i64::from(api.get_entity_on_cell(c))))
            }
            F::GetCellContent => {
                let c = a.int(bridge.vm.ctx(), 0)?;
                Ok(int(i64::from(api.get_cell_content(c))))
            }
            F::IsEmptyCell | F::IsObstacle | F::IsLeek | F::IsEntity => {
                let c = a.int(bridge.vm.ctx(), 0)?;
                Ok(Value::Bool(match f {
                    F::IsEmptyCell => api.is_empty_cell(c),
                    F::IsObstacle => api.is_obstacle(c),
                    _ => api.is_entity(c),
                }))
            }
            F::IsOnSameLine => {
                let ctx = bridge.vm.ctx();
                let (x, y) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                Ok(Value::Bool(api.is_on_same_line(x, y)))
            }
            F::GetCellX | F::GetCellY => {
                let c = a.int(bridge.vm.ctx(), 0)?;
                let r = if f == F::GetCellX {
                    api.get_cell_x(c)
                } else {
                    api.get_cell_y(c)
                };
                Ok(int_or_null(r.map(i64::from)))
            }
            F::GetCellFromXY => {
                let ctx = bridge.vm.ctx();
                let (x, y) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                Ok(int_or_null(api.get_cell_from_xy(x, y).map(i64::from)))
            }
            F::LineOfSight => {
                let ctx = bridge.vm.ctx();
                let (x, y) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                let ignore = match a.get(2) {
                    Value::Int(e) => LosIgnore::Entity(e as i32),
                    Value::Real(r) => LosIgnore::Entity(r as i32),
                    v => match convert::list_of(&v) {
                        // Oracle: an ignore list is billed C(size) once both cells are valid
                        // (the spec said free).
                        Some(items)
                            if api.cell(x).is_some()
                                && api.cell(y).is_some()
                                && ctx.charge(items.len() as i64).is_err() =>
                        {
                            return Err(RuntimeError::too_much_operations());
                        }
                        Some(items) => LosIgnore::Entities(
                            items
                                .iter()
                                .filter_map(|v| match v {
                                    Value::Int(i) => Some(*i as i32),
                                    Value::Real(r) => Some(*r as i32),
                                    _ => None,
                                })
                                .collect(),
                        ),
                        None => LosIgnore::Default,
                    },
                };
                Ok(api.line_of_sight(x, y, &ignore).map_or(null, Value::Bool))
            }
            F::GetObstacles => convert::ints(
                bridge.vm.ctx(),
                api.get_obstacles().into_iter().map(i64::from),
            ),
            F::GetMapType => Ok(int(i64::from(api.get_map_type()))),

            // ---------------------------------------------------------------- Fight
            F::GetBulbChips => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                match api.get_bulb_chips(chip) {
                    Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::GetBulbCharacteristics | F::GetBulbStats => {
                let chip = a.int(bridge.vm.ctx(), 0)?;
                let Some(stats) = api.get_bulb_stats(chip) else {
                    return Ok(null);
                };
                let ctx = bridge.vm.ctx();
                let mut entries = Vec::with_capacity(stats.len());
                for (s, lo, hi) in stats {
                    entries.push((
                        int(i64::from(s)),
                        convert::array_v4(ctx, vec![int(i64::from(lo)), int(i64::from(hi))])?,
                    ));
                }
                convert::map_v4(ctx, entries)
            }
            F::GetNearestEnemy | F::GetFarestEnemy | F::GetFarthestEnemy => Ok(int(i64::from(
                api.nearest(Side::Enemies, f != F::GetNearestEnemy),
            ))),
            F::GetNearestAlly | F::GetFarestAlly | F::GetFarthestAlly => Ok(int(i64::from(
                api.nearest(Side::Allies, f != F::GetNearestAlly),
            ))),
            F::GetTurn => Ok(int(i64::from(api.get_turn()))),
            F::GetAliveEnemies
            | F::GetDeadEnemies
            | F::GetEnemies
            | F::GetAllies
            | F::GetAliveAllies
            | F::GetDeadAllies => {
                let (side, life) = side_life(f);
                convert::ints(
                    bridge.vm.ctx(),
                    api.entities(side, life).into_iter().map(i64::from),
                )
            }
            F::GetAliveEnemiesCount
            | F::GetDeadEnemiesCount
            | F::GetEnemiesCount
            | F::GetAlliesCount
            | F::GetAliveAlliesCount
            | F::GetDeadAlliesCount => {
                let (side, life) = side_life(f);
                Ok(int(api.entities(side, life).len() as i64))
            }
            F::GetAlliedTurret | F::GetEnemyTurret => {
                let side = if f == F::GetAlliedTurret {
                    Side::Allies
                } else {
                    Side::Enemies
                };
                Ok(int_or_null(api.turret(side).map(i64::from)))
            }
            F::GetAllEffects => convert::ints(bridge.vm.ctx(), 1..=65),
            F::GetEnemiesLife => Ok(int(i64::from(api.team_life(Side::Enemies)))),
            F::GetAlliesLife => Ok(int(i64::from(api.team_life(Side::Allies)))),
            F::GetNextPlayer | F::GetPreviousPlayer => {
                let e = match a.opt(0) {
                    Opt::Absent | Opt::Null => None,
                    Opt::Int(e) => Some(e),
                    Opt::Bad => return Ok(null),
                };
                Ok(int_or_null(
                    api.neighbour_player(e, f == F::GetNextPlayer)
                        .map(i64::from),
                ))
            }
            F::GetNearestEnemyTo | F::GetNearestAllyTo => {
                let e = a.int(bridge.vm.ctx(), 0)?;
                let side = if f == F::GetNearestEnemyTo {
                    Side::Enemies
                } else {
                    Side::Allies
                };
                Ok(int_or_null(api.nearest_to_entity(side, e).map(i64::from)))
            }
            F::GetNearestEnemyToCell | F::GetNearestAllyToCell => {
                let c = a.int(bridge.vm.ctx(), 0)?;
                let side = if f == F::GetNearestEnemyToCell {
                    Side::Enemies
                } else {
                    Side::Allies
                };
                Ok(int_or_null(api.nearest_to_cell(side, c).map(i64::from)))
            }
            F::GetCellToUseWeapon | F::GetCellToUseWeaponOnCell => {
                let (w, t) = held_form(a, bridge.vm)?;
                let ignore = a.ints(bridge.vm.ctx(), 2)?;
                let attack = api.weapon_or_held(w);
                let target = if f == F::GetCellToUseWeapon {
                    Target::Entity(t)
                } else {
                    Target::Cell(t)
                };
                Ok(int(i64::from(
                    api.cell_to_use(attack, target, ignore.as_deref(), false, true, &mut bridge)
                        .map_err(too_much)?,
                )))
            }
            F::GetCellToUseChip | F::GetCellToUseChipOnCell => {
                let ctx = bridge.vm.ctx();
                let (chip, t) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                let ignore = a.ints(ctx, 2)?;
                let attack = api.chip_data(chip);
                let on_cell = f == F::GetCellToUseChipOnCell;
                let target = if on_cell {
                    Target::Cell(t)
                } else {
                    Target::Entity(t)
                };
                Ok(int(i64::from(
                    api.cell_to_use(
                        attack,
                        target,
                        ignore.as_deref(),
                        true,
                        !on_cell,
                        &mut bridge,
                    )
                    .map_err(too_much)?,
                )))
            }
            F::GetCellsToUseWeapon | F::GetCellsToUseWeaponOnCell => {
                let (w, t) = if f == F::GetCellsToUseWeaponOnCell && a.len() >= 2 {
                    let ctx = bridge.vm.ctx();
                    (Some(a.int(ctx, 0)?), a.int(ctx, 1)?)
                } else {
                    held_form(a, bridge.vm)?
                };
                let ignore = a.ints(bridge.vm.ctx(), 2)?;
                let attack = api.weapon_or_held(w);
                let target = if f == F::GetCellsToUseWeapon {
                    Target::Entity(t)
                } else {
                    Target::Cell(t)
                };
                match api
                    .cells_to_use(attack, target, ignore.as_deref(), &mut bridge)
                    .map_err(too_much)?
                {
                    Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::GetCellsToUseChip | F::GetCellsToUseChipOnCell => {
                let ctx = bridge.vm.ctx();
                let (chip, t) = (a.int(ctx, 0)?, a.int(ctx, 1)?);
                let ignore = a.ints(ctx, 2)?;
                let attack = api.chip_data(chip);
                let target = if f == F::GetCellsToUseChip {
                    Target::Entity(t)
                } else {
                    Target::Cell(t)
                };
                match api
                    .cells_to_use(attack, target, ignore.as_deref(), &mut bridge)
                    .map_err(too_much)?
                {
                    Some(l) => convert::ints(bridge.vm.ctx(), l.into_iter().map(i64::from)),
                    None => Ok(null),
                }
            }
            F::MoveToward
            | F::MoveTowardCell
            | F::MoveAwayFrom
            | F::MoveAwayFromCell
            | F::MoveTowardLeeks
            | F::MoveTowardEntities
            | F::MoveTowardCells
            | F::MoveAwayFromCells
            | F::MoveAwayFromLeeks
            | F::MoveAwayFromEntities
            | F::MoveTowardLine
            | F::MoveAwayFromLine => {
                let keep_null = matches!(
                    f,
                    F::MoveToward | F::MoveTowardCell | F::MoveAwayFrom | F::MoveAwayFromCell
                );
                if keep_null && matches!(a.get(0), Value::Null) {
                    bridge
                        .warn(Warning {
                            action: api.last_action(),
                            level: Level::Warning,
                            code: codes::WRONG_ARGUMENT_TYPE,
                            params: Some(vec![
                                "1".into(),
                                "null".into(),
                                "null".into(),
                                "integer".into(),
                            ]),
                            billing: Billing::Checked,
                        })
                        .map_err(too_much)?;
                    return Ok(int(0));
                }
                let ctx = bridge.vm.ctx();
                let line = matches!(f, F::MoveTowardLine | F::MoveAwayFromLine);
                let mp_index = if line { 2 } else { 1 };
                let mp = if a.has(mp_index) {
                    Some(a.long(ctx, mp_index)?)
                } else {
                    None
                };
                let goal = match f {
                    F::MoveToward => MoveGoal::Toward(a.int(ctx, 0)?),
                    F::MoveTowardCell => MoveGoal::TowardCell(a.int(ctx, 0)?),
                    F::MoveAwayFrom => MoveGoal::AwayFrom(a.int(ctx, 0)?),
                    F::MoveAwayFromCell => MoveGoal::AwayFromCell(a.int(ctx, 0)?),
                    F::MoveTowardLine => MoveGoal::TowardLine(a.int(ctx, 0)?, a.int(ctx, 1)?),
                    F::MoveAwayFromLine => MoveGoal::AwayFromLine(a.int(ctx, 0)?, a.int(ctx, 1)?),
                    _ => {
                        let list = match a.ints(ctx, 0)? {
                            Some(l) => l,
                            None if v4 => return Ok(int(0)),
                            None => Vec::new(),
                        };
                        match f {
                            F::MoveTowardLeeks | F::MoveTowardEntities => {
                                MoveGoal::TowardEntities(list)
                            }
                            F::MoveTowardCells => MoveGoal::TowardCells(list),
                            F::MoveAwayFromCells => MoveGoal::AwayFromCells(list),
                            _ => MoveGoal::AwayFromEntities(list),
                        }
                    }
                };
                Ok(int(i64::from(
                    api.move_to(&goal, mp, &mut bridge).map_err(too_much)?,
                )))
            }
            F::GetFightID => Ok(int(info.fight_id)),
            F::GetFightType => Ok(int(i64::from(api.fight.fight_type))),
            F::GetFightContext => Ok(int(i64::from(api.fight.context))),
            F::IsBatchFight => Ok(Value::Bool(info.batch)),
            F::GetFightBoss => Ok(int(info.boss)),
            F::GetWinner => Ok(int(i64::from(info.winner))),
            F::SetLoadout => {
                let warning = |code: i32, params: Vec<String>, billing| Warning {
                    action: api.last_action(),
                    level: Level::Warning,
                    code,
                    params: Some(params),
                    billing,
                };
                if a.has(1) && !matches!(a.get(1), Value::Bool(_)) {
                    let v = render(bridge.vm, &a.get(1))?.to_string_lossy();
                    return Err(RuntimeError::with_params(
                        ErrorCode::ImpossibleCast,
                        vec![v, "boolean".to_owned()],
                    ));
                }
                if actor.phase != Phase::BeforeFight {
                    bridge
                        .warn(warning(
                            codes::SET_LOADOUT_OUT_OF_HOOK,
                            vec![],
                            Billing::Unchecked,
                        ))
                        .map_err(too_much)?;
                    return Ok(Value::Bool(false));
                }
                if let Value::Str(s) = a.get(0) {
                    bridge
                        .warn(warning(
                            codes::LOADOUT_NOT_FOUND,
                            vec![s.to_string_lossy()],
                            Billing::Unchecked,
                        ))
                        .map_err(too_much)?;
                }
                Ok(Value::Bool(false))
            }
            // No inventory reaches a fight run here: null, as the reference without one.
            F::GetInventory => Ok(null),
            // The file's text (a literal path read at compile time, a computed one at run
            // time), or null when it could not be read (already reported).
            F::GetLoadout => {
                let Value::Str(json) = a.get(0) else {
                    return Ok(null);
                };
                let ctx = bridge.vm.ctx();
                ctx.charge(10 * json.len() as i64)?;
                let (loadout, notes) =
                    crate::loadout::read(api.fight.catalog, &json.to_string_lossy());
                if !notes.is_empty() {
                    let (line, file) = position(bridge.vm);
                    let at = api.last_action();
                    for note in notes {
                        let kind = if note.error {
                            kinds::ERROR
                        } else {
                            kinds::WARNING
                        };
                        bridge
                            .st
                            .logs
                            .console(owner as i32, at, kind, note.text, -1, &file, line);
                    }
                }
                match loadout {
                    Some(l) => {
                        let text = LStr::from(l.to_string());
                        leekscript_runtime::json::parse_json(bridge.vm.ctx(), &text)
                    }
                    None => Ok(null),
                }
            }
            F::GetCurrentLoadout => {
                let e = api.fight.entity(me);
                let mut chips = e.chips.clone();
                chips.sort_unstable();
                // No components in the engine, no loadout name, no capital rules: the
                // reference's answer without them.
                let ctx = bridge.vm.ctx();
                ctx.charge(10 + (e.weapons.len() + chips.len()) as i64)?;
                let mut stats = serde_json::Map::new();
                let mut capitals = serde_json::Map::new();
                for (name, stat) in LOADOUT_STATS {
                    stats.insert(name.to_owned(), json!(e.base[stat]));
                    capitals.insert(name.to_owned(), json!(0));
                }
                // Forgotten weapons are listed apart, in the same order.
                let (forgotten, weapons): (Vec<i32>, Vec<i32>) = e
                    .weapons
                    .iter()
                    .partition(|&&w| api.fight.catalog.weapon(w).is_some_and(|a| a.forgotten));
                let loadout = json!({
                    "name": "",
                    "weapons": weapons,
                    "forgotten_weapons": forgotten,
                    "chips": chips,
                    "components": [],
                    "stats": stats,
                    "capitals": capitals,
                });
                let text = LStr::from(loadout.to_string());
                leekscript_runtime::json::parse_json(ctx, &text)
            }

            // ---------------------------------------------------------------- Network
            F::SendTo => {
                let ctx = bridge.vm.ctx();
                let e = a.int(ctx, 0)?;
                let kind = a.long(ctx, 1)?;
                let Some(to) = api.entity_id(e).filter(|&t| t != me) else {
                    return Ok(Value::Bool(false));
                };
                let ally = api.fight.entity(to).team == api.fight.entity(me).team;
                // Oracle: a full box refuses before the copy is paid.
                if !bridge.st.mail.has_room(usize::from(to.0), ally) {
                    return Ok(Value::Bool(false));
                }
                ctx.charge(convert::message_copy_cost(&a.get(2)))?;
                Ok(Value::Bool(bridge.st.mail.offer(
                    usize::from(to.0),
                    ally,
                    Message {
                        author: i32::from(me.0),
                        kind,
                        payload: a.get(2),
                    },
                )))
            }
            F::SendAll => {
                let kind = a.long(bridge.vm.ctx(), 0)?;
                let cost = convert::message_copy_cost(&a.get(1));
                let team = api.my_team();
                let members: Vec<EntityId> = api.fight.teams[team]
                    .members
                    .iter()
                    .copied()
                    .filter(|&m| m != me && api.fight.entity(m).is_alive())
                    .collect();
                // Oracle: one copy for the whole team, paid when the first receiver with room
                // takes it (each reader copies again when reading).
                let mut copied = false;
                for m in members {
                    if !bridge.st.mail.has_room(usize::from(m.0), true) {
                        continue;
                    }
                    if !copied {
                        bridge.vm.ctx().charge(cost)?;
                        copied = true;
                    }
                    bridge.st.mail.offer(
                        usize::from(m.0),
                        true,
                        Message {
                            author: i32::from(me.0),
                            kind,
                            payload: a.get(1),
                        },
                    );
                }
                Ok(null)
            }
            F::GetMessages => {
                let ctx = bridge.vm.ctx();
                let target = match a.opt(0) {
                    Opt::Absent | Opt::Int(-1) => Some(me),
                    Opt::Null => api.entity_id(0),
                    Opt::Int(e) => api.entity_id(e),
                    Opt::Bad => None,
                };
                ctx.charge(100)?;
                let Some(target) = target else {
                    return Ok(null);
                };
                if api.fight.entity(target).kind == EntityType::Mob && target != me {
                    return convert::array(ctx, Vec::new());
                }
                let messages: Vec<(i32, i64, Value)> = bridge
                    .st
                    .mail
                    .messages(usize::from(target.0))
                    .iter()
                    .map(|m| (m.author, m.kind, m.payload.clone()))
                    .collect();
                ctx.charge(100 * messages.len() as i64)?;
                let mut out = Vec::with_capacity(messages.len());
                for (author, kind, payload) in messages {
                    let before = ctx.ops.operations();
                    let copy = operators::clone_value(ctx, &payload, i32::MAX)?;
                    ctx.ops.set_operations(before);
                    ctx.charge(convert::message_copy_cost(&payload))?;
                    out.push(convert::array(
                        ctx,
                        vec![int(i64::from(author)), int(kind), copy],
                    )?);
                }
                convert::array(ctx, out)
            }
            F::GetMessageAuthor | F::GetMessageType | F::GetMessageParams => {
                let items = a.list(0).unwrap_or_default();
                let i = match f {
                    F::GetMessageAuthor => 0,
                    F::GetMessageType => 1,
                    _ => 2,
                };
                if items.len() != 3 {
                    return Ok(if i == 2 { null } else { int(0) });
                }
                Ok(items[i].clone())
            }

            // ---------------------------------------------------------------- Util
            F::Mark | F::MarkText => self_marks(f, a, bridge.vm, bridge.st, &api, owner),
            F::ClearMarks | F::Pause => {
                let (kind, size) = if f == F::Pause {
                    (kinds::PAUSE, 10)
                } else {
                    (kinds::CLEAR_MARKS, 8)
                };
                let at = api.last_action();
                bridge
                    .st
                    .logs
                    .mark(owner as i32, at, json!([at, kind]), size);
                Ok(null)
            }
            F::Show => {
                if api.deny_in_hook("show", &mut bridge).map_err(too_much)? {
                    return Ok(Value::Bool(false));
                }
                let ctx = bridge.vm.ctx();
                let c = a.int(ctx, 0)?;
                let color = if a.has(1) {
                    i64::from(a.int(ctx, 1)?)
                } else {
                    0xFF_FFFF
                };
                let Some(cell) = api.cell(c) else {
                    return Ok(Value::Bool(false));
                };
                Ok(Value::Bool(api.fight.show(me, cell, &hex(color))))
            }
            F::GetRegisters => {
                let leek = register_owner(api.fight, me);
                let entries: Vec<(String, String)> = bridge
                    .st
                    .registers(leek, true)
                    .map(|r| r.entries().map(|(k, v)| (k, v.to_owned())).collect())
                    .unwrap_or_default();
                let entries = entries
                    .into_iter()
                    .map(|(k, v)| (Value::from(k.as_str()), Value::from(v.as_str())))
                    .collect();
                convert::map_v4(bridge.vm.ctx(), entries)
            }
            F::GetRegister | F::SetRegister | F::DeleteRegister => {
                let key = render(bridge.vm, &a.get(0))?.to_string_lossy();
                let value = if f == F::SetRegister {
                    Some(render(bridge.vm, &a.get(1))?.to_string_lossy())
                } else {
                    None
                };
                let leek = register_owner(api.fight, me);
                let regs = bridge.st.registers(leek, f != F::DeleteRegister);
                Ok(match (f, regs) {
                    (F::GetRegister, Some(r)) => r.get(&key).map_or(null, Value::from),
                    (F::SetRegister, Some(r)) => {
                        Value::Bool(r.set(&key, value.as_deref().unwrap_or("")))
                    }
                    (F::DeleteRegister, Some(r)) => {
                        r.delete(&key);
                        null
                    }
                    (F::SetRegister, None) => Value::Bool(false),
                    _ => null,
                })
            }
            F::SendNotification => {
                let leek = register_owner(api.fight, me);
                let e = &api.fight.entities[leek];
                let farmer = e.farmer;
                if matches!(a.get(0), Value::Null) || e.kind != EntityType::Leek || farmer <= 0 {
                    return Ok(Value::Bool(false));
                }
                let sent = bridge.st.notifications.entry(farmer).or_default();
                if *sent >= 50 {
                    return Ok(Value::Bool(false));
                }
                // Oracle: the title and the message are rendered (and billed).
                let title = render(bridge.vm, &a.get(0))?.to_string_lossy();
                if a.has(1) && !matches!(a.get(1), Value::Null) {
                    render(bridge.vm, &a.get(1))?;
                }
                if title.trim().is_empty() {
                    return Ok(Value::Bool(false));
                }
                *bridge.st.notifications.entry(farmer).or_default() += 1;
                Ok(Value::Bool(true))
            }
            _ => Ok(null),
        }
    }
}

/// The generic argument conversion of the overload chosen by the argument count (fight
/// functions §2.1): `integer` parameters take the language's integer conversion (a kept-null
/// first argument excepted), `integer?` ones a number or `null` — anything else makes the call
/// answer its result type's default, as does a non-array for an `Array` parameter in v4+
/// (after logging `WRONG_ARGUMENT_TYPE`).
fn normalize<'a>(
    f: F,
    args: &'a [Value],
    vm: &mut dyn HostVm,
) -> Result<Result<Cow<'a, [Value]>, Value>, RuntimeError> {
    use leekwars_controller::catalogue::ValueType as T;
    let info = f.info();
    let Some(sig) = info
        .signatures
        .iter()
        .find(|s| s.params.len() == args.len())
        .or_else(|| info.signatures.first())
    else {
        return Ok(Ok(Cow::Borrowed(args)));
    };
    // Copied only when an argument changes.
    let mut out = Cow::Borrowed(args);
    for (i, ty) in sig.params.iter().enumerate() {
        let Some(v) = args.get(i) else { break };
        match ty {
            T::Int => {
                if !(sig.keep_null && i == 0 && v.is_null()) && !matches!(v, Value::Int(_)) {
                    let n = leekscript_runtime::convert::longint(vm.ctx(), v)?;
                    out.to_mut()[i] = Value::Int(n);
                }
            }
            T::IntOrNull => match v {
                Value::Null | Value::Int(_) => {}
                Value::Real(r) => {
                    out.to_mut()[i] = Value::Int(leekscript_runtime::convert::trunc(*r));
                }
                Value::Big(b) => {
                    out.to_mut()[i] = Value::Int(leekscript_runtime::convert::big_low64(&b.value));
                }
                _ => return Ok(Err(convert::default_of(vm.ctx(), sig.ret)?)),
            },
            // Oracle: a value that is neither an array nor null fails the conversion silently.
            T::ArrayIntOrNull | T::ArrayOrNull if !v.is_null() && convert::list_of(v).is_none() => {
                return Ok(Err(convert::default_of(vm.ctx(), sig.ret)?));
            }
            T::ArrayInt | T::Array if vm.ctx().v(4) && convert::list_of(v).is_none() => {
                vm.with_runtime(&mut NoHost, &mut |h| {
                    leekscript_runtime::stdlib::wrong_argument(h, i + 1, v, "Array (V4+)")?;
                    Ok(Value::Null)
                })?;
                return Ok(Err(convert::default_of(vm.ctx(), sig.ret)?));
            }
            _ => {}
        }
    }
    Ok(Ok(out))
}

fn register_owner(fight: &Fight<'_>, me: EntityId) -> usize {
    let e = fight.entity(me);
    usize::from(if e.summon { e.owner.unwrap_or(me) } else { me }.0)
}

/// `(weapon?, x)` decoding: one argument, or a null second one → the held weapon and the
/// first argument.
fn held_form(a: &Args, vm: &mut dyn HostVm) -> Result<(Option<i32>, i32), RuntimeError> {
    let ctx = vm.ctx();
    if a.len() >= 2 && !matches!(a.get(1), Value::Null) {
        Ok((Some(a.int(ctx, 0)?), a.int(ctx, 1)?))
    } else {
        Ok((None, a.int(ctx, 0)?))
    }
}

fn side_life(f: F) -> (Side, Life) {
    match f {
        F::GetAliveEnemies | F::GetAliveEnemiesCount => (Side::Enemies, Life::Alive),
        F::GetDeadEnemies | F::GetDeadEnemiesCount => (Side::Enemies, Life::Dead),
        F::GetEnemies | F::GetEnemiesCount => (Side::Enemies, Life::All),
        F::GetAliveAllies | F::GetAliveAlliesCount => (Side::Allies, Life::Alive),
        F::GetDeadAllies | F::GetDeadAlliesCount => (Side::Allies, Life::Dead),
        _ => (Side::Allies, Life::All),
    }
}

fn weapon_getter(f: F, attack: Option<&Attack>, vm: &mut dyn HostVm) -> R {
    let int = |v: i32| Value::Int(i64::from(v));
    Ok(match f {
        F::GetWeaponMinScope | F::GetWeaponMinRange => {
            attack.map_or(int(-1), |w| int(i32::from(w.min_range)))
        }
        F::GetWeaponMaxScope | F::GetWeaponMaxRange => {
            attack.map_or(int(-1), |w| int(i32::from(w.max_range)))
        }
        F::GetWeaponCost => attack.map_or(int(-1), |w| int(w.cost)),
        F::GetWeaponMaxUses => attack.map_or(int(-1), |w| int(w.max_uses)),
        F::GetWeaponLaunchType => attack.map_or(Value::Null, |w| Value::Int(i64::from(w.launch))),
        F::GetWeaponEffects | F::GetWeaponPassiveEffects => match attack {
            None => Value::Null,
            Some(w) => {
                let list: Vec<_> = if f == F::GetWeaponEffects {
                    &w.effects
                } else {
                    &w.passives
                }
                .iter()
                .map(leekwars_controller::api::TemplateView::of)
                .collect();
                convert::templates(vm.ctx(), &list)?
            }
        },
        F::GetWeaponName => attack.map_or(Value::from(""), |w| Value::from(w.name.as_str())),
        F::IsInlineWeapon => Value::Bool(attack.is_some_and(|w| w.launch == LaunchType::Line)),
        F::WeaponNeedLos => Value::Bool(attack.is_some_and(|w| w.los)),
        _ => int(0),
    })
}

fn chip_getter(f: F, attack: Option<&Attack>, vm: &mut dyn HostVm) -> R {
    let int = |v: i32| Value::Int(i64::from(v));
    let or_null = |g: &dyn Fn(&Attack) -> Value| attack.map_or(Value::Null, g);
    Ok(match f {
        F::GetChipName => attack.map_or(Value::from(""), |c| Value::from(c.name.as_str())),
        F::GetChipMinScope | F::GetChipMinRange => or_null(&|c| int(i32::from(c.min_range))),
        F::GetChipMaxScope | F::GetChipMaxRange => or_null(&|c| int(i32::from(c.max_range))),
        F::GetChipCost => or_null(&|c| int(c.cost)),
        F::GetChipMaxUses => or_null(&|c| int(c.max_uses)),
        F::GetChipLaunchType => or_null(&|c| Value::Int(i64::from(c.launch))),
        F::GetChipArea => or_null(&|c| Value::Int(i64::from(c.area))),
        F::GetChipCooldown => attack.map_or(int(0), |c| int(c.cooldown)),
        F::IsInlineChip => Value::Bool(attack.is_some_and(|c| c.launch == LaunchType::Line)),
        F::ChipNeedLos => Value::Bool(attack.is_some_and(|c| c.los)),
        F::GetChipEffects => match attack {
            None => Value::Null,
            Some(c) => {
                let list: Vec<_> = c
                    .effects
                    .iter()
                    .map(leekwars_controller::api::TemplateView::of)
                    .collect();
                convert::templates(vm.ctx(), &list)?
            }
        },
        _ => int(0),
    })
}

/// `mark` / `markText` (fight functions §9.3).
fn self_marks(
    f: F,
    a: &Args,
    vm: &mut dyn HostVm,
    st: &mut State,
    api: &Api<'_, '_>,
    owner: usize,
) -> R {
    let at = api.last_action();
    let ctx = vm.ctx();
    let (color_i, duration_i) = if f == F::Mark { (1, 2) } else { (2, 3) };
    let color = if a.has(color_i) {
        i64::from(a.int(ctx, color_i)?)
    } else if f == F::Mark {
        0
    } else {
        0xFF_FFFF
    };
    let duration = if a.has(duration_i) {
        i64::from(a.int(ctx, duration_i)?)
    } else {
        1
    };
    let ctx = vm.ctx();
    let cells_arg = a.get(0);
    let cells: Vec<i64> = match convert::list_of(&cells_arg) {
        Some(items) => {
            // Oracle: a cell list is billed C(size).
            ctx.charge(items.len() as i64)?;
            let mut valid = Vec::new();
            for v in &items {
                let c = leekscript_runtime::convert::longint(ctx, v)? as i32;
                if api.cell(c).is_some() {
                    valid.push(i64::from(c));
                }
            }
            if valid.is_empty() {
                return Ok(Value::Bool(false));
            }
            let mut out = valid;
            out.resize(items.len(), 0);
            out
        }
        None => {
            let c = match cells_arg {
                Value::Int(i) => i as i32,
                Value::Real(r) => leekscript_runtime::convert::trunc(r) as i32,
                _ => return Ok(Value::Bool(false)),
            };
            if api.cell(c).is_none() {
                return Ok(Value::Bool(false));
            }
            vec![i64::from(c)]
        }
    };
    let text = if f == F::MarkText {
        let t = if a.has(1) {
            render(vm, &a.get(1))?.to_string_lossy()
        } else {
            "X".to_owned()
        };
        let units: Vec<u16> = t.encode_utf16().take(10).collect();
        Some(String::from_utf16_lossy(&units))
    } else {
        None
    };
    let size = cells.len() * 5 + 8 + text.as_ref().map_or(0, |t| t.encode_utf16().count());
    let line = match text {
        None => json!([at, kinds::MARK, cells, hex(color), duration]),
        Some(t) => json!([at, kinds::MARK_TEXT, cells, t, hex(color), duration]),
    };
    st.logs.mark(owner as i32, at, line, size);
    Ok(Value::Bool(true))
}
