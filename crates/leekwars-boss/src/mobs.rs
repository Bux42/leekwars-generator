//! The mobs' AIs, rebuilt from real boss fight records (`docs/rules/bosses.md` §5–§7).
//!
//! The server keeps them private, so this is a model: the boss mechanics (the Graal's
//! protection, kill and apocalypse; the pumpkin side's protection, cipher, awakenings and
//! exasperations) follow the records exactly as far as they show them; the combat of every
//! mob is a generic fighter driven by its items (buffs, heals, attacks, jumps), whose turn-by-turn
//! agreement with the real mobs is measured by `boss-check`.

use leekwars_controller::search::geometry_of;
use leekwars_data::{EffectTargets, EffectType, EntityState, EntityType};
use leekwars_engine::catalog::Attack;
use leekwars_engine::fight::Fight;
use leekwars_engine::geometry;
use leekwars_engine::grid::{CellId, Grid};
use leekwars_engine::map::EntityId;
use leekwars_engine::rng::FightRng;
use leekwars_engine::setup::EntitySpec;
use leekwars_engine::stat::FightStat;
use leekwars_engine::turn::Controller;
use leekwars_ls::NativeAis;

use crate::arena::Boss;
use crate::cipher;

/// Chip ids of the boss mechanics.
pub mod chips {
    /// Jump (teleport, range 1–3).
    pub const JUMP: i32 = 144;
    /// Teleportation (range 1–12).
    pub const TELEPORTATION: i32 = 59;
    /// Kemuridama (teleport, range 1–50).
    pub const KEMURIDAMA: i32 = 412;
    /// Liberation (removes the target's effects).
    pub const LIBERATION: i32 = 34;
    /// Antidote.
    pub const ANTIDOTE: i32 = 110;
    /// Inversion (swap).
    pub const INVERSION: i32 = 68;
    /// Fire ball (the Graal's attack).
    pub const FIRE_BALL: i32 = 413;
    /// Awakening (resurrects with permanent invincibility).
    pub const AWAKENING: i32 = 415;
    /// Kill (the Graal on itself).
    pub const KILL: i32 = 417;
    /// Apocalypse (kills every enemy).
    pub const APOCALYPSE: i32 = 418;
    /// Divine protection (every ally invincible).
    pub const DIVINE_PROTECTION: i32 = 419;
    /// Exasperation (total debuff of the caster, vulnerability).
    pub const EXASPERATION: i32 = 425;
    /// Grail protection (divine protection in Fennel & Pumpkin).
    pub const GRAIL_PROTECTION: i32 = 448;
}

/// How a mob uses an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// Damage, poison, shackles on enemies.
    Attack,
    /// Heals.
    Heal,
    /// Shields and buffs on itself or allies.
    Buff,
    /// Teleports (approach).
    Move,
    /// Handled by the boss rules (or not used).
    Special,
}

fn role(attack: &Attack) -> Role {
    use chips::*;
    if [
        AWAKENING,
        KILL,
        APOCALYPSE,
        DIVINE_PROTECTION,
        EXASPERATION,
        GRAIL_PROTECTION,
        INVERSION,
        LIBERATION,
        ANTIDOTE,
    ]
    .contains(&attack.item)
        && attack.kind == leekwars_engine::catalog::AttackKind::Chip
    {
        return Role::Special;
    }
    let Some(first) = attack.effects.first() else {
        return Role::Special;
    };
    match first.kind {
        EffectType::Teleport => Role::Move,
        EffectType::Damage | EffectType::Poison | EffectType::Debuff => Role::Attack,
        // Elevation (max life) is used like a heal: on whoever is hurt (records).
        EffectType::Heal | EffectType::BoostMaxLife => Role::Heal,
        _ if !first.targets.contains(EffectTargets::ALLIES) => Role::Attack,
        _ => Role::Buff,
    }
}

/// Mean value of a damage or poison item on a target, for choosing between attacks: direct
/// damage (which shields reduce) and the rest.
fn expected_parts(fight: &Fight<'_>, me: EntityId, attack: &Attack) -> (f64, f64) {
    let e = fight.entity(me);
    let strength = f64::from(e.stat(FightStat::Strength).max(0));
    let magic = f64::from(e.stat(FightStat::Magic).max(0));
    let mut direct = 0.0;
    let mut total = 0.0;
    for x in &attack.effects {
        let mean = x.value1 + x.value2 / 2.0;
        match x.kind {
            EffectType::Damage => direct += mean * (1.0 + strength / 100.0),
            EffectType::Poison => {
                total += mean * (1.0 + magic / 100.0) * f64::from(x.turns.max(1)) * 0.7;
            }
            EffectType::Debuff => total += 30.0,
            _ => total += 10.0,
        }
    }
    (direct, total)
}

/// Breadth-first reach over free cells from `from` (the mover's own cell is its start).
struct Reach {
    dist: Vec<i32>,
    parent: Vec<Option<CellId>>,
}

impl Reach {
    fn new(fight: &Fight<'_>, from: CellId, max: i32) -> Reach {
        let grid = fight.map.grid();
        let mut dist = vec![i32::MAX; grid.len()];
        let mut parent = vec![None; grid.len()];
        dist[from.index()] = 0;
        let mut queue = std::collections::VecDeque::from([from]);
        while let Some(u) = queue.pop_front() {
            let d = dist[u.index()];
            if d >= max {
                continue;
            }
            for c in grid.search_neighbours(u).iter().flatten().copied() {
                if dist[c.index()] != i32::MAX || !fight.map.is_available(c) {
                    continue;
                }
                dist[c.index()] = d + 1;
                parent[c.index()] = Some(u);
                queue.push_back(c);
            }
        }
        Reach { dist, parent }
    }

