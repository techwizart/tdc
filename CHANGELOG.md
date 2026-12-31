# Changelog

## Unreleased

- **Sorted networks are easier to read.** Operators with the same inputs and readers stay in one column. A control source that many operators read stands in front of them. The code of a shader or a callback stands below its operator, also if it is written elsewhere. A comment about the start and the end of a chain no longer makes wires run backwards. A component gets no note that only repeats its name. The next `tdl send` that adds or removes something sorts the network anew, except where you moved an operator by hand.

## 0.4.0, early preview (2026-12-31)

Networks in TouchDesigner are much easier to read, also those that nobody wrote in TDL. `tdl observe` shows other cameras, motion and the real update rate without a change of the program. Compared with 0.3.0.

### After the update

1. **Bridge 3.4.0** is needed for `tdl arrange`, for exceptions in callbacks and for the new options of `tdl observe`. An older one from 3.0.2 on goes on working otherwise, and `tdl` says what it lacks. Save, start TouchDesigner again, then `install.install()`. If you drag in the `.tox`, delete the old `/tdl_bridge` first.
2. **There is no way back to 0.3.0 for a project without a copy.** The first command that opens the request journal makes it smaller, and 0.3.0 refuses it as damaged. If you may want to go back, copy `.tdl/sessions` before. Do not use both versions in one project.
3. **The next `tdl send` that adds or removes something sorts the network anew**, except where you moved an operator by hand.
4. **`tdl new .`** brings the skill for coding agents up to date.

### New

- **A project can approve removals and restarts in advance**: `auto_approve = ["delete", "state"]` under `[policy]` in `tdl.toml`. `plan` and `send` list them under `approved_by_project`. Everything else is asked for as before, above all `load:`, which runs code. Off by default; it prevents mistakes and is no security boundary.
- **`tdl explain` without a word lists the whole language** by group, one line per word: forms, functions, options of a component, controls, and what a `td-expr` takes.
- **`tdl observe --preview` also shows large images**, scaled down into 1280x720, and says both sizes. Needs bridge 3.2.0.
- **`tdl observe NAME --preview look.jpg --frames 8 --every 0.5` takes several pictures**, up to 32, and says the frame of each. **`tdl observe NAME --rate 5` counts how often an operator really updates**, without cooking it. Both also work with `--with`. They need bridge 3.4.0.
- **`tdl observe --with main/stage#Shot=face` looks at the network while controls hold other values**, such as another camera, and the bridge gives the earlier ones back, also if `tdl` is gone. Several `--with` apply together, `--settle` is the time before the look. Needs bridge 3.3.0.
- **`tdl arrange /project1/thing -r` puts any network in TouchDesigner in order**, also one that was made by hand or by another tool. It needs no TDL source and takes nothing over: only places change, and `--restore` brings the old ones back. Without `--apply` it only tells how much better the network could be read; `--pictures DIR` shows it. Needs bridge 3.1.0.
- **Networks are laid out by a new engine.** Data runs from left to right, chains are straight, parallel branches stand in line, and large components are no longer one tall column. The next `tdl send` that adds or removes something sorts the network anew.
- **What you moved by hand stays.** `tdl send` leaves a network alone in which you moved an operator, and finds a free place for new ones. `tdl layout` sorts everything again.
- The DATs that TouchDesigner docks at a shader move with it.
- **`(direct x)` names an operator in another component without In and Out operators on the way.** It is `(ref x)` for what a component only consults, such as a shared bus: `:chops (direct score_bus)` gives one Select with a path such as `../../score/bus`. It stands only in parameters of operators.
- **New examples** with a README, pictures and a recommended order in `examples/`: a particle system that you can touch, a landscape made of sound, and a walk through edits by hand, updates and conflicts. Programs without TouchDesigner are in `examples/offline`, pieces to copy in `examples/fragments`.
- **A package for macOS** 11 and later, Apple Silicon and Intel. `sh install.sh` puts `tdl` into your home folder and the skill for coding agents where they find it, and updates both. Built on Linux and not yet tried on a Mac.

### Fixed

