# Formal verification

Two verifiers check the decision core of the compiler, `crates/tdc-ir/src/kernel/`. The files are the production
files: the CLI links them, Verus verifies them in place, and the Kani crate includes them by path.
Nothing here proves the parser, the protocol client, TouchDesigner or the compiler as a whole.

## Run it

| Step | Command |
|---|---|
| Install pinned tools into `.tools/` (network) | `scripts/bootstrap-verifiers.sh` |
| Check the installation | `scripts/bootstrap-verifiers.sh --check` |
| Verus | `scripts/verify-verus.sh` |
| Kani | `scripts/verify-kani.sh` |
| Negative controls | `scripts/verify-controls.sh [CONTROL...]` |
| Self-test of the gate | `python3 -I verification/selftest.py` |
| Everything | `scripts/verify-all.sh` |

After installation the runs are offline. The default rustup toolchain is not changed, and ordinary
builds need none of these tools. `TDL_TOOLS_DIR` selects another tool directory. The Kani run needs
about 12 GB of free memory with the default `kani_jobs` in the manifest; lower it on a smaller machine.

| Tool | Pin |
|---|---|
| Verus | 0.2026.12.13.c2ee748 with its bundled Z3 4.16.0, Rust 1.100.1, archive SHA-256 in the bootstrap script |
| Kani | 0.68.0, CBMC 6.11.0, `nightly-2026-08-21`, bundle SHA-256 in the bootstrap script |
| `vstd` (erased macros in ordinary builds) | 0.0.0-2026-12-13-1030 |
| Production Rust | 1.93.0 |

`verification/manifest.json` lists every obligation: proof id, production symbols, statement,
bounds, harness or function names, the number of covers and checked properties, and the total number
of Verus obligations. The gate fails on a missing tool, another version, a timeout, a missing or
unlisted harness, an unsatisfied cover, an undetermined property, fewer properties than listed, a
changed Verus total, or a control that is not refuted. Removing a proof therefore needs a visible
manifest change. The self-test checks this on a scratch copy: a removed theorem, `assume(false)`, a
skipped body, conditional code, a removed or unlisted harness, an unreachable premise and missing
tools must each fail the gate. Results go to `verification/results/`: `verus.json`, `kani.json`,
`controls.json`, `summary.json` and `counterexamples/`. They are part of the repository and hold no times
or paths, so another run of the same sources leaves the working tree clean. `inputs` is a digest of the
kernel, the harnesses and the manifest; `summary.json` is written only if all parts belong to the same
ones. The times of your last run are in `times.log` there, which Git ignores.

## General theorems (Verus)

These hold for all inputs that meet the stated preconditions, without a size bound.

**V1, merge** (`merge::merge_field`, `merged_value`, `resolve_field`). `decision_matches_table` states
the table of spec §12.2 as five separate rows. `table_is_total_and_exclusive` proves that the rows
cover every case once. `merge_field` returns the decision of the matching row. `merged_value`
preserves a one-sided change, accepts an identical one and returns no value for a divergent one.
`encoding_preserves_table` proves that any injective encoding into `u64` keeps the decision, so the
result carries over to arbitrary comparable values. The subset is known, writable, unpinned fields.
Further clauses of `resolve_field` cover the rest: an accepted value never discards a live edit, a
pin survives an author change, an author change under an override is never dropped silently, and a
protected field is never changed.

**V2, edits** (`edits::diff_checked`, called by the planner). Precondition: both sequences have the
same strictly increasing keys. Then applying the generated edits to the source gives exactly the
target. Destinations are unique. Each edit records the true old value, the target value and a real
change. A key whose value already agrees is never written, and equal inputs give no edits.
`is_comparable` decides the precondition exactly. `apply_entries` refuses the whole batch if a key or
an old value does not match. These are contracts of the executable loops, not of a separate model.

**V3, authorization** (`authz::decide`). `Fresh` is returned if and only if the request id is unseen,
the submitted hash is the plan hash, and `write_permitted` holds. That predicate requires mutation to
be enabled, the three host capabilities, a matching nonzero session, project, root, build, base
revision and approved hash, a complete projection, policy approval and at least one target. Every
target must be in scope with matching handle, class, confirmed owner and old value.
`each_missing_predicate_denies` states the denial clause by clause. `valid_request_is_accepted`
executes an accepted request, so refusing everything does not satisfy the contract. Replay, a reused
id and an unresolved earlier request are separate results that do not depend on the current revision.

