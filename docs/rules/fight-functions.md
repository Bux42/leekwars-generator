# Fight functions: the LeekScript fight API

Clean-room catalogue of every fight function the official generator exposes to LeekScript AIs:
signature, return value in every case, what it does in engine terms, its operation cost and
its version differences. Written by reading the Java generator for facts only; everything below
is in our own words. The AI lifecycle (when code runs, budgets, errors, registers, messages) is
in [AIs](ai.md); turn mechanics in [turns](turns.md); attacks, areas, line of sight and
pathfinding in [attacks](attacks.md); effects in [effects](effects.md).

## 0. Conventions

- Citations are `File.java:line` relative to
  `upstream/leek-wars-generator/src/main/java/com/leekwars/generator/` (bare file names
  are unique there); `LS:` prefixes `upstream/leekscript/src/main/java/leekscript/`, `T:`
  the generator tests `src/test/java/test/`. The language specs of `leekscript-rs/docs/spec/`
  are cited as *stdlib*, *operations*, *semantics*, *syntax* with their section numbers (also
  written `stdlib.md §…`, `operations.md §…`). **Open:** marks an unknown.
- **Checklist.** The site's function list (`data-get-all.json` → `data.functions`, snapshot
  2026-12-06, 401 entries) gives names, arity, optional arguments, types and static costs. Its
  categories are used below. Types: `integer`, `real`, `number` (either), `string`, `boolean`,
  `array`, `map`, `set`, `array<integer>`, `function`, `any`; `?` marks an optional argument.
- **Ops** columns give the static cost charged per call (*operations* §2.4, §4.1): it is the
  generator registry's value (`FightFunctions.java`), which equals the site's `operations`
  except where §2.3 says otherwise. "+ dyn" means the function also charges during the call
  (formulas in its section).
- Identifiers: entities are **fids**; cells are cell ids (0…612 on the standard map); weapons
  and chips are **item ids** (the `WEAPON_*` / `CHIP_*` constants); effect types are the
  `EFFECT_*` codes; states the `STATE_*` codes.
- **Self** is the entity whose AI is running: the leek, or the summon when the summoner's AI
  object runs a summon's closure ([AIs](ai.md) §5.2).
- Engine names (Rust, `crates/leekwars-engine/src/actions.rs`): `Fight::use_weapon`,
  `use_chip`, `move_entity`, `summon` (via `use_chip`), `resurrect`, `set_weapon`, `say`,
  `show`, `lama`, `ai_error`, `can_act`. Pathfinding is not in the engine yet: the algorithms
  are named after [attacks](attacks.md) §11.

## 1. Coverage

| Site category | Count | Treated here |
|---|---|---|
| 5 Entity | 68 | §3 (all) |
| 6 Weapon | 21 | §4 (all) |
| 7 Chip | 24 | §5 (all) |
| 8 Field | 17 | §6 (all) |
| 9 Fight | 63 | §7 (all) |
| 11 Network | 6 | §8 (all) |
| 10 Util | 31 | §9: the 11 fight-side ones (`clearMarks`, `deleteRegister`, `getRegister`, `getRegisters`, `setRegister`, `mark`, `markText`, `pause`, `sendNotification`, `show`; `getLoadout` in §7.9). Skipped, language-side (*stdlib* §2, §10, §11; *syntax* §4.11): `clone`, `debug`, `debugC`, `debugE`, `debugW`, `fileRead`, `getDate`, `getInstructionsCount`, `getMaxOperations`, `getMaxRAM`, `getOperations`, `getSourceFile`, `getSourceLine`, `getTime`, `getTimestamp`, `getUsedRAM`, `include`, `jsonDecode`, `jsonEncode`, `typeOf` (20) |
| 1 Math (48), 2 String (14), 3 Array (47), 4 Map (28), 12 Color (4), 13 Set (14), 14 Interval (16) | 171 | skipped: language stdlib (*stdlib* Appendix A) |

Specified: 210 site functions, plus four registered names the site does not list (`lama`,
`getCurrentCooldown`, `getFarestEnemy`, `getFarestAlly`, §10). Skipped: 191.

## 2. How a fight function is called

### 2.1 Registry and dispatch

- The generator registers its functions as "extra" functions of the language
  (`FightFunctions.java:22-657`, `LS:runner/LeekFunctions.java:654`), each with a class name,
  a fixed cost and an ordered list of signatures. The implementation of `f` with class `X` is
  the static method `f` of `XClass`, taking the AI first (`FightFunctions.java:660-672`).
  Constants come from the `FightConstants` enum (§11).
- Overload choice and **argument conversion** are the language's (*stdlib* §1.2–1.5): when the
  static types do not pick a signature, the generic wrapper tries the signatures by run-time
  type and falls back to the first one, converting each argument. Consequences used
  everywhere below:
  - a parameter declared `integer` turns `null` into **0** (v1–4) — e.g. `useWeapon(null)`
    targets entity 0, `getWeaponMinRange(null)` asks for item 0; a real is truncated, a string
    parsed or replaced by its length;
  - a parameter declared `integer?` (shown `integer?` or as an optional entity) keeps `null`;
    anything that is neither a number nor null makes the call return the default of its return
    type (null for nullable returns, 0, false, `""`, an empty array);
  - an `array` parameter given a non-array logs `WRONG_ARGUMENT_TYPE` and returns the default
    in v4+, or runs on a fresh empty legacy array in v1–3;
  - a `function` parameter given a non-function logs `WRONG_ARGUMENT_TYPE` and returns the
    default;
  - Java then narrows integers to 32 bits where it uses them as ids (`(int)` keeps the low 32
    bits).
- `keepNull(0)` on a signature passes a raw `null` first argument through instead of 0
  (`LS:runner/CallableVersion.java:35`); only the four moves of §7.7 use it.

### 2.2 Return conventions

- "None" is **−1** for ids/numbers in v1–4 (an entity, a cell, a summoner, a range of no
  weapon…) and **null** where the registry declares a nullable return (`integer?`, `string?`,
  `array?`): lookups with an explicit entity argument that does not exist return null.
- Lists are new containers each call. Element order is specified per function and summarised in
  §12.
- **Effect array** (`getEffects`, `getLaunchedEffects`): `[type, value, casterFid, turns,
  critical (boolean), itemId (0 if none), targetFid, modifiers]` (`EntityAI.java:833-844`);
  `turns` is the remaining count, −1 infinite.
- **Effect-template array** (`getWeaponEffects`, `getChipEffects`, `getPassiveEffects`,
  `getWeaponPassiveEffects`): `[type, min (real), max (real), turns, targets, modifiers]` with
  `min = value1`, `max = value1 + value2` (`EntityAI.java:822-831`).

### 2.3 Operation charges

- The fixed cost is part of the calling statement's charge (*operations* §2.4, §4.1); dynamic
  charges happen during the call and are checked (`C(n)`) unless stated.
- **Warnings and errors** written by fight functions through the generator's log path cost
  `U(10 000)` (unchecked) each (`EntityAI.java:431-451`); a few go through the language's path
  and cost `C(10 000)` (checked: may raise `TOO_MUCH_OPERATIONS` before the log)
  (*operations* §1.8). Each function below says which.
- Site vs generator static costs. They differ for: `show` (site 8, generator **0**),
  `getInventory`, `getCurrentLoadout` (site 10, generator 0, dynamic charges instead),
  `getPath`, `getPathLength`, `getMessages`, `getLoadout` (site −1 = dynamic, generator 0 +
  dynamic). The generator's value is the one charged. **Open:** whether production's `show`
  costs 0 or 8 (the site list may be newer or older than this checkout).

### 2.4 Versions

| Mechanism | Effect | Source |
|---|---|---|
| `_v1_3` twins | When the declared return type is an array or array-or-null and the AI is v1–3, the call goes to `<name>_v1_3`, which builds a **legacy array** (paying the legacy element charges of *operations* §3.7); v4+ get a v4 array (RAM only). Map and set returns have no twin: `getStats`, `getBulbStats`, `getRegisters` and `getStates` return the v4 map/set in every version (their `_v1_3` twins exist but are never selected). | `LS:compiler/JavaWriter.java:1033-1037`, `LS:compiler/bytecode/GenericFunctions.java:163` |
| `maxVersion = 3` | `getLeek`, `getWeaponMinScope`, `getWeaponMaxScope`, `getCurrentCooldown`, `getLeekOnCell`, `isLeek`, `getFarestEnemy`, `getFarestAlly`: compile error `REMOVED_FUNCTION` from v4 on. Other deprecated names stay callable in every version. | `FightFunctions.java:126,255,259,336,396,403,455,469` |
| `since(5)` | v5 programs call `<name>_v5`: "none" is null instead of −1, an explicit null entity/cell argument means "none" (result null/false) instead of self/0, only the call **without** the argument designates self / the held weapon. v5 is gated (not public); it is noted per function only where useful. | `LS:runner/LeekFunctions.java:716-757`, `V5.java:14-21`, `EntityClass.java:1240-1243` |

### 2.5 Entity arguments

Three resolvers, used as stated per function (`EntityClass.java:41-74`, `:1057-1077`):

- **plain**: no argument or `null` → self; a number → the entity with that fid (any fid ever
  created, dead or alive; summons included until the fight ends); anything else or an unknown
  fid → none (`State.java:658-664`).
- **stat** (stat, equipment and effect reads): plain, then during `beforeFight()` any entity
  other than self is masked → none. Not masked in turns or in `afterFight()`.
- **identity** (`getFarmerCountry`, `getFarmerID`, `getAIID`): plain, then in an anonymous fight
  (AI tournaments) an entity of another farmer → none.

### 2.6 Actions and hooks

Actions (`useWeapon*`, `useChip*`, `summon`, `resurrect`, `setWeapon`, `say`, `lama`, `show`,
all moves) are refused during `beforeFight()`/`afterFight()`: warning `ACTION_DENIED_IN_HOOK`
(`U(10 000)`), failure value returned (−1 for uses/summon/resurrect, 0 for moves, false or
null otherwise) (`EntityAI.java:230-238`). Outside hooks they rely on the engine's "may act"
rule ([attacks](attacks.md) §6.5): an action of an entity that is neither current nor the
awakening plant fails inside the engine with its usual code.

After `useWeapon`, `useWeaponOnCell`, `useChip`, `useChipOnCell`, if self is dead (killed by a
return effect), the AI execution stops silently (`ENTITY_DIED`, no `[1002]`)
(`WeaponClass.java:36-39`, `:53-56`; `ChipClass.java:85-88`, `:112-115`).

---

## 3. Entity (category 5)

Source: `EntityClass.java`; registry `FightFunctions.java:22-245`, `:421-453`. All are
pure reads except `say`, `setWeapon`, `listen` (reads and empties nothing — §3.6). Every
function taking `entity?` uses the **plain** resolver unless the table says "stat" or
"identity"; with no argument it reads self and returns the non-null form.

