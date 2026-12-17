# Boss fights

How the four boss fights of the site are set up and how their mobs behave, in our own words.
`leekwars-boss` implements it: the arenas (`arena.rs`, data in `data/bosses.json`), the
cipher (`cipher.rs`) and the mobs' AIs (`mobs.rs`). Scenarios ask for a boss with
`"boss": "<name or id>"` (`leekwars-scenario`).

**Sources.** The mobs' AIs are **not public**. The official generator (upstream `8eb8bde`)
knows boss fights only as a fight type (`TYPE_BOSS` 4), the `MOB_*` / `BOSS_*` constants, the
boss chips (`CHIP_KILL` 417, `CHIP_APOCALYPSE` 418, `CHIP_DIVINE_PROTECTION` 419,
`CHIP_GRAIL_PROTECTION` 448) and an entity hook that lets the hosting server plug in its own
entity classes: the mobs' behaviour lives on the server, in no public repository of the
leek-wars organisation (searched). The Java oracle therefore cannot play a mob: everything
below about behaviour was reverse-engineered from real fight records, and checked against them
turn by turn (§8). Sources are cited as:

- `R:<fight id>`: a `fight/get` record (public; 1,000 harvested from the boss rankings, the
  owner's leeks' histories and earlier collections; 438 recent ones, id ≥ 54,000,000, replay
  through our engine — 410 exactly to the end, the other 28 up to a late divergence).
- `E:<page id>`: an encyclopedia page (fr): 9239 *Les Boss*, 9247 *Apocalypse*, 9248
  *Protection divine*, 9250 *Exaspération*, 14639 *Protection du Graal*.
- `U:`: upstream constants (facts only, no code).

## 1. The four bosses

| Boss | id | Map | Level | Mobs | Advice (E:9239) |
|---|---|---|---|---|---|
| Nasu Samurai (`nasu_samurai`) | 1 | 1 (theme 6) | 100 | samurai, rōnin, 3 warriors, 3 pupils (`nasu_seito`) | group level 450 |
| Fennel King (`fennel_king`) | 2 | 2 (theme 7) | 200 | king, scribe, 4 knights, 2 squires, Graal, 4 crystals | group level 1,200 |
| Evil Pumpkin (`evil_pumpkin`) | 3 | 3 (theme 8) | 300 | pumpkin, hubbard, turban, warty (+ sleeping hubbard, turban, warty, offspring) | 8 leeks of level 301 |
| Fennel & Pumpkin (`fennel_pumpkin`) | 1023 | 1023 (theme 8) | 300 | both sides: 21 mobs, 10 of them sleeping | — |

A party is 1 to 8 leeks (E:9239); a farmer has at most 4, so 5+ leeks need a group of farmers,
which the site forms over its websocket (out of reach of the HTTP API). The fight is of type 4
(boss) on a fixed map (`data.map.id` = the boss id), the leeks are team 1 and the mobs team 2
(fight farmer 0, `type` 4 in `data.leeks`).

## 2. Setup

- **Map**: fixed obstacles per boss (`bosses.json`, `map.obstacles`, from R:55435283,
  R:55427104, R:55329231, R:55137779); identical in every record of a boss.
- **Leeks' cells**: fixed by slot (the order of the party), the same in every record:
  Nasu 474, 528, 508, 562, 563, 561, 473, 543; Fennel 228, 491, 563, 588, 404, 566, 558, 36;
  Pumpkin 92, 301, 475, 515, 520, 384, 224, 80; Fennel & Pumpkin as Fennel but slots 6–7 on
  549, 540.
- **Mobs' cells**: fixed per mob, except the **crystals**, which start on cells that vary
  between records with no relation to the fight's seed: the server draws them before the fight.
  Fennel King's start inside the castle: 216 distinct cells over 2,481 starts of the won and
  lost records (`crystal_cells` in `bosses.json`; a cell such as 17, just outside the wall, is
  never used); Fennel & Pumpkin's anywhere on the map (distance 2–29). Our engine draws them
  from the seed among those cells.
