---
name: tdl
description: Build, edit and verify TouchDesigner networks from TDL project sources using the installed tdl CLI and bridge.
---

# Build the requested TouchDesigner project

Spend most of the session building and refining the work. Deliver reproducible source and a network an artist can understand, change and connect.

## Start with the actual work

Read the brief, `tdl.toml`, the entry point and relevant project notes. Identify the main experience, one likely failure and what must survive an edit. For substantial work, briefly map the main subsystems, their signals and who owns state. Keep planning lightweight.

Implement a useful path from input or time to the intended output. Keep it in the final project and extend it. Get the defining behavior working early. Use the result to decide what to refine next.

## Resolve questions as they arise

Trust the installed toolchain and selected schema by default. Look something up only when the answer changes the next implementation decision. Stop when you have enough to proceed.

- Use the current project, installed CLI and configured bridge. Unless explicitly requested, skip web searches, offline manuals, raw catalogs, compiler sources, caches and unrelated projects.
- Choose one relevant lookup. Use `tdl explain WORD` for syntax or diagnostics, `tdl schema find WORD` for discovery, `tdl schema inspect CLASS PARAMETER` for a parameter or `tdl COMMAND --help` for usage. Filter broader output such as `tdl schema show CLASS` locally before reading it.
- Use targeted live observation when a missing fact matters. If the target build and schema demonstrably conflict, report the exact mismatch and continue unaffected work. Leave toolchain changes to a separate task.
- Treat `unresolved` as limits of static analysis. Investigate entries that affect this change, such as an undeclared dependency that could form a cycle. A missing contract alone requires no workaround.
- Check related changes together. Use an isolated experiment only when a concrete blocker cannot be resolved in the working patch. Skip toolchain self-tests and broad test suites unless requested. Once a question is resolved, return to the project.

## Design for the artist

- Make the top level show the main flow. Group independently editable subsystems into named COMPs with narrow interfaces. Keep simple chains together. Use source modules where they improve navigation.
- Pass each consumer only what it uses. Keep dependencies visible and references local. Allow reusable components to move and run alongside independent copies.
- Give each shared value one owner. Keep unrelated responsibilities separate. Make units, timing, initialization, feedback and reset behavior clear.
- Prefer native, inspectable dataflow. Keep custom code focused. Expose meaningful artistic decisions through grouped controls with useful defaults and ranges.
- Respect demand-driven cooking. Keep static work independent of changing signals. Share expensive results and avoid unnecessary CPU/GPU transfers and forced cooks.
- Design the public interface explicitly. Logical outputs, physical connectors and interactive surfaces serve different purposes.

## Check and deploy

Run the tools yourself. Keep reviews read-only and offline tasks offline. For live edits, confirm the target with `tdl doctor` and review existing differences with `tdl plan` before editing. Preserve stable IDs, manual changes, connections and state.

Run `tdl check` on the current source. Address errors and relevant warnings. Require `ok` and `can_be_sent` before deployment. Review a fresh `tdl plan` before `tdl send`. Obtain explicit approval for deletion, reset, adoption or untrusted execution. Never bypass a conflict or approval. On partial or uncertain application, stop writes and reconcile live state before retrying.

## Review the finished work

**Architecture.** Inspect the generated network. For substantial graphs, summarize `tdl build --emit native` locally by component and connection. Trace one likely artist edit. Look for repeated bundles of unused inputs, tangled dependencies and controllers doing unrelated jobs. Simplify where it improves the live network.

**Experience.** Run `tdl verify` on the final deployment. Use `tdl observe` where useful. Open visual previews and judge the actual output against the brief. Check the public connector and interaction surface. Exercise the defining behavior, including a difficult transition or demanding mode. Confirm preserved behavior for edits.

**Performance.** When relevant, check normal playback at delivery resolution with the intended consumer active and diagnostic viewers closed. Base FPS claims on valid measurements. State the mode, duration and available drop data. Empty telemetry and cook counts cannot establish playback speed.

Fix observed failures and repeat only the affected checks. Restore intended settings and remove temporary probes safely. If cleanup changed the deployment, verify the delivered output again. Review a final plan for unexpected changes. Stop when the brief is met. Report how to use and edit the result, what you observed and any unverified requirements. Distinguish simulated input from real interaction.