| Function | Signature | Returns | Resolver | Ops |
|---|---|---|---|---|
| `getLife` | `(entity?: integer)` | current life; null if none | stat | 15 |
| `getTotalLife` | `(entity?)` | max life; null | stat | 15 |
| `getStrength`, `getForce` (deprecated → `getStrength`) | `(entity?)` | strength; null | stat | 15 |
| `getAgility`, `getWisdom`, `getResistance`, `getScience`, `getMagic` | `(entity?)` | that characteristic; null | stat | 15 |
| `getAbsoluteShield`, `getRelativeShield`, `getDamageReturn`, `getPower`, `getFrequency`, `getCores`, `getRAM` | `(entity?)` | that characteristic; null | stat | 15 |
| `getTP`, `getMP` | `(entity?)` | available TP / MP (`total − used this turn`); null | stat | 15 |
| `getTotalTP`, `getTotalMP` | `(entity?)` | TP / MP characteristic; null | stat | 15 |
| `getStat` | `(entity?: integer, stat: integer)` | `base + buff` of stat id `stat` (0 for an id outside 0…17); null | stat | 15 |
| `getStats` | `(entity?)` | map stat id → value for the 16 `STAT_*`; null | stat | 40 |
| `getCell` | `(entity?)` | cell id, or null (dead / none) | plain | 5 |
| `getWeapon` | `(entity?)` | held weapon item id, or null | stat | 15 |
| `getWeapons` | `(entity?)` | `array<integer>` weapon item ids; null | stat | 50 |
| `getChips` | `(entity?)` | `array<integer>` chip ids; null | stat | 40 |
| `getComponents` | `(entity?)` | `array<integer>` component item ids; null | stat | 40 |
| `getEffects` | `(entity?)` | array of effect arrays (§2.2) on the entity; null | stat | 25 |
| `getLaunchedEffects` | `(entity?)` | effect arrays the entity cast; null | stat | 25 |
| `getPassiveEffects` | `(entity?)` | effect-template arrays of its weapons' passives; null | stat | 125 |
| `getStates` | `(entity?)` | `set<integer>` of `STATE_*`; null | stat | 25 |
| `getName` | `(entity?)` | name; null | plain (+ pseudonym) | 15 |
| `getAIName` | `(entity?)` | AI file name; null | plain (+ pseudonym) | 15 |
| `getAIPath` | `(entity?)` | AI file path if the caller's AI owner owns it, else null | plain | 15 |
| `getAIID` (deprecated → `getAIPath`) | `(entity?)` | AI id; null | identity | 15 |
| `getFarmerName` | `(entity?)` | farmer name; null | plain (+ pseudonym) | 15 |
| `getFarmerCountry` | `(entity?)` | country code; null | identity | 15 |
| `getFarmerID` | `(entity?)` | farmer id; null | identity | 15 |
| `getTeamName`, `getCompositionName` | `(entity?)` | string; null (also when unset) | plain | 15 |
| `getTeamID` | `(entity?)` | the host's team id; null | plain | 15 |
| `getSide` | `(entity?)` | engine team index (0-based); null | plain | 5 |
| `getLeekID` | `(entity?)` | real id (summons: −fid); null | plain | 15 |
| `getEntity` | `()` | self's fid | — | 5 |
| `getLeek` | `()` | self's fid; v1–3 only (→ `getEntity`) | — | 5 |
| `getLevel` | `(entity?)` | level; null | plain | 15 |
| `getType` | `(entity?)` | `ENTITY_*` (engine type + 1); null | plain | 15 |
| `getBulbType`, `getPlantType`, `getMobType`, `getChestType` | `(entity?)` | the entity's skin if it is of that kind, else −1; null for an unknown entity | plain | 15 |
| `isSummon` | `(entity?)` | boolean; null for an unknown entity | plain | 10 |
| `getSummoner` | `(entity?)` | summoner fid, −1 if not a summon; null | plain | 15 |
| `getSummons` | `(entity?)` | `array<integer>` living summons it created; null | plain | 15 |
| `isStatic` | `(entity?)` | has state STATIC; false for an unknown entity | plain | 15 |
| `getBirthTurn` | `(entity?)` | turn of creation (1 for starting entities); null | plain | 15 |
| `getEntityTurnOrder` | `(entity?)` | 1-based position in the play order, 0 if absent; null for an unknown **or dead** entity | plain | 30 |
| `getAwakeningZone` | `(entity?)` | awakening radius, 0 for anything else; null | plain | 15 |
| `getPlantTrigger` | `()` | fid of the entity whose entry woke self (during an awakening), else −1 | — | 15 |
| `getPlantTriggers` | `(entity?)` | `array<integer>`: alive entities that already woke it since their own turn start, ascending fid; null | plain | 25 |
| `isAlive`, `isDead` | `(entity: integer)` | boolean; false for an unknown fid | — | 15 |
| `isAlly`, `isEnemy` | `(entity: integer)` | same team as self / other team; false for an unknown fid | — | 15 |
| `getItemUses` | `(item: integer)` | uses of that item by self this turn | — | 15 |
| `setWeapon` | `(weapon: integer)` | boolean | — | 15 |
| `say` | `(message: any)` | boolean | — | 30 |
| `listen` | `()` | array of `[fid, text]` | — | 78 |

### 3.1 Characteristics

- Every characteristic is `base + buff` of [turns](turns.md) §2.2–2.3 (`Entity.java:724-800`);
  life and max life are the separate integers of §2.2 there. **`getStat(STAT_LIFE)` and the
  `STAT_LIFE` entry of `getStats` are `base[life] + buff[life]` — the starting life — not the
  current life** (`EntityClass.java:203-232`).
- `getStats` key order: `STAT_LIFE, TP, MP, STRENGTH, AGILITY, FREQUENCY, WISDOM,
  ABSOLUTE_SHIELD, RELATIVE_SHIELD, RESISTANCE, SCIENCE, MAGIC, DAMAGE_RETURN, POWER, CORES,
  RAM` (`EntityClass.java:212-216`); a v4 map in every version.
- Cores and RAM read here are the characteristics; the AI budgets were fixed earlier
  ([AIs](ai.md) §4).

### 3.2 Equipment and effects

- `getWeapon`: item id of the held weapon (none at fight start unless the host equips one;
  [attacks](attacks.md) §6.6). `getWeapons`: owned weapons in equipping order
  (`Entity.java:428-431`). `getChips`: owned chips in **ascending chip id** (a sorted map,
  `Entity.java:167`, `:1347-1349`). `getComponents`: component item ids in equipping order.
- `getEffects`: effects on the entity in application order; `getLaunchedEffects`: effects it
  cast, in application order ([effects](effects.md) §2.3). `getPassiveEffects`: the passive
  effect templates of all owned weapons, weapon by weapon (`Entity.java:428-431`).
- `getStates`: the state ordinals of [attacks](attacks.md) §6.4, inserted into a set in the
  iteration order of a Java `HashSet` of enum constants (`Entity.java:148`,
  `EntityClass.java:1211-1230`). **Open:** that order depends on identity hash codes and is not
  reproducible; compare as sets. It is a set even in v1–3 (§2.4; the legacy twin is never
  selected).

### 3.3 Identity

- `getName`: the entity's name; for a **leek of another farmer in an anonymous fight**, a
  pseudonym stable for the fight (`EntityClass.java:269-275`, `Pseudonyms.java`). Summons are
  named after their template (or the `summon` name argument), turrets and mobs keep theirs.
- `getAIName`: the scenario's AI name; anonymous + other farmer → pseudonym if it has a farmer
  (> 0), else null (`EntityClass.java:686-696`). `getFarmerName`: same scheme
  (`:756-765`).
- `getAIPath`: the AI file path (as `getSourceFile` renders it) of the file the target runs —
  a summon's is its summoner's — only if that file has the same owner as the caller's file,
  else null (`EntityClass.java:699-724`).
- `getAIID` (no argument): the caller's AI id; with an argument the target's AI object's id
  (`EntityClass.java:1178-1187`). Host data.
- `getTeamID`: the host's team id (0 if the host gives none); `getSide`: the engine's 0-based
  team, the same numbering as `getWinner` (§7.4).

### 3.4 Kind, summons, order

- `getType`: 1 leek, 2 bulb, 3 turret, 4 chest, 5 mob, 6 plant ([turns](turns.md) §2.1 + 1).
- `get{Bulb,Plant,Mob,Chest}Type`: the entity's *skin* when its type matches — for bulbs and
  plants the summon template id (`BULB_*`, `PLANT_*`), for mobs `MOB_*`, for chests `CHEST_*`;
  −1 when the type differs or (no argument) self is not of that type (`EntityClass.java:866-968`).
- `getSummons(entity)`: the entity's team list (insertion order) filtered on "alive summon
  whose summoner is that entity" (`Entity.java:1492-1500`).
- `getEntityTurnOrder`: position in the current play order, 1-based; 0 if the entity is not in
  it (`Order.java:73-75`, `EntityClass.java:1163-1176`).
- `getPlantTriggers` / `getPlantTrigger` / `getAwakeningZone`: [turns](turns.md) §7.3. The list
  holds alive entities only, sorted by fid (`EntityClass.java:1049-1055`). Not masked in hooks.

### 3.5 Predicates

`isAlive`, `isDead`, `isAlly`, `isEnemy` take `integer` (null → entity 0), look the fid up
(dead entities included) and return false when unknown (`EntityClass.java:462-488`). `isAlly`
of self is true. Team = engine team: summons are allies of their summoner; in a battle royale
everyone else is an enemy. v5: a null argument → false.

`getItemUses(item)`: the per-turn use count of [attacks](attacks.md) §8 for self (reset at the
end of each turn), 0 if never used (`EntityClass.java:1232-1238`).

### 3.6 Actions: `setWeapon`, `say`, `listen`

- `setWeapon(w)` (`EntityClass.java:331-354`): hook → false (§2.6). No weapon of the game has
  item id `w` → warning `WEAPON_NOT_EXISTS` (`U(10 000)`), false. Self does not own it →
  warning `WEAPON_NOT_EQUIPPED` (`U(10 000)`), false. Else engine `Fight::set_weapon`
  ([attacks](attacks.md) §6.6: AMPUTATED or TP ≤ 0 → false; else 1 TP, `[13, template]`, true —
  re-equipping the held weapon still costs and logs).
- `say(message)` (`EntityClass.java:356-380`): `message` is rendered with the string conversion
  (*stdlib* §1.10) only after the TP and count checks. Rules and censorship: [turns](turns.md)
  §8.3; delivery to listeners: [AIs](ai.md) §9.1. Engine `Fight::say`.
- `listen()` (`EntityClass.java:398-422`): `[[fid, text], …]` heard by self since its previous
  execution ended ([AIs](ai.md) §9.1); inner pairs are arrays of the AI's family (legacy in
  v1–3).

---

## 4. Weapon (category 6)

Source: `WeaponClass.java`; registry `FightFunctions.java:247-328`. "Weapon" arguments are item
ids looked up among **all weapons of the game** (owned or not) (`Weapons.java:17-19`); only
`useWeapon*` act with the held weapon.

**Held-weapon shorthand** (all scalar getters): the call without argument, **or with −1**, reads
the held weapon (`WeaponClass.java:74-86` and alike). No weapon held / unknown id → the "none"
value of the table.

| Function | Signature | Returns | Ops |
|---|---|---|---|
| `useWeapon` | `(entity: integer)` | `USE_*` code; −1 | 3000 |
| `useWeaponOnCell` | `(cell: integer)` | `USE_*` code; −1 | 3000 |
| `canUseWeapon` | `(weapon?: integer, entity: integer)` | boolean | 45 |
| `canUseWeaponOnCell` | `(weapon?: integer, cell: integer)` | boolean | 45 |
| `getWeaponMinRange`, `getWeaponMaxRange` | `(weapon?: integer)` | range; −1 | 15 |
| `getWeaponMinScope`, `getWeaponMaxScope` | idem; v1–3 only (→ `…Range`) | range; −1 | 15 |
| `getWeaponCost` | `(weapon?)` | TP cost; −1 | 15 |
| `getWeaponMaxUses` | `(weapon?)` | max uses per turn (−1 = unlimited); −1 | 15 |
| `getWeaponLaunchType` | `(weapon?)` | `LAUNCH_TYPE_*`; null | 15 |
| `getWeaponArea` | `(weapon: integer)` | `AREA_*`; null (unknown or non-number) — no held shorthand | 15 |
| `isInlineWeapon` (deprecated → `getWeaponLaunchType`) | `(weapon?)` | launch type is LINE; false | 10 |
| `weaponNeedLos` | `(weapon?)` | needs line of sight; false | 10 |
| `getWeaponName` | `(weapon?)` | name; `""` | 15 |
| `getWeaponEffects` | `(weapon?)` | effect-template arrays (§2.2); null | 125 |
| `getWeaponPassiveEffects` | `(weapon?)` | passive effect templates; null | 125 |
| `getWeaponFailure` (deprecated, no replacement) | `(weapon?)` | always 0 | 15 |
| `getWeaponEffectiveArea` | `(weapon?: integer, cell: integer, from?: integer)` | `array<integer>` cells; null | 78 |
| `isWeapon` | `(value: integer)` | item id is a weapon | 15 |
| `getAllWeapons` | `()` | `array<integer>` every weapon item id, ascending | 200 |

`getWeaponTargets` (site category 9) is in §7.5.

### 4.1 `useWeapon`, `useWeaponOnCell`

- `useWeapon(e)` (`WeaponClass.java:26-41`): hook → −1. Result −1 unless `e` exists, is not
  self and is alive; then (no weapon held → warning `NO_WEAPON_EQUIPPED`, `U(10 000)`, and the
  engine call still happens) engine `Fight::use_weapon(self, cell of e)` and its code
  ([attacks](attacks.md) §6.1, §6.3). Then the `ENTITY_DIED` stop of §2.6.
- `useWeaponOnCell(c)` (`WeaponClass.java:43-58`): hook → −1. −1 unless `c` is a valid cell
  different from self's cell; then the same warning/engine call on `c`.
- Weapon uses are not affected by whether the target cell holds an entity: an empty-cell shot
  is a normal use (TP, uses, effects on whatever stands in the area).

### 4.2 `canUseWeapon`, `canUseWeaponOnCell`

Pure range + line-of-sight test from self's cell (`Map.canUseAttack`, [attacks](attacks.md)
§3.1) (`WeaponClass.java:265-305`). **Not checked:** TP, max uses, ownership, AMPUTATED,
cooldowns.
- One argument: held weapon, target = that entity (its cell) / that cell.
- Two arguments `(w, x)`: weapon `w`, target `x` — **but a null second argument** falls back to
  the one-argument form with `w` as the target (v1–4).
- false if no weapon, unknown target, a target entity without cell, or self without cell.
- v5: a null target → false.

### 4.3 `getWeaponEffectiveArea([weapon,] cell[, from])`

(`WeaponClass.java:369-461`) Weapon/cell decoding as §4.2 (null second argument → one-argument
form). `from` = self's cell unless given. Null if the target cell is invalid, no weapon, or no
`from` cell. Else the cells of the weapon's area cast from `from` onto the cell
([attacks](attacks.md) §5), in area order, **with no caster**: so `AREA_ENEMIES`/`AREA_ALLIES`
weapons return an empty array (`AreaEnemies.java:18-28`). No range or LoS check.

### 4.4 Data getters