    fn cells(&self) -> impl Iterator<Item = (CellId, i32)> + '_ {
        self.dist
            .iter()
            .enumerate()
            .filter(|(_, d)| **d != i32::MAX)
            .map(|(i, d)| (CellId(i as u16), *d))
    }

    fn path(&self, to: CellId) -> Vec<CellId> {
        let mut path = Vec::new();
        let mut c = to;
        while self.dist[c.index()] > 0 {
            path.push(c);
            match self.parent[c.index()] {
                Some(p) => c = p,
                None => break,
            }
        }
        path.reverse();
        path
    }
}

/// Path length between two cells through free cells (the end may be occupied), `None` if cut.
fn path_length(fight: &Fight<'_>, from: CellId, to: CellId, max: i32) -> Option<i32> {
    let grid = fight.map.grid();
    let mut dist = vec![i32::MAX; grid.len()];
    dist[from.index()] = 0;
    let mut queue = std::collections::VecDeque::from([from]);
    while let Some(u) = queue.pop_front() {
        let d = dist[u.index()];
        if u == to {
            return Some(d);
        }
        if d >= max {
            continue;
        }
        for c in grid.search_neighbours(u).iter().flatten().copied() {
            if dist[c.index()] != i32::MAX || (c != to && !fight.map.is_available(c)) {
                continue;
            }
            dist[c.index()] = d + 1;
            queue.push_back(c);
        }
    }
    None
}

/// Crystal colours and the side of the Graal each must stand on (square-grid offsets).
fn crystal_side(name: &str) -> Option<(i32, i32)> {
    match name {
        "red_crystal" => Some((0, 1)),
        "green_crystal" => Some((0, -1)),
        "blue_crystal" => Some((1, 0)),
        "yellow_crystal" => Some((-1, 0)),
        _ => None,
    }
}

/// Whether every living crystal stands on its beam: on the Graal's row or column, on its side,
/// with no obstacle in between (entities do not block a beam). Dead crystals do not count: with
/// all four dead the Graal destroys itself too (16 of 16 such Graal turns in the records).
pub fn crystals_aligned(fight: &Fight<'_>, graal: EntityId) -> bool {
    let grid = fight.map.grid();
    let Some(gc) = fight.entity(graal).cell else {
        return false;
    };
    let g = grid.geometry(gc);
    for e in &fight.entities {
        let Some((sx, sy)) = crystal_side(&e.name) else {
            continue;
        };
        if e.kind != EntityType::Mob || e.team != fight.entity(graal).team {
            continue;
        }
        if !e.is_alive() {
            continue;
        }
        let Some(c) = e.cell else {
            return false;
        };
        let p = grid.geometry(c);
        let (dx, dy) = (i32::from(p.x - g.x), i32::from(p.y - g.y));
        let k = if sx != 0 { dx * sx } else { dy * sy };
        let off = if sx != 0 { dy } else { dx };
        if off != 0 || k <= 0 {
            return false;
        }
        for i in 1..k {
            let Some(between) = grid.at(i32::from(g.x) + sx * i, i32::from(g.y) + sy * i) else {
                return false;
            };
            if !fight.map.is_walkable(between) {
                return false;
            }
        }
    }
    true
}

/// The cipher's state, shared by the pumpkin side.
#[derive(Clone, Debug, Default)]
struct Cipher {
    /// Numbers spoken so far.
    spoken: u32,
    /// The current block: its cell and its three parts in speaking order.
    block: Option<(u32, [u32; 3])>,
    /// A complete block waiting for its check: its cell.
    pending: Option<u32>,
}

/// The mobs of a boss fight, played natively.
pub struct MobAis {
    boss: Boss,
    mobs: Vec<bool>,
    rng: FightRng,
    says: Vec<(EntityId, String)>,
    cipher: Cipher,
    seito_spoke: bool,
    /// Living crystals at the end of the Graal's previous turn.
    crystals_left: Option<usize>,
}

impl std::fmt::Debug for MobAis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobAis")
            .field("boss", &self.boss)
            .finish_non_exhaustive()
    }
}

/// Plants of the players woken by a mob's move do not act (their AI is the LeekScript
/// controller's, out of the mob's reach).
struct Quiet;

impl Controller for Quiet {
    fn play_turn(&mut self, _fight: &mut Fight<'_>, _entity: EntityId) {}
}

impl MobAis {
    /// The mobs of `entities` (the fight's starting entities), for `boss`; their random draws
    /// come from their own generator, seeded by `seed`.
    pub fn new(boss: Boss, entities: &[EntitySpec], seed: i32) -> MobAis {
        MobAis {
            boss,
            mobs: entities.iter().map(|e| e.kind == EntityType::Mob).collect(),
            rng: FightRng::new(seed.wrapping_mul(31) ^ 0x0b05_5a15),
            says: Vec::new(),
            cipher: Cipher::default(),
            seito_spoke: false,
            crystals_left: None,
        }
    }

    /// Plays `me`'s turn (it must be the current entity): for checks against records.
    pub fn play(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        self.turn(fight, me);
    }

