//! A whole fight with LeekScript AIs (AIs spec §2–§7).

use std::collections::BTreeMap;
use std::rc::Rc;

use leekscript_runtime::{RuntimeError, Value};
use leekscript_vm::{Ai, AiOptions, Backend, HostVm, TurnOutcome};
use leekwars_controller::FightInfo;
use leekwars_controller::api::{Mailbox, Phase, Registers, SayInbox, codes};
use leekwars_engine::entity::Entity;
use leekwars_engine::fight::Fight;
use leekwars_engine::map::EntityId;
use leekwars_engine::setup::FightSpec;
use leekwars_engine::stat::FightStat;
use leekwars_engine::turn::Controller;
use leekwars_fightlog::Action;
use serde_json::{Value as Json, json};

use crate::compile::{AiSource, CompiledAi, compile};
use crate::host::{ENTITY_DIED, LsHost};
use crate::logs::{FarmerLogs, LogLine, kinds};
use crate::plugin::AiPlugins;
use crate::profile::{AiProfile, RunKind};

/// A starting entity's controller data.
#[derive(Clone, Debug, Default)]
pub struct EntitySetup {
    /// Its AI (`None`: no AI equipped).
    pub ai: Option<AiSource>,
    /// Owner of the AI files (the farmer whose files it runs).
    pub ai_owner: i64,
    /// Stored registers (`None`: the leek has none).
    pub registers: Option<Vec<(String, String)>>,
    /// The leek's real id (registers are saved under it).
    pub leek_id: i64,
}

/// Everything a fight with LeekScript AIs needs.
pub struct FightSetup<'c> {
    /// The engine's fight.
    pub spec: FightSpec<'c>,
    /// Host data for the identity and information functions.
    pub info: FightInfo,
    /// Per starting entity (fid order).
    pub entities: Vec<EntitySetup>,
    /// Turn limit.
    pub max_turns: i32,
    /// Life tie-break for draws.
    pub draw_check_life: bool,
    /// Run the AIs with the JIT (`leekscript-jit`) instead of the interpreter: same
    /// results, operations and logs. Compiled programs and their native code are then cached
    /// per thread across fights. On wasm32 (no native code generation) the interpreter runs.
    pub jit: bool,
}

/// What a fight produced.
#[derive(Clone, Debug, Default)]
pub struct FightOutput {
    /// The fight log.
    pub actions: Vec<Action>,
    /// Farmer-log entries by writer fid: `[action index, type, …]`.
    pub ai_logs: BTreeMap<i32, Vec<LogLine>>,
    /// Every AI run: `[turn, fid, operations]`.
    pub turn_ops: Vec<[i64; 3]>,
    /// Registers saved at the end, by leek id.
    pub registers: BTreeMap<i64, Vec<(String, String)>>,
    /// Engine team of the winner, −1 draw, −2 chest-hunt survivors.
    pub winner: i32,
    /// Last turn announced.
    pub duration: i32,
    /// Every entity at the end of the fight, by fid: the starting entities, then the
    /// summons in creation order.
    pub entities: Vec<Entity>,
}

/// One starting entity's AI object.
pub(crate) struct Slot {
    /// The instance (taken out while it runs).
    pub ai: Option<Ai>,
    /// Compiled and not disabled.
    pub valid: bool,
    /// Operation limit per execution.
    pub budget: i64,
    /// "Self" of this AI object.
    pub me: EntityId,
    /// The plant trigger while an awakening runs on it.
    pub trigger: Option<EntityId>,
    /// The phase it runs in.
    pub phase: Phase,
    /// A `beforeFight()` hook ran: turn 1 continues its counter.
    pub hook_ran: bool,
}

/// The controller's state for a fight.
pub(crate) struct State {
    pub info: Rc<FightInfo>,
    /// AI objects by starting fid (`None`: no AI equipped).
    pub slots: Vec<Option<Slot>>,
    /// Summons' closures, by fid.
    pub summon_fns: Vec<Option<Value>>,
    /// The closure of the summon being created (attached as soon as it exists).
    pub pending_summon: Option<Value>,
    /// Heard `say`s.
    pub says: SayInbox,
    /// Team messages.
    pub mail: Mailbox<Value>,
    /// Registers by leek fid (loaded lazily).
    pub registers: Vec<Option<Registers>>,
    /// Stored registers, by leek fid.
    pub stored: Vec<Option<Vec<(String, String)>>>,
    /// Farmer logs.
    pub logs: FarmerLogs,
    /// AI runs.
    pub turn_ops: Vec<[i64; 3]>,
    /// AI objects executing, innermost last.
    pub running: Vec<usize>,
    /// Notifications sent, by farmer.
    pub notifications: BTreeMap<i64, u32>,
    /// Operation profiles of the profiled AIs, by starting fid.
    pub profiles: Vec<Option<AiProfile>>,
}

