# Architecture

A Cargo workspace. Each crate depends only on crates above it in this list. Clocks and transports
appear only in `tdc-sync`, `tdc-simulator` and `tdc-cli`. Below them only two small loaders read files: catalogs (`tdc-schema`) and
declared assets (`tdc-backend`).

| Crate | Modules |
|---|---|
| `tdc-syntax` | `syntax` lossless tree and spans, `expand` modules and hygienic macros, `diag` diagnostics |
| `tdc-schema` | `schema` catalogs and adapter contracts, `canon` canonical JSON and hashes |
| `tdc-types` | `types` typed program, `scalar` arithmetic |
| `tdc-ir` | `ir` A-normal form, `graph` native graph and origins, `validate` cycles and effects, `contracts` foreign-code facts, `kernel` verified decisions |
| `tdc-backend` | `lower` native lowering and policy, `snapshot` observed network, `tdxn` documents |
| `tdc-optimizer` | passes of level O1 and their report ([OPTIMIZER.md](OPTIMIZER.md)) |
| `tdc-cook` | offline model of cooking: contracts, dependencies, scheduling, reports. Reads native graphs and changes nothing ([COOK.md](COOK.md)) |
| `tdc-compiler` | `check` type checking; `elab` elaboration; `builtins`, `native`, `component`, `controls`, `foreign` both for one subject each; `compiler` pipeline |
| `tdc-sync` | `plan`, `sync` merge, `import`, `writeback`, `journal`, `client`, `mcp` transports |
| `tdc-simulator` | `sim` CPU reference model, `mock` simulated host |
| `tdc-cli` | `project`, `repl`, `lsp`, the `tdl` binary with one module of `command` for each group of commands, and the `tdl` library that re-exports every module under one path |

Other directories: `schemas/` data for the compiler (catalog, `adapters/`, `tdxn/`), `stdlib/` library written in tdl, `bridge/`
the host side in Python, `tests/` integration tests (built as targets of `tdc-cli`), `verification/` and `scripts/` proof
and check tooling, `tools/` offline schema extraction.

`crates/tdc-ir/src/kernel/` holds the decisions that the proofs cover: field merge, edit generation, temporal ranks, write authorization,
journal steps, slice validation, numeric identities and the removal of unneeded values. The product calls these functions; there is no second copy. See
[VERIFICATION.md](VERIFICATION.md) for what is and is not proved.

## Where to change what

Paths leave out `crates/` and `src/`. Where a module has a directory of the same name, the file holds its types and entry points.

| Subject | Module |
|---|---|
| Syntax; modules and macros | `tdc-syntax/syntax.rs`; `tdc-syntax/expand.rs`, `expand/rules.rs` |
| A form of the language | `SPECIAL` in `tdc-syntax/expand.rs`, `tdc-compiler/check/forms.rs`, `elab/forms.rs` |
| A built-in function | its row in `tdc-compiler/builtins.rs`, typing and evaluation side by side in `builtins/` |
| Operators and their parameters | `tdc-compiler/native.rs`, `native/parameter.rs` |
| Components; controls | `tdc-compiler/component.rs`; `controls.rs`, and `bridge/panel.py` |
| Foreign code: declaration; expressions; reading, policy | `tdc-compiler/foreign.rs`; `foreign/expression.rs`; `tdc-backend/lower/source.rs`, `lower/policy.rs` |
| Native form of a value; borders of components | `tdc-backend/lower/values.rs`, `lower/operators.rs`; `lower/borders.rs` |
| Facts about operators | `schemas/`, read by `tdc-schema/schema.rs`, `schema/adapters.rs`, `resolve/contracts.rs` |
| Checks of a program; of a graph | `tdc-ir/validate.rs`, `validate/`; `graph/check.rs` |
| TDXN: writing; reading; strict checks | `tdc-backend/tdxn.rs`; `tdxn/read.rs`; `tdxn/strict.rs` |
| Merge with manual edits | `tdc-sync/sync/merge.rs`, one field in `sync/fields.rs`, the confirmed state in `sync/base.rs` |
| Steps of a plan; approvals; deletions; lost state | `tdc-sync/plan/build.rs`; `plan/approvals.rs`; `plan/removal.rs`; `plan/state.rs` |
| Requests, recovery; transport | `tdc-sync/client/request.rs`, `client/authorize.rs`; `mcp.rs`, `mcp/http.rs` |
| Import: from the network; to source text; the trial | `tdc-sync/import/read.rs`; `import/print.rs`; `import/rehearse.rs` |
| A command; its options | the module of its subject in `tdc-cli/command/`; there or in `command/args.rs` |
| Editor | `tdc-cli/lsp/requests.rs`, `lsp/suggest.rs` |
| Bridge: checks before a write; the checked plan; the write; operators | `bridge/feasible.py`; `PreparedPlan` in `bridge/form.py`; `bridge/execute.py`; `bridge/reading.py`, `bridge/writing.py` |
| A decision that is proved | `tdc-ir/kernel/`, with `verification/`; `kernel/own.rs` has a twin in `bridge/rules.py` |

