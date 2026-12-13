//! The items a fight can use, in the shape the rules need them.
//!
//! Built once from [`GameData`] and shared (`Arc`) by every fight using that game data.

use leekwars_data::{
    Area, EffectModifiers, EffectTargets, EffectType, EntityState, GameData, LaunchType, Stat,
};

use std::collections::HashMap;

use crate::stat::{FightStat, StatVec};

/// One effect of an item: what `createEffect` receives besides the cast context.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct EffectParams {
    /// Effect type.
    pub kind: EffectType,
    /// Base value.
    pub value1: f64,
    /// Random extra value.
    pub value2: f64,
    /// Duration (0 instant, −1 infinite).
    pub turns: i32,
    /// Target filter.
    pub targets: EffectTargets,
    /// Modifiers.
    pub modifiers: EffectModifiers,
}

impl EffectParams {
    fn from_data(e: &leekwars_data::Effect) -> Self {
        EffectParams {
            kind: e.kind,
            value1: e.value1,
            value2: e.value2,
            turns: e.turns,
            targets: e.targets,
            modifiers: e.modifiers,
        }
    }
}

/// Weapon or chip.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AttackKind {
    /// A weapon.
    Weapon,
    /// A chip.
    Chip,
}

/// An item that can be used on a cell (weapon or chip).
#[derive(Clone, PartialEq, Debug)]
pub struct Attack {
    /// Weapon or chip.
    pub kind: AttackKind,
    /// Item id (weapon item id, or chip id): what effect actions carry.
    pub item: i32,
    /// Template: what `USE_CHIP` and `SET_WEAPON` actions carry.
    pub template: i32,
    /// Item name (as in the game data).
    pub name: String,
    /// Item level.
    pub level: i32,
    /// TP cost.
    pub cost: i32,
    /// Minimum range.
    pub min_range: u8,
    /// Maximum range.
    pub max_range: u8,
    /// Launch pattern.
    pub launch: LaunchType,
    /// Area of effect.
    pub area: Area,
    /// Needs line of sight.
    pub los: bool,
    /// Uses per turn (−1 unlimited).
    pub max_uses: i32,
    /// Effects, in definition order.
    pub effects: Vec<EffectParams>,
    /// Cooldown (chips; −1 = once per fight).
    pub cooldown: i32,
    /// Initial cooldown (chips).
    pub initial_cooldown: i32,
    /// The cooldown is shared by the team (chips).
    pub team_cooldown: bool,
    /// Passive effects (weapons).
    pub passives: Vec<EffectParams>,
    /// A forgotten weapon (`getCurrentLoadout` lists it apart).
    pub forgotten: bool,
}

impl Attack {
    /// Whether one of its effects has this type.
    pub fn has_effect(&self, kind: EffectType) -> bool {
        self.effects.iter().any(|e| e.kind == kind)
    }
}

/// A summon template.
#[derive(Clone, PartialEq, Debug)]
pub struct SummonTemplate {
    /// Template id.
    pub id: i32,
    /// Name.
    pub name: String,
    /// `[min, max]` characteristics.
    pub min: StatVec,
    /// Upper bounds.
    pub max: StatVec,
    /// Chip ids.
    pub chips: Vec<i32>,
    /// Permanent states.
    pub states: Vec<EntityState>,
    /// Awakening zone radius (0 = not an awakening plant).
    pub zone: i32,
}

/// A table indexed directly by a small non-negative id.
#[derive(Clone, Debug)]
struct IdTable<T>(Vec<Option<T>>);

impl<T> Default for IdTable<T> {
    fn default() -> Self {
        IdTable(Vec::new())
    }
}

impl<T> IdTable<T> {
    fn insert(&mut self, id: i32, value: T) {
        let Ok(i) = usize::try_from(id) else { return };
        if i >= self.0.len() {
            self.0.resize_with(i + 1, || None);
        }
        self.0[i] = Some(value);
    }

    fn get(&self, id: i32) -> Option<&T> {
        usize::try_from(id)
            .ok()
            .and_then(|i| self.0.get(i))
            .and_then(Option::as_ref)
    }
}

/// Items of the game, indexed for the fight (direct indexing by id: lookups are on the hot
/// path of every use attempt).
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    weapons: IdTable<Attack>,
    weapon_by_template: IdTable<i32>,
    chips: IdTable<Attack>,
    chip_by_template: IdTable<i32>,
    summons: IdTable<SummonTemplate>,
    /// Chip ids with an initial cooldown, ascending.
    initial_cooldowns: Vec<i32>,
    /// Component templates (their item ids) by name.
    components: HashMap<String, i32>,
    /// Weapon item ids by name.
    weapon_names: HashMap<String, i32>,
    /// Chip ids by name.
    chip_names: HashMap<String, i32>,
}

