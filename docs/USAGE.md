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

`tdl explain E410` prints the meaning of a code.

### Readiness

Exit code 0 of `check` and `build` means that the program compiles. It says nothing about TouchDesigner. `check`, `build` and `plan`
print a `readiness` object with separate answers, and `unresolved` with every open fact.

| Field | Values |
|---|---|
| `typecheck` | `passed`; a type error ends the command instead |
| `lowering` | `complete`: every operation has a native form. `blocked`: see `diagnostics` |
| `structural_validation` | `passed`: a contract covers every operator. `partial`: some ports, families or dependencies are not described. `failed`: a known contract is violated |
| `simulation` | One tick of the CPU model: `modeled`, `partial`, `unsupported` |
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
| `tdl schema show mathCHOP nullTOP ... [--all]` | Parameters, menus and inputs of several classes, short and as text |
| `tdl schema inspect mathCHOP [gain]` | Class or parameter with evidence. `counts`, `diff A B`, `import RAW --out FILE` |
| `tdl new DIR [URL]` | A project directory with a first program, instructions for agents and their skill. In an existing project it brings the skill up to date |
| `tdl schema find WORD [FAMILY]` | Classes by a part of their name, or by a parameter |
| `tdl schema learn [CLASS...] [--list]` | Ask the running TouchDesigner for custom operators (plugins) and save them in `custom-operators.json` |
| `tdl check [FILE]` | Types, effects, cycles, unresolved knowledge |
| `tdl build [FILE] [--emit native\|shape\|logical\|anf\|tdxn\|tdxn-json\|origins] [--out PATH]` | Compile. Never connects |
| `tdl explain main/body --field sizey` | Where a field came from. `--at FILE:LINE:COLUMN` answers the reverse question |
| `tdl sim [FILE] --inputs in.json --frames 60 --fps 60 [--demand OUT]` | CPU reference model |
| `tdl snapshot --out live.json` | Read the managed root |
| `tdl import live.json --out imported/ [--replace]` | Low-level source and overlay from a snapshot or TDXN. Existing files stay unless `--replace` is given |
| `tdl plan [FILE] [--against SNAPSHOT] --out change.json` | Difference as operations with preconditions |
| `tdl apply change.json --expect-revision R [--request-id ID]` | Send at most once, read back, confirm |
| `tdl send [--dry-run] [--approve A]...` | `plan`, `apply` and `layout` in one step. If an approval or a decision is missing it sends nothing and names the command to go on |
| `tdl verify [OUTPUT...]` | Ask TouchDesigner about every operator: errors, warnings, lines of shaders that do not compile, images without a source, what moves and what stands still |
| `tdl doctor` | Read-only report about connection, root and permissions; every check names its repair |
| `tdl observe NAME... [--cook] [--samples N]` | Values, errors and cook time of up to 16 operators. `--cook` cooks them first. `tdl observe .` or a box shows where its controls stand now |
| `tdl observe NAME --cook --preview look.jpg` | Picture of one image operator, up to 1280x720 |
| `tdl layout [--dry-run]` | Sort the network and write notes from the comments; `send` does it when operators or wires changed |
| `tdl status`, `tdl recover [--dismiss ID --reason TEXT]` | Requests and unknown outcomes. Neither sends writes |
| `tdl sync pull [--dry-run]`, `resolve`, `pin`, `release`, `write-back`, `adopt` | Manual changes |
| `tdl lock` | Record compiler and catalog fingerprints in `tdl.lock` |
| `tdl test --suite regression` | Cases in `tests/suites/NAME.json` |
| `tdl repl [--offline]` | Interactive session. `:look clock l1/femur` reads operators in TouchDesigner |
| `tdl lsp` | Language server for editors. Neovim: [editors/nvim](../editors/nvim/README.md) |
| `tdl mock init\|serve\|edit\|substitute\|restart\|fault\|show` | Simulated host |

`--catalog` takes a key such as `2025.33550-macos-arm64` or a file; `tdl schema list` shows the keys. `tdl schema diff` takes keys too.

Global options: `--schemas DIR`, `--project DIR`, `--target NAME`, `--patch NAME`, `--catalog FILE`, `--adapters FILE`.
A second catalog is loaded as data; Rust is not rebuilt.

`tdl cook analyze|simulate|explain|compare|coverage` predicts offline which operators cook and why ([COOK.md](COOK.md)).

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
# catalog = "2025.33550-macos-arm64"           # key or file; default: schemas/default.json (Windows)
# adapters = "stage-a"

[target.stage.host]
profile = "simulated"                          # or "embody", or a profile file
command = ["tdl", "mock", "serve"]             # or: url = "http://127.0.0.1:9000/mcp"
token_env = "TDL_TOKEN"                        # name of a variable, never the token itself
timeout_ms = 10000

