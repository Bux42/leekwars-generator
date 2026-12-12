# Turns, entities and the fight loop

Clean-room rules for the fight lifecycle of the official generator: entities and their
characteristics, the play order, one entity's turn, deaths, the end of the fight, summons and the
special entities, and every random draw that is not part of an attack. Map generation, placement
and the start-order draw are in [Fight setup](../setup.md); the action codes are in the
`leekwars-core` fight-log table (`docs/fightlog.md`). Attack and effect formulas are only touched
where the turn loop depends on them.

Citations are `File.java:line` relative to
`upstream/leek-wars-generator/src/main/java/com/leekwars/generator/` (`State`, `Entity`,
`Order`, `StartOrder`, `Team`, `Stats` are in `state/`; `Fight` in `fight/`; `Effect*` in
`effect/`; `Action*` in `action/`). **Open:** marks something the source leaves ambiguous or that
depends on the hosting server.

The source checked is the version that writes `"version": 1` in the log (`Actions.java:24`), which
is also what the real fight records carry. Version 1 means periodic effects (poison, aftereffect,
heal over time) count their duration on their *target's* turn (see §4.3).

## 1. Identifiers and conventions

1. **Fight id (`fid`)**: every entity gets the next value of a fight-wide counter starting at 0
   (`State.java:1684`). Starting entities are numbered in insertion order, team by team, in the
   order the scenario lists them (`State.java:526`, `Generator.java:209-233`); summons take the
   next free number when created (`State.java:1555`). Every entity reference in the action log is
   a `fid`.
2. **Real id**: the database id (`getId`). Leeks keep theirs; a summon's real id is `-fid`
   (`State.java:1556`). The `dead` map of the report is keyed by real id (`State.java:1788-1796`);
   the `ops` map by `fid` (`Actions.java:79-83`).
3. The `leeks` array of the log is **not indexed by `fid`**: it lists starting entities in play
   order, then summons in creation order, and each entry carries its `fid` in `id`
   (`State.java:781-786`, `State.java:1580`). (Checked on the corpus: the first entry is the first
   to play.) The fight-log table in `leekwars-core` says "indices in `data.leeks`"; the reference is
   the `id` field.
4. **Teams** are numbered from 0 in the engine. The log's `team` field and the report's `winner`
   are engine team + 1 (`Actions.java:115`; corpus: winner 0 = draw, 1/2 = teams, BR winners up
   to the team count). In a battle royale every entity is its own team, numbered in insertion
   order (`State.java:533-535`).
5. **Fight types** (`State.type`, the `type` of a record): 0 solo, 1 farmer, 2 team, 3 battle
   royale, 4 boss, 5 war, 6 chest hunt, 7 colossus (`State.java:88-94`, `Fight.java:66`). Boss (4)
   and war (5) have no rule of their own in the engine: they follow the generic two-sided rules.
   **Context** (0 test, 1 challenge, 2 garden, 3 tournament, 4 AI tournament, 5 BR;
   `State.java:80-85`) only matters for chests (§6.3) and the map theme.
6. Iteration order over "all entities by fid" (fight start, `say` delivery, propagation
   neighbours) is a Java `HashMap<Integer, …>` whose keys are small, dense, non-negative fids: it
   yields ascending `fid` (`State.java:180`). Iteration "over all entities" through the teams
   (`State.java:632-649`) is team 0's list, then team 1's, … each in insertion order, summons
   appended at the end of their team's list when created (`State.java:1562`).

## 2. Entities and characteristics

### 2.1 Kinds

`type` in the log and `getType()` (`Entity.java:49-56`):

| Value | Kind | Class |
|---|---|---|
| 0 | leek | `leek/Leek.java` |
| 1 | bulb (summon) | `entity/Bulb.java` |
| 2 | turret | `turret/Turret.java` |
| 3 | chest | supplied by the host (`EntityInfo.customClass`) |
| 4 | mob (boss fights) | supplied by the host |
| 5 | plant (summon whose template has the ROOTED state) | `entity/Bulb.java:52-57` |

The scenario can only instantiate leeks, bulbs and turrets by itself (`EntityInfo.java:27-31`,
`EntityInfo.java:259`); chests and mobs come with a server-side class. **Open:** their exact
behaviour (chest loot, mob AI, any override of the hooks below) is not in this source; the base
class gives a chest an empty loot (`Entity.java:1525-1527`).

### 2.2 Stored values

Each entity holds (`Entity.java:105-207`):

- `base`: an 18-slot integer stat vector indexed by stat id: 0 life, 1 TP, 2 MP, 3 strength,
  4 agility, 5 frequency, 6 wisdom, 9 absolute shield, 10 relative shield, 11 resistance,
  12 science, 13 magic, 14 damage return, 15 power, 16 cores, 17 RAM (`Entity.java:59-74`,
  `Stats.java:9`). Ids 7 and 8 are unused.
- `buff`: the same vector, the sum of the stat deltas of the effects currently on the entity.
- `life` (current life) and `maxLife` (`mTotalLife`): plain integers, **not** stats. `base[life]`
  is only the starting life.
- `usedTP`, `usedMP`: spent this turn.
- `effects` (effects on the entity, in application order) and `launched` (effects this entity
  cast, on any target, in application order).