impl Catalog {
    /// Builds the catalog from game data.
    pub fn new(data: &GameData) -> Self {
        let mut catalog = Catalog::default();
        for w in data.weapons.iter() {
            let item = i32::from(w.item.raw());
            catalog
                .weapon_by_template
                .insert(i32::from(w.template), item);
            catalog.weapons.insert(
                item,
                Attack {
                    kind: AttackKind::Weapon,
                    item,
                    template: i32::from(w.template),
                    name: w.name.clone(),
                    level: i32::from(w.level),
                    cost: i32::from(w.cost),
                    min_range: w.range.min,
                    max_range: w.range.max,
                    launch: w.launch_type,
                    area: w.area,
                    los: w.los,
                    max_uses: w.max_uses.map_or(-1, i32::from),
                    effects: w.effects.iter().map(EffectParams::from_data).collect(),
                    cooldown: 0,
                    initial_cooldown: 0,
                    team_cooldown: false,
                    passives: w
                        .passive_effects
                        .iter()
                        .map(EffectParams::from_data)
                        .collect(),
                    forgotten: w.forgotten,
                },
            );
        }
        for c in data.chips.iter() {
            let id = i32::from(c.id.raw());
            catalog.chip_by_template.insert(i32::from(c.template), id);
            catalog.chips.insert(
                id,
                Attack {
                    kind: AttackKind::Chip,
                    item: id,
                    template: i32::from(c.template),
                    name: c.name.clone(),
                    level: i32::from(c.level),
                    cost: i32::from(c.cost),
                    min_range: c.range.min,
                    max_range: c.range.max,
                    launch: c.launch_type,
                    area: c.area,
                    los: c.los,
                    max_uses: c.max_uses.map_or(-1, i32::from),
                    effects: c.effects.iter().map(EffectParams::from_data).collect(),
                    cooldown: i32::from(c.cooldown),
                    initial_cooldown: i32::from(c.initial_cooldown),
                    team_cooldown: c.team_cooldown,
                    passives: Vec::new(),
                    forgotten: false,
                },
            );
            if c.initial_cooldown > 0 {
                catalog.initial_cooldowns.push(id);
            }
        }
        catalog.initial_cooldowns.sort_unstable();
        for c in data.components.iter() {
            catalog
                .components
                .insert(c.name.clone(), i32::from(c.item.raw()));
        }
        let weapon_names = catalog
            .weapons()
            .map(|w| (w.name.clone(), w.item))
            .collect();
        let chip_names = catalog.chips().map(|c| (c.name.clone(), c.item)).collect();
        catalog.weapon_names = weapon_names;
        catalog.chip_names = chip_names;
        for s in data.summons.iter() {
            let (mut min, mut max) = (StatVec::ZERO, StatVec::ZERO);
            for stat in Stat::ALL {
                min[FightStat::from_data(stat)] = s.stats.min[stat];
                max[FightStat::from_data(stat)] = s.stats.max[stat];
            }
            let id = i32::from(s.id.raw());
            catalog.summons.insert(
                id,
                SummonTemplate {
                    id,
                    name: s.name.clone(),
                    min,
                    max,
                    chips: s.chips.iter().map(|c| i32::from(c.raw())).collect(),
                    states: s.states.clone(),
                    zone: s.zone,
                },
            );
        }
        catalog
    }

    /// A weapon's item id by name (`pistol`).
    pub fn weapon_named(&self, name: &str) -> Option<i32> {
        self.weapon_names.get(name).copied()
    }

    /// A chip's id by name (`spark`).
    pub fn chip_named(&self, name: &str) -> Option<i32> {
        self.chip_names.get(name).copied()
    }

    /// A component's template (item id) by name (`core3`).
    pub fn component_named(&self, name: &str) -> Option<i32> {
        self.components.get(name).copied()
    }

    /// Whether a component has this template (item id).
    pub fn is_component(&self, template: i32) -> bool {
        self.components.values().any(|&t| t == template)
    }

    /// A weapon by item id.
    pub fn weapon(&self, item: i32) -> Option<&Attack> {
        self.weapons.get(item)
    }

    /// A weapon's item id by template.
    pub fn weapon_by_template(&self, template: i32) -> Option<i32> {
        self.weapon_by_template.get(template).copied()
    }

    /// A chip by id.
    pub fn chip(&self, id: i32) -> Option<&Attack> {
        self.chips.get(id)
    }

    /// A chip id by template.
    pub fn chip_by_template(&self, template: i32) -> Option<i32> {
        self.chip_by_template.get(template).copied()
    }

    /// A weapon or chip by item id.
    pub fn item(&self, item: i32) -> Option<&Attack> {
        self.weapons.get(item).or_else(|| self.chips.get(item))
    }

    /// A summon template.
    pub fn summon(&self, id: i32) -> Option<&SummonTemplate> {
        self.summons.get(id)
    }

    /// Every weapon, ascending item id.
    pub fn weapons(&self) -> impl Iterator<Item = &Attack> + '_ {
        self.weapons.0.iter().flatten()
    }

    /// Every chip, ascending chip id.
    pub fn chips(&self) -> impl Iterator<Item = &Attack> + '_ {
        self.chips.0.iter().flatten()
    }

    /// Chips with an initial cooldown, ascending chip id.
    pub fn initial_cooldown_chips(&self) -> impl Iterator<Item = &Attack> + '_ {
        self.initial_cooldowns
            .iter()
            .filter_map(|&id| self.chips.get(id))
    }
}