## Data, not code

Rust names generic operations such as `scale`, `clamp` or `frame-delay`. It contains no operator name, catalog size or platform, and a
test enforces this. Files are read at run time, so a new catalog or a renamed operator needs no build.

- `schemas/default.json` selects the default catalog and adapter file. `tdl` looks for the directory in `--schemas`, `TDL_SCHEMAS`,
  then `schemas/` above the project and above the program.
- `schemas/td-KEY.json` is generated by `tools/schema/generate.sh` from a vendor bundle. The key is build and platform. Windows is the
  primary target; the macOS catalog is kept as a regression fixture. Its entries are declarations and hints.
  A hint never rejects a program. Port counts and defaults of the catalog are unknown and stay unknown.
- `schemas/adapters/stage-a.json` holds what the compiler assumes beyond the catalog: ports, effects, delays, the operator and
  parameters behind each generic operation, simulator models, foreign-code kinds, and the rules that recognize user code. A file
  without code rules is refused. Each entry
  names its evidence. Capability levels: `known_schema`, `structural_rules`, `modeled_semantics`. "Modeled" refers to this
  repository's simulator, never to an observation of TouchDesigner.
- `schemas/contracts.json` corrects references whose declaration is wider or narrower than TouchDesigner, only for the builds that it names.
  Each correction has a source and is `confirmed` (the list is complete) or `inferred` (what only the declaration allows is a warning). The catalog
  keeps the declaration. `Target::reference`, `kind` and `fit` in `tdc-schema/src/resolve.rs` join both; the type checker, lowering, import, TDXN,
  the editor and the reports ask there. The file is not part of the target fingerprint: it decides which programs are accepted, never what an accepted
  program becomes. Lock files and confirmed networks stay valid.
  The same file says which references take several operators (`several`), what a value has to agree with (`settings`: a range, an order of two
  values, a mode or a companion in another parameter, or the names of the channels in another operator), how channels get their names (`names`) and which operators keep nothing between two cooks (`stateless`).
  `validate::settings` applies them to the whole program. It says something only about values that the program fixes; a `confirmed` row gives errors, an
  `inferred` one warnings, and a missing companion is always a warning, because a person may have set it. What only TouchDesigner can tell is a note
  (`Logical::notes`, `runtime_facts` in the output), apart from `unresolved`, which lists gaps in the contracts. These are contracts for single parameters, not a language of rules.
- `schemas/adapters/hosts/*.json` describes servers. The Embody profile follows the pinned source revision named in the file. Mutations need capabilities that only the simulated host declares.

## Decisions

| Topic | Decision | Reason |
|---|---|---|
| Fractional numbers | Every F32 operation rounds to F32. The linear part of one arithmetic operator rounds once, as measured; literals take the expected type | Section 4.1 asks for a fixed rounding point |
| Tick loops | `iterate` with a static bound is simulated and has no native lowering (E451) | No confirmed target strategy |
| Signals on parameters | CHOP export in `native`, an expression in `references`; TDXN cannot carry an export (E460) | TDXN 2.2 has no export form |
| Strings with a leading `=` or `~` | Refused with E610 | TDXN reads them as code |
| Trailing empty inputs | Equal to absent inputs | Hosts do not report them |
| Numbers in comparisons | Compared as canonical JSON, so 2 equals 2.0 | A type change in transport is not an edit |
| Variadic inputs | Lists of different length merge as a whole; operators with a known input count merge per slot | An insertion shifts positions (section 12.2) |
| Handles | Valid for one session. After a restart a person adopts the new session | Section 11 |
| Released field | Keeps its current value, no override, no write | Section 6 |
| Pulses | Listed in plans, never sent | Section 12.5 |
| Unknown result | The journal blocks further writes until status, read-back or a person settles it | Section 12.5 |