`isWeapon(id)` / `isChip(id)` ask the game's item table for the item's type
(`Items.java:24`). Effect templates and passives come from the weapon data in data order. A
weapon's "max uses" is −1 when unlimited, which is also the "none" value.

v5 (`WeaponClass.java:507-645`): only the argument-less call reads the held weapon; −1 or null
ids are unknown weapons; "none" → null (`getWeaponName` stays `""`).

---

## 5. Chip (category 7)

Source: `ChipClass.java`; registry `FightFunctions.java:330-381`. Chip arguments are chip ids
(= item ids). "Owned" functions look the chip up among self's chips (`Entity.getChip`); data
getters among all chips of the game (`Chips.java:17-19`).

| Function | Signature | Returns | Ops |
|---|---|---|---|
| `useChip` | `(chip: integer, entity?: integer)` | `USE_*` code; −1 | 3000 |
| `useChipOnCell` | `(chip: integer, cell: integer)` | `USE_*` code; −1 | 3000 |
| `summon` | `(chip: integer, cell: integer, ai: function, name?: string)` | `USE_*` code; −1 | 1750 |
| `resurrect` | `(entity: integer, cell: integer, chip?: integer)` | `USE_*` code; −1, −6 | 500 |
| `canUseChip` | `(chip: integer, entity: integer)` | boolean | 45 |
| `canUseChipOnCell` | `(chip: integer, cell: integer)` | boolean | 45 |
| `getCooldown` | `(chip: integer, entity?: integer)` | current cooldown entry (0 if none); null | 30 |
| `getChipCooldown` | `(chip)` | the chip's cooldown (−1 = once per fight); 0 if unknown | 15 |
| `getChipCost` | `(chip)` | TP cost; null | 15 |
| `getChipMinRange`, `getChipMaxRange` | `(chip)` | range; null | 15 |
| `getChipMinScope`, `getChipMaxScope` (deprecated → `…Range`, no version bound) | `(chip)` | range; null | 15 |
| `getChipLaunchType` | `(chip)` | `LAUNCH_TYPE_*`; null | 15 |
| `getChipArea` | `(chip)` | `AREA_*`; null (unknown or non-number) | 15 |
| `getChipMaxUses` | `(chip)` | max uses per turn (−1 unlimited); null | 15 |
| `getChipName` | `(chip)` | name; `""` | 15 |
| `getChipEffects` | `(chip)` | effect-template arrays; null | 125 |
| `chipNeedLos` | `(chip)` | boolean; false | 10 |
| `isInlineChip` (deprecated → `getChipLaunchType`) | `(chip)` | launch type is LINE; false | 10 |
| `getChipFailure` (deprecated) | `(chip)` | always 0 | 15 |
| `getChipEffectiveArea` | `(chip: integer, cell: integer, from?: integer)` | `array<integer>`; null | 78 |
| `isChip` | `(value: integer)` | item id is a chip | 10 |
| `getAllChips` | `()` | every chip id, ascending | 200 |

`getChipTargets` (site category 9) is in §7.5.

### 5.1 `useChip`, `useChipOnCell`

- `useChip(chip[, e])` (`ChipClass.java:61-90`): `e` defaults to **self**. Hook → −1. If self
  does not own `chip`: warning `CHIP_NOT_EXISTS` (unknown id) or `CHIP_NOT_EQUIPPED`
  (`U(10 000)`), result −1. Else, if `e` exists and is alive, the result of the fight's chip use
  on `e`'s cell; otherwise −1. Then the `ENTITY_DIED` stop of §2.6.
- `useChipOnCell(chip, c)` (`ChipClass.java:92-117`): same, target cell `c` (−1 if invalid);
  any cell, occupied or not.
- The fight's chip use (`Fight.java:443-459`): a chip with a SUMMON effect **summons without
  AI** (and logs `BULB_WITHOUT_AI` + a help link, `U(10 000)` each, when the template can act —
  [AIs](ai.md) §5.1); otherwise engine `Fight::use_chip` ([attacks](attacks.md) §6.2; a
  resurrection chip used this way is spent for nothing, §7.4 there).

### 5.2 `summon(chip, cell, ai[, name])`

(`ChipClass.java:255-286`) Hook → −1. Invalid cell → −1. Self does not own the chip → warning
(`U(10 000)`), −1. Else engine summon ([attacks](attacks.md) §7, [turns](turns.md) §7.1) with
the function `ai` attached on success and `name` (string-converted) as the summon's name (cut
to 20 UTF-16 units). Returns the summon result code. A non-function `ai` fails the argument
conversion before the call (§2.1). The chip must have a SUMMON effect (−1 otherwise, engine
check 1). Self's death is not checked afterwards. The closure's calling convention:
[AIs](ai.md) §5.

### 5.3 `resurrect(entity, cell[, chip])`

(`ChipClass.java:288-320`) Without `chip`: `CHIP_RESURRECTION` (84), or `CHIP_AWAKENING` (415)
if self owns Awakening but not Resurrection. Hook → −1. Invalid cell → −1. Unknown or
**alive** entity → `USE_RESURRECT_INVALID_ENTITY` (−6). Chip not owned → warning
(`U(10 000)`), −1. Else engine `Fight::resurrect` ([attacks](attacks.md) §7.4,
[turns](turns.md) §5.4) and its code.

### 5.4 `canUseChip`, `canUseChipOnCell`, `getCooldown`

- `canUseChip(chip, e)` / `canUseChipOnCell(chip, c)` (`ChipClass.java:119-136`): self must
  **own** the chip, the target must exist with a cell (entity) or be valid (cell), self must
  have a cell; then the range + LoS test only. TP, cooldown, uses and states are not checked.
- `getCooldown(chip[, e])` (`ChipClass.java:41-59`, `State.java:1719-1728`): the raw cooldown
  entry of `e` (default self; null argument → self; unknown entity → null) or, for a
  team-cooldown chip, of `e`'s team; 0 when absent or for an unknown chip. The entry is the
  stored count of [turns](turns.md) §4.4 (e.g. `c` right after a use with cooldown `c`,
  `ic + 1` for an initial cooldown), not "turns left until usable".

### 5.5 `getChipEffectiveArea(chip, cell[, from])`

