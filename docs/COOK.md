# Offline cook model

`tdl cook` predicts which operators cook, when, and why. It runs without TouchDesigner, network or bridge.

**These are predictions.** The rules come from the offline help of build 2025.33550 and, where the help is silent, from stated
assumptions. Nothing here was calibrated with a measurement. The model says nothing about time: a cook can cost a microsecond or ten
milliseconds.

## Use

```sh
tdl cook analyze examples/stage.tdl                       # demand, reasons, boundaries, open facts, candidates
tdl cook simulate examples/stage.tdl --frames 600
tdl cook simulate examples/stage.tdl --scenario examples/cook/scenario.json
tdl cook explain main/scale1 examples/stage.tdl           # why it cooks or not, with the sentences of the help
tdl cook compare examples/meters.tdl --patch meters --opt-levels 0,1 --input meters/audio=live --input meters/floor-level=live
tdl cook coverage
```

A file that ends in `.json` is read as a native graph written by `tdl build`. Useful options: `--root ID`, `--viewer ID`,
`--no-outputs`, `--input ID=live|still`, `--trust documented`.

## The rule

The page *Cook* of the help says that a cook needs two things: a **request** and a **reason**. The model has one pass for each.

1. *Demand* starts at what is displayed, viewed or asks for itself, and runs against the dependencies.
2. *Cooking* runs along the dependencies. An operator cooks if it is asked, may cook, and has a reason: an input or a referenced operator
   cooked, a parameter changed, time moved, or it has no result yet. A reason without a request waits.

Numbers are ranges, `min` to `max`. Where a fact is open, the answer is "maybe", and the range covers every way in which it can turn out.
This property of the two passes is proved (V7, K9 in [VERIFICATION.md](VERIFICATION.md)).

## Contracts

`schemas/cook/offline.json` describes operators by class. `tools/schema/gen_cook.py` writes it from the help pages and the catalog; the
compiler only reads the result.

| Property | Meaning |
|---|---|
| `time` | reason of its own: never, when the timeline moves, always |
| `demand` | asks for itself every frame |
| `inputs` | which inputs a request reaches: all, one by index, weighted |
| `output` | readers get a reason from every cook, or only from a changed result |
| `runs`, `through` | may cook; hands its first input on |
| `delayed` | dependencies read from the previous frame |
| `references` | whether an operator named by a parameter is asked |
| `state`, `effects`, `domain`, `transfer`, `slice`, `interface` | description; used for reports and candidates |

A fact can depend on parameters (`cases`). `defaults` says which value is assumed while nobody sets the parameter. Facts are taken from
`default`, the family, shared `behaviors` and the class; the most specific one wins.

| Level | Needs |
|---|---|
| `documented` | a sentence on a named page. The generator stops if the page does not contain it |
| `inferred` | a named rule: a naming pattern, silence of the page about time, or general knowledge |
| `unknown` | nothing. The fact is absent |
| `experimentally_verified` | a measurement. Reserved for Stage C4; the file contains none, and the loader refuses it without one |

For a graph of another build, documented facts count as inferred. `--trust documented` ignores everything weaker; the ranges get wide,
because the help rarely says that an operator does *not* depend on time.

## Coverage

| Family | Classes | Can be scheduled | Open |
|---|---|---|---|
| CHOP | 185 | 108 | 77 |
| COMP | 44 | 20 | 24 |
| DAT | 76 | 17 | 59 |
| MAT | 18 | 12 | 6 |
| POP | 105 | 87 | 18 |
| SOP | 115 | 89 | 26 |
| TOP | 149 | 99 | 50 |
| all | 692 | 432 | 260 |

| Property | documented | inferred | unknown |
|---|---|---|---|
| `runs` | 692 | 0 | 0 |
| `inputs` | 687 | 5 | 0 |
| `output` | 687 | 5 | 0 |
| `time` | 72 | 360 | 260 |
| `demand` | 47 | 644 | 1 |
| `delayed` | 2 | 690 | 0 |
| `through` | 0 | 692 | 0 |
| `domain` | 445 | 247 | 0 |
| `effects` | 0 | 459 | 233 |
| `state` | 7 | 330 | 355 |
| `transfer` | 7 | 685 | 0 |
| `slice` | 26 | 45 | 621 |

Counts of build 2025.33550; `tdl cook coverage` prints the current ones and lists every open class.

An operator counts by its weakest scheduling fact. No class reaches `documented` as a whole, because the help never states for a single
operator that it does not ask for itself.

## Special behavior

