# Optimizer

O0 is the default and the reference: exactly what elaboration and lowering produce. O1 simplifies scalar computations that the compiler
generates itself, removes those that nothing needs, combines two operators where one gives the same samples, and shares equal ones. It
never changes an operator that you wrote.

```sh
tdl build --opt-level O1                       # adds sizes before and after to the result
tdl build --opt-level O1 --emit optimization   # full report
tdl explain main/a/mul --opt-level O1          # where did this value go?
```

```toml
[optimization]
level = "O1"
```

Every command that compiles uses the setting: check, build, plan, sim, explain, sync and the REPL. Fewer operators are a fact about the graph, not a claim
about speed. Nothing here was timed.

## Rules

Values are compared bit for bit, NaN with NaN. `x` stands for any signal.

| Rule | Examples | Not done, because |
|---|---|---|
| `neutral-operand` | `x*1`, `1*x`, `x/1`, `x-0.0`, `x+(-0.0)`, integer `x+0`, `(and b true)`, `(or b false)` | `x+0.0` turns -0.0 into 0.0; `x*0`, `x-x` and `x/x` fail for NaN and infinity |
| `fold-constant`, `propagate-constant` | an operation whose operands all became known | a failing contract or a result that is not finite stays as it is |
| `fold-loop` | `iterate` with known operands, up to 100,000 operations | |
| `static-branch` | `(select true a b)`, a loop with `:while false` | the dropped side holds state, an operator, an external value or something that can fail |
| `same-branches`, `same-operands` | `(select c a a)`, `(min x x)` | |
| `absorbing-operand` | `(and b false)`, `(or b true)` | the dropped operand may matter, as above |
| `idempotent`, `involution`, `sign-ignored` | `abs(abs x)`, a clamp inside a wider clamp, `-(-x)`, `not(not b)`, `abs(-x)` | the inner value has other readers or a manual override |
| `redundant-conversion` | `f32` of an F32 value, `f32(f64 x)` | `f32(int x)` and `int(f32 i)` lose digits |
| `dead-value` | a generated computation that nothing needs | operators, lags, foreign code and clock readers stay, connected or not |
| `unread-operator` | a generated operator that only described the shape of an initial state | a graph with blockers is not trimmed: a missing reader proves nothing |

There is no reassociation, distribution or fused rounding: `(x*0.1)*10` stays. Elaboration folds static expressions and `if` at every level, so
those need no rule here.

These rules work on the generated operators, after lowering:

| Rule | Examples | Not done, because |
|---|---|---|
| `fuse-operators` | `abs(x)*g`, `-x*g`, `(x+y)*g`, `x*y+o`, `max(x,y)*g` in one operator | `x*g+o`, `(x+o)*g`: the operator rounds once, two operators round twice. Also: the first operator has other readers, is an output, or was changed by hand |
| `negate-and-offset` | `k-x` as `-x+k`, without an operator for `k` | the constant or the operator was changed by hand |
| `common-subexpression` | equal operation, type, parameters and inputs | outputs keep their own operator; state, operators of the program, foreign code and operators changed by hand are never shared; `x+y` and `y+x` count as different |

Combining runs before sharing. Sharing first would leave `x-y` alone in `(x-y)*2` and `(x-y)*3`, although each product can contain its own difference.
Whether two operators fit into one never depends on a number, so turning a knob does not change the network.

### What the arithmetic operator really does

Measured on TouchDesigner 2025.33230 with `scripts/optimizer-conformance.py`: 32 channels with 1 and with 64 samples, 33 pairs of parameters and operations.

- The Math CHOP rounds after it combined its inputs. Then it adds, multiplies and adds in higher precision and rounds **once**. This model fits every sample.
- `x*g+o` in one operator therefore differs from two operators in the last bit of about a third of the samples. That is why this pair stays apart.
- All pairs that the optimizer combines gave the same samples as the chain, without exception.

The adapter file records the result as `fold_rounds`. Without it only pairs that are exact in any precision are combined. The simulator uses the same model.
The build was measured on one computer; run the script for another one.

## Guarantees

- **Only computed values.** Candidates are scalar primitives without effects, loops and constants. Native operators, foreign code, lags, state cells,
  patch inputs and external operators are never candidates.
- **All readers or none.** A value goes away only if every reader can use the replacement. If its operator has to stay, because it is an
  output, is wired, is referenced by name, feeds a state cell or carries a manual override, its readers keep reading it. An edit of that
  operator in TouchDesigner therefore still reaches all of them.
- **Drivers keep their mode.** A parameter that follows a signal may follow an equal signal. It never turns into a constant.
- **Manual changes come first.** Operators with an override or a tombstone are protected, and nothing is assumed about their value.
- **Checked result.** After the passes the program is validated again, and operators, state, drivers and outputs are compared with the
  original. A difference refuses the build (E470).
- **One meaning per edit.** A field of a combined operator still belongs to one value, so an override, a conflict or a write-back finds it. An operator that computes several
  values has no single meaning: any manual change of it is the conflict `E521`, and nothing is written until you decide.
- **Traceable.** Every removed value is listed with its reason, and the operator that carries its value now records it. A source literal that a removed value
  shared no longer accepts a write-back.

## Living with a network

`tdl check`, `build`, `explain`, `sim`, `cook` and the editor give an ordinary build: it depends on the files of the project and nothing else, so it is the same on every computer.
`plan`, `send`, `layout`, `verify` and `sync` compile for the network that this computer confirmed. Then the optimizer also keeps what is there and what somebody decided, so another one
of several equal operators may be the shared one. Both graphs compute the same.

