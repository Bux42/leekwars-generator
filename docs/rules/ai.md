# AIs: lifecycle, budgets, errors, communication

Clean-room description of how the official generator runs the LeekScript AIs of a fight: which
entities have an AI, how it is loaded and compiled, what runs when, the operation and memory
budgets, what an error does to the turn and to the fight log, the AI random generators,
registers, messages and logs. It was written by reading the Java generator for facts only;
everything below is in our own words. The functions an AI calls are in
[fight functions](fight-functions.md).

Citations are `File.java:line` relative to
`upstream/leek-wars-generator/src/main/java/com/leekwars/generator/` (bare file names are
unique there); `LS:` prefixes `upstream/leekscript/src/main/java/leekscript/`, `T:` the
generator tests `src/test/java/test/`. **Open:** marks something the source leaves ambiguous or
that depends on the hosting server.

Language-level behaviour is specified in the `leekscript-rs` specs and only referenced here:
`docs/spec/semantics.md` (execution model, runtime errors), `docs/spec/operations.md`
(operation counting, RAM), `docs/spec/stdlib.md` (non-fight functions, argument conversion),
`docs/spec/syntax.md` (pragmas, `include`, compile diagnostics). They are cited as
*semantics*, *operations*, *stdlib*, *syntax* with their section numbers. Turn mechanics are in
[turns](turns.md), attacks and movement in [attacks](attacks.md).

**Provenance.** The checkout is the generator that is deployed (a push to its `master` is a
deployment) and contains features absent from older public generators: `beforeFight()` /
`afterFight()` hooks, loadouts, anonymous fights, LeekScript 5 (gated) and polyglot AIs. The
corpus confirms the hooks are live (start orders redrawn after `beforeFight()`, see
[replay](../replay.md)).

**Engine mapping.** The engine calls `Controller::play_turn(fight, entity)` at the AI step of a
turn and `Controller::awaken(fight, plant, trigger)` for a plant woken mid-action
(`crates/leekwars-engine/src/turn.rs`). Everything in this document happens inside those two
calls (and inside the hooks around the fight, which the engine does not model yet).

---

## 1. Which entities run an AI

Every entity of the fight gets an AI object; whether it runs code depends on its kind
(`Fight.java:195-212`, `Generator.java:209-231`).

| Entity | AI it runs | Farmer log it writes to |
|---|---|---|
| Leek | its own AI file (scenario `ai_path`, or `ai` + `ai_folder`), compiled for it | its AI owner's |
| Turret (team fights) | the team's AI file, compiled like a leek's | a log keyed `-team` (visible to the whole team) (`Generator.java:218`) |
| Mob (boss fights) | its AI file, owned by farmer 0 (`Generator.java:215`) | farmer 0's |
| Chest | whatever the server's scenario gives; normally none → passes its turns | — |
| Bulb / plant created by `summon(chip, cell, f[, name])` | the closure `f`, executed **by the summoner's AI object** (§5) | the summoner's |
| Summon created by `useChip` / `useChipOnCell` on a summon chip | none: it passes every turn (§5.1) | — |
| Awakening plant (zone > 0) on its own turn | nothing: its turn has no AI step (`Fight.java:411-415`) | — |
| Awakening plant woken by an entity entering its zone | its closure, with the trigger as argument (§5.3) | the summoner's |

An entity with **no AI at all** (scenario gives neither `ai` nor `ai_path`) gets one
`NO_AI_EQUIPPED` warning in its farmer log at load time and then plays every turn without an
AI step and without errors (`EntityAI.java:262-266`, `Fight.java:428`,
`T:TestNoAIEquipped.java:115-118`).

---

## 2. Loading and compiling

### 2.1 Resolution

1. With `ai_path`: the file is looked up in the file system of the AI owner, and its language
   version and strict flag are forced to the scenario's `ai_version` / `ai_strict`
   (`EntityAI.java:271-277`). With `ai` (a file name) and `ai_folder`: the folder is looked up
   by id for the owner, then the name inside it; the file keeps its own version/strict
   (`EntityAI.java:279-285`).