[policy]
level = "native"                               # native | references | declared
strict = false                                 # unknown contracts become errors
[[policy.assets]]
path = "assets/shaders/grade.frag"

[budget]
depth = 128
nodes = 100000
steps = 1000000
```

Commit `tdl.toml`, `tdl.lock`, sources, assets and `overrides/`. Do not commit `.tdl/`: it holds builds,
snapshots, the request journal and the confirmed base.

## Language

One module per file, UTF-8, `;` comments. The specification tables in section 3.3 apply. Additions:

| Form | Meaning |
|---|---|
| `(def name [T] e)`, `(deftype N T)` | Constant and type alias |
| `(rec [[a TOP] e ...] body)` | Operators that refer to each other. Every cycle needs a certified delay |
| `(iterate [x init ...] :max N :while c body)` | Bounded loop inside one tick. Simulated; no native lowering (E451) |
| `(external "name" td/CLASS [:reads :none])` | Existing operator outside the program. Never written. `:reads :none` declares that it reads nothing from this program; without it strict mode refuses, because a cycle cannot be excluded |
| `(ref op)`, `(port op i)`, `(none)` | Reference, output connector, empty input slot |
| `(param (ref op) :Name)`, `(channel chop i)`, `(bind ...)` | Typed parameter and channel references |
| `(separate-ports xs)` | Export strategy for a list output |
| `(keep-observed)`, `(reset-to-default)`, `(pulse)` | Parameter states. Plans list pulses and never send them |
| `(clone "key" e)` | Deliberate duplication of a stateful expression inside a macro |
| `(assert c "message" e)` | Static check |
| `map filter fold zip range sort-by concat` | Finite static collections. Functions are named or `(fn [x] ...)` |
| `op-class op-family op-id class-family class-params` | Read-only reflection |

**Numbered parameters.** The catalog lists the first block of a list, such as `const0name` and `const0value`. Write further ones the same way:
`:const1name "b" :const1value 2.0`. The number of blocks follows from the program; the list itself (`:const`) cannot be set. Blocks that leave the
program are removed, blocks that a person added stay.

`td/CLASS` reserves `:id :inputs :pars :after :resource`. Write a parameter with such a name as
`:pars {:id "1"}`. Operator classes and parameter names are exactly those of the catalog.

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

Components may contain components. Moving an operator into or out of a component makes a new operator. TDXN export does not cover components
(E460). Rename a component in the program, not in TouchDesigner.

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
Ordinary arithmetic outside a `td-expr` does not take them.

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

Not possible: Sequence and Python parameters. Add those by hand on a page of your own; `tdl` keeps them.

**On the project component.** Written directly as the content of the patch, `component` means the component of the whole project, the `root` of
`tdl.toml`. It adds no box and moves no operator:

```lisp
(defpatch main []
  (component [speed (slider 0.5 0.0 2.0)]
    (let [wave (td/lfoCHOP :id "wave" :frequency speed)]
      (outputs :wave wave))))
```

A parameter of the same name and kind that somebody made there by hand is taken over with its value; one of another kind is refused before anything
changes. Taking all controls away again needs `--approve delete:main/@`.

The program owns the list: which controls there are, their order, start value, range and choices. **The position belongs to you.** It is never compared,
never a conflict and never overwritten; only a control that still rests at its start value follows a new start value. Renaming a control or changing
its kind makes a new one. The source does not hold the positions, so a copy made from it starts at the start values; `tdl observe .` shows where they stand now. A parameter that you add by
hand is kept.

**Custom operators.** `tdl schema learn` asks the running TouchDesigner for all plugins that are installed there, and writes their parameters, menus,
defaults and inputs to `custom-operators.json` beside `tdl.toml`. From then on `(td/theirCHOP :id "x" :inputs [a] :Theirparam 1.0)` works like a
built-in operator, with checks and suggestions. The file belongs to the project; commit it. Run the command again after an update of a plugin or of
TouchDesigner. The bridge learns from a throw-away operator that does not cook. The plugin has to be installed wherever the project runs. Whether a
plugin remembers something is unknown, so changes of its parameters ask for an approval. A `.tox` is no operator class: put it into the component
by hand and read it with `external`.

**Shaders and scripts.** Code stays in a file of the project. `extern` declares it, and the declared name is then used like a function. The compiler makes the
operator and the Text DAT with the code:

```lisp
(module coded)

(extern shade :kind :glsl-pixel :operator :glslTOP :asset "shaders/shade.frag"
  :inputs [TOP] :outputs [TOP] :uniforms {:uTime F32 :uAmount F32 :uTint (Vec 3 F32)}
  :alpha :opaque :color-space :linear :resolution :input0 :reason "calculated per pixel")