    /// Rebuilds the shared state (the cipher, the first lines) from a fight's log so far, for
    /// playing a mob's turn in the middle of a replayed record.
    pub fn sync_from_log(&mut self, fight: &Fight<'_>) {
        self.mobs = fight
            .entities
            .iter()
            .map(|e| e.kind == EntityType::Mob)
            .collect();
        self.seito_spoke = fight.order.turn() > 1;
        let mut current: Option<usize> = None;
        let mut numbers: Vec<u32> = Vec::new();
        let mut checked_at = 0;
        for a in &fight.log {
            match a {
                leekwars_fightlog::Action::EntityTurn { entity } => {
                    current = Some(*entity as usize);
                }
                leekwars_fightlog::Action::Say { message } => {
                    let mob = current.is_some_and(|c| self.mobs.get(c).copied().unwrap_or(false));
                    if !mob {
                        continue;
                    }
                    if let Some(n) = cipher::decode(message) {
                        numbers.push(n);
                    } else if message == cipher::PRIVET || message == cipher::KOPILE {
                        checked_at = numbers.len();
                    }
                }
                _ => {}
            }
        }
        let spoken = numbers.len() as u32;
        self.cipher.spoken = spoken;
        self.cipher.pending = None;
        self.cipher.block = None;
        if spoken > 0 && spoken.is_multiple_of(3) && checked_at < numbers.len() {
            let n = numbers.len();
            self.cipher.pending =
                cipher::decode_cell([numbers[n - 3], numbers[n - 2], numbers[n - 1]]);
        }
        if !spoken.is_multiple_of(3) {
            // A block in progress: its cell is unknown here, only the speaking matters.
            self.cipher.block = Some((300, [300, 300, 300]));
        }
    }

    fn say(&mut self, fight: &mut Fight<'_>, me: EntityId, text: &str) {
        if fight.say(me, text) {
            let units: Vec<u16> = text.encode_utf16().take(100).collect();
            self.says.push((me, String::from_utf16_lossy(&units)));
        }
    }

    fn turn(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        let name = fight.entity(me).name.clone();
        let turn = fight.order.turn();
        if name.ends_with("_crystal") {
            return;
        }
        if name == "graal" {
            self.graal(fight, me, turn);
            return;
        }
        if turn == 1 {
            self.opening(fight, me, &name);
        }
        if self.boss.has_cipher() && is_pumpkin_side(&name, self.boss) {
            self.cipher_turn(fight, me);
        }
        self.fight(fight, me, &name);
    }

    fn opening(&mut self, fight: &mut Fight<'_>, me: EntityId, name: &str) {
        match name {
            "nasu_samurai" => {
                self.say(fight, me, "Nani ?!");
                self.say(fight, me, "お前たち全員を切り刻んでやる！");
            }
            "nasu_seito" if !self.seito_spoke => {
                self.seito_spoke = true;
                self.say(fight, me, "Des poireaux ! Ils sont rentrés dans le camp !");
            }
            "fennel_king" if self.boss == Boss::FennelKing => {
                self.say(
                    fight,
                    me,
                    "Oyez ! De vils poireaux nous assaillent aux portes du château !",
                );
                self.say(
                    fight,
                    me,
                    "Activez le Graal ! Montez-leur de quel bois on se chauffe !",
                );
            }
            "evil_pumpkin" => {
                if let Some(cell) = fight.entity(me).cell {
                    fight.use_chip(me, chips::DIVINE_PROTECTION, cell, &mut Quiet);
                }
            }
            _ => {}
        }
    }

    /// The Graal (§5): protection on turn 1; then kill on itself if its living crystals are
    /// aligned, else apocalypse if a crystal died since its previous turn, else a fire ball
    /// on an enemy (never one whose area reaches a crystal).
    fn graal(&mut self, fight: &mut Fight<'_>, me: EntityId, turn: i32) {
        let Some(cell) = fight.entity(me).cell else {
            return;
        };
        if turn == 1 {
            let team = fight.entity(me).team;
            self.crystals_left = Some(
                fight
                    .entities
                    .iter()
                    .filter(|x| x.team == team && x.is_alive() && crystal_side(&x.name).is_some())
                    .count(),
            );
            let chip = if self.boss == Boss::FennelPumpkin {
                chips::GRAIL_PROTECTION
            } else {
                chips::DIVINE_PROTECTION
            };
            fight.use_chip(me, chip, cell, &mut Quiet);
            return;
        }
        let team = fight.entity(me).team;
        let living = fight
            .entities
            .iter()
            .filter(|x| x.team == team && x.is_alive() && crystal_side(&x.name).is_some())
            .count();
        let lost_crystal = self.crystals_left.is_some_and(|n| living < n);
        self.crystals_left = Some(living);
        // A crystal destroyed since its previous turn and still dead: apocalypse, every enemy
        // dies, even when the living crystals are aligned (records: 46 of 46 such Graal turns;
        // 0 of 253 when the dead crystals were resurrected before it).
        if lost_crystal {
            fight.use_chip(me, chips::APOCALYPSE, cell, &mut Quiet);
            return;
        }
        if crystals_aligned(fight, me) {
            fight.use_chip(me, chips::KILL, cell, &mut Quiet);
            return;
        }
        let Some(attack) = fight.catalog.chip(chips::FIRE_BALL) else {
            return;
        };
        let g = geometry_of(attack);
        let crystals: Vec<CellId> = fight
            .entities
            .iter()
            .filter(|x| x.team == team && x.is_alive() && crystal_side(&x.name).is_some())
            .filter_map(|x| x.cell)
            .collect();
        let roster = |id: EntityId| fight.entity(id).team;
        let mut targets: Vec<(u32, CellId)> = fight
            .entities
            .iter()
            .filter(|e| e.team != team && e.is_alive())
            .filter_map(|e| e.cell)
            .filter(|&c| geometry::can_target(&fight.map, &g, cell, c))
            .filter(|&c| {
                !geometry::area_cells(&fight.map, &g, cell, c, Some(me), &roster)
                    .iter()
                    .any(|x| crystals.contains(x))
            })
            .map(|c| (fight.map.grid().distance(cell, c), c))
            .collect();
        targets.sort();
        if let Some(&(_, c)) = targets.first() {
            fight.use_chip(me, chips::FIRE_BALL, c, &mut Quiet);
        }
    }