- **Sleeping mobs**: on the pumpkin side some mobs start dead (no cell, `life` shown 0); they
  enter through awakenings (§6).
- **Characteristics**: the same in every record (`bosses.json`). Records do **not** list the
  mobs' chips; `bosses.json` lists every chip each mob was seen using (plus 415/425 on the
  pumpkin side, E:9239: *Réveil* and *Exaspération*; the Graal also has 418).
- **Start order**: the usual frequency order (R:*). Seito frequency 1,000, Fennel King 1,000,
  Pumpkin 10,000 and Graal 10,001 make them play first in their team.

Mob summary (life, TP/MP, main weapon): samurai 2,000, 16/5, katana-like 408; rōnin 1,200,
15/7; warrior 800, 15/5; seito 500, 10/3; Graal 1,000, 20/0; crystals 1, 0/0; king 10,000,
19/5, Excalibur 409; scribe 6,000, 18/5; knight 4,000, 14/4; squire 2,000, 15/5; pumpkin
24,000, 26/3, weapon 410; hubbard 12,000; turban 11,000; warty 13,000; offspring 8,000.

## 3. Turn-1 lines

Spoken at the start of the first turn (R:54002927 and every Nasu/Fennel record): samurai
"Nani ?!" then "お前たち全員を切り刻んでやる！"; the first seito to play "Des poireaux ! Ils sont
rentrés dans le camp !"; Fennel King (Fennel King only) "Oyez ! De vils poireaux nous assaillent
aux portes du château !" then "Activez le Graal ! Montez-leur de quel bois on se chauffe !".

## 4. Protections

- **Divine protection** (419, E:9248) gives every ally the permanent, irreducible
  *Invincible* state, removable only by a total debuff such as Exasperation. The Graal casts it
  on its first turn, the crystals excluded (Fennel King); the pumpkin casts it on its first
  turn (Evil Pumpkin, Fennel & Pumpkin). **Grail protection** (448, E:14639) is the same chip
  for the Graal of Fennel & Pumpkin.
- **Awakening** (415) resurrects a dead ally with permanent invincibility.
- An invincible entity takes no damage; displacement (push, attract, swap) still applies.

## 5. The Graal and the crystals (Fennel King, Fennel & Pumpkin)

The Graal and the crystals never move by themselves; the crystals never act (R:*, 100 %
agreement §8). On each Graal turn after the first:

1. **Its living crystals are all aligned → Kill** (417) on itself, unless a crystal died
   since its previous turn and is still dead (then Apocalypse, below, comes first): the Graal dies, its
   protection ends with it, every mob becomes vulnerable. Aligned: in engine square coordinates
   with the Graal at (gx, gy), red on (gx, gy+k), green on (gx, gy−k), blue on (gx+k, gy),
   yellow on (gx−k, gy), any k ≥ 1; a beam passes through entities, an obstacle between the
   Graal and a crystal breaks it (on these maps only the red beam can meet one, E:9239).
   **Dead crystals do not count**: over the 634 Graal turns of the 103 recent Fennel records
   (raw actions, not only the replayed part), every turn with its four crystals dead is a kill
   (16 of 16), and turns with one to three dead crystals kill or not as the living ones are
   placed. With four living crystals it kills on every aligned board of the replayed turns
   (95) and never otherwise.
2. Otherwise **fire ball** (413, range 2–6, line of sight) on the nearest enemy in reach
   whose area spares the crystals, or nothing.

**Apocalypse** (418, E:9247) is announced for crystals "destroyed during the Graal's turn"
(E:9239). It never appears in the won records, but it does in **46 of the 432 lost Fennel King
records** (`lost.jsonl`, e.g. R:55324856, R:55320916, R:55335895): the Graal casts it on its
own turn and every player-side entity dies at once (Kill on each), which ends the fight.
Counting resurrections (players kill a crystal and resurrect it, 5 life of 10, on a cell of
its beam: 401 crystal resurrections in 2,000 Fennel King records, e.g. R:54060403, all four on
turn 2) settles the rule: of the Graal turns in those records, **46 began with a crystal that
had died since the Graal's previous turn and was still dead, and the Graal cast Apocalypse on
all 46; 253 began with crystals that had died and were all resurrected since, and it cast it on
none** (9,578 turns with no crystal death: none). Consequences:

- **Our Graal** casts it when fewer crystals live than at its previous turn, before checking
  its kill condition (item 1): a crystal killed after the others are aligned still brings
  the apocalypse; one killed and resurrected before the Graal's turn is safe.
- **Kill + resurrect** is the players' main way to place crystals: resurrection (84, range
  1–2, 18 TP, cooldown 15) works on an enemy entity and puts it on the chosen free cell.
- **For players**: never end a round with a crystal dead while the Graal is not solved;
  solve it by aligning the four living crystals (116 of the 187 won records lost no crystal before the
  Graal died).

To win, the crystals must die too (E:9239).

While the Graal lives no mob damages a crystal in the records (after its death mobs killed 12
of them): our mobs then skip any attack whose area reaches one of their crystals.

## 6. The cipher (Evil Pumpkin, Fennel & Pumpkin)

The pumpkin side speaks numbers in Glagolitic numerals (U+2C00–2C08 units, U+2C09 and
U+2C0B–2C12 tens, U+2C13–2C19, 2C1B, 2C1C hundreds; written hundreds, tens, units, a zero digit
left out). A mob speaks at most one number a turn, on a share of its turns that depends on the
mob and the boss (`speak` in `bosses.json`; won and lost records, R:55766697 included):

| Boss | Mob: share of its turns with a number |
|---|---|
| Evil Pumpkin (456 records) | pumpkin 88.7 %, hubbard 75.6 %, warty 74.7 %, turban 71.5 %, offspring 66.1 % |
| Fennel & Pumpkin (48 records) | scribe 86.0 %, fennel king 72.6 %, pumpkin 70.8 %, hubbard 61.4 %, knight 59.4 %, turban 49.2 %, squire 36.2 %, warty 27.1 %, offspring 16.7 % |

A silent turn is not a lack of TP (F&P: 2,573 silent turns with TP, 38 without; EP: 9,085 and 5)
and the number comes first in the turn 9 times in 10: our mobs draw it at the start of the turn
with the mob's share. Simulated with these shares (sprout against the pumpkin bosses, 40
fights each), F&P speaks 6.0 numbers and checks 1.56 times a round (records: 4.8 and 1.37; ours
are short lost fights with every mob alive) and Evil Pumpkin 4.7 and 0.97 (records: 3.9 and
1.03); every mob speaking on every turn gave F&P about 11.5 numbers a round.

- **Blocks**: every 3 numbers spoken form a block encoding a cell C (0–612): concatenated in one
  of the 6 orders, the three numbers give C × p × q with p and q primes > 612; C is the largest
  cell that fits (575 of 595 blocks of the records decode; `cipher::decode_cell`).
