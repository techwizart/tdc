# Architecture

A Cargo workspace. Each crate depends only on crates above it in this list. Transports appear
only in `tdc-sync` and `tdc-cli`, clocks also in the report of the optimizer. In the other crates only small loaders read files: catalogs
(`tdc-schema`), declared assets (`tdc-backend`) and cook contracts (`tdc-cook`).

| Crate | Modules |
|---|---|
| `tdc-syntax` | `syntax` lossless tree and spans, `expand` modules and hygienic macros, `diag` diagnostics |
| `tdc-schema` | `schema` catalogs and adapter contracts, `canon` canonical JSON and hashes |
| `tdc-types` | `types` typed program, `scalar` arithmetic |
| `tdc-layout` | Layout of graphs, its measure and pictures. Depends on no other crate here, so other programs can use it |
| `tdc-ir` | `ir` A-normal form, `graph` native graph and origins, `flow` dependencies and cycles, `validate` language rules and effects, `contracts` printed expressions, `kernel` verified decisions |
| `tdc-backend` | `lower` native lowering and policy, `snapshot` observed network |
| `tdc-optimizer` | passes of level O1 and their report ([OPTIMIZER.md](OPTIMIZER.md)) |
| `tdc-simulator` | `sim` CPU reference model of programs, `native` of graphs |
| `tdc-cook` | offline model of cooking: contracts, dependencies, scheduling, reports. Reads native graphs and changes nothing ([COOK.md](COOK.md)) |
| `tdc-compiler` | `check` type checking; `elab` elaboration; `builtins`, `native`, `component`, `controls`, `expression` both for one subject each; `compiler` pipeline |
| `tdc-sync` | `plan`, `sync` merge, `import`, `writeback`, `tdxn` documents, `journal`, `client`, `mcp` transports, `mock` simulated host for them |
| `tdc-cli` | `project`, `repl`, `lsp`, the `tdl` binary with one module of `command` for each group of commands, and the `tdl` library that re-exports every module under one path |

Other directories: `schemas/` data for the compiler (catalog, `adapters/`, `tdxn/`), `stdlib/` library written in tdl, `bridge/`
the host side in Python, `tests/` integration tests (one program, a target of `tdc-cli`; those that need only `tdc-schema` stand in that crate), `verification/` and `scripts/` proof
and check tooling, `tools/` offline schema extraction.

`crates/tdc-ir/src/kernel/` holds the decisions that the proofs cover: field merge, edit generation, temporal ranks, write authorization,
journal steps, slice validation, numeric identities and the removal of unneeded values. The product calls these functions; there is no second copy. See
[VERIFICATION.md](VERIFICATION.md) for what is and is not proved.

What a crate depends on, without what follows from the others: `schema` → `syntax`; `types` → `schema`; `ir` → `types`; `backend`, `optimizer` and
`simulator` → `ir`; `cook` → `simulator`; `compiler` → `backend`, `optimizer`; `sync` → `compiler`; `cli` → `sync`, `cook`. So simulation and cook
analysis know nothing of synchronization, and the compiler needs no library for documents. `cargo tree -p CRATE -e normal` shows the whole of it.

A build has explicit inputs (`Project::inputs`). `Project::optimizer` takes the level and `overrides/` of the project; only `Project::network_optimizer`, for the commands that
plan or read back a network, adds the confirmed base and the decisions in `.tdl/`.

## Where to change what

Paths leave out `crates/` and `src/`. Where a module has a directory of the same name, the file holds its types and entry points.