    /// The cipher at the start of a pumpkin-side mob's turn (§6): check a complete block
    /// when it has a dead ally, then speak its number.
    fn cipher_turn(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        let team = fight.entity(me).team;
        if let Some(cell) = self.cipher.pending {
            let dead: Vec<EntityId> = fight
                .entities
                .iter()
                .filter(|e| {
                    e.team == team
                        && !e.is_alive()
                        && !e.summon
                        && e.kind == EntityType::Mob
                        && is_pumpkin_side(&e.name, self.boss)
                })
                .map(|e| e.id)
                .collect();
            if !dead.is_empty() {
                let target = Grid::standard().cell(cell as i32);
                let free = target.is_some_and(|c| fight.map.is_available(c));
                // The check is its phrase: a mob that cannot say it (no TP left, as a pumpkin
                // whose TP is shackled away, or unable to act) leaves it to the next mob of its
                // side (R:55766697: the locked pumpkin never checked; the Fennel King did).
                let phrase = if free { cipher::PRIVET } else { cipher::KOPILE };
                let before = fight.entity(me).says;
                self.say(fight, me, phrase);
                if fight.entity(me).says > before {
                    self.cipher.pending = None;
                    if let (true, Some(c)) = (free, target) {
                        let pick = dead[self.rng.int(0, dead.len() as i32 - 1) as usize];
                        fight.resurrect(me, pick, c, chips::AWAKENING, &mut Quiet);
                    } else if let Some(own) = fight.entity(me).cell {
                        fight.use_chip(me, chips::EXASPERATION, own, &mut Quiet);
                    }
                }
            }
        }
        // Not every turn: each mob speaks on the share of its turns its real counterpart did
        // (`speak`, §6).
        let speak = self
            .boss
            .arena()
            .mobs
            .iter()
            .find(|m| m.name == fight.entity(me).name)
            .and_then(|m| m.speak);
        if speak.is_some_and(|p| self.rng.next_f64() >= p) {
            return;
        }
        // Speak the next number of the block. A new block draws its cell: a free cell (§6:
        // never an occupied one at its first number in the replayed records, 0 of 251, and
        // about as far from the entities as a uniform draw).
        if self.cipher.block.is_none() {
            let grid = Grid::standard();
            let mut cell = 0;
            for _ in 0..1000 {
                if cell != 0 {
                    break;
                }
                let c = self.rng.int(100, 612) as u32;
                if grid
                    .cell(c as i32)
                    .is_some_and(|x| fight.map.is_available(x))
                {
                    cell = c;
                    break;
                }
            }
            if cell == 0 {
                return;
            }
            let parts = cipher::make_block(cell, &mut self.rng);
            self.cipher.block = Some((cell, parts));
        }
        let Some((cell, parts)) = self.cipher.block else {
            return;
        };
        let index = (self.cipher.spoken % 3) as usize;
        let text = cipher::encode(parts[index]);
        let before = fight.entity(me).says;
        self.say(fight, me, &text);
        if fight.entity(me).says > before {
            self.cipher.spoken += 1;
            if self.cipher.spoken.is_multiple_of(3) {
                self.cipher.pending = Some(cell);
                self.cipher.block = None;
            }
        }
    }

    /// The generic fighter.
    fn fight(&mut self, fight: &mut Fight<'_>, me: EntityId, name: &str) {
        // The items the real mob uses (its kit: rate ≥ 3 % of its turns), most used first.
        let spec = self.boss.arena().mobs.iter().find(|m| m.name == name);
        let mut items: Vec<Attack> = items_of(fight, me)
            .into_iter()
            .filter(|a| spec.is_none_or(|s| s.rates.is_empty() || s.rate(a.item) >= 0.03))
            .collect();
        if let Some(s) = spec {
            items.sort_by(|a, b| s.rate(b.item).total_cmp(&s.rate(a.item)));
        }
        // Antidote when poisoned.
        if items.iter().any(|a| a.item == chips::ANTIDOTE) && poisoned(fight, me) {
            self.cast_self(fight, me, chips::ANTIDOTE);
        }
        let jumper = spec.is_some_and(|s| {
            items
                .iter()
                .any(|a| role(a) == Role::Move && s.rate(a.item) >= 0.28)
        });
        // The TP the turn's attack needs (records: buffs and heals only take what the attack
        // leaves, e.g. a knight that can reach an enemy swings its sword twice, 12 of its 14
        // TP, and skips the 3-TP protein).
        let plan = jump_plan(fight, me, &items).map(|(c, cost)| {
            let left = fight.entity(me).tp() - cost;
            let after =
                best_attack_at(fight, me, &items, c, left, fight.entity(me).mp()).map_or(0, |b| {
                    b.1.cost.max(1)
                        * (left / b.1.cost.max(1)).min(if b.1.max_uses > 0 {
                            b.1.max_uses
                        } else {
                            i32::MAX
                        })
                });
            cost + after
        });
        // The pumpkin's mobs keep the TP for every attack that reaches this turn, not only
        // the best one (records: hubbard 19.3 -> 21.8 %, turban 18.6 -> 20.1 % item-set
        // agreement; the same rule lowers the Fennel King's, 38.3 -> 34.8 %).
        let pumpkin_side = matches!(
            name,
            "evil_pumpkin" | "hubbard" | "turban" | "warty" | "offspring"
        );
        let reserve =
            plan.unwrap_or_else(|| attack_reserve_with(fight, me, &items, jumper, pumpkin_side));
        // Heals: the hurt ally (or itself) with the lowest life share it can reach this turn.
        for a in items.iter().filter(|a| role(a) == Role::Heal) {
            // A jump to strike planned: the heal only takes what the jump and the attack
            // leave (records: the Fennel King heals without striking on 30 of 154 turns).
            if plan.is_some() && fight.entity(me).tp() - a.cost < reserve {
                continue;
            }
            self.heal_ally(fight, me, a);
        }
        let reserve = if plan.is_some() {
            reserve
        } else {
            reserve.min(attack_reserve_with(fight, me, &items, jumper, pumpkin_side))
        };
        // Buffs not active yet, within the TP the attack leaves.
        for a in items.iter().filter(|a| role(a) == Role::Buff) {
            if has_effect_of(fight, me, a.item) || fight.entity(me).tp() - a.cost < reserve {
                continue;
            }
            if a.min_range == 0 {
                self.cast_self(fight, me, a.item);
            } else {
                self.cast_on_ally(fight, me, a);
            }
        }
        let aggro = aggro_of(name);
        let Some((target, distance)) = nearest_enemy(fight, me) else {
            return;
        };
        if distance > aggro {
            return;
        }
        if let Some((c, _)) = jump_plan(fight, me, &items) {
            fight.use_chip(me, chips::JUMP, c, &mut Quiet);
        }
        let mut attacked = self.attack_loop(fight, me, &items);
        if !attacked {
            self.approach(fight, me, target, &items, jumper);
            attacked = self.attack_loop(fight, me, &items);
        }
        // Liberation on a buffed enemy within reach.
        if items.iter().any(|a| a.item == chips::LIBERATION) {
            self.liberate(fight, me);
        }
        // Leftover MP after a strike in contact: step back to 2 cells, then strike again if
        // something reaches from there (records, real test of 57e23e3: after a swing at 1, the
        // Fennel King moves to 2 cells 27 times and to 3 cells 8 times, knights 33 and 28
        // times, the scribe 21 and 15; then a flame, range 2-7). Else stay in contact.
        if attacked
            && fight.entity(me).mp() > 0
            && nearest_enemy(fight, me).is_some_and(|(_, d)| d <= 1)
        {
            self.step_back(fight, me);
            self.attack_loop(fight, me, &items);
        } else if fight.entity(me).mp() > 0
            && let Some((t, _)) = nearest_enemy(fight, me)
        {
            self.walk_toward(fight, me, t, 1);
        }
    }