- `cooldowns`: chip id → remaining count (ordered map, `Entity.java:145`).
- `states`: the set of states (invincible, static, rooted…) derived from the effects.
- `saysThisTurn`, `showsThisTurn`, `itemUses` (per-turn counters).

### 2.3 Computed characteristics

1. Any characteristic `s` = `base[s] + buff[s]` (`Entity.java:724-726`). There is no clamping:
   a characteristic can be negative.
2. TP available = `base[TP] + buff[TP] − usedTP`; MP likewise (`Entity.java:784-790`).
3. `buff` is maintained two ways that must stay equivalent:
   - incrementally: when an effect is applied it adds its delta to `buff` at once
     (`Entity.java:1125-1129`), e.g. a strength buff of value `v` adds `+v` to strength
     (`EffectBuffStrength.java`), a TP shackle `−v` to TP (`EffectShackleTP.java`);
   - fully: on every effect removal and after death, `buff` and `states` are rebuilt as the sum
     of the remaining effects' own stat vectors and states (`Entity.java:1113-1123`,
     `Entity.java:1138-1144`).
   When an application stacks into an existing effect, the existing effect's vector grows by the
   new value with the sign of each of its non-zero stats (`Effect.java:381-387`).
4. "Relative" vs "raw" effects differ only in how the value is computed: relative ones scale with
   a caster characteristic (strength buffs with science, shields with resistance, shackles with
   `max(0, magic)`, damage return with agility…), raw ones (`RAW_BUFF_*`, `RAW_*_SHIELD`) do not.
   The resulting delta is stored the same way. Formulas belong to the effects specification.
5. **Max life** changes only through: vitality and nova vitality (`+v`,
   `Entity.java:699-707`), erosion on damage (`maxLife −= erosion`, floor 1,
   `Entity.java:831-833`), the colossus multiplier (§7.6) and resurrection (§5.4).
6. **Life** goes down through `removeLife` (§5.1) and up through `addLife`, which clamps to
   `maxLife − life` and ignores negatives (`Entity.java:978-986`).
7. An entity is dead iff `life ≤ 0` (`Entity.java:816-818`).

### 2.4 Construction

- A scenario entity starts with `base` from its record; `life = maxLife = base[life]`; `used = 0`;
  `dead: true` in the scenario forces `life = 0` (`EntityInfo.java:266-321`).
- Weapons are added in list order; chips in list order but only while the number of distinct
  chips held is below the current RAM characteristic — extra chips are silently dropped
  (`Entity.java:1308-1314`).
- Summons: §7.1.

### 2.5 Entity snapshot in the log

For each entity the `leeks` array holds an object written once (`Actions.java:89-133`):

`id` (fid), `level`, `skin`, `hat` (null if ≤ 0), `metal`, `face`, `life` (current), `strength`,
`wisdom`, `agility`, `resistance`, `frequency`, `science`, `magic`, `cores`, `ram` (each
`base + buff`), `tp`, `mp` (available, so `base + buff − used`), `team` (engine team + 1), `name`,
optional `pseudonym` (anonymous fights), `cellPos` (cell or null), `farmer`, `type`,
`orientation`, `summon`, and for summons `owner` (summoner fid) and `critical` (summoned on a
critical); for leeks `equipment` (`weapons`, `chips`, `components` with optional improvement
`stats`, optional `loadout` name) (`Actions.java:140-160`). Max life is not written: the replayer
takes the snapshot `life` as the starting max life.

Starting entities are snapshotted after the `beforeFight()` hooks, in play order, before
`START_FIGHT` (§3 step 9). A summon is snapshotted at creation, after its cell is set and before
its permanent states and the colossus multiplier are applied, so its snapshot holds base values
(`State.java:1577-1580`).

## 3. Fight start

`Fight.startFight` (`Fight.java:191-271`), after the scenario entities were added
(`Generator.java:209-233`):

1. **Checks**: fewer than 2 teams, or team 0 or team 1 empty, aborts the fight (in a tournament
   the non-empty side is declared winner) (`Fight.java:318-341`).
2. **State init** (`State.java:677-725`), all from the fight RNG, see [setup](../setup.md):
   obstacle count `int(30, 80)` (`State.java:697`), map and placement (`State.java:699`), start
   order (`State.java:702`, one draw per team). The start order contains every entity, but only
   living ones enter the play order (`State.java:744-749`).
3. **Initial cooldowns** (`State.java:713-722`): for every chip of the game with an initial
   cooldown `ic > 0`, every entity of every team (dead or alive, whether or not it holds the chip)
   gets cooldown `ic + 1` on it — on the team instead if the chip has a team cooldown. Entity
   cooldowns tick at the start of each own turn and an entry is dropped when it is ≤ 1 before the
   tick (§4.3 step 3), so the chip becomes usable on turn `ic + 1`. (No chip in the data has both
   a team cooldown and an initial cooldown; with team cooldowns, which tick per round, it would
   become usable on turn `ic + 2`.)
4. State is now RUNNING (`State.java:724`).
5. **For each entity in ascending fid** (`Fight.java:195-212`): build its AI, seed the AI's own
   RNG (§8.4), then `entity.startFight()`. Only turrets do something here: they receive their
   permanent STATIC state, which logs an `ADD_CHIP_EFFECT`
   `[302, 0, effId, fid, fid, 59, 11, -1, 16]` (`Turret.java:11-18`, `Entity.java:1647-1649`).
   These effect actions are therefore the first actions of the log, **before** `START_FIGHT`
   (confirmed on team fights of the corpus).