| Subject | Module |
|---|---|
| Syntax; modules and macros | `tdc-syntax/syntax.rs`; `tdc-syntax/expand.rs`, `expand/rules.rs` |
| A form of the language | `SPECIAL` in `tdc-syntax/expand.rs`, `tdc-compiler/check/forms.rs`, `elab/forms.rs` |
| A built-in function | its row in `tdc-compiler/builtins.rs`, typing and evaluation side by side in `builtins/` |
| Operators and their parameters | `tdc-compiler/native.rs`, `native/parameter.rs` |
| Components; controls | `tdc-compiler/check/component.rs` for types, `elab/component.rs` for what is made; `controls.rs`, and `bridge/panel.py` |
| Code: numbered lists, expressions, policy | `tdc-compiler/native/parameter.rs`, `expression.rs`; `tdc-backend/lower/operators.rs`, `lower/policy.rs` |
| Native form of a value; borders of components | `tdc-backend/lower/values.rs`, `lower/operators.rs`; `lower/borders.rs` |
| Facts about operators | `schemas/`, loaded by `tdc-schema/registry.rs`, read by `tdc-schema/schema.rs`, `schema/adapters.rs`, `resolve/contracts.rs`; descriptions in `schema/texts.rs` |
| What a fact means for a value or a wire: menus, ranges, kinds of constants, numbers and families of wires; operators in a reference | `tdc-schema/resolve/values.rs`; `Target::fit` in `tdc-schema/resolve.rs`. They decide; every consumer words it itself |
| Declarations of a new build; what they change | `tools/schema/extract/`, `tdc-schema/schema/import.rs`, `tdc-cli/command/generate.rs`; `schema/diff.rs`, `tdc-cli/command/upgrade.rs`, `schema/coverage.rs` |
| What a running TouchDesigner adds to a catalog | `tdc-schema/learned.rs`, what may be asked and kept `learning.rs` with `schemas/learning.json`; `tdc-cli/command/enrich.rs`; `detail` in `bridge/shapes.py` |
| Checks of a program; of a graph | `tdc-ir/validate.rs`, `validate/`; `graph/check.rs` |
| What the value of a driver means, with ids; in the form of the host, with names; an input slot | `LogicalDriver` in `tdc-ir/graph/logical.rs`; `HostDriver` in `tdc-backend/snapshot.rs`; `Wire::read`. Fields and snapshots keep the JSON, because it is hashed and may hold more than this version knows |
| TDXN: writing; reading; strict checks | `tdc-sync/tdxn.rs`; `tdxn/read.rs`; `tdxn/strict.rs` |
| Merge with manual edits | `tdc-sync/sync/merge.rs`, one field in `sync/fields.rs`, what was deleted by hand and comes back in `sync/restore.rs`, the confirmed state in `sync/base.rs` |
| Steps of a plan; approvals; deletions; lost state | `tdc-sync/plan/build.rs`; `plan/approvals.rs`; `plan/removal.rs`; `plan/state.rs` |
| Requests, recovery; transport | `tdc-sync/client/request.rs`, `client/authorize.rs`; `mcp.rs`, `mcp/http.rs` |
| Files that are complete or not there | `tdc-sync/files.rs` |
| What a receipt says about new objects | `tdc-sync/client/receipt.rs` |
| Import: from the network; expressions; to source text; the trial | `tdc-sync/import/read.rs`; `import/expression.rs`, its text in `expression/parse.rs`; `import/print.rs`; `import/rehearse.rs` |
| A command; its options | the module of its subject in `tdc-cli/command/`; there or in `command/args.rs` |
| A project: building; `tdl.toml`; where declarations come from; `tdl.lock`; host and token | `tdc-cli/project.rs`; `project/manifest.rs`; `project/declarations.rs`; `project/lock.rs`; `project/host.rs` |
| Editor | `tdc-cli/lsp/requests.rs`; suggestions in `lsp/suggest.rs`, help and definitions in `lsp/navigate.rs`, messages of the compiler in `lsp/messages.rs` |
| Bridge: checks before a write; the checked plan; the write; operators | `bridge/feasible.py`; `PreparedPlan` in `bridge/form.py`; `bridge/execute.py`; `bridge/reading.py`, `bridge/writing.py` |
| Several looks, `tdl observe --frames` and `--rate` | `tdc-cli/src/command/series.rs`, which waits; `count` in `bridge/reading.py` |
| Other values of controls for one look, `tdl observe --with` | `tdc-cli/src/command/trial.rs`; `bridge/trial.py`, which owns them and gives the earlier ones back |
| A decision that is proved | `tdc-ir/kernel/`, with `verification/`; `kernel/own.rs` has a twin in `bridge/rules.py` |

## Data, not code

Rust names generic operations such as `scale`, `clamp` or `frame-delay`. It contains no operator name, catalog size or platform, and a
test enforces this. Files are read at run time, so a new catalog or a renamed operator needs no build.

- `schemas/default.json` selects the default catalog and adapter file. `tdl` looks for the directory in `--schemas`, `TDL_SCHEMAS`,
  then `schemas/` above the project and above the program.
- `schemas/td-KEY.json` is made by `tdl schema generate` (`tdc-cli/command/generate.rs`) from an installation; `tools/schema/generate.sh` does that for the vendor bundles of this
  repository and checks the result. The extractor, `tools/schema/extract/`, is part of the program. It needs only the standard library
  of Python and writes down what the files say. `tdc-cli/extract.rs` hands it to an interpreter over standard input. Beside the transport this is the only place that starts
  a program (`clippy.toml`, `tests/foreign.rs`): without a shell, without the environment of Python, with no code of the installation; `schema/import.rs` and `import/menus.rs` decide what that means. The key is build and platform. Windows is the
  primary target; the macOS catalog is kept as a regression fixture. `2025.33230-windows` was made from the installer of that build; its answers come from a real 2025.33230.
  Where a label contradicts the files, `provenance` has an entry `label` (`LABEL` in `schema.rs`), which the extractor finds and the commands repeat. Its entries are declarations and hints.
  A hint never rejects a program. Port counts and defaults of the catalog are unknown and stay unknown: an absent `default` means that nobody knows it,
  `tdl schema inspect` then says `"default": "unknown"`.
- `schemas/td-KEY.help.json` (`schema/texts.rs`) holds what the help says about operators, parameters, menu items and inputs, each text once. `Target` reads it when somebody asks
  for the first text, which no build does unless it explains a mistake. No fingerprint covers it.