| Situation | What happens |
|---|---|
| Somebody changes a shared operator | `plan` stops with E521 and names the other values. `tdl sync resolve ID#FIELD live` gives the edit to that value; the others get an operator of their own. `source` restores the program |
| Two equal definitions become different | one operator is created, one wire moves. When they are equal again, it is deleted after an approval |
| A combined operator has to be taken apart | manual values move with their field, and settings of the combined operator go back to their default |
| An equal value is added | the operator that is already in the network stays the shared one |
| The level or the version of the rules changes | the plan lists the change and needs the approval `optimizer:O1/2` once, besides `delete:ID` for every operator that goes |
| The network is lost, or the plan is against a document | nothing is kept: the program is compiled as for an empty network. If a request stops while it builds the network again, the next plan goes on from what it made |
| Nothing changed | the plan is empty |

The graph, the plan and `tdl.lock` name the rules, for example `O1/2`. `tdl plan` shows `changes` (created, deleted, set, wired, kept) and `optimizer` (network and program).

What counts as "changed by hand": `tdl` remembers the settings that TouchDesigner itself gives a new operator. Networks that were created before this version lack that
record, so their generated operators stay as they are. Creating them again helps.

## Evidence

Kani (K7) checks the numeric rules for all F32, F64 and i64 bit patterns. Verus (V5) proves for graphs of any size that removal keeps everything a kept value needs,
and that renumbering is one to one. That the pass calls these functions with the right facts is tested, not proved: rule tables,
400 generated programs in the ordinary suite, and 20,000 in `cargo test --release --test suite optimizer:: -- --ignored` (`TDL_SEED`, `TDL_PROGRAMS`), each compared
with O0 on outputs, state and every surviving value. The comparison uses the CPU reference model, not TouchDesigner.

Kani (K8) shows that a combined operator applies the same steps and rounds at the same places, and that `k-x` equals `-x+k` for all F32 pairs. Verus (V6) proves that sharing
gives every value an equal representative and never removes one that has to stay. That the key of a value describes it completely is tested, not proved.
`cargo test --release --test suite sharing::extended -- --ignored` plays 10,000 histories of source edits, manual edits and changes of the level. After every step the network has to compute what
the O0 build computes with the same manual values, and a manual value may disappear only by a decision. The live script repeats that workflow in TouchDesigner.

## Measured graph sizes

Values are logical, operators are native. Counts, not speed.

| Program | Values O0 to O1 | Operators O0 to O1 |
|---|---|---|
| `bank`: 8 rows through a general function with a static mode | 73 to 35 | 81 to 42. O0 cannot build it: `select` has no native form |
| `library`: a gain, lift and clamp stage used four times, mostly with neutral settings | 16 to 9 | 16 to 9 |
| `examples/wall.tdl` (does not lower completely at either level) | 86 to 85 | 74 to 73 |
| `examples/` stage, cube, audio-visual, workloads | no change | no change |
| `examples/meters.tdl`: eight bars from one level signal | | 58 to 20, wires and references 72 to 34 |
| `bank of 16`: rows with a common part and a different factor | | 258 to 117, wires and references 288 to 132 |
| the walking spider (301 operators), the audio box (11) | no change | no change |
| 60,000 generated programs, three seeds | about 1.98 million to 0.77 million | not counted |

`bank` and `library` are in `optimizer::measured_reductions`. Programs that already name every operator they need have nothing to remove. O1 pays off where general
functions are used with neutral or static arguments. The generated programs contain many removable parts on purpose, so their ratio says nothing about real ones.

The two last programs and the examples are in `sharing::measured_operators_and_links`. `tdl build` at O1 also lowers the program before the passes, for the sizes to compare with; commands that do not show them leave that out. Times on the development machine, median
of 50 builds in release mode, from `cargo test --release --test suite sharing::benchmark -- --ignored --nocapture`:

| Program | Build at O0, ms | Build at O1, ms | of that the optimizer, ms |
|---|---|---|---|
| stage | 0.04 | 0.13 | 0.05 |
| cube | 0.11 | 0.33 | 0.11 |
| wall | 0.76 | 2.36 | 0.00 |
| audio-visual | 0.07 | 0.26 | 0.11 |
| meters | 0.66 | 2.24 | 0.99 |
| bank of 16 | 2.19 | 9.00 | 5.18 |

## Limits

- The graph can change shape with a number. At O1, changing `(* x 2.0)` to `(* x 1.0)` removes an operator. In a live network that is a
  deletion, so the plan asks for `--approve delete:ID`. Switching the level of a live project has the same effect.
- Changing the input of a lag, even to an equal signal, can ask for the approval `state:ID`.
- Loop bodies are not rewritten inside, and loops with unknown operands stay.
- Bypassing an operator assumes that it computes what the reference model says. The model of TouchDesigner arithmetic is a hypothesis of the adapter file, as at O0.
- A manual edit that `tdl` has not seen yet protects nothing. The merge then reports `delete_edit` instead of deleting. `live` keeps the operator.
- Constants that belong to different values are not shared, even if they are equal: they are different knobs.
- A graph with blockers is neither combined nor shared, because it cannot be sent anyway.
- No cost model, no optimization of state, shaders and Python.

## Adding a pass

A logical pass is a function in `LOGICAL` (`crates/tdc-optimizer/src/lib.rs`). `Program::visit` lists every use with its kind, `Facts` holds readers and purity, and
`live_set` decides what stays. A pass over operators belongs into `native.rs`; whether it is allowed is a question to the adapter file and to a function in the
kernel, never to a cost. It has to record what it did in `Optimized`, because the merge reads the meaning of an edit from there. Raise `RULES` when a rule changes the graph of
some program. A cost model would choose between results of these passes.
