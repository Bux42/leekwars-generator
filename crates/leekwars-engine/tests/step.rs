//! The step API against the action functions: same logs, legal actions always accepted.

use leekwars_data::{EffectType, EntityType, FightContext, FightType, GameData};
use leekwars_engine::catalog::Catalog;
use leekwars_engine::fight::Fight;
use leekwars_engine::geometry;
use leekwars_engine::map::EntityId;
use leekwars_engine::setup::{EntitySpec, FightSpec};
use leekwars_engine::stat::{FightStat, StatVec};
use leekwars_engine::step::{Action, Applied, Legal, Path};
use leekwars_engine::turn::{Controller, Passive};

fn catalog() -> Catalog {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../leekwars-replay/tests/fixtures/game-data.json"
    ))
    .expect("game data fixture");
    Catalog::new(&GameData::from_json(&bytes).expect("game data"))
}

fn leek(name: &str, team: usize, weapons: Vec<i32>, chips: Vec<i32>) -> EntitySpec {
    let mut base = StatVec::ZERO;
    for (stat, value) in [
        (FightStat::Life, 2500),
        (FightStat::Strength, 600),
        (FightStat::Agility, 200),
        (FightStat::Wisdom, 200),
        (FightStat::Resistance, 100),
        (FightStat::Science, 300),
        (FightStat::Magic, 100),
        (FightStat::Frequency, 150),
        (FightStat::Tp, 20),
        (FightStat::Mp, 6),
        (FightStat::Cores, 10),
        (FightStat::Ram, 20),
    ] {
        base[stat] = value;
    }
    EntitySpec {
        real_id: team as i64 + 1,
        kind: EntityType::Leek,
        team,
        level: 301,
        name: name.to_owned(),
        farmer: team as i64 + 1,
        base,
        weapons,
        chips,
        dead: false,
        loot: None,
        cell: None,
    }
}

/// The benchmark's leeks.
fn basic_spec(catalog: &Catalog) -> FightSpec<'_> {
    FightSpec {
        catalog,
        seed: 0,
        fight_type: FightType::Solo,
        context: FightContext::Test,
        entities: vec![
            leek("A", 0, vec![45, 40], vec![5, 18, 4, 21]),
            leek("B", 1, vec![45, 40], vec![5, 18, 4, 21]),
        ],
        redraw_start_order: false,
        fixed_map: None,
    }
}

/// Leeks with every kind of action: weapons, damage chips, summons, a resurrection, a
/// teleport, a permutation.
fn rich_spec(catalog: &Catalog, fight_type: FightType) -> FightSpec<'_> {
    let pick = |kind: EffectType, n: usize| -> Vec<i32> {
        catalog
            .chips()
            .filter(|c| c.has_effect(kind) && c.cost <= 12)
            .map(|c| c.item)
            .take(n)
            .collect()
    };
    let mut chips = vec![5, 18, 4, 21];
    chips.extend(pick(EffectType::Summon, 2));
    chips.extend(pick(EffectType::Resurrect, 1));
    chips.extend(pick(EffectType::Teleport, 1));
    chips.extend(pick(EffectType::Invert, 1));
    chips.extend(pick(EffectType::Push, 1));
    let weapons = vec![45, 40, 47];
    let mut entities = vec![
        leek("A", 0, weapons.clone(), chips.clone()),
        leek("B", 1, weapons.clone(), chips.clone()),
    ];
    if fight_type == FightType::Farmer {
        entities.push(leek("C", 0, weapons.clone(), chips.clone()));
        entities.push(leek("D", 1, weapons, chips));
    }
    FightSpec {
        catalog,
        seed: 0,
        fight_type,
        context: FightContext::Test,
        entities,
        redraw_start_order: false,
        fixed_map: None,
    }
}

// ---------------------------------------------------------------------------------------------
// The benchmark AI, twice: through the action functions, through the step API.
// ---------------------------------------------------------------------------------------------

const PRIMARY_WEAPON: i32 = 45;
const DAMAGE_CHIPS: [i32; 2] = [5, 18];
const CURE: i32 = 4;
const HELMET: i32 = 21;

fn nearest_enemy(fight: &Fight<'_>, me: EntityId) -> Option<EntityId> {
    let grid = fight.map.grid();
    let mine = grid.geometry(fight.entity(me).cell?);
    let team = fight.entity(me).team;
    fight
        .entities
        .iter()
        .filter(|e| e.team != team && e.is_alive())
        .filter_map(|e| {
            let g = grid.geometry(e.cell?);
            let (dx, dy) = (i32::from(g.x - mine.x), i32::from(g.y - mine.y));
            Some((dx * dx + dy * dy, e.id))
        })
        .min()
        .map(|(_, id)| id)
}

