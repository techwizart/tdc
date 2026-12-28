---
name: tdl
description: Design, build, edit and verify TouchDesigner networks from TDL project sources using the tdl CLI and bridge.
---

# Build a network an artist can work with

## Start with the result

Identify what someone should see, hear or be able to do. Pick the most important behavior and a concrete observation that would show it failed. For an edit, also identify what must stay unchanged. Use these checks to guide the work.

## Work from the source

TDL describes the desired network. The compiler translates it into operators and connections. The CLI compares it with the running project and applies changes. Edit the source so the result can be reproduced. Preserve stable operator IDs across edits. Treat live changes as potential user work.

Look up only what you need, starting locally.

- Use `tdl explain component` for a language form, `tdl explain :under` for a keyword and `tdl explain E410` for a diagnostic. Substitute the actual term.
- Use `tdl schema find WORD` to discover operators, `tdl schema show CLASS CLASS` to compare them and `tdl schema inspect CLASS PARAMETER` for details.
- Use `tdl COMMAND --help` for installed options. If a missing fact affects the design, check the connected build when permitted. Keep unresolved assumptions explicit.

## Design for change

- Prefer the simplest design that satisfies the brief. Introduce
  abstractions when they reduce complexity or isolate change.

- Think in dataflow. Express dependencies through visible signals,
  connections and references. Avoid hidden imperative coordination
  and unnecessary side effects.

- Design the live network as a visual program. Make the main flow
  easy to follow, name operators by purpose and keep intermediate
  results inspectable.

- Organize independent subsystems into cohesive COMPs with explicit
  interfaces. Keep simple chains together. Source file organization
  and runtime network structure are separate concerns.

- Design reusable components to be movable, copyable and independently
  configurable. Prefer local references and avoid implicit dependencies
  on the surrounding project.

- Give each shared value and state one owner. Make initialization,
  timing, units, feedback and reset behavior explicit.

- Prefer native, inspectable operations. Use custom code for specific
  benefits and keep its responsibilities narrow. Preserve the artist's
  ability to modify the work directly in TouchDesigner.

- Respect TouchDesigner's demand-driven cooking model. Separate
  static, event-driven and continuously changing work. Share expensive
  results and avoid unnecessary dependencies and forced cooks.

- Choose appropriate data representations and processing domains.
  Avoid unnecessary CPU/GPU transfers and repeated per-element work
  when native bulk processing is available.

- Expose meaningful artistic controls with useful defaults, ranges
  and grouping. Provide the actual inputs, outputs and interaction
  surfaces required by the brief.

## Build and verify

1. Build a working path early. Exercise the hardest assumption before polishing. For live work, confirm the target with `tdl doctor` and inspect the existing deployment with `tdl plan` before changing it.
2. Run `tdl check`. Investigate warnings and runtime facts. Require both `ok` and `can_be_sent` before deployment.
3. Review a fresh `tdl plan` before `tdl send`. Preserve manual changes, connections and state. Obtain explicit approval for deletion, reset, adoption or untrusted execution. Never bypass a conflict or approval. On partial or uncertain application, stop writes and reconcile the live state before retrying.
4. Run `tdl verify` and inspect the delivered result through the intended interface. Open visual previews. Exercise real inputs and controls where available. For time-dependent work compare distinct moments and transitions. Check the failure condition you chose at the start.
5. If the result is wrong, trace it back to the earliest incorrect signal. Fix the cause and repeat the same check. After cleanup, verify the final version and review `tdl plan` for unexpected changes or overrides.
6. Verify that the delivered network works under its intended operating
  conditions, independently of editor viewers, temporary probes and
  forced evaluation. Check startup, continuous operation and recovery
  where relevant.

Report how to use the result, what you directly observed and what remains unverified. Distinguish simulated input from real interaction. Support performance claims with measurements under representative conditions.