(`ChipClass.java:326-397`) Null if `from` (default self's cell) is invalid, the target cell is
invalid, **self has no cell** (even with `from` given), or the chip is unknown. Else the area
cells from `from` as in §4.3 (no caster: ally/enemy areas are empty). The chip need not be
owned.

v5 (`ChipClass.java:463-494`): null entity/cell arguments mean "none" (null/false results).

---

## 6. Field (category 8)

Source: `FieldClass.java` (the 17 site functions, plus `lineOfSight`, which the registry files
under "Field" but the site lists in category 9, see §7.5), `maps/Map.java`, `maps/Cell.java`,
`maps/Pathfinding.java`. Registry entries: `FightFunctions.java:386-413`. No field function is
gated in hooks: all of them answer normally inside `beforeFight`/`afterFight`.

Common rules for this category:

- **Cell arguments** are declared `integer`; the generic argument conversion of the language
  applies (*stdlib* §1.3: `null` → 0, real → truncated, string → parsed or its length…). The
  Java side then narrows the 64-bit value to 32 bits by keeping the low 32 bits
  (`(int)` cast), so `getCellX(4294967301)` is `getCellX(5)` (`FieldClass.java:20,205`).
- A cell id is valid iff `0 ≤ id < cell count` (613 on the standard 18×18 map)
  (`Map.java:397-401`). Every function below treats an invalid id as "no cell".
- **Coordinates.** The engine stores cells with internal coordinates ([attacks](attacks.md) §1:
  `x ∈ [0, 34]`, `y ∈ [−17, 17]`). LeekScript exposes `X = x − (width − 1)` and `Y = y`, so on
  the standard map both range over `[−17, 17]` and the centre cell 306 is `(0, 0)`
  (`FieldClass.java:197-216`).
- **Occupancy** is the map's per-cell entity slot ([attacks](attacks.md) §1.7): dead entities are removed
  from the map, so they are never "on" a cell (`Map.java:820-822`, `Cell.java:133-135`).
- None of these functions charges anything dynamically except `getPath`/`getPathLength` (§6.3).
  When a v1–3 function returns a list it is a legacy array, built element by element, which
  pays the legacy element-creation charges of *operations* §3.7 (`C(1)` + `U(2 + ⌊⌊√n⌋/3⌋)` per
  element); v4+ arrays only pay RAM.

| Function | Signature (args; `?` = optional) | Returns | Ops |
|---|---|---|---|
| `getCellDistance` | `(cell1: integer, cell2: integer)` | integer (Manhattan) or −1 | 15 |
| `getDistance` | `(cell1: integer, cell2: integer)` | real (Euclidean) or −1.0; deprecated → `getCellDistance` | 15 |
| `getCellX` / `getCellY` | `(cell: integer)` | integer or null | 5 |
| `getCellFromXY` | `(x: integer, y: integer)` | integer (cell) or null | 5 |
| `getCellContent` | `(cell: integer)` | integer: 0 empty, 1 entity, 2 obstacle, −1 invalid | 6 |
| `isEmptyCell` | `(cell: integer)` | boolean | 10 |
| `isObstacle` | `(cell: integer)` | boolean (true for an invalid cell) | 10 |
| `isEntity` | `(cell: integer)` | boolean | 10 |
| `isLeek` | `(cell: integer)` | boolean; v1–3 only, deprecated → `isEntity` | 10 |
| `getEntityOnCell` | `(cell: integer)` | integer (fid) or −1 | 15 |
| `getLeekOnCell` | `(cell: integer)` | integer (fid) or −1; v1–3 only, deprecated → `getEntityOnCell` | 15 |
| `isOnSameLine` | `(cell1: integer, cell2: integer)` | boolean | 15 |
| `getObstacles` | `()` | `array<integer>` | 85 |
| `getMapType` | `()` | integer (`MAP_*`) | 5 |
| `getPathLength` | `(cell1: integer, cell2: integer, ignoredCells?: array<integer>)` | integer or null | 0 + dyn (site: −1) |
| `getPath` | `(start: integer, end: integer, ignoredCells?: array<integer>)` | `array<integer>` or null | 0 + dyn (site: −1) |

"v1–3 only" functions carry `maxVersion = 3` in the registry (`FightFunctions.java:396,403`):
calling them from a v4+ AI is the compile error `REMOVED_FUNCTION` (no replacement is
registered, even though the site names one). `getDistance` has no version bound and stays
callable everywhere.

### 6.1 Distances, coordinates, cell content

- `getCellDistance(c1, c2)`: −1 if either cell is invalid (`c1` checked first), else
  `|Δx| + |Δy|` (`FieldClass.java:29-37`, `Pathfinding.java:26-28`). Ignores obstacles.
- `getDistance(c1, c2)`: −1.0 if either is invalid, else `sqrt(Δx² + Δy²)` as a real
  (`FieldClass.java:19-27`, `Map.java:1517-1523`). `getDistance(c, c)` is `0.0`
  (`T:TestFightMapNatives.java:81-86`); an invalid cell gives `-1.0` (`:110-114`).
- `getCellX(c)` / `getCellY(c)`: null for an invalid cell, else `X` / `Y` as defined above
  (`FieldClass.java:204-216`).
- `getCellFromXY(x, y)`: the cell whose internal coordinates are `(x + width − 1, y)` (x and y
  first narrowed to 32 bits); null when outside the coordinate box or on a hole of the diamond
  (`FieldClass.java:197-202`, `Map.java:407-414`). Round-trips with `getCellX`/`getCellY`
  (`T:TestFightMapNatives.java:44-63`).
- `getCellContent(c)`: −1 invalid; 2 if the cell is not walkable (obstacle); else 1 if an entity
  stands on it; else 0 (`FieldClass.java:190-195`). Values match `CELL_EMPTY`/`CELL_ENTITY`
  (=`CELL_PLAYER`)/`CELL_OBSTACLE`.
- `isEmptyCell(c)`: false for an invalid cell; else walkable **and** unoccupied
  (`FieldClass.java:218-223`, `Cell.java:129-131`).
- `isObstacle(c)`: **true** for an invalid cell; else not walkable (`FieldClass.java:225-230`).
- `isEntity(c)`, `isLeek(c)`: false for an invalid cell; else "an entity occupies it" — any
  entity type, not only leeks (`FieldClass.java:232-244`).
- `getEntityOnCell(c)`, `getLeekOnCell(c)`: −1 for an invalid or empty cell; else the
  occupant's fid (`FieldClass.java:176-188`). v5 (`getEntityOnCell_v5`): parameter
  `integer?`; a null cell or "no entity" gives null (`FieldClass.java:341-344`).
- `isOnSameLine(c1, c2)`: false if either is invalid; else same internal x **or** same y
  (`FieldClass.java:246-254`). Same cell → true. Diagonals are not "on the same line".

### 6.2 Map-wide queries

- `getObstacles()`: every non-walkable cell of the map, in ascending cell id — the cells
  covered by a 2×2 obstacle are all listed, not only the anchor the fight log shows. The list is
  computed on the first call and cached on the map for the whole fight (obstacles never change
  after map generation) (`FieldClass.java:314-332`, `Map.java:465-478`). v1–3 build a legacy
  array (`getObstacles_v1_3`), v4+ an array.
- `getMapType()`: the map's theme number + 2 (`FieldClass.java:334-337`). The theme is drawn
  `int(0, 4)` for every random map ([setup](../setup.md)), then overridden: test context → −1 (→ 1,
  `MAP_NEXUS`), tournament context → 5 (→ 7), fixed maps → their own `type`
  (`Map.java:238-249`). So random non-test, non-tournament maps give 2…6.

### 6.3 Paths: `getPath`, `getPathLength`

Both run the A\* of [attacks](attacks.md) §11.2 between two cells (`getPathBetween`, `ends = [end]`,
`Map.java:756-775`) and bill the search. Let `d` = Manhattan distance of the two cells and `S` =
the number of cells the A\* closed (the map's `searchedCells` counter delta, [attacks](attacks.md) §11.2).

`getPathLength(c1, c2[, ignore])` (`FieldClass.java:55-90`), in order:
1. `C(100)`.
2. Invalid `c1` → null; invalid `c2` → null (no further charge).
3. `c1 = c2` → 0.
4. `C(20·d²)`.
5. If the third argument is an array (v4 array or legacy array; anything else, including null,
   means "no list"): `C(n)` with `n` = its size, then each element is converted to an integer
   and taken as a **cell id**; invalid ids are skipped (`EntityAI.java:778-793`).
6. A\* from `c1` to `c2` with that ignore list (empty by default — the caller's own cell is
   *not* ignored automatically).
7. `C(20 · max(0, S − d²))` (`FieldClass.java:47-53`).
8. No path → null; else the number of cells of the path.

`getPath(c1, c2[, ignore])` (`FieldClass.java:96-174`): same steps without step 1's `C(100)`;
invalid cell → null; `c1 = c2` → an empty array; no path → null; else the cells of the path in
walking order, start excluded. v1–3 (`getPath_v1_3`) return a legacy array (with the per-element
legacy charges), v4+ an array.

Path content ([attacks](attacks.md) §11.2): the search may step on an occupied cell only if it is in the
ignore list or is the end; if the last cell of the found path holds an entity that is not in the
ignore list, that cell is dropped. Hence the "path to an entity" stops next to it and
`getPathLength(getCell(), getCell(enemy))` is one less than the walking distance to the enemy's
cell; the start cell's own occupant never matters. Obstacles as `end` are unreachable (null)
after a full search of the reachable area, billed by step 7
(`T:TestFightMapNatives.java:253-271`).

Legacy form: in both functions a **number** as third argument is read as an entity id whose cell
is ignored, with a plain (uncharged) warning in the AI log (`FieldClass.java:120-127,158-165`).
**Open:** the third parameter is declared `array?`; whether the generic call wrapper ever lets a
number through to that branch (instead of failing the conversion) was not determined.

`ops` note: the registry's fixed cost is 0 (`FightFunctions.java:388-395`); the site lists −1
("dynamic"). All charges above are checked `C()` charges made during the call; the enclosing
statement's own post-charge comes after (*operations* §2.3).

---

## 7. Fight (category 9)

Sources: `FightClass.java` (most functions), `FieldClass.java` (`lineOfSight`),
`WeaponClass.java` / `ChipClass.java` (`getWeaponTargets`, `getChipTargets`),
`LoadoutClass.java` (loadouts), `state/State.java`, `state/Order.java`, `maps/Map.java`,
`attack/Attack.java`; registry `FightFunctions.java:304-309,360-361,408-411,418-420,454-607,655-657`.
This section also covers `getLoadout` (site category 10) and the v1–3-only registered names
`getFarestEnemy`, `getFarestAlly` (not in the site list).

Common rules for this category:

- **"Self"** is the entity the running AI currently plays: the leek, or — inside a summon's
  closure — the summon (`BulbAI.java:39-49`, see [AIs](ai.md)). "Its team" is self's team.
- **Entity lists** come from the fight's team lists: team 0's list, then team 1's, …, each in
  insertion order, summons appended to their team when created and kept there (dead or alive)
  until the fight ends (`State.java:549-571,580-597,632-650`, `State.java:1613-1621`). "Enemies"
  = every entity of every other team (chests, mobs, turrets and summons included). An entity id
  is a fid; `getEntity(id)` answers any fid ever created, dead or alive, else nothing
  (`State.java:658-664`).
- **Distances** used by nearest/farthest are **squared Euclidean** (`Map.getDistance2`), not
  the Manhattan cell distance (`Map.java:1521-1523`).
- **Lists** are v4+ arrays (RAM only) or, in v1–3, legacy arrays built by `*_v1_3` twins: the
  compiler appends `_v1_3` to the implementation name whenever the declared return type is an
  array or array-or-null and the AI is v1–3 (`LS:compiler/JavaWriter.java:1033-1037`); each
  element then pays the legacy creation charges (*operations* §3.7). A function declared to
  return a *map* (`getBulbStats`) has no such twin and returns a v4 map even to a v1–3 AI.
- **Ignore lists** (`ignoredCells` of `getCell(s)ToUse*`): if the argument is an array (v4 or
  legacy), `C(n)` (n = size) and each element, converted to an integer, is a **cell id**
  (invalid ids skipped) (`EntityAI.java:778-793`); otherwise (missing, null, non-array) the
  list is `[self's cell]`. A user-supplied list does **not** contain self's cell unless the user
  put it there.
- **Hooks.** Movement is refused during `beforeFight`/`afterFight`: the function returns 0 after
  logging the warning `ACTION_DENIED_IN_HOOK` (unchecked `U(10 000)`, `EntityAI.java:230-238`).
  `getEnemiesLife`/`getAlliesLife` are masked in `beforeFight` (§7.1). `setLoadout` works only in
  `beforeFight`. Everything else answers normally in hooks.
- **v5** (gated, unreleased) twins `<name>_v5` mostly turn "none" (−1) into null and treat an
  explicit null entity/cell as "none" (`V5.java:14-21`); they are listed per group.

| Function | Signature (args; `?` = optional) | Returns | Ops |
|---|---|---|---|
| `getAllies` | `()` | `array<integer>` fids, own team, dead included | 100 |
| `getAliveAllies` | `()` | `array<integer>`, own team, alive (self included) | 100 |
| `getDeadAllies` | `()` | `array<integer>`, own team, dead | 100 |
| `getAlliesCount` | `()` | integer (own team, dead included) | 25 |
| `getAliveAlliesCount` | `()` | integer | 100 |
| `getDeadAlliesCount` | `()` | integer | 25 |
| `getEnemies` | `()` | `array<integer>`, other teams, dead included | 100 |
| `getAliveEnemies` | `()` | `array<integer>` | 100 |
| `getDeadEnemies` | `()` | `array<integer>` | 100 |
| `getEnemiesCount` | `()` | integer (dead included) | 25 |
| `getAliveEnemiesCount` | `()` | integer | 25 |
| `getDeadEnemiesCount` | `()` | integer | 25 |
| `getAlliesLife` | `()` | integer | 50 |
| `getEnemiesLife` | `()` | integer | 50 |
| `getAlliedTurret` | `()` | integer (fid) or null | 15 |
| `getEnemyTurret` | `()` | integer (fid) or null | 15 |
| `getAllEffects` | `()` | `array<integer>` = 1…65 | 200 |
| `getNearestEnemy` | `()` | integer (fid) or −1 | 25 |
| `getFarthestEnemy` | `()` | integer or −1 | 31 |
| `getNearestAlly` | `()` | integer or −1 | 25 |
| `getFarthestAlly` | `()` | integer or −1 | 31 |
| `getNearestEnemyTo` | `(entity: integer)` | integer or null | 35 |
| `getNearestEnemyToCell` | `(cell: integer)` | integer or null | 35 |
| `getNearestAllyTo` | `(entity: integer)` | integer or null | 35 |
| `getNearestAllyToCell` | `(cell: integer)` | integer or null | 35 |
| `getTurn` | `()` | integer | 15 |
| `getNextPlayer` | `(entity?: integer)` | integer (fid); null with an argument not in the order | 20 |
| `getPreviousPlayer` | `(entity?: integer)` | idem | 20 |
| `getFightID` | `()` | integer | 5 |
| `getFightType` | `()` | integer (`FIGHT_TYPE_*`) | 10 |
| `getFightContext` | `()` | integer (`FIGHT_CONTEXT_*`) | 10 |
| `getFightBoss` | `()` | integer | 10 |
| `isBatchFight` | `()` | boolean | 10 |
| `getWinner` | `()` | integer (engine team, −1, −2) | 5 |
| `lineOfSight` | `(start: integer, end: integer, entityToIgnore?: integer \| array<integer>)` | boolean or null | 31 |
| `getWeaponTargets` | `(weapon?: integer, cell: integer)` | `array<integer>` fids or null | 40 |
| `getChipTargets` | `(chip: integer, cell: integer)` | `array<integer>` or null | 40 |
| `getCellToUseWeapon` | `(weapon?: integer, entity: integer, ignoredCells?: array<integer>)` | integer (cell) or −1 | 38 080 + dyn |
| `getCellToUseWeaponOnCell` | `(weapon?: integer, cell: integer, ignoredCells?: array<integer>)` | integer or −1 | 38 080 + dyn |
| `getCellToUseChip` | `(chip: integer, entity: integer, ignoredCells?: array<integer>)` | integer or −1 | 38 080 + dyn |
| `getCellToUseChipOnCell` | `(chip: integer, cell: integer, ignoredCells?: array<integer>)` | integer or −1 | 38 080 + dyn |
| `getCellsToUseWeapon` | `(weapon?: integer, entity: integer, ignoredCells?: array<integer>)` | `array<integer>` or null | 25 834 + dyn |
| `getCellsToUseWeaponOnCell` | `(weapon?: integer, cell: integer, ignoredCells?: array<integer>)` | `array<integer>` or null | 25 834 + dyn |
| `getCellsToUseChip` | `(chip: integer, entity: integer, ignoredCells?: array<integer>)` | `array<integer>` or null | 25 834 + dyn |
| `getCellsToUseChipOnCell` | `(chip: integer, cell: integer, ignoredCells?: array<integer>)` | `array<integer>` or null | 25 834 + dyn |
| `moveToward` | `(entity: integer, mp?: integer)` | integer (MP used) | 500 + dyn |
| `moveTowardCell` | `(cell: integer, mp?: integer)` | integer | 500 + dyn |
| `moveTowardEntities` | `(entities: array<integer>, mp?: integer)` | integer | 500 + dyn |
| `moveTowardLeeks` | idem; deprecated → `moveTowardEntities` | integer | 500 + dyn |
| `moveTowardCells` | `(cells: array<integer>, mp?: integer)` | integer | 500 + dyn |
| `moveTowardLine` | `(cell1: integer, cell2: integer, mp?: integer)` | integer | 500 + dyn |
| `moveAwayFrom` | `(entity: integer, mp?: integer)` | integer | 500 + dyn |
| `moveAwayFromCell` | `(cell: integer, mp?: integer)` | integer | 500 + dyn |
| `moveAwayFromEntities` | `(entities: array<integer>, mp?: integer)` | integer | 500 + dyn |
| `moveAwayFromLeeks` | idem; deprecated → `moveAwayFromEntities` | integer | 500 + dyn |
| `moveAwayFromCells` | `(cells: array<integer>, mp?: integer)` | integer | 500 + dyn |
| `moveAwayFromLine` | `(cell1: integer, cell2: integer, mp?: integer)` | integer | 500 + dyn |
| `getBulbChips` | `(chip: integer)` | `array<integer>` (chip ids) or null | 40 |
| `getBulbStats` | `(chip: integer)` | map stat → `[min, max]` or null | 40 |
| `getBulbCharacteristics` | idem; deprecated → `getBulbStats` | idem | 40 |
| `setLoadout` | `(loadout: any, changeStats?: boolean)` | boolean | 100 |
| `getInventory` | `()` | map or null | 0 + dyn (site: 10) |
| `getCurrentLoadout` | `()` | map | 0 + dyn (site: 10) |
| `getLoadout` *(cat. 10)* | `(path: string literal)` | map, array of maps, or null | 0 + dyn (site: −1) |
| `getFarestEnemy`, `getFarestAlly` *(not listed)* | `()` | as `getFarthest*`; v1–3 only | 31 |

Deprecated aliases (site `deprecated`/`replacement`): `moveTowardLeeks`, `moveAwayFromLeeks`
and `getBulbCharacteristics` are plain aliases with no version bound — same implementation as
their replacement (`FightClass.java:618-629,750-760,919-921`). `getFarestEnemy`/`getFarestAlly`
have `maxVersion = 3` (`FightFunctions.java:455,469`): from v4 on, calling them is the compile
error `REMOVED_FUNCTION`.

### 7.1 Team lists, counts, life, turrets, effects

- `getAllies()` / `getAlliesCount()`: self's team list, dead included (summons too)
  (`FightClass.java:324-342`). `getDeadAllies` / `getDeadAlliesCount`: same list filtered on
  dead (`:295-322`). `getAliveAllies` / `getAliveAlliesCount`: alive members, **self included**
  (`:275-293`).
- `getEnemies()` / `getEnemiesCount()`: every other team's list, dead included
  (`:175-189,201-203`, `State.java:553-571`). `getDeadEnemies[Count]`: the whole fight's entity
  list (all teams, dead included) filtered on "other team and dead" (`:145-173`).
  `getAliveEnemies[Count]`: the fight's alive entities filtered on "other team" (`:115-143`).
  All three walk teams in index order, so they agree on order.
- `getAlliesLife()`: sum of the current life of self's alive team members, self included; in
  `beforeFight` it is self's life only (`:344-351`). `getEnemiesLife()`: sum over alive enemies;
  in `beforeFight` it is 0 (`:191-199`). Sums are 32-bit.
- `getAlliedTurret()` / `getEnemyTurret()`: only in team fights (fight type 2): the first entity
  of type turret in self's team list / in the enemy list, **dead or alive**; otherwise (other
  fight types, no turret) null (`:205-221`).
- `getAllEffects()`: the integers 1 to 65 — the size of the generator's effect table, including
  ids with no effect class such as 63 (`FightClass.java:99-113`, `Effect.java:112-178`).

### 7.2 Nearest and farthest

All scan a list in order, compute the squared Euclidean distance, and keep a candidate only on a
**strict** improvement — on a tie the earliest entity of the list wins.

- `getNearestEnemy()`: −1 if self has no cell; else over alive enemies (team order, §7) with a
  cell, the smallest distance to self's cell; −1 if none (`FightClass.java:38-55`).
- `getFarthestEnemy()` (and `getFarestEnemy`, v1–3): same with the largest distance
  (`:57-93`).
- `getNearestAlly()` / `getFarthestAlly()` (`getFarestAlly` v1–3): over self's alive team
  members with a cell, **self excluded**; −1 if self has no cell or none qualify (`:223-273`).
  A summon's summoner is its ally.
- `getNearestEnemyTo(entity)`: null if the entity does not exist or has no cell (dead); else
  over alive enemies **of self's team** with a cell, the entity itself excluded, the nearest to
  the entity's cell; null if none (`:1264-1287`). The reference entity may be an ally.
- `getNearestEnemyToCell(cell)`: null for an invalid cell; else nearest alive enemy to that
  cell; null if none (`:1296-1315`).
- `getNearestAllyTo(entity)`: null if the entity is unknown or has no cell; over self's alive
  team, excluding both the entity and self (`:1324-1343`).
- `getNearestAllyToCell(cell)`: null for an invalid cell; over self's alive team, self excluded
  (`:1352-1372`). (No cell check on allies: an alive ally always has one.)
- Argument conversion: the entity/cell parameters are declared `integer`, so a null argument is
  entity/cell 0 in v1–4.
- v5: the four no-argument functions return null instead of −1; the four `…To…` functions
  return null for a null argument (`FightClass.java:1485-1499,1673-1687`).

### 7.3 Turn and play order

- `getTurn()`: the play-order round counter ([turns](turns.md) §4.1), 1 during the first round and
  during `beforeFight`; after the last round it has moved on (65 when the turn limit ended the
  fight) and that is what `afterFight` sees (`FightClass.java:95-97`).
- `getNextPlayer()` with no argument: the entity right after the order's **cursor** (the entity
  whose turn it is — during a plant awakening, that is the mover, not the plant), cyclically
  (`FightClass.java:353-355`, `Order.java:87-89`).