`E521` reports a manual edit of an operator that computes several values. The graph lists those values, and the merge refuses to guess ([OPTIMIZER.md](OPTIMIZER.md)).

## Reading and importing TDXN: limits

Classes, constant parameters, expressions, binds, input wires, output indices, positions, text DAT content and the children of components are
interpreted. Everything
else (flags, colors, custom parameters, sequences, storage, table DATs, `tdn_ref`, `tox_ref`, annotations) is
preserved verbatim in the overlay and cannot be edited from Lisp. Import produces one constructor per operator and does not guess the
author's abstractions. Code found in a document is kept, reported and never executed. A `.toe` file is not read.

Strict and tolerant reading are separate. `tdxn::check` compares a document with every known contract and is used for generated documents.
`tdxn::read` accepts any structurally valid document, including operators of unknown classes; `tdl import` uses it, stores the original
text in `overlay.json` and prints the strict findings. Unknown operators get no logical id, so no plan can change or delete them. A hint
never rejects a document; `tdxn::validate` lists what stayed open.

## Import of components

The import (`tdc-sync/src/import.rs` and `import/`) works on the network without borders: a wire that passes In and Out operators counts as a wire between its real ends, as in
`Graph::direct`. Within each network the operators and components must have an order in which each stands after what it reads, because the source writes
a component as one value. Then the import lets the compiler make the borders again (`lower::components`) and compares every name, class, connector
and wire with the network. What differs teaches the next attempt one thing: a reference is kept as observed, a component lists its connectors with
`:inputs`, or a component is not taken apart. So the number of attempts is bounded and the result needs no trust in a second set of rules.

`Graph::edges` names the In and Out operators that the compiler made; an id with `in` or `out` in it proves nothing. `Graph::keep_connectors` gives existing connectors their earlier places, from the program that was confirmed last or else from the network. `sync::steady` applies it
before every merge and plan, `Merged::author` is the program with these places. Names of operators in a component are compared without the name of the component
(`sync/names.rs` `Names`), and code that only follows a new name is no edit, so a renamed component is one override.

## Guards on the confirmed base

- A plan records the identity of every operator it keeps, not only of those it changes. A read-back with another object ends as `partial`
  or stays unknown, and the base does not move.
- Apply, recovery and settlement observe the host through one function, which first compares the catalog and adapters of the plan, the host's
  build and its platform. A mismatch leaves the journal untouched.
- An operator with our tag that the program does not contain never enters the base.
- The object that a create operation made is first seen at read-back. If the reply was lost and someone replaced that object before
  recovery, the client cannot notice, because no earlier identity exists.

## Reported as unsupported

These give a diagnostic or an `unresolved` entry. None is replaced by generated code.

- No native lowering: `iterate` (E451), scalar `state` cells, `python-events` callbacks (E460). They type-check, and the first two simulate.
- Up to 32 uniforms per `glslTOP` have a binding rule; `glslMAT` has none (E621).
- Included shader files are checked, but their transfer to a host stays unresolved.
- The simulator does not model multi-sample signals, resampling by mean or secondary outputs. It evaluates the demanded part anew every
  tick and has no dirty tracking.
- Operator state is kept, or its reset needs an approval. There is no migration mechanism.
- Operators that run user code are left out of imported source under every policy and stay in the overlay.
- Which parameters can carry code is decided by catalog type and name. Unusual names in a new catalog need review.
- `rec` names do not include the enclosing `let` name. Use a function to instantiate one twice; a collision is rejected.

## Components

Controls are one field of the component, `@controls`, whose value is JSON text. So the merge, conflicts and receipts treat them like any constant. The
bridge remembers the text together with what it looked like afterwards; if the parameters look different later, the field reads as changed by hand.
Positions are left out of snapshots.
`kernel/own.rs` decides what happens to each custom parameter from a few facts: who made it, whether it is wanted, fits, was moved, is read by others.
`plan` asks the bridge for these facts (`tdl_ownership`) and lists the approvals; the bridge decides again with the same table at the moment of the write.
The managed root is in the graph only when it has controls, as the operator `.` with the id `main/@`; creating it
means marking the component, deleting it means taking the controls away. In the logical program a component with controls is an operator, and a control is an expression that reads it.