**V4, instantaneous cycles** (`rank::check_ranks`, `instantaneous`, `accept_temporal`).
`check_ranks` returns true exactly for a certificate that has one rank per node, refers only to
existing nodes and increases strictly on every edge. `instantaneous` passes every dependency that is
not marked delayed, and no other. For every accepted graph, `accept_temporal` proves that rank
increases strictly along every nonempty path of non-delayed dependencies, so no such path returns to
its start. Self-loops and disconnected components need no special case.
`self_loop_has_no_certificate` and `accepts_witness` show both outcomes. The certificate producer is
untrusted; only its termination and memory safety are proved. That it finds a certificate for every
acyclic graph is checked by K6 for small graphs, not proved in general.

**J1, journal step** is supplementary to K5: one step sends only from `Prepared` and advances the
base only on a matching read-back after an acknowledgement, or after an unknown outcome when the
effect is observable.

**V5, removal and renumbering** (`live::live_set`, `check_live`, `renumber`), used by the optimizer. A set returned by `live_set` contains every
root and, along any chain of declared dependencies, everything that a kept value needs. The marking loop is not trusted: `check_live` accepts exactly
the closed sets. `renumber` maps the kept values one to one and in order onto 0..count. Which values are roots, and the dependencies themselves, come
from tested code. That nothing more than necessary is kept is not proved.

**V6, sharing** (`share::share`, `ambiguous_edit`), used by the optimizer and the merge. Every value gets a representative with an equal key that represents itself. A value that has to
stay, or takes no part, keeps itself, and all equal values that may go end up at one representative. An edit of a shared operator counts as ambiguous exactly when it differs from
both the confirmed and the intended value. That equal keys mean equal computations is not proved.

**V7, cook scheduling** (`cook::demand`, `cook::pass`, `cook::left`), used by `tdc-cook`. Demand of an operator is exactly the strongest of its own and what its readers
pass on; it cooks exactly as far as request, permission and reason allow. If the facts of one run cover the facts of another, so do its demand, cooks and remaining reasons, for any
number of operators. This makes the ranges of the cook model sound. Not proved: delayed and cyclic dependencies, which the caller adds, and that TouchDesigner follows this rule.

## Bounded results (Kani)

Each harness explores every input inside its bounds. Unwinding assertions are on, so a bound that is
too small fails the run. No assumption limits values except those listed.

| ID | Statement | Bounds |
|---|---|---|
| K1 | `validate_slice` accepts a slice if and only if a separately written check does: unique ids, existing endpoints, compatible known families, slots and outputs in range, strictly increasing slots per target | 0 to 3 nodes, 0 to 3 wires, 5 ids, 3 families or unknown, capacities 0 to 2 or unknown; unwind 5 |
| K2 | Edits reach the target, touch exactly the changed fields, and a second diff is empty. A wrong key or old value is refused | 0 to 3 fields, any `u64` keys and values, split by the number of edits; unwind 5 |
| K3 | One-sided and identical edits survive, divergent edits conflict, two slots merge independently, protected and pinned fields report instead of losing an edit | any `u64` values, all flags; no loops |
| K4 | `Fresh` if and only if every fact holds. A replay adds no write even after the base moved. A reused id with other content is rejected | any facts, 0 to 2 targets, 2 submissions; unwind 7 and 4 |
| K5 | At most one send, no confirmation after a partial result, no base advance without a matching read-back, no second send after a lost reply | every sequence of 6 events; unwind 8 |
| K6 | `accept_temporal` agrees with transitive closure, including F13 | 3 nodes with 4 instantaneous edges, or 3 plus one delayed edge, or 2 with any flags; unwind 6 |
| K7 | A literal treated as neutral, or an outer clamp treated as redundant, leaves the other operand unchanged; the unary rules of the optimizer hold | every F32, F64 and i64 bit pattern; ordered F32 clamp bounds |
| K8 | A combined operator applies the same steps and rounds at the same places as two operators; for one linear step every refusal is necessary; `k-x` is `-x+k`; one sum does not depend on the precision | up to 3 linear steps, unwind 8; all F32 pairs that make no NaN. The rounding of the operator is a measurement, not a theorem. Products are tested only |
| K9 | The two passes of the cook model give what the documented recursion gives; two passes in a row with open facts cover every outcome | 3 operators, all acyclic graphs, unwind 5 |
| K10 | Whatever the facts are: a parameter that a person made is never removed or made again, no value and no reader is lost without an approval, a wanted control exists afterwards or the change is refused, and it never loses a channel export. What TouchDesigner put into a component goes only when the component is new in the same step, or untouched, unused and approved | every combination of facts; no loops |

