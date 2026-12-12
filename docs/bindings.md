# Language bindings: C, Python, WebAssembly

Other programs — Python ML code, the web viewer and editor, anything that can call C — run
fights through three thin bindings. They hold no fight logic: each hands JSON to
`leekwars-scenario` and returns its JSON, so **every binding produces exactly the bytes of the
Rust API**.

| Crate | What | Build | WASM |
|---|---|---|---|
| `leekwars-scenario` | the shared layer: the scenario format, a scenario fight → result with the fight record, replay checks, game data loading (`fs` feature: snapshot directories) | `cargo` | yes (without `fs`) |
| `leekwars-capi` | C ABI: opaque catalog handle, JSON strings in and out, status codes, last error; header `include/leekwars.h` (cbindgen) | `cargo build -p leekwars-capi` | — |
| `leekwars-py` | Python module `leekwars` (PyO3, abi3 ≥ 3.9): fights with the GIL released, parallel batches, snapshots | `maturin` | — |
| `leekwars-wasm` | `wasm-bindgen` package for browsers and Node.js (interpreter only) | `wasm-pack` or `cargo` + `wasm-bindgen` | yes |

## The JSON

- **Scenario** (input): the format of the Java oracle, [`oracle/README.md`](../oracle/README.md)
  § Scenario — fight type, context, seed, turn limit, farmers, teams of leeks (characteristics,
  weapons, chips, start cell), each with its LeekScript AI (files and entry, version, strict)
  and stored registers. Every field has the oracle's default; unknown fields are rejected.
  Fixed maps (`map`) are not supported yet.
- **Result** (output): the oracle's response without its timing:

  | field | |
  |---|---|
  | `id` | the scenario's `id` |
  | `winner` | engine team of the winner (first team 0), −1 draw |
  | `duration` | last turn |
  | `record` | the fight record, `fight/get` format (`leekwars_fightlog::FightRecord`): as the oracle builds it around the official generator's fight JSON (entities in start order then summons, map, actions, deaths, operations) |
  | `fight_ids` | leek id → fight id |
  | `ai_logs` | AI log lines by writer fight id: `[action index, type, …]` |
  | `turn_ops` | every AI run: `[turn, fight id, operations]` |
  | `registers` | registers saved at the end, by leek id |

- **Replay check** (output): `{"ok": bool, "actions": n, "divergence": "…" | null}` —
  `leekwars_replay::replay` on a record.
- **Game data**: the site's `data/get-all` response (as in a snapshot's
  `data-get-all.json.zst`), or a snapshot directory (C and Python).

The record of a scenario fight equals the Java oracle's (checked locally against its response
cache: `cargo test --release -p leekwars-scenario --test oracle -- --ignored`, 628 of 628
identical; skipped without `oracle/build/`) and replays through the engine. Records do not hold
the turn limit: the replay plays the site's 64 turns.

## Python

```sh
python -m venv .venv && . .venv/bin/activate
pip install maturin pytest
maturin develop --release -m crates/leekwars-py/Cargo.toml   # or: maturin build --release …
pytest crates/leekwars-py/tests
```

```python
import leekwars

data = leekwars.GameData.from_snapshot("../leekwars-private/data/game")   # latest snapshot
# or: leekwars.GameData.from_json(open("game-data.json", "rb").read())

scenario = {
    "type": "solo", "seed": 7,
    "teams": [
        {"entities": [{"name": "A", "level": 100, "life": 1000, "strength": 200,
                       "weapons": [37], "ai": {"code": "var e = getNearestEnemy()\nmoveToward(e)\nuseWeapon(e)"}}]},
        {"entities": [{"name": "B", "level": 100, "life": 1000, "weapons": [37],
                       "ai": {"files": {"main.leek": "useWeapon(getNearestEnemy())"}}}]},
    ],
}
result = leekwars.run_fight(data, scenario)             # dict; run_fight_json: str
print(result["winner"], len(result["record"]["data"]["actions"]))

# Many fights on all cores, the GIL released (results in order):
results = leekwars.run_fights(data, [dict(scenario, seed=s) for s in range(1000)], threads=12)

leekwars.replay_check(data, result["record"])           # {"ok": True, ...}
```

`jit=True` runs the AIs with the Cranelift JIT (same results, faster for long AIs). Bad
scenarios raise `ValueError`; unreadable snapshots raise `leekwars.LeekWarsError`. Type stubs:
`leekwars.pyi` (shipped in the wheel).