A component with options (class, parameters, `:as`) is an operator in the logical program too; one without any is made by `lower::components`, unless something refers to
it. The type `Ty::Comp` keeps the component beside the value of its body: forms that pass a value on keep both, everything else sees the value, and
`Checker::choose` decides for a reference with the contract of the parameter. `contracts.json` lists which classes a program can fill (`Target::contents`).
A component may read its own parameters; `validate` looks for circles parameter by parameter.

When the bridge makes a component of the program, it records a digest of every operator that TouchDesigner put into it: parameters, wires, flags, text and contents.
Snapshots then say of each whether it is untouched. Only untouched ones may go together with their component; the bridge looks again at the moment of the deletion.
It records as well which operators they are, at every depth. One that a person made in the place of another is theirs, also if it is equal. TouchDesigner numbers
operators anew when a project is opened, so from then on, and with records of bridges before 2.12.2, the answer is `unknown` and nothing is removed.

Flags are fields of an operator like its parameters, named `@flag.render` and so on, so the merge, plans, receipts and write-back treat them alike. The program names only
those that it wants. A snapshot lists all flags beside the operator without hashing them; only managed ones are also in `params`. So a flag that no program names never makes a
plan stale; only bypass and lock that are on and unmanaged are hashed as data that protects the operator. The bridge records with every plan which flags the program names. `contracts.json` says which operators have which flag. The bridge tries each flag on a throw-away operator before the first write and moves flags last, because a
locked or stopped operator would not take the rest. `plan::reopen` adds the step that opens a lock of the program for a change; the bridge opens no other. `:initial :empty` is the field `@initial`; `gift` in `kernel/own.rs` decides about each operator that TouchDesigner made.

`stdlib/tdl` is compiled into the program (`LIBRARY` in `project.rs`); a file of the same name in a project comes first. `tdl.panel` maps the mouse in expressions
of Constant CHOPs. The panel that takes the mouse is not the one that shows the picture, so the graph has no cycle. The state of a stroke is one Feedback CHOP, which holds what the
pointer was at the last cook. A flag with `personal` in `contracts.json` is written only on new operators: `merge` takes it out of the program for all others, and the bridge
does not remember it. `memory` names operators that keep an image; `plan/state.rs` follows their input back and asks when the size of the image changes.

Several operators in one parameter are one field, `{"mode": "references", "targets": [...]}` with logical ids, so a list merges as a whole and follows
renames. One operator keeps the earlier form `reference`. TouchDesigner stores names separated by spaces, each relative to the operator; the bridge translates every
name. A text with a wildcard is a constant, and nothing is translated in it.

An id says where an operator stands: `main/leg/@` is the component, `main/leg/@/knee` an operator in it. The sign cannot occur in a name of a
program. `lower::components` runs last. It makes the components and leads every wire
through an operator on each side of a border, with an id such as `main/leg/@/in/clock`. Their connect order is written explicitly, so the number
of a connector is known without asking the host. The optimizer, the merge and the kernel need no notion of a component; the checks of the graph
follow a wire to the operator behind a connector. `Graph::direct` takes the borders out again for the cook model. Operator names in graphs, plans and snapshots are paths from the root;
code (`op('../clock')`) and what TouchDesigner stores in an operator parameter are relative to the operator. `graph::relative`,
`form.relative` and `reading.outward` translate one way, `graph::resolve` and `reading.inward` back. Equal computations in two components are
not shared. A plan makes components first and removes them last. The bridge sets parameters
before wires, and connects components at the very end, because a change of the connect order moves connectors.

### Components from files

A learned `.tox` is a class of its own in the target of the project: `custom.rs` adds the learned parameters to those of the real class and names that class as its
parent. So the type checker, the editor, the graph check, plans and the import need no second path. `Target::outlet` and `inlet` give the
families of its connectors, which differ from the family of a component.

The field `@tox` of such an operator holds path and hash as text. It is an ordinary field: it is merged, compared and sent like a parameter. A plan that changes the
hash is an upgrade. The bridge keeps the text in the record of the operator and reports the learned class, so a snapshot fits the program.

