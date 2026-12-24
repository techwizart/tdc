# Progress journal

Resume here after a loss of context. Milestones A0 to A8. Stage B is excluded.
The checklist is [TRACEABILITY.md](TRACEABILITY.md): one row per requirement with code, evidence and open host work.

## Rules that stay in force

- `bundles/windows/` (primary) and `TD_2025.33550/` (macOS) are read-only and ignored by Git. Fixtures are oracles: expected values never change to make a test pass.
- Nothing measured here is evidence about TouchDesigner. Simulated results are called "modeled".
- `crates/tdc-ir/src/kernel/` is the verified core. After any edit there run `scripts/verify-all.sh`; its summary refuses stale results.
- Verifiers live in `.tools/` with their own toolchains. The global default toolchain is not changed.
- Files are left uncommitted. The owner of the repository decides about commits.

## Reproduce everything

| Gate | Command |
|---|---|
| Format, lints | `cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings` |
| Tests, acceptance matrix, CLI, REPL | `cargo test --locked` |
| Extended histories | `cargo test --locked --release --test histories -- --ignored --nocapture` (`TDL_HISTORY_SEED`, `TDL_HISTORIES`) |
| Extended protocol histories | `cargo test --locked --release --test review -- --ignored --nocapture` |
| Independent TDXN check | `scripts/check-tdxn.sh` |
| End to end on the simulated host | `scripts/e2e.sh` |
| Kani, Verus, negative controls | `scripts/bootstrap-verifiers.sh && scripts/verify-all.sh` |
| Catalog from an installation | `tools/schema/from_install.py DIR --build N` |
| Catalogs from the bundles | `tools/schema/generate.sh` (Windows), `tools/schema/generate.sh TD_2025.33550` (macOS) |
| Adapter file | `python3 -I tools/schema/gen_adapters.py schemas/adapters/stage-a.json` |

## Milestones

| Milestone | State |
|---|---|
| A0 to A2 | Implemented and tested offline |
| A3 | Client, journal and recovery implemented; tested against the simulated host only |
| A4 to A8 | Implemented and tested offline; limits are listed in [ARCHITECTURE.md](ARCHITECTURE.md) |
| Live conformance, F28 | Not started; needs Windows and TouchDesigner, see [WINDOWS_RUNBOOK.md](WINDOWS_RUNBOOK.md) |

## Findings worth remembering

- The first history generator agreed with the oracle but hardly reached conflicts. Starting from a populated network exposed two spurious
  delete conflicts (trailing empty slots; 0 against 0.0). The campaign now fails when its coverage is weak.
- An argument repeated by an ellipsis over another variable could duplicate state silently. It now gives E122.
- Kani: symbolic allocation sizes exhaust memory. Harnesses use fixed sizes.

## Layout change

The single package became a workspace of `crates/tdc-*` at the owner's request. This replaces the "one production package" rule of the
task text. `catalogs/`, `adapters/`, `assets/schema/` and `lib/` moved to `schemas/` and `stdlib/`. The kernel files moved unchanged.
`foreign.rs` was split: facts needed by lowering are in `tdc-ir/src/contracts.rs`.

## Windows target

The Windows bundle replaced macOS as the primary target. F01 uses its counts. The former macOS counts are in
`tests/fixtures/catalog-macos-arm64.json`. Lowering rules, simulator models, foreign kinds and code rules moved from Rust to the
adapter file (format 2); catalogs are no longer compiled in. Snapshots carry the platform, because both systems share one build number.

## Last complete run (23 December 2026, Linux x86-64)

| Gate | Result |
|---|---|
| Fresh copy without the bundle: format, clippy, `cargo test` | pass; 202 tests passed, 0 failed, 1 ignored (the extended target, run separately) |
| Extended histories, seeds 33550, 1 and 2 | 20,000 histories each, 0 mismatches; up to 24 generated actions after the starting network, 4 nodes, 3 fields, 2 slots |
| `scripts/check-tdxn.sh`, `scripts/e2e.sh` | pass; 18 end-to-end checks |
| `tools/schema/generate.sh` | same bytes as the reference catalog |
| `scripts/verify-all.sh` | pass in 7 min 24 s; K1 to K6 and V1 to V4 verified, 29 of 29 mutations refuted, 21 regressions pass |

Next step: the live runbook on Windows. Nothing offline is open.

## Bridge for TouchDesigner (23 December 2026)

`bridge/` holds the host side over plain HTTP, see BRIDGE.md. The earlier note that it is a placeholder is obsolete. Checked in a fresh copy:

| Gate | Result |
|---|---|
| `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo test --locked --workspace` | 238 passed, 0 failed, 2 ignored (the extended targets, next line) |
| Extended synchronization and protocol histories, release build | pass |
| `scripts/check-tdxn.sh`, `scripts/e2e.sh` | pass |
| `scripts/bridge-test.sh` | 70 tests on loopback, 65 on a private address in a network namespace; interface check of 43 calls |
| Kani, Verus | not run again: the kernel did not change |

Found by comparing with the shipped interface files, not by the stand-in: `OP.pars` needs a pattern, `ParMode` is not documented as part of `td`.
Expect more differences of this kind in the first live run.

Never executed: anything inside TouchDesigner, `bridge/windows/firewall.ps1`. Next step: BRIDGE.md sections 1 to 3 on the real machine; bring
back `smoke-report.json`, `conformance-report.json` and the output of `install.inspect()`.

## Bridge 2.0 (simplified at the request of the owner)

Removed: operator list, policy, trusted digests, write and observe switches, the settings file and `tdl host provision`. Settings are parameters
of the component. A missing component is created. A project without `[policy]` is unrestricted. Fixed from live use: inputs of a merge are
written at once, components are deletable while they hold only what TouchDesigner put there, an emptied network is sent again.

Live check of bridge 2.0 on TouchDesigner 2025.33230, loaded from a `.tox` (23 December 2026): missing component created, 301 operators in 2.7 s,
merge reduced from 10 to 2 inputs and back, all 301 deleted remotely in 1.7 s and created again, skeleton equal to the model, JPEG preview read.
Not checked live: token, reopening a saved project with 2.0, a running script operator.

## Optimizer (Stage B0 to B2)

New crate `crates/tdc-optimizer`; it did not exist before. `ir.rs` got `Rhs::Const` and one visitor for all uses of a value, which elaboration now uses too.
New kernel files `identity.rs` (K7) and `live.rs` (V5). O0 stays the default. See OPTIMIZER.md.
A deliberate error was put into the optimizer in 12 places, one at a time. Two were missed at first and led to two more tests; all 12 are caught now.

## Optimizer, Stage B3 to B6

Combining and sharing of generated operators (`crates/tdc-optimizer/src/native.rs`), kernel files `fuse.rs` (K8) and `share.rs` (V6), a model of the native
graph for comparisons (`crates/tdc-simulator/src/native.rs`), and a merge that knows what an operator computes. F20 is covered.

Found by measuring in TouchDesigner, not by reading: the Math CHOP rounds once after multiply and add, so the combination that looked most useful is refused; and new operators come
with settings of their own, which first looked like manual edits and blocked everything. Found by generated histories: a conflict that was reported twice. Also fixed: a
generated operator kept an old offset when its definition changed from a sum to a product, at every level.

Twenty deliberate errors were put into the new code, one at a time. Three were missed at first and led to more tests; all are caught now.

The live script leaves an empty component `/project1/tdl_optimizer_test`. Bases from earlier versions have no record of host settings; see OPTIMIZER.md.

## Offline cook model, Stage C0 to C3

New crate `crates/tdc-cook`, kernel file `cook.rs` (V7, K9), contracts `schemas/cook/offline.json` written by `tools/schema/gen_cook.py`. See COOK.md. The optimizer and the
bridge did not change.

Found on the way: the help never says that an unselected Switch input rests, so this is inferred; *Out operators need a reason of their own and not only a request; data of an
interface input comes from outside, and assuming that it stands still made a program look 500 times cheaper than it is; the standard table of information channels on every help
page contains "last cook" and hid 65 classes from the text filter.

Next: Stage C4, the comparison of `tests/fixtures/cook` with a real build. COOK.md lists what to measure first.

Checked in a fresh copy: format, clippy, 332 Rust tests, extended histories, TDXN check, end-to-end script, bridge tests; and the proof gate with 139 Verus obligations, 34 Kani harnesses
and 47 refuted mutations. Of 24 deliberate errors in `tdc-cook`, 20 are caught. One showed a rule without justification, which was removed. Three remove extra caution, and no
scenario was found that shows a difference: the own reason of a cut cycle, forgetting a value after an open cook, and the exclusion of moving operators before a Selective Null.

## Components

`(component ...)` in the language, bridge 2.3.0, a layout per component, In and Out operators at the borders. No kernel file changed. See USAGE.md and ARCHITECTURE.md.

## Editor

`tdl lsp`, `:look` in the REPL and the Neovim plugin in `editors/nvim`. The server never writes to TouchDesigner; the plugin sends with the ordinary
`plan` and `apply`, after a question. Live values are read when a file is opened, saved or on request, because one look takes the main thread of
TouchDesigner for a moment.

## Custom operators

`tdl schema learn`, bridge 2.4.0 with `tdl_classes`. See USAGE.md.