- **The block's cell** is a free cell. On the exact replays (`boss-study`, 251 decoded blocks
  of Evil Pumpkin records), at the start of the turn of the mob speaking a block's first
  number, the cell was never occupied (0 of 251), and its mean distance to the nearest entity
  was 5.3 cells against 5.8 for a uniform free cell. An earlier count from moves-only position
  tracking (371 of 2,143 blocks starting on a player's cell) did not hold on the exact
  replays. Our model draws a uniform free cell; the server's rule is unknown.
- **Check**: the first pumpkin-side mob to play after a block is complete, if a mob of its side
  is dead and it can say its phrase (1 TP), checks the cell; a mob that cannot (its TP shackled
  away, or unable to act) leaves the check to the next one (R:55766697: the Evil Pumpkin, held
  at 0 TP from turn 2, never checked; the Fennel King and hubbard did). Free: it says
  "ⱂⱃⰻⰲⰵⱅ ⰱⱃⰰⱅ!" and awakens a dead ally on C (415).
  Taken: it says "ⰽⱁⱂⰻⰾⰵ!!" and casts **Exasperation** (425) on itself: all its effects and
  states are removed (its invincibility included) and it takes 20 % vulnerability for 1 turn
  (E:9250). 42 of the 54 awakenings of the records land on the decoded cell (the rest follow
  blocks that do not decode or overlap).
- **Consequence for players**: listen to the numbers, decode the block, and have an entity on C
  before the next pumpkin-side turn: the checker exasperates itself and becomes vulnerable;
  every free check brings a sleeping mob back, invincible.
- **What winners do** (the 124 Evil Pumpkin and 21 Fennel & Pumpkin records harvested, all
  won): a median of 11 exasperations and 0 awakenings per Evil Pumpkin fight, about 12 turns.
  Of 2,092 checks followed with positions, 1,363 found the decoded cell held: 728 by a summon
  of the players, 612 by a leek, 23 by a mob; 217 found it free and awakened; in the other 512
  our position tracking (moves and deaths only) disagrees with the outcome. Blocking the cipher, mostly with summons, is how these
  fights are won. On the exact replays, 509 of 546 checks found the cell held (93 %), and in
  almost every case the holder was not on it when the block's last number was spoken: a
  summon created on it (210) or an entity moved there (up to 20 cells, teleports included)
  between that number and the check, usually the very next mob turn. The turn order leaves
  one leek (and its summons, which play right after it) between two mobs, so the entity right
  after the speaker of the last number must reach the cell.
- **When the cell is not held** (330 lost Evil Pumpkin records): the dead mob comes back
  invincible on the cell, at its own slot of the starting order (it plays right after its
  awakener in 157 of 2,811 awakenings only); with more mobs than leeks alive, mobs play
  several turns in a row, fewer of our turns fall between a block and its check, holds get
  rarer and more mobs wake: the lost fights have a median of 4.5 awakenings (and still 12
  exasperations), the won ones 0.

## 7. The fighters (every other mob)

**Kits are drawn per fight.** The records never list mob chips, but what each instance uses
over a whole fight varies: Fennel King's knights show (elevation, fortress), (armor,
elevation) or (armor, cure) on top of flame, protein and remission; squires (motivation,
rampart) or (protein, wall); in 52 of 271 Nasu fights no warrior ever casts shield or wall,
while the others cast both from turn 1. Same-type mobs of one fight differ (knights: 133 of
152 fights), so the draw is per instance. `bosses.json` keeps, per mob, the chip sets used by
every instance that played at least 8 turns, with counts (`kits`); each simulated instance
draws one by its count, keeping the boss mechanics' chips (`MobSpec::draw_chips`).

Our model of their turns, a generic fighter driven by its kit, fitted to the records
(`mobs.rs`):

1. Antidote when poisoned.
2. Heals (elevation included): the hurt ally or itself (life below max, crystals and Graal
   excepted) with the lowest life share it can reach this turn, walking there first. Seitos
   bandage whoever is hurt within MP + range 9 times in 10, and pick the lowest share 7 times
   in 10; heals come before the attack (a knight heals, then swings once).
3. Buffs and shields not active yet, on itself (or the nearest ally without it for chips with
   a minimum range), **within the TP the turn's attack leaves**: a knight that can reach an
   enemy swings its sword twice (12 of its 14 TP) and skips its 3-TP protein; far from the
   enemies it buffs.