    fn cast_self(&mut self, fight: &mut Fight<'_>, me: EntityId, chip: i32) -> bool {
        match fight.entity(me).cell {
            Some(c) => fight.use_chip(me, chip, c, &mut Quiet) > 0,
            None => false,
        }
    }

    fn cast_on_ally(&mut self, fight: &mut Fight<'_>, me: EntityId, a: &Attack) {
        let Some(from) = fight.entity(me).cell else {
            return;
        };
        let g = geometry_of(a);
        let team = fight.entity(me).team;
        let mut best: Option<(u32, CellId)> = None;
        for e in &fight.entities {
            if e.team != team || !e.is_alive() || e.id == me || has_effect_of(fight, e.id, a.item) {
                continue;
            }
            let Some(c) = e.cell else { continue };
            if geometry::can_target(&fight.map, &g, from, c) {
                let d = fight.map.grid().distance(from, c);
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, c));
                }
            }
        }
        if let Some((_, c)) = best {
            fight.use_chip(me, a.item, c, &mut Quiet);
        }
    }

    /// Heals the hurt ally or itself (life below max) with the lowest life share among those
    /// `a` can reach from a cell within the MP left, walking there first (records: seitos and
    /// warriors heal whoever is hurt within their MP plus the chip's range, lowest share
    /// first, 7 times in 10).
    fn heal_ally(&mut self, fight: &mut Fight<'_>, me: EntityId, a: &Attack) {
        let Some(here) = fight.entity(me).cell else {
            return;
        };
        if fight.entity(me).cooldown(a.item).is_some() || fight.entity(me).tp() < a.cost {
            return;
        }
        let g = geometry_of(a);
        let team = fight.entity(me).team;
        let reach = Reach::new(fight, here, fight.entity(me).mp());
        let mut best: Option<(i64, i32, CellId, CellId)> = None;
        for e in &fight.entities {
            if e.team != team || !e.is_alive() || e.life >= e.max_life || e.max_life <= 0 {
                continue;
            }
            if e.name.ends_with("_crystal") || e.name == "graal" {
                continue;
            }
            let Some(c) = e.cell else { continue };
            let share = i64::from(e.life) * 1000 / i64::from(e.max_life);
            for (from, d) in reach.cells() {
                let from = if e.id == me && from != here {
                    continue;
                } else {
                    from
                };
                let target = if e.id == me { from } else { c };
                if !geometry::can_target(&fight.map, &g, from, target) {
                    continue;
                }
                if best.is_none_or(|b| (share, d) < (b.0, b.1)) {
                    best = Some((share, d, from, target));
                }
            }
        }
        let Some((_, _, from, target)) = best else {
            return;
        };
        if from != here {
            let path = reach.path(from);
            if path.is_empty() || fight.move_entity(me, &path, &mut Quiet) <= 0 {
                return;
            }
        }
        fight.use_chip(me, a.item, target, &mut Quiet);
    }

    /// Attacks while something can hit an enemy from a cell within the MP left.
    fn attack_loop(&mut self, fight: &mut Fight<'_>, me: EntityId, items: &[Attack]) -> bool {
        let mut any = false;
        for _ in 0..12 {
            if !fight.entity(me).is_alive() {
                break;
            }
            let Some((attack, from, target)) = best_attack(fight, me, items) else {
                break;
            };
            let Some(here) = fight.entity(me).cell else {
                break;
            };
            if from != here {
                let reach = Reach::new(fight, here, fight.entity(me).mp());
                let path = reach.path(from);
                if path.is_empty() || fight.move_entity(me, &path, &mut Quiet) <= 0 {
                    break;
                }
            }
            let done = if attack.kind == leekwars_engine::catalog::AttackKind::Weapon {
                if fight.entity(me).weapon != Some(attack.item) {
                    fight.set_weapon(me, attack.item);
                }
                fight.use_weapon(me, target, &mut Quiet) > 0
            } else {
                fight.use_chip(me, attack.item, target, &mut Quiet) > 0
            };
            if !done {
                break;
            }
            any = true;
        }
        any
    }

    /// Gets closer to `target`: a teleport when it is far, then a walk.
    fn approach(
        &mut self,
        fight: &mut Fight<'_>,
        me: EntityId,
        target: EntityId,
        items: &[Attack],
        jumper: bool,
    ) {
        let (Some(here), Some(goal)) = (fight.entity(me).cell, fight.entity(target).cell) else {
            return;
        };
        let grid = fight.map.grid();
        let mp = fight.entity(me).mp();
        // A jump or teleport when far, or when no attack can be made from a walk (records: the
        // pumpkin jumps toward its target on most turns).
        if grid.distance(here, goal) as i32 > mp + 3
            || (jumper && best_attack(fight, me, items).is_none())
        {
            for a in items.iter().filter(|a| role(a) == Role::Move) {
                if fight.entity(me).tp() < a.cost || fight.entity(me).cooldown(a.item).is_some() {
                    continue;
                }
                let g = geometry_of(a);
                let mut best: Option<(u32, CellId)> = None;
                for i in 0..grid.len() {
                    let c = CellId(i as u16);
                    if !fight.map.is_available(c) || !geometry::can_target(&fight.map, &g, here, c)
                    {
                        continue;
                    }
                    let d = grid.distance(c, goal);
                    if d >= 1 && best.is_none_or(|b| d < b.0) {
                        best = Some((d, c));
                    }
                }
                if let Some((d, c)) = best
                    && d + 2 < grid.distance(here, goal)
                    && fight.use_chip(me, a.item, c, &mut Quiet) > 0
                {
                    break;
                }
            }
        }
        self.walk_toward(fight, me, target, 0);
    }

    /// Moves to the nearest cell within the MP left at 2 cells from every enemy (3 if none).
    fn step_back(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        let Some(here) = fight.entity(me).cell else {
            return;
        };
        let team = fight.entity(me).team;
        let foes: Vec<CellId> = fight
            .entities
            .iter()
            .filter(|e| e.team != team && e.is_alive())
            .filter_map(|e| e.cell)
            .collect();
        let grid = fight.map.grid();
        let reach = Reach::new(fight, here, fight.entity(me).mp());
        let mut best: Option<(u32, i32, CellId)> = None;
        for (c, d) in reach.cells() {
            let Some(near) = foes.iter().map(|&f| grid.distance(c, f)).min() else {
                return;
            };
            let rank = match near {
                2 => 0,
                3 => 1,
                _ => continue,
            };
            if best.is_none_or(|b| (rank, d) < (b.0, b.1)) {
                best = Some((rank, d, c));
            }
        }
        if let Some((_, d, c)) = best
            && d > 0
        {
            let path = reach.path(c);
            fight.move_entity(me, &path, &mut Quiet);
        }
    }

    /// Walks toward `target`, stopping `keep` cells short of contact at best.
    fn walk_toward(&mut self, fight: &mut Fight<'_>, me: EntityId, target: EntityId, keep: u32) {
        let (Some(here), Some(goal)) = (fight.entity(me).cell, fight.entity(target).cell) else {
            return;
        };
        let mp = fight.entity(me).mp();
        if mp <= 0 {
            return;
        }
        let grid = fight.map.grid();
        if grid.distance(here, goal) <= 1 + keep {
            return;
        }
        let reach = Reach::new(fight, here, mp);
        let mut best: Option<(i32, i32, CellId)> = None;
        for (c, d) in reach.cells() {
            let left =
                path_length(fight, c, goal, 40).unwrap_or(1000 + grid.distance(c, goal) as i32);
            if best.is_none_or(|b| (left, d) < (b.0, b.1)) {
                best = Some((left, d, c));
            }
        }
        if let Some((_, d, c)) = best
            && d > 0
        {
            let path = reach.path(c);
            fight.move_entity(me, &path, &mut Quiet);
        }
    }

    fn liberate(&mut self, fight: &mut Fight<'_>, me: EntityId) {
        let Some(from) = fight.entity(me).cell else {
            return;
        };
        let Some(a) = fight.catalog.chip(chips::LIBERATION) else {
            return;
        };
        let g = geometry_of(a);
        let team = fight.entity(me).team;
        let mut best: Option<(usize, CellId)> = None;
        for e in &fight.entities {
            if e.team == team || !e.is_alive() {
                continue;
            }
            let buffs = e
                .effects
                .iter()
                .filter(|&&k| {
                    let x = fight.effect(k);
                    x.caster != me && fight.entity(x.caster).team == e.team
                })
                .count();
            let Some(c) = e.cell else { continue };
            if buffs >= 2
                && geometry::can_target(&fight.map, &g, from, c)
                && best.is_none_or(|b| buffs > b.0)
            {
                best = Some((buffs, c));
            }
        }
        if let Some((_, c)) = best {
            fight.use_chip(me, chips::LIBERATION, c, &mut Quiet);
        }
    }
}

