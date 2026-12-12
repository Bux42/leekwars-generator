// Smoke and exactness test of the WASM package under Node.js:
//
//   cargo build --release --target wasm32-unknown-unknown -p leekwars-wasm
//   wasm-bindgen --target nodejs --out-dir <pkg> target/wasm32-unknown-unknown/release/leekwars_wasm.wasm
//   node crates/leekwars-wasm/tests/node/smoke.mjs <pkg>
//
// (or `wasm-pack build --target nodejs crates/leekwars-wasm`, pkg = crates/leekwars-wasm/pkg).
// The expected results are the golden files of `leekwars-scenario`, which its Rust tests check
// against the Rust API: the package must produce the same bytes.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const pkg = resolve(process.argv[2] ?? "pkg");
const { Generator, version } = createRequire(import.meta.url)(join(pkg, "leekwars_wasm.js"));

const crates = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const fixtures = join(crates, "leekwars-scenario/tests/fixtures");
const read = (path) => readFileSync(path, "utf8");

const generator = new Generator(read(join(crates, "leekwars-replay/tests/fixtures/game-data.json")));
const duel = read(join(fixtures, "duel.json"));
const golden = read(join(fixtures, "duel.result.json"));

// JSON text in and out: the Rust bytes.
assert.equal(generator.runFightJson(duel), golden);
// Objects in and out.
const result = generator.runFight(JSON.parse(duel));
assert.deepEqual(result, JSON.parse(golden));
// Replay check.
assert.deepEqual(generator.replayCheck(result.record), {
  ok: true,
  actions: result.record.data.actions.length,
  divergence: null,
});
// Errors are thrown.
assert.throws(() => generator.runFight({ teams: [] }), /teams/);
assert.throws(() => new Generator("{}"));
assert.ok(version());

// The public AI verdant, when available: the Rust result's hash.
const verdant = process.env.LEEKWARS_VERDANT ?? join(crates, "../../leekwars-verdant");
if (existsSync(verdant)) {
  const files = Object.fromEntries(
    readdirSync(verdant)
      .filter((f) => f.endsWith(".ls"))
      .map((f) => [f, read(join(verdant, f))]),
  );
  // Same fingerprint as the Rust golden test: a golden recorded for other files is skipped.
  const fp = createHash("sha256");
  for (const name of Object.keys(files).sort()) fp.update(name).update("\0").update(files[name]).update("\0");
  if (fp.digest("hex") !== read(join(fixtures, "verdant.files.sha256")).trim()) {
    console.log("verdant: skipped (files changed since the golden was recorded)");
  } else {
    const scenario = JSON.parse(read(join(fixtures, "verdant.json")));
    for (const team of scenario.teams) for (const e of team.entities) e.ai.files = files;
    const hash = createHash("sha256").update(generator.runFightJson(JSON.stringify(scenario))).digest("hex");
    assert.equal(hash, read(join(fixtures, "verdant.result.sha256")).trim());
    console.log("verdant: same result as Rust");
  }
} else {
  console.log("verdant: skipped (not found)");
}
console.log("leekwars-wasm smoke test: ok");