impl State {
    /// A placeholder while the state is lent to a controller.
    fn empty() -> State {
        State {
            info: Rc::new(FightInfo::default()),
            slots: Vec::new(),
            summon_fns: Vec::new(),
            pending_summon: None,
            says: SayInbox::default(),
            mail: Mailbox::default(),
            registers: Vec::new(),
            stored: Vec::new(),
            logs: FarmerLogs::default(),
            turn_ops: Vec::new(),
            running: Vec::new(),
            notifications: BTreeMap::new(),
            profiles: Vec::new(),
        }
    }

    /// The registers of a leek (loaded on first use; `create`: a missing set becomes a new
    /// empty one).
    pub fn registers(&mut self, leek: usize, create: bool) -> Option<&mut Registers> {
        if self.registers.len() <= leek {
            self.registers.resize_with(leek + 1, || None);
        }
        if self.registers[leek].is_none() {
            match self.stored.get(leek).cloned().flatten() {
                Some(pairs) => self.registers[leek] = Some(Registers::from_pairs(pairs)),
                None if create => {
                    let mut r = Registers::default();
                    r.dirty = true;
                    self.registers[leek] = Some(r);
                }
                None => {}
            }
        }
        self.registers[leek].as_mut()
    }

    /// The closure attached to a summon.
    pub fn summon_fn(&self, summon: EntityId) -> Option<Value> {
        self.summon_fns
            .get(usize::from(summon.0))
            .cloned()
            .flatten()
    }

    /// Attaches the pending closure to a new summon.
    pub fn attach(&mut self, summon: EntityId) {
        if let Some(f) = self.pending_summon.take() {
            let i = usize::from(summon.0);
            if self.summon_fns.len() <= i {
                self.summon_fns.resize_with(i + 1, || None);
            }
            self.summon_fns[i] = Some(f);
        }
    }

    /// Records the run the AI object of starting entity `owner` just finished, when it is
    /// profiled.
    pub fn profile_run(
        &mut self,
        owner: usize,
        ai: &mut Ai,
        turn: i32,
        kind: RunKind,
        entity: EntityId,
    ) {
        if let Some(Some(p)) = self.profiles.get_mut(owner) {
            p.add_run(ai, turn, kind, usize::from(entity.0));
        }
    }

    /// Ends an execution of `entity`: its heard says and messages are emptied.
    pub fn end_execution(&mut self, entity: EntityId) {
        self.says.clear(usize::from(entity.0));
        self.mail.clear(usize::from(entity.0));
    }
}