- `schemas/td-KEY.learned.json` (`learned.rs`) holds what a TouchDesigner of this build and platform answered, one class per line. With them the bare
  declarations move to `td-KEY.declared.json`, and `td-KEY.json` holds what follows from both. `Answers::resolve` is the one way there, for `schema generate`, the preview of `schema learn` and its `--write`; a catalog that holds conclusions is
  refused. `Answers::files` lists the catalog last, so a write that stops early leaves the old one. Everybody else reads `td-KEY.json` alone (`Catalog::load`) and decides nothing again. Whether a catalog holds answers stands in itself, as `observed` of each class that was asked for (`Catalog::is_enriched`), and never follows from which files lie beside it. `Catalog::load_declared` and `Answers::beside` read the sources, and refuse a catalog with answers whose sources are gone. `schema generate` prepares all files first, also texts and adapters, and publishes them at once. A type name that the interface files use and never define gets the value type that all answers about parameters with this name agree on (`define`);
  `Par` alone is no name but the base class, so each such parameter has to be asked itself. The answers fill gaps with evidence `Observed` and replace what is only a hint of the help; what is
  `certain` stays. Lines of the parameter window replace declared groups. Every difference becomes a `Discrepancy` of the parameter (`schema/discrepancy.rs`): a `Cause` that decides and a text for people. `Resolution` (`resolve/findings.rs`) says whether it is settled
  (`confirmed`), `incomplete` or `unresolved`; `State` (`resolve/states.rs`) says how well a property is known now, and the audit and `schema inspect` both ask there. A catalog file holds the cause of an answer beside its text. Of what the help disagrees about it has only the text, and `discrepancy.rs` is the one place that reads a cause from that. A parameter that nobody declared stands in `Observed::added`, or in `Class::hidden` if TouchDesigner does not show it. That is a list of its own, so nothing that lists, suggests or accepts parameters has to leave it out; `schema inspect` alone looks there. No fingerprint covers it, because no program can use it; `schema diff` names it (`hidden`). Merging the same answers again changes nothing: an earlier answer is no second source. Numbers of a parameter with
  single precision are compared with that precision. `Answers::unexplained` (`learned/losses.rs`) compares declarations and answers with the catalog made from them and names every fact that is gone without a reason in the catalog: no `Discrepancy`, not `dynamic`, not `filtered`, not in `left_out`. It shares no code with the merge, and must not: `schema audit` and the tests ask it whether the merge lost something. So the tests hold rules and no counts or checksums of a shipped catalog, except where a person has to look: the texts that were reviewed as public, and the networks of the examples. `Answers::counted` holds the numbers of inputs that the classes themselves name (`shapes.classes`), for every class of the catalog and no plugin; an answer about an operator counts more. The bridge says what two new operators do not agree about, `portable` leaves out every text of which nothing shows that it is public:
  the help of this build has it, or an accepted answer has it for a parameter of the same name (`Learning::review`), of any build, because what a word means for privacy does not depend on the build. How a name looks proves nothing. There is no list of words: the accepted answers are the review, and `shipped_answers_hold_facts_about_operators_and_nothing_about_a_computer` pins those that only the review covers. Of a menu with private items the ones known for this very menu stay; it is open and `filtered` then. The file keeps `varies` for what differed and `filtered` for what was left out, and no value of either.
  `menu` takes one without names for one with numbers only where `numbered` in `learning.json` says so for this build and platform (`targets`) and nothing says that it grows or differs, and closes
  a list only if the help has exactly the same for this parameter and `may_grow` finds nothing against it: neither a reviewed `grows` in `learning.json`, nor an item that was left out, nor the list itself. `Creation` only decides what may be made to ask. The facts are part of the fingerprint, labels are not. `creation` in `learning.json` names the parameters by which `Learning::creations` sees that
  an operator is not harmless, or the operators whose declarations hide it; `ports.json` shows of which others somebody made one before (`Learning::made`). The rest is unknown and has to be named, also a class that declares nothing of
  its own, unless `plain` names it with a source. Plugins go through the same rule once their parameters are known. A question that makes an operator is sent once and never repeated (`Client::describe`).
- `adapters/KEY.json` belongs to one catalog. It is used if the default adapters were not reviewed for the build (`Registry::adapters_for`). `Adapters::assumed_for` makes it: the
  same checks that refuse a wrong rule (`rules.rs`) decide which rules are left out.
- A menu holds the names that a program writes (`values`) and what a person sees (`labels`). A `ParMenu` with a closed list rejects other names, with an open one it warns (W311), without one it asks (W312). A `ParStrMenu` is a text whose items
  are suggestions: it takes every text and gives neither. Once a running TouchDesigner told the items of a `ParMenu`, only those are `values`; items that only the help
  names are recorded beside it. Where the help repeats a list, goes on with the parameters of the same line, or gives one name to
  several items, the useful part is kept and the parameter lists the conflict (`tdl schema conflicts`). A menu that the help leaves out is taken over when
  at least two other classes of the family have the same list for the same parameter (name and page, or a long text of the help); its `source` names them.