- `getNextPlayer(entity)`: null argument → as without argument; a number → that entity; if it
  exists and is in the play order (alive), the next entity cyclically after it; otherwise null
  (`FightClass.java:357-368`, `Order.java:91-95`). Non-number arguments → null.
- `getPreviousPlayer()` / `getPreviousPlayer(entity)`: same, the entity before (cursor − 1,
  wrapping; `Order.java:97-113`) (`FightClass.java:370-385`).
- v5: an explicit null argument gives null (`FightClass.java:1657-1671`).
- (`getEntityTurnOrder`, site category 5, also reads the order: 1-based position, 0 for an entity
  not in the order — `Order.java:73-75`.)

### 7.4 Fight information

Host-supplied values (not derivable from the fight log; a replayer must be given them):
- `getFightID()`: the fight's id (`FightClass.java:1394-1396`).
- `getFightType()`: the engine fight type 0–7 ([turns](turns.md) §1.5) (`:1374-1376`).
- `getFightContext()`: 0 test, 1 challenge, 2 garden, 3 tournament, 4 AI tournament, 5 battle
  royale (`:1378-1380`).
- `getFightBoss()`: the boss id the host set (0 if none) (`:1398-1400`, `Fight.java:136-138`).
- `isBatchFight()`: whether the fight belongs to a batch of fights run for measurement
  (`:1390-1392`, `State.java:1738-1740`).
- `getWinner()`: −1 until the winner is computed (so −1 during every turn and in
  `beforeFight`); in `afterFight` the computed result: the **engine** team index (0-based, not
  the report's +1), −1 draw, −2 chest-hunt "all survivors win" (`FightClass.java:1404-1406`,
  `Fight.java:73,273-316`, `T:TestHooksFight.java:414-433`).

### 7.5 Line of sight and target previews

- `lineOfSight(start, end[, ignore])` (`FieldClass.java:256-312`): null if either cell is
  invalid. Otherwise the core LoS algorithm of [attacks](attacks.md) §4.2 **with no attack** (LoS always
  required) and an ignore list of cells built from the third argument:
  - a number: the cell of that entity (if it exists and has a cell) — self's cell is **not**
    added;
  - an array (v4 or legacy): self's cell (if any), then the cell of each element that is a number
    naming an existing entity with a cell (non-number elements skipped) — elements are
    **entity ids**, not cells;
  - missing/null/anything else: self's cell.
  **Oracle:** an array third argument is billed `C(n)` (n = its size) once both cells are valid
  (an earlier reading said the list was free). `lineOfSight(c, c)` is true
  (`T:TestFightMapNatives.java:182-188`).
- `getWeaponTargets([weapon,] cell)` (`WeaponClass.java:307-360`): one argument → held weapon
  and that cell; two arguments → `weapon` (item id) and `cell`, **except** that a null second
  argument makes the first one the cell with the held weapon (v1–4). Null if no such weapon
  (none held / unknown id); null if the cell is invalid or self has no cell; else the preview of
  [attacks](attacks.md) §9.7 computed from self's cell — **range, launch type and LoS are not checked**.
  v5: a null cell → null (`WeaponClass.java:625-631`).
- `getChipTargets(chip, cell)` (`ChipClass.java:137-163`): chip = any chip of the game by id
  (need not be owned); null if the chip or the cell is unknown; else the same preview from self's
  cell. v5: a null cell → null (`ChipClass.java:482-484`).

### 7.6 Cast-cell searches: `getCellToUse*`, `getCellsToUse*`

All rely on "possible cast cells for a target" ([attacks](attacks.md) §4.4: target walkable, cast mask
order or line scan, free = available or ignored, LoS from candidate with the ignore list) and,
for the singular forms, on the multi-end A\* ([attacks](attacks.md) §11.2). Only charges: the fixed cost
and the ignore list's `C(n)`; the searches are **not** billed by searched cells.

Argument decoding, weapon forms (`FightClass.java:387-476,964-1121`):
- `f(x)`: held weapon, target `x`.
- `f(w, x[, ignore])`: weapon item `w` (any weapon of the game, owned or not; unknown → none),
  target `x`. But if the second argument is null, `w` is taken as the target with the held
  weapon. This applies wherever the second parameter is declared `integer?`
  (`getCellToUseWeapon`, `getCellToUseWeaponOnCell`, `getCellsToUseWeapon`); for
  `getCellsToUseWeaponOnCell` it is declared `integer`, so a null becomes cell 0 and `w` stays the
  weapon (`FightFunctions.java:484-499,564-579`, `T:TestFightFunctionsV5.java:209-216`).
- Chip forms take `(chip, target[, ignore])`, chip = any chip of the game by id. For
  `getCellToUseChip`, a null entity is converted to 0 (entity 0) (`FightClass.java:478-548`).
- "Target" is an entity (its cell; a dead entity has none) for `…Weapon`/`…Chip`, a cell id for
  `…OnCell`.

Singular forms (`getCellToUse*`) return a cell id:
1. −1 if: no weapon/chip, unknown target, target without cell, invalid cell.
2. ignore list (above); `possible` = possible cast cells; −1 if empty.
3. If self's cell is in `possible` → self's cell.
4. Else multi-end A\* from self's cell to the `possible` list, with the ignore list
   (`getCellToUseChipOnCell` passes **no** ignore list to this A\*, `FightClass.java:538`); no
   path → −1; a non-empty path → its last cell; an **empty** path (its only cell was dropped as
   occupied) → −1 for the weapon forms, **self's cell** for the chip forms
   (`FightClass.java:420-425,465-471,502-507,539-544`).
   The result is the endpoint of a walk with no MP limit — it may be unreachable this turn.

Plural forms (`getCellsToUse*`) return the possible cast cells, in the order of [attacks](attacks.md) §4.4,
**not filtered by reachability or MP**: null if no weapon/chip, unknown target/target without
cell, invalid cell, or self has no cell; otherwise an array (possibly empty)
(`FightClass.java:1016-1041,1095-1121,1167-1188,1233-1255`).
In v1–3 (`_v1_3`) the same list as a legacy array.

`getCellToUseWeapon(1)` with no weapon held is −1 and `getCellsToUseWeapon(1)` null
(`T:TestFightFunctions.java:147-153`); an unknown chip or off-map cell gives −1
(`T:TestFightFunctions.java:684-697`).

v5 (`FightClass.java:1505-1651`): a null target is "none" (never entity/cell 0), the held weapon
is meant only by the one-argument form, all four singular forms use the ignore list in the A\*,
"none" is null instead of −1 (an empty path too), and the plural forms keep only the cells a
BFS from self's cell can reach ([attacks](attacks.md) §11.3 "reachable cells", with the ignore list), so the
singular result is always one of the plural cells.

### 7.7 Movement

Engine mapping: each function computes a path ([attacks](attacks.md) §11.2–11.4) and walks it with
`Fight::move_entity(self, path, ctl)` (`State.moveEntity`, [attacks](attacks.md) §11.1: refused silently by
STATIC/ROOTED or a path longer than the MP; MP paid up front; plant awakenings split the walk).
The return value is the MP used (the walked path length, or 0). There is no "can act" check in
the walk itself; outside the entity's turn only a hook or an awakening plant (rooted) could call
it.

MP budget (all functions, `FightClass.java:699-701` and alike, `State.java:1919-1923`): `mp`
missing or exactly −1 → self's current MP; otherwise its low 32 bits; then capped at current MP;
`≤ 0` → returns 0 without any search. `moveTowardCell(c)` passes the current MP directly.

Per function:
- `moveToward(e[, mp])`: `e` must exist and be alive; A\* from self's cell to `e`'s cell, no
  ignore list; walk the first `min(mp, |path|)` cells (`State.java:1919-1936`). Ends next to
  `e` (its cell is dropped as occupied).
- `moveTowardCell(c[, mp])`: self must have a cell, `c` valid and ≠ self's cell; walkable `c` →
  A\* (no ignore list); obstacle `c` → closest-reachable-cell BFS ([attacks](attacks.md) §11.3); walk the first
  `min(mp, |path|)` (`State.java:1942-1963`). An occupied target cell ends one step short.
- `moveTowardEntities(list[, mp])` / `moveTowardLeeks`: each element converted to an integer;
  existing **alive** entities' cells form the end list (order = list order, duplicates allowed);
  none → 0; A\* (no ignore list); first `min(mp, |path|)` cells (`FightClass.java:630-653`).
- `moveTowardCells(list[, mp])`: valid cells of the list as ends (`:659-682`).
- `moveTowardLine(c1, c2[, mp])`: both cells valid and self has a cell; "path toward a line"
  ([attacks](attacks.md) §11.3); truncated to `mp` (`:855-880`).
- `moveAwayFrom(e[, mp])`: `e` must exist and have a cell (dead entities have none); path-away
  from `[cell of e]` with `maxDistance = mp`; the whole path is walked (`:696-715`).
- `moveAwayFromCell(c[, mp])`: valid `c`; path-away from `[c]` (`:729-748`).
- `moveAwayFromEntities(list[, mp])` / `moveAwayFromLeeks`: alive listed entities' cells
  (`:762-785`); `moveAwayFromCells(list[, mp])`: valid listed cells (`:791-814`); none → 0.
- `moveAwayFromLine(c1, c2[, mp])`: both valid; "path away from a line" (`:820-849`,
  `Map.java:973-1004`).

Null first argument: `moveToward`, `moveTowardCell`, `moveAwayFrom`, `moveAwayFromCell` keep a null
first argument (`keepNull(0)`, `FightFunctions.java:511-538`): the call then logs a warning
`WRONG_ARGUMENT_TYPE` through the **checked** log path (`C(10 000)`, may raise
`TOO_MUCH_OPERATIONS`) and returns 0, before any hook check or search (`FightClass.java:578-589`).
Any other value is converted to an integer. List parameters follow *stdlib* §1.3 (v4: a
non-array logs `WRONG_ARGUMENT_TYPE` and returns 0; v1–3: an empty legacy array is used).