Covers in each harness show that accepted, rejected, conflicting and writing paths are reachable. K4
reaches every outcome and every denial reason. K7 is the only result for `identity.rs`: Verus has no floating-point semantics. Its
harness states the arithmetic itself, and a unit test compares it with `scalar::apply`. K1 is the only result for `slice.rs`, which Verus
does not verify.

Unsupported or avoided in the harnesses: symbolic allocation sizes and nested vectors, which exhaust
memory in CBMC. Every list therefore has a concrete length, and the harnesses together cover all
lengths. K1 lists each size, K4 has one harness for each number of targets, and K2 has one for each
number of edits. `k2_case_split_is_exhaustive` shows that none is missing. Kani checks sequential
execution only.

## Negative controls

`scripts/verify-controls.sh` copies the kernel to a temporary directory, breaks one rule, and
requires the matching proof to fail. A Kani control counts only if an assertion is violated; a
timeout, an exceeded bound or a compile error is a failure of the control. A Verus control must fail
in the named function. Production files are compared before and after. The violated
assertion, or the failed postcondition, is in `verification/results/counterexamples/`, with generated
inputs when Kani finds them within a short time limit.

For each control there is a concrete test in `verification/kani/src/regressions.rs`. It passes on the
production kernel and must fail on the mutation.

Examples: ignore the session, revision, handle, owner or a capability; accept divergent edits; treat a
partial batch as complete; allow a resend after a restart; let one delayed edge excuse its whole
strongly connected component; deny every request; accept equal ranks; skip the first edge.

## Coverage of the required clauses

| Clause | Where it is shown |
|---|---|
| K1 unique ids, endpoints, ordered slots, families, rejected inputs | `k1_three_nodes_three_wires`, `k1_two_nodes_two_wires`, `k1_other_sizes`: equality with a separate check, and a cover for each error |
| K2 reaches the target, keeps untouched fields, empty second diff | `k2_three_fields_*`, `k2_smaller_domains`; the count of edits equals the count of changed fields |
| K2 owned and compatible snapshots only | the owner, class and handle facts are in K4; K2 starts from equal key sets |
| K3 one-sided, identical, divergent | `k3_one_sided_identical_divergent` |
| K3 independent slots, protected fields | `k3_independent_slots_merge`, `k3_protected_pinned_and_masked` |
| K4 no unauthorized fresh write, valid request accepted | `k4_empty_plan_is_never_fresh`, `k4_one_target`, `k4_two_targets`: equivalence with the full list of facts |
| K4 replay adds no write, reused id rejected | `k4_replay_adds_no_write` |
| K5 partial, lost reply, no blind replay | `k5_base_needs_evidence_and_no_blind_resend` |
| K6 agreement with reachability, F13 | `k6_acceptance_matches_reachability`, `k6_delayed_edge_breaks_only_its_own_cycles`, `k6_all_delay_flags`, `k6_f13` |
| K7 numeric identities, including NaN, infinities, subnormal values and signed zeros | `k7_add_and_subtract_f32`, `k7_multiply_and_divide_f32`, `k7_f64`, `k7_i64`, `k7_nested_clamps`, `k7_unary_and_equal_operands`, `k7_floor_is_idempotent` |
| V1 truth table for arbitrary values | `merge_field`, `table_is_total_and_exclusive`, `encoding_preserves_table` |
| V1 preservation, convergence, mandatory conflict | `merged_value`, `resolve_field` |
| V2 source plus edits is the target, executable traversal | `diff_checked` over `diff_entries` and `apply_entries` |
| V2 no duplicate destination, no write to unchanged keys, empty self-diff | `sorted_edits_are_unique`, `sound_edits_skip_unchanged`, `diff_checked` |
| V3 implication, denial, acceptance | `decide`, `each_missing_predicate_denies`, `valid_request_is_accepted` |
| V3 replay and unknown outcomes are separate | `decide`: `Replay`, `ReusedId`, `ResolveFirst` |
| V4 every edge and node reference is examined | `check_ranks` (exact), `instantaneous` (nothing dropped) |
| V4 strict rank on every nonempty path, no cycle | `rank_increases`, `accepted_implies_acyclic`, `accept_temporal` |
| V4 self-loops, disconnected components | `self_loop_has_no_certificate`, `accepts_witness` (node 3 is isolated) |
| V5 nothing that is needed is removed | `live_set`, `check_live` (exact), `needs_are_live` |
| V5 dense, ordered, one-to-one identifiers | `renumber` |
| K8 same steps, same roundings | `k8_same_steps_same_roundings`, `k8_a_constant_minus_a_value`, `k8_one_sum_in_double` |
| K9 passes and recursion agree; ranges hold | `k9_passes_follow_the_documented_recursion`, `k9_two_passes_cover_what_can_happen` |
| K10 ownership of custom parameters and of first contents | `k10_nothing_of_a_person_is_lost_without_a_yes`, `k10_only_untouched_gifts_of_the_host_go` |
| V6 equal, stable, complete representatives; ambiguous edits | `share`, `best_is_unique`, `ambiguous_edit` |
| V7 exact passes, covering ranges | `demand`, `pass`, `left`, `demand_covers`, `pass_covers` |