4. When an enemy is within its engagement distance (seito 11, warrior 13, others the whole
   map): attacks with the item of best expected damage from a cell within its MP, again while
   TP last (area attacks may aim at a cell next to the enemy, as warriors' rockfalls do);
   else moves toward the nearest enemy (teleporting when far) and attacks again.
5. Liberation on an enemy carrying 2+ effects of its allies; then walks toward the enemy with
   the MP left.

Each mob only uses the items its real counterpart uses on ≥ 3 % of its turns, most used first
(`rates` in `bosses.json`). Invincible enemies are not targeted.

## 8. Agreement with the records

`boss-check <game data> <records.jsonl> --min-id 54000000 --kits observed` replays every
record; before each mob turn it copies the board, gives each mob the chips its record shows it
using (§7: the kit is drawn per fight, so it cannot be predicted, only its distribution), plays
our mob on the copy and compares with the real turn (438 records, 28,795 mob turns up to the
replays' divergences). `--features out.jsonl` also writes the board each mob saw and what it
did, for fitting.

| Mob | Turns | Same items | Item Jaccard | Same 1st item | Same targets | Acts/idles alike | Special decisions | Cipher number |
|---|---|---|---|---|---|---|---|---|
| Graal (Fennel King) | 484 | 94.8 % | 0.95 | 94.8 % | 93.8 % | 94.8 % | 156/156 | 100.0 % |
| Graal (F&P) | 145 | 91.0 % | 0.91 | 91.0 % | 89.7 % | 91.0 % | 41/41 | 100.0 % |
| crystals | 3,925 | 100 % | 1.00 | 100 % | 100 % | 100 % | — | — |
| nasu_seito | 4517 | 90.9 % | 0.95 | 92.7 % | 93.6 % | 98.5 % | 0/0 | 100.0 % |
| nasu_warrior | 5758 | 78.5 % | 0.87 | 57.9 % | 78.0 % | 96.1 % | 0/0 | 100.0 % |
| nasu_samurai | 1479 | 37.6 % | 0.55 | 47.9 % | 58.8 % | 93.9 % | 0/0 | 100.0 % |
| nasu_ronin | 924 | 25.8 % | 0.52 | 42.5 % | 63.9 % | 98.8 % | 0/0 | 100.0 % |
| fennel_knight (FK) | 3716 | 55.1 % | 0.69 | 58.6 % | 59.3 % | 95.2 % | 0/0 | 100.0 % |
| fennel_squire (FK) | 1416 | 30.6 % | 0.47 | 41.4 % | 17.7 % | 77.8 % | 0/0 | 100.0 % |
| fennel_king (FK) | 979 | 33.3 % | 0.51 | 31.4 % | 39.2 % | 97.7 % | 0/0 | 100.0 % |
| fennel_scribe (FK) | 849 | 19.8 % | 0.42 | 23.7 % | 17.2 % | 98.6 % | 0/0 | 100.0 % |
| evil_pumpkin (EP) | 530 | 7.9 % | 0.41 | 44.7 % | 22.5 % | 97.0 % | 167/270 | 97.2 % |
| hubbard (EP) | 409 | 15.6 % | 0.51 | 48.2 % | 31.1 % | 95.4 % | 111/148 | 92.7 % |
| turban (EP) | 328 | 17.4 % | 0.57 | 54.6 % | 19.8 % | 97.3 % | 91/101 | 97.0 % |
| warty (EP) | 387 | 56.8 % | 0.82 | 57.6 % | 27.1 % | 98.4 % | 114/153 | 97.7 % |
| **all** | 28795 | 62.2 % | 0.74 | 64.4 % | 65.2 % | 95.5 % | 1171/1604 | 96.7 % |

With every chip of the arena instead of the observed kit (the earlier measure): 50.2 % same
items (43.2 % before the kits, heals and TP reserve of §7).

"Same items": the same multiset of items used in the turn; "special": awakenings, checks,
protections, kill, apocalypse. The boss mechanics (Graal, crystals, protections, cipher checks)
match the records; the fighters' exact item sequences are an approximation (their buff timing
and target choice differ most), good enough to measure strategies, not to predict a turn.

**Open:** the Graal's few mismatches are fire balls on another target or none (the server's
target choice); the seito/warrior "idle" rule beyond their engagement distance; the order of
checks when two blocks complete within one round; why a mob stays silent on a turn (our mobs
draw it). The awakening cells of F&P match the decoded block as often as Evil Pumpkin's (260
of 447 against 1,776 of 3,187 awakenings, last three numbers of the whole side): one number
stream for every pumpkin-side mob, as in our model.