6. **`beforeFight()` hooks**, for each entity in start order (dead ones included) whose AI is
   valid and defines it (`Fight.java:216`, `Fight.java:371-389`). Fight actions (move, use, say,
   show, lama…) are refused during hooks (`EntityAI.java:230-238`); `setLoadout()` may change the
   leek's stats, chips, weapons and components and resets `life = maxLife = base[life]`
   (`Entity.java:558-663`). An AI error in a hook logs `[1002, fid]` (`EntityAI.java:712-737`),
   also before `START_FIGHT`. The hook spends the operation budget of turn 1
   (`EntityAI.java:243-247`, `EntityAI.java:743`).
7. AI budgets are recomputed from the (possibly new) cores and RAM (`Fight.java:221-225`).
8. **Start order refresh**: if any entity's frequency differs from the one used in step 2, the
   start order is drawn again from scratch (new draws, play order rebuilt, turn back to 1)
   (`State.java:761-772`).
9. **`recordInitialState`** (`State.java:780-804`):
   1. a snapshot per entity in start order (§2.5);
   2. the map (`Actions.java:162-194`);
   3. `[0]` `START_FIGHT` (the team sizes it is built with are not written,
      `ActionStartFight.java`);
   4. colossus fights: multiplier 3 applied to every entity of team 1 (§7.6);
   5. *start effects*: for each entity in start order, each host-supplied `{type, value}` pair
      becomes an infinite (`turns = −1`), stackable, irreducible effect cast by the entity on
      itself (`State.java:808-812`). **Open:** which fights carry start effects is decided by the
      server; the scenario JSON never sets them (`EntityInfo.java:76-78`).
10. The turn loop (§4) starts at turn 1. No `NEW_TURN` is logged for turn 1.

## 4. Play order and the turn loop

### 4.1 The play order (`Order`)

A list of entities, a cursor `pos` (starts at 0) and a turn counter `turn` (starts at 1)
(`Order.java:8-15`).

- `current` = the entity at `pos`, or none if `pos < 0` or `pos ≥ len` (`Order.java:62-67`).
- `next`: `pos += 1`; if `pos ≥ len`: `turn += 1`, `pos = pos mod len`, and report a wrap
  (`Order.java:77-85`).
- `insertAfterSummoner(owner, e)`: if `owner` is in the list, insert `e` right after it;
  otherwise do nothing — the summon then never plays (`Order.java:30-35`). `pos` is **not**
  adjusted (§7.1 note).
- `insertAt(i, e)`: insert at index `i`; if `i ≤ pos`, `pos += 1` (`Order.java:37-44`).
- `remove(e)`: if present at index `i`: if `i ≤ pos` then `pos −= 1`; remove it
  (`Order.java:46-60`). Removing the current entity at index 0 leaves `pos = −1`; the next `next`
  brings it to 0 without a wrap, so the turn counter is not touched.

Entities enter the order: at start (living ones, start order); summons right after their summoner
(§7.1); resurrected entities (§5.4). They leave it only by dying (§5.1). Turrets, chests, mobs and
plants all play turns like the others.

### 4.2 Main loop

`Fight.java:236-248`, `State.java:1112-1145`:

1. While `turn ≤ maxTurns` (64 unless the scenario says otherwise, `State.java:99`,
   `Scenario.java:27`) and the fight is running:
   1. play the turn of `current` (§4.3);
   2. if `current` is now none (empty order), the fight finishes.
2. At the end of each entity turn (`State.endTurn`):
   1. if the fight is over (§6.1), mark it finished — nothing else (no `next`, no `NEW_TURN`);
   2. otherwise `next`; on a wrap:
      1. if `turn ≤ maxTurns` and differs from the last announced turn: log `[6, turn]`
         `NEW_TURN`, remember it as the last turn, then the battle-royale power (§7.7) and the
         colossus step (§7.6);
      2. in every case, every team's team cooldowns tick (§4.4).
3. After the loop, if `turn > maxTurns` the fight is finished (draw by turns, unless §6.2 finds
   a winner). With the default 64 the last turn played and logged is 64 and the counter ends at
   65 (`State.java:1861-1865`).

The report's `duration` is `max(1, last announced turn)`.

### 4.3 One entity's turn

`Fight.java:391-441`, `Entity.java:999-1074`. Let `E` = current.

1. Log `[7, E]` (`LEEK_TURN`).
2. Every plant forgets that `E` already woke it (§7.3) (`State.java:1103-1110`).
3. **Cooldowns**: unless `E` is an awakening plant, each of `E`'s own chip cooldowns: if
   `≤ 1` remove it, else decrement it (`Entity.java:1005-1007`, `Entity.java:1296-1306`). Team
   cooldowns do not tick here.