/// The SplitMix64 finaliser seeding an AI's generator (turns spec §8.4).
pub fn ai_seed(fight_seed: i32, fid: u16) -> i64 {
    let mut z = (i64::from(fight_seed) as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(u64::from(fid));
    z ^= z >> 30;
    z = z.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^= z >> 27;
    z = z.wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    z as i64
}

fn fid(id: EntityId) -> i32 {
    i32::from(id.0)
}

/// The fight log's last index (0 when empty).
pub(crate) fn last_action(fight: &Fight<'_>) -> usize {
    fight.log.len().saturating_sub(1)
}

/// Writes the end-of-execution report of a fatal error: `[1002, entity]` and the farmer-log
/// entries, each charged `U(10 000)` to `counter`. Returns false for a silent stop.
pub(crate) fn report_error(
    fight: &mut Fight<'_>,
    st: &mut State,
    writer: i32,
    entity: EntityId,
    error: &RuntimeError,
    trace: &str,
    counter: &mut i64,
) -> bool {
    if is_entity_died(error) {
        return false;
    }
    fight.ai_error(entity);
    let at = last_action(fight);
    if let Some(w) = &error.warning {
        st.logs
            .console(writer, at, kinds::WARNING, w.clone(), -1, "", 0);
    }
    let params: Vec<Json> = if error.params.is_empty() {
        vec![Json::Null]
    } else {
        error.params.iter().map(|p| json!(p)).collect()
    };
    st.logs.system(
        writer,
        at,
        kinds::SERROR,
        trace,
        i64::from(error.code.ordinal()),
        Some(params),
    );
    *counter += 10_000;
    if error.code == leekscript_runtime::ErrorCode::TooMuchOperations {
        st.logs.system(
            writer,
            at,
            kinds::SSTANDARD,
            "",
            i64::from(codes::HELP_PAGE_LINK),
            Some(vec![json!("too_much_ops")]),
        );
        *counter += 10_000;
    }
    if error.code == leekscript_runtime::ErrorCode::OutOfMemory
        && let Some(Some(slot)) = st.slots.get_mut(writer as usize)
    {
        slot.valid = false;
    }
    true
}

/// Whether an error is the silent stop after self died during its own action.
pub(crate) fn is_entity_died(e: &RuntimeError) -> bool {
    e.code == leekscript_runtime::ErrorCode::UnknownError
        && e.params.first().map(String::as_str) == Some(ENTITY_DIED)
}

/// Appends the language log entries of a run to the writer's farmer log.
pub(crate) fn drain(st: &mut State, writer: i32, at: usize, out: &mut TurnOutcome) {
    for e in std::mem::take(&mut out.logs) {
        st.logs.language(writer, at, e);
    }
}

/// Native (Rust) AIs playing some starting entities of a fight with LeekScript AIs, with
/// their summons and plants ([`run_fight_with_natives`]).
pub trait NativeAis {
    /// Whether the starting entity `entity` is played natively (its summons follow it).
    fn plays(&self, entity: EntityId) -> bool;

    /// Plays the turn of `entity`: a native starting entity or one of its summons. Returns
    /// the cost recorded as the run's operations in [`FightOutput::turn_ops`] (for instance
    /// the time spent, in microseconds).
    fn play_turn(&mut self, fight: &mut Fight<'_>, entity: EntityId) -> i64;

    /// Plays the AI of an awakening plant of a native entity woken by `trigger`; returns its
    /// cost as for [`NativeAis::play_turn`].
    fn awaken(&mut self, fight: &mut Fight<'_>, plant: EntityId, trigger: EntityId) -> i64 {
        let _ = (fight, plant, trigger);
        0
    }

    /// The `say`s the native AIs made since the last call (author, logged text), delivered
    /// after each native run to every living entity but the author, as a LeekScript `say` is
    /// (`listen`). Natives that never speak to the LeekScript AIs keep the default (none).
    fn take_says(&mut self) -> Vec<(EntityId, String)> {
        Vec::new()
    }
}

/// The engine controller: plays the AI step of each turn.
pub(crate) struct LsController<'n> {
    pub st: State,
    /// Native AIs and the number of starting entities.
    pub natives: Option<(&'n mut dyn NativeAis, usize)>,
}

impl LsController<'_> {
    /// The native AIs playing `entity` (a starting entity, or a summon of one, followed up
    /// its summoners).
    fn native(&mut self, fight: &Fight<'_>, entity: EntityId) -> Option<&mut dyn NativeAis> {
        let (natives, starting) = self.natives.as_mut()?;
        let mut root = entity;
        for _ in 0..fight.entities.len() {
            if usize::from(root.0) < *starting {
                return if natives.plays(root) {
                    Some(&mut **natives)
                } else {
                    None
                };
            }
            root = fight.entity(root).owner?;
        }
        None
    }

    /// A native run: recorded like an AI run, with the cost the native AIs report.
    fn native_run(
        &mut self,
        fight: &mut Fight<'_>,
        entity: EntityId,
        trigger: Option<EntityId>,
    ) -> bool {
        let turn = fight.order.turn();
        let Some(natives) = self.native(fight, entity) else {
            return false;
        };
        let cost = match trigger {
            None => natives.play_turn(fight, entity),
            Some(t) => natives.awaken(fight, entity, t),
        };
        let says = natives.take_says();
        self.st.end_execution(entity);
        for (author, text) in says {
            let receivers: Vec<usize> = (0..fight.entities.len())
                .filter(|&i| i != usize::from(author.0) && fight.entities[i].is_alive())
                .collect();
            self.st.says.deliver(i32::from(author.0), &text, receivers);
        }
        self.st
            .turn_ops
            .push([i64::from(turn), i64::from(fid(entity)), cost]);
        true
    }
}

impl LsController<'_> {
    /// Runs a starting entity's own turn.
    fn own_turn(&mut self, fight: &mut Fight<'_>, entity: EntityId) {
        let i = usize::from(entity.0);
        let turn = fight.order.turn();
        let Some(Some(slot)) = self.st.slots.get_mut(i) else {
            return;
        };
        if !slot.valid {
            if turn == 1 {
                let at = last_action(fight);
                self.st.logs.system_plain(
                    fid(entity),
                    at,
                    kinds::SERROR,
                    i64::from(codes::INVALID_AI),
                    Some(vec!["Invalid AI".to_owned()]),
                );
            }
            fight.ai_error(entity);
            return;
        }
        let Some(mut ai) = slot.ai.take() else { return };
        slot.me = entity;
        slot.trigger = None;
        slot.phase = Phase::Turn;
        let budget = slot.budget;
        let continue_counter = std::mem::take(&mut slot.hook_ran) && turn == 1;
        self.st.running.push(i);
        let mut out = {
            let mut host = LsHost {
                fight: &mut *fight,
                st: &mut self.st,
            };
            if continue_counter {
                ai.ctx_mut().ops.set_limit(budget);
                ai.run_main(&mut host)
            } else {
                ai.run_turn(&mut host, budget)
            }
        };
        self.st.running.pop();
        self.st.profile_run(i, &mut ai, turn, RunKind::Turn, entity);
        drain(&mut self.st, fid(entity), last_action(fight), &mut out);
        if let Some(e) = &out.error {
            let mut extra = 0;
            let trace = out.trace.clone().unwrap_or_default();
            report_error(
                fight,
                &mut self.st,
                fid(entity),
                entity,
                e,
                &trace,
                &mut extra,
            );
            ai.ctx_mut().ops.charge_unchecked(extra);
        }
        self.st.end_execution(entity);
        self.st.turn_ops.push([
            i64::from(turn),
            i64::from(fid(entity)),
            ai.ctx().ops.operations(),
        ]);
        if let Some(Some(slot)) = self.st.slots.get_mut(i) {
            slot.ai = Some(ai);
        }
    }

    /// Runs a summon's turn: its closure on its summoner's AI object.
    fn summon_turn(&mut self, fight: &mut Fight<'_>, summon: EntityId) {
        let turn = fight.order.turn();
        let Some(owner) = fight.entity(summon).owner else {
            return;
        };
        let oi = usize::from(owner.0);
        let mut counter = 0i64;
        if let Some(f) = self.st.summon_fn(summon)
            && let Some(Some(slot)) = self.st.slots.get_mut(oi)
            && let Some(mut ai) = slot.ai.take()
        {
            let previous = (slot.me, slot.trigger, slot.phase);
            slot.me = summon;
            slot.trigger = None;
            slot.phase = Phase::Turn;
            let n = ai.param_count(&f).unwrap_or(0);
            let args = vec![Value::Null; n];
            self.st.running.push(oi);
            let mut out = {
                let mut host = LsHost {
                    fight: &mut *fight,
                    st: &mut self.st,
                };
                ai.call(&mut host, &f, &args)
            };
            self.st.running.pop();
            self.st
                .profile_run(oi, &mut ai, turn, RunKind::Summon, summon);
            drain(&mut self.st, fid(owner), last_action(fight), &mut out);
            if let Some(e) = &out.error {
                let trace = out.trace.clone().unwrap_or_default();
                report_error(
                    fight,
                    &mut self.st,
                    fid(owner),
                    summon,
                    e,
                    &trace,
                    &mut counter,
                );
            }
            if let Some(Some(slot)) = self.st.slots.get_mut(oi) {
                (slot.me, slot.trigger, slot.phase) = previous;
                slot.ai = Some(ai);
            }
        }
        self.st.end_execution(summon);
        self.st
            .turn_ops
            .push([i64::from(turn), i64::from(fid(summon)), counter]);
    }
}