## Results

Measured on Linux x86-64 with 32 threads.

| Part | Result |
|---|---|
| Verus | 139 obligations, 0 errors |
| Kani | 34 harnesses, about 140 s with 6 jobs; largest process about 4.4 GB, all together about 11 GB |
| Negative controls | 49 mutations, all refuted; 41 regressions pass on the production kernel |
| `scripts/verify-all.sh` | about 11 minutes with other jobs running, including the self-test |

## Trusted base

- Verus, its Z3, and the `vstd` specifications of `Vec`, slices and integer comparison.
- Kani, CBMC with its SAT solvers, and the Kani model of the standard library.
- rustc, and the `verus!` macros that erase proof code in ordinary builds. Kani and the regressions
  run the erased code, which checks this step within their bounds. The audit in
  `verification/run.py` rejects `admit`, `assume`, axioms, external or overridden bodies, unsafe
  code, `break` and `continue` (which a proof block could hide from the compiled loop) and
  conditional compilation in the kernel, and code outside `verus!` except in `slice.rs`.

## Adapters that are tested but not verified

  The one attribute for the verifier that it accepts is `#[verifier::opaque]`, which hides a definition from the solver and so can only make a proof harder.
- `canon::Interner` maps JSON values to integers. V1 to V3 need it to be injective within one
  decision. It never returns 0, which `decide` treats as an identity that was not observed.
  Values are equal when their RFC 8785 text is equal: `2` and `2.0` are one value, and so are `-0.0`
  and `0.0`. Integers beyond 2^53 keep all digits. A float that large may share its text with a
  different integer, because floats print their shortest form.
- `plan/build.rs` builds the two aligned key sequences for V2, and `sync/fields.rs` the facts for V1. Choosing the
  fields happens there and in `sync/merge.rs`. `sync/fields.rs` passes an unobserved live field as unchanged, so a field missing
  from the snapshot never counts as an edit, and the theorem says nothing about its real value.
- `client/authorize.rs` collects the facts for V3 from host replies. The theorem assumes that they are true. It
  cannot show that a host reports its handles, owners or capabilities correctly.
- `validate.rs` and `graph/check.rs` extract dependencies for V4, and `flow.rs` gives operators and their driven
  parameters a number each. V4 and K6 speak of any numbered places, so they hold for these without a change. Which
  dependency is delayed comes from state cells, from `delayed_params` in the adapter file and from `delays` in the
  contracts; which part of an operator a reference reads comes from `reads` there. A dependency they miss, or a wrong
  mark, is outside the theorem. A random test in `tests/temporal.rs` compares the extraction with a plain search.
- `journal.rs` makes entries durable and translates replies to journal events.
- `graph/check.rs` maps nodes and wires to K1 rows, with unknown catalog facts as `UNKNOWN`.

## Not claimed

- Floating-point behavior of TouchDesigner or of the CPU model.
- Dependencies hidden in Python, expressions, paths or opaque operators.
- Atomicity in the host. The theorems require the capability; they do not provide it.
- Cook order and timing, state persistence, Windows behavior, or a real MCP server.
- Termination of the protocol, or correctness of the compiler as a whole.
