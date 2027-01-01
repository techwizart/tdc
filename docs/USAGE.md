# Using tdl

Results are JSON on standard output. Logs and prompts go to standard error. `--format text` prints
diagnostics for people on standard error. Artifacts requested with `--emit` are printed without an envelope.

| Exit code | Meaning |
|---|---|
| 0 | Success |
| 1 | The program has an error |
| 2 | Wrong call, configuration, file or transport; mutations disabled |
| 3 | Conflict, stale state, unconfirmed identity, or a missing approval |
| 4 | Incompatible target or missing host capability |
| 5 | Partial application or unknown outcome |

`tdl explain E410` prints the meaning of a code, and for some a `repair`.

### Readiness

Exit code 0 of `check` and `build` means that the program compiles. It says nothing about TouchDesigner. `check`, `build` and `plan`
print a `readiness` object with separate answers, and two lists of what is not known:

- `unresolved` has the questions about this program, such as an expression that does not say what it reads, a loop that nobody can exclude, or code. Look at them.
- `unmodeled` counts, by class, the operators whose effects and state `tdl` does not know. That limits only the analysis here: they compile, can be sent and run in TouchDesigner like all others.
  The simulator says that they have no value, and the optimizer leaves them alone. `tdl build --emit logical` marks each one with the effect `Unknown`.

Strict mode refuses both.


| Field | Values |
|---|---|
| `typecheck` | `passed`; a type error ends the command instead |
| `lowering` | `complete`: every operation has a native form. `blocked`: see `diagnostics` |
| `structural_validation` | `passed`: a contract covers every operator. `partial`: some ports, families or dependencies are not described. `failed`: a known contract is violated |
| `simulation` | Two ticks of the CPU model: `modeled`, `partial` (some output has no value, or some operator is needed by no output and was not evaluated), `unsupported`. Says nothing about whether the program can be sent |
| `live_conformance` | `unknown`; `modeled` for a plan on the simulated host. Nothing in this stage reports real conformance |
| `unresolved_count` | Length of `unresolved` |
| `safe_to_apply` | True only for a plan on a connected host, with everything above complete, no open fact, approvals given and writes enabled. With `modeled` conformance it refers to the simulation. `reasons` lists what is missing |

`safe_to_apply` advises. `tdl apply` still checks identity, revision, ownership and approval itself.

## Windows

`tdl` compiles for Windows: there with `cargo build --release --locked`, or from Linux with `scripts/build-windows.sh`, which packs `tdl.exe` with
catalogs and standard library. Keep `schemas` beside `tdl.exe`. The address of the bridge in `tdl.toml` stays the same on the machine that runs
TouchDesigner. Everything for daily work is a command of `tdl` and needs no shell. Only the scripts for developing `tdl` itself need bash.

## Commands

TouchDesigner on another computer: [BRIDGE.md](BRIDGE.md) explains the setup, `tdl doctor` and `tdl observe`.

