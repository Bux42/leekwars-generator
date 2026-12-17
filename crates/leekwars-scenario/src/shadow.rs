//! Shadow play (D-042): an AI dropped into the states of a real fight.
//!
//! The record is replayed by the engine from its log ([`leekwars_replay::replay_observed`]).
//! Before every turn of a shadowed leek, the state is copied ([`Fight::snapshot`]) and our AI
//! plays that turn on the copy: its actions are kept next to the real turn's, and the copy is
//! dropped. Each shadowed leek has its own AI instance, which watches the whole fight and
//! hears every `say` of the real one, so its memory is the real fight's.
//!
//! Play-outs: from given turns, an instance that shadowed the player team up to there plays
//! the rest of the fight for that team, the bosses' mobs played by their model
//! ([`MobAis`], fresh at that turn: their cipher restarts). The players' summons from before
//! that turn have no AI in the play-out (they pass). PvP fights get no play-outs (the
//! opponents' AIs are unknown).

use std::collections::BTreeMap;

use leekwars_boss::{Boss, MobAis};
use leekwars_controller::api::{EntityInfo, FightInfo, TeamInfo};
use leekwars_data::{EntityType, FightType};
use leekwars_engine::catalog::Catalog;
use leekwars_engine::fight::Fight;
use leekwars_engine::map::EntityId;
use leekwars_engine::setup::FightSpec;
use leekwars_engine::turn::Controller;
use leekwars_fightlog::{Action, FightRecord};
use leekwars_ls::{AiPlugins, AiSource, AttachedAis, EntitySetup, FightSetup};
use leekwars_replay::Observer;

use crate::position::{Position, position};
use serde::{Deserialize, Serialize};

/// What to shadow.
pub struct ShadowOptions<'a> {
    /// Our AI.
    pub ai: AiSource,
    /// Compiled plugins (the AI runs from one when it is there).
    pub plugins: Option<&'a AiPlugins>,
    /// Run the AI with the JIT.
    pub jit: bool,
    /// Turns to play out from (boss fights only).
    pub playouts: Vec<i32>,
    /// Fight entity ids to shadow (default: every leek, both sides).
    pub entities: Option<Vec<i32>>,
    /// Measure positions ([`Position`]: start, real end, our end).
    pub positions: bool,
}

/// One turn: what the leek did, and what our AI did in the same state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowTurn {
    /// Turn number.
    pub turn: i32,
    /// Fight entity id.
    pub entity: i32,
    /// The real turn's actions (after its start, before its end).
    pub real: Vec<Action>,
    /// Ours on the copy.
    pub ours: Vec<Action>,
    /// Its position at the start of the turn (with [`ShadowOptions::positions`]).
    #[serde(default)]
    pub start: Option<Position>,
    /// At the end of the real turn.
    #[serde(default)]
    pub real_end: Option<Position>,
    /// At the end of ours.
    #[serde(default)]
    pub ours_end: Option<Position>,
    /// Life the real leek lost from the end of this turn to the start of its next one (all
    /// it had if it died meanwhile; none if the fight ended first).
    #[serde(default)]
    pub taken_after: Option<i32>,
}

/// A play-out: our AI playing the rest of the fight for the player team.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayOut {
    /// Turn it started at.
    pub from_turn: i32,
    /// Winner, numbered as records are (1, 2; 0 draw).
    pub winner: i32,
    /// Last turn.
    pub turns: i32,
}

/// The shadow of a fight.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowResult {
    /// Fight id.
    pub fight: u64,
    /// The real winner (record numbering).
    pub real_winner: i32,
    /// Shadowed turns, in order.
    pub turns: Vec<ShadowTurn>,
    /// Play-outs.
    pub playouts: Vec<PlayOut>,
    /// Where the replay left the log, if it did (turns up to there are valid).
    pub divergence: Option<String>,
}

/// The boss of a boss record, from its entities' names.
fn boss_of(record: &FightRecord) -> Option<Boss> {
    if record.fight_type != FightType::Boss {
        return None;
    }
    let has = |n: &str| record.data.leeks.iter().any(|e| e.name == n);
    if has("evil_pumpkin") && has("fennel_king") {
        Some(Boss::FennelPumpkin)
    } else if has("evil_pumpkin") {
        Some(Boss::EvilPumpkin)
    } else if has("fennel_king") {
        Some(Boss::FennelKing)
    } else if has("nasu_samurai") {
        Some(Boss::NasuSamurai)
    } else {
        None
    }
}