2. File or folder missing: error `AI_NOT_EXISTING` (parameter: the path or name) in the farmer
   log; the entity keeps "AI equipped" and gets an invalid AI (§2.3)
   (`EntityAI.java:286-290`, `T:TestNoAIEquipped.java:129-131`).
3. A path ending in `.js`, `.mjs`, `.ts` or `.py` is a polyglot AI run on GraalVM
   (`EntityAI.java:320-325`, `PolyglotEntityAI.java:399-411`). **Out of scope** here: the
   corpus is LeekScript; their operation metering and timeouts are different.

### 2.2 Version, strict mode, includes

- The language version (1–4 public, 5 gated) and strict mode come from the file (§2.1); a file
  pragma can also set them (*syntax* §1.2). Fight functions whose behaviour differs by version
  are flagged in [fight functions](fight-functions.md) §2.4.
- `include("path")` (v1–4) is textual inclusion at compile time, relative to the including
  file, each file at most once (*syntax* §4.11, §7.9). It costs nothing at run time beyond the
  included statements. v5 replaces it with modules.
- `fileRead("path")` and `getLoadout("path")` take a **string literal** that the compiler
  resolves like an include and replaces by the file's text (*stdlib* §11.8,
  `FightFunctions.java:654-655`).

### 2.3 Compilation result

`EntityAI.build` (`EntityAI.java:314-373`):

| Outcome | Farmer log (error level) | AI |
|---|---|---|
| Compiles (no ERROR diagnostic; warnings never block, *syntax* §8.1) | — | valid; budgets set (§4) |
| LeekScript compile error | `INVALID_AI` with the first error's message | invalid |
| Generated code too large | `CODE_TOO_LARGE` / `CODE_TOO_LARGE_FUNCTION` | invalid |
| Compiler stack overflow (absurdly nested expression) | `INVALID_AI` | invalid |
| Host Java compile error / other exception | `COMPILE_JAVA` (server error reported) | invalid |

An **invalid AI with an AI equipped** (missing file, compile error, or an AI disabled by an
out-of-memory error, §6) never runs. On each of the entity's turns where it reaches the AI step
it logs `[1002, fid]` (`AI_ERROR`) in the fight log, plus — on turn 1 only — an extra farmer-log
error `INVALID_AI` "Invalid AI" (`Fight.java:428-435`). The turn then ends normally with its
`END_TURN`. Hooks are skipped for invalid AIs (`Fight.java:381`).

### 2.4 Construction at fight start

After the state is initialised (map, placement, start order), for each entity in ascending fid
(`Fight.java:195-212`): build (compile) its AI, attach the fight, call the AI's `init`, seed its
random generator (§7), then the entity's own start (turret STATIC effect, see
[turns](turns.md) §3 step 5). Then the code RAM of AIs compiled from the same class is shared
between the entities that run it (`EntityAI.java:419-429`, *operations* §5.2). Then the
`beforeFight()` hooks (§3.4).

---

## 3. What runs, and when

### 3.1 Execution model

An AI object lives for the whole fight. Each execution runs the **main block** once; top-level
`var` are locals of that execution, `global` variables keep their values between turns and are
initialised the first time their declaration runs, class statics are initialised once before
the first execution (*semantics* §1, §6.7). Nothing distinguishes the first turn except that
globals are not initialised yet. The value returned by the main block is ignored
(`EntityAI.java:799-802`).

### 3.2 One AI turn (`EntityAI.runTurn`, `EntityAI.java:516-637`)

Called at step 7 of the entity's turn ([turns](turns.md) §4.3) when the entity is alive, is not
an awakening plant and its AI is valid (`Fight.java:409-427`):

1. **Counter reset**: the operation counter is set to 0, except on turn 1 when a
   `beforeFight()` hook actually ran — turn 1 then continues from what the hook consumed
   (`EntityAI.java:522-526`, *operations* §1.4–1.5).
2. "Self" is reset to the AI's own entity (`EntityAI.java:527`).
3. First execution only: static initialisation, charged to this turn (`EntityAI.java:528-531`).
4. The main block runs. Every fight action it performs is logged at once, in call order.
5. The turn's AI step ends when the main block returns, or at the first fatal error (§6).
   Unused TP and MP are simply lost; the end of turn follows ([turns](turns.md) §4.3 step 8).