impl Controller for LsController<'_> {
    fn play_turn(&mut self, fight: &mut Fight<'_>, entity: EntityId) {
        if self.native_run(fight, entity, None) {
            return;
        }
        if fight.entity(entity).summon {
            self.summon_turn(fight, entity);
        } else {
            self.own_turn(fight, entity);
        }
    }

    fn awaken(&mut self, fight: &mut Fight<'_>, plant: EntityId, trigger: EntityId) {
        if self.native_run(fight, plant, Some(trigger)) {
            return;
        }
        awaken(fight, &mut self.st, plant, trigger, None);
    }
}

/// A plant awakening (AIs spec §5.3): the plant's closure on its summoner's AI object, with a
/// fresh counter billed to the summoner afterwards. `running`: the AI executing now, when the
/// awakening happens inside one of its actions.
pub(crate) fn awaken(
    fight: &mut Fight<'_>,
    st: &mut State,
    plant: EntityId,
    trigger: EntityId,
    running: Option<(&mut dyn HostVm, usize)>,
) {
    let turn = fight.order.turn();
    let Some(owner) = fight.entity(plant).owner else {
        return;
    };
    st.attach_if_new(plant);
    let oi = usize::from(owner.0);
    let mut counter = 0i64;
    let f = st.summon_fn(plant);
    let has_slot = matches!(st.slots.get(oi), Some(Some(_)));
    // Oracle: the path searches of an awakening are the plant's own, not counted in the
    // searched cells a move in progress bills (fight functions §7.7).
    let searched = fight.searched_cells;
    if let (Some(f), true) = (f, has_slot) {
        let previous = {
            let slot = st.slots[oi].as_mut().expect("slot");
            let p = (slot.me, slot.trigger, slot.phase);
            slot.me = plant;
            slot.trigger = Some(trigger);
            slot.phase = Phase::Turn;
            p
        };
        match running {
            Some((vm, top)) if top == oi => {
                let n = vm.param_count(&f).unwrap_or(0);
                let mut args = vec![Value::Null; n];
                if n > 0 {
                    args[0] = Value::Int(i64::from(fid(trigger)));
                }
                let saved = vm.ctx().ops.operations();
                vm.ctx().ops.reset();
                let r = {
                    let mut host = LsHost {
                        fight: &mut *fight,
                        st: &mut *st,
                    };
                    vm.call(&mut host, &f, &args)
                };
                let spent = vm.ctx().ops.operations();
                vm.ctx().ops.reset();
                vm.ctx()
                    .charge_unchecked((saved + spent).min(i64::from(i32::MAX)));
                let at = last_action(fight);
                for e in std::mem::take(&mut vm.ctx().log.entries) {
                    st.logs.language(fid(owner), at, e);
                }
                if let Err(e) = r {
                    let trace = vm.take_error_trace().unwrap_or_default();
                    report_error(fight, st, fid(owner), plant, &e, &trace, &mut counter);
                }
            }
            _ => {
                let taken = st.slots[oi].as_mut().and_then(|s| s.ai.take());
                if let Some(mut ai) = taken {
                    let n = ai.param_count(&f).unwrap_or(0);
                    let mut args = vec![Value::Null; n];
                    if n > 0 {
                        args[0] = Value::Int(i64::from(fid(trigger)));
                    }
                    let saved = ai.ctx().ops.operations();
                    ai.ctx_mut().ops.reset();
                    st.running.push(oi);
                    let mut out = {
                        let mut host = LsHost {
                            fight: &mut *fight,
                            st: &mut *st,
                        };
                        ai.call(&mut host, &f, &args)
                    };
                    st.running.pop();
                    st.profile_run(oi, &mut ai, turn, RunKind::Awakening, plant);
                    let spent = ai.ctx().ops.operations();
                    ai.ctx_mut().ops.reset();
                    ai.ctx_mut()
                        .charge_unchecked((saved + spent).min(i64::from(i32::MAX)));
                    drain(st, fid(owner), last_action(fight), &mut out);
                    if let Some(e) = &out.error {
                        let trace = out.trace.clone().unwrap_or_default();
                        report_error(fight, st, fid(owner), plant, e, &trace, &mut counter);
                    }
                    if let Some(slot) = st.slots[oi].as_mut() {
                        slot.ai = Some(ai);
                    }
                }
            }
        }
        if let Some(slot) = st.slots[oi].as_mut() {
            (slot.me, slot.trigger, slot.phase) = previous;
        }
    }
    fight.searched_cells = searched;
    st.end_execution(plant);
    st.turn_ops
        .push([i64::from(turn), i64::from(fid(plant)), counter]);
}

