# Changelog

## Not released yet

### Changed

- **`tdl check` warns about operators that TouchDesigner refuses to make** (W327), such as `pitchCHOP`, and `tdl plan` stops (E702) if a new one is needed. Before, only the bridge said so, after all approvals. One that is in the network already may stay. `schema inspect` shows it as `can_be_created`. `schema learn` notes it with bridge 3.0.4; `2025.33230-windows` knows 23.
- Numbers of inputs that `tdl schema learn` got are kept also if no operator could be asked.
- `tdl schema audit` notices a whole number that differs only in its last digits.
- `tdl schema audit` names facts that a catalog lost on the way from its sources without a reason (`learning.sources.unexplained`). The shipped catalogs have none.
- Where TouchDesigner uses one name for several menu items, such as `bltaltec` of `:comb0oper`, all of their labels are shown.
- **`tdl schema learn` reaches more operators.** `2025.33230-windows` has answers about 446 operators, 32 more, and the numbers of inputs of all 646 that have a fixed one, 190 more. So a wrong number of wires is an error (E320) there for those too. Run `tdl lock` once.
  - Operators that TouchDesigner has and does not list, such as `pitchCHOP`, are made out of a Null. The numbers of inputs come without any operator. Both need **bridge 3.0.3**; with 3.0.2 everything goes on as before.
  - Cache, Trail, Texture 3D, POP to CHOP, POP to DAT and DMX Fixture need no approval any more: `active` turns no device on there.
  - The default `\t` of Convert DAT and Merge DAT is no longer left out as a path.