**Cargo and CI without Python.** The crate is a `cdylib` only, with `test = false`, and the
`extension-module` feature (no link against libpython) is **off by default**: maturin turns
it on (`pyproject.toml`). So `cargo build`/`clippy`/`doc` only need a `python3` interpreter
for PyO3's build script, `cargo test --workspace` never links a Rust test binary against
libpython, and CI's `--all-features` builds the extension without libpython. The Python tests
run with pytest after `maturin develop`.

## JavaScript / WebAssembly

```sh
wasm-pack build --release --target web crates/leekwars-wasm          # browsers → crates/leekwars-wasm/pkg
# without wasm-pack (the CLI version must equal the crate's wasm-bindgen, 0.2.130):
cargo build --release --target wasm32-unknown-unknown -p leekwars-wasm
wasm-bindgen --target nodejs --out-dir pkg target/wasm32-unknown-unknown/release/leekwars_wasm.wasm
node crates/leekwars-wasm/tests/node/smoke.mjs pkg                   # smoke + exactness test
```

```js
import init, { Generator } from "./pkg/leekwars_wasm.js";
await init();
const generator = new Generator(await (await fetch("game-data.json")).text());
const result = generator.runFight({ type: "solo", seed: 7, teams: [/* … */] });  // object
const text = generator.runFightJson(JSON.stringify(scenario));                   // JSON text
generator.replayCheck(result.record);  // { ok, actions, divergence }
```

Inputs are objects or JSON text; errors are thrown as `Error`s. The interpreter runs the AIs
(no JIT in WebAssembly): same results.

## C

```sh
cargo build --release -p leekwars-capi
# → target/release/libleekwars_capi.{so,dylib,dll} and libleekwars_capi.a; header crates/leekwars-capi/include/leekwars.h
cc app.c -I crates/leekwars-capi/include -L target/release -lleekwars_capi -o app
```

```c
#include "leekwars.h"

LwCatalog *catalog = NULL;
if (lw_catalog_from_json(game_data_json, &catalog) != LW_STATUS_OK) {
    fprintf(stderr, "%s\n", lw_last_error());
    return 1;
}
char *result = NULL;
if (lw_run_fight(catalog, scenario_json, NULL /* or "{\"jit\": true}" */, &result) == LW_STATUS_OK) {
    puts(result);                 /* the result JSON */
    lw_string_free(result);
} else {
    fprintf(stderr, "%s\n", lw_last_error());
}
lw_catalog_free(catalog);
```

- Strings are UTF-8, NUL-terminated. Every string the library returns is freed with
  `lw_string_free`; `lw_last_error()` and `lw_version()` are not freed.
- Statuses: `LW_STATUS_OK`, `_NULL_ARGUMENT`, `_INVALID_UTF8`, `_BAD_REQUEST` (bad scenario,
  record, options or game data), `_FAILED` (unreadable snapshot), `_PANIC` (internal error,
  caught). On failure nothing is written to the output pointer and `lw_last_error()` (per
  thread, until the next call on that thread) says why.
- A catalog is immutable: share one between threads; fights may run concurrently.
- The header is generated: `UPDATE_HEADER=1 cargo test -p leekwars-capi --test header`
  rewrites it (the test fails when it is stale).

`unsafe` is denied in `leekwars-capi` (forbidden elsewhere) and allowed item by item — the
exported symbols and the reading of C pointers — each block with a `// SAFETY:` comment: the
C-ABI extension of decision D-036.

## Exactness tests

The bindings are checked against the Rust API through shared golden files in
`crates/leekwars-scenario/tests/fixtures/`:

- `duel.json` → `duel.result.json`: a short fight (a summon, chips, a weapon, logs, marks,
  registers). The Rust test checks `leekwars-scenario`'s bytes, the record's round trip and
  replay, and that the JIT plays the same fight; the C (Rust-side calls of the C functions,
  and a C program compiled with `cc`), Python and Node tests check their output is the same
  bytes.
- `verdant.json` → `verdant.result.sha256`: the public AI verdant against itself (files read
  from `$LEEKWARS_VERDANT`, default `../leekwars-verdant`; skipped when absent, or when its files
  no longer match `verdant.files.sha256` because verdant evolved), compared by
  SHA-256 of the result.

`UPDATE_GOLDEN=1 cargo test -p leekwars-scenario --test golden` rewrites them after a
deliberate engine change.