impl State {
    /// A plant woken while its `summon` call is still running: attach the pending closure.
    fn attach_if_new(&mut self, plant: EntityId) {
        if self.summon_fn(plant).is_none() && self.pending_summon.is_some() {
            self.attach(plant);
        }
    }
}

/// Runs a hook (`beforeFight` / `afterFight`) of a starting entity, if its AI defines it with
/// no parameter.
fn run_hook(fight: &mut Fight<'_>, st: &mut State, entity: EntityId, name: &str, extra: i64) {
    let i = usize::from(entity.0);
    let Some(Some(slot)) = st.slots.get_mut(i) else {
        return;
    };
    if !slot.valid {
        return;
    }
    let Some(mut ai) = slot.ai.take() else { return };
    let hook = ai.function(name).filter(|f| ai.param_count(f) == Some(0));
    let Some(hook) = hook else {
        slot.ai = Some(ai);
        return;
    };
    slot.me = entity;
    slot.trigger = None;
    slot.phase = if name == "beforeFight" {
        Phase::BeforeFight
    } else {
        Phase::AfterFight
    };
    slot.hook_ran = name == "beforeFight";
    let budget = slot.budget;
    ai.ctx_mut().ops.reset();
    ai.ctx_mut().ops.set_limit(budget.saturating_add(extra));
    st.running.push(i);
    let mut out = {
        let mut host = LsHost {
            fight: &mut *fight,
            st: &mut *st,
        };
        ai.call(&mut host, &hook, &[])
    };
    st.running.pop();
    let kind = if name == "beforeFight" {
        RunKind::BeforeFight
    } else {
        RunKind::AfterFight
    };
    st.profile_run(i, &mut ai, fight.order.turn(), kind, entity);
    drain(st, fid(entity), last_action(fight), &mut out);
    if let Some(e) = &out.error {
        let mut extra = 0;
        let trace = out.trace.clone().unwrap_or_default();
        report_error(fight, st, fid(entity), entity, e, &trace, &mut extra);
        ai.ctx_mut().ops.charge_unchecked(extra);
    }
    st.end_execution(entity);
    if let Some(Some(slot)) = st.slots.get_mut(i) {
        slot.phase = Phase::Turn;
        slot.ai = Some(ai);
    }
}

