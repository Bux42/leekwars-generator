# Decisions

Local decisions of this repo. Project-wide decisions:
[leekwars-dev decisions log](https://nyalephthecat.github.io/leekwars-dev/decisions.html).

## G-001 — Fixed-size map state for the standard map · 2026-12-08

Fights always use the 18 × 18 map (613 cells), so per-fight map state is fixed-size arrays
(walkability, obstacles, occupants, components): no allocation, clone by copy. The geometry
(coordinates, neighbours) is computed once and shared.

## G-002 — Replay tries both start-order variants · 2026-12-08

The log cannot say whether a `beforeFight()` hook changed a frequency, so the replay accepts
the plain order or the redrawn one (one discarded draw per team first) and reports which.

## G-003 — Censorship draws inferred from the censored text · 2026-12-08

Production `say()` censors forbidden words with random symbols drawn from the fight RNG, and
the word list is the server's. The replay infers censored runs from the logged text (run of
`* & @ # !` symbols not glued to a letter, at least 3 long, reproduced exactly by the current
generator). The engine's own `say()` censors with a host-supplied list (empty by default).
Measured: without inference ~30 fights diverge after a censored `say`; with it, none.

## G-004 — The controller is passed to the actions that can wake plants · 2026-12-08

Awakening plants run their AI synchronously in the middle of a walk, a slide, a teleport or a
summon. Actions that can move entities take `&mut dyn Controller` and call
`Controller::awaken`; a permutation inside an effect defers its triggers to right after that
effect, which keeps the generator's order. Walks are logged in pieces cut at zone entries.

## G-005 — The replay supplies host data from the log · 2026-12-08

Fight records omit data the server gives the generator: mob, turret and chest equipment, the
max life of entities dead at start, chest loot. The replay derives them from the log (weapon
effects an entity casts on itself and the weapons it equips; the `RESURRECT` action's max life;
`OPEN_CHEST`). The engine takes them as ordinary fight inputs (`EntitySpec`). On fixed maps,
chests have no start cell: the generator draws one, and so does the engine.

## G-006 — Fixed maps · 2026-12-08

Boss arenas: obstacles by obstacle id, each id with a size (1 cell, 2 × 2, 3 × 3, or two
special shapes) from a fixed table; entities start on their own cells; the obstacle count and
the theme are still drawn so later draws stay aligned, and the map's own theme wins (unless
the context imposes one). The graal mob's ally area skips crystals.

## G-007 — Fast profile: same rules, no log, for now · 2026-12-08

The `Exact`/`Fast` split (project decision D-007) starts as a runtime switch: `Fight::log_enabled`.
With the log off the engine runs the very same rules and random draws, so the fast mode is exact
by construction; it already reaches 2× the C port on all threads. A type-level profile and
genuine shortcuts (with statistical equivalence tests) come only if profiling shows they pay.

## G-008 — Java oracle deferred to the LeekScript phase · 2026-12-08

The replay of 2,696 real fights already checks the random generator, Java numerics and every
rule exercised by real fights. The official generator only runs LeekScript AIs, so a
scenario-level oracle comparison needs our LeekScript engine: the fetch-and-patch Java oracle
is built with it (P2), not before.


## G-009 — The fight-function catalogue is a WASM-clean crate of data and typed Rust · 2026-12-09