6. Always (also after an error): the entity's received `say` list and message box are emptied
   and its per-turn message counters reset (`EntityAI.java:628-636`). So `listen()` and
   `getMessages()` only see what arrived since the end of the entity's previous AI execution.
7. The fight then adds the counter to the entity's reported operations (§4.4)
   (`Fight.java:421-427`).

There is no other per-turn state: no "first turn" flag, no automatic re-run, no partial
rollback.

### 3.3 Who may act

Fight actions succeed only for the current entity of the play order, or for the plant whose
awakening AI is running ([attacks](attacks.md) §6.5; engine `Fight::can_act`). An AI whose
entity died during its own action is stopped silently (§6). There is no other gate: an AI may
keep acting after the last enemy died; the end of fight is only checked between turns
([turns](turns.md) §6.1).

### 3.4 Hooks `beforeFight()` / `afterFight()`

If the main program defines a zero-parameter top-level function named `beforeFight` or
`afterFight`, the fight calls it (`EntityAI.java:158`, `EntityAI.java:653-674`):

- `beforeFight()`: after all AIs are built, for each entity in **start order, dead ones
  included**, whose AI is valid and defines it (`Fight.java:216`, `Fight.java:371-389`). It
  shares turn 1's operation budget (§3.2 step 1). Then budgets are recomputed and the start
  order may be redrawn ([turns](turns.md) §3 steps 6–8).
- `afterFight()`: after the winner is computed (summons already removed), same order, with
  1 000 000 extra operations (`Fight.java:257-260`, `EntityAI.java:240-241`, `:694-700`).
- During a hook the counter starts at 0 (`EntityAI.java:703`), static initialisation runs if
  it has not yet, "self" is the entity.
- Fight actions (`useWeapon`, `useChip`, `summon`, `resurrect`, moves, `setWeapon`, `say`,
  `lama`, `show`…) are refused: each refusal logs a warning `ACTION_DENIED_IN_HOOK` (+10 000
  unchecked operations) and returns the function's failure value (`EntityAI.java:230-238`).
- During `beforeFight()`, stat/equipment/effect reads about **other** entities return null
  (`EntityClass.java:41-74`; list in [fight functions](fight-functions.md) §3).
- An error in a hook logs `[1002, fid]` — before `START_FIGHT` for `beforeFight()`, after the
  last turn for `afterFight()` — and the usual farmer-log error (`EntityAI.java:712-737`).

---

## 4. Budgets

### 4.1 Operations

- Per execution limit = `cores × 1 000 000`, saturated to 2³¹−1, where `cores` is the entity's
  current cores characteristic (base + buffs) (`EntityAI.java:403-406`). It is set when the AI
  is built and recomputed after the `beforeFight()` hooks (`Fight.java:221-225`); it is not
  recomputed later (a cores buff in the fight changes nothing).
- Counting, the `≥ limit` check, the overflow error and what stays done are in *operations*
  §1 (counter primitives §1.1, limit §1.2, exceeding §1.3). Every fight function charges its
  static cost as part of the calling statement plus its dynamic charges (*operations* §2.4,
  §4; [fight functions](fight-functions.md)).
- Summons and plants do not have a budget of their own (§5.2).
- `getOperations()` returns the counter, `getMaxOperations()` the limit (*stdlib* §11.2–11.3).

### 4.2 Memory

Limit `min(50, RAM characteristic) × 2 000 000` units of 8 bytes, recomputed with the
operations after the hooks (`EntityAI.java:403-416`). Not reset between turns. Accounting and
the `OUT_OF_MEMORY` error: *operations* §5. **Open:** the exact overflow point depends on the
JVM garbage collector in the reference (*operations* §5.4). Here, containers that only a
reference cycle keeps alive keep their units until the fight ends, where the AIs are dropped and
everything they allocated is released, cycles included; the reference may collect them earlier,
at the over-limit check.

### 4.3 Time

Compiled LeekScript has **no wall-clock limit** and no instruction limit
(*operations* §1.2); only polyglot AIs have time limits. Deep recursion ends the turn with
`STACKOVERFLOW` at a JVM-dependent depth (**Open**, *operations* §1.2).