/// Engagement distance: beyond it the mob waits (Manhattan distance to the nearest enemy).
fn aggro_of(name: &str) -> u32 {
    match name {
        "nasu_seito" => 11,
        "nasu_warrior" => 13,
        _ => 60,
    }
}

fn is_pumpkin_side(name: &str, boss: Boss) -> bool {
    match name {
        "evil_pumpkin" | "hubbard" | "turban" | "warty" | "offspring" => true,
        "graal" => false,
        n if n.ends_with("_crystal") => false,
        _ => boss == Boss::FennelPumpkin,
    }
}

fn items_of(fight: &Fight<'_>, me: EntityId) -> Vec<Attack> {
    let e = fight.entity(me);
    e.weapons
        .iter()
        .filter_map(|&w| fight.catalog.weapon(w).cloned())
        .chain(
            e.chips
                .iter()
                .filter_map(|&c| fight.catalog.chip(c).cloned()),
        )
        .collect()
}

fn poisoned(fight: &Fight<'_>, me: EntityId) -> bool {
    fight
        .entity(me)
        .effects
        .iter()
        .any(|&k| fight.effect(k).kind == EffectType::Poison)
}

fn has_effect_of(fight: &Fight<'_>, who: EntityId, item: i32) -> bool {
    fight.entity(who).effects.iter().any(|&k| {
        fight
            .effect(k)
            .item
            .is_some_and(|i| i.id == item && !i.weapon)
    })
}