| Behavior | Model | Evidence |
|---|---|---|
| Switch | only the selected input is asked | **inferred**: the help describes the selection, not what the other inputs do |
| Blend, Layer Mix | inputs without weight may rest; the weights are not known, so every input is open | documented |
| Null CHOP, Selective | cooks when something changes, even unread; readers get a reason only from a changed value | documented |
| Null CHOP, Always | cooks every frame, and so do its readers | documented |
| *Out operators | ask for themselves and cook every frame, unless their switch is off | documented, the switch position is inferred |
| *In operators, Render TOP | cook in every frame in which they are asked | documented for the ones named, inferred for the rest |
| Render Simple TOP | like the Render TOP | inferred |
| Feedback | reads its target from the previous frame; a displayed loop cooks every frame | CHOP and POP documented, TOP inferred |
| Time slice | cooks when the timeline moves; longer after skipped frames, at most 200 ms | documented |
| Lock, bypass, cooking switched off | no cook; bypass hands the first input on | documented |
| Info CHOP, passive | does not ask its target | documented |
| Download from the GPU | the CPU waits, or the data is one frame old | documented |
| Interface inputs | data from outside: open, or given with `--input` | open |
| Scripts | open: a script may read anything | open |

A changed value behind a Selective Null is known only if everything before it is fixed and has a numeric model. Otherwise it is open.

## Scenario

JSON, see `examples/cook/scenario.json`. Fields: `frames`, `fps`, `outputs`, `roots`, `viewers`, `flags`, `cooking`, `inputs`, `assume`
(`"lagCHOP.timeslice": false`), `events`. Events: `set`, `touch`, `request`, `force`, `viewer`, `flags`, `cooking`, `play`, `skip`. An event
with `"pass": 1` belongs to a second round of requests in the same frame. For operators that `flags` does not
name, `:bypass` and `:lock` of the program count; `:allow-cooking` always does. A component passes bypass and `:allow-cooking false` on to everything in it. The
lock of a component does not lock the operators in it.

## What it does not see

- Readers outside of the graph, and the contents of components.
- What the code of a script or callback changes elsewhere. The report names such operators.
- An operator named by a pattern in a text parameter. An exact name counts as a possible dependency.
- Events of a panel, a device or a file. Use `touch`.
- Whether TouchDesigner cooks an operator twice in a frame for one reason. The model says no; this is inferred.

A cycle within one frame is followed with a delay, and everything in it stays open.

## O0 and O1

Predicted cooks in 600 frames, outputs displayed, inputs live:

| Program | Operators O0 / O1 | Cooks O0 | Cooks O1 |
|---|---|---|---|
| `examples/meters.tdl` | 58 / 20 | 30,008 | 12,000 |
| `examples/workloads.tdl` | 50 / 48 | 24,010 to 25,208 | 23,409 to 24,607 |
| `examples/cube.tdl` | 9 / 9 | 5,400 | 5,400 |
| `examples/audio-visual` | 5 / 5 | 2,401 | 2,401 |
| spider project | 293 / 293 | 161,424 | 161,424 |

No operator that exists at both levels changes its count. Fewer cooks are not the same as less time.

## Speed

One run each on Linux x86-64, release build, generated networks of CHOPs, 600 frames:

| Operators | Dependencies | Simulation | Peak memory |
|---|---|---|---|
| 1,000 | 1,628 | 0.02 s | 34 MB |
| 10,000 | 17,128 | 0.4 s | 86 MB |
| 100,000 | 171,587 | 6.4 s | 611 MB |

Time and memory grow with operators plus dependencies, and time with frames. No image, geometry or audio data is made.

## Fixtures for Stage C4

`tests/fixtures/cook/*.json` hold graph, scenario, contract version and predicted trace (`[first frame, last frame, yes|maybe]`). Make another
with `tdl cook simulate FILE --fixture OUT.json`. After a deliberate change of the contracts: `TDL_BLESS=1 cargo test --test suite cook::fixtures`.

Measurements belong into a second contract file with level `experimentally_verified`, a `measurement` as evidence and their own `builds`.
Neither the scheduler nor the compiler has to change for that.

`tdl cook analyze` lists under `to_validate` which inferred facts a prediction uses. Worth measuring first:

1. An unselected Switch input does not cook. Affects whole branches.
2. One cook per reason and frame, also with several requests.
3. Lag, LFO and Object CHOP are time sliced as created; Math, Limit and Function CHOP are not.
4. The Render Simple TOP cooks in every frame in which it is asked.
5. An interface input gives a reason only when something new arrives.
6. A displayed feedback loop of TOPs cooks every frame, and asking the Feedback TOP does not ask its target.
7. A Selective Null compares values as the numeric model computes them.

## A first look at real data

Before this stage the running spider network (293 operators, build 2025.33230) was measured twice. The files were read for this comparison only;
no contract uses them. Predicted and measured agree for all 293 operators on whether they keep cooking: 269 do, 24 do not. In the second
measurement each of the 269 cooked once per step, as predicted. In the first it was 3.45 cooks per step for each of them. The steps were not tied to single frames
and every one forced a cook, so this may come from the measurement, but it was not examined. Whether one cook per frame holds is therefore open (point 2 above). The author of the contracts knew these totals beforehand, and it is one
network without switches, barriers or feedback, so this is encouragement and not a validation.