Dynamic charges, in this order (`FightClass.java:561-598`):
1. Hook check (`U(10 000)` warning and return 0 in a hook).
2. Mark the map's `searchedCells` counter.
3. `moveToward` only: `C(2000)`.
4. Search and walk (the MOVE actions are logged here).
5. `C(clamp(20·S − 500, 0, 37 580))`, `S` = searched cells since the mark — every A\* closed cell
   and every BFS-dequeued cell, including the one A\* per candidate of path-away searches.
   This charge comes **after** the move: an overflow raised here leaves the move done.

The searches of a plant's AI woken while the walk is in progress are the plant's own: they are
**not** counted in `S` (the pinned generator keeps them apart, `State.getSearchedCells`; oracle:
a walk that wakes a plant whose AI searched 5 cells costs 100 operations less than with them).

### 7.8 Bulb templates

For a chip id `> 0` whose **first** effect is SUMMON and whose summon template exists
(`FightClass.java:882-951`); otherwise null:
- `getBulbChips(chip)`: the template's chip ids in template order.
- `getBulbStats(chip)` / `getBulbCharacteristics`: a map with keys in this order
  `STAT_LIFE(0), STAT_STRENGTH(3), STAT_WISDOM(6), STAT_AGILITY(4), STAT_RESISTANCE(11),
  STAT_SCIENCE(12), STAT_MAGIC(13), STAT_TP(1), STAT_MP(2)`, each mapped to the array
  `[min, max]` of the template (the level-scaling of [turns](turns.md) §7.1 is not applied). Built as a v4
  map and v4 arrays in every version, with the map-insertion charges of *operations* §3.5.

### 7.9 Loadouts (`setLoadout`, `getInventory`, `getCurrentLoadout`, `getLoadout`)

These read host data (the farmer's saved loadouts, inventory and capital rules) that no fight log
contains; they matter for replays only through their effect on the entity ([turns](turns.md) §3 steps
6–8: stats, equipment, `life = maxLife`, budgets recomputed, start order redrawn).

`setLoadout(loadout[, changeStats = true])` (`FightClass.java:1408-1481`):
1. Outside `beforeFight` (main code or `afterFight`): warning `SET_LOADOUT_OUT_OF_HOOK`
   (`U(10 000)`), false.
2. Fight with imposed leeks (`Scenario#loadouts = false`): plain warning (no charge), false
   (`State.java:301-303`).
3. `changeStats` is the truthiness of the second argument.
4. A string names a saved loadout of the entity: unknown → warning `LOADOUT_NOT_FOUND`
   (`U(10 000)`), false; items worn by the farmer's other entities of the fight are removed
   (warning `LOADOUT_ITEMS_UNAVAILABLE`, `U(10 000)`) (`LoadoutClass.java:278-303`).
   Any other value is converted to JSON; a container is an inline loadout (format of
   `getLoadout`/`getCurrentLoadout`), re-parsed from its JSON text with `C(10 · length)`,
   normalised, limited to the farmer's free copies, resolved by the server's rules at the
   entity's level; failures log plain warnings and return false
   (`LoadoutClass.java:209-257`). A non-container non-string is read as a name.
5. Stats are changed only if `changeStats`, the loadout's stats differ, it is within capital, and
   — if it lowers invested capital — a restat potion of the farmer can be consumed; otherwise
   equipment changes alone, with a warning (`U(10 000)`).
6. The loadout is applied (`Entity.java:558-663`); true. Several calls: the last wins.

`getInventory()` (`LoadoutClass.java:319-377`): null when the host gave no inventory; else
`C(10 + T + P)` (T = distinct available templates, P = improved component pieces) and a map
`{weapons: [{item, quantity, forgotten?}], chips: [{item, quantity}], components: [...],
capital}` in ascending template order. Not hook-gated.

`getCurrentLoadout()` (`LoadoutClass.java:411-452`): `C(10 + weapons + chips + component
templates)`; the loadout of self as JSON — `{name, weapons, forgotten_weapons, chips, components,
stats, capitals}`: the loadout's name (`""` without one), the weapon ids in equipment order (forgotten
ones apart), the chip ids ascending, the components, the base characteristics by name (`life`,
`strength`, `wisdom`, `agility`, `resistance`, `science`, `magic`, `frequency`, `tp`, `mp`, `cores`,
`ram`) and the capital invested in each (0 without the server's capital rules) — turned into
LeekScript values like `jsonDecode`'s result without its up-front charge: an object with sorted
fields (`C(1)` per field) in v4+, legacy arrays in v1–3. Without components, loadout names and
capital rules (the engine and the oracle have none), `components` is `[]`, `name` `""` and every
capital 0 (oracle).

`getLoadout(path)` (`LoadoutClass.java:46-105`, registry `setFileArgument`,
`FightFunctions.java:655`): `path` must be a string literal; the compiler replaces it by the
file's text, with the same compile errors as `fileRead` (*stdlib* §11.8): a non-literal argument
(or the function used as a value) is `FILE_PATH_EXPECTED`, reported at the argument (oracle:
`probe.leek:4 : 58 : FILE_PATH_EXPECTED`); the manifest marks the function
(`HostFunction::file_argument`). At run time:
`C(10 · length)`; invalid JSON or no loadout → error log (no charge), null; else the normalised
loadout (items resolved to ids, names cut to 60 code points, unknown items dropped with a
warning) or an array of them. **Open:** the charges of converting the JSON result into LeekScript
values (`LeekValueManager.parseJSON`) were not traced.

---

## 8. Network (category 11)

Source: `NetworkClass.java`, `EntityAI.java:45-125` (message values), `:483-491` (boxes);
registry `FightFunctions.java:609-620`. Box lifetime, caps, cross-version conversion and
delivery order: [AIs](ai.md) §9.2.

| Function | Signature | Returns | Ops |
|---|---|---|---|
| `sendTo` | `(entity: integer, type: integer, params: any)` | boolean | 15 |
| `sendAll` | `(type: integer, params: any)` | null | 40 |
| `getMessages` | `(entity?: integer)` | array of `[author, type, params]`; null | 0 + dyn (site: −1) |
| `getMessageAuthor` | `(message: array)` | integer | 5 |
| `getMessageType` | `(message: array)` | integer | 5 |
| `getMessageParams` | `(message: array)` | any | 5 |

- `sendTo(e, type, params)` (`NetworkClass.java:16-29`): `e` = self → false; unknown fid →
  false; otherwise the message `(self fid, type, params)` is offered to `e`'s box — false if
  the box's cap for self's side (ally/enemy relative to `e`) is reached, else true. Dead and
  enemy receivers are allowed. `params` is stored by reference. Not hook-gated.
- `sendAll(type, params)` (`NetworkClass.java:31-39`): to every **alive** member of self's team
  other than self, in team list order; refusals ignored; returns null. The message is copied
  once for the whole team, when the first receiver whose box has room takes it (no copy, no
  charge, when every box is full); `sendTo` refuses a full box before paying the copy.
- `getMessages([e])` (`NetworkClass.java:41-96`): `e` missing or −1 → self's box (an explicit
  null converts to 0, entity 0). Charges `C(100)` first; unknown `e` → null (nothing more).
  A mob's box read by anyone but the mob → empty array (no further charge). Else
  `C(100 × number of messages)`, then one entry per message in arrival order, each a new array
  `[author fid, type, copy of params]` of the reader's family; the copy is a deep clone with the
  cloning charges of *operations* §3.3, or a cross-family conversion at `C(1 + size)` per
  container ([AIs](ai.md) §9.2). Any entity's box may be read.
- `getMessageAuthor(m)` / `getMessageType(m)` / `getMessageParams(m)`
  (`NetworkClass.java:98-114`): if `m` has exactly 3 elements, element 0 / 1 / 2; else 0 / 0 /
  null. A non-array `m` fails the argument conversion (v4: `WRONG_ARGUMENT_TYPE`, result 0 or
  null; v1–3: an empty legacy array is used, same results). **Open:** a 3-element array whose
  first or second element is not an integer makes the host cast fail — a fatal error mapped by
  *semantics* §8.4 (probably `IMPOSSIBLE_CAST`).

---

## 9. Util (category 10, fight side)

Source: `UtilClass.java`; registry `FightFunctions.java:622-652`. None of these produces a
fight-log action except `show`.

| Function | Signature | Returns | Ops |
|---|---|---|---|
| `show` | `(cell: integer, color?: integer)` | boolean | **0** (site: 8, §2.3) |
| `mark` | `(cells: integer \| array<integer>, color?: integer, duration?: integer)` | boolean | 164 |
| `markText` | `(cells: integer \| array<integer> \| map, text?: any, color?: integer, duration?: integer)` | boolean | 164 |
| `clearMarks` | `()` | null | 15 |
| `pause` | `()` | null | 30 |
| `getRegister` | `(key: string)` | string or null | 15 |
| `setRegister` | `(key: string, value: string)` | boolean | 50 |
| `deleteRegister` | `(key: string)` | null | 16 |
| `getRegisters` | `()` | map string → string | 25 |
| `sendNotification` | `(title: string, message?: string)` | boolean | 50 |

`getLoadout` (also category 10) is in §7.9. The site's `setRegister` declares `value: string`;
the registry takes any value and renders it with the string conversion.

### 9.1 `show`

(`UtilClass.java:238-263`) Hook → warning (`U(10 000)`), false. Invalid cell → false. Fewer than
1 TP → false. Already 5 shows this turn → false. Else 1 TP spent, the show counter incremented,
`[205, cell, "rrggbb"]` logged with the colour's low 24 bits as 6 lower-case hex digits
(default colour `0xFFFFFF`) (`ActionShowCell.java`, `util/Util.java:49-54`); true. Engine
`Fight::show`. The checks come before the payment, unlike `say` ([turns](turns.md) §8.3).

### 9.2 Registers

(`UtilClass.java:20-82`) Keys and values are rendered with the string conversion. All
functions act on the registers of self, or of self's **summoner** when self is a summon. Rules
(lazy load, limits, saving, sorted order): [AIs](ai.md) §8.
- `getRegister(k)`: the value, null if absent.
- `setRegister(k, v)`: false if the key is longer than 100, the value longer than 5 000, or a
  101st key; else stores it, true (`Registers.java:42-59`).
- `deleteRegister(k)`: removes it if present; null.
- `getRegisters()`: a v4 map of all entries in sorted key order, in every version (the legacy
  twin is never selected, §2.4).
No hook gating: registers can be read and written in `beforeFight`/`afterFight`.

### 9.3 Console marks and pauses

These only write farmer-log entries ([AIs](ai.md) §10) and never affect the fight:
- `mark(cells[, color = 0x000000[, duration = 1]])` (`UtilClass.java:129-163`): `cells` is a
  cell id (invalid → false) or an array of them. For an array, invalid ids are skipped but the
  output keeps the array's size, so the unused trailing slots are cell **0**; all invalid →
  false. Entry `[fid, 4, [cells], "rrggbb", duration]`; true.
- `markText(cells[, text = "X"[, color = 0xFFFFFF[, duration = 1]]])`
  (`UtilClass.java:187-236`): like `mark`, text rendered and cut to its first 10 UTF-16 units,
  entry type 9. A **map** `cells` writes one entry per (cell, text) pair, no validity check,
  true.
- `clearMarks()`: entry type 10 (`UtilClass.java:165-168`). `pause()`: entry type 5
  (`UtilClass.java:124-127`).
- Colours and durations are truncated to 32 bits. Marks are not hook-gated.

### 9.4 `sendNotification(title[, message])`

(`UtilClass.java:88-122`) The farmer is self's (a summon's summoner's). False when that entity
is not a leek or has no farmer (turrets, mobs, test bots), when `title` is null, when the
farmer already has 50 notifications in this fight, or when the cleaned title is empty. Text
cleaning: cut to 2 × limit UTF-16 units, control characters and line separators → spaces,
trimmed, cut to `limit` code points (title 50, message 200). The notification goes to the
fight outcome, not to the log; true.

---

## 10. Registered names absent from the site list

| Name | Registry | Behaviour |
|---|---|---|
| `lama()` | Entity, 30 ops (`FightFunctions.java:112`) | Hook → null. Fewer than 1 TP → null. Else 1 TP, `[201]`, null (`EntityClass.java:382-391`). Engine `Fight::lama`. |
| `getCurrentCooldown(chip[, entity])` | Chip, 30 ops, v1–3 only (`FightFunctions.java:333-336`) | Warning `DEPRECATED_FUNCTION` (→ `getCooldown`, `U(10 000)`), returns null (`ChipClass.java:28-39`). |
| `getFarestEnemy()`, `getFarestAlly()` | Fight, 31 ops, v1–3 only | as `getFarthestEnemy` / `getFarthestAlly` (§7.2). |

v5-only test helpers and namespaces are out of scope.

---

## 11. Constants