/// The nearest living enemy that can be hurt, with its Manhattan distance.
fn nearest_enemy(fight: &Fight<'_>, me: EntityId) -> Option<(EntityId, u32)> {
    let here = fight.entity(me).cell?;
    let team = fight.entity(me).team;
    let grid = fight.map.grid();
    fight
        .entities
        .iter()
        .filter(|e| e.team != team && e.is_alive() && !e.has_state(EntityState::Invincible))
        .filter_map(|e| Some((grid.distance(here, e.cell?), e.life, e.id)))
        .min()
        .map(|(d, _, id)| (id, d))
}

/// TP to keep for this turn's attack: the best attack's cost times the uses its TP allows
/// (per-turn use limit included), 0 when no enemy can be hit this turn. `jumper`: a mob that
/// jumps to attack (its jump or teleport on 28 % or more of its turns: the pumpkin, turbans,
/// offspring) keeps the TP for a jump and the attack after it.
fn attack_reserve_with(
    fight: &Fight<'_>,
    me: EntityId,
    items: &[Attack],
    jumper: bool,
    all_reaching: bool,
) -> i32 {
    let tp = fight.entity(me).tp();
    let Some((a, _, _)) = best_attack(fight, me, items) else {
        if !jumper {
            return 0;
        }
        // Out of reach but with a jump or teleport ready: keep the TP for it and the attack
        // after it (records: the pumpkin jumps, then casts lightning three times).
        let ready = |a: &&Attack| fight.entity(me).cooldown(a.item).is_none() && a.cost <= tp;
        let Some(mv) = items.iter().filter(|a| role(a) == Role::Move).find(ready) else {
            return 0;
        };
        let left = tp - mv.cost;
        let best = items
            .iter()
            .filter(|a| {
                role(a) == Role::Attack
                    && a.cost <= left
                    && fight.entity(me).cooldown(a.item).is_none()
            })
            .map(|a| {
                let mut uses = left / a.cost.max(1);
                if a.max_uses > 0 {
                    uses = uses.min(a.max_uses);
                }
                if a.cooldown > 0 {
                    uses = uses.min(1);
                }
                uses * a.cost.max(1)
            })
            .max()
            .unwrap_or(0);
        return if best > 0 { mv.cost + best } else { 0 };
    };
    let cost = a.cost.max(1);
    let mut uses = tp / cost;
    if a.max_uses > 0 {
        uses = uses.min(a.max_uses);
    }
    if a.cooldown > 0 {
        uses = uses.min(1);
    }
    if !all_reaching {
        return uses * cost;
    }
    // Then the other attacks that reach an enemy this turn, best first, with what is left
    // (records: the Evil Pumpkin, 22 TP, casts lightning, flash, plasma and thunder in one
    // turn; adrenaline, ready on 233 of its turns, on 35).
    let mut left = tp - uses * cost;
    let mut others: Vec<(f64, &Attack)> = items
        .iter()
        .filter(|b| role(b) == Role::Attack && b.item != a.item && b.cost > 0)
        .filter(|b| fight.entity(me).cooldown(b.item).is_none())
        .map(|b| {
            let (direct, other) = expected_parts(fight, me, b);
            ((direct + other) / f64::from(b.cost), b)
        })
        .collect();
    others.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut kept = uses * cost;
    for (_, b) in others {
        if b.cost > left || best_attack(fight, me, std::slice::from_ref(b)).is_none() {
            continue;
        }
        let mut n = left / b.cost;
        if b.max_uses > 0 {
            n = n.min(b.max_uses);
        }
        if b.cooldown > 0 {
            n = n.min(1);
        }
        kept += n * b.cost;
        left -= n * b.cost;
    }
    kept
}

/// The best attack this mob can make now: item, firing cell (within its MP), target cell.
fn best_attack(
    fight: &Fight<'_>,
    me: EntityId,
    items: &[Attack],
) -> Option<(Attack, CellId, CellId)> {
    let e = fight.entity(me);
    best_attack_at(fight, me, items, e.cell?, e.tp(), e.mp()).map(|(_, a, f, t)| (a, f, t))
}