/// A setup for the record's fight with `ai` on the entities `with_ai` plays.
fn setup<'c>(
    record: &FightRecord,
    spec: &FightSpec<'c>,
    ai: &AiSource,
    with_ai: &dyn Fn(usize) -> bool,
    jit: bool,
) -> FightSetup<'c> {
    let farmer_name = |farmer: i64| {
        record
            .farmers1
            .iter()
            .chain(record.farmers2.iter())
            .find(|f| f.id == farmer)
            .map(|f| f.name.clone())
    };
    let leek_id = |name: &str| {
        record
            .leeks1
            .iter()
            .chain(&record.leeks2)
            .find(|l| l.name == name)
            .map_or(0, |l| l.id)
    };
    let entities: Vec<EntitySetup> = spec
        .entities
        .iter()
        .enumerate()
        .map(|(i, e)| EntitySetup {
            ai: with_ai(i).then(|| ai.clone()),
            ai_owner: e.farmer,
            registers: None,
            leek_id: leek_id(&e.name),
        })
        .collect();
    let infos = spec
        .entities
        .iter()
        .map(|e| EntityInfo {
            ai_name: Some("shadow".to_owned()),
            ai_path: None,
            ai_id: 0,
            ai_owner: e.farmer,
            farmer_name: farmer_name(e.farmer),
            farmer_country: None,
            skin: 0,
        })
        .collect();
    FightSetup {
        spec: spec.clone(),
        info: FightInfo {
            fight_id: record.id as i64,
            boss: boss_of(record).map_or(0, i64::from),
            batch: false,
            anonymous: false,
            loadouts: true,
            teams: vec![
                TeamInfo {
                    id: 0,
                    name: record.team1_name.clone(),
                    composition: None,
                },
                TeamInfo {
                    id: 0,
                    name: record.team2_name.clone(),
                    composition: None,
                },
            ],
            entities: infos,
            winner: -1,
        },
        entities,
        max_turns: 64,
        draw_check_life: false,
        jit,
    }
}

/// The turn in progress.
struct Current {
    entity: EntityId,
    log_start: usize,
    ours: Vec<Action>,
    start: Option<Position>,
    ours_end: Option<Position>,
}

/// A play-out waiting for its turn.
struct Pending {
    from_turn: i32,
    ais: Option<AttachedAis>,
}

struct Shadower<'a, 'c> {
    record: &'a FightRecord,
    spec: FightSpec<'c>,
    opts: &'a ShadowOptions<'a>,
    boss: Option<Boss>,
    /// Per shadowed entity, its own instance.
    single: BTreeMap<EntityId, AttachedAis>,
    playouts: Vec<Pending>,
    started: bool,
    /// The turn in progress: entity, log length at its start, our actions.
    current: Option<Current>,
    /// Shadowed turns waiting for their leek's next turn: entity, row, life at the end.
    pending: Vec<(EntityId, usize, i32)>,
    turns: Vec<ShadowTurn>,
    results: Vec<PlayOut>,
}

impl<'a, 'c> Shadower<'a, 'c> {
    fn shadowed(&self, fight: &Fight<'_>, id: EntityId) -> bool {
        let e = fight.entity(id);
        if e.summon || e.kind != EntityType::Leek {
            return false;
        }
        match &self.opts.entities {
            Some(list) => list.contains(&i32::from(id.0)),
            None => true,
        }
    }

    /// Instances are made at the first turn, so they hear the whole fight.
    fn start(&mut self, fight: &Fight<'_>) {
        self.started = true;
        let n = fight.entities.len().min(self.spec.entities.len());
        for i in 0..n {
            let id = EntityId(i as u16);
            if !self.shadowed(fight, id) {
                continue;
            }
            let s = setup(
                self.record,
                &self.spec,
                &self.opts.ai,
                &|j| j == i,
                self.opts.jit,
            );
            self.single
                .insert(id, AttachedAis::new(&s, fight, self.opts.plugins));
        }
        if self.boss.is_some() {
            // The player team: the leeks' engine team.
            let players = self
                .spec
                .entities
                .iter()
                .find(|e| e.kind == EntityType::Leek)
                .map(|e| e.team);
            let spec = &self.spec;
            let with_ai = |j: usize| {
                spec.entities
                    .get(j)
                    .is_some_and(|e| e.kind == EntityType::Leek && Some(e.team) == players)
            };
            for &t in &self.opts.playouts {
                let s = setup(
                    self.record,
                    &self.spec,
                    &self.opts.ai,
                    &with_ai,
                    self.opts.jit,
                );
                self.playouts.push(Pending {
                    from_turn: t,
                    ais: Some(AttachedAis::new(&s, fight, self.opts.plugins)),
                });
            }
        }
    }

    /// Plays `entity`'s turn with `ais` on a copy of `fight`: the copy's actions, and
    /// `entity`'s position at the end when `measure`.
    fn shadow_turn(
        ais: &mut AttachedAis,
        fight: &Fight<'_>,
        entity: EntityId,
        measure: bool,
    ) -> (Vec<Action>, Option<Position>) {
        let branch = ais.branch(fight);
        let mut copy = fight.snapshot();
        copy.log_enabled = true;
        ais.play_turn(&mut copy, entity);
        ais.end_branch(branch, entity);
        let end = measure.then(|| position(&copy, entity));
        (copy.log, end)
    }
}