/// The benchmark AI; `step`: play through [`Fight::apply`].
struct Basic {
    step: bool,
}

impl Basic {
    fn set_weapon(&mut self, fight: &mut Fight<'_>, me: EntityId, weapon: i32) {
        if self.step {
            fight.apply(me, &Action::SetWeapon { weapon }, self);
        } else {
            fight.set_weapon(me, weapon);
        }
    }

    fn chip(
        &mut self,
        fight: &mut Fight<'_>,
        me: EntityId,
        chip: i32,
        cell: leekwars_engine::grid::CellId,
    ) -> bool {
        if self.step {
            fight
                .apply(me, &Action::UseChip { chip, cell }, self)
                .is_done()
        } else {
            fight.use_chip(me, chip, cell, self) > 0
        }
    }

    fn weapon(
        &mut self,
        fight: &mut Fight<'_>,
        me: EntityId,
        cell: leekwars_engine::grid::CellId,
    ) -> bool {
        if self.step {
            fight.apply(me, &Action::UseWeapon { cell }, self).is_done()
        } else {
            fight.use_weapon(me, cell, self) > 0
        }
    }

    fn walk(
        &mut self,
        fight: &mut Fight<'_>,
        me: EntityId,
        path: &[leekwars_engine::grid::CellId],
    ) {
        if self.step {
            let path: Path = path.iter().copied().collect();
            fight.apply(me, &Action::Move { path }, self);
        } else {
            fight.move_entity(me, path, self);
        }
    }
}

impl Controller for Basic {
    fn play_turn(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        let Some(enemy) = nearest_enemy(fight, me) else {
            return;
        };
        if fight.entity(me).weapon != Some(PRIMARY_WEAPON) {
            self.set_weapon(fight, me, PRIMARY_WEAPON);
        }
        let Some(own) = fight.entity(me).cell else {
            return;
        };
        if 2 * fight.entity(me).life < fight.entity(me).max_life {
            self.chip(fight, me, CURE, own);
        }
        self.chip(fight, me, HELMET, own);
        let mut moved = false;
        while fight.entity(me).is_alive() && fight.entity(enemy).is_alive() {
            let Some(target) = fight.entity(enemy).cell else {
                break;
            };
            if self.weapon(fight, me, target) {
                continue;
            }
            if DAMAGE_CHIPS
                .iter()
                .any(|&c| self.chip(fight, me, c, target))
            {
                continue;
            }
            let mp = fight.entity(me).mp();
            if moved || mp <= 0 {
                break;
            }
            moved = true;
            let Some(from) = fight.entity(me).cell else {
                break;
            };
            if let Some(path) = geometry::astar_path(&fight.map, from, &[target], &[]) {
                let steps = path.len().min(mp as usize);
                if steps > 0 {
                    self.walk(fight, me, &path[..steps]);
                }
            }
        }
        if self.step {
            assert_eq!(fight.apply(me, &Action::EndTurn, self), Applied::TurnEnded);
        }
    }
}

/// Plays a whole fight with the step driver: [`Fight::advance`] stops at every turn.
fn stepped<'c>(spec: &FightSpec<'c>, seed: i32, ctl: &mut dyn Controller) -> Fight<'c> {
    let mut fight = Fight::setup_seeded(spec, seed);
    fight.start();
    while let Some(entity) = fight.advance(&mut Passive, &mut |_, _| true) {
        ctl.play_turn(&mut fight, entity);
        // A controller that ended the turn itself leaves nothing; otherwise end it here.
        if fight.stepped_entity() == Some(entity) {
            fight.apply(entity, &Action::EndTurn, ctl);
        }
    }
    fight
}

#[test]
fn basic_ai_through_the_step_api_logs_the_same() {
    let catalog = catalog();
    let spec = basic_spec(&catalog);
    for seed in 1..=100 {
        let mut direct = Fight::setup_seeded(&spec, seed);
        direct.start();
        direct.run(&mut Basic { step: false });
        let mut via_apply = Fight::setup_seeded(&spec, seed);
        via_apply.start();
        via_apply.run(&mut Basic { step: true });
        assert_eq!(direct.log, via_apply.log, "seed {seed}: apply inside run");
        let driven = stepped(&spec, seed, &mut Basic { step: true });
        assert_eq!(direct.log, driven.log, "seed {seed}: stepped driver");
        assert_eq!(direct.rng, driven.rng, "seed {seed}");
    }
}