The file itself never is in a plan. `tdl` gives it to the bridge before the request (`tdl_asset`), which keeps it in memory by its hash. Only `toxfile.load` loads a file,
after it has compared the hash again, and only behind an approval that names path and hash. An approval is not needed again while a component from
the same file stands in the project. Before the first write the bridge loads the file once in `/tdl_bridge/probe`, where nothing cooks, and checks every parameter
and wire of the plan against what came. Code that a component runs when it is made therefore runs there once too.

An upgrade makes a new operator, because `COMP.reload` replaces values of people and cannot be undone. `upgrade.replace` fills the new one beside the old one: moved values, values of the
program, wires, flags. Then it deletes the old one and takes its name. The host object is another one afterwards, so the receipt has to name it, as for a new operator.
`moved` is judged against what the file itself had set, which the record keeps. Whether a value goes over to the new parameter is one table, `carries`, in `plan/replace.rs` for the
question and in `bridge/rules.py` for the question and the write; a fixture compares both. A value that would go without its approval stops the upgrade while the old
component still stands. Parameters through which TouchDesigner itself loads a file are the rows `loads` in `contracts.json`; the bridge has its own list.

## Not claimed

Cook order and timing, state retention, export and bind behavior, callback behavior and atomicity inside a host are not proved. What was seen in
TouchDesigner 2025.33230 through the bridge is built into its stand-in, `tests/bridge/fake_td.py`; other builds and macOS were not tried. The simulated host implements the
contract the client needs; it is not a model of an existing server.

## Bridge

The host side runs in the TouchDesigner process and uses its Python only. HTTP threads check a request and put plain data into a bounded
queue; the main thread takes it from there, once per frame and from a wall-clock timer, so a paused timeline does not stop it. Only
`introspect.py` and the modules that it binds touch operators; [bridge/README.md](../bridge/README.md) lists them.

- **One contract.** The host computes the snapshot revision and the plan hash itself. `bridge/canon.py` and `tdc-schema/src/canon.rs` are
  two implementations of one text form and share the vectors in `tests/fixtures/bridge/canonical.json`.
- **Checked, then written.** `feasible.prepare` refuses a plan or returns a `PreparedPlan`, which nobody can change and which shares nothing with the
  request or the checks. `execute.py` writes, reads back and answers from it alone.
- **No permission lists.** The bridge accepts every operator class, expression and text. Access is limited by the network, the optional token
  and `mutations` in `tdl.toml`. A project can still restrict itself with `[policy]`.
- **Created on demand.** A missing component reads as an empty one with the handle `new`; the first plan creates it with all parents.
- **Layout.** `tdc-cli/src/layout.rs` places blocks from left to right by their dependencies, and operators inside a block the same way. Notes
  are Annotate components with the utility flag, so snapshots and plans do not see them.
- **Numbered parameters.** The catalog lists the first block of a sequence; `Params::block` in `tdc-schema/src/schema.rs` derives the others. TouchDesigner
  changes the number of blocks only through `numBlocks`, so the bridge adds blocks when a plan sets one and takes away those that it added itself.
- **Inputs of an operator.** `schemas/ports.json` holds the smallest and largest number, measured in a running TouchDesigner with `tools/schema/ports.py`. It
  finds mistakes before sending; the bridge checks again.
- **Docked operators.** What TouchDesigner docks at an operator, such as the help texts of a shader, is deleted with it and does not count as a user of it.
- **Inputs at once.** A plan names one input slot at a time. The host writes the last state of an operator in one step, because operators with
  any number of inputs cannot hold the gaps in between.
- **Identity.** A managed operator carries a tag and a storage entry with its number in this session. A copy or a replacement has another
  number and is not managed. After reopening the project only unique marks are accepted, and the client asks for `tdl sync adopt`.
- **Journal.** The request is recorded before the first change and every operation after it took effect. A request found `running` after a
  crash is `unknown`. A status question about an unseen request records that it will never run, which makes `not_applied` safe.
- **Deadlines.** A request that the main thread did not start in time is canceled and cannot start later.
- **Exports.** The host does not write CHOP exports: TouchDesigner has no parameter assignment for them. A signal drives a parameter through a
  generated expression.