/// Per-thread cache of the AIs compiled for the JIT (program and native code), by source.
type JitCache = Vec<(AiSource, CompiledAi, Option<Rc<dyn Backend>>)>;

thread_local! {
    static JIT_CACHE: std::cell::RefCell<JitCache> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Compiles an AI and its native code, or takes them from the thread's cache.
fn jit_compile(source: &AiSource) -> (CompiledAi, Option<Rc<dyn Backend>>) {
    JIT_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((_, c, b)) = cache.iter().find(|(s, ..)| s == source) {
            return (c.clone(), b.clone());
        }
        let c = compile(source);
        #[cfg(not(target_arch = "wasm32"))]
        let b = leekscript_jit::backend(&c.compiled);
        // No native code generation on wasm32: the interpreter gives the same results.
        #[cfg(target_arch = "wasm32")]
        let b = None;
        if cache.len() >= 32 {
            cache.remove(0);
        }
        cache.push((source.clone(), c.clone(), b.clone()));
        (c, b)
    })
}

/// The controller's state for `fight`: its AIs compiled (or loaded from `plugins`), one slot
/// per starting entity; `native[i]`: entity `i` is played natively (no slot).
fn build_state(
    setup: &FightSetup<'_>,
    fight: &Fight<'_>,
    plugins: Option<&AiPlugins>,
    native: &[bool],
    profiled: &[usize],
) -> State {
    let n = fight.entities.len();
    let mut st = State {
        info: Rc::new(setup.info.clone()),
        slots: Vec::with_capacity(n),
        summon_fns: Vec::new(),
        pending_summon: None,
        says: SayInbox::default(),
        mail: Mailbox::default(),
        registers: Vec::new(),
        stored: setup.entities.iter().map(|e| e.registers.clone()).collect(),
        logs: FarmerLogs::default(),
        turn_ops: Vec::new(),
        running: Vec::new(),
        notifications: BTreeMap::new(),
        profiles: Vec::new(),
    };

    st.logs.farmers = setup.entities.iter().map(|e| e.ai_owner).collect();
    // Build the AIs in fid order (one compilation per distinct AI).
    let mut cache: Vec<((i64, AiSource), CompiledAi)> = Vec::new();
    for i in 0..n {
        let id = EntityId(i as u16);
        if native.get(i).copied().unwrap_or(false) {
            st.slots.push(None);
            continue;
        }
        let Some(source) = setup.entities.get(i).and_then(|e| e.ai.as_ref()) else {
            st.logs.system_plain(
                fid(id),
                0,
                kinds::SWARNING,
                i64::from(codes::NO_AI_EQUIPPED),
                None,
            );
            st.slots.push(None);
            continue;
        };
        let entity = fight.entity(id);
        let cores = i64::from(entity.stat(FightStat::Cores));
        let ram = i64::from(entity.stat(FightStat::Ram).clamp(0, 50));
        let options = AiOptions {
            seed: ai_seed(setup.spec.seed, id.0),
            max_ram: ram * 2_000_000,
            ..AiOptions::default()
        };
        let (ai, error) = match crate::plugin::instance(plugins, source, &options) {
            Some(Ok(ai)) => (Some(ai), None),
            Some(Err(e)) => (None, Some(e)),
            None => {
                let key = (setup.entities[i].ai_owner, source.clone());
                let (compiled, backend) = if setup.jit {
                    jit_compile(source)
                } else {
                    let c = match cache.iter().find(|(k, _)| *k == key) {
                        Some((_, c)) => c.clone(),
                        None => {
                            let c = compile(source);
                            cache.push((key, c.clone()));
                            c
                        }
                    };
                    (c, None)
                };
                let ai = Ai::new(&compiled.compiled, &options).ok().map(|mut ai| {
                    ai.set_backend(backend.clone());
                    ai
                });
                (ai, compiled.error.clone())
            }
        };
        if let Some(message) = &error {
            st.logs.system_plain(
                fid(id),
                0,
                kinds::SERROR,
                i64::from(codes::INVALID_AI),
                Some(vec![message.clone()]),
            );
        }
        let mut ai = ai;
        if let Some(ai) = &mut ai {
            ai.ctx_mut().files = leekscript_runtime::Files::new(Rc::new(crate::compile::AiFiles(
                source.files.clone(),
            )));
        }
        if profiled.contains(&i)
            && let Some(ai) = &mut ai
        {
            ai.set_profiling(true);
            if st.profiles.len() <= i {
                st.profiles.resize_with(i + 1, || None);
            }
            st.profiles[i] = Some(AiProfile::new(i));
        }
        st.slots.push(Some(Slot {
            valid: ai.is_some(),
            ai,
            budget: (cores * 1_000_000).min(i64::from(i32::MAX)),
            me: id,
            trigger: None,
            phase: Phase::Turn,
            hook_ran: false,
        }));
    }

    st
}