The fight constants are the `FightConstants` enum (`FightConstants.java:12-543`), installed
next to the language constants (*stdlib* §14.2). Each has a value and a type: all are integers
except `CRITICAL_FACTOR`, `EROSION_DAMAGE`, `EROSION_POISON`, `EROSION_CRITICAL_BONUS`, which are
reals (`FightConstants.java:497-501`). They are not version-gated. The site list has 472
constants: 450 fight constants (categories 5, 6, 7, 8, 9, 11, 13) and 22 language ones
(categories 1 Math, 3 sort orders, 10 `TYPE_*` and the deprecated `INSTRUCTIONS_LIMIT` /
`OPERATIONS_LIMIT`, 12 colours) specified in *stdlib*. The enum also defines 12 old names the
site does not list (`EFFECT_FORCE` 3, `EFFECT_AGILITY` 4, `EFFECT_MP` 7, `EFFECT_TP` 8,
`EFFECT_BUFF_DAMAGE` 1, `EFFECT_BUFF_HEAL` 2, `EFFECT_BUFF_RELATIVE_SHIELD` 5,
`EFFECT_BUFF_ABSOLUTE_SHIELD` 6, `EFFECT_BUFF_DEBUFF` 9, `EFFECT_BUFF_TELEPORTATION` 10,
`MESSAGE_BUFF_FORCE` 7, `USE_TOO_MUCH_SUMMONS` −5); they are usable in AIs.

Mapping to our codes (`leekwars-data` `codes.rs`, `stat.rs`; engine `stat.rs`):

| Prefix | Meaning | Our type |
|---|---|---|
| `EFFECT_*` (types) | effect type ids | `EffectType` (same numbers; aliases `BUFF_FORCE` = `BuffStrength`, `INVERT` = `Invert` (permutation), `BOOST_MAX_LIFE` = `BoostMaxLife` (vitality), `SLIDE_TO` = `Attract`) |
| `EFFECT_TARGET_*` | effect target mask bits | `EffectTargets` (`NOT_CASTER` 0 and `ALWAYS_CASTER` 32 are deprecated, no flag) |
| `EFFECT_MODIFIER_*` | effect modifier bits | `EffectModifiers` |
| `STAT_*` | stat ids for `getStat`/`getStats` | engine `FightStat` (same numbers, 7 and 8 unused) |
| `STATE_*` | state ordinals | `EntityState` (only the 8 exposed states; `getStates` can also return 1, 5, 7, 8, 10 — RESURRECTED, HEAVY, MAGNETIZED, CHAINED, PETRIFIED — which have no constant) |
| `USE_*` | use result codes | `UseResult` (`USE_FAILED` 0 never produced) |
| `ENTITY_*` | `getType` values | `EntityType` (engine type + 1) |
| `BULB_*`, `PLANT_*` | summon template ids (`getBulbType`, `getPlantType`) | summon template ids of the game data |
| `MOB_*`, `BOSS_*`, `CHEST_*` | mob skins, boss ids (`getFightBoss`), chest skins | host data |
| `CELL_*` | `getCellContent` values | — |
| `MAP_*` | `getMapType` values (theme + 2) | `MapTheme` |
| `AREA_*` | area ids (`AREA_PLUS_1` = `AREA_CIRCLE_1` = 3) | `Area` |
| `LAUNCH_TYPE_*` | launch types | `LaunchType` |
| `FIGHT_TYPE_*`, `FIGHT_CONTEXT_*` | `getFightType`, `getFightContext` | `FightType`, `FightContext` |
| `MESSAGE_*` | conventional message types for `sendTo`/`sendAll` (no engine meaning) | — |
| `WEAPON_*`, `CHIP_*`, `COMPONENT_*` | item ids | catalog `weapon(item)`, `chip(id)`, component items |
| `MAX_TURNS` 64, `SUMMON_LIMIT` 8, `CRITICAL_FACTOR` 1.3, `EROSION_*` | engine constants ([turns](turns.md), [effects](effects.md)); `MAX_TURNS` is the default, not the scenario's limit | — |

Values (generated from the site list; † = deprecated):

- **`EFFECT_MODIFIER_*`** (5): STACKABLE=1, MULTIPLIED_BY_TARGETS=2, ON_CASTER=4, NOT_REPLACEABLE=8, IRREDUCTIBLE=16

- **`EFFECT_TARGET_*`** (7): NOT_CASTER=0†, ENEMIES=1, ALLIES=2, CASTER=4, NON_SUMMONS=8, SUMMONS=16, ALWAYS_CASTER=32†

- **`EFFECT_*`** (67): DAMAGE=1, HEAL=2, BUFF_FORCE=3†, BUFF_STRENGTH=3, BUFF_AGILITY=4, RELATIVE_SHIELD=5, ABSOLUTE_SHIELD=6, BUFF_MP=7, BUFF_TP=8, DEBUFF=9, TELEPORT=10, INVERT=11, BOOST_MAX_LIFE=12, POISON=13, SUMMON=14, RESURRECT=15, KILL=16, SHACKLE_MP=17, SHACKLE_TP=18, SHACKLE_STRENGTH=19, DAMAGE_RETURN=20, BUFF_RESISTANCE=21, BUFF_WISDOM=22, ANTIDOTE=23, SHACKLE_MAGIC=24, AFTEREFFECT=25, VULNERABILITY=26, ABSOLUTE_VULNERABILITY=27, LIFE_DAMAGE=28, STEAL_ABSOLUTE_SHIELD=29, NOVA_DAMAGE=30, RAW_BUFF_MP=31, RAW_BUFF_TP=32, POISON_TO_SCIENCE=33, DAMAGE_TO_ABSOLUTE_SHIELD=34, DAMAGE_TO_STRENGTH=35, NOVA_DAMAGE_TO_MAGIC=36, RAW_ABSOLUTE_SHIELD=37, RAW_BUFF_STRENGTH=38, RAW_BUFF_MAGIC=39, RAW_BUFF_SCIENCE=40, RAW_BUFF_AGILITY=41, RAW_BUFF_RESISTANCE=42, PROPAGATION=43, RAW_BUFF_WISDOM=44, NOVA_VITALITY=45, ATTRACT=46, SLIDE_TO=46†, SHACKLE_AGILITY=47, SHACKLE_WISDOM=48, REMOVE_SHACKLES=49, MOVED_TO_MP=50, PUSH=51, RAW_BUFF_POWER=52, REPEL=53, RAW_RELATIVE_SHIELD=54, ALLY_KILLED_TO_AGILITY=55, KILL_TO_TP=56, RAW_HEAL=57, CRITICAL_TO_HEAL=58, ADD_STATE=59, TOTAL_DEBUFF=60, STEAL_LIFE=61, MULTIPLY_STATS=62, DAMAGE_TO_RESISTANCE=63, SUPERINFECTION=64, RAW_SHACKLE_STRENGTH=65

- **`STAT_*`** (16): LIFE=0, TP=1, MP=2, STRENGTH=3, AGILITY=4, FREQUENCY=5, WISDOM=6, ABSOLUTE_SHIELD=9, RELATIVE_SHIELD=10, RESISTANCE=11, SCIENCE=12, MAGIC=13, DAMAGE_RETURN=14, POWER=15, CORES=16, RAM=17

- **`STATE_*`** (8): UNHEALABLE=2, INVINCIBLE=3, PACIFIST=4, DENSE=6, ROOTED=9, STATIC=11, STERILE=12, AMPUTATED=13

- **`USE_*`** (11): INVALID_STATE=-8, MAX_USES=-7, RESURRECT_INVALID_ENTITY=-6, TOO_MANY_SUMMONS=-5, INVALID_POSITION=-4, INVALID_COOLDOWN=-3, NOT_ENOUGH_TP=-2, INVALID_TARGET=-1, FAILED=0†, SUCCESS=1, CRITICAL=2

- **`ENTITY_*`** (6): LEEK=1, BULB=2, TURRET=3, CHEST=4, MOB=5, PLANT=6

- **`BULB_*`** (10): PUNY=1, FIRE=2, HEALER=3, ROCKY=4, ICED=5, LIGHTNING=6, METALLIC=7, WIZARD=8, TACTICIAN=11, SAVANT=12

- **`PLANT_*`** (3): CORN=9, CHILLI_PEPPER=10, PROTOTAXITE=13

- **`MOB_*`** (18): NASU_SAMURAI=1, FENNEL_KING=2, EVIL_PUMPKIN=3, GRAAL=4, RED_CRYSTAL=5, GREEN_CRYSTAL=6, BLUE_CRYSTAL=7, YELLOW_CRYSTAL=8, TURBAN=9, WARTY=10, HUBBARD=11, OFFSPRING=12, NASU_SEITO=13, NASU_WARRIOR=14, NASU_RONIN=15, FENNEL_KNIGHT=16, FENNEL_SQUIRE=17, FENNEL_SCRIBE=18

- **`BOSS_*`** (5): NASU_SAMOURAI=1†, NASU_SAMURAI=1, FENNEL_KING=2, EVIL_PUMPKIN=3, FENNEL_PUMPKIN=1023

- **`CHEST_*`** (3): WOOD=1, IRON=2, DIAMOND=3

- **`CELL_*`** (4): EMPTY=0, ENTITY=1, PLAYER=1†, OBSTACLE=2

- **`MAP_*`** (11): NEXUS=1, FACTORY=2, DESERT=3, FOREST=4, GLACIER=5, BEACH=6, TEMPLE=7, TEIEN=8, CASTLE=9, CEMETERY=10, CHESS=11

- **`AREA_*`** (16): POINT=1, LASER_LINE=2, CIRCLE_1=3, PLUS_1=3, CIRCLE_2=4, CIRCLE_3=5, PLUS_2=6, PLUS_3=7, X_1=8, X_2=9, X_3=10, SQUARE_1=11, SQUARE_2=12, FIRST_INLINE=13, ENEMIES=14, ALLIES=15

- **`LAUNCH_TYPE_*`** (7): LINE=1, DIAGONAL=2, STAR=3, STAR_INVERTED=4, DIAGONAL_INVERTED=5, LINE_INVERTED=6, CIRCLE=7

- **`FIGHT_TYPE_*`** (8): SOLO=0, FARMER=1, TEAM=2, BATTLE_ROYALE=3, BOSS=4, WAR=5, CHEST_HUNT=6, COLOSSUS=7

- **`FIGHT_CONTEXT_*`** (6): TEST=0, CHALLENGE=1, GARDEN=2, TOURNAMENT=3, AI_TOURNAMENT=4, BATTLE_ROYALE=5†

- **`MESSAGE_*`** (13): HEAL=1, ATTACK=2, DEBUFF=3, SHIELD=4, BUFF_MP=5, BUFF_TP=6, BUFF_STRENGTH=7, BUFF_AGILITY=8, MOVE_TOWARD=9, MOVE_AWAY=10, MOVE_TOWARD_CELL=11, MOVE_AWAY_CELL=12, CUSTOM=13

- **`WEAPON_*`** (41): PISTOL=37, MACHINE_GUN=38, DOUBLE_GUN=39, DESTROYER=40, SHOTGUN=41, LASER=42, GRENADE_LAUNCHER=43, ELECTRISOR=44, MAGNUM=45, FLAME_THROWER=46, M_LASER=47, GAZOR=48, B_LASER=60, KATANA=107, BROADSWORD=108, AXE=109, J_LASER=115, ILLICIT_GRENADE_LAUNCHER=116, MYSTERIOUS_ELECTRISOR=117, UNBRIDLED_GAZOR=118, REVOKED_M_LASER=119, RIFLE=151, RHINO=153, EXPLORER_RIFLE=175, LIGHTNINGER=180, NEUTRINO=182, BAZOOKA=184, DARK_KATANA=187, ENHANCED_LIGHTNINGER=225, UNSTABLE_DESTROYER=226, SWORD=277, HEAVY_SWORD=278, ODACHI=408, EXCALIBUR=409, SCYTHE=410, QUANTUM_RIFLE=428, DESERT_SABER=429, SUN_SPEAR=440, PLUTONIUM_BAZOOKA=506, GLOWING_SABER=609, FIREWORK=626

- **`CHIP_*`** (122): SHOCK=1, ICE=2, BANDAGE=3, CURE=4, FLAME=5, FLASH=6, ROCK=7, PROTEIN=8, STRETCHING=9, DRIP=10, VACCINE=11, SEVEN_LEAGUE_BOOTS=12, WINGED_BOOTS=13, LEATHER_BOOTS=14, MOTIVATION=15, ADRENALINE=16, RAGE=17, SPARK=18, PEBBLE=19, SHIELD=20, HELMET=21, ARMOR=22, WALL=23, RAMPART=24, STEROID=25, DOPING=26, REFLEXES=27, WARM_UP=28, FORTRESS=29, STALACTITE=30, ICEBERG=31, ROCKFALL=32, LIGHTNING=33, LIBERATION=34, REGENERATION=35, METEORITE=36, TELEPORTATION=59, ARMORING=67, INVERSION=68, PUNY_BULB=73, FIRE_BULB=74, HEALER_BULB=75, ROCKY_BULB=76, ICED_BULB=77, LIGHTNING_BULB=78, METALLIC_BULB=79, REMISSION=80, CARAPACE=81, RESURRECTION=84, DEVIL_STRIKE=85, WHIP=88, LOAM=89, FERTILIZER=90, ACCELERATION=91, SLOW_DOWN=92, BALL_AND_CHAIN=93, TRANQUILIZER=94, SOPORIFIC=95, SOLIDIFICATION=96, VENOM=97, TOXIN=98, PLAGUE=99, THORN=100, MIRROR=101, FEROCITY=102, COLLAR=103, BARK=104, BURNING=105, FRACTURE=106, ANTIDOTE=110, PUNISHMENT=114, COVETOUSNESS=120, VAMPIRIZATION=121, PRECIPITATION=122, ALTERATION=141, WIZARD_BULB=142, PLASMA=143, JUMP=144, COVID=152, ELEVATION=154, KNOWLEDGE=155, WIZARDRY=156, REPOTTING=157, THERAPY=158, MUTATION=159, DESINTEGRATION=160, TRANSMUTATION=161, GRAPPLE=162, BOXING_GLOVE=163, CORN=164, CHILLI_PEPPER=165, TACTICIAN_BULB=166, SAVANT_BULB=167, SERUM=168, CRUSHING=169, BRAINWASHING=170, ARSENIC=171, BRAMBLE=172, DOME=173, MANUMISSION=174, HEMORRHAGE=273, PRISM=276, SHURIKEN=411, KEMURIDAMA=412, FIRE_BALL=413, TREBUCHET=414, AWAKENING=415, AWEKENING=415, THUNDER=416, KILL=417, APOCALYPSE=418, DIVINE_PROTECTION=419, EXASPERATION=425, PROTOTAXITE=441, MATURATION=442, SUPERINFECTION=443, PIQUANT=444, CAPSAICIN=445, SUGAR=446, POPCORN=447, GRAIL_PROTECTION=448, NEUTRONIUM=625

