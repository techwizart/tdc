---
name: tdl
description: Design, implement, edit and verify TouchDesigner networks in typed Lisp using .tdl sources, tdl.toml, the tdl CLI and its live bridge. Use for visual, audio, interaction, simulation and component work.
---

# Build TouchDesigner networks an artist can keep using

The delivered work is a running, editable network and the source that reproduces it. Someone opening the COMP should be able to trace a signal, inspect intermediate results, tune the look and connect the result to a show without reading code.

## Read only what you need

Read this page first. The two sibling files are lookup guides. In a generated project they are under `.agents/skills/tdl/`.

- [LANGUAGE.md](LANGUAGE.md) — before writing unfamiliar syntax, look up the relevant section. Start with the complete patch for a new project. Other sections cover controls, components, wires, expressions, feedback, instancing and reuse.
- [REFERENCE.md](REFERENCE.md) — consult individual sections for schema gaps, timing, custom code, live measurements, recovery or permissions. Read the custom code section before introducing a shader or script.

Use `tdl explain WORD` and `tdl COMMAND --help` for installed behavior. Stay within the project. Use local schema information first. The bridge can be on another computer.

## Design from the brief

1. Read `tdl.toml`, project notes and relevant source. Identify the selected target and owned root. For live edits inspect `tdl plan` and preserve existing controls, IDs, connections, state and manual work.
2. Identify a few observable requirements, including idle behavior, real input, interaction and delivery. Ask only for consequential information you cannot obtain. Start without a planning document.
3. Trace input → events and time → state → processing or scene → output. Omit unnecessary stages. Decide where each value lives, its units and which consumer needs it. Give each feedback loop an initial state and a reset.

## Prefer the TouchDesigner way

- **Compose native operators first.** Break a task into transformations before searching for a single operator. Use CHOPs for time, signals and events, TOPs for images and fields, SOPs or POPs for geometry, MATs for shading, DATs for tables and COMPs for interfaces and scenes. For many similar objects, instance one geometry from channels, pixels or points.
- **Keep the architecture visible.** At the root of a substantial project, expose recognizable stages. Group independent state or processing behind named COMPs with useful inputs and outputs. Comments alone cannot give an artist a stage to open. Keep simple chains together. Use named channels and meaningful inspection points. Avoid arbitrary node quotas.
- **Separate source organization from runtime structure.** Keep a small patch in one file. Move substantial independent or reusable logic to modules so main.tdl shows the composition. Use functions for behavior and macros for repeated graph structure. Keep existing paths stable during edits.
- **Choose code per operation.** Compare with a plausible native composition. Use a focused shader or script for a concrete visual, computational or integration benefit. Fewer nodes alone are insufficient. Keep ordinary timing, controls, routing and compositing editable. A custom material does not justify rewriting unrelated stages in GLSL.
- **Compute at the right frequency.** Separate static data, changes, discrete events, frame updates and per-element work. Share expensive results. Avoid GPU readback in the live path when possible. Trace demand from the real output. Distinguish seconds, samples and frames.
- **Make interaction intentional.** Distinguish press, hold, drag and release. Capture a discrete event's position once. Check coordinate spaces, aspect, edges, misses, rapid input and overlapping events. Avoid circular dependencies between hit testing and the effect.

## Deliver a usable component

Expose performer controls on the component, grouped by purpose with useful defaults and ranges. Derive related values from one source. Keep expressions free of side effects.

For a visual, provide a physical Out TOP at the project root unless the brief calls for another interface. A Null TOP plus `(outputs ...)` alone leaves no connector. Keep the output usable with the window closed. Preserve existing port order. For interaction name the actual panel or window and test that surface. A TOP wire carries pixels only. Do not promise root viewer interaction from an internal panel.

## Build, inspect, finish

1. Batch unfamiliar operator and menu lookups with `tdl schema show CLASS CLASS`. Build one working path with real input early. Run `tdl check`, resolve errors and inspect warnings and runtime facts. For deployment require both `ok` and `can_be_sent`.
2. Review the plan before live writes. Use `tdl send` for requested deployment. Read the whole reply. Stop on unknown outcomes or partial application and use the recovery guide. Obtain explicit approval for destructive actions, resets, adoption or executing untrusted assets. Never bypass ownership checks.
3. Run `tdl verify` on the deployed graph. Check the actual image or sound, controls, physical outputs and effective resolution. Measure sustained performance under representative load when requested. State what you could not test.
4. Prefer existing probes. Isolate temporary diagnostics from the managed production graph. Never send instrumented source and then restore only the file. After cleanup verify the final deployment and run `tdl plan` from the delivered source. Resolve or report residual mutations and unexpected overrides.
5. Report where to interact, how to connect the result, what was observed, and why any custom code was needed. Distinguish offline checks from live evidence. Leave commits to the user.