// ---------------------------------------------------------------------------------------------
// A random player over the legal actions, twice: through `apply`, through the functions.
// ---------------------------------------------------------------------------------------------

/// A small deterministic generator (SplitMix64).
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Picks legal actions at random (end of turn one time in six) and plays them through the
/// step API, or by calling the action functions directly (`direct`). Every legal action
/// must be accepted.
struct RandomLegal {
    rng: Mix,
    direct: bool,
    played: usize,
    kinds: [usize; 6],
}

impl RandomLegal {
    fn new(seed: u64, direct: bool) -> Self {
        RandomLegal {
            rng: Mix(seed),
            direct,
            played: 0,
            kinds: [0; 6],
        }
    }

    fn turn(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        let mut actions = Vec::new();
        for _ in 0..40 {
            actions.clear();
            fight.legal_actions(me, &mut actions);
            let Some(last) = actions.last() else { return };
            assert_eq!(*last, Action::EndTurn);
            if actions.len() == 1 || self.rng.next().is_multiple_of(6) {
                return;
            }
            let action = actions[(self.rng.next() % (actions.len() as u64 - 1)) as usize].clone();
            let kind = match &action {
                Action::Move { .. } => 0,
                Action::SetWeapon { .. } => 1,
                Action::UseWeapon { .. } => 2,
                Action::UseChip { .. } => 3,
                Action::Resurrect { .. } => 4,
                Action::EndTurn => 5,
            };
            self.kinds[kind] += 1;
            self.played += 1;
            if self.direct {
                let ok = match &action {
                    Action::Move { path } => fight.move_entity(me, path, self) > 0,
                    Action::SetWeapon { weapon } => fight.set_weapon(me, *weapon),
                    Action::UseWeapon { cell } => fight.use_weapon(me, *cell, self) > 0,
                    Action::UseChip { chip, cell } => fight.use_chip(me, *chip, *cell, self) > 0,
                    Action::Resurrect { chip, target, cell } => {
                        fight.resurrect(me, *target, *cell, *chip, self) > 0
                    }
                    Action::EndTurn => true,
                };
                assert!(ok, "legal action refused: {action:?}");
            } else {
                let r = fight.apply(me, &action, self);
                assert!(r.is_done(), "legal action refused: {action:?} → {r:?}");
            }
            if !fight.entity(me).is_alive() {
                return;
            }
        }
    }
}

impl Controller for RandomLegal {
    fn play_turn(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        self.turn(fight, me);
    }

    fn awaken(&mut self, fight: &mut Fight<'_>, plant: EntityId, _trigger: EntityId) {
        self.turn(fight, plant);
    }
}

#[test]
fn random_legal_play_matches_the_action_functions() {
    let catalog = catalog();
    let mut totals = [0usize; 6];
    for fight_type in [FightType::Solo, FightType::Farmer] {
        let spec = rich_spec(&catalog, fight_type);
        for seed in 1..=30 {
            let mut a = RandomLegal::new(seed as u64, false);
            let via_apply = stepped(&spec, seed, &mut a);
            let mut b = RandomLegal::new(seed as u64, true);
            let mut direct = Fight::setup_seeded(&spec, seed);
            direct.start();
            direct.run(&mut b);
            assert_eq!(a.played, b.played, "{fight_type:?} seed {seed}");
            assert_eq!(via_apply.log, direct.log, "{fight_type:?} seed {seed}");
            for (t, k) in totals.iter_mut().zip(a.kinds) {
                *t += k;
            }
        }
    }
    // Every kind of action was exercised.
    assert!(totals[..5].iter().all(|&n| n > 0), "{totals:?}");
}

#[test]
fn snapshots_replay_identically_without_log() {
    let catalog = catalog();
    let spec = rich_spec(&catalog, FightType::Farmer);
    for seed in 1..=12 {
        let mut fight = Fight::setup_seeded(&spec, seed);
        fight.start();
        let mut ctl = RandomLegal::new(7, false);
        // A few turns, then a snapshot: it and the original must play on identically.
        for _ in 0..6 {
            let Some(e) = fight.advance(&mut Passive, &mut |_, _| true) else {
                break;
            };
            ctl.turn(&mut fight, e);
            fight.apply(e, &Action::EndTurn, &mut ctl);
        }
        let mut copy = fight.snapshot();
        assert!(copy.log.is_empty() && !copy.log_enabled);
        let mut reused = Fight::new(&catalog, 0, FightType::Solo, FightContext::Test);
        reused.copy_from(&copy);
        let (mut c1, mut c2, mut c3) = (
            RandomLegal::new(11, false),
            RandomLegal::new(11, false),
            RandomLegal::new(11, false),
        );
        fight.run(&mut c1);
        copy.run(&mut c2);
        reused.run(&mut c3);
        for other in [&copy, &reused] {
            assert_eq!(fight.rng, other.rng, "seed {seed}");
            assert_eq!(fight.order.turn(), other.order.turn());
            for (x, y) in fight.entities.iter().zip(&other.entities) {
                assert_eq!((x.life, x.cell, x.used_tp), (y.life, y.cell, y.used_tp));
            }
            assert_eq!(fight.compute_winner(true), other.compute_winner(true));
        }
    }
}