- **The request journal no longer grows without end.** It kept the complete plan and program of every request; 284 MB became 1 MB in one project, and commands that read it start seconds earlier. Old journals become smaller by themselves; an older `tdl` cannot read them afterwards.
- **Without a picture `tdl observe --preview` fails** and says why. Before, it reported success and left an older file at that path.
- **`tdl verify` and `observe` see exceptions in callbacks**, such as `onCook` of a Script CHOP. TouchDesigner notes them at the DAT with the code and not at the operator. Needs bridge 3.2.0; with an older one `verify` no longer reports success for a program with Python.
- E210 for a control that is given to a function says what to do instead: a macro, or a control of the component that is set with `with`.
- **`tdl layout` and `send` read all files of a project for the notes in the network editor.** Before, only the main file counted, and everything in a component got the title of the comment above it, such as "The music". Each network has the comments of the function, macro or component that it is written in now, and names where there are none. Empty lines are no longer needed between groups. The next sorting replaces the old notes.
- `tdl explain` gives the place of a component itself, and no longer that of the first operator in it.

### Please know

- Tried live with one setup: `tdl` on Linux, TouchDesigner 2025.33230 on Windows. **`tdl.exe` and the programs for macOS are built, but were never started there.** They are not signed for these systems by a known developer, so Windows and macOS may warn.
- **Whoever reaches the port of the bridge can run code on that computer**, and there is no password by default. Use it only in a network that you trust, see `docs/BRIDGE.md`.
- The language and the files may still change.

### Files

| File | For |
|---|---|
| `tdl-0.4.0-linux-x86_64.tar.gz` | any 64-bit Linux |
| `tdl-0.4.0-windows-x86_64.zip` | 64-bit Windows |
| `tdl-0.4.0-macos.tar.gz` | macOS 11 and later, Apple Silicon and Intel; begin with `INSTALL.txt` |
| `tdl-bridge-3.4.0.tox` | the bridge, to drag into TouchDesigner |
| `tdl-bridge-3.4.0.zip` | the same as Python files, for `install.install()`; also in the packages |
| `tdl-0.4.0-schemas.zip` | the declarations of TouchDesigner alone; also in the packages |
| `SHA256SUMS` | checksums |

Unpack a package, keep `schemas` beside `tdl`, and put the folder on your `PATH`. Then follow "Use it with TouchDesigner" in the README.

## 0.3.0, early preview (2026-12-29)

`tdl` knows much more about the operators of TouchDesigner 2025.33230 on Windows and finds more mistakes before anything is sent. What you deleted by hand comes back whole, and imports take more components apart. Compared with 0.2.0.

### After the update

1. **`tdl lock`** once in each project that has a `tdl.lock`.
2. **Bridge 3.0.4** is needed only for the new parts of `tdl schema learn`; 3.0.2 and 3.0.3 go on working. Save, start TouchDesigner again, then `install.install()`. If you drag in the `.tox`, delete the old `/tdl_bridge` first.
3. **`tdl new .`** brings the skill for coding agents up to date. It is one file now: delete `LANGUAGE.md` and `REFERENCE.md` in `.agents/skills/tdl`.
4. **Only if a project has schema files of its own:** the formats changed, and most old files are refused.
   - Take the files of this version, or run `tdl schema generate` again. A schema directory needs both `contracts.json` and `learning.json`.
   - Remove a `td-KEY.learned.json` in the old format and ask again with `tdl schema learn`. Commit `td-KEY.json`, `td-KEY.declared.json` and `td-KEY.learned.json` together.
   - A copy made by `tdl new --catalog` stays as it is until you replace it.

### Changed: please read

- **An In or Out operator that you write into a component is its connector.** Before, the compiler made a second one beside it, and yours stayed empty.
- **Connectors stand in the order of TouchDesigner**: equal places by name, `in2` before `in10`. Before, `in10` came first.
- **Numbers of wires come from TouchDesigner alone.** On `2025.33230-windows` a wrong number is an error (E320), also for a Feedback TOP without an input. On `2025.33550`, where nobody counted, it is a warning (W312).
- **Menus are checked more closely** on `2025.33230-windows`. A wrong word is an error (E313) in more menus, also in those that hold numbers, such as `:chanmask "15"`. An item that only the help names is a warning (W311), for example `:antialias "aa8high"` in place of `"aa8"`.
- **`2025.33230-windows` is made from the files of that build.** `colormixPOP`, `delaunayPOP` and 25 parameters are gone, because that build does not have them, and `quadreprojop` of the Camera COMP is `quadreprojsop`.
- **`tdl check` warns about operators that TouchDesigner refuses to make** (W327), such as `pitchCHOP`, and `tdl plan` stops (E702) if a new one is needed. One that is in the network already may stay.
- Wires that you and the program change at the same time are a question (E510) more often: they are joined input by input only where a TouchDesigner of this build and platform counted the inputs.
- A list or a pattern is an error (E210) only where a parameter is known to take one operator, and a warning (W312) elsewhere.
- **The simulator no longer guesses.** It says `unsupported` where it has no model, for example in a bypassed component or for a Feedback TOP without `:top`.
- For scripts that read the JSON: `unresolved` lists only questions about your program, and operators without a model are counted in `unmodeled`. `migration_required` of `schema diff` is `compatibility_review_required`. `schema audit`, `counts` and `inspect` have new names for how well something is known, see `docs/USAGE.md`.