### 4.4 Reported operations

After each AI execution the fight adds the AI object's counter to the entity's total
(`Fight.java:425-427`, `Fight.java:476-478`); the log's top-level `ops` maps fid (string) →
total (`Actions.java:78-83`). The value includes unchecked charges (error-log costs) and, for
turn 1, the `beforeFight()` consumption; `afterFight()` is never reported. **Corpus:** `ops`
only has keys for non-summon entities (checked on fights with bulbs: no summon fid appears),
consistent with summons being removed before the report. **Open:** whether a summoner's total
includes what its bulbs spent — the closures charge the summoner's counter *after* the
summoner's own turn was recorded (§5.2), so in the reference they are lost unless the
production statistics manager (not in the repository) adds them.

---

## 5. Summons' AIs

### 5.1 Attaching

- `summon(chip, cell, f[, name])` with a success result attaches a summon AI holding the
  function value `f` and a link to the **caster's AI object**; its birth turn is set; then plant
  triggers run ([turns](turns.md) §7.1 step 8) (`Fight.java:485-504`, `ChipClass.java:255-286`).
- `useChip`/`useChipOnCell` on a summon chip summons with **no** function: the summon passes
  every turn. If the summon template can act (has chips or TP), two farmer-log entries are
  written, the warning `BULB_WITHOUT_AI` and a help link, each charging 10 000 unchecked
  operations to the caster (`Fight.java:443-456`).
- A summon's AI is always valid, even if the summoner's is not (`BulbAI.java:16-22`).

### 5.2 Running a summon's turn (`BulbAI.java:30-71`)

On the summon's turn the fight runs its AI like any other (`Fight.java:415-427`), but the
execution happens on the **summoner's AI object**:

1. The summoner's "self" is switched to the summon for the duration of the call, then restored
   (`BulbAI.java:39`, `:49`, `:69`). Every fight function called inside therefore acts for and
   reads "self" as the summon.
2. `f` is called with no argument (or, if it declares parameters, `null` for them); outside an
   awakening the first argument is not set (`BulbAI.java:54-62`).
3. **Operations**: the call charges the summoner's counter against the summoner's limit. The
   counter is **not** reset for the summon: it continues from where the summoner's last
   execution left it, so a summoner that ran out of operations makes its summons fail at once,
   and all summons of one summoner share what is left (`BulbAI.java:44-52`,
   `T:TestSummonOperations.java:50-110`). The summoner's counter is reset at its own next turn.
4. **State shared with the summoner**: globals, functions, class statics, the random generator
   (§7), RAM, the farmer log (debug lines and system logs carry the **summoner's** fid,
   `BulbAI.java:16-17`, `LeekLog.java:16-34`), registers (§8).
5. **State of the summon itself**: its received `say` list and message box (§9), emptied after
   its own execution (§3.2 step 6).
6. **Errors** in `f` end the summon's execution; `[1002, summonFid]` is logged (the fight log
   names the summon), the error goes to the summoner's farmer log. The error-log charges of
   that end-of-turn report (§6) go to the summon AI object's own counter, which is what the
   fight records for the summon's turn (`EntityAI.java:450-451`, `Fight.java:425-427`).

### 5.3 Plant awakenings

When an entity enters an awakening plant's zone ([turns](turns.md) §7.3), the plant's AI runs
mid-action (`Fight.java:467-479`; engine `Controller::awaken`):

1. Same execution as §5.2, but the first parameter of `f` (if it declares one) receives the
   **trigger's fid**; `getPlantTrigger()` returns it too (`BulbAI.java:42-43`, `:59-61`).
2. **Operations**: the summoner's counter is saved, reset to 0, `f` runs against the summoner's
   limit, then the counter becomes `saved + spent`, unchecked (`BulbAI.java:48-52`, `:63-68`).
   So an awakening gets a full budget even mid-turn, and its cost is billed to the summoner.
3. The plant's actions are logged between `PLANT_AWAKE` `[17, …]` and `PLANT_ASLEEP` `[18, …]`;
   an error logs `[1002, plantFid]` in between.