4. **Periodic effects on `E`** (poison, aftereffect, heal over time — the `PeriodicEffect`
   subclasses), over a copy of `E.effects`, in list order (`Entity.java:1011-1024`):
   1. apply its tick (below);
   2. if `E` is now dead, stop the whole start of turn here (step 5 is skipped);
   3. unless the effect is infinite (`turns = −1`): `turns −= 1`; if it reaches 0, remove it from
      its caster's launched list and from `E`, logging `[303, effId]` `REMOVE_EFFECT`
      (`Entity.java:1163-1171`). A decrement that does not remove logs nothing.

   Ticks (detailed in the effects spec):
   - poison (`EffectPoison.java:30-49`): `d = min(value, life)`, 0 if `E` is INVINCIBLE; if
     `d > 0`: erosion `round(d × rate)`, log `[110, E, d, erosion]`, damage credited to the
     poison's caster, then the poison and nova passives of `E`;
   - aftereffect (`EffectAftereffect.java:28-41`): nothing if INVINCIBLE; else
     `value = min(value, life)` (the stored value shrinks), log `[111, E, value, erosion]` even
     when 0, damage;
   - heal over time (`EffectHeal.java:30-40`): nothing if UNHEALABLE; else log
     `[103, E, h]` with `h = min(value, maxLife − life)` even when 0, then heal.
5. **Effects `E` cast** (non-periodic only), over `E.launched` in list order
   (`Entity.java:1026-1045`): unless infinite, `turns −= 1`; when `turns` is 0, remove it from its
   target (logging `[303, effId]`, target's `buff` rebuilt) and from `E.launched`. So a
   non-periodic effect lasts until its caster's N-th next turn start, wherever it was cast.
6. If `E` died during steps 3–5: no AI, no end of turn, **no `END_TURN`**; go to step 9.
7. **AI** (`Fight.java:415-436`):
   - an awakening plant runs nothing on its turn;
   - a valid AI runs its turn (`EntityAI.java:516-637`). Any user error logs `[1002, E]` at the
     moment it happens and ends the turn's AI. If `E` dies through its own chip or weapon use, the
     AI is stopped silently (`ChipClass.java:86-88`, `WeaponClass.java:37-39`); after a death any
     further use is refused because `E` is no longer `current` (`State.java:627-630`). An
     out-of-memory error disables the AI for the rest of the fight;
   - an invalid AI with an AI equipped (missing file, compile error, disabled) logs `[1002, E]`
     every turn (`Fight.java:428-435`); an entity with no AI at all just passes.
8. **End of turn**, even if `E` died during step 7 (`Fight.java:437-438`, `Entity.java:1049-1074`):
   1. `usedTP = usedMP = 0`; say/show counters and per-item use counts reset;
   2. **propagation**: for each effect on `E` with a propagation distance `p > 0`, in list order:
      draw one fight-RNG double `jet` (always, even with no neighbour); then for each other
      entity in ascending fid within distance `p` of `E` (dead entities are at distance 999,
      `Entity.java:1512-1515`), skipping those that already carry an effect of the same item when
      the propagation is not replaceable, create the effect again on it: same effect type,
      turns and base values as the item's second effect (the first one describes the
      propagation), area factor 1, target count 0, same critical flag, caster = original caster,
      same `p` (so it propagates further), same `jet`, stackable if the propagation says so
      (`Entity.java:1060-1073`). The created effects log their own actions here;
   3. log `[8, E, tp, mp]` `END_TURN` with `tp`/`mp` = `E`'s **available TP and MP after the
      reset**, i.e. its full current TP and MP characteristics (`ActionEndTurn.java`), not what
      was left. (Corpus: a leek with 25 TP and a +5 TP buff logs 30.) For an entity that died
      during its AI, effects are gone, so these are its base TP/MP.
9. `State.endTurn` (§4.2 step 2).

### 4.4 Cooldowns

- After a chip is used with cooldown `c ≠ 0`, the caster (or its team, for team-cooldown chips)
  gets entry `c`, or 66 (`MAX_TURNS + 2`) if `c = −1` (`State.java:1695-1704`,
  `Entity.java:1317-1320`, `Team.java:106-109`). A chip is unusable while an entry exists.
- Entity entries tick at the start of each own turn (§4.3 step 3); plants with an awakening zone
  tick at each awakening instead (§7.3). Team entries tick at every round wrap
  (`State.java:1140-1142`). In both cases a chip used on turn `t` with cooldown `c` is usable
  again on turn `t + c`.
- Cooldowns survive death and resurrection.

## 5. Deaths

### 5.1 Dying

`removeLife(pv, erosion, attacker, …)` (`Entity.java:820-846`): ignored on a dead entity;
negative values become 0; `pv` is capped at `life`; `life −= pv`; `maxLife −= erosion` (floor 1).
If `life ≤ 0` afterwards:

1. **`onPlayerDie(victim, killer = attacker, item)`** (`State.java:846-891`):
   1. remove the victim from the play order (§4.1) and from the map (its cell becomes empty and
      it has no cell);
   2. log `[5, victim]`, or `[5, victim, killer]` when there is a killer;
   3. battle royale with a killer: the killer gets power (§7.7);
   4. a chest never resurrected: outside challenge context, log `[15, killer, chest, loot]`
      `OPEN_CHEST` (`loot` an object resource id → quantity); in every context the killer gets an
      infinite stackable irreducible raw power buff of 10 (chest level 100), 50 (level 200) or
      100 (any other level). **Open:** a chest killed with no killer would crash the Java engine;
      chests appear only where a killer exists.
   5. if the victim is not a summon: every *living* teammate runs its "ally killed" passives
      (weapon passive `ALLY_KILLED_TO_AGILITY`);
   6. if there is a killer: its "kill" passives (`KILL_TO_TP`) (`Entity.java:901-908`).