/// LeekScript AIs attached to a fight that something else drives: a log replay whose turns
/// they play on snapshots ("what would this AI do here?"), or a branch they play to its end.
///
/// The AIs are those of `setup.entities` (`ai: Some`); entities without one do nothing, or
/// are played by the natives given to [`AttachedAis::run`]. No hook runs (`beforeFight` and
/// `afterFight` belong to the driven fight). The driver delivers the `say`s of entities the
/// AIs do not play ([`AttachedAis::hear`]), so they listen as in a fight of their own.
pub struct AttachedAis {
    st: State,
}

impl AttachedAis {
    /// Compiles (or loads from `plugins`) the AIs of `setup`, for `fight`'s entities (their
    /// cores and RAM bound the AIs).
    pub fn new(setup: &FightSetup<'_>, fight: &Fight<'_>, plugins: Option<&AiPlugins>) -> Self {
        let native = vec![false; fight.entities.len()];
        AttachedAis {
            st: build_state(setup, fight, plugins, &native, &[]),
        }
    }

    /// Runs `fight` to its end (a turn in progress first, as [`Fight::run`] does), `natives`
    /// playing the starting entities they [play](NativeAis::plays) and their summons.
    pub fn run(&mut self, fight: &mut Fight<'_>, natives: Option<&mut dyn NativeAis>) {
        let starting = fight.entities.len();
        self.with(natives.map(|n| (n, starting)), |c| fight.run(c));
    }

    fn with<R>(
        &mut self,
        natives: Option<(&mut dyn NativeAis, usize)>,
        f: impl FnOnce(&mut LsController<'_>) -> R,
    ) -> R {
        let st = std::mem::replace(&mut self.st, State::empty());
        let mut controller = LsController { st, natives };
        let r = f(&mut controller);
        self.st = controller.st;
        r
    }

    /// Whether the starting entity `entity` has a LeekScript AI here.
    pub fn plays(&self, entity: EntityId) -> bool {
        matches!(
            self.st.slots.get(usize::from(entity.0)),
            Some(Some(slot)) if slot.valid
        )
    }

    /// A `say` of `author` in the driven fight, delivered to every living entity but the
    /// author (as a LeekScript `say` is).
    pub fn hear(&mut self, fight: &Fight<'_>, author: EntityId, text: &str) {
        let receivers: Vec<usize> = (0..fight.entities.len())
            .filter(|&i| i != usize::from(author.0) && fight.entities[i].is_alive())
            .collect();
        self.st.says.deliver(i32::from(author.0), text, receivers);
    }

    /// Farmer-log entries by writer fid, as [`FightOutput::ai_logs`].
    pub fn logs(&self) -> &BTreeMap<i32, Vec<LogLine>> {
        &self.st.logs.by_entity
    }

    /// Before the AIs play on a snapshot of `fight` that will be dropped: what they share
    /// (heard `say`s, team messages, summon closures) is kept, to be restored by
    /// [`AttachedAis::end_branch`].
    pub fn branch(&self, fight: &Fight<'_>) -> Branch {
        Branch {
            says: self.st.says.clone(),
            mail: self.st.mail.clone(),
            entities: fight.entities.len(),
        }
    }

    /// After a dropped snapshot: what the branch said, sent or summoned is forgotten, and
    /// `entity`'s inbox is emptied as its real turn empties it. The AIs' own memory (their
    /// globals) keeps what they computed: that is how they remember across turns.
    pub fn end_branch(&mut self, branch: Branch, entity: EntityId) {
        let st = &mut self.st;
        st.says = branch.says;
        st.mail = branch.mail;
        st.summon_fns.truncate(branch.entities);
        st.pending_summon = None;
        st.end_execution(entity);
    }
}

impl Controller for AttachedAis {
    fn play_turn(&mut self, fight: &mut Fight<'_>, entity: EntityId) {
        self.with(None, |c| c.play_turn(fight, entity));
    }