---

## 6. Errors

### 6.1 Fatal errors (the execution stops)

A fatal error unwinds the whole execution (LeekScript has no `try`/`catch`); everything already
done stays done (actions logged, globals written, *operations* §1.3). Handling by cause
(`EntityAI.java:543-627`, `:749-768`):

| Cause (*semantics* §8.2) | Fight log | Farmer log (error level unless noted) | AI afterwards |
|---|---|---|---|
| The entity died during its own `useWeapon`/`useChip`/`useWeaponOnCell`/`useChipOnCell` (`ENTITY_DIED`) | nothing | nothing | stopped for this turn, silently (`WeaponClass.java:36-39`, `ChipClass.java:85-88`) |
| `TOO_MUCH_OPERATIONS` | `[1002, fid]` | the error, then a standard "help page" entry (`too_much_ops`) | valid |
| `OUT_OF_MEMORY` | `[1002, fid]` | the error | **invalid for the rest of the fight** (§2.3: `[1002, fid]` every later turn) |
| other language error (`LeekRunException`: wrong cast, strict-mode errors, …) | `[1002, fid]` | the error with its parameters | valid |
| integer division by zero | `[1002, fid]` | `AI_INTERRUPTED` ("/ by zero") | valid |
| map/set modified during iteration | `[1002, fid]` | `MODIFICATION_DURING_ITERATION` | valid |
| stack overflow | `[1002, fid]` | `STACKOVERFLOW` | valid |
| inconsistent sort comparator | `[1002, fid]` | `AI_INTERRUPTED` | valid |
| other host exception | `[1002, fid]` | mapped error (`UNKNOWN_ERROR` if unmapped, reported to the server) | valid |
| host `OutOfMemoryError` / non-exception throwable | `[1002, fid]` | `AI_INTERRUPTED` | the **fight generation fails** (rethrown) |

Details:
- `[1002, fid]` is logged at the moment of the error, after the actions already performed in
  the turn; `fid` is the entity whose execution failed (the summon for a summon). Then the
  turn's end runs as usual (`END_TURN` included).
- Each farmer-log entry written by this handler costs 10 000 **unchecked** operations
  (`EntityAI.java:450-451`); a budget overflow therefore reports `overflow + 20 000`
  (*operations* §1.3).
- A stack-overflow inside a hook or a hook error is handled the same way (§3.4).

### 6.2 Logged errors and warnings (execution continues)

Language-level logged errors (*semantics* §8.1, §8.3) and fight-function warnings (unknown
chip, chip not equipped, no weapon, action denied in hook, …) only add a farmer-log entry and
charge 10 000 operations — checked when raised by the language runtime, **unchecked** when
written by most fight functions (*operations* §1.8; per function in
[fight functions](fight-functions.md)). They never produce a fight-log action.

---

## 7. AI random generators