2. **`die()`** (`Entity.java:1084-1111`):
   1. `life = 0`;
   2. every effect the victim cast is removed from its target, front of the list first, each
      logging `[303, effId]` (poisons included: they stop);
   3. every effect on the victim is dropped **without** a log (the replayer clears them);
   4. `buff` and `states` rebuilt (all zero);
   5. each *living* summon whose summoner is the victim, in team-list order: `onPlayerDie(summon,
      no killer)` (so `[5, summon]`), then the summon's own `die()` — recursively.

So a typical death reads: damage action, `[5, victim, killer]`, BR/chest actions, removal of the
victim's cast effects, then `[5, summon]` and its removals for each summon.

Credit: the killer is the `attacker` given to `removeLife`: the user of a weapon or chip, the
caster of a poison or aftereffect, and so on (per effect). Summons dying with their summoner have
no killer.

### 5.2 `KILL` action

The kill effect (`EffectKill.java:10-18`) logs `[11, target, target]` — the first argument is the
target's fid, not the caster's (the Java action takes the caster but stores the target twice,
`ActionKill.java:12-15`) — then removes all the target's life with the caster as attacker, so the
`PLAYER_DEAD` that follows carries the caster.

### 5.3 What dies with whom

- Summons die with their summoner (§5.1 step 2.5); plants included.
- The summoner's death removes the effects it cast; effects cast by its summons are removed when
  the summons die.
- Nothing else dies with a leek. A turret's death kills nobody but kills its team (§6.1).

### 5.4 Resurrection

`State.resurrectEntity` / `State.resurrect` (`State.java:1493-1543`, `State.java:1623-1641`).
After the checks and the critical draw, `[12, chip, cell, result]` is logged, then:

1. **Order position**: if the entity is a summon whose summoner is in the play order, insert it
   right after the summoner; otherwise insert it just before the first entity that follows it in
   the *start order* and is alive, or at the end if none (`State.java:1644-1652`) — with the
   `insertAt` cursor adjustment, so it plays this round only if that place is still ahead.
2. **Life** (`Entity.java:1379-1388`): Awakening chip (415): `life = maxLife`. Other chips:
   `maxLife = max(10, round(maxLife × 0.5 × f))` with `f = 1.3` on a critical else 1, then
   `life = maxLife / 2` (integer division). Resurrection count += 1.
3. Its end-of-turn reset runs (§4.3 step 8.1–8.2; it has no effects, so no propagation).
4. Placed on the cell; log `[105, caster, entity, cell, life, maxLife]`.
5. Permanent states (turret STATIC, plant ROOTED…) and start effects are applied again, logging
   their effects.
6. The chip's cooldown is set.
7. Awakening (chip 415): the entity also gets an INVINCIBLE state effect cast by the resurrector,
   with `turns = −1` (`State.java:1535-1538`). **Open:** an infinite invincibility looks
   unintended; check a corpus fight with Awakening before relying on it.
8. TP paid.

Summon limit: resurrecting a summon fails if its team already has 8 living summons.

## 6. End of fight

### 6.1 When the fight stops

Checked only at the end of an entity's turn (§4.2), never mid-turn: an AI keeps playing after the
last enemy died, and its `END_TURN` is logged.

- **Team dead** (`Team.java:78-92`): a team is dead if any of its turrets is dead; otherwise it
  is dead iff it has no living non-turret entity (summons count as living members).
- **Generic** (`State.java:916-925`): the fight is over when fewer than two teams are alive among
  the teams that contain no chest.
- **Chest hunt** (`State.java:906-914`): over when no team containing a chest is alive, or when
  no chest-free team is alive.
- The turn limit (§4.2 step 3).

### 6.2 Winner

Before computing it, every summon (living or dead) is removed from its team and from the entity
table (`Fight.java:251-255`, `State.java:1613-1621`), so summons count neither for the winner nor
in the `dead` report.

`computeWinner(drawCheckLife)` (`Fight.java:273-316`), result as an engine team or a code:

1. **Chest hunt**: `−2` ("every surviving player wins") if no chest team is alive, else `−1`.
2. **Others**: count the teams that are alive (§6.1) and contain no chest; exactly one → that
   team; otherwise `−1` (draw).
3. **Life tie-break**, only if the result is `−1` and the scenario asks for it
   (`Scenario.drawCheckLife`): each team's life is the sum of the current life of its members that
   are neither summons nor turrets (dead members count 0, chest teams included,
   `Team.java:169-177`); the team with the strictly highest total wins; a tie for the maximum
   stays `−1`.

Report: `winner` = engine result + 1 for a team, 0 for a draw (`Generator.java:242`; mapping
done by the server, confirmed on the corpus). **Open:** how the server turns the chest-hunt `−2`
into the report (the corpus has chest hunts with winner 1); and which fights set
`drawCheckLife` (the corpus has tournament draws at turn 64, so it is not always on).

A draw happens at the turn limit with two or more teams alive, or when the last members of all
teams die in the same turn (e.g. a kill and a damage return).