- `schemas/adapters/stage-a.json` holds what the compiler assumes beyond the catalog: families of inputs, effects, delays, the operator and
  parameters behind each generic operation, simulator models, and the rules that recognize user code. A file
  without code rules is refused. Each entry
  names its evidence. `builds` lists the builds whose declarations somebody compared with the rules, `assumed` those that use them without that. For an assumed build
  the limits, models and harmless changes are dropped (`Adapters::loosened`), so the rules still say which operator does what, but refuse and simplify nothing. `tdl check`
  lists this under `unresolved`, and strict mode refuses it. Capability levels: `known_schema`, `structural_rules`, `modeled_semantics`. "Modeled" refers to this
  repository's simulator, never to an observation of TouchDesigner.
- `schemas/learning.json` holds the rules for asking and for keeping answers. Only `schema learn` and `schema audit` read it (`Registry::learning`): what decides about a program is in `contracts.json`, and what came of an answer is in the catalog.
- **One way to a target.** `Registry::target` loads everything that is published: the finished catalog, given as a key or a file, its adapters, the texts and the contracts. A project then adds its plugins and
  components from `.tox` files (`project/declarations.rs` `load`, `Custom::extend`). Commands, the editor, `tdl lock` and `tdl new` have no other way.
- **Fingerprint.** `Catalog::fingerprint` lists the facts that a program can depend on: families, types, pages and items that a program can ask for, menus, ranges, numbers of connectors, what is read-only.
  Defaults, labels, styles, groups, conflicts, sources and what is `dynamic` or `filtered` stay out, because no verdict asks for them. Adapters count without their words of evidence, contracts have a digest of
  their own (`Target::facts`). A new field of a catalog does not compile until somebody puts it on one of both sides. `schema diff` compares more fields than that, and all that a fingerprint covers.
- `schemas/contracts.json` corrects references whose declaration is wider or narrower than TouchDesigner, only for the builds that it names.
  Each correction has a source and is `confirmed` (the list is complete) or `inferred` (what only the declaration allows is a warning). The catalog
  keeps the declaration. For a build that the file does not name, a correction only makes a declaration doubtful: what one of both allows is a warning. `Target::reference`, `kind` and `fit` in `tdc-schema/src/resolve.rs` join both; the type checker, lowering, import, TDXN,
  the editor and the reports ask there. The file is not part of the target fingerprint: it decides which programs are accepted, never what an accepted
  program becomes, so confirmed networks stay valid. `tdl.lock` pins it apart from that, with the components from files (`Target::facts`), and leaves out
  the words that only explain. `lock.rs` refuses a file that has only one of both for a target.
  Whether a reference takes several operators follows from its type (`Catalog::several`): a type whose name ends with `Multi` does, and the plain type beside such a one does not. All other
  types leave it open, which is a warning; `several` in this file lists only those of which somebody knows more than the type tells. A row that repeats its type fails a test.
  The same file says what a value has to agree with (`settings`: a range, an order of two
  values, a mode or a companion in another parameter, or the names of the channels in another operator), how channels get their names (`names`) and which operators keep nothing between two cooks (`stateless`). Every operator that is no component has an output, so a wire may start there (`Target::gives`).
  `delays` says what operators without an adapter read one frame late, `reads` which references do not read all of the operator that they name, `hierarchy` the kinds of components with a connector at the top and at the bottom, and `texts` the operators whose content somebody writes.
  `validate::settings` applies them to the whole program. It says something only about values that the program fixes; a `confirmed` row gives errors, an
  `inferred` one warnings, and a missing companion is always a warning, because a person may have set it. What only TouchDesigner can tell is a note
  (`Logical::notes`, `runtime_facts` in the output), apart from `unresolved`, which lists gaps in the contracts. These are contracts for single parameters, not a language of rules.
- `schemas/adapters/hosts/*.json` describes servers. The Embody profile follows the pinned source revision named in the file. Writes need the three capabilities that `bridge/` and the simulated host declare; the Embody profile can only read.

## Decisions

| Topic | Decision | Reason |
|---|---|---|
| Fractional numbers | Every F32 operation rounds to F32. The linear part of one arithmetic operator rounds once, as measured; literals take the expected type | Section 4.1 asks for a fixed rounding point |
| Tick loops | `iterate` with a static bound is simulated and has no native lowering (E451) | No confirmed target strategy |
| Signals on parameters | An expression in `references`; in `native` a driver that the bridge refuses, so write `(export ...)` there; TDXN cannot carry an export (E460) | TDXN 2.2 has no export form |
| Strings with a leading `=` or `~` | Refused with E610 | TDXN reads them as code |
| Trailing empty inputs | Equal to absent inputs | Hosts do not report them |
| Numbers in comparisons | Compared as canonical JSON, so 2 equals 2.0 | A type change in transport is not an edit |
| Variadic inputs | Lists of different length merge as a whole; operators merge per slot if this build and platform told their input count (`Takes::is_fixed`); what another one told does not prove it | An insertion shifts positions (section 12.2) |
| Handles | Valid for one session. After a restart a person adopts the new session | Section 11 |
| Parameter that leaves the program | Back to its default, while it holds what the program had set. `(keep-observed)`, flags, contents and what a person changed are released: they keep the current value, no override, no write | Section 6 released all of them, but then a network kept values that no program explains, and `verify` was content |
| Pulses | Declared in the program, never part of a plan; `tdl pulse` presses one, with a request id that the journal of the bridge knows for good | Section 12.5 |
| Unknown result | The journal blocks further writes until status, read-back or a person settles it | Section 12.5 |