Each AI object has its own generator, seeded once at construction from the fight seed and the
entity's fid; summons and plants use their summoner's (they run on its AI object). Formula,
generator and `rand`/`randInt`/shuffle draws: [turns](turns.md) §8.4 and *stdlib* §1.11. AI
draws never touch the fight generator. Consequence: the order in which an AI and its summons
draw is part of the result (a bulb drawing consumes the summoner's sequence).

---

## 8. Registers

Persistent per-leek key/value strings, the generator's only input/output besides the scenario
(`Entity.java:353-392`, `Registers.java`, `UtilClass.java:20-82`).

- **Owner**: the leek running the AI. A summon reads and writes its **summoner's** registers
  (`UtilClass.java:22`, `:36`, `:51`, `:66`, `:76`; `T:TestSummonFunctions.java:53-54`).
- **Loading (input)**: lazily, on the first register call of the fight, from the host's
  register manager by the leek's real id; stored as a JSON object of strings. Unparsable
  stored data → empty registers (`Entity.java:353-363`, `Registers.java:81-92`).
- **Limits**: key length ≤ 100, value length ≤ 5 000 (UTF-16 units), at most 100 keys; writing a
  new key beyond 100 fails, updating an existing key is always allowed
  (`Registers.java:12-14`, `:42-59`). Keys and values are converted with the string rendering
  (*stdlib* §1.10).
- **Iteration order**: keys sorted (Java `String` order, i.e. UTF-16 code units)
  (`Registers.java:16-21`). `getRegisters()` returns them in that order.
- **Saving (output)**: after the fight, for every non-summon entity whose registers are
  *modified* or *new*, the whole JSON object is handed to the register manager
  (`Generator.java:264-269`). "New" = the leek had no stored registers and a
  `getRegister`/`setRegister`/`getRegisters` call created an empty set — so a mere read on a
  leek without registers writes `{}`; `deleteRegister` alone never creates one
  (`Entity.java:365-392`, `T:TestRegisterFunctions.java:60-90`). Writing a value equal to the
  stored one does not mark the registers modified (`Registers.java:51-55`).
- Registers are fight-independent of the action log: they never appear in it.

Function details: [fight functions](fight-functions.md) §9.2.

---

## 9. Communication between AIs

### 9.1 `say` and `listen`

- `say(msg)` logs `[203, text]` and **delivers** `(fid, text)` at once to every other entity
  that is alive and has an AI object, in ascending fid (`EntityClass.java:356-380`). Rules
  (TP, 2 per turn, 100 UTF-16 units, censorship): [turns](turns.md) §8.3 and §8.2.5.
- `listen()` returns the list received by "self" since its previous AI execution ended
  (§3.2 step 6), oldest first, each `[fid, text]` (`EntityClass.java:398-422`). A summon has
  its own list (`EntityClass.java:393-400`).

### 9.2 Team messages

`sendTo(entity, type, params)`, `sendAll(type, params)`, `getMessages([entity])`
(`NetworkClass.java`, `EntityAI.java:45-125`, `:483-491`):

- **Delivery is immediate** into the receiver's box. A message is a triple (sender fid, type,
  payload); the payload is stored **by reference** (not copied) at send time and **cloned at
  each read**, so a container mutated by the sender after sending is read mutated
  (`NetworkClass.java:26`, `EntityAI.java:69-77`).
- **Box lifetime**: emptied at the end of each of the receiver's own AI executions (§3.2 step
  6). A message sent to an entity that plays later in the round is readable in its coming
  turn; one sent to an entity that already played is readable in its next turn.
- **Caps**: per receiver and per execution, 200 messages from allies and 200 from enemies,
  counted separately; beyond, the message is dropped (`EntityAI.java:141`, `:483-491`,
  `T:TestMessageLimits.java:58`).
- `sendTo` to oneself or to an unknown fid → false; to an entity (any team, dead or alive)
  → the box's acceptance (§ caps); `sendAll` delivers to the **alive** members of the
  sender's team other than itself, in team list order, ignoring refusals
  (`NetworkClass.java:16-39`, `State.java:580-590`).
- `getMessages(entity)` may read **any** entity's box (allies and enemies), except a mob's,
  which only the mob itself can read (empty list) (`NetworkClass.java:77-96`).
- **Cross-version payloads**: when the reader's array family differs from the payload's
  (v1–3 legacy arrays vs v4+ arrays/maps), containers are converted recursively: a legacy
  array becomes a v4 array if its keys are 0, 1, 2…, else a map; a v4 array or map becomes a
  legacy array; shared and cyclic containers keep their identity; each converted container
  costs `1 + size` operations (`EntityAI.java:79-124`,
  `T:TestMessagesAcrossVersions.java`).
- Operation charges: [fight functions](fight-functions.md) §8.

---

## 10. Logs: fight log vs farmer logs

| Call | Fight log (the replayed record) | Farmer log (the AI console of the owner) |
|---|---|---|
| `say` | `[203, text]` | — |
| `show(cell[, colour])` | `[205, cell, "rrggbb"]` (6 lower-case hex digits, no `#`; default `ffffff`) (`ActionShowCell.java`, `util/Util.java:49-54`; corpus `[205,25,"0000ff"]`) | — |
| `lama()` | `[201]` | — |
| fatal AI error | `[1002, fid]` | the error |
| `debug*` | — | a line (*stdlib* §11.1) |
| `mark`, `markText`, `clearMarks`, `pause` | — | cell marks / texts / clear / pause entries ([fight functions](fight-functions.md) §9.3) |
| logged errors, warnings | — | system entries |
| `sendNotification` | — | — (a notification for the farmer in the outcome, ≤ 50 per farmer per fight, `Fight.java:71`, `:522-531`) |