### 6.3 After the winner

1. `afterFight()` hooks, in start order, dead entities included (`Fight.java:260`); they cannot
   act; an error logs `[1002, fid]` after the last turn's actions. The hook has 1,000,000 extra
   operations (`EntityAI.java:240-241`).
2. Report: `{version: 1, leeks, map, actions, dead, ops}` (`Actions.java:61-77`); `dead` maps
   each remaining (non-summon) entity's real id to whether it is dead.

## 7. Special entities and fight types

### 7.1 Summons (bulbs and plants)

Creation, from a summon chip (`State.java:1423-1491`, `Fight.java:485-504`):

1. Failure codes, checked in this order, nothing consumed: caster cannot act or the chip has no
   summon effect `−1`; cost > TP `−2`; cooldown `−3`; out of range/sight `−4`; target cell not
   free `−4`; 8 living summons already in the caster's team `−5`; caster STERILE
   `USE_INVALID_STATE`. Max uses per turn are not checked and summon chips do not count a use.
2. Critical draw (fight RNG, `agility / 1000`), log `[12, chip, cell, result]` (1 success,
   2 critical), the caster's "on critical" passives (§8.2).
3. Create the summon (`State.java:1553-1587`): next fid, real id `−fid`, the caster's team (team
   list appended), entity table, play order **right after the summoner** (§4.1), the remaining
   initial cooldowns (§7.2), its cell, its snapshot (§2.5, `critical` flag).
4. Log `[9, summoner, summon, cell, result]` `SUMMON`.
5. The template's permanent states as infinite irreducible ADD_STATE effects cast on itself
   (`entity/Bulb.java:39-45`).
6. Colossus fights: if the summon is in team 1, it receives the current multiplier (§7.6).
7. Chip cooldown set, TP paid.
8. Its AI is attached (the closure given to `summon()`, or none), its birth turn set; then plant
   triggers: the summon appearing in a plant's zone wakes that plant, and a new awakening plant is
   woken by every entity already in its zone (§7.3).

Stats (`bulbs/BulbTemplate.java:132-161`): with `c = min(300, summonerLevel) / 300` (double) and
`m = 1.2` on a critical else 1, each of life, strength, wisdom, agility, resistance, science,
magic, TP, MP is `trunc((min + floor((max − min) × c)) × m)` from the template's `[min, max]`.
Frequency 0, cores 1, RAM 6, level = the chip's level, skin = template id, hat 0, name = template
name (or the name given to `summon()`, cut to 20 UTF-16 units). Chips: the template's, at most 6
distinct (RAM). Type 5 (plant) if the template has the ROOTED state, else 1.

Lifetime: a summon plays its own turns (§4.3) right after its summoner, from the turn it is born
(it is inserted after the current entity, so it plays in the same round). A bulb's AI is a
closure of its summoner's AI and runs with the summoner's operation budget and RNG
(`fight/entity/BulbAI.java:30-71`); with no closure the bulb only passes. Summons die with their
summoner (§5.1) and are removed at the end of the fight (§6.2).

**Open:** if the summoner is not in the play order (a plant summoning during an awakening, or any
caster that is not `current`), the summon is never inserted and never plays; and if the summoner
sits before the cursor, the insertion shifts the current entity without moving the cursor. Neither
case seems reachable with current items.

### 7.2 Initial cooldowns of summons

`State.java:1599-1611`: for each chip without team cooldown whose initial cooldown `ic` is at least
the current turn `t`, the summon gets cooldown `ic + 2 − t`. It is usable from turn `ic + 1`, the
same as for starting entities.

### 7.3 Plants and awakening

A plant whose template has a zone radius `z > 0` is an *awakening plant*
(`bulbs/BulbTemplate.java:184-192`). Plants with zone 0 (Prototaxite) are rooted summons that play
normal turns.

- On its own turn an awakening plant gets `LEEK_TURN`, the start-of-turn steps except the cooldown
  tick, no AI, then the end of turn and `END_TURN` (`Fight.java:411-415`).
- **Trigger**: an entity *enters* the zone when it steps from a cell at distance `> z` from the
  plant to a cell at distance `≤ z` (Manhattan), or appears there (summon, `from` = none)
  (`State.java:939-956`). Entering:
  - by walking: `moveEntity` pays all MP for the path first, then cuts the path at every step that
    enters the zone of an awakening plant this entity has not woken yet; each piece is logged as
    its own `[10, entity, lastCell, piece]`, the entity is moved, and plants are checked for that
    step; the remaining path continues unless the walker died (`State.java:1296-1345`);
  - by sliding (push, attract, repel): each crossed cell counts, checked after the whole slide
    (`State.java:965-994`);
  - by teleport or inversion: the start and end cells only (`State.java:1357-1417`).