- **`COMPONENT_*`** (57): CORE=290, CORE2=291, CORE3=292, BATTERY=293, IRON_PLATE=294, AMAZONITE_PLATE=295, OBSIDIAN_PLATE=296, SPRING=297, COPPER_SPRING=298, ELINVAR_SPRING=299, SSD=300, NUCLEAR_CORE=301, FAN=302, SDCARD=303, CD=304, NEURAL_CORE=305, NEURAL_CORE_PRO=306, POWER_SUPPLY=307, CHIYEMBEKEZO=308, UZOMA=309, KIRABO=310, LIMBANI=311, THOKOZANI=312, RAM=313, RAM2=314, RAM3=315, MOTHERBOARD=316, PROPULSOR=317, PROPULSOR2=318, MORUS=319, HYLOCEREUS=320, APPLE=321, NEPHELIUM=322, BLUE_MANGO=323, WATERCOOLING=324, STRAWBERRY=365, CHESTNUT=366, BLUE_PLUM=369, KIWI=370, QUINCE=371, ONION=372, ORANGE=373, SOURSOP=374, HOKAJIN=375, PEAR=376, MOTHERBOARD2=381, MOTHERBOARD3=382, SWITCH=383, SWITCH2=384, RGB=385, RECOVERY_CORE=406, RECOVERY_RAM=407, WALNUT=591, COCOA=593, AMETHYST_RING=595, GYROSCOPE=597, LEVITATOR=599

- **other** (6): EROSION_DAMAGE=0.05, EROSION_CRITICAL_BONUS=0.1, EROSION_POISON=0.1, CRITICAL_FACTOR=1.3, SUMMON_LIMIT=8, MAX_TURNS=64


---

## 12. Hidden state and iteration orders

Everything an AI can observe whose value is not a pure function of the visible fight state, and
every list order. Reproducing these exactly is required for identical AI decisions, hence
identical logs.

**Entity, item and data lists**

- `getWeapons`: equipping order. `getChips`: ascending chip id. `getComponents`: equipping order.
  `getAllWeapons` / `getAllChips`: ascending item id over the whole game catalog
  (`Weapons.java:10`, `Chips.java:10`: sorted maps).
- `getEffects` / `getLaunchedEffects`: application order of the effects ([effects](effects.md)
  §2.3); stacking merges into the existing entry and keeps its place. `getPassiveEffects`:
  weapon by weapon, each weapon's passives in data order.
- `getStates`: Java `HashSet<EntityState>` iteration order — **not reproducible** (identity hash
  codes); compare as sets (§3.2).
- `getSummons`: team list order. `getPlantTriggers`: ascending fid.
- `getStats` / `getBulbStats`: fixed key orders (§3.1, §7.8). `getRegisters`: keys sorted by
  UTF-16 code units.
- `listen()`: arrival order; says are delivered at `say` time to the other alive entities in
  ascending fid. `getMessages()`: arrival order in the box, which is emptied at the end of the
  owner's execution ([AIs](ai.md) §9).
- `getInventory`: ascending template id (§7.9).
- `getCooldown`: the raw stored entry (§5.4), so the value depends on whether the cooldown came
  from a use, an initial cooldown or a summon's initial cooldown ([turns](turns.md) §4.4, §7.2).
- `getAIName`, `getName`, `getFarmerName` in anonymous fights: pseudonyms (`Pseudonyms.java`);
  `getAIID`, `getTeamID`, `getFarmerID`, `getFarmerCountry`, `getLeekID`, `getAIPath`: host data
  not in the fight log.

**Fight and field functions** (details in §6–§7):

- **Team-list order** underlies every entity list and every nearest/farthest tie: teams in index
  order, each team's list in insertion order (starting entities by fid within their team,
  summons appended at creation, dead summons kept until the fight ends)
  (`State.java:549-571,580-597,632-650`, `Fight.java:251-255`). `getAllies`, `getAliveAllies`,
  `getDeadAllies`, `getEnemies`, `getAliveEnemies`, `getDeadEnemies` return fids in that order.
  In a battle royale each entity is its own team, so "enemies" = all others in fid order of
  their teams.
- **Nearest/farthest ties**: strict comparison on squared Euclidean distance while scanning that
  order — the first entity at the best distance wins (`FightClass.java:38-93,223-273,1264-1372`).
  Two entities at Manhattan distance 3 can differ here (`(3,0)` → 9, `(2,1)` → 5).
- **Turret lookups** return the first turret of the list, dead or alive (`FightClass.java:205-221`).
- **`getObstacles` order**: ascending cell id, computed once and cached on the map for the fight
  (`Map.java:465-478`); all covered cells of multi-cell obstacles are included.
- **Cast-cell order** (`getCellsToUse*`, v4): the order of [attacks](attacks.md) §4.4 — for LINE launch type
  the target first (if `min = 0`), then by distance with directions +x, −x, +y, −y inside each
  distance; otherwise the cast-mask order (x offset ascending, then y offset). The v5 plural
  keeps that order after the reachability filter (`Map.java:1267-1291`: wanted-list order).
- **`getCellToUse*` choice**: self's cell if it is a cast cell; else the end cell the multi-end
  A\* reaches first, i.e. decided by the binary-heap tie-breaking of [attacks](attacks.md) §11.2 (weights
  `cost + min Manhattan to any cast cell`, neighbour order S, W, N, E). Not "the closest cast
  cell by distance" in general.
- **Path results** (`getPath`, all `moveToward*`): the single A\* path of [attacks](attacks.md) §11.2 —
  its heap order fixes which of several shortest paths is returned. `moveAwayFrom*` candidates
  are sorted by squared distance to the threat, descending, with a **stable** sort (ties keep
  circle-mask ring order) and the first candidate with a path of length ≤ MP wins
  (`Map.java:1006-1038,1050-1058`).
- **`searchedCells`**: one map-wide, monotonic counter (never reset during the fight),
  incremented once per A\* closed cell and once per dequeued cell of the closest-reachable BFS;
  the reachable-cells BFS and the cast-cell scans do not count (`Map.java:65,1123-1125,1174,1476`).
  Path and move charges use the delta across the call, so: (1) exact parity needs the exact
  A\*/BFS ([attacks](attacks.md) §11.2–11.3); (2) searches made by a plant AI woken during a walk are billed
  again to the walker's move (`FightClass.java:561-565`). `getCellToUse*` searches move the
  counter but are billed nothing beyond their fixed cost.
- **No path cache**: a path cache keyed by start/end/ignore list existed but is commented out;
  every call searches anew (`Map.java:752-775`).
- **Order cursor**: `getNextPlayer()`/`getPreviousPlayer()` without argument read the order's
  cursor, not self — they differ from `getNextPlayer(getEntity())` inside a plant awakening (the
  cursor is the mover) and in hooks (cursor at position 0) (`Order.java:87-113`).
- **`getWinner`** is −1 until the end-of-fight computation (`Fight.java:73,258`).
- **Host values** a replay must be fed: fight id, boss, batch flag, context, map theme for fixed
  maps, loadout/inventory/capital data (`FightClass.java:1374-1406`, `LoadoutClass.java:319-452`).
- **`getAllEffects`** depends on the generator's effect-table length (65 here); a newer
  generator with more effects would return more (`Effect.java:112-178`).

**AI-side state that changes results**

- The AI random generator ([AIs](ai.md) §7) and the order in which an AI and its summons draw.
- The operation counter and the RAM total (`getOperations`, `getUsedRAM`): a budget overflow
  depends on the exact charges of every call, including the searched-cell charges above.

---

## 13. Corrections and precisions from the Java oracle

Measured with `cargo xtask oracle compare` (probe AIs calling each function with a spread of
arguments and logging `getOperations()` after each call; see [controllers](../controller.md)).
These override the sections above where they disagree.

- **Argument conversion** (§2.1), by the declared type of the overload chosen by the argument
  count: `integer` → the language's integer conversion (`null` → 0, strings parsed and billed as
  usual); `integer?` → a number (reals truncated) or `null`, anything else (string, boolean,
  container) makes the call return its result type's default **without** any charge (`getLife("2")`
  → `null`, `getSummons("2")` → `[]`, `canUseWeapon("abc")` → `false`); `Array<integer>?` /
  `Array?` → `null` or an array, anything else → the default, silently (`getPathLength(0, 1, 0)`
  → `null`, `getCellToUseWeapon(0, null, 0)` → `0`); `Array<integer>` / `Array` in v4+ given a
  non-array → `WRONG_ARGUMENT_TYPE` logged as an **error** entry (type 8, `C(10 000)` checked)
  with parameters `[1-based index, value, its type, "Array (V4+)"]`, then the default.
- **Maps built by fight functions** (`getStats`, `getBulbStats`, `getRegisters`) pay the
  map-insertion charge `U(3)` per entry (*operations* §3.5); arrays and sets pay nothing (v4).
- **Lists read element by element** are billed `C(1)` per element: the list of
  `moveTowardEntities`/`moveTowardCells`/`moveAwayFromEntities`/`moveAwayFromCells` (only when
  the MP budget is > 0), and the cell list of `mark`/`markText`. `mark`/`markText` with a cell that
  is neither a number nor an array (`null`, string, boolean, object) → `false`, no entry.
- **Team messages** (§8): the payload is copied when sent (`sendTo`: once, only if the
  receiver's box has room; `sendAll`: once for the whole team, when the first receiver with room
  takes it, nothing if every box is full) and again for each message read by `getMessages`, each copy billed `C(cost)` with
  cost = arrays and sets `1 + n`, maps `1 + 4n`, objects `2n`, plus their contents; scalars free.
- **`sendNotification`**: `false` without a title, for a non-leek or farmer-less entity, or
  after 50 notifications of the farmer in the fight; otherwise the title and the message are
  rendered with the string conversion (billed like any rendering) and the call answers `true`
  unless the cleaned title is empty.
- **Host data seen by AIs**: `getTeamName` of an entity without a team is `""` (not `null`);
  `getAIPath` starts at the farmer's root folder (`"/main.leek"`).
- **Farmer-log entries of fight functions** (warnings `CHIP_NOT_EQUIPPED`… and the
  `HELP_PAGE_LINK` "summons" entry) carry the LeekScript trace like language errors, and an
  empty parameter list `[]` when they have no parameter; `CHIP_NOT_EQUIPPED` and
  `WEAPON_NOT_EQUIPPED` carry `[id, item name]`, `ACTION_DENIED_IN_HOOK` `[function name]`.
- **`setLoadout(x, changeStats)`** with a non-boolean second argument is a fatal
  `IMPOSSIBLE_CAST` `[value, "boolean"]`.
- **Open (language side, not fight functions):** rendering a container to a string (debug,
  `string()`, concatenation) costs one more operation per 64 characters of output in the
  reference than in `leekscript-rs`; this is the only cause of the remaining probe divergences
  on list-returning functions (`getAllWeapons`, `getObstacles`, `getCellsToUse*`…).

## Open points

1. `show` static cost: generator 0, site 8 (§2.3).
2. `getStates` order is a JVM `HashSet` order (§3.2, §12).
3. `getMessageAuthor`/`getMessageType` on a 3-element array with non-integer elements: exact
   fatal error (§8).
4. Whether the generic wrapper ever passes a number to the legacy "entity to ignore" branch of
   `getPath`/`getPathLength` (§6.3).
5. Charges of converting loadout JSON into LeekScript values (§7.9); loadout behaviour depends on
   host data (inventory, capital, restat potions) absent from fight records.
6. Fork provenance: v5 variants, hooks, loadouts and the searched-cell metering of path and move
   functions may be newer than some fights of the corpus; the corpus replays exactly from
   logged decisions, which does not exercise these AI-side charges (*operations* §0).
7. Summons' spending in the reported `ops` ([AIs](ai.md) §4.4).