`E521` reports a manual edit of an operator that computes several values. The graph lists those values, and the merge refuses to guess ([OPTIMIZER.md](OPTIMIZER.md)).

## Reading and importing TDXN: limits

Classes, constant parameters, expressions, binds, input wires, output indices, the component above (`comp_inputs`), positions, texts and tables of DATs and the children of
components are interpreted. Everything
else (flags, colors, custom parameters, sequences, storage, tables with tabs or new lines in a cell, `tdn_ref`, `tox_ref`, annotations) is
preserved verbatim in the overlay and cannot be edited from Lisp. Import produces one constructor per operator and does not guess the
author's abstractions. Code found in a document is reported and never executed. A `.toe` file is not read.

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

An expression becomes a `td-expr` only if printing the parsed form gives the same text again, so the import needs no parser for Python; every other one is `opaque`, a text. If the compiler
refuses the source because of a typed form, the next attempt writes all of them as text.

`take_back` in `sync/merge.rs` compares the program with the one of the base: a parameter that only the old one sets becomes `Driver::ResetToDefault`. `untouched` is the evidence for it: the old
program, the confirmed value and the network agree, no override exists, and the host reports defaults. Parameters of operators that the compiler made, later blocks and `@under` need no such evidence, because the kernel then finds the edit itself.

`Graph::edges` names the In and Out operators that the compiler made; an id with `in` or `out` in it proves nothing. `Graph::keep_connectors` gives existing connectors their earlier places, from the program that was confirmed last or else from the network. `sync::steady` applies it
before every merge and plan, `Merged::author` is the program with these places. Names of operators in a component are compared without the name of the component
(`sync/names.rs` `Names`), and code that only follows a new name is no edit, so a renamed component is one override.

## Guards on the confirmed base

- A plan records the identity of every operator it keeps, not only of those it changes. A read-back with another object ends as `partial`
  or stays unknown, and the base does not move.
- Apply, recovery and settlement observe the host through one function, which first compares the catalog and adapters of the plan, the host's
  build and its platform. A mismatch leaves the journal untouched.
- The journal drops the plan and program of a request only in `confirmed` and `not_applied`. No event leads out of these phases, and only `confirm`, `resolve` (acknowledged, unknown) and `Store::resumed` (partial)
  read them. `Journal::open` replaces the whole file at once and keeps all other lines byte for byte. The lock is a file of its own, because a lock on the journal would stay with the replaced file.
- An operator with our tag that the program does not contain never enters the base.
- The object that a create operation made is first seen at read-back. If the reply was lost and someone replaced that object before
  recovery, the client cannot notice, because no earlier identity exists.

## Reported as unsupported

These give a diagnostic or an `unresolved` entry. None is replaced by generated code.

- No native lowering: `iterate` (E451), scalar `state` cells. They type-check and simulate.
- Nothing looks into shaders or Python: a uniform without a value, a wrong callback or a missing include shows in TouchDesigner.
- An included file without an operator that holds it (`includes` in the manifest) is an `unresolved` entry.
- **What the analysis does not know never refuses a network.** The certificate of the validator keeps questions about the program (`unresolved`) apart from operators without an adapter
  (`unmodeled`); only strict mode refuses either. A model answers for the configurations that it covers and says `unsupported` for all others: another parameter, a value outside of the range, more
  wires, an empty input before a wire, a second output, a locked operator, or a component around it that is bypassed, locked or stopped. What follows from an unsupported frame, through a feedback or a lag,
  is unsupported as well. The optimizer combines and shares only operators that lowering made and a model describes.
- The simulator does not model multi-sample signals, resampling by mean or secondary outputs. It evaluates the demanded part anew every
  tick and has no dirty tracking.
- Operator state is kept, or its reset needs an approval. There is no migration mechanism.
- An import writes code, that is expressions, contents and operators that run user code, only as far as the policy of the project lets a program have it. The rest stays in the overlay.
- Which parameters can carry code is decided by catalog type and name. Unusual names in a new catalog need review.
- `rec` names do not include the enclosing `let` name. Use a function to instantiate one twice; a collision is rejected.

## Components