- **`2025.33230-windows` keeps the 1,445 parameters that TouchDesigner has and does not show**, with their menus, defaults and ranges. `tdl schema inspect addTOP parmcolorspace` shows one; `status` tells hidden, read-only and missing parameters apart, for every parameter. Programs cannot set them, suggestions do not name them, and no project has to be locked again.
- **The skill for coding agents is one file.** `LANGUAGE.md` and `REFERENCE.md` are gone: `tdl explain`, `tdl schema`, `tdl COMMAND --help` and docs/USAGE.md say what they said about `tdl`. `tdl new .` brings `SKILL.md` up to date and leaves the two old files in `.agents/skills/tdl` alone; delete them.
- `tdl explain` says more about `component`, `rec`, `module`, `use`, `define-syntax`, `external` and `with`, and for codes such as E510, E712 and E721 a `repair`.
- **`2025.33230-windows` is made from the files of that build now**, no longer from those of 2025.33550. `colormixPOP`, `delaunayPOP` and 25 parameters of other operators are gone, for example the transform of `pointfileinPOP`, because 2025.33230 does not have them; `cameraCOMP` has `quadreprojsop` instead of `quadreprojop`. Menus follow that build as well. The 354 operators were asked again, and 47 more answered, among them the camera, the light and the audio filters. A project with a `tdl.lock` for it needs `tdl lock`. One with a copy of the catalog, made by `tdl new --catalog`, keeps the old one until you replace the copy.
- **What a running TouchDesigner told counts more than the help**, in catalogs with answers such as `2025.33230-windows`. An item of a menu that only the help names is a warning now (W311), for example `:antialias "aa8high"`, where TouchDesigner has `"aa8"`. Defaults, ranges and groups of parameters follow the answers as well. Declared types and reviewed contracts stay.
- **Each menu is judged by itself.** Before, all menus of an operator that `tdl` does not create unasked stayed open. Now a wrong word is an error (E313) wherever TouchDesigner and the help list the same fixed items, for example `:fillmode` and `:cullface` of a Render TOP. Menus that may grow stay open.
- Answers of `tdl schema learn` have a new format, `tdl.learned/2`. Files of your own in the old one are refused: remove them and ask again.
- **A Feedback TOP without an input is an error** (E320) on `2025.33230` for Windows, and so is a GLSL TOP with more than 3; elsewhere they are warnings (W312). TouchDesigner refuses both. Give the feedback the image it starts with, `:inputs [start]`.
- `tdl schema audit`, `conflicts` and `learn` tell settled differences, `incomplete` knowledge and real conflicts (`unresolved`) apart, and list `added` parameters.
- **`tdl schema audit` counts operators that a TouchDesigner was asked about apart from the others**, under `facts`, and tells `known`, `inferred`, `incomplete`, `dynamic`, `conflicting`, `missing` and `not_applicable` apart. `schema inspect CLASS PARAM` shows the same under `states`. Pulses no longer count as missing defaults, nor components as missing numbers of inputs and outputs. In `schema counts` the types, defaults and ranges have these names too, in place of `unknown` and `from_the_help`.
- **All parameters of `2025.33230-windows` but one have a type**: 60 margins and text paddings of panels, for example `:marginl` of a Container COMP. The files of TouchDesigner use the type `ParLRBT` for them and never define it; TouchDesigner says that it is a number. A text there is an error now (E210). The other 14 are angles of operators that TouchDesigner was asked about now, 13 more than before, among them the FBX, glTF, USD and Actor COMP. `italic` of the Font SOP stays open, because that build cannot create one. `schema audit` names the reason for each type that is still open.
- **Masks and other menus without names are checked.** `:chanmask`, `:inputmask` and `:primtype` of a Fillet SOP keep a number as text, `"15"` for all four channels. TouchDesigner turns every word there into `"0"` without a message, so a word is an error now (E313), also the ones that the help names. A number above the last item, such as `:chanmask "16"`, is a warning (W311).
- 49 more menus and 220 more defaults of `2025.33230-windows` are kept that `tdl schema learn` threw away, such as `"2x"`, `"1"` to `"4"`, `"pointNormals"` and the pattern `"*"`. `:booleanop "aedge"` of a Boolean SOP warns: its item is `"aedge\t"` with a tab, and without it TouchDesigner takes `union`.
- `tdl schema learn` keeps the name of a menu item, its label or a text only if the help of that build has it or it was reviewed for such a parameter. Before, a name like `webcam1` could get into the answers, because it looks like a word of a developer.
- `schema audit`, `schema inspect` and the editor tell `filtered` from `dynamic`: what `tdl` left out because it may be private, and what differs from one operator to the next.
- A Constraint COMP takes no `:under`, and nothing hangs under it: TouchDesigner gives it no such connectors.
- **A catalog with answers is one finished file.** `tdl schema learn --write` and `tdl schema generate` put everything into `td-KEY.json`, and all other commands read only that, which makes them faster. The declarations without answers lie in `td-KEY.declared.json`. Commit all three files. A `.learned.json` that your project has from before is not used until it is part of the catalog: `tdl schema learn CLASS --write` with a class in it does that without asking, unless its format is the old one (see above). `tdl schema audit` says under `learning.sources` how a catalog and its sources stand.
- `tdl schema generate` refuses to replace a catalog that holds answers if the file of the answers is gone, writes all files or none, and counts what is in the catalog that it wrote.
- `tdl schema learn` keeps the known items of a menu when others may be private, instead of none. The menu stays open and counts as `filtered`.
- Rules that only matter for `tdl schema learn` moved from `contracts.json` to `learning.json`, and the format of `contracts.json` is `tdl.contracts/3`. A schema directory of your own needs both files from this version. The list of harmless words is gone: a text is kept if the help has it, or if an accepted answer has it for a parameter of the same name. That menus such as `:chanmask` hold numbers counts only for 2025.33230 on Windows, where it was seen.
- **How many inputs an operator takes stands in the catalog**, with who told it, and everything that checks wires asks one place. Before, the numbers came from three files. `ports.json` is read only by `tdl schema generate`, `learn` and `audit`, and `tdl.lock` pins the numbers with the catalog. A catalog of your own from before with answers is refused: run `tdl schema generate` again, which keeps the answers beside it. One without answers works, but says nothing about numbers of wires until you do that.
- **An In or Out operator that you write into a component is its connector.** Before, the compiler made a second one beside it, and your own stayed empty. So `:inputs` of a component takes `(none)` and one source twice where such operators stand in it.
- **An import takes apart components with any connectors**: inputs that nothing is connected to, outputs that nobody reads, one source at two inputs, gaps in the connect order, names of your own, and components that only pass something on. Before, the whole network in such a component stayed out of the source.
- **Connectors stand in the order of TouchDesigner**: equal places by name, `in2` before `in10`. Before, `in10` came first, so an import could mix up more than nine connectors, and a program had to give each its own `:connectorder`. Places such as 0.1 and 0.9 are different now.
- An operator that reads an Out operator in the same component gets its wire from there, no longer from the component around both.
- **Wires that you and the program change at the same time are a question (E510) more often**: `tdl` joins them input by input only if a TouchDesigner of this build and platform told how many inputs the operator has. With the catalogs of 2025.33550 nobody did; `tdl schema learn --write` asks.
- `simulation` is no longer `modeled` if several feedbacks in a row keep a value without a model from the outputs.
- `(port x 4294967296)` is an error (E320). Before, it was the first output.
- An empty input before a wire is a warning (W312) where an operator takes any number of wires: TouchDesigner closes such gaps, and `send` stopped halfway.
- `tdl plan --against` a document no longer plans to set the place of a connector that stands at the first place anyway.
- A program can fill a glTF Out COMP, a Shared Mem In COMP and a Shared Mem Out COMP. TouchDesigner keeps what is put into them.
- `tdl` says that a TDXN document has more inputs than it reads (E460) instead of calling the document wrong (E320).
- **`unresolved` lists only questions about your program.** Operators whose effects and state `tdl` does not know are counted by class in `unmodeled`, in `check`, `build` and `plan`. Before, each of them gave two lines in `unresolved`. Strict mode refuses both as before. An operator that runs code stays in `unresolved`.
- **The simulator no longer guesses.** It says `unsupported` for what stands in a component that is bypassed, locked or stopped, for a number outside of the range that TouchDesigner keeps, for a Box SOP with an input, for a Feedback TOP without `:top`, and for everything that a feedback or a lag takes over from a frame that was unsupported. Before, it went on with a number.
- `simulation` in `readiness` runs two ticks and is `partial` if some operator is needed by no output. Before, such a program was `modeled`.
- **Whether a parameter takes several operators follows from its type.** `:tops` of a GLSL Multi TOP takes a list now, and so does every parameter of a new operator with the type `ParTOPMulti`. Before, a list written by hand decided, and this one was missing. `:guide` of an Inverse Curve CHOP takes a list as well.
- **A list or a pattern is refused (E210) only where a parameter is known to take one operator**, such as `:top` of a Select TOP. Elsewhere it is a warning (W312), because neither the type nor the help tells it. `tdl schema show` writes `one (ref TOP)` for the first kind, and `tdl schema inspect` has `several` (`yes`, `no` or `open`) with `several_source`.
- `:hueoffset` of an HSV Adjust TOP no longer warns below 0: TouchDesigner takes -360 to 360.
- `outputs` in `contracts.json` is gone. Every operator that is no component has an output.
- **No adapter refuses a network that TouchDesigner takes.** Before, the numbers of inputs that the models of `tdl` use counted for every `td/*` operator. Now only TouchDesigner's own numbers count: in `2025.33230-windows` a Constant CHOP takes 0 to 2 wires, a Lag CHOP 1 or 2, and a Composite TOP any number, also none. What a model does not cover, the simulator calls unsupported.
- On `2025.33550`, where nobody counted, a wrong number of wires is a warning (W312) for all operators. Before, it was an error (E320) for those with an adapter. The same holds for a second output. With `strict = true` under `[policy]` it stops the build as before.
- For MIDI, OSC and Script operators, whose wires nobody counted, `tdl check` names every wire beyond the first as open.
- That the output of a component is only assumed (W312) is said where somebody wires it, no longer where a function takes the component as `COMP`.
- Adapter files have the format `tdl.adapters/3`, without `min_inputs`, `max_inputs` and `outputs`. One in the old format is refused: take the file of this version, or make it again with `tdl schema generate`.
- **`tdl.lock` changes only with facts that a program can depend on.** Better descriptions, labels, evidence, known defaults and new findings of an audit need no `tdl lock` any more. `tdl schema diff` lists every change that needs one (`catalog_changed`), also `page` and `help_style`, and in addition `filtered`. Changes of style, `dynamic` and `filtered` alone ask for no review.
- `migration_required` in the output of `tdl schema diff` is gone; it was an old name of `compatibility_review_required`. Two fields that nothing used are gone as well: `unit` of a parameter in a catalog, and `slice_fields` in an adapter file. Files that still have them load as before.
- A project with a catalog and an adapter file of its own needs a schema directory all the same, for the contracts. Every package of `tdl` has one.
- In the JSON of `tdl schema inspect`, a difference that TouchDesigner told is `{"about", "outcome", "text"}` and no longer only a text.
- Every project with a `tdl.lock` needs `tdl lock` once, because contracts, adapters and the catalog `2025.33230-windows` changed.
- The packages have the folder `agents` instead of `skills`.

### Fixed

- An import of a component in a loop of wires wrote a program that did not compile. The component is one operator of the source now, and the report says why.
- The preview of `tdl schema learn` is what `--write` makes. Before, an answer that changed a type which only answers define was shown as a conflict with the earlier answer. `type_changes` names such types now, because they hold for other operators as well.
- **`tdl sync resolve ID source` brings back all of what you deleted by hand.** A component returns with everything in it, not as an empty box, and the wires, references, exports and parents that the deletion took from other operators return with their source. What you connected otherwise stays.
- `plan` and `send` name what is still deleted each time. `tdl verify` lists it under `deleted_by_hand` and no longer says that the network is the program.
- `send` no longer ends with "there is no component ... for a note" after it worked, when a component was deleted or renamed by hand.
- 0.4 and 0.4000000059604645 are the same default of a parameter with single precision.
- `tdl schema learn --again` compares new answers with the declarations alone. Before, an earlier answer could confirm itself.
- A program that changes something in a deleted component asks about the component, and one that needs a deleted operator says how to get it back.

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
