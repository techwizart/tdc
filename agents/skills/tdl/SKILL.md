---
name: tdl
description: Build, edit and verify artist-editable TouchDesigner networks from TDL project sources using the installed tdl CLI and bridge.
---

# Build for the artist who opens the network tomorrow

Work from the project directory. Read `tdl.toml`, the entry point and relevant project notes. Keep reviews read-only and offline requests offline. For builds, work through to the running result when permitted.

## Decide what the artist receives

Before building, identify the public COMP, its inputs and outputs, the primary artistic gesture, and two changes an artist should be able to make inside the network. For edits, also identify what must stay unchanged.

- Deliver one copyable COMP for a reusable artwork. If the target root is a deployment wrapper, put the complete artwork in one named child. Keep installation wiring outside it.
- Give that COMP physical connectors for replaceable signals. Connect an existing source from outside, using a local adapter in the wrapper if needed. Keep analysis and processing inside. A path parameter alone cannot accept a wire.
- Put the main performance controls on that same COMP. Group by artistic intent, with useful defaults, ranges and units. Keep specialist tuning local. For direct interaction, receive input on the public viewer.
- Build the shortest working path from real input to public output early. Confirm the interface before investing in detail.

## Make the graph worth opening

- Compose substantial projects from focused TDL modules. Keep the entry point short and move independently editable subsystems into their own files. Keep small patches simple.
- In TouchDesigner, group stages by what changes together. Use purposeful names, readable signal flow and inspectable intermediate results. Keep short chains together. Check the live layout separately from the source layout.
- Choose the native data representation an artist would edit. For a 3D work, consider POPs or SOPs for shape, points, curves and attributes, and instancing for repeated forms. Keep camera, lighting and materials independently accessible where appropriate.
- Before writing a shader or script, identify the specific operation that benefits. Keep its inputs and outputs visible. If changing the main silhouette, distribution or motion requires rewriting code, reconsider where that work belongs. A grid whose entire shape exists only in a vertex shader is a poor default for editable geometry.
- Give each state one owner. Make timing, initialization and reset clear. Share expensive results, avoid needless transfers and let the intended output drive cooking.
- Wire what a component transforms: its main signal, anything between neighbours, and every input of a component that will be copied or reused. Use `(direct x)` in a Select for what it only consults, such as a shared bus, controls or a table that would otherwise pass through levels that do not use it. Keep one named Select per source at the start of the network. Never use `direct` to reach outside the public COMP: a copy would break.

## Use TDL efficiently

Edit reproducible sources and assets. Preserve stable IDs. Use the installed CLI as the reference.

- Language and diagnostics — `tdl explain component`, `tdl explain :under`, `tdl explain E410`. Substitute the actual term.
- Operators — `tdl schema find WORD`, `tdl schema show CLASS CLASS`, `tdl schema inspect CLASS PARAMETER`.
- Options — `tdl COMMAND --help`.

Look up only the missing fact. Use a targeted live query when local information is insufficient. During artwork development, stay out of TDC internals, raw catalogs and bulk help dumps. Leave toolchain and schema changes to explicit maintenance tasks. Investigate unknowns that affect this work. Avoid broad experiments to clear informational diagnostics.

## Choose how to implement each operation

TouchDesigner is a visual programming environment.
The editable network is part of the deliverable.

Choose the appropriate processing domain:

| Family | Typical responsibilities |
|---|---|
| CHOP | Signals, audio, timing, control and animation |
| TOP | Images, textures, compositing and feedback |
| POP | GPU geometry, attributes, particles and deformation |
| SOP | CPU geometry and construction |
| MAT | Materials and shading |
| COMP | Scenes, instancing, interfaces and structure |
| DAT | Tables, structured data, events and integration |

For each operation, follow this order and stop at the first
approach that meets the requirements:

1. A specialized native operator.
2. A composition of native operators.
3. A focused custom implementation for the remaining operation.

Decompose complex behavior into transformations before deciding
that native operators cannot express it.

The absence of a single dedicated operator is insufficient
reason to introduce custom code.

Use custom code when native composition cannot reasonably meet
the required behavior, quality or measured performance.

Keep surrounding signal processing, geometry, transformations,
materials and compositing independently editable.

Prefer explicit dataflow over imperative coordination.
Avoid hidden communication through shared script state.

Before introducing substantial custom code, briefly identify
the native alternative and its concrete limitation.

Do not exhaustively research alternatives or build competing
implementations when the appropriate choice is clear.

## Apply and verify

1. Confirm the target with `tdl doctor` and inspect existing work before writes. Run `tdl check`, review relevant diagnostics and require both `ok` and `can_be_sent`.
2. Review a fresh `tdl plan` before `tdl send`. Preserve manual edits, connections and state. Obtain explicit approval for deletion, reset, adoption or untrusted execution. Never bypass conflicts or approvals. Stop writes on partial or uncertain application and reconcile before retrying.
3. Run `tdl verify`. Open the actual output and compare distinct moments. Exercise the primary gesture through the intended input. For music, trace a real event from the source through analysis to a visible response. Fix the earliest wrong signal and repeat the affected check.
4. Inspect the public COMP from its parent. Confirm its ports, controls and wiring. Trace both artist edits to concrete operators. Check whether a copy could work with just its documented inputs and dependencies. Inspect the network view when available.
5. After cleanup, verify the final deployment and check for unexpected changes or overrides. For real-time work, measure the actual output updating under normal demand without temporary probes driving it. Application FPS alone can hide a frozen image.

Report the component path, how to use it, where to make the two edits, what you observed and any unverified behavior. Distinguish live tests from simulation and inference.