`leekwars-controller` holds the 214 registered fight functions as data (name, category, fixed
cost, overload signatures, version bounds — the generator registry's facts and the site list),
the 462 fight constants, their export as a `leekscript-host` manifest (plain data, so the
dependency is fine for WASM), and the functions themselves as typed Rust over `Fight`
(`api::Api`): arguments already converted, results as Rust values, dynamic charges and console
warnings through a `Meter`, plant awakenings through the engine `Controller` (one `Env` trait
object for both). Native controllers and search call the same API as LeekScript.

## G-010 — LeekScript AIs live outside the host, summons run on their summoner's instance · 2026-12-09

`leekwars-ls` keeps one `leekscript_vm::Ai` per starting entity in slots of its state and takes
the running one out of its slot; the host object handed to it borrows the fight and the rest of
the state. Summon closures and plant awakenings run on the summoner's instance with "self"
switched (`Ai::call`; inside one of the summoner's own actions, `HostVm::call`), each billed
as the reference does. A self-kill during one's own use stops the run through an internal
error that the controller reports silently.

## G-011 — The controller takes over `debug*` for source positions · 2026-12-09

The reference's farmer log stores the file and line of every console line and a LeekScript
trace with every system entry. `leekscript-vm` gained per-frame line tracking (a `Line`
statement marker, `Host::trace`/`source_position`, the trace of a fatal error in
`TurnOutcome::trace` and `HostVm::take_error_trace`); the controller registers `debug`,
`debugW`, `debugE`, `debugC` as host functions (same costs as the library's) to attach the
position, and models the 500 000-character budget per farmer.

## G-012 — Grading against the Java oracle: `oracle compare` with cached responses · 2026-12-09

Every scenario runs once through the official generator (response cached by scenario text and
upstream build) and through our engine; fight log, per-run operations, AI logs, registers and
winner must agree. Sets: per-function probes, the validation AIs, verdant with realistic leeks
(from the private corpus when present, else the replay fixtures), and the private AI only
through `LEEKWARS_PRIVATE_AI` (never copied into the repository).

## G-013 — Argument conversion follows the overload's declared types · 2026-12-09

The generic call wrapper's behaviour (fight functions §13) is reproduced from the declared
parameter types of the overload chosen by the argument count, not per function: `integer` →
integer conversion, `integer?` → number or `null` else the result type's default, arrays →
array or the default. Per-function quirks are then handled in the adapter.

## G-014 — Step API on the plain fight, legal actions with documented pruning · 2026-12-09

Search and learning drive the engine through `leekwars_engine::step`: `Action` values (walk
along a path, equip, use the weapon or a chip on a cell, resurrect, end the turn),
`legal_actions` in a fixed order, `apply` through the existing action functions (so the rules,
draws and log cannot diverge from a controller's), `advance` to run turns until a chosen
entity's turn starts (other turns played by a given controller), and `snapshot` / `copy_from`
copies without the log. It works on the ordinary `Fight` rather than a separate state type:
`play_entity_turn` is split into its turn start and turn end, and the fight records whose turn
is in progress and whether the step API drives it. Legal actions omit only what cannot change
the state beyond TP and MP: walks other than one shortest path per destination, equipping the
held weapon, `say`/`show`/`lama`, resurrection chips used as plain chips; an opt-in pruning
drops casts that hit nobody. Moves carry their path so that a step controller reproduces any
controller's log exactly. The design's `Profile` type parameter (D-007) is not introduced:
copies already leave the log out (G-007).

## G-015 — Native AIs inside LeekScript fights · 2026-12-09

`leekwars_ls::run_fight_with_natives` plays the entities a `NativeAis` object claims (starting
entities, with their summons and plants) by native code, the others by their LeekScript AIs,
everything else unchanged (`run_fight` is the same function with no natives). A native run is
recorded in `turn_ops` with the cost the native AI reports (the lab records microseconds), so
batch summaries count native runs like AI runs. Native entities get no hooks and no
`NO_AI_EQUIPPED` warning. A plant woken by a native entity's own action runs through the
controller that native AI passes to the action functions.

## G-016 — Chests in scenarios: real stats, a LeekScript chest AI · 2026-12-12

The site's server decides whether a fight has chests (about one in 19) and gives them to the
generator with their characteristics and AI; the engine already placed them (as far from the
nearest leek of each side), excluded them from the win and rewarded their killer (power, loot).
Scenarios ask for one with an entity `"type": "chest"` and its kind: the chest takes the kind's
level, characteristics and chips as all 256 chest records read show them (they do not scale),
farmer −1, and plays `leekwars-scenario`'s `chest.ls`, a LeekScript AI rebuilt from the chests'
turns in 231 real fights (passive at full life; hurt: regeneration below 60 % once, remission or
cure, fortress or shield below 60 %, then rockfall and rock on the nearest entity in reach).
LeekScript rather than a native AI because on the site too the chest's AI comes with the fight
request, and because it then plays in every runner (plain, plugins, natives, profiled) without
changes. The exact targeting rule of the real chests is unknown (it is not "nearest" in 43 % of
the shots); the stats, placement, power and loot are checked by replaying 231 real chest fights
exactly.

## G-017 — Turrets in scenarios: the server's entity, given in full · 2026-12-14

Team fights give each team a turret: a static entity (permanent STATIC state) playing the
team's AI, whose death loses its team the fight. The engine had them all along (replays of real
team fights); scenarios could not ask for one. On the site the server builds the turret
(characteristics that grow with the composition's level, its weapons and chips) and hands it
to the generator like any entity, so a scenario turret is the same: an entity `"type":
"turret"` whose level, characteristics, weapons, chips and AI are its own fields, farmer −1 and
name `turret` by default. No formula is guessed here: what the server would give is the
caller's to say. Upstream builds a turret from the same fields once its host sets
`EntityInfo.type`, which the oracle's runner now does for these entities (and the comparison's
side of `xtask` reads them alike): 24 team fights with turrets (strong and weak, with and
without AI, by name and by code) match the oracle exactly, fight log, operations, AI logs and
winner. Records leave turrets out of `leeks1`/`leeks2`, as the site's do.