Farmer logs (`FarmerLog.java`):
- One log per AI owner (§1 table); each entry starts with the fid of the entity whose AI
  object wrote it (the summoner for summons) (`FarmerLog.java:88-121`, `:202-230`).
- Entries are grouped under the index of the **last fight action logged** at the time, so a
  console line is attached to the moment of the fight it was written at
  (`FarmerLog.java:64-73`).
- Size budget 500 000 characters per farmer log (an entry counts 20 + its text, marks
  5 per cell + 8, …); the first overflow writes a `TOO_MUCH_DEBUG` entry, later entries are
  dropped (up to 10 more system entries are still kept for diagnosis); their operation cost
  is charged anyway (`FarmerLog.java:16-17`, `:79-86`, `:232-250`).
- Farmer logs never influence the fight; they are needed only to reproduce the console.

---

## 11. Order-dependent behaviour (summary)

- AIs are built and seeded in ascending fid; hooks run in start order (dead entities included).
- Within a turn, actions are logged in call order; plant awakenings nest inside the triggering
  action ([turns](turns.md) §7.3).
- A summon plays right after its summoner (newest summon first) and continues the summoner's
  operation counter ([turns](turns.md) §4.1, §5.2 here).
- Says and messages are delivered at call time; boxes empty at the end of the receiver's
  execution (§9).
- AI random draws are per AI object; summons draw from their summoner's sequence (§7).
- Registers load on first use, save at the end (§8).
- A fatal error leaves earlier actions in place and appends `[1002, fid]` (§6).

---

## 12. Precisions from the Java oracle

Checked with `cargo xtask oracle compare` (see [controllers](../controller.md)):

- **Farmer-log entry shapes** (by AI object fid; the first element is the index of the last
  fight action, 0 when the log is empty): console `[type 1/2/3, text, colour or −1, file, line]`
  (the file and line of the `debug*` call); system `[type 6/7/8, trace, code, [params]]` where
  `trace` is `\t▶ AI <file>, line <n>\n` per LeekScript frame, innermost first (the frame's
  current statement); entries written outside an AI run (`NO_AI_EQUIPPED`, compile errors, the
  turn-1 `INVALID_AI` "Invalid AI") have an empty trace, and `NO_AI_EQUIPPED` no parameter list at
  all. A compile error's parameter is `"<file>:<line> : <0-based column> : <CODE>"`.
- **Fatal error report** (§6.1): the error entry's parameters are the error's own, or `[null]`
  when it has none (`TOO_MUCH_OPERATIONS`); the `too_much_ops` help-page entry has an empty
  trace. A loop `while (true) {}` with an empty body at the top level reports an empty trace
  (not reproduced).
- **Budget** (§10): when the 500 000-character budget overflows, the farmer log gets one
  `[0, 11]` (`TOO_MUCH_DEBUG`) entry under fid 0; a console line that does not fit is cut to the
  remaining room plus `" [...]"`, and system-entry parameters that do not fit become `"[...]"`.
- **Summons** (§5.2): confirmed — a summon's closure continues its summoner's counter, its own
  run is recorded with only its error-report charges (`[turn, summonFid, 0 | 20 000]`), and a
  summoner that ran out of operations makes its bulbs fail with `TOO_MUCH_OPERATIONS` at once.
- **Hooks** (§3.4): confirmed — `beforeFight()` starts at 0 and turn 1 continues its counter.

## Open points

- Polyglot AIs (JS/TS/Python) are out of scope (§2.1).
- Exact out-of-memory point and stack-overflow depth are JVM-dependent (§4.2–4.3).
- Whether summons' spending appears in the summoner's reported `ops` (§4.4).
- Chests' and mobs' AIs are supplied by the server (§1).
- `getStates()` returns states in a `HashSet` iteration order of enum constants, which is not
  stable across JVM runs ([fight functions](fight-functions.md) §3).