/// A controller that, at each of its turns, searches on a snapshot (stepping across the
/// opponent's turn) before playing on the real fight: the real fight is unaffected.
struct Lookahead {
    inner: Basic,
}

impl Controller for Lookahead {
    fn play_turn(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        let mut sim = fight.snapshot();
        assert_eq!(sim.stepped_entity(), Some(me));
        let mut legal = Vec::new();
        sim.legal_actions_with(me, Legal::PRUNED, &mut legal);
        let mut probe = Basic { step: true };
        probe.play_turn(&mut sim, me);
        // The snapshot's turn ended: the next decision of `me` is a turn later.
        let next = sim.advance(&mut Basic { step: false }, &mut |f, e| {
            f.entity(e).team == f.entity(me).team
        });
        if let Some(e) = next {
            assert!(sim.order.turn() > fight.order.turn() || sim.finished || e != me);
        }
        self.inner.play_turn(fight, me);
    }
}

#[test]
fn searching_on_snapshots_leaves_the_fight_unchanged() {
    let catalog = catalog();
    let spec = basic_spec(&catalog);
    for seed in 1..=25 {
        let mut plain = Fight::setup_seeded(&spec, seed);
        plain.start();
        plain.run(&mut Basic { step: false });
        let mut searched = Fight::setup_seeded(&spec, seed);
        searched.start();
        searched.run(&mut Lookahead {
            inner: Basic { step: true },
        });
        assert_eq!(plain.log, searched.log, "seed {seed}");
    }
}

#[test]
fn legal_actions_are_ordered_and_pruning_keeps_a_subset() {
    let catalog = catalog();
    let spec = rich_spec(&catalog, FightType::Solo);
    let mut fight = Fight::setup_seeded(&spec, 3);
    fight.start();
    let e = fight
        .advance(&mut Passive, &mut |_, _| true)
        .expect("a turn");
    let (mut all, mut pruned) = (Vec::new(), Vec::new());
    fight.legal_actions(e, &mut all);
    fight.legal_actions_with(e, Legal::PRUNED, &mut pruned);
    assert!(pruned.len() <= all.len());
    assert!(pruned.iter().all(|a| all.contains(a)));
    let moves: Vec<_> = all.iter().filter_map(Action::destination).collect();
    assert!(moves.windows(2).all(|w| w[0] < w[1]));
    let mp = fight.entity(e).mp() as usize;
    for a in &all {
        if let Action::Move { path } = a {
            assert!(!path.is_empty() && path.len() <= mp);
        }
    }
    // Another entity cannot act now.
    let other = EntityId(1 - e.0);
    let mut none = Vec::new();
    fight.legal_actions(other, &mut none);
    assert!(none.is_empty());
    // The same call gives the same list.
    let mut again = Vec::new();
    fight.legal_actions(e, &mut again);
    assert_eq!(all, again);
}

#[test]
fn summons_count_as_item_uses() {
    // Upstream 0fb4fd6: summon (and resurrect) count their uses per turn, like `useChip`.
    let catalog = catalog();
    let spec = rich_spec(&catalog, FightType::Solo);
    let mut fight = Fight::setup_seeded(&spec, 1);
    fight.start();
    let me = fight
        .advance(&mut Passive, &mut |_, _| true)
        .expect("a turn");
    let summon = catalog
        .chips()
        .find(|c| c.has_effect(EffectType::Summon) && c.cost <= 12)
        .expect("a summon chip")
        .item;
    assert_eq!(fight.entity(me).uses(summon), 0);
    let cells: Vec<_> = fight.map.grid().cells().collect();
    let cast = cells
        .into_iter()
        .any(|cell| fight.use_chip(me, summon, cell, &mut Passive) > 0);
    assert!(cast, "the summon found a cell");
    assert_eq!(fight.entity(me).uses(summon), 1);
}