/// [`best_attack`] from `here` with `tp` and `mp` left, with its score.
fn best_attack_at(
    fight: &Fight<'_>,
    me: EntityId,
    items: &[Attack],
    here: CellId,
    tp: i32,
    mp: i32,
) -> Option<(f64, Attack, CellId, CellId)> {
    let e = fight.entity(me);
    let team = e.team;
    let reach = Reach::new(fight, here, mp);
    let cells: Vec<(CellId, i32)> = reach.cells().collect();
    // Enemies with their shields: mobs hit where the damage gets through (records: Fennel
    // knights' flames land on unshielded leeks, absolute shield 0 at the median hit, while
    // three leeks in four carry one).
    let enemies: Vec<(CellId, i32, f64, f64)> = fight
        .entities
        .iter()
        .filter(|x| x.team != team && x.is_alive() && !x.has_state(EntityState::Invincible))
        .filter_map(|x| {
            Some((
                x.cell?,
                x.life,
                f64::from(x.stat(FightStat::AbsoluteShield).max(0)),
                f64::from(x.stat(FightStat::RelativeShield).clamp(0, 100)),
            ))
        })
        .collect();
    // The side's crystals while its Graal lives: no mob hits them then (records).
    let graal_lives = fight
        .entities
        .iter()
        .any(|x| x.team == team && x.is_alive() && x.name == "graal");
    let crystals: Vec<CellId> = fight
        .entities
        .iter()
        .filter(|x| {
            graal_lives && x.team == team && x.is_alive() && crystal_side(&x.name).is_some()
        })
        .filter_map(|x| x.cell)
        .collect();
    let roster = |id: EntityId| fight.entity(id).team;
    let mut best: Option<(f64, Attack, CellId, CellId)> = None;
    for a in items.iter().filter(|a| role(a) == Role::Attack) {
        let switch = i32::from(
            a.kind == leekwars_engine::catalog::AttackKind::Weapon && e.weapon != Some(a.item),
        );
        if a.cost + switch > tp
            || e.cooldown(a.item).is_some()
            || (a.max_uses != -1 && e.uses(a.item) >= a.max_uses)
        {
            continue;
        }
        let g = geometry_of(a);
        let (direct, other) = expected_parts(fight, me, a);
        // Area attacks may aim at a cell next to the enemy (records: a warrior's rockfall,
        // range 5–7, hits enemies at 1–4 cells through an empty cell).
        let radius = match g.area {
            leekwars_data::Area::Circle1 | leekwars_data::Area::X1 => 1,
            leekwars_data::Area::Circle2 | leekwars_data::Area::Plus2 => 2,
            leekwars_data::Area::Circle3 | leekwars_data::Area::Plus3 => 3,
            _ => 0,
        };
        let mut aims: Vec<(CellId, CellId, i32, f64)> = Vec::new();
        for &(victim, life, abs, rel) in &enemies {
            let through = if direct > 0.0 {
                (direct * (1.0 - rel / 100.0) - abs).max(0.0)
            } else {
                0.0
            };
            let value = through + other;
            // Fully absorbed hits are rare in the records (Fennel knights: 9 of 580).
            if value < 1.0 {
                continue;
            }
            for c in fight.map.grid().cells() {
                if fight.map.grid().distance(c, victim) <= radius {
                    aims.push((c, victim, life, value));
                }
            }
        }
        for &(target, victim, life, value) in &aims {
            for &(from, d) in &cells {
                if fight.map.grid().distance(from, target) > u32::from(a.max_range) {
                    continue;
                }
                if !geometry::can_target(&fight.map, &g, from, target) {
                    continue;
                }
                // Off the victim's cell, an area hit loses 20 % per cell (records, Evil Pumpkin:
                // turbans' and hubbards' lightning lands on the leek's own cell or next to it).
                let falloff = geometry::area_factor(g.area, target, victim, fight.map.grid());
                let score = value * falloff
                    - 4.0 * f64::from(d)
                    - f64::from(life) * 0.001
                    - if target == victim { 0.0 } else { 0.5 };
                if best.as_ref().is_some_and(|b| score <= b.0) {
                    continue;
                }
                if target != victim
                    && !geometry::area_cells(&fight.map, &g, from, target, Some(me), &roster)
                        .contains(&victim)
                {
                    continue;
                }
                if !crystals.is_empty()
                    && geometry::area_cells(&fight.map, &g, from, target, Some(me), &roster)
                        .iter()
                        .any(|c| crystals.contains(c))
                {
                    continue;
                }
                if best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, a.clone(), from, target));
                }
            }
        }
    }
    best
}

/// A jump that makes a better attack reachable: the landing cell and the jump's cost, when the
/// best attack after it beats the best one from here by a clear margin (records: the Fennel
/// King jumps on 23 % of its turns, then walks to an enemy and swings Excalibur).
fn jump_plan(fight: &Fight<'_>, me: EntityId, items: &[Attack]) -> Option<(CellId, i32)> {
    let e = fight.entity(me);
    let here = e.cell?;
    let (tp, mp) = (e.tp(), e.mp());
    let jump = items.iter().find(|a| a.item == chips::JUMP)?;
    if tp < jump.cost || e.cooldown(jump.item).is_some() {
        return None;
    }
    let now = best_attack_at(fight, me, items, here, tp, mp).map_or(0.0, |b| b.0.max(0.0));
    let g = geometry_of(jump);
    let grid = fight.map.grid();
    let mut best: Option<(f64, CellId)> = None;
    for c in grid.cells() {
        if c == here || !fight.map.is_available(c) || !geometry::can_target(&fight.map, &g, here, c)
        {
            continue;
        }
        if let Some((score, ..)) = best_attack_at(fight, me, items, c, tp - jump.cost, mp)
            && score > now + 150.0
            && best.is_none_or(|b| score > b.0)
        {
            best = Some((score, c));
        }
    }
    best.map(|(_, c)| (c, jump.cost))
}

impl NativeAis for MobAis {
    fn plays(&self, entity: EntityId) -> bool {
        self.mobs
            .get(usize::from(entity.0))
            .copied()
            .unwrap_or(false)
    }

    fn play_turn(&mut self, fight: &mut Fight<'_>, entity: EntityId) -> i64 {
        if fight.entity(entity).kind == EntityType::Mob {
            self.turn(fight, entity);
        }
        0
    }

    fn take_says(&mut self) -> Vec<(EntityId, String)> {
        std::mem::take(&mut self.says)
    }
}

impl Controller for MobAis {
    fn play_turn(&mut self, fight: &mut Fight<'_>, entity: EntityId) {
        if self.plays(entity) {
            self.turn(fight, entity);
        }
    }
}