- For each living awakening plant other than the mover, in all-entities order (§1.6), that the
  move enters and that this mover has not woken since the mover's own last turn start: **awaken**
  it (`State.java:1062-1096`):
  1. record that the mover woke it (until the mover's next turn start, §4.3 step 2);
  2. the plant's cooldowns tick once; its TP are refilled (`usedTP = 0`; MP untouched);
  3. log `[17, plant, trigger, tp]` `PLANT_AWAKE` with the plant's TP after the refill;
  4. its AI runs (closure of its summoner, receiving the trigger's fid as first argument), with a
     fresh operation counter whose spending is then added back to the summoner's counter
     (`BulbAI.java:44-68`). It may act (chips) although it is not `current` (`State.java:627-630`);
  5. log `[18, plant]` `PLANT_ASLEEP`, always, even if it had no AI or an error occurred.
- No awakening can start during another (non-reentrant) (`State.java:945`).
- A newly planted awakening plant is woken by each living entity already in its zone, in
  all-entities order (`State.java:1040-1054`).

**Open:** the trigger is not rechecked between plants: a mover killed by the first plant still
wakes the next plants of the same step.

### 7.4 Turrets

Type 2 (team fights). Permanent STATIC state from the fight start (§3 step 5), reapplied on
resurrection; they play turns with a team AI. A team whose turret dies is dead (§6.1). Turrets
are excluded from team life totals (`Team.java:169-177`).

### 7.5 Chests, mobs, bosses

- Chests: type 3, placement in [setup](../setup.md). A team that contains a chest never counts as
  an alive team for the end of fight (§6.1). Their death: §5.1 step 1.4. In a chest hunt the fight
  ends when all chests are open (§6.1, §6.2).
- Mobs: type 4, boss fights (type 4) on fixed maps, AI owned by farmer 0
  (`Generator.java:215`). They play normal turns; their behaviour is the server's class and AI.
  `getMobType` returns their skin.

### 7.6 Colossus

Type 7 (`State.java:790-798`, `State.java:1129-1137`, `effect/EffectMultiplyStats.java`):

- After `START_FIGHT`, the multiplier `k = 3` is applied to every entity of team 1; at each
  `NEW_TURN` with `turn mod 5 = 1` (turns 6, 11, …, 61) `k += 1` and it is reapplied to the living
  entities of team 1; a summon joining team 1 gets the current `k` (§7.1 step 6).
- Applying `k`: an infinite, non-stackable, irreducible `MULTIPLY_STATS` (62) effect cast by the
  entity on itself, value `k`. Being non-stackable it first removes the previous one
  (`[303, oldId]`), then:
  1. for strength, agility, resistance, wisdom, science, magic, frequency, TP, MP: delta
     `base[s] × (k − 1)` added if positive;
  2. life: with `L = base[life]`, if `maxLife ≤ L` (first application) add `L × (k − 1)` to max
     life, else add `L`; then heal up to `round(maxLife × oldRatio)` where `oldRatio = life /
     maxLife` before the change (no log for this heal);
  3. log `[302, 0, effId, e, e, 62, k, -1, 16]`.

### 7.7 Battle royale power

- At each `NEW_TURN` (turns 2…64) every living entity, in all-entities order, gets +2 power: an
  infinite stackable irreducible `RAW_BUFF_POWER` (52) effect cast on itself. The first one logs
  `[302, 0, effId, e, e, 52, 2, -1, 16]`, later ones stack into it and log `[14, effId, 2]`
  (`State.java:1147-1153`).
- On a kill with a killer: the killer gets `2` (summon victim) or `10`, plus half (integer
  division) of the value of the victim's first power effect that comes from no item — in practice
  its accumulated BR power — the same way (`State.java:856-864`), logged right after
  `PLAYER_DEAD`. Since the killer's own BR power has the same shape, it stacks (`[14, …]`).

### 7.8 Other fight types

Solo, farmer, team, boss and war use the generic rules. Team fights add turrets.

## 8. Random draws outside attacks and effects

All fight draws use the generator of [setup](../setup.md) (`State.java:106-133`). In fight order:

### 8.1 Before the first turn

1. Obstacle count, map, placement, map theme (`State.java:697-699`, setup).
2. Start order: one double per team (`StartOrder.java:75-106`); a second full set if a
   `beforeFight()` hook changed a frequency (`State.java:761-772`). Ties in frequency inside a
   team keep insertion order (stable sort, `StartOrder.java:31-37`).
3. Nothing else: AI seeding, turret states, snapshots and the colossus/start effects draw nothing.

### 8.2 During the fight

1. **Critical** for each weapon use, chip use, summon and resurrection: one double, critical if
   `< agility / 1000` (`State.java:1545-1547`). It comes after all validity checks; a refused use
   draws nothing.
2. **"On critical" passive** (weapon passive `CRITICAL_TO_HEAL`): right after a critical, for each
   such passive of the caster's weapons (all equipped weapons, in order), one double **only if the
   caster is not at full life** (`Entity.java:960-969`); this comes before the attack's own draw.
3. The attack's `jet`: one double per weapon/chip application, after the critical
   (`attack/Attack.java:185`); summons and resurrections have none.
4. **Propagation**: one double per propagating effect on the entity ending its turn (§4.3 step
   8.2).
5. **`say()` censorship** (`Censorship.java:18-33`, `classes/EntityClass.java:356-378`): every
   maximal run of Unicode letters (`\p{L}+`) of the message whose lower-case form is in the
   swear-word list is replaced by as many characters as the run's UTF-16 length, each chosen by
   one `int(0, 4)` draw among `* & @ # !`. One draw per replaced character, runs left to right.
   The word list is supplied by the host; this source never sets it, so it is empty and no draw
   happens. **Open:** whether the production server loads a list (then `say` consumes fight
   draws).
6. Turn handling itself (order, cooldowns, effect ticks, deaths, BR, colossus) draws nothing.

### 8.3 `say`, `show`, `lama`

- `say(msg)`: refused in hooks; needs ≥ 1 TP, else false without cost; **then pays 1 TP**; if two
  says were already made this turn, returns false (the TP is still spent, nothing logged); else
  count it, cut the text to 100 UTF-16 units, censor it (§8.2.5), log `[203, text]` (tabs written
  as four spaces, `ActionSay.java`), deliver it to every other living entity with an AI
  (`classes/EntityClass.java:356-378`).
- `show(cell, colour)`: refused in hooks or on a bad cell; needs ≥ 1 TP and fewer than 5 shows
  this turn (checked before paying), pays 1 TP, logs `[205, cell, "#rrggbb"]`
  (`classes/UtilClass.java:242-262`).
- `lama()`: needs ≥ 1 TP, pays 1, logs `[201]` (`classes/EntityClass.java:382-391`).
- The SAY/USE_CHIP actions carry no entity: the replayer attributes them to the last `LEEK_TURN`,
  or to the plant between `PLANT_AWAKE` and `PLANT_ASLEEP`.

### 8.4 AI random generators

Separate from the fight RNG and never feed back into it (`Fight.java:172-174`, `Fight.java:204`):

- seed = SplitMix64 finaliser of `fightSeed × 0x9E3779B97F4A7C15 + fid` (64-bit wrapping; the
  32-bit fight seed sign-extended): `z ^= z >>> 30; z *= 0xBF58476D1CE4E5B9; z ^= z >>> 27;
  z *= 0x94D049BB133111EB; z ^= z >>> 31` (`util/Util.java:25-29`);
- the generator is a `java.util.Random` given that seed (`leekscript/runner/AI.java:347-373`):
  `rand()` = `nextDouble`, `randInt(a, b)` = `a + nextInt(b − a)` (bounds swapped if `a > b`),
  shuffles seed a fresh `Random` from one `nextInt` draw;
- seeded once per starting entity; summons and plants run inside their summoner's AI and use its
  generator.

## 9. Java numeric semantics to reproduce

1. `Math.round(x)` (double → long): the integer closest to `x`, ties toward +∞ (`2.5 → 3`,
   `−2.5 → −2`), computed exactly (`0.49999999999999994 → 0`). Not Rust's `round` (ties away from
   zero) nor `(x + 0.5).floor()` (wrong on that value). Exact: `f = floor(x)`;
   `if x − f ≥ 0.5 { f + 1 } else { f }`. NaN gives 0; results beyond the long range saturate.
2. `(int) longValue` keeps the low 32 bits (wraps); `(int) doubleValue` truncates toward zero and
   saturates at the int range, NaN → 0. Most effect values are `(int) Math.round(…)`.
3. Integer `/` truncates toward zero, `%` takes the dividend's sign (the RNG relies on this).
4. `int` arithmetic wraps on overflow; `long` too (RNG, AI seed).
5. Mixed `int`/`double` expressions are evaluated in double (`caster.getWisdom() / 100.0`,
   `(double) agility / 1000`); `int / int` stays integer (`effect.value / 2` in BR,
   `maxLife / 2` in resurrection).
6. `Math.floor` returns a double; bulb stats add it to an int and truncate after the multiplier.
7. `Math.pow` (start-order weights) may differ from a correctly rounded `pow` by one ulp; setup
   already matches the corpus.
8. Effect reduction uses `round(|v| × r) × sign(v)` per stat (`Effect.java:369-379`), i.e. ties
   away from zero for negative stats.

## 10. Replaying a log, action by action

The order of actions for one fight, from the rules above:

1. Turret STATIC effects (`302`), ascending fid; `beforeFight` AI errors (`1002`).
2. `[0]`; colossus `62` effects for team 1; start effects.
3. For each entity turn: `[7, e]`; its periodic ticks and expiries (`110/111/103`, `303`), and the
   expiries of the effects it cast (`303`); its AI's actions (`10, 12, 13, 16, 9, 105, 203, 205,
   201, 1002`, effect and damage actions, deaths, plant awakenings `17 … 18`); the propagation
   effects; `[8, e, tp, mp]` unless it died before its AI.
4. After the last entity of a round: `[6, t]` (t ≤ 64), then BR power (`302`/`14`) or colossus
   step (`303`, `302`).
5. After the end: `afterFight` errors (`1002`).

## Open points

- Chest and mob classes (loot, overrides) are server-side (§2.1, §7.5).
- Start effects: which fights get them (§3 step 9.5).
- Chest killed without a killer crashes Java (§5.1).
- Awakening's invincibility is infinite as written (§5.4 step 6).
- Report mapping of the chest-hunt `−2` winner; when `drawCheckLife` is set (§6.2).
- Summon whose summoner is not `current`/not in the order (§7.1).
- Plant triggers not rechecked after the mover dies (§7.3).
- Censorship word list in production (§8.2.5).
- A walker killed by a plant mid-path: MP are lost and the AI continues; later moves of the dead
  entity are not explicitly refused by `moveEntity` (`State.java:1296-1345`; its cell is none, so
  no path should be found).