    fn awaken(&mut self, fight: &mut Fight<'_>, plant: EntityId, trigger: EntityId) {
        self.with(None, |c| c.awaken(fight, plant, trigger));
    }
}

/// What [`AttachedAis::branch`] keeps.
pub struct Branch {
    says: SayInbox,
    mail: Mailbox<Value>,
    entities: usize,
}

/// Plays a whole fight with the entities' LeekScript AIs.
pub fn run_fight(setup: &FightSetup<'_>) -> FightOutput {
    run_fight_with(setup, None, None, &[]).0
}

/// [`run_fight`], the AIs that have a compiled plugin in `plugins` running from it (native
/// code compiled ahead of time, `leekscript-aot`: same results, operations and logs). A
/// plugin that cannot be loaded makes its entities' AI invalid (`INVALID_AI` with the
/// reason). On wasm32 the plugins are ignored: the AIs are compiled from their sources.
pub fn run_fight_with_plugins(setup: &FightSetup<'_>, plugins: &AiPlugins) -> FightOutput {
    run_fight_with(setup, Some(plugins), None, &[]).0
}

/// [`run_fight`] (or [`run_fight_with_plugins`] with `plugins`) where the starting entities
/// `natives` [plays](NativeAis::plays) are played by native AIs instead, with their summons
/// and plants: their [`EntitySetup::ai`] is ignored (they have no LeekScript AI, no hooks and
/// no `NO_AI_EQUIPPED` warning), their runs are recorded in [`FightOutput::turn_ops`] with the
/// cost the native AIs report. Plants woken by a native entity's own action run through the
/// controller that native AI passes to the action functions.
pub fn run_fight_with_natives(
    setup: &FightSetup<'_>,
    plugins: Option<&AiPlugins>,
    natives: &mut dyn NativeAis,
) -> FightOutput {
    run_fight_with(setup, plugins, Some(natives), &[]).0
}

/// [`run_fight`] (with `plugins` and `natives` as [`run_fight_with_plugins`] and
/// [`run_fight_with_natives`] take them) profiling the operations of the AIs of the starting
/// entities `profiled` (fids): they run in the interpreter, each run of their AI object
/// attributed to its functions and lines ([`AiProfile`], one per profiled entity with an AI,
/// in `profiled` order). The fight is the same as without profiling.
pub fn run_fight_profiled(
    setup: &FightSetup<'_>,
    plugins: Option<&AiPlugins>,
    natives: Option<&mut dyn NativeAis>,
    profiled: &[usize],
) -> (FightOutput, Vec<AiProfile>) {
    run_fight_with(setup, plugins, natives, profiled)
}

fn run_fight_with(
    setup: &FightSetup<'_>,
    plugins: Option<&AiPlugins>,
    natives: Option<&mut dyn NativeAis>,
    profiled: &[usize],
) -> (FightOutput, Vec<AiProfile>) {
    let mut fight = Fight::setup(&setup.spec);
    fight.max_turns = setup.max_turns;
    fight.map.compute_components();
    let native: Vec<bool> = (0..fight.entities.len())
        .map(|i| {
            natives
                .as_ref()
                .is_some_and(|nat| nat.plays(EntityId(i as u16)))
        })
        .collect();
    let n = fight.entities.len();
    let mut st = build_state(setup, &fight, plugins, &native, profiled);

    // beforeFight hooks, in start order (dead entities included).
    for e in fight.initial_order.clone() {
        run_hook(&mut fight, &mut st, e, "beforeFight", 0);
    }

    fight.start();
    let mut controller = LsController {
        st,
        natives: natives.map(|nat| (nat, n)),
    };
    fight.run(&mut controller);
    let mut st = controller.st;

    let winner = fight.compute_winner(setup.draw_check_life);
    let mut info = (*st.info).clone();
    info.winner = winner;
    st.info = Rc::new(info);
    for e in fight.initial_order.clone() {
        run_hook(&mut fight, &mut st, e, "afterFight", 1_000_000);
    }

    let mut registers = BTreeMap::new();
    for (i, r) in st.registers.iter().enumerate() {
        if let Some(r) = r
            && r.dirty
            && let Some(e) = setup.entities.get(i)
        {
            registers.insert(
                e.leek_id,
                r.entries().map(|(k, v)| (k, v.to_owned())).collect(),
            );
        }
    }
    let mut profiles = std::mem::take(&mut st.profiles);
    let profiles = profiled
        .iter()
        .filter_map(|&i| profiles.get_mut(i).and_then(Option::take))
        .collect();
    let output = FightOutput {
        duration: fight.last_turn_logged.max(1),
        actions: fight.log,
        ai_logs: st.logs.by_entity,
        turn_ops: st.turn_ops,
        registers,
        winner,
        entities: fight.entities,
    };
    (output, profiles)
}