Controls are one field of the component, `@controls`, whose value is JSON text. So the merge, conflicts and receipts treat them like any constant. The
bridge remembers the text together with what it looked like afterwards; if the parameters look different later, the field reads as changed by hand.
Positions are left out of snapshots, but for the controls that the program sets: those are fields like every other parameter, in the record under `assigned`.
`tdc-schema/src/controls.rs` turns the list into parameters of a catalog, so types, ranges and choices have one meaning, whoever sets a control. `Ty::Comp` carries them
as `own`, the graph and the snapshot read them from the list. A sequence is one control: its blocks are made, kept and removed together.
`kernel/own.rs` decides what happens to each custom parameter from a few facts: who made it, whether it is wanted, fits, was moved, is read by others.
`plan` asks the bridge for these facts (`tdl_ownership`) and lists the approvals; the bridge decides again with the same table at the moment of the write.
The managed root is in the graph only when it has controls, as the operator `.` with the id `main/@`; creating it
means marking the component, deleting it means taking the controls away. In the logical program a component with controls is an operator, and a control is an expression that reads it.

A component with options (class, parameters, `:as`) is an operator in the logical program too; one without any is made by `lower::components`, unless something refers to
it. The type `Ty::Comp` keeps the component beside the value of its body: forms that pass a value on keep both, everything else sees the value, and
`Checker::choose` decides for a reference with the contract of the parameter. `contracts.json` lists which classes a program can fill (`Target::contents`).
A component may read its own parameters; `validate` looks for circles parameter by parameter.

When the bridge makes a component of the program, it records a digest of every operator that TouchDesigner put into it: parameters, wires, flags, text and contents.
This record decides about the removal of the whole component, too: anything else in it, at any depth and also a utility node, keeps it. In a clone it is the master that tells what was copied: an
operator that is immune, or not equal to that of the master, is the work of a person.
Snapshots then say of each whether it is untouched. Only untouched ones may go together with their component; the bridge looks again at the moment of the deletion.
It records as well which operators they are, at every depth. One that a person made in the place of another is theirs, also if it is equal. TouchDesigner numbers
operators anew when a project is opened, so from then on the answer is `unknown`. That proves nothing, so neither
the first contents nor a component with them are removed; a person deletes the contents by hand first. A clone is still compared with its master.

Flags are fields of an operator like its parameters, named `@flag.render` and so on, so the merge, plans, receipts and write-back treat them alike. The program names only
those that it wants. A snapshot lists all flags beside the operator without hashing them; only managed ones are also in `params`. So a flag that no program names never makes a
plan stale; only bypass and lock that are on and unmanaged are hashed as data that protects the operator. The bridge records with every plan which flags the program names. `contracts.json` says which operators have which flag. The bridge tries each flag on a throw-away operator before the first write and moves flags last, because a
locked or stopped operator would not take the rest. `plan::reopen` adds the step that opens a lock of the program for a change; the bridge opens no other. `:initial :empty` is the field `@initial`; `gift` in `kernel/own.rs` decides about each operator that TouchDesigner made.

`stdlib/tdl` is compiled into the program (`LIBRARY` in `project.rs`); a file of the same name in a project comes first. `tdl.panel` maps the mouse in expressions
of Constant CHOPs. The panel that takes the mouse is not the one that shows the picture, so the graph has no cycle. The state of a stroke is one Feedback CHOP, which holds what the
pointer was at the last cook. A flag with `personal` in `contracts.json` is written only on new operators: `merge` takes it out of the program for all others, and the bridge
does not remember it. `memory` names operators that keep an image; `plan/state.rs` follows their input back and asks when the size of the image changes.

Several operators in one parameter are one field, `{"mode": "references", "targets": [...]}` with logical ids, so a list merges as a whole and follows
renames. A single one has the form `reference`. TouchDesigner stores names separated by spaces, each relative to the operator; the bridge translates every
name. A text with a wildcard is a constant, and nothing is translated in it.

An id says where an operator stands: `main/leg/@` is the component, `main/leg/@/knee` an operator in it. The sign cannot occur in a name of a
program. `lower::components` runs last. It makes the components and leads every wire
through an operator on each side of a border, with an id such as `main/leg/@/in/clock`. An In or Out operator that the program names itself is the connector, and only the missing ones are made, after those. `graph/connectors.rs` is the one place that says which operators are connectors and in
which order (`connector`, `in_order`, `Graph::borders`): the lowest `connectorder` first, equal ones by name with numbers as numbers, as measured in 2025.33230. `in_order` also says when nobody knows it, and then a wire there is refused; lowering, the checks, adoption and the import ask there. The import first tries what the compiler makes, then names the operators itself (`Learned::named`), and leaves a component closed
only if neither gives the same wires. Their connect order is written explicitly, so the number
of a connector is known without asking the host. The optimizer, the merge and the kernel need no notion of a component; the checks of the graph
follow a wire to the operator behind a connector. `Graph::direct` takes the borders out again for the cook model. Operator names in graphs, plans and snapshots are paths from the root;
code (`op('../clock')`) and what TouchDesigner stores in an operator parameter are relative to the operator. `graph::relative`,
`rules.relative` and `rules.outward` translate one way, `graph::resolve`, `rules.resolve` and `rules.inward` back; `place` holds the rule for both. Equal computations in two components are
not shared. A plan makes components first and removes them last. The bridge sets parameters
before wires, and connects components at the very end, because a change of the connect order moves connectors.