| Command | Purpose |
|---|---|
| `tdl schema show mathCHOP nullTOP ... [--all]` | Parameters, labels, menus and inputs of several classes, short and as text. `--all` also says what every parameter and menu item does |
| `tdl schema inspect mathCHOP [gain]` | Class or parameter with evidence and description |
| `tdl new DIR [URL] [--catalog KEY]` | A project directory with a first program, `AGENTS.md` and a skill for coding agents. With a key it gets its own copy of that catalog. In an existing project it brings the skill up to date |
| `tdl schema conflicts [--all]` | Where the sources of the catalog disagree about a parameter and how that is resolved. Open are `unresolved`, a real contradiction, and `incomplete`, where only something is not known |
| `tdl schema find WORD [FAMILY] [--all]` | Classes by a part of their name, by a parameter, or by what the help says. Several words in quotes have to stand together |
| `tdl schema generate --install DIR` | Declarations of an installation, from its files alone, see [A new TouchDesigner build](#a-new-touchdesigner-build) |
| `tdl schema diff [OLD] NEW [--brief]` | Two catalogs, or the one in use and another. In a project also what that means for its program |
| `tdl schema audit [--all]` | By feature: supported, partly known, conflicting, unsupported; `facts`: how well each property is known, apart for operators that a TouchDesigner was asked about and the others; the open conflicts; what the lock file pins |
| `tdl schema learn CLASS...`, `--missing`, `--project-used`, `--all` | Ask the running TouchDesigner what the catalog leaves open about built-in operators. Shows it; `--write` takes it, see [Ask TouchDesigner](#ask-touchdesigner) |
| `tdl schema learn [PLUGIN...] [--list]` | Ask the running TouchDesigner for custom operators (plugins) and save them in `custom-operators.json`. Without names: those that its project uses. `--list` only reads the names of its classes |
| `tdl schema learn FILE.tox [--as NAME]` | The same for the component in a `.tox` file of the project. Asks first, because TouchDesigner has to load it |
| `tdl check [FILE]` | Types, effects, cycles, unresolved knowledge |
| `tdl build [FILE] [--emit native\|shape\|logical\|anf\|tdxn\|tdxn-json\|origins\|optimization] [--out PATH]` | Compile. Never connects |
| `tdl explain`, `tdl explain component`, `tdl explain :under` | All words of the language by group; how one word or keyword is written, and what it does |
| `tdl explain main/body --field sizey` | Where a field came from. `--at FILE:LINE:COLUMN` answers the reverse question |
| `tdl sim [FILE] --inputs in.json --frames 60 --fps 60 [--demand OUT]` | CPU reference model |
| `tdl snapshot --out live.json` | Read the managed root |
| `tdl import live.json --out imported/ [--replace]` | Low-level source and overlay from a snapshot or TDXN, see [Import](#import). Existing files stay unless `--replace` is given |
| `tdl plan [FILE] [--against SNAPSHOT] --out change.json` | Difference as operations with preconditions |
| `tdl apply change.json --expect-revision R [--request-id ID]` | Send at most once, read back, confirm |
| `tdl send [--dry-run] [--approve A]...` | `plan`, `apply` and `layout` in one step. If an approval or a decision is missing it sends nothing and names the command to go on. What `auto_approve` covered stands under `approved_by_project` |
| `tdl verify [OUTPUT...]` | Ask TouchDesigner about every operator: errors, also those in callbacks, warnings, lines of shaders that do not compile, images without a source, what moves and what stands still. An error that is gone at the second call came from the very first cook |
| `tdl doctor` | Read-only report about connection, root and permissions; every check names its repair |
| `tdl observe NAME... [--cook] [--samples N]` | Values, errors and cook time of up to 16 operators. `--cook` cooks them first. `tdl observe .` or a box shows where its controls stand now |
| `tdl observe NAME --cook --preview look.jpg` | Picture of one image operator. A larger one is scaled down into 1280x720; `size` is the real size, `preview.size` that of the picture. Without a picture the command fails, and no older file stays at that path |
| `tdl observe NAME --cook --preview look.jpg --frames 8 --every 0.5` | Up to 32 pictures one after the other, `look-001.jpg` and so on. `pictures` has the file, the frame and the seconds since the first one |
| `tdl observe NAME... --rate 5` | How often the operators update by themselves, counted for 1 to 60 seconds, under `updates` |
| `tdl observe NAME --with main/stage#Shot=face [--settle S]` | Look while controls hold other values, see [Checking the result](#checking-the-result). The earlier values come back afterwards |
| `tdl layout [--dry-run]` | Sort the network and write notes from the comments. A DAT that one operator reads stands below it, and a component gets no note that only repeats its name. `send` does it when operators or wires changed, but not in a network in which a person moved something |
| `tdl arrange PATH [-r] [--pictures DIR] [--apply]` | Arrange any network in TouchDesigner, also one made by hand, see [Arrange any network](#arrange-any-network). `tdl arrange --restore FILE` puts it back |
| `tdl status`, `tdl recover [--dismiss ID --reason TEXT]` | Requests and unknown outcomes. Neither sends writes |
| `tdl plan --adopt NAME`, `tdl send --adopt NAME` | Take over an operator or a component that people made, see [People in the same network](#people-in-the-same-network) |
| `tdl sync pull [--dry-run]`, `resolve`, `pin`, `release`, `write-back`, `adopt` | Manual changes |
| `tdl lock` | Write `tdl.lock`, see [The lock file](#the-lock-file) |
| `tdl schema counts` | How much is known: types, menus, defaults, ports and outputs, and what comes from another build |
| `tdl test --suite regression` | Cases in `tests/suites/NAME.json` |
| `tdl repl [--offline]` | Interactive session. `:show mathCHOP` and `:find blur` read the catalog, `:look clock l1/femur` reads operators in TouchDesigner |
| `tdl lsp` | Language server for editors. Neovim: [editors/nvim](../editors/nvim/README.md) |
| `tdl mock init\|serve\|edit\|substitute\|restart\|fault\|show` | Simulated host |

`--catalog` takes a key such as `2025.33550-macos-arm64` or a file; `tdl schema list` shows the keys. `tdl schema diff` takes keys too.

`tdl --help` and `tdl COMMAND --help` list all options.

### Catalogs that come with `tdl`

| Key | Declarations read from | Answers of a running TouchDesigner |
|---|---|---|
| `2025.33550-windows`, the default | the files of 2025.33550 for Windows | none |
| `2025.33550-macos-arm64` | the files of 2025.33550 for macOS | none |
| `2025.33230-windows` | the files of 2025.33230 for Windows | of a real 2025.33230 on Windows |

The answers fill defaults, limits, menus and numbers of inputs and count more than the help; `tdl schema conflicts --all` lists every difference. `tdl schema audit` says how many operators were asked (`learning.answers_in_use`), how well each kind of fact is known (`facts`), and which operators still have gaps; of those only the declarations are known. Descriptions are
borrowed from the default catalog if that has its file `.help.json`; `tdl schema generate` makes those of the build itself. Select it with `catalog = "2025.33230-windows"` in `tdl.toml`, or `tdl new DIR URL --catalog 2025.33230-windows`.

### A new TouchDesigner build

`tdl` itself stays the same, and so does the program. TouchDesigner does not have to run, nothing uses the network, and the computer may be another one than that with
TouchDesigner. `generate` alone needs Python, 3.9 or newer: it looks for `python3`, `python` and `py`, then for the interpreter in the installation, or takes
`--python PATH`.

```sh
tdl schema generate --install "/path/to/TouchDesigner"   # prints the KEY, such as 2099.10002-windows
tdl schema diff KEY                                      # in the project: all changes, and under `program` those that concern it
tdl schema audit --catalog KEY                           # what is known about the new build, and what is only assumed
```

Then write `catalog = "KEY"` into the target of `tdl.toml`, remove its line `adapters` if there is one, and run `tdl lock` and `tdl check`. `tdl plan` shows what would change
in TouchDesigner, and sends nothing. The way back is the old line and `tdl lock`. Both catalogs stay side by side.

- **Files.** An installation, or a copy with `bin/lib/tdi`, `Config/TDParameterHelp.json` and the folder `https.docs.derivative.ca`. They may lie anywhere below `DIR`.
  Nothing in them is executed. Build and platform come from the name of the folder and from the program file; where these say nothing, `tdl` asks for
  `--build 2099.10002` and `--platform Windows` or `--platform "macOS arm64"`. That is the platform of TouchDesigner, not of this computer. An option that contradicts the files
  is taken, but `notes` and the `provenance` of the catalog say so. A copy without the program file cannot tell its platform; `notes` then only warns if a catalog of another platform has the very same declarations.
- **Result.** `td-KEY.json` with the facts and `td-KEY.help.json` with descriptions, by default first sentences, with `--texts full` everything. For a build that
  nobody reviewed also `adapters/KEY.json`: the rules for lowering, without those that name something the build lacks (`rules_left_out`). They count as assumed, so
  they refuse and simplify nothing. The same files always give the same bytes. Answers that lie beside an earlier catalog of this build stay and go on top of the new declarations.
- **Place.** The schema directory in use, or `--out DIR`. A new directory becomes complete, with contracts and numbers of inputs. As a folder `schemas` beside
  `tdl.toml` it is used by itself, without `catalog` and `adapters` in `tdl.toml`, and the project carries everything it needs. Such a folder keeps its reviewed facts;
  delete it and generate again to take those of a newer `tdl`.
- **Texts.** Only `show`, `inspect`, `find`, the editor, the REPL and messages about unknown parameters read `td-KEY.help.json`. No fingerprint covers it. Without the file
  everything else works, and a catalog without own texts borrows those of the default catalog and says so.
- **Locks.** See [The lock file](#the-lock-file).
- **Custom operators.** Their list belongs to one build: run `tdl schema learn` again.

### Ask TouchDesigner

The files of an installation do not say everything: most defaults, limits and numbers of inputs are missing, and no menu is known to be complete. `tdl schema audit` shows this by
feature, and under `learning` what a running TouchDesigner could add. Asking is optional, and `tdl schema learn` is the only command about declarations that
connects to TouchDesigner. It needs the build and platform of the catalog.

```sh
tdl schema learn --missing --list        # for which operators; asks nobody
tdl schema learn mathmixPOP fieldPOP     # or --project-used, --missing, --all: asks, and shows the difference
tdl schema learn --missing --write       # takes the answers into use; asks nothing again
tdl lock
```

- **What is asked.** Types, names and labels of parameters, items of menus, defaults, limits, groups, numbered lists, what is read-only, the number of inputs and outputs, and whether somebody
  writes the content. The bridge makes two throw-away operators of each class, one after the other, in its own component, where nothing cooks, and removes them.
  How many wires a class takes TouchDesigner says without an operator, so this comes for every built-in operator with the first question (`counted_inputs`), also for those that need an approval. This needs bridge 3.0.3.
- **Operators that TouchDesigner has and does not list**, mostly old ones such as `pitchCHOP`: `create` refuses them, so the bridge turns a Null into one (`changeType`). What both have in common keeps the value of the Null, so its default is `dynamic`. No program gets a new one
  that way, because nobody can check that it starts like a normal one. The answer notes that `create` was refused: `check` warns (W327), and a plan that needs a new one stops (E702) before it asks for anything. One that stands in the network already may stay. `tdl schema inspect CLASS` says it as `can_be_created`,
  with `null` where nobody tried; there only the bridge can refuse it. A class that TouchDesigner itself calls unsupported is reported under `failed` and is no fact, because that may depend on the computer.
- **What becomes a fact.** What both operators and the interface agree about. A default that is an expression, a path or the name of a device, a menu that follows another one, and
  everything that differs between the two is listed as `dynamic` and stays unknown. A limit counts only where TouchDesigner clamps the value; `[null, null]` means that there is none.
- **Menus.** A menu is closed, so that another word is an error, only if TouchDesigner lists exactly the items that the help of this build lists for this parameter. Each menu is judged by itself; whether the
  operator is made without a question plays no part. A menu that may grow stays open: one with a single item, which is only a start value, one with names of things such as fonts or channels, and one of which the help says that
  its items follow a mode, a file or a device (`grows` in `learning.json`). Any doubt leaves a menu open.
- **What stays out.** Answers go into files that you share, so a text stays only if the help of this build has it, or if an accepted answer in the schema directory has it for a parameter of the same name. Anything
  else, and every path, may name a computer, a device, a file or a person: it is left out and listed as `filtered`, without its value. Of a menu the other known items stay, and the menu is open then.
  To take in a text that you read and know to be harmless, write it to its parameter in `td-KEY.learned.json` and ask with `--again`.
  The items are those that TouchDesigner offers. One that only the help names, such as `"aa8high"` of the anti-aliasing of a Render TOP, is a warning (W311).
- **Differences.** An answer counts more than the help. `settled` lists where it took the place of a default, a range, a menu or a group of parameters, with what stood there before. `incomplete` lists menus of
  which the help names more items than a new operator has, where the menu may grow. `added` lists parameters that no declaration names.
- **Conflicts.** Where TouchDesigner contradicts what is declared, such as a type, the declaration stays and `conflicts` names both. `contradicts_reviewed` does the same for contracts.
  Correct the source that is wrong; no option overwrites it.
- **Operators that are not made.** What may open a device, use the network, read files or run code is left out, with the parameter that shows it (`creation` in `learning.json`). So
  is an operator that nobody ever made this way, or whose declaration shows no parameter of its own. An approved or named one shares no request with others. Name such an operator to ask for it: `tdl schema learn renderTOP`. Where something speaks against it, the message has the approval,
  `--approve create:CLASS`.
- **Files.** Answers wait in `.tdl/learned/KEY.json`. If the connection breaks, the same command goes on. It asks one by one
  for the operators that got no answer, and leaves out one that costs the connection twice, until somebody names it. `--again` asks once more; a failure never replaces an earlier answer. `--write` makes three files, and all of them
  belong into version control: `td-KEY.json`, the catalog that every other command reads, and its sources, the answers in `td-KEY.learned.json` and the declarations without them in `td-KEY.declared.json`. Only `schema learn`, `generate` and `audit` read
  the sources. `schema audit` says under `learning.sources` how they stand, with a `repair`:

  | `state` | Meaning |
  |---|---|
  | `not_needed` | The catalog holds no answers |
  | `consistent` | The catalog is what follows from its sources. If `unexplained` stands beside it, it lists facts of the sources that the catalog lacks without a reason; that is a mistake of `tdl`, please report it |
  | `differs` | It is not, after an interrupted write or a merge in Git. `tdl schema learn CLASS --write` with a class that was answered before makes it again without asking |
  | `missing` | The catalog holds answers and a source is gone. It works, but `learn` refuses to go on. `generate` makes lost declarations again; without the file of the answers it refuses too, because they would be lost |
  | `unusable` | A source cannot be read, or is about another build |

  To go back, put `td-KEY.declared.json` in the place of `td-KEY.json` and delete `td-KEY.learned.json`. `tdl lock` pins the catalog. Answers of another build are refused.

`tdl cook analyze|simulate|explain|compare|coverage` predicts offline which operators cook and why ([COOK.md](COOK.md)).

Under `facts` the audit counts each property (type, menu, default, range, inputs, outputs) for the operators that were asked, `observed`, and for the others, `not_observed`. `tdl schema inspect CLASS PARAM` shows the same
words under `states`:

| State | Meaning |
|---|---|
| `known` | Declared, reviewed, or told by a TouchDesigner of this build |
| `inferred` | Only the help says so, or a TouchDesigner of another build |
| `incomplete` | Right as far as it goes, and there may be more |
| `dynamic` | It differs from one operator to the next, so it is no fact about the class. Asking again does not help |
| `filtered` | TouchDesigner told it, and `tdl` left it out, because it may name a computer, a device, a file or a person: neither the help nor a review knows the word. The values are stored nowhere |
| `conflicting` | Sources contradict each other and nobody decided |
| `missing` | Nobody knows it. For an operator under `observed` TouchDesigner gave no answer |
| `not_applicable` | There is no such thing: the default of a pulse, the range of a text, the number of inputs of a component |

**Hidden parameters.** TouchDesigner has some that it does not show, mostly kept for old projects: `hidden` counts them. Whether they still do anything is not known, so a program cannot set them (E302), and no suggestion or list names them. `tdl schema inspect CLASS`
and `schema show CLASS --all` list their names, and `tdl schema inspect CLASS PARAM` shows one with its type, menu, default and range. For every parameter its `status` says what a new operator has:

| `status` | Meaning; `null` where nobody knows |
|---|---|
| `present` | A new operator has it. `false`: it is declared, and this TouchDesigner does not have it |
| `hidden` | TouchDesigner does not show it |
| `read_only` | TouchDesigner refuses a value (W326) |
| `disabled` | Always `null`: whether it is greyed out depends on the values of other parameters |
| `programs_can_set_it` | `tdl` takes it in a program |

`left_out` counts parameters that TouchDesigner has and the catalog does not know at all: those of an unknown type, and those that only one of two new operators had. `discrepancies` is something else, the record of how the sources differed. Most
of it is settled and says nothing against what is in use.

### Loops

What needs what within one frame is counted per parameter, so that nothing has to be hidden in `(opaque ...)`:

| Written | Needs |
|---|---|
| a wire, `(channel op i)`, `(property op ...)`, `:after` | everything that the operator gives |
| `(param op :name)`, `(bind (param ...))` | only that one parameter |
| `(ref op)` on a parameter, `:under` | everything, except where the contracts know better |
| a delayed reference, such as `:targetpop` of a Particle POP, `:top` of a Feedback TOP, `:feedback` of a Bullet Solver COMP | what was there one frame before |

- A value that depends on itself is an error (E410), and the message shows the way, parameter by parameter. Only a delay that Derivative documents opens a loop; `schemas/contracts.json` lists them under `delays` with the words of the help.
- Two operators may read different parameters of each other. An Inverse Kin CHOP may name the bones that follow it, because it writes over their rotation, and a Panel CHOP a panel whose background follows the mouse (`reads` in the same file).
  Lead the angles to the bones with `:rx (export (channel ik "hip:rx"))`: read as `(channel ik "hip:rx")` they are the same, but TouchDesigner 2025.33230 warns of a cook loop.
- In those cases no value depends on itself, but the operators as a whole still need each other, and Derivative does not say that TouchDesigner cooks that without a loop. `check` warns (W312), the plan lists it under `unresolved`, and strict mode refuses it. Look at
  the operators after the first `send`; if TouchDesigner reports a cook dependency loop, use a Feedback operator.

## Project files

```toml
# tdl.toml
[project]
id = "0b2f6a52-6a0e-4a7e-9a53-7d1d0c5f3a10"   # stable identity, part of every ownership mark
main = "src/main.tdl"
patch = "main"
modules = ["src"]                              # local module roots

[target.stage]
root = "/project1/tdl_sandbox"
mutations = false                              # default: no writes
# catalog = "2025.33230-windows"               # key or file; default: schemas/default.json (Windows)
# adapters = "stage-a"

[target.stage.host]
profile = "simulated"                          # or "embody", or a profile file
command = ["tdl", "mock", "serve"]             # or: url = "http://127.0.0.1:9000/mcp"
token_env = "TDL_TOKEN"                        # name of a variable, never the token itself
timeout_ms = 10000

[policy]
level = "native"                               # native | references | declared | open
strict = false                                 # unknown contracts become errors
auto_approve = []                              # may name "delete" and "state", see Synchronization
[[policy.assets]]
path = "assets/shaders/grade.frag"

[budget]
depth = 128
nodes = 100000
steps = 1000000
```

Everything in the component `root` belongs to this project, everything else in TouchDesigner to other people. One project has one root: to try something out beside it, make another project with an `id` and a `root` of its own.

Commit `tdl.toml`, `tdl.lock`, sources, assets and `overrides/`. Do not commit `.tdl/`: it holds builds,
snapshots, the request journal and the confirmed base.

The journal (`.tdl/sessions/TARGET/journal.jsonl`) keeps every request. One that is confirmed, or that TouchDesigner refused, becomes a single short line the next time a command opens the
journal: id, plan hash, result and receipt. Open, unknown and partial requests keep everything, because `tdl recover` and the next plan need it. A journal of an older `tdl` becomes smaller by itself.
An older `tdl` then refuses it as damaged, so do not go back to one and do not run both at the same time. `journal.lock` beside it keeps two processes apart; leave it there.

**The same everywhere.** `check` and `build` depend only on what you commit, the schemas and the options of the command, never on `.tdl/`. `inputs` in their answer lists all of it: digests of the
sources, assets, overrides, catalog, adapters and contracts, the level and version of the optimizer, policy, limits, patch and root. Builds with equal `inputs` write the same bytes.
`timing` is the only thing in the answer of `build` that changes from run to run. Commands that talk to TouchDesigner also look at `.tdl/`, see [OPTIMIZER.md](OPTIMIZER.md#living-with-a-network).

### The lock file

A project works without `tdl.lock`. For **every target that it names**, commands refuse declarations other than the pinned ones (E401), so the same program means the same on every computer.

- `tdl lock` pins, for every target that `tdl.toml` has at that moment, the fingerprint of catalog and adapters **and** the reviewed facts: contracts and learned components. What only explains does not count: descriptions, labels, defaults, evidence and what an audit found may change without a new lock. Besides that the version of the language and the
  level of the optimizer.
- A file that lacks a part for one of its targets is refused as a whole. `tdl lock` always writes a complete one; do not edit it by hand.
- **A target that you add later is not pinned until you run `tdl lock` again.** Commands accept it with whatever declarations are there and do not warn; only the version of the language and the level of the
  optimizer count for it as well. `tdl schema audit` says under `lock` whether the target in use is pinned.
  With several targets every command needs `--target NAME`; `tdl lock --target NAME` still pins all of them.
- Run `tdl lock` after a new target, another catalog or optimizer level, `tdl schema learn --write`, and an update of `tdl`. Then `tdl plan` shows whether the network changes. Neither sends anything.

## Language

One module per file, UTF-8, `;` comments. `tdl explain WORD` says how a word of the language is written and what it does, also for a keyword such as `:under` and a control such as
`slider`; in the REPL `:help WORD`. The editor shows the same.

| For | Words |
|---|---|
| Files and definitions | `module` `use` `def` `defn` `defpatch` `deftype` `define-syntax` `begin` `asset` `asset-data` |
| Names, choices, records | `let` `rec` `->` `if` `get` `fn` `assert` `outputs` `none` |
| Arithmetic | `+` `-` `*` `/` `min` `max` `mod` `abs` `neg` `floor` `sqrt` `clamp` `f32` `f64` `int` |
| Angles | `sin-cycle` `cos-cycle` (1.0 is a full turn), `sin-rad` `cos-rad` `sin-deg` `cos-deg` |
| Comparing | `<` `<=` `>` `>=` `=` `not=` `and` `or` `not` |
| Quantities | `seconds` `frames` `samples` `hz` `degrees` `radians` `cycles` `to-seconds` `to-radians` `to-degrees` `to-cycles` `magnitude` |
| Lists and text | `for` `map` `filter` `fold` `zip` `sort-by` `concat` `reverse` `count` `at` `range` `vec` `str` |
| Signals over time | `select` `lag` `state` `prev` `next` `resample` `reduce` `iterate` `clone` |
| Images | `cross` `black-like` |
| Operators and parameters | `ref` `port` `param` `channel` `external` `bind` `export` `td-expr` `py-expr` `opaque` `keep-observed` `reset-to-default` `pulse` `separate-ports` |
| Components | `component` `with`, and the controls below |
| Reflection | `op-class` `op-family` `op-id` `class-family` `class-params` |

Some of them in more detail:

| Form | Meaning |
|---|---|
| `(def name [T] e)`, `(deftype N T)` | Constant and type alias |
| `(defpatch main [[audio (Signal F32)] [film TOP]] ...)` | Inputs of the patch. In TouchDesigner each is an In operator of the project component: connect something to it, or what reads it has errors |
| `(rec [[a TOP] e ...] body)` | Operators that refer to each other, each with its family or its class, `[eye td/cameraCOMP]`. A parameter that takes only some classes, such as `:camera`, needs the class. See Loops below |
| `(iterate [x init ...] :max N :while c body)` | Bounded loop inside one tick. Simulated; no native lowering (E451) |
| `(external "name" td/CLASS [:reads :none])` | Existing operator outside the program. Never written. `:reads :none` declares that it reads nothing from this program; without it strict mode refuses, because a cycle cannot be excluded |
| `(ref op)`, `(port op i)`, `(none)` | Reference, output connector (the first is 0), empty input slot |
| `(direct op)` | Like `(ref op)`, only in a parameter of an operator: names the operator itself, also in another component, and no In or Out operators lead there |
| `(param (ref op) :Name)`, `(channel chop i)`, `(channel chop "tx")` | Typed parameter and channel references. A parameter takes any channel; a calculation and a wire only the first |
| `(bind (param (ref op) :Name))`, `(bind speed)` | Binds a parameter to another one, or to a control: moving one moves both |
| `(opaque :expression "text" [:reads {:src (ref op)}])`, `(opaque :bind "text")` | A driver as TouchDesigner writes it, with the operators that it reads, see Python expressions below |
| `(export (channel op "tx"))`, `(export signal)` | Exports a channel to the parameter, without an expression in it. See Exports below |
| `(separate-ports xs)` | Export strategy for a list output |
| `(keep-observed)`, `(reset-to-default)`, `(pulse)` | Parameter states: the value belongs to the person, it always is the default, an event. No plan presses a pulse; `tdl pulse main/timer1 start` does, see Pulses below |
| `(clone "key" e)` | Deliberate duplication of a stateful expression inside a macro |
| `(assert c "message" e)` | Static check |
| `map filter fold zip range sort-by concat` | Finite static collections. Functions are named or `(fn [x] ...)` |
| `op-class op-family op-id class-family class-params` | Read-only reflection |

**Several files.** `src/lib/shapes.tdl` begins with `(module lib.shapes)`, the path below a directory in `modules`. Another file writes `(use lib.shapes :as s)` and then `(s/ring 5)` for the definition `ring`.

**Numbered parameters.** The catalog lists the first block of a list, such as `const0name` and `const0value`. Write further ones the same way:
`:const1name "b" :const1value 2.0`. The number of blocks follows from the program; the list itself (`:const`) cannot be set. Blocks that leave the
program are removed, blocks that a person added stay.

**A parameter that you take out of the program** goes back to its default with the next `send`, whether it was a value, an expression, a bind or a reference. The plan
shows the operation with mode `default` and the value that goes, and `notes` say it in words; where a change of the parameter asks for an approval, this does too.

- It goes back only if the program had set it, as the confirmed base shows, and it still holds what the program had set. What somebody changed by hand stays, also after `sync pull` or as a pin, and
  `notes` call it released: from then on it belongs to the person. Only later blocks of a numbered list and `:under` are always taken back, so there an edit is a conflict.
- To hand a value over to the person instead, write `(keep-observed)` for one `send`; afterwards the parameter can go. This holds for `:under` too.
- An operator does not go while a value that belongs to the person, on another operator of the program, still names it (E731).
- It is the default of the parameter. TouchDesigner gives a few new operators other values, and a `.tox` may hold some: to get such a value back, write it.
- Flags and `:content` stay as they are when the program stops naming them. Controls have rules of their own, see below.

**Groups.** What TouchDesigner shows as one line, such as Translate, is a group of parameters: write `:tx`, `:ty` and `:tz`. For the name of a group `check` lists them.

**References.** `(ref x)` fits a parameter that takes the family or class of `x`. Some take several: `:instanceop` of a Geometry COMP takes a CHOP, DAT, POP,
SOP or TOP. Some take less than the catalog declares: `:camera` of a Render TOP takes a camera, not any 3D object. `tdl schema show CLASS` names what fits. If
nobody knows whether an operator fits, `check` warns with W312 and goes on.

**Menus.** Write the name of an item, `:antialias "aa4"`, not what the interface shows; for a label `check` names the item. A word that the help does not list is a warning
(W311), because the help is not complete. Texts with a menu, such as the attribute scopes of POPs, take every text; `tdl schema show` lists them as `text or ...`.

Parameters such as `:camera`, `:geometry` and `:lights` of a Render TOP, `:tops` of a Composite TOP or `:lightmask` take **several operators**, `[(ref a) (ref b)]`, in this order,
or the result of a `for`. Each is checked, follows a new name and reaches through components. They also take a **pattern** as text, `"geo* ^geo7"`; TouchDesigner
reads it in the network of the operator, and `tdl` does not know what it finds. `tdl schema show CLASS` names these parameters, and writes `one (ref TOP)` where a parameter takes one operator only; a list is an error there (E210).
For the others nobody knows: a list or a pattern is a warning (W312), and TouchDesigner decides.

**Operators that nobody described.** Every class of the catalog works, also where `tdl` knows nothing but its parameters: any output with `port`, any number of inputs with gaps,
what comes out of a component. The optimizer never merges, removes or moves such an operator, the simulator says that it has no value, and `unmodeled` counts it. A loop needs
an operator that waits for the next frame: Feedback TOP (`:top`; it needs a wire that gives the size), Feedback POP (`:targetpop`) or Feedback CHOP, through which a loop of wires may go. Every other loop is an error (E410).
A component can stand in such a loop as a member of `rec` with the family of what it gives: `[c TOP] (get (component ...) :look)`.

`td/CLASS` reserves `:id :named :inputs :pars :flags :after :resource :content :under`. Write a parameter with such a name as
`:pars {:id "1"}`, for example the MIDI ID of a MIDI In CHOP. Operator classes and parameter names are exactly those of the catalog.

**Identity.** An operator is addressed by its path, for example `main/h/mul` or `wall/bars/i:3/mesh`. The path
comes from `:id`, `let` names, call sites and loop keys. Line numbers and evaluation order do not take part.
An ambiguous stateful instance is an error (E223); give it a name or a `:key`. An operator never changes its class: give the new one another `:id`.

**Components.** `(component expr)` puts everything that `expr` makes into a component of its own, named after its `let` name:

```lisp
(let [clock (td/lfoCHOP :id "clock")
      leg (component
            (let [knee (td/nullCHOP :id "knee" :inputs [clock])]
              knee))]
  ...)
```

The network shows `clock` and `leg`; `knee` is inside, with the name `leg/knee` and the path `main/leg/@/knee`. Use the short name with
`tdl observe`. The result may be a record, `{:knee knee :foot foot}`, read with `(get leg :knee)`.

The wires between components are real: the compiler makes an In operator where a wire enters a component and an Out operator where one leaves,
one per source, and connects the boxes. A CHOP, TOP, SOP, POP, DAT or MAT that is only read by name, with `ref`, `channel` or in a `td-expr`,
enters a component in the same way, so that the network shows what it depends on. Not shown as wires: references to components such as a joint
or a parent, references that lead out of a component, `bind`, and the loop of a feedback. In and Out operators cook like others, so many small
values cost more than one operator with many channels.

What a component only consults, such as a shared bus needed deep inside, would leave In operators at every level that just pass it on. `(direct x)` in a parameter
names the operator itself instead: `bus (td/selectCHOP :id "bus" :chops (direct score_bus))` gives one Select with a path such as `../../score/bus`. It is checked,
follows a new name and counts for loops like `(ref x)`; in a list each reference has its own word, `[(direct a) (ref b)]`. The network shows no wire for it, and a copy of the component
alone does not find the source. Elsewhere, and for `(external ...)`, it is an error (E210).

Components may contain components. A connector keeps its place when the program changes: what is new comes after what is there, so the wires
of others stay. To choose the order yourself, write it: `(component :inputs [clock beat] ...)`. Everything named there gets a connector, even if only
code in the component reads it, for example an expression of a file that says `op('in_clock')`.

*Connectors of your own.* An In or Out operator that you write into a component **is** its connector, as in TouchDesigner: it keeps its name, its label and its place. `:inputs` then fills the connectors in their order, also with
`(none)` or with one source twice, and outside of the component you read the Out operator:

```lisp
(let [film (td/constantTOP :id "film")
      box (component :inputs [(none) film]
            (let [level (td/inCHOP :id "level" :connectorder 0.0)
                  image (td/inTOP :id "image" :connectorder 1.0)
                  look (td/nullTOP :id "look" :inputs [image])
                  out1 (td/outTOP :id "out1" :inputs [look])]
              {:out1 out1 :level level}))
      view (td/nullTOP :id "view" :inputs [(get box :out1)])]
  (outputs :view view))
```

What the body reads from outside without such an operator gets a connector after them. Without a `:connectorder`, or with the same one, they stand in the order of their names, as in TouchDesigner: `in2` before `in10`, capitals first. Where nobody knows the order, a wire to one of them is an error (E320): when a `:connectorder` is computed, or two names differ only in zeros, such as `in1` and `in01`. An import writes this form where
a component has connectors that the compiler would make otherwise.

*Names and places.* TouchDesigner cannot move an operator into another network, and a new id is a new component. So moving an operator into or out of a
component, or giving a component another `:id`, makes it again: the plan says which operator that is and asks with `delete:...`. To rename a component and
keep everything in it, rename it in TouchDesigner: the program follows, also with later changes, and `tdl sync pull` records the name. Give the
component an `:id` with its earlier name if you want to change its `let` name as well, and `:named` if the program is to say the new name itself. `tdl` itself does not rename a component that has contents (E731).

**Class and parameters.** `:class` makes the box a component of another class, for example a Geometry COMP with a network of its own or a panel. Its
parameters stand beside it like those of an operator, before the controls and the body:

```lisp
(let [skin (td/phongMAT :id "skin")
      spin (td/lfoCHOP :id "spin")
      cam (td/cameraCOMP :id "cam" :tz 5.0)
      ball (component :class geometryCOMP :initial :empty :material (ref skin) :ry (channel spin 0) :scale size
                      [size (slider 1.0 0.1 3.0)]
             (td/spherePOP :id "shape" :flags {:render true :display true}))
      view (td/renderTOP :id "view" :camera (ref cam) :geometry (ref ball))]
  (outputs :view view))
```

| Before the body | Meaning |
|---|---|
| `:class CLASS` | Class of the component. Without it a Base COMP. Classes of which TouchDesigner decides the contents, such as FBX or Time, are refused; make them with `td/CLASS` |
| `:tx 0.0`, `:pars {:tx 0.0}` | Parameters, checked like those of `td/CLASS`. They may use the controls of the component |
| `:as self` | A name for the component in its own body and parameters: `(ref self)`, `(td-expr F32 :reads {:me self} :body (param :me :tx))` |
| `:id "name"` | Another name than the one of the `let` |
| `:named "name"` | Its name in TouchDesigner, where it is to be another one than the identity gives |
| `:inputs [a b]` | Connectors in this order, see above |
| `:flags {:render true}` | Switches, see below |
| `:under (ref other)` | The 3D object or panel above it, see below |
| `:initial :empty` | Without what TouchDesigner itself puts into a new component, such as the torus of a Geometry COMP |
| `[name control ...]` | Controls, see below |

What the body gives decides nothing about the component; its name is its identity. **Two things can be meant by its name:** on a wire it is what the body gives.
In `(ref ball)` the parameter decides: `:geometry` of a Render TOP takes the component, a SOP parameter the operator that the body gives. Where both fit,
`check` asks (E210). Then let the body give a record, `{:out x}`: `(ref ball)` is the component, `(ref (get ball :out))` the operator in it. An operator that is
only needed inside, such as the shape above, needs no wire out. This holds for every component, also one without options and one of several in an `if` or a list, and one that a function returns.
A function with the result type `component` gives the component itself, with its controls; with any other result type it gives only what is in it.
Without options and controls it has no parameters besides those of its class, so a read of any other means the operator in it.

Not covered: any of these options on the component of the project, which takes only controls. What TouchDesigner puts into a new
component, such as the torus of a Geometry COMP, stays there next to your operators and is drawn with them, unless `:initial :empty` removes it. `check` warns (W320) once the program draws something
there itself, and `tdl verify` lists it under `not_in_the_program`. In a component that exists already, removing it needs `--approve delete:main/ball/@/torus1`. Taking `:initial :empty` out of the
program brings nothing back. The class of a component cannot change in place; give it another name.

**What goes with a component.** Every removal needs `--approve delete:ID`. A component goes only if everything in it surely belongs to the program or to TouchDesigner:

- What TouchDesigner put into it goes along while nobody changed, replaced or uses it. Equal name, type and values are no proof: an operator that somebody made again is theirs.
- Everything else keeps the component, at any depth: operators, annotations, manual edits, and in a clone what is clone immune or differs from the master. Move it out or delete it in TouchDesigner, then send again.
- **After the project was opened again** nobody can tell any more who made the first contents, so they keep the component too. Delete them by hand, or avoid them from the start with `:initial :empty`.
- What is inside a component from a `.tox` belongs to the file and goes with it.

**Parents.** `:under (ref body)` leads a wire from the bottom of `body` to the top of this component, so that it moves with it (3D objects) or lies in it (panels):
`(td/cameraCOMP :id "eye" :under (ref arm))`, also on `(component ...)`. Each has one parent, of its own kind and in the same network; a component inside another one has that one as its parent
already. For a 3D object elsewhere use `:parentxformsrc "specify" :parentobject (ref other)`. Without `:under` in the program a wire that a person made stays, and one that the program made
goes when you take it out; the plan says so and asks where the component keeps state. `:under (keep-observed)` leaves the wire to the person instead, whatever it leads to. `tdl import` writes it for a parent that
the program cannot name, for example in a circle. A component does not go while another one hangs on it by such a wire (E731), and TDXN has no form for it (E460).

**Content.** Text DAT, Table DAT, Clip DAT and the Execute DATs hold what somebody writes. `:content` writes it: a text, the rows of a table, or a file of the project with either:

```lisp
(td/textDAT :id "note" :content "first line\nsecond line\n")
(td/tableDAT :id "steps" :content [["name" "value"] ["a" "1"]])
(td/tableDAT :id "scale" :content (for [i (range 8) :key i] [(str i) (str (* i i))]))
(td/chopexecuteDAT :id "watch" :chop (ref beat) :content (asset "py/watch.py"))
```

The rows of a table are equally long, and a file for one has a tab between cells and a line for each row. No cell holds a tab or a new line (E313). Anything in the project may run such a
text as code, therefore below the policy `declared` there is no `:content`, at `declared` only a listed file, and with `open` everything; a text that an override brings needs a listed file as well.
Changed by hand it is an edit like that of a parameter. A table with more than 20000 cells is not read back. If somebody fills a table of the program with more, `plan` stops at `ID#content` with the reason
`unreadable` and no choices, because nobody can say what would be lost: make it smaller, or take `:content` out. Contents that the program does not write may change at any time, for example a table that a script
fills; that makes no plan stale. Other DATs have no content of their own (E302).

**Flags.** `:flags {...}` sets the switches of an operator or a component, which are not parameters:

| Flag | Meaning | Operators that have it |
|---|---|---|
| `:render` | A Render TOP draws it. The shape **and** the component around it need it, and the component must be named in `:geometry` | SOP, 3D components, POP |
| `:display` | Viewers and the backdrop show it | CHOP, TOP, SOP, 3D components, POP |
| `:viewer` | Its viewer is open in the network | all |
| `:active-viewer` | The mouse works in its viewer. Only for a new operator; then it belongs to the person | all |
| `:bypass` | Its first input passes through. On a component this holds for everything inside | all |
| `:lock` | It keeps its data and does not cook; the data is saved in the project file | CHOP, TOP, SOP, DAT, components; perhaps POP and MAT |
| `:allow-cooking` | `false` stops everything inside. After the project is opened again, what it gives is empty until it may cook | components |

The values are `true` and `false`. They may be calculated while the program is built, but no signal and no control can move them; what changes while it runs is a parameter.

**A flag that you do not name belongs to the person** and is never changed or compared. Only bypass and lock that somebody switched on by hand also protect their operator:
`tdl` does not remove it. A flag that you name behaves like a parameter: moved by hand it is an edit, `tdl sync` can keep it or give it back
(`tdl sync release main/box flags.bypass`), and one that you take out of the program keeps its present value, because nobody knows a default for it.

**Locks.** Where the program itself says `:lock true`, a change opens the operator and locks it again; the plan shows this as a step. Data that a person froze by hand is never
replaced: the change is written behind the lock, and the plan notes that it shows only after unlocking.

TouchDesigner usually draws nothing of a new shape until its flag is set. `check` warns (W320) if a Geometry COMP is given to a Render TOP and no SOP or POP directly in it
names `:render`.

**Scenes and instances.** A Render TOP draws Geometry COMPs, seen by a camera and lit by lights. To draw one shape many times, give the Geometry COMP
instances: the graphics card repeats the shape once for every sample of a CHOP, row of a table, pixel of an image or point of a SOP or POP. This is
the first choice for many equal objects; copying the geometry is for shapes that have to be deformed afterwards.

```lisp
(let [places (td/patternCHOP :id "places" :channelname "t[xyz]" :length 5000 :wavetype "random" :amp 5.0)
      skin (td/phongMAT :id "skin")
      dots (component :class geometryCOMP :initial :empty :material (ref skin)
             :instancing true :instancecountmode "oplength" :instanceop (ref places)
             :instancetx "tx" :instancety "ty" :instancetz "tz"
             (td/boxSOP :id "box" :sizex 0.1 :sizey 0.1 :sizez 0.1 :flags {:render true :display true}))
      cam (td/cameraCOMP :id "cam" :tz 15.0)
      key (td/lightCOMP :id "key" :tx 5.0 :ty 5.0 :tz 5.0)
      fill (td/lightCOMP :id "fill" :tx -5.0 :dimmer 0.3)
      view (td/renderTOP :id "view" :camera (ref cam) :geometry (ref dots) :lights [(ref key) (ref fill)])]
  (outputs :view view))
```

| Parameters | Meaning |
|---|---|
| `:instancing true` | Without it all others do nothing; `check` warns (W321) |
| `:instancecountmode` | `"oplength"`: as many as `:instanceop` has samples, rows, pixels or points. `"manual"`: `:numinstances`, which cannot be negative (E313) |
| `:instanceop` | Where the data comes from. Groups can have their own: `:instancetop` place, `:instancerop` rotation, `:instancesop` scale, `:instancecolorop` color and so on |
| `:instancetx "tx"` ... | The channel, column or attribute for one value. Of an image `"r"`, `"g"`, `"b"`, `"a"`, of points `"P(0)"`, `"P(1)"`, `"P(2)"` |
| `:instance0customop`, `:instance0customx` ... | Further values for a GLSL MAT, as many blocks as needed |

`check` compares the names with the channels of the source where the program makes them: one that is certainly missing is an error (E313), one that probably is a
warning (W322). Where the names are known only in TouchDesigner it lists a question (N330, see below). Several sources should be equally long: users report the error "All OPs must generate the same number of instances".
`check` warns (W323) in the mode `"oplength"` where the program fixes both lengths. A change of these parameters
keeps the object and everything in it. [examples/instances](../examples/instances) draws 4096 moving boxes from a CHOP, and with `src/pixels.tdl` 4096 spheres from an image.

**Settings that have to agree.** `check` compares the values that a program fixes with what the help of TouchDesigner says about them. It uses three levels:

| Level | Where | Examples |
|---|---|---|
| Error, nothing is sent | exit code, `E313` | a value outside a range that has to be kept, a first step after the last one, a channel that certainly is not there |
| Warning | `diagnostics` | W321 a parameter of another mode, such as `:resolutionw` while `:outputresolution` is `"half"`; W322 a channel that is probably missing; W323 sources of different length; W324 outside the range that the help or TouchDesigner gives; W326 a parameter that TouchDesigner lets nobody set; W325 a mode that needs a parameter which the program does not set |
| Question | `runtime_facts`, `N330` | the mode is not set in the program and the start value is not known; the names or the length come from an operator that only TouchDesigner can read; an image larger than the 1280x1280 of a Non-Commercial license |

A question is no mistake: it does not count in `readiness`, and strict mode accepts it. Editors show it as information. Similar questions are one entry with a number. A value that
follows a signal is not checked. `tdl` does not see what you set by hand in TouchDesigner, therefore a missing parameter is never an error.

**Interactive components.** A panel that people use with the mouse: a Container COMP whose viewer shows a picture, with a second, transparent container above it that takes
the mouse. The module `tdl.panel` turns what TouchDesigner knows about the mouse into places on the picture. It comes with `tdl`, needs no entry in `modules`, and consists only
of native CHOPs.

```lisp
(use tdl.panel :as mouse)
; in a (component :class containerCOMP :w 1280 :h 720 [edit (toggle false)] ...)
(let [glass (td/containerCOMP :id "glass" :hmode "fill" :vmode "fill" :layer 1.0 :bgalpha 0.0
              :uvbuttonsleft true :uvbuttonsmiddle true :uvbuttonsright true)
      blank (td/constantTOP :id "blank" :colorr 0.0 :colorg 0.0 :colorb 0.0 :alpha 0.0 :outputresolution "custom" :resolutionw 1280 :resolutionh 720)
      mode (td/constantCHOP :id "mode" :const0name "edit" :const0value (td-expr F32 :body edit))
      hand (mouse/pointer (ref glass) (ref blank) mode "best")]
  ...)
```

`pointer` takes the panel, an image as large as the picture, a CHOP whose first channel says whether editing is on, and the item of **TOP Fill** (`:topfill`) of the container that
shows the picture: `"off"`, `"horizontal"`, `"vertical"`, `"best"`, `"outside"` or `"native"`. So the place is right beside a border and after the panel was resized. It gives:

| Result | Channels |
|---|---|
| `(get hand :now)` | `x` `y`: 0 to 1 on the picture, from the lower left corner. `over`: show a preview. `paint`: the left button draws now. `look`: the mouse moves the view now |
| `(get hand :stroke)` | `x0` `y0` `x1` `y1`: from the last to the present place, so a fast stroke has no gaps. `on`, and `start` and `stop`, which are 1 for one frame |
| `(get hand :drag)` | `u` `v`: where the mouse was last while it moved the view. They stay when the button is released. The place itself counts, so a new drag begins where the mouse is pressed |

- `(mouse/part stroke :x0)` reads one channel by its name, for a parameter or a uniform.
- While editing is on, only the left button draws. While it is off, nothing draws and any button moves the view.
- A stroke ends when the button is released, when the mouse leaves the picture or the panel, and when editing is switched off. Coming back with the button down begins a new one.
- A click that begins and ends within one frame still counts. Several within one frame follow one another, a frame apart, all at the last place: the others are not known.
- If TouchDesigner never hears that the button was released, for example because another window took over, it counts as pressed until the next click. Outside of the panel nothing is drawn.
- Everything is calculated in the frame that shows it, so preview, stroke and picture agree. If you read an image back from the graphics card, or use a Render Pick CHOP with
  the response "Next Cook", that value is one frame old. Combine it with the place of the frame before, `x0` and `y0`, not with `x1` and `y1`.

What people draw lives in a feedback loop: a Feedback TOP with an empty image as its input, which gives the size, and `:top` pointing to the end of the loop. The drawing survives
other changes of the program. Take the size of the operators in the loop from the empty image (`:size` of a Composite TOP), not from the
loop, which would keep an old one. `send` asks for `state:ID` before a change that may clear it, also if only the size of the empty image changes. It is not saved in the project file.
`(f/with-feedback name start [previous] step)` from `tdl.forms` writes such a loop.

To use the mouse, open the viewer of the component (right click, View...), or switch on **Viewer Active** at its node, the arrow at the lower right.
`:flags {:active-viewer true}` switches it on when the component is made; after that it belongs to you, and `tdl` neither compares nor changes it.
In a `td-expr`, `(menu-index tool)` is the place of the chosen item of a `choice`, from 0, for example for the input of a Switch TOP.

[examples/paint](../examples/paint) is a complete panel: an Edit button in the viewer, a brush with preview, painting, erasing, softening, clearing, and a scene behind it that turns
while Edit is off.

**Controls.** A component can have custom parameters, for people who play with it in TouchDesigner:

```lisp
ring (component [speed (slider 0.5 0.0 2.0)      ; start min max; whole numbers make steps
                 glow (toggle true)
                 look (choice "add" ["add" "over"])
                 title (text "hello")
                 tint (color 1.0 0.4 0.2)]
       (let [wave (td/lfoCHOP :id "wave" :frequency speed)
             size (td/mathCHOP :id "size" :inputs [wave] :gain (td-expr F32 :body (* 2.0 speed (get tint :r))))]
         size))
```

They appear on the page **Controls** of the component, or on the pages that you name. Inside it their names stand for the live value: directly on a parameter, or in the body of
a `td-expr`, where they need no `:reads`. A color has the parts `:r`, `:g` and `:b`. The parameter is called `Speed`, and `Maxsize` for `max-size`.
Ordinary arithmetic outside a `td-expr` does not take them, and a macro does not see them: pass them as arguments. Two controls that would have the same name or share a parameter, such as the color `tint` and a slider
`tint-r`, are refused (E202).

| Form | In TouchDesigner | Value |
|---|---|---|
| `(slider 0.5 0.0 2.0)`, `(slider 3 1 8)` | Float, Int | number |
| `(toggle true)`, `(button)`, `(hold)` | Toggle, Pulse, Momentary | 0 or 1; `button` for one frame, `hold` while it is pressed |
| `(choice "a" ["a" "b"])`, `(combo "a" ["a" "b"])` | Menu, StrMenu; the second takes any text | text |
| `(text "x")`, `(file "x.wav")`, `(save-file)`, `(folder)` | Str, File, FileSave, Folder | text |
| `(pick CHOP)`, `(pick TOP "/project1/movie")` | an operator to drag in: OP, CHOP, TOP, SOP, POP, DAT, COMP, MAT, Object, PanelCOMP, TOPMulti | for parameters that name an operator, such as `:chops source` |
| `(color r g b)`, `(rgba r g b a)` | RGB, RGBA | record with `:r :g :b :a` |
| `(xy ..)`, `(xyz ..)`, `(xyzw ..)`, `(uv ..)`, `(uvw ..)`, `(wh ..)` | the same names | record with one number per letter |

After the values may stand `:label "Text"`, `:help "Text"`, `:line true` (a line above), `:locked true` (only code can change it), `:enable glow` (active only
while the toggle `glow`, which stands before it, is on), `:clamp false` (a slider may leave its range), and `:min` `:max` for several numbers. Between the
controls `:page "Look"` starts a page and `:header "Colors"` writes a title:

```lisp
(component [:page "Sound"
            gain (slider 1.0 0.0 3.0 :clamp false)
            track (file "music.wav" :help "Any sound file")
            :page "Look" :header "Light"
            glow (toggle true)
            tint (color 1.0 0.4 0.2 :enable glow)]
  expr)
```

| More kinds | In TouchDesigner | Value |
|---|---|---|
| `(sequence 2 [pos (xy 0.0 0.0) weight (slider 1.0 0.0 2.0)])` | Sequence with two blocks to start with | a list with one record for each of these blocks: `(get (at points 0) :weight)` |
| `(python)`, `(python "op('x')")` | Python | only for a `bind`. A text in it is code, so it needs the policy `open` |

`:labels ["Add" "Subtract"]` on a `choice` or `combo` gives the choices another text in the menu.

A person can add blocks to a sequence and take them away. Blocks that a person added stay, also with a new range or start value. The body reads only the blocks that the program names.
Other fields in the blocks mean that TouchDesigner has to make the sequence again: if somebody changed something in it, `send` asks for `reset:ID#Name` first.
A block holds plain controls, without pages, headers and other sequences. A sequence `points` and a control `points2x` would share a name and are refused (E202).

### Reusable components

The controls of a component are its interface. A function with the result type `component` makes it as often as you like, and `with` gives one instance its own values and drivers:

```lisp
(defn voice [[source CHOP]] component
  (component [gain (slider 1.0 0.0 2.0)
              tint (color 1.0 0.5 0.0)
              points (sequence 1 [weight (slider 1.0 0.0 2.0)])]
    (td/mathCHOP :id "level" :inputs [source] :gain gain :postoff (get (at points 0) :weight))))

(defpatch main []
  (let [lfo (td/lfoCHOP :id "lfo")
        a (voice lfo)                                                 ; all knobs are free
        b (with (voice lfo) :gain 0.25 :tint [0.1 0.2 0.3])           ; set
        c (with (voice lfo) :gain (channel lfo 0))                    ; driven by a channel
        d (with (voice lfo) :gain (bind (param (ref a) :Gain)))       ; moves together with a
        e (with (voice lfo) :points [{:weight 0.5} {} {:weight 2.0}]) ; makes two more blocks
        out (td/constantCHOP :id "out" :const0value (td-expr F32 :reads {:a (ref a)} :body (param :a :Gain)))]
    (outputs :a a :b b :c c :d d :e e :out out)))
```

- `with` takes every parameter of the component: its controls, those of its class, `:pars {...}`, `:flags` and `:under`. The name is that of the definition, `:max-size`, or that of TouchDesigner, `:Maxsize`.
  A control with parts takes a vector, one part has its own name, `:Tintr`. In `(param :a :Gain)` only the name of TouchDesigner counts.
- Values are checked like those of every operator: type, range, choices, and names, with a suggestion for a wrong one.
- `with` stands where the component is made, `[b (with (voice lfo) ...)]`. A component that exists already is not changed from another place (E211). `with` around `with` works; the outer one wins.
- In a component around it, a control of that one can drive the inner ones: `(component [master (slider 0.5 0.0 1.0)] (let [left (with (voice lfo) :gain master)] left))`.
- `(component :pars {:gain (channel lfo 0)} [gain (slider 1.0 0.0 2.0)] ...)` sets a control in its own definition.
- A clone has the controls of its master and values of its own: `(td/baseCOMP :id "copy" :clone (ref a) :gain 1.5)`. TouchDesigner decides what is in it:
  it replaces operators that the program puts into a clone, so `check` warns (W320) about a `component` with `:clone` and contents of its own.
- After an `if`, `with` takes the controls that all the possible components have with the same definition.
- Components from `.tox` files have an interface as well, which was learned: `(td/pulseCOMP :id "slow" :Speed master)`.

**Whose value is it?** One that the program names belongs to the program, like every other parameter: if a person moves it, that is an edit, which stays and which `tdl sync` shows. The others
belong to the person. When the program starts to set a control that somebody has moved, `send` asks for `reset:ID#Name`. When it stops, the control goes back to its start value and is free again.

[examples/mixer](../examples/mixer) shows all of this in one small project.

**On the project component.** Written directly as the content of the patch, `component` means the component of the whole project, the `root` of
`tdl.toml`. It adds no box and moves no operator:

```lisp
(defpatch main []
  (component [speed (slider 0.5 0.0 2.0)]
    (let [wave (td/lfoCHOP :id "wave" :frequency speed)]
      (outputs :wave wave))))
```

Taking all controls away again needs `--approve delete:main/@`.

**Who made a parameter.** `tdl` knows three kinds of custom parameters: made by the program, made by a person, and taken over from a person.

| What you change in the program | What happens |
|---|---|
| A new control has the name of a parameter that a person made, with the same kind | `send` asks for `adopt:ID#Name`. Its value, expression, bind or export stays |
| The same, with another kind | Refused before anything changes. Choose another name |
| A control that was taken over is no longer listed | The parameter goes back to the person: it stays, with its value and its earlier label, range and page |
| A control of the program is no longer listed | It is removed. If it was moved, or something outside the program reads it, `send` asks for `delete:ID#Name` |
| Another kind, fewer numbers, other choices or a smaller range | The value stays if it is still possible. Otherwise `send` asks for `reset:ID#Name` or `delete:ID#Name` |
| The same, while a channel export drives the parameter | The export stays if the parameter can stay. If TouchDesigner has to make it again, as for another kind or more or fewer numbers, the change is refused: switch the export off first |

Parameters and pages that a person made and the program does not list are never touched.

The program owns the list: which controls there are, their order, start value, range and choices. **The position belongs to you.** It is never compared,
never a conflict and never overwritten; only a control that still rests at its start value follows a new start value. Renaming a control or changing
its kind makes a new one. The source does not hold the positions, so a copy made from it starts at the start values; `tdl observe .` shows where they stand now. A parameter that you add by
hand is kept.

**Custom operators.** `tdl schema learn --list` shows the plugins that are installed in the running TouchDesigner, by their names alone. `tdl schema learn` learns those that its project uses
and those learned before, `tdl schema learn wave2CHOP` any other one: a plugin may do anything as soon as it exists, so its name is the yes to that. The command writes their parameters, menus,
defaults and inputs to `custom-operators.json` beside `tdl.toml`. From then on `(td/theirCHOP :id "x" :inputs [a] :Theirparam 1.0)` works like a
built-in operator, with checks and suggestions. The file belongs to the project; commit it. Run the command again after an update of a plugin or of
TouchDesigner. The bridge learns from a throw-away operator that does not cook. The plugin has to be installed wherever the project runs. Whether a
plugin remembers something is unknown, so changes of its parameters ask for an approval.

**Components from .tox files.** Put the file into the project and let TouchDesigner describe it once:

```sh
tdl schema learn parts/pulse.tox          # prints the command with the approval
tdl schema learn parts/pulse.tox --approve 'load:parts/pulse.tox#HASH'
tdl schema show pulseCOMP                 # its parameters, inputs and outputs
```

`(td/pulseCOMP :id "slow" :inputs [level] :Speed 0.5)` is then an operator like any other, as often as you like, with checks and suggestions.
Its built-in parameters are those of its class; its own ones and its connectors were learned. The name comes from the file; `--as NAME` gives another.
`(port box 1)` is its second output. Code cannot read a connector, so put a Null behind it for `channel` or `ref`. Everything is in
`custom-operators.json`, so `check` and `build` need no TouchDesigner. Commit it together with the file.

There are three kinds of components, and `tdl` treats them differently:

| | Written as | What `tdl` manages |
|---|---|---|
| Managed | `(component ...)` | the component and everything the program puts into it |
| Opaque, from a file | `(td/pulseCOMP ...)` | parameters, flags and wires. What is inside belongs to the file: it is never read, compared or written, and changes there are no conflict |
| Referenced | `(external "name" COMP)` | nothing. It is only read, never made, changed or deleted |

**A .tox may hold code**, which can run as soon as TouchDesigner loads the file. `tdl` never looks into it and cannot tell whether it is harmless.
Learning a file and the first `send` that uses it therefore ask for `load:PATH#HASH`, which is valid for exactly this file. `[policy]` counts as for shaders: below
`declared` no such file is used, at `declared` it has to be listed in `policy.assets`, and a `sha256` there pins it. Learning loads the file only in a
throw-away place of the bridge and changes nothing in your project, so it also works with `mutations = false`.

The parameter `externaltox` and the file of an Engine COMP are another way: there TouchDesigner loads a file of its own computer, at the latest when the
project is opened again. `tdl` cannot check such a file. The policy has to be `open`, and `send` asks for `load:PATH#unchecked`.
`tdl import` leaves such a path as it is, with `(keep-observed)`. A learned file may name
further files inside, which `tdl` does not see.

*Another version of the file.* `check` and `send` stop until the file is learned again. `send` then replaces every component that came from it, asks for
`state:ID` and says which parameters come, go or change their kind. Everything inside is made new: what somebody changed there, what it remembers and what is in its
storage is lost. Values of its parameters that you set by hand stay, as do wires, place, name and flags. If a value does not fit the new version, or a reader outside
would lose its parameter, `delete:ID#Name` or `reset:ID#Name` is asked for. In a project too large to search for readers it is asked for every such parameter.
The old component goes last: if the new one cannot be loaded or wired, the old one stays as it was. If a request stops between two components, `send` prints
the command with which to go on. Refused are components with parameters that you added yourself or that a channel export drives, with docked operators or
with wires at the top and bottom. One file may have about 24 MB, because it travels in one request; one `send` takes at most 64 files with 256 MB together.
Files with a password cannot be used. [examples/tox](../examples/tox) shows all steps.

**Shaders and scripts.** Code is the content of an ordinary DAT, and the operator that runs it names that DAT in a parameter. There is no other form for it: every operator that takes code, also one of a later
TouchDesigner, works this way. `tdl` passes the text on byte by byte and leaves its meaning to TouchDesigner; `tdl verify` shows the errors of the shader compiler with file and line.

```lisp
(module coded)

(defpatch main []
  (component [amount (slider 0.5 0.0 1.0) tint (color 1.0 0.5 0.2)]
    (let [size (td/constantTOP :id "size" :outputresolution "custom" :resolutionw 1280 :resolutionh 720)
          one (td/constantCHOP :id "one" :const0name "t" :const0value 1.0)
          clock (td/speedCHOP :id "clock" :inputs [one])
          code (td/textDAT :id "code" :content (asset "shaders/shade.frag"))
          image (td/glslTOP :id "image" :inputs [size] :pixeldat (ref code)
                  :vec [{:name "uTime" :valuex (channel clock 0)}
                        {:name "uAmount" :valuex amount}
                        {:name "uTint" :valuex (get tint :r) :valuey (get tint :g) :valuez (get tint :b)}])]
      (outputs :image image))))
```

```glsl
uniform float uTime;
uniform float uAmount;
uniform vec3 uTint;
out vec4 fragColor;
void main()
{
    float wave = 0.5 + 0.5 * sin(20.0 * vUV.x + uTime);
    fragColor = TDOutputSwizzle(vec4(uTint * mix(1.0, wave, uAmount), 1.0));
}
```

- **Numbered lists.** `:vec [{...} {...}]` fills a numbered list of an operator, one record for each block; `:vec1valuex` still names one parameter alone. The list may be computed:
  `:vec (for [n names :key n] {:name n :valuex 0.5})`. GLSL operators have `:vec`, `:const`, `:color`, `:array` (a CHOP as an array) and some `:sampler`; `tdl schema show CLASS` lists them. The same works for
  every other list, such as `:const` of a Constant CHOP or `:ext` of a component.
- The code parameter is `:pixeldat` or `:computedat` with `:mode "compute"` for a GLSL TOP and GLSL Multi TOP, `:computedat` for a GLSL POP, `:pdat` and `:vdat` for a GLSL MAT, `:callbacks` for Script operators.
  In a GLSL POP TouchDesigner declares the uniforms of the lists itself: a `uniform` line for one of them in the file ends in `Compile failed`. An Info DAT on the POP, `(td/infoDAT :op (ref pop))`, holds the reason.
  Execute DATs hold their code themselves, `:content (asset "py/watch.py")`. An extension is a DAT in the component and `:ext [{:object "op('./MyExt').module.MyExt(me)" :name "MyExt" :promote true}]`.
- **Includes.** TouchDesigner finds `#include "noise"` in an operator of that name, not in a file. Give the file an operator: `noise (td/textDAT :id "noise" :content (asset "shaders/noise.glsl"))`, and `:after [noise]` at
  the DAT that includes it if the order matters. `includes = ["shaders/noise.glsl"]` in `[[policy.assets]]` makes a build depend on the second file; `unresolved` says if no operator holds it.
- **Often the same shader.** Put the operator into a `defn`, or into a macro if the uniforms are controls or signals:

```lisp
(define-syntax shade
  (syntax-rules ()
    ((_ image :id name :uAmount amount)
     (td/glslTOP :id name :inputs [image] :vec [{:name "uAmount" :valuex amount}]
       :pixeldat (ref (td/textDAT :id (str "/" name "/code") :content (asset "shaders/dim.frag")))))))
```

- **Policy.** `open` takes everything. `declared` takes code only from files in `[[policy.assets]]`, and an operator may name only a DAT of the program that holds such a file and nothing else, without inputs or
  parameters. A `sha256` there pins the file. Below that no operator that runs code is allowed.
- Nobody knows what Python reads, so `unresolved` names every operator that runs it, strict mode refuses it, and the optimizer keeps every value whose operator the code may name. An operator that writes to something
  outside says so with `:resource "name"`; two that write the same need an order, `:after`.
- The first input decides the size of the image. A GLSL TOP takes at most 3 inputs, a GLSL Multi TOP more. After a change the first image is black for a moment.
- One Python expression for a parameter: `(py-expr F32 :source (asset "py/value.py") :reads [(ref op)] :reason "...")`. The file holds exactly one expression.

**Python expressions.** `td-expr` is a small typed form for arithmetic with channels, parameters and controls. Everything else is Python, which TouchDesigner has already, so `tdl` takes it as text
and does not read it: conditions, `math`, `absTime`, table cells, texts.

```lisp
:rotate (opaque :expression "absTime.seconds * 10")
:gain   (opaque :expression "math.sin({lfo}['tx']) if {box}.par.Speed > 0 else {level}"
                :reads {:lfo (ref lfo) :box (ref box) :level level})
```

- `:reads` is optional and names what the text reads. `{lfo}` then stands for the call of that operator, `op('../lfo')` or `parent()`, wherever it is and whatever it is called later. A signal or a
  `(channel ...)` stands for its value. Only the declared names are replaced; every other letter, also other braces, reaches TouchDesigner as you wrote it. A read that the text does not name counts as well.
- Declared reads are dependencies like any other: they order the network and a circle through them is found (E410). `tdl` cannot know whether the list is complete.
- Without `:reads`, `unresolved` says that nobody knows what the text reads, and strict mode refuses it. The optimizer keeps every value whose operator the text may name. It cannot see a name that the
  text puts together, such as `op('a' + str(i))`: declare that one.
- The Python stays as small as the value that it calculates: TouchDesigner may evaluate it at any time and any number of times, so it must not change anything.
- `tdl` checks that the text is one expression and that the parameter can have one; the bridge lets Python parse it before anything is written. Type and result are up to TouchDesigner: look with `tdl verify`.
- Only the policy `open` takes such a text. In a stricter project use `td-expr`, or put the expression into a listed file with `py-expr`.
- An import repeats an expression that `td-expr` cannot say letter by letter, without `:reads`.
- `(opaque :bind "ipar.Settings.Gain")` does the same for a bind. A bind to one parameter of an operator has a typed form and is refused here (E210).

**Exports.** `:tx (export (channel lfo "tx"))` lets TouchDesigner write a channel into the parameter. `tdl` puts a Select CHOP beside the target that takes this one channel, calls it `ball:tx` and has the
export flag on, with the method "Channel Name is Path:Parameter"; name and channel follow later changes. It fits numbers, toggles and menus and is no code, so every policy takes it. Without a channel name,
`(export signal)`, the source should have one channel. For many parameters at once write the exporting operator yourself, `:exportmethod "autoname" :flags {:export true}`, and `(keep-observed)` at the targets;
an import shows every export of the program in this form. `tdl send` fails if TouchDesigner does not show the export afterwards.

**Numbers.** A number that stands at a parameter keeps all digits that the parameter can hold: `:const0value 16777217.0`. Calculations of the language have single precision; W212 says where a number loses digits, and
`(f64 16777217.0)` keeps them.

**Pulses.** `:start (pulse)` declares that the program uses this event. Sending never presses it, because a program is sent again and again. `tdl pulse main/timer1 start` presses it once. If the answer is lost, the
message names the request: the same command with `--request-id` asks again and never presses twice, also after a restart of TouchDesigner. A new command is a new press.

**Compiled and sendable.** `tdl check` says `"ok": true` for a program without errors and `"can_be_sent"` for one that has a form in TouchDesigner; `not_sendable` gives the reasons, for example a calculation for
which no operator is known. What only the running TouchDesigner knows, such as the items of a menu, shows when you send.

**Data of the project.** `(asset-data "data/scenes.json")` stands for what the file holds, as if you had written it there: objects are records, arrays are lists. Any other file is one text. It may stand wherever a value may:

```lisp
(def lamps (asset-data "data/lamps.json"))         ; [{"name": "left", "level": 0.5}, ...]
(for [l lamps :key (get l :name)] (td/constantCHOP :id (get l :name) :const0value (get l :level)))
(td/constantCHOP :id "c" :pars (asset-data "data/desk.json"))   ; a record names the parameters
```

The file is a source like the program: it belongs to `inputs` and `tdl.lock`, stays inside the project and is read once for each build. Below `open` it has to be listed in `[[policy.assets]]`. The items of a list have one type, so write
`1.0` and not `1` beside `2.5`; there is no value for `null`. `:pars` takes any record that is known at build time.

**Comments, colors, annotations.** `:flags {:comment "main level" :color "#33aa66"}` sets what the network editor shows. Without them comment and color belong to the person, and one that a person wrote is a conflict and never
replaced in silence. An Annotate COMP takes its texts as parameters: `(td/annotateCOMP :id "n" :Titletext "Sound" :Bodytext "from the desk")`.

**Keyframes.** The keys of an Animation COMP are tables in it. A program brings them itself, in a component without the contents of TouchDesigner:

```lisp
(component :id "anim" :class animationCOMP :as self :initial :empty
  (let [channels (td/tableDAT :id "channels" :content (asset "anim/channels.tsv"))
        keys (td/tableDAT :id "keys" :content (asset "anim/keys.tsv"))
        play (td/keyframeCHOP :id "play" :animation (ref self))]
    {:out play}))
```

The columns, as TouchDesigner 2025.33230 has them, with tabs between them. It writes the table of keys in this form itself once it has read it, so another set of columns comes back as an edit:

- channels: `name id left right default keys liner lineg lineb picked display template`, for example `fade 0 hold hold 0 keys 1 0 0 1 1 0`
- keys: `id x y inslope inaccel expression outslope outaccel`, for example `0 60 1 0 0 linear() 0 0`; `id` is the one of the channel, `x` the frame

**Macros.** `define-syntax` with `syntax-rules`: literals, `_`, nested `...`. Names introduced by a template never
capture names of the caller. A template that repeats a stateful argument is rejected (E122); bind it with `let`.
A macro is one way to repeat a part of a network. Each use makes operators of its own, named after the `let` name of the use:

```lisp
(define-syntax band
  (syntax-rules ()
    ((_ source kind hz)
     (let [filter (td/audiofilterCHOP :id "filter" :inputs [source] :filter kind :units "frequency" :cutofffrequency hz)]
       (td/analyzeCHOP :function "rmspower" :inputs [filter])))))
; in the patch: low (band sound "lowpass" 150.0)  high (band sound "highpass" 4000.0)
```

This gives `low_filter` and `low`, `high_filter` and `high`. The inner operators are names of a `let` in the template with plain ids, and the last one has no `:id`. A `_` in the name at the use, such as `high_x`, still
works but makes names like `high_x_filter_08c88d`.

**State.** `(state s T :init e :clock :frame :key "k")`, `(prev s)`, `(next s e)`. All `prev` reads see the start
of the tick and all `next` writes commit together.

## Policy

Without a `[policy]` section nothing is restricted (`level = "open"`): any operator, expression and file of the project. The levels below limit
a project on purpose.

`native` allows operators and constants. `references` adds typed expressions generated from `td-expr` and
binds. `declared` adds files listed in the manifest. A denied construct gives E610. `tdl` never substitutes
Python or GLSL for a missing native operator, and it never runs project code. A constant string may start
with `=`; only a TDXN document cannot hold it, because it would be read as an expression there (E610).

## Import

`tdl import` writes a network as a program: one form per operator, and `(component ...)` with class, parameters, flags, controls and contents for each
component that a program made. The names and identities are those of the network, so a project whose source is replaced by its import has nothing to
send. The original stays beside it in `overlay.json`, and the report names everything that the program does not say:

- The policy of the project decides how much comes in, so that the source compiles there:

| | `native` | `references` | `declared` | `open` |
|---|---|---|---|---|
| Expressions of the kind that `tdl` prints, binds, controls | stay | `td-expr`, `bind`, the name of the control | the same | the same |
| Other expressions and binds | stay | stay | stay | `(opaque ...)` |
| Operators that run code | outside | outside | in | in |
| Content; parameters that select code | stay | stay | stay | `:content`; `(ref ...)` |

  An expression on a parameter with a unit menu that nobody set, such as `tx` of a Transform TOP, counts as one of the other expressions. An Execute DAT without a text gets `:content ""`, because a new one has a
  text of its own. If the compiler still refuses the source, for example because it is larger than `[budget]` allows, the last line of the report says why.
  The report names every content, opaque value and operator that may run code: read them before you send a network that somebody else made. "Stay" means `(keep-observed)`, or a line in the report. Always kept: exports, and paths of files that TouchDesigner would load as a component.
- A component that somebody made by hand is one operator; its contents stay with it untouched. From a TDXN document such a component is taken apart as well,
  if its In and Out operators have the names that the compiler gives, or nothing is connected to them. Otherwise it stays as it is, and the report says why.
- An operator that no program can say is left out, for example one whose wires form a circle. If a program made it, a plan of the imported source would remove it, and the report says so.
- Macros, functions and `let` names of the original program are not recovered. The identities of the operators that they made are, so nothing is made anew.
- An operator of somebody else in the network of a program stays outside of the source. Where one of yours reads it, the source says `(external "mine" ...)`. `tdl snapshot --adopt NAME` shows it to the import as well.

`tdl build --emit tdxn` writes components with their networks, texts, tables and the component above. It refuses controls, `:flags`, `:initial` and components from `.tox` files (E460), because
nobody has checked how a TDXN importer treats them; the bridge sends all of them.

### What no program can say

| | Why |
|---|---|
| A channel export that a person made | it stays as it is; one of the program is `(export ...)` |
| Custom parameters that a person made, blocks that a person added to a sequence | kept and never touched |
| What is in a component that a person made or that comes from a file | it stays theirs; from a live network such a component is one operator |
| Storage, tags, places in the editor | kept in `overlay.json`; `tdl layout` sorts the network |
| A constant text that begins with `=` or `~` | a TDXN document would read it as code (E610) |
| A relative path that leads out of the project component | write an absolute one, `(ref (external "/project1/other" TOP))` |
| Wires across the border of a component from top to bottom | TouchDesigner has no connector for them there |
| A new class of a newer TouchDesigner | it needs a catalog of that build, or `tdl schema learn` for plugins |

## Optimization

`tdl build --opt-level O1`, or `[optimization] level = "O1"` in `tdl.toml`. The default O0 is the reference. `tdl build --emit optimization`
prints what was done and why other values stayed. Changing the level of an existing network is a change like any other: `tdl plan` shows it and asks for an approval. Rules and guarantees: [OPTIMIZER.md](OPTIMIZER.md).

## Identity, name and binding

An operator has three names, and a program can say each on its own:

| | Written as | What it is for |
|---|---|---|
| Binding | the `let` name | how the program calls it. Changing only this keeps the operator, if it has an `:id` |
| Identity | `:id "filter"`, or the way to it in the program, such as `main/high/filter` | how `tdl` finds the operator again. Another identity is another operator |
| Name in TouchDesigner | `:named "filter1"`; without it the name follows from the identity, here `high_filter` | what people see. Changing it renames the operator, and everything that reads it follows |

`:id "/high/filter"`, with a slash in front, is a path of an identity as plans show it, below the component or function around it. Imports use it for operators that macros, functions and
arithmetic made. You need it when you rewrite such a part and want to keep its operators.

## People in the same network

**An operator between yours.** Somebody puts a Lag between two of your operators. The wire stays, the next plans go on, and a note says `main/out#in.0 reads mine, which somebody put
there`. What flows there is checked like every other wire. If you change the same input in the program, that is a conflict with a choice; if the operator is gone
after the network was lost, the wire of the program holds again. To name it in the program: `(external "mine" CHOP)`, in one of your components `(external "deck/mine" CHOP)`. That says where it
stands and claims nothing: it is never changed, renamed or removed, and an operator of yours that it reads cannot go.

**Loops through operators of people.** Their wires, references, binds, exports and simple expressions such as `op('out')[0]` count like yours, parameter by parameter, and a Feedback operator opens the loop there too. A certain loop
through one of your operators stops the plan, and the message shows the way and what to change. Where nobody can be sure, for example with other Python code, with an operator inside their component that reads yours, or
with a value that you left to them by `(keep-observed)`, the plan goes on and a note says that a loop `cannot be excluded`. Look at such an operator in TouchDesigner. Loops only among their own operators are not reported.

**Taking over what people built.** With `--adopt NAME` for one operator or component with everything in it, or `--adopt '*'` for all:

```sh
tdl snapshot --adopt '*' --out live.json      # also looks into the components
tdl import live.json --out imported           # writes them as source; use what you want of it
tdl plan --adopt '*'                          # shows what taking over means. Changes nothing
tdl send --adopt '*' --approve adopt:main/rig/@ ...
```

- An operator is taken over if the program describes one with the same name and class, in the same component. The In and Out operators of a component count by what they connect, whatever their names are.
- Only the mark of ownership is new. Values, wires, contents, places, comments, colors, tags, exports and custom parameters stay. Where the program says something else about an operator, the plan lists that
  as an ordinary change with the value before it, so an import that you did not touch has nothing but the taking over.
- One approval covers a component with everything in it.
- What the program does not describe stays with its maker, and the notes name it. You can take over the rest later.
- **Closed:** what is in a clone, in a component that TouchDesigner loads from a `.tox` file, and in a private one belongs to its source. Such a component can be taken over as one operator. Never taken over: what a
  Replicator made (take over the Replicator and its master), what TouchDesigner docked at another operator, and operators of another project.
- `tdl layout` and `send` leave operators that were taken over where people put them.

The same way leads on after `.tdl` was lost, or from another computer: the marks in TouchDesigner tell which operators are yours, and the plan shows what was changed in between.

**Moved operators.** TouchDesigner cannot move an operator into another network, only copy it there. After cut and paste the plan names the copy: put the operator there in the program as well, then
`tdl plan --adopt deck/b`.

## Arrange any network

`tdl arrange` puts the operators of a network in order, whoever made it. It needs no TDL source, takes nothing over and changes nothing but places. The bridge has to be
3.1.0 or newer.

```sh
tdl arrange /project1/show                                       # how much better it could be read; nothing moves
tdl arrange /project1/show --recursive --pictures look           # the same for every network in it, with pictures before and after
tdl arrange /project1/show --recursive --apply                   # move the operators
tdl arrange --restore .tdl/arranged/arranged-project1-show-1798620000.json
```

Outside of a TDL project add the address that the bridge printed: `--url http://192.168.1.100:9876/mcp`. In a project `mutations = true` is needed for `--apply`.

- **What it does.** Data runs from left to right, chains are straight, parallel branches stand in line, a loop has as few wires back as possible. What an operator only names in
  a parameter stands near it. Annotations go around what stood in them, docked operators stay beside their host, and components hang under each other as before.
- **What it says.** `before` and `after` count wires that cross (`crossings`), run over a strange operator (`covered`) or lead back (`backward`), operators that cover each other
  (`overlaps`), the mean length of wires and references, the share of wires that run `level`, the `size`, and how much of the area is `filled`.
- **In order already.** A network that would not become clearly better stays as it is (`in_order`). People often know better what belongs together.
- **Way back.** `--apply` first writes a file with all old places, and `restore` in the answer names the command. What somebody moved since then stays, and `kept` lists it.
- **What it leaves alone.** Components that are private or follow a master are not entered (`not_entered`). A network in which an expression or a script reads the places of
  operators, or an OP Execute DAT waits for such changes, could behave differently afterwards, so it is only reported (`left_alone`); `--force` arranges it all the same. What a
  script puts together at run time cannot be seen.
- A second run changes nothing. Where nothing else decides, names do, so another name can move an operator.

## Synchronization

1. `tdl plan --out change.json` compares the last confirmed state, the program and the host per field.
2. A field changed only by a person is kept as an override. A field changed on both sides is a conflict
   with an address such as `main/scale1#par.gain`: `tdl sync resolve ADDRESS source|live|pin`.
3. `tdl send` does all of this in one step. `tdl apply change.json --expect-revision R` checks session, revision, object identity, ownership and
   approvals. The base advances only after a matching read-back.
4. A lost reply leaves the request `unknown` (exit 5). Run `tdl recover`. Nothing is sent again blindly.
5. If a request stopped partway (exit 5, E721), the message names the step. Correct the cause and look at a new `tdl plan`: it goes on with the operators that were made. New operators may still hold values that TouchDesigner
   gave them, such as a resolution, so check `overrides` in the plan for some that nobody set. `sync release` gives such a field back. Do not delete `base.json` to get past this: it is the only record of what is whose.

Restoring the program value removes an override. `sync pin` keeps a value through program changes. `sync
release` returns the field to the program. `sync write-back` edits the source literal when exactly one literal
produced the field, and recompiles to prove that nothing else changes. Changes that can reset state, delete or
replace operators need `--approve` with the token that `send` or `plan` prints.

**Approvals in advance.** `auto_approve = ["delete", "state"]` under `[policy]` gives the approvals `delete:...` and `state:...` without asking: what the program no longer has goes, controls included
that somebody moved or others read, and operators may start again. `plan` and `send`, also with `--dry-run`, list them under `approved_by_project`. Everything else is still asked for, one case at a time, and stops
the whole `send`: above all `load:`, which runs code. Ownership, conflicts and revisions are checked as before. The setting is there so that nobody writes a script that approves whatever is asked. It prevents
mistakes and is no security boundary: whoever can edit files, a coding agent for example, can edit `tdl.toml`. `tdl new` does not turn it on.

**What you delete by hand stays deleted.** `plan` and `send` name it each time, and `tdl verify` lists it under `deleted_by_hand` and fails, because the network is not the program then.
`tdl sync resolve ID source` and the next `send` make it again:

- A component comes back with everything in it. `tdl sync resolve ID live` for a part of it leaves that part out. A part alone cannot come back while the component around it is deleted.
- The wires, references, exports and parents that the deletion took from other operators come back too. Where you connected something
  else instead, or pinned the field, yours stays, and the plan says so.
- The operator is the one of the program: values that you had set on it by hand are gone. A wire that you had cut yourself before you deleted its source looks the same as one that the deletion cut, so it comes back.
- If the program changed the operator in the meantime, or something in the deleted component, `plan` asks: `source` makes it again, `live` leaves it deleted.

**After TouchDesigner or the project was opened again** all operators have new numbers, and `tdl` cannot know whether they are still the same ones. Writes stop with E712 until a person has looked and runs
`tdl sync adopt --confirm-session SESSION`; `tdl doctor` names the session.

- The marks in the project tell which operators belong to the program. Their identity, your edits and your overrides stay: what was changed in between shows up as a manual change.
- An operator that was replaced while the project was closed cannot be told from the one before. Within one session it can: look at it, then name it with `--replaced main/source1`.
- First contents of components count as somebody's from then on, see [What goes with a component](#language).

## Checking the result

`tdl check` says that the program compiles, a finished `tdl send` that TouchDesigner holds it, `tdl verify` that no operator reports an error. None of them says that the result is right.

- `verify` looks at the outputs of the program at two moments. An empty list of `errors` is not enough: look at `small_images` (an image without a source), `signals` (what stands still or is only zero) and `not_in_the_program`.
- `network_is_the_program` is true while values that a person changed are in effect. `tdl plan` lists them under `overrides`.
- An exception in a callback, such as `onCook` of a script operator, is an error of `verify`; `observe` lists it under `script_errors`, at the operator that runs the code and at the DAT that holds it.
  TouchDesigner keeps it at that DAT until the code changes or somebody clears it there, also if it came only once. That needs bridge 3.2.0; with an older one `verify` fails with `not_checked` as soon as the program holds Python.
- `tdl observe NAME --cook --samples 4` follows a signal from its source to the output. A short event can fall between two samples; look at what it caused.
- `tdl observe NAME --cook --preview look.jpg` shows at most 1280x720; larger images are scaled down. The size of the operator stands in the same answer.
- `tdl observe NAME --cook --preview look.jpg --frames 8 --every 0.5` shows motion. `--every` is the time from one request to the next, 1 second by default; if TouchDesigner needs longer, the pictures come later, and `frame` and `seconds` say when.
  Only the numbered files that it is going to write are removed first. After an error the finished ones stay, `pictures` names them, and the command fails.
- `tdl observe NAME --rate 5` divides the cooks of the operator by real time: `per_second`, `cooks`, `seconds`, `frames` and `frames_per_second`. It cooks nothing and takes no pictures, so it does not go with `--cook`, `--preview` or `--frames`.
  - `frames` is the counter of the timeline (`absTime.frame`). It also counts frames that TouchDesigner skipped under load, so `per_second` below `frames_per_second` can mean load or an operator that has nothing new to do.
  - An operator without a single cook is probably not asked for, because no window or viewer shows it, or nothing that it depends on changes. `note` says so; that is no sign of bad performance. A component counts only itself, so name the operator in it.
  - Both need bridge 3.4.0. With `--with` the values stay for the whole time, so `--settle` and the looks together may take 60 seconds.
- `tdl observe main/out --with main/stage#Shot=face --with main/stage#Chapter=2 --settle 1.0 --cook --preview look.jpg` looks at another camera or section without a change of the program.
  `--with` takes `OPERATOR#Name=VALUE`: the id or name of a component of this program, and its control as `tdl observe` shows it. It sets sliders, toggles (`true`, `false`), menus and texts that hold a plain value; not
  buttons, files, operators, code or a control that something drives. One wrong value refuses all. `tdl` waits `--settle` seconds (0.5, at most 30), looks, and the earlier values come back, also after an error.
  - Under `trial` stands what was set, `restored`, `changed_by_hand` and `not_restored`. What somebody changes meanwhile stays. If a value could not be restored, the command fails with E721 even if the look worked.
  - What built up meanwhile does not come back: feedback, counters, timers. It needs `mutations = true` and bridge 3.3.0. No plan, base or journal knows of it.
  - Any `plan`, `send`, `verify` or `layout` for the same root ends it at once, and then the look fails without a picture; run it again.
- Setting a value by hand tests what comes after it. Whether a click or a device reaches it, only the click or the device shows.
- Frames per second need normal playback at the real resolution with an open viewer or output; then `--rate` counts them. Cooks that `--cook` forces, and the times of single operators, do not tell them.
- Afterwards take back what you changed for a test: `tdl plan` should have no operations and no overrides that you do not know.

## REPL

`tdl repl` reads definitions, expressions and commands; `:help` lists them. Everything is compiled and simulated here. Only `:look OPERATOR...`
reads from TouchDesigner, without cooking anything; with `--offline` it is refused. A definition that fails to
compile leaves the previous version in place. `:attach` starts a simulated host in the same process, after
which `:preview` and `:apply` use the ordinary planner. `:undo` changes the draft, not the host. With input from a
file the REPL prints one JSON line per input and exits with 1 if any input failed.