### New

- **`tdl schema learn` reaches more operators.** `2025.33230-windows` has answers about 446, and the numbers of inputs of 646. Operators that TouchDesigner has and does not list are asked too.
- `tdl schema inspect` also shows the 1,445 parameters that TouchDesigner has and hides, and whether an operator can be made (`can_be_created`).
- **An import takes apart components with any connectors**, also with unused, doubled or named ones. Before, the whole network in such a component stayed out of the source.
- A program can fill a glTF Out, a Shared Mem In and a Shared Mem Out COMP. `:tops` of a GLSL Multi TOP and similar parameters take a list.
- `tdl explain` says more about words of the language and names a `repair` for codes such as E510.
- `tdl schema audit` tells settled, open and contradicted facts apart, and names facts that got lost.
- `tdl.lock` changes only with facts that a program can depend on, no longer with better descriptions.

### Fixed

- **`tdl sync resolve ID source` brings back all of what you deleted by hand**: a component with everything in it, and the wires, references and exports that the deletion took from others. `plan`, `send` and `verify` name what is still deleted.
- An import of a component in a loop of wires wrote a program that did not compile.
- An operator that reads an Out operator in the same component gets its wire from there, not from the component around both.
- An empty input before a wire, which TouchDesigner closes, is a warning (W312). Before, `send` stopped halfway.
- `send` no longer ends with "there is no component ... for a note" after it worked.
- `(port x 4294967296)` is an error. Before, it was the first output.
- `tdl schema learn` keeps 49 more menus and 220 more defaults that it threw away, compares numbers with the precision of their parameter, never takes an earlier answer as evidence, and keeps what it got when some operators fail.
- `tdl schema learn` keeps a text only if the help or a review knows it. Before, a name such as `webcam1` could get into the answers.

### Please know

- Tried live with one setup: `tdl` on Linux, TouchDesigner 2025.33230 on Windows. **`tdl.exe` is built, but was never started on Windows.** It is not signed, so Windows may warn. macOS was not tried.
- **Whoever reaches the port of the bridge can run code on that computer**, and there is no password by default. Use it only in a network that you trust, see `docs/BRIDGE.md`.
- The language and the files may still change.

### Files

| File | For |
|---|---|
| `tdl-0.3.0-linux-x86_64.tar.gz` | any 64-bit Linux |
| `tdl-0.3.0-windows-x86_64.zip` | 64-bit Windows |
| `tdl-bridge-3.0.4.tox` | the bridge, to drag into TouchDesigner |
| `tdl-bridge-3.0.4.zip` | the same as Python files, for `install.install()`; also in both packages |
| `tdl-0.3.0-schemas.zip` | the declarations of TouchDesigner alone; also in both packages |
| `SHA256SUMS` | checksums |

Unpack a package, keep `schemas` beside `tdl`, and put the folder on your `PATH`. Then follow "Use it with TouchDesigner" in the README.

## 0.2.0, early preview (2026-12-26)

Every TouchDesigner operator can be used, networks that you built by hand can be taken over, and `tdl` is much more careful with your work.
Compared with 0.1.0-alpha.4.

### After the update

1. **Bridge.** 0.2.0 needs bridge 3.0.2, and an older one is refused. Save, start TouchDesigner again, then install the new bridge (README, "Use it with TouchDesigner"). If you drag in the `.tox`, delete the old `/tdl_bridge` first.
2. **Each project.** `tdl` does not read the confirmed state of older versions:
   - Delete `.tdl/sessions/TARGET/base.json`.
   - `tdl plan --adopt '*'` lists where the network differs from the program, also what you changed by hand. Bring what should stay into the program, because sending replaces it.
   - `tdl send --adopt '*'` with the approvals that it names. No operator is made again.