`flow.rs` decides what depends on what within one frame, once for the program (`validate.rs`), the finished network (`graph/check.rs`) and an import (`import/settle.rs`). Operators and driven parameters are places, and the
unchanged kernel ranks them. `Driver::Expression` keeps in `values` of which operators it reads only parameters; a missing entry means the whole operator. `validate::dependencies` stays the coarse view per
operator: the optimizer, the order of effects and demand use it, and a loop that only this view has is reported as unconfirmed. The cook model has no places for parameters; it reports such operators as a cycle about which nothing is certain. The bridge sees
only wires, and its `DELAYS` are the `wires` rows of the contracts. At the border of a component only data is led through; a parameter is read where it is, because an In operator does not have it.
A `(direct x)` is not led either: the mark stays in the program, `Program::named_directly`, and `lower::components` asks for it. The finished graph holds an ordinary reference, so nothing after that knows the difference.

The component above another one is the field `@under`, a reference whose default is no wire. So the merge, plans, receipts and the check for circles need nothing new; only `merge` takes it back
like a wire when the program does not name it any more. So an import always names it, as a reference or as `(keep-observed)`, and `plan/removal.rs` counts a kept value as one of a person. What a component gives at a connector is not known from its class: `Target::outlet` answers only for components from files, and
the checks of the graph treat every other one as unknown. The kernel numbers the inputs of an operator in one byte, so `graph/check.rs` gives an operator with more than 254 a further row.

`Driver::Opaque` holds a driver in the form of the host. Its logical value is the one with which a snapshot shows a bind that it cannot read, `{"mode": "opaque", "raw": ...}`, and
the bridge checks `raw` like every other driver. An opaque expression is an ordinary one, whose reads are those that the program declares. An override never becomes an opaque driver: what a person set and nobody
can read stays with the host.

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
- **Contents.** The revision leaves contents out, because scripts fill tables all the time. In exchange the bridge compares each content that a plan promises (`result`), replaces (`before`)
  or takes along (`preconditions.content`, made by `guard_contents`).
- **Binds.** A bind has one meaning and several spellings. `snapshot::bind` and `form.bound` read them to the same pair of operator and parameter; `tests/fixtures/bridge/binds.json` holds cases for both.
- **Rules on both sides.** The bridge decides again before it writes, with rules of its own in Python, so a wrong plan does no harm. Where both have to come to the same result, a table in `tests/fixtures/bridge`
  is read by `tests/bridge.rs` and `tests/bridge/test_host.py`:

  | Table | Rule |
  |---|---|
  | `paths.json` | Operator paths in parameters, in code and in TDXN: where a word starts, `.`, `..`, `//` and full paths (`graph/names.rs`, `rules.py`) |
  | `binds.json` | What a bind names |
  | `controls.json` | Which lists of controls the bridge takes, its limits, and the parameters of a later block |
  | `values.json` | Which constants a parameter takes |
  | `ownership.json`, `gifts.json`, `carries.json` | What may happen to controls, first contents and values of a new file version |

  Delays of wires, switches and parameters that load files are data of `contracts.json`. The bridge runs without the files of the compiler and repeats them; a test compares both.
  These differences are intended:
  - The compiler finds loops through wires and parameters. The bridge looks at wires only, because it cannot know what code reads. Both leave a loop alone that has only operators of people in it.
  - The compiler knows the inputs, menus and parameters of the catalog. The bridge asks the running TouchDesigner, whose answer counts. An unknown menu item is a warning here and an error there.
  - A TDXN document may write a switch as 0 or 1. A plan has true or false.
  - What is a copy in a clone, what a person changed, and who uses an operator, only the bridge can see. The compiler takes its answer, and the bridge looks again before it deletes.
  - The search for users of an operator reads names in code generously. It may find one too many, never one too few that it could see.
- **No permission lists.** The bridge has no policy of its own and accepts every operator class, expression and text that the policy named in the plan allows. Access is limited by the network, the optional token
  and `mutations` in `tdl.toml`. A project can still restrict itself with `[policy]`.
- **Created on demand.** A missing component reads as an empty one with the handle `new`; the first plan creates it with all parents.
- **Layout.** `tdc-layout` arranges boxes, wires and groups, and knows nothing of TDL or TouchDesigner. It is the layered method of Sugiyama: loops are opened by
  the order of Eades, Lin and Smyth, in which a wire weighs as much as eight references; columns follow the longest path, and one that would be too high is filled up to
  a limit, whole branches at a time, as Coffman and Graham do it box by box; barycenters and swaps of neighbours lower the crossings; blocks as with Brandes and Köpf keep
  chains level. Several limits are tried, and `Measure::cost` picks one. A reference holds boxes together only where no wire carries the result. What many
  boxes read and no wire joins may stand in front of them all. Up to ten boxes with the same neighbours share a column. Groups are arranged from the
  inside to the outside, with boxes without a size for what is wired to them from elsewhere.