impl Observer for Shadower<'_, '_> {
    fn restart(&mut self) {
        self.single.clear();
        self.playouts.clear();
        self.started = false;
        self.current = None;
        self.pending.clear();
        self.turns.clear();
        self.results.clear();
    }

    fn before_turn(&mut self, fight: &Fight<'_>, entity: EntityId) {
        if !self.started {
            self.start(fight);
        }
        // What the shadowed leeks lost since their last turn.
        let turns = &mut self.turns;
        self.pending.retain(|&(id, row, end_life)| {
            let e = fight.entity(id);
            if !e.is_alive() {
                turns[row].taken_after = Some(end_life);
            } else if id == entity {
                turns[row].taken_after = Some(end_life - e.life);
            } else {
                return true;
            }
            false
        });
        let turn = fight.order.turn();
        // Play-outs due: from this state to the end.
        if let Some(boss) = self.boss {
            for p in &mut self.playouts {
                if turn < p.from_turn {
                    continue;
                }
                let Some(ais) = p.ais.take() else { continue };
                let mut mobs = MobAis::new(boss, &self.spec.entities, self.spec.seed ^ turn);
                let mut ais = ais;
                let mut copy = fight.snapshot();
                copy.log_enabled = true;
                ais.run(&mut copy, Some(&mut mobs));
                let winner = copy.compute_winner(false);
                self.results.push(PlayOut {
                    from_turn: p.from_turn,
                    winner: if winner >= 0 { winner + 1 } else { 0 },
                    turns: copy.order.turn().min(copy.max_turns),
                });
            }
        }
        // Play-out instances shadow every player leek until their turn comes (whatever
        // `entities` picks: their memory is the whole team's).
        if !fight.entity(entity).summon {
            for p in &mut self.playouts {
                if let Some(ais) = &mut p.ais
                    && ais.plays(entity)
                {
                    Shadower::shadow_turn(ais, fight, entity, false);
                }
            }
        }
        let log_start = fight.log.len();
        let measure = self.opts.positions;
        let (ours, ours_end, start) = match self.single.get_mut(&entity) {
            Some(ais) => {
                let (ours, end) = Shadower::shadow_turn(ais, fight, entity, measure);
                (ours, end, measure.then(|| position(fight, entity)))
            }
            None => (Vec::new(), None, None),
        };
        self.current = Some(Current {
            entity,
            log_start,
            ours,
            start,
            ours_end,
        });
    }

    fn after_turn(&mut self, fight: &Fight<'_>, entity: EntityId) {
        let Some(current) = self.current.take() else {
            return;
        };
        if current.entity != entity {
            return;
        }
        let real = fight
            .log
            .get(current.log_start..)
            .unwrap_or_default()
            .to_vec();
        // Every instance hears what was said (but the author's own: our AI did not say it).
        for action in &real {
            if let Action::Say { message } = action {
                for (id, ais) in &mut self.single {
                    if *id != entity {
                        ais.hear(fight, entity, message);
                    }
                }
                for p in &mut self.playouts {
                    if let Some(ais) = &mut p.ais {
                        ais.hear(fight, entity, message);
                    }
                }
            }
        }
        if self.single.contains_key(&entity) {
            let real_end = self.opts.positions.then(|| position(fight, entity));
            if fight.entity(entity).is_alive() {
                self.pending
                    .push((entity, self.turns.len(), fight.entity(entity).life));
            }
            self.turns.push(ShadowTurn {
                turn: fight.order.turn(),
                entity: i32::from(entity.0),
                real,
                ours: current.ours,
                start: current.start,
                real_end,
                ours_end: current.ours_end,
                taken_after: None,
            });
        }
    }
}

/// Shadows a record (see the module docs).
pub fn shadow(record: &FightRecord, catalog: &Catalog, opts: &ShadowOptions<'_>) -> ShadowResult {
    let spec = match leekwars_replay::fight_spec(record, catalog, false) {
        Ok(s) => s,
        Err(e) => {
            return ShadowResult {
                fight: record.id,
                real_winner: record.winner,
                turns: Vec::new(),
                playouts: Vec::new(),
                divergence: Some(e.to_string()),
            };
        }
    };
    let mut shadower = Shadower {
        record,
        spec,
        opts,
        boss: boss_of(record),
        single: BTreeMap::new(),
        playouts: Vec::new(),
        started: false,
        current: None,
        pending: Vec::new(),
        turns: Vec::new(),
        results: Vec::new(),
    };
    let outcome = leekwars_replay::replay_observed(record, catalog, &mut shadower);
    ShadowResult {
        fight: record.id,
        real_winner: record.winner,
        turns: shadower.turns,
        playouts: shadower.results,
        divergence: outcome.err().map(|d| d.to_string()),
    }
}
