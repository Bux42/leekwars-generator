# Java fight oracle

Runs fight scenarios through the **official** Leek Wars fight generator
([leek-wars/leek-wars-generator](https://github.com/leek-wars/leek-wars-generator), with its
[leekscript](https://github.com/leek-wars/leekscript) submodule) and reports exactly what it
produces: the fight record in the site's `fight/get` format, the AI logs, the operations of
every AI run, the registers written, the winner. Our engine (`leekwars-replay`) and, later, our
LeekScript VM are graded against it.

## Licence: fetch-and-patch

This directory holds only our own code; upstream is fetched at build time into `oracle/build/`
(git-ignored) and never committed.

| file | what |
|---|---|
| `src/oracle/FightRunner.java` | our runner (JSON Lines in, JSON Lines out), calling upstream's public API (`Generator.runScenario`) |
| `src/oracle/MemoryFileSystem.java` | the scenario's AI files, in memory, one root per farmer |
| `src/oracle/TurnRecorder.java` | upstream's local statistics manager, plus the operations of each AI run |
| `upstream.lock` | the pinned generator commit and the LeekScript commit it pins |
| `deps.txt` | upstream's Maven dependencies (mirrors its `build.gradle` files), with SHA-256 |

Upstream had no licence until 2026-12-08, when both repositories became MIT (generator
`683e58a`, leekscript `a161395`): the pinned commits are MIT-licensed, older ones are not. The
project stays clean-room by choice (D-035): only our own runner is committed.

## Usage

```sh
cargo xtask oracle build                                    # clone the pinned commits
cargo xtask oracle build --upstream ../upstream/leek-wars-generator   # or copy a checkout
cargo xtask oracle build --commit <full sha> --pin          # another generator commit, and pin it

cargo xtask oracle fight scenario.json [--record]           # one fight, pretty-printed
cargo xtask oracle run --input scenarios.jsonl --output results.jsonl [--jobs 4] [--timeout-ms 120000]
cargo xtask oracle replay results.jsonl [--mismatches m.jsonl]   # grade our engine on them
cargo xtask oracle validate [--per-type 25]                 # generate, run and grade the validation set
cargo xtask oracle data-diff                                # upstream data/ vs our snapshot
cargo xtask oracle scenarios probes|behaviour|verdant|private --output s.jsonl [--count N]
cargo xtask oracle compare s.jsonl [--mismatches m.jsonl] [--only TEXT] [--refresh]
```

`compare` plays each scenario through the oracle (responses cached under
`oracle/build/cache`, keyed by scenario text and upstream build; a runner that died or timed out
is asked again next time) and through our engine with the
LeekScript controller (`leekwars-ls`), and compares the fight log, every AI run's operations,
the AI logs, the registers and the winner (`ORACLE_DUMP=dir` writes both responses of each
divergent scenario). The `private` set reads the private AI from `LEEKWARS_PRIVATE_AI`; its
scenarios stay under `oracle/build/` (git-ignored).

`fight`, `run` and `validate` also take `--data snapshot|upstream` (default `snapshot`, see
below) and `--snapshot <dir>`. They build first if nothing is built and recompile the runner
when `src/` changed. `ORACLE_JAVA_OPTS` overrides the JVM options (default
`-Xmx2g -Xss16m -XX:-OmitStackTraceInFastThrow`).

The game data snapshot is `--snapshot` (a snapshot directory or a directory of them), else the
latest under `$LEEKWARS_PRIVATE/data/game`, else under `../leekwars-private/data/game`.

## Scenario (one JSON object per line)

```json
{
  "id": "anything, echoed",
  "type": "solo",              // solo|farmer|team|battle_royale|boss|war|chest_hunt|colossus, or the number
  "context": "garden",         // test|challenge|garden|tournament|ai_tournament|battle_royale, or the number (default garden)
  "seed": 12345,               // default 1
  "max_turns": 64, "draw_check_life": false, "fight_id": 0, "timeout_ms": 120000,
  "map": null,                 // optional fixed map, upstream's format: {"id", "type", "obstacles": {"cell": obstacle id}, "team1": [cells], "team2": [cells]}
  "farmers": [{"id": 1, "name": "A", "country": "fr"}],   // optional; one is made per farmer id used
  "teams": [
    { "id": 0, "name": "",     // id > 0: a team (team fights; getTeamID/getTeamName)
      "entities": [
        { "id": 1, "name": "L1", "farmer": 1, "level": 100,
          "life": 1000, "tp": 10, "mp": 3, "strength": 0, "wisdom": 0, "agility": 0,
          "resistance": 0, "science": 0, "magic": 0, "frequency": 100, "cores": 1, "ram": 6,
          "weapons": [37], "chips": [1],
          "cell": null,         // start cell, honoured on a fixed map with an id
          "ai": { "entry": "main.leek", "files": { "main.leek": "...", "lib/u.leek": "..." },
                  "version": 4, "strict": false },   // or {"code": "..."}; null: no AI
          "registers": { "key": "value" } } ] } ]
}
```

Every entity field has a default (the values shown, `id` = rank in the scenario, `farmer` =
team rank + 1). Weapons are item ids (37 = pistol), chips are chip ids. An AI's files live in
its farmer's root (paths as on the site: `main.leek`, `lib/u.leek`); two leeks of a farmer may
share files but not disagree on one. Only LeekScript AIs: JavaScript/Python AIs need upstream's
GraalVM isolate image, which the oracle does not fetch.

**Turrets** (team fights): an entity `{"type": "turret"}` (or the `ENTITY_TURRET` code, 3) is
a team's turret as the site's server gives it to the generator: its level, characteristics,
weapons, chips and AI (the team's) are its fields, like a leek's; it has no farmer (−1) and is
named `turret` by default. The runner sets upstream's `EntityInfo.type` (its JSON constructor
always makes leeks); turrets are on neither side of the record, as on the site (decision G-017).

Our scenarios (`leekwars-scenario`) take two extensions the oracle does not: `"boss"` (a boss
fight against `leekwars-boss`'s mobs) and **chests**: an entity `{"type": "chest", "chest":
"iron", "loot": {"228": 1}}` (`type`: `leek` or `chest`, or the `ENTITY_*` code; `chest`:
`wood`, `iron`, `diamond` or 1–3) takes the level, characteristics and chips of real chests of
that kind, no farmer (−1), the kind's name, and plays the built-in chest AI unless `ai` is
given. Put each chest alone in a team after the players' (decision G-016).

## Response (one JSON object per line, same order)

```json
{
  "id": ..., "winner": 0, "duration": 23, "time_ms": 540,
  "exception": null,              // fight failure (stack trace), BAD_REQUEST: …, TIMEOUT, ORACLE_CRASH
  "record": { ... },              // fight/get format: leekwars_fightlog::FightRecord parses it
  "fight_ids": {"1": 0},          // leek id -> fight id (the log uses fight ids)
  "logs": {"1": {"4": [[0, 1, "text", -1, "main.leek", 1]]}},  // upstream's logs: farmer -> action index -> lines
  "ai_logs": {"0": [[4, 1, "text", -1, "main.leek", 1]]},       // the same by fight id: [action index, type, …]
  "turn_ops": [[1, 0, 6230], ...],  // every AI run in order: [turn, fight id, operations]
  "registers": {"2": {"k": "v"}}    // registers saved at the end, by leek id
}
```

- `record.data` is upstream's `Outcome.fight` verbatim (what the site stores); the rest of the
  record (`leeks1/2`, `farmers1/2`, `report`, …) is built from the scenario. `winner` is
  upstream's team index (-1 draw); `record.winner` is the site's (1, 2, … ; 0 draw).
- `record.data.ops` is upstream's: operations by fight id (a summon's go to its summoner).
- Log line types are upstream's (leekscript `AILog`, generator `FarmerLog`): 1 debug,
  2 warning, 3 error, 4 mark, 5 pause, 6/7/8 system message/warning/error (with an error code
  and parameters), 9 mark text, 10 clear marks, 11 too much debug.
- A fight that cannot finish within `timeout_ms` is answered `TIMEOUT` and the runner process is
  restarted (`"fatal": true`). AI infinite loops are not timeouts: they hit the operation limit.

## Game data

Upstream reads `data/{weapons,chips,summons,components}.json` from its working directory. They
have the shape of the site's `data/get-all` tables (`weapons`, `chips`, `summon_templates`,
`components`), so by default the oracle plays with **our snapshot** (the data our engine uses);
`--data upstream` uses upstream's own copy, which lags behind the site. `data-diff` lists the
differences; for upstream 8eb8bde vs snapshot 22e5a583:

- weapons: j_laser `max_uses` 3/4, bazooka `level`, desert and glowing sabers' effect 59 `type` 0/9;
- chips: trebuchet `cooldown` 3/5 and `los` true/false, maturation targets and type,
  grail_protection missing upstream;
- summons: tactician bulb life 400–500 / 500–700;
- components: 20 stat lists differ, 5 components missing upstream.

## How it works

`FightRunner` builds upstream's `Scenario` from ours (entities through `EntityInfo`'s JSON
constructor), installs a `MemoryFileSystem` (`LeekScript.setFileSystem`), and calls
`Generator.runScenario` with an in-memory `RegisterManager` and a `TurnRecorder`. Compiled AIs
stay in upstream's in-memory class cache (the disk cache is off); a file's id hashes its owner,
path and code, so a class is reused only for identical code. Unreleased LeekScript versions
(v5) are open to every farmer. Each runner process works in its own directory
(`oracle/build/work/<n>`, with the chosen `data/` copied in); upstream's stdout goes to its
`stderr.log`.

## Notes for maintainers

- No Gradle: none is installed and upstream's wrapper would download one. The build runs one
  `javac --release <sourceCompatibility>` over the generator's and leekscript's `src/main/java`,
  with the Truffle DSL annotation processor, against the jars of `deps.txt` (Maven Central,
  checked by SHA-256). It warns when an upstream `build.gradle` gains a dependency `deps.txt`
  does not cover.
- The LeekScript commit is always the generator's gitlink (`git ls-tree <commit> leekscript`);
  the build refuses a lock whose `leekscript_commit` disagrees with the pinned generator.
  `--upstream` copies the checkout's `leekscript/` when it is checked out, else fetches its
  gitlink.
- Builds are cached under `oracle/build/{upstream,classes,runner}/<generator12>-<leekscript12>`;
  the directory is disposable (failed builds leave `.tmp-*` directories).

## Validation (`cargo xtask oracle validate`, upstream 8eb8bde + leekscript 87f304f)

100 fights, 25 per fight type (solo, farmer, team, battle royale), random stats, 1–2 weapons
and 0–6 chips per leek, AIs drawn among: empty, shooter (`moveToward` + `useWeapon`), chip
caster, chatty (`say`, `debug`, `debugW`, `debugE`, `mark`, a run-time error on turn 3),
looper (infinite loop: operation limit every turn), and one that does not compile.

| data | solo | farmer | team | battle royale |
|---|---|---|---|---|
| snapshot | 25/25 | 25/25 | 25/25 | 25/25 |
| upstream | 25/25 | 25/25 | 25/25 | 25/25 |

Every record parses as a `FightRecord` and `leekwars_replay::replay` reproduces every action.
With `--data upstream`, 5 of the 100 logs differ from the snapshot run (trebuchet's line of
sight blocks casts), yet still replay: replay feeds the log's decisions, so data that only
*forbids* an action upstream is invisible to it. Data differences are avoided by playing the
oracle with the snapshot.