(defpatch main []
  (component [amount (slider 0.5 0.0 1.0) tint (color 1.0 0.5 0.2)]
    (let [size (td/constantTOP :id "size" :outputresolution "custom" :resolutionw 1280 :resolutionh 720)
          one (td/constantCHOP :id "one" :const0name "t" :const0value 1.0)
          clock (td/speedCHOP :id "clock" :inputs [one])
          image (shade size :id "image" :uTime (channel clock 0) :uAmount amount
                       :uTint [(get tint :r) (get tint :g) (get tint :b)])]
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

- The declaration and the code must agree: every uniform of the file is declared with its type and gets a value at the call. A uniform is `F32`, `Int` or `(Vec 2 F32)` to
  `(Vec 4 F32)` and takes a number, a signal, a control or a `td-expr`. A GLSL TOP takes up to 32 of them here, and at most 3 inputs.
- The first input decides the size of the image.
- `tdl verify` shows the errors of the shader compiler of TouchDesigner with file and line. After a change the first image is black for a moment.
- `:reason` says why code is needed. `:alpha`, `:color-space` and `:resolution` state what the shader assumes; `tdl` records them and does not check them.
- Other kinds: `:glsl-compute` (needs `:dispatch`), `:glsl-material` (without uniforms so far), `:python-callback` for Script operators (needs `:entry`, such as `"onCook"`).
  They compile, but have not been tried in TouchDesigner. `:python-events` is checked only and cannot be sent yet.
- One Python expression for a parameter: `(py-expr F32 :source (asset "py/value.py") :reads [(ref op)] :reason "...")`. The file holds exactly one expression.

**Macros.** `define-syntax` with `syntax-rules`: literals, `_`, nested `...`. Names introduced by a template never
capture names of the caller. A template that repeats a stateful argument is rejected (E122); bind it with `let`.

**State.** `(state s T :init e :clock :frame :key "k")`, `(prev s)`, `(next s e)`. All `prev` reads see the start
of the tick and all `next` writes commit together.

## Policy

Without a `[policy]` section nothing is restricted (`level = "open"`): any operator, expression and file of the project. The levels below limit
a project on purpose.

`native` allows operators and constants. `references` adds typed expressions generated from `td-expr` and
binds. `declared` adds files listed in the manifest. A denied construct gives E610. `tdl` never substitutes
Python or GLSL for a missing native operator, and it never runs project code. A constant string that starts
with `=` or `~` is refused, because TDXN would read it as an expression or a bind.

## Optimization

`tdl build --opt-level O1`, or `[optimization] level = "O1"` in `tdl.toml`. The default O0 is the reference. `tdl build --emit optimization`
prints what was done and why other values stayed. Changing the level of an existing network is a change like any other: `tdl plan` shows it and asks for an approval. Rules and guarantees: [OPTIMIZER.md](OPTIMIZER.md).

## Synchronization

1. `tdl plan --out change.json` compares the last confirmed state, the program and the host per field.
2. A field changed only by a person is kept as an override. A field changed on both sides is a conflict
   with an address such as `main/scale1#par.gain`: `tdl sync resolve ADDRESS source|live|pin`.
3. `tdl send` does all of this in one step. `tdl apply change.json --expect-revision R` checks session, revision, object identity, ownership and
   approvals. The base advances only after a matching read-back.
4. A lost reply leaves the request `unknown` (exit 5). Run `tdl recover`. Nothing is sent again blindly.

Restoring the program value removes an override. `sync pin` keeps a value through program changes. `sync
release` returns the field to the program. `sync write-back` edits the source literal when exactly one literal
produced the field, and recompiles to prove that nothing else changes. Changes that can reset state, delete or
replace operators need `--approve` with the token that `send` or `plan` prints. After a host restart every handle is
new, so writes stop with E712 until a person runs `tdl sync adopt --confirm-session SESSION`. If an operator was replaced within one
session, inspect it and name it: `tdl sync adopt --confirm-session SESSION --replaced main/source1`. Replacements that happen together
with a host restart cannot be told apart from the restart.

## REPL

`tdl repl` reads definitions, expressions and commands; `:help` lists them. Everything is compiled and simulated here. Only `:look OPERATOR...`
reads from TouchDesigner, without cooking anything; with `--offline` it is refused. A definition that fails to
compile leaves the previous version in place. `:attach` starts a simulated host in the same process, after
which `:preview` and `:apply` use the ordinary planner. `:undo` changes the draft, not the host. With input from a
file the REPL prints one JSON line per input and exits with 1 if any input failed.