- **Who uses it.** `tdc-cli/src/layout.rs` finds the groups of a program: the calls, macro uses and spans in `OriginMap` of the operators of a network share a beginning, and
  the first place where they differ is the definition or component that the network is written in. `lsp/tree.rs` reads the comments there, in the texts that `Logical::texts` kept.
  A DAT without wires that one operator reads stands below it, in its note, unless a comment is about such texts alone. A comment is divided only if something would run backwards
  otherwise and the parts cost less. A component alone gets no note that only repeats its name.
  Notes are Annotate components with the utility flag, so snapshots and plans do not see them. `.tdl/sessions/TARGET/layout.json` holds where everything was put last; who
  stands elsewhere was moved by a person. `tdc-cli/src/networks.rs` does the same for networks that `bridge/networks.py` reads: annotations are the groups, and docked operators stay
  beside their host. The positions in the compiled graph are only a cheap first guess of `tdc-backend`, because every compilation needs some.
- **Numbered parameters.** The catalog lists the first block of a sequence; `Params::block` in `tdc-schema/src/schema.rs` derives the others. TouchDesigner
  changes the number of blocks only through `numBlocks`, so the bridge adds blocks when a plan sets one and takes away those that it added itself.
- **Inputs and outputs of an operator.** Only TouchDesigner decides how many wires an operator takes and gives. The catalog has the numbers (`Class::inputs`, `Observed::outputs`), `Target::takes` and `Target::outputs`
  are the one answer, and the compiler, the checks of a graph, TDXN, the import and `schema show` all ask there. What this build and platform told is `Observed`, and a wrong number is an error (E320). What
  another one told is a `Hint`, and gives only a warning (W312) that names both. An adapter has no numbers: a model that uses one input of a Lag CHOP says so in the simulator (`unsupported`), and never refuses
  the network. An adapter does name the family of the inputs, because TouchDesigner joins no others. Where nobody counted, the first input of that family is taken as known, and every further wire
  is reported as open (`Target::unsure`). `schema generate` takes the numbers from `schemas/ports.json`, which were counted in one running TouchDesigner, and an answer of `schema learn` replaces them. No other
  command reads that file for wires. A component of the program has the connectors that its contents give it, so no number counts there. The bridge checks again.
- **Docked operators.** What TouchDesigner docks at an operator, such as the help texts of a shader, is deleted with it and does not count as a user of it.
- **Inputs at once.** A plan names one input slot at a time. The host writes the last state of an operator in one step, because operators with
  any number of inputs cannot hold the gaps in between.
- **Identity.** A managed operator carries a tag and a storage entry with its number in this session. A copy or a replacement has another
  number and is not managed. After reopening the project only unique marks are accepted, and the client asks for `tdl sync adopt`.
- **Taking over.** `sync/adopt.rs` finds the operators that the program describes and gives the merge a base in which their present state is confirmed and a snapshot in which they are marked. From there on
  nothing is special: the same merge, plan and read-back. The plan begins with one `AdoptNode` for each, and its revision is that of the network without marks. `opened` names the components of people that the
  snapshot shows from inside; the bridge opens no clone, no component from a file and no private one, whatever a plan says.
- **Operators of others.** A manual wire from one of them makes it an external operator of the merged graph (`Overrides::apply_in`), so families, networks and loops are checked as for `external`.
  For loops `sync/others.rs` puts every operator of others that the program reads, near or far, into a copy of the graph with its wires, references, binds, exports and expressions. The copy is judged by the same `flow.rs`
  and thrown away. Only a loop through an operator of the program counts. It is judged twice:
  - Certain: wires, binds, exports, expressions that the compiler could have printed, code that a person put over a value of the program, and references that take only the family of their own operator or that the contracts describe. A loop is a conflict (E510).
  - Possible: names in other code, all other references, values that the program leaves to a person, and what only the host saw (`consumers`), such as a use inside a component of a person. A loop is a note, because a guess must not stop a network that works.
    Code that may reach operators which it does not name is listed in a note of its own.
- **Journal.** The request is recorded before the first change and every operation after it took effect. A request found `running` after a
  crash is `unknown`. A status question about an unseen request records that it will never run, which makes `not_applied` safe.
- **Deadlines.** A request that the main thread did not start in time is canceled and cannot start later.
- **Exports.** TouchDesigner has no parameter assignment for a CHOP export; it finds one by the name of a channel. `(export ...)` lowers to an operator beside the target that
  selects the channel, renames it to `target:parameter` and has the export flag (`lowering.export` in the adapter file). The target holds `Driver::Export`. The bridge writes it last, after names and
  switches, by letting the exporting operator cook, and reads the mode back. The import prints that operator as it is and leaves the target alone.
- **Pulses.** `tdl_pulse` notes the request in the journal before it presses. The lookup ignores the session, so an old request stays old after a restart.