3. `tdl lock`, if the project has a `tdl.lock`. For plugins and `.tox` files delete `custom-operators.json` and run `tdl schema learn` again.
4. `tdl new .` brings the skill for coding agents up to date. Your files stay as they are.

### Changed: please read

- **A value that you delete from the program goes back to its default in TouchDesigner.** Before, it stayed. What you changed by hand stays; `tdl plan` names each value.
- **`extern` is gone.** Code is the content of an ordinary DAT: `:content (asset "shaders/shade.frag")`, and the operator names that DAT. [How to rewrite it](https://github.com/techwizart/tdc/blob/f1ac4cd/docs/USAGE.md#language), under "`extern` is gone".
- **A component is deleted only if nothing in it can be yours.** After a project was opened again this includes what TouchDesigner put there first, such as the torus of a Geometry COMP: delete it by hand, then send again.
- `tdl.lock` has to be complete for every target that it names.
- `tdl sync adopt --existing` and `install.adopt` are gone; use `tdl send --adopt NAME`. `tools/schema/from_install.py` is gone; use `tdl schema generate`.

### New

- **All operators** of the catalog work, also those that `tdl` knows little about: any output, more than 254 inputs, texts and tables with `:content`, 3D and panel parents with `:under`, loops through Feedback CHOP and POP.
- **Take over what you built by hand:** `tdl snapshot --adopt`, `tdl import`, `tdl send --adopt NAME`. Only the mark of ownership is new; values, wires and places stay.
- **Reusable components:** a function can return a component, `with` gives each one its own values and drivers. Also sequences, Python parameters, menu labels, and clones with values of their own.
- **Work beside each other:** operators that people put between those of the program stay, and loops through them are found.
- **Python expressions** with declared inputs, `(opaque :expression "..." :reads {...})`; **channel exports**, `(export (channel lfo "tx"))`; **pulses**, pressed by `tdl pulse` and never twice.
- **Data files:** `(asset-data "data/lamps.json")`. **Comments and colors** of operators, texts of annotations, keyframes.
- **Other TouchDesigner builds:** `tdl schema generate --install DIR` makes the declarations from the files of an installation. `tdl schema learn` asks your running TouchDesigner for defaults, limits and menus.
- Declarations for 2025.33230 on Windows, with answers from a real one: `catalog = "2025.33230-windows"`.
- `tdl explain WORD` explains words of the language, such as `component` or `:under`.
- The skill for coding agents has three files; the agent reads the second and third only when it needs them.

### Fixed

- After a request that stopped in the middle, first values of TouchDesigner, such as the 1280x720 of a Render TOP, no longer count as your edits.
- An operator that you deleted and made again inside a component counts as yours, also after the project was opened again.
- References to operators elsewhere in the project, `(external "/project1/other" TOP)`, and paths with `.`, `..` and `//` are read as TouchDesigner reads them.
- Many fewer wrong warnings about menus, inputs and loops.

### Faster

- With 5,000 operators an import takes about 1 second instead of 129, and planning a large deletion 2 instead of 50.

### Please know

- Tried live with one setup: `tdl` on Linux, TouchDesigner 2025.33230 on Windows. **`tdl.exe` is built, but was never started on Windows.** It is not signed, so Windows may warn. macOS was not tried.
- **Whoever reaches the port of the bridge can run code on that computer**, and there is no password by default. Use it only in a network that you trust, see `docs/BRIDGE.md`.
- Descriptions of operators come from TouchDesigner's own help and are not in the packages. `tdl schema generate` makes them from your installation.
- The language and the files may still change.

### Files

| File | For |
|---|---|
| `tdl-0.2.0-linux-x86_64.tar.gz` | any 64-bit Linux |
| `tdl-0.2.0-windows-x86_64.zip` | 64-bit Windows |
| `tdl-bridge-3.0.2.tox` | the bridge, to drag into TouchDesigner |
| `tdl-bridge-3.0.2.zip` | the same as Python files, for `install.install()`; also in both packages |
| `tdl-0.2.0-schemas.zip` | the declarations of TouchDesigner alone; also in both packages |
| `SHA256SUMS` | checksums |

Unpack a package, keep `schemas` beside `tdl`, and put the folder on your `PATH`. Then follow "Use it with TouchDesigner" in the README.

## Before

0.1.0-alpha.1 to alpha.4: see the [releases](https://github.com/techwizart/tdc/releases).
