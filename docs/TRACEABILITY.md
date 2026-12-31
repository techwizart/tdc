# Stage A traceability

Evidence kinds. **T** test in this repository. **O** independent oracle or generated evidence. **K** bounded Kani result.
**V** general Verus theorem. **M** modeled on the simulated host. **L** live check pending.
Assumption sources: *schema* (Windows catalog; the macOS catalog is a regression fixture), *adapter* (`schemas/adapters/stage-a.json`), *model* (this repository's simulator). No entry
relies on a live observation. Tests are written `file::name`: those of `tests/` run with `cargo test --test suite file::name`,
those of `crates/tdc-schema/tests/` with `cargo test -p tdc-schema --test file name`. A test checks that every name in this file exists. Proof IDs are explained in [VERIFICATION.md](VERIFICATION.md).

## A0: schema and toolchain (sections 6, 8)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Reproduce the reference catalogs (`tdl schema counts` prints their size) | `tools/schema/generate.sh`, `crates/tdc-schema/src/schema/import.rs` | T `schema::f01_counts_match_the_fixture_and_an_independent_count`; the script checks that no field, hint, group or menu of the reference is lost | L: which declared operators exist at run time |
| Switch platforms without rebuilding; platform is part of the key | `crates/tdc-schema/src/registry.rs`, `schemas/default.json` | T `platforms::one_binary_builds_the_same_network_for_both_platforms`, `platforms::a_manifest_selects_the_platform_per_target`, `platforms::the_platform_difference_is_exactly_known` | |
| Operators only in data: constructors, lowering, models, code rules | `crates/tdc-schema/src/rules.rs`, `schemas/adapters/stage-a.json` | T `platforms::production_code_names_no_operator_count_or_platform`, `platforms::a_new_catalog_and_renamed_operators_need_no_new_compiler`, `platforms::bad_schema_directories_are_refused` | |
| A host on another platform is refused | `crates/tdc-sync/src/plan.rs` | T `platforms::a_host_on_another_platform_is_refused` | L: whether a host reports its platform |
| Every menu of the help is read; names, labels and texts stay apart; conflicts are written down | `tools/schema/extract/`, `schema/import/menus.rs` | T `imported::a_list_that_stands_there_twice_is_one_list`, `imported::lists_that_differ_are_joined`, `imported::one_name_for_several_items_is_kept_and_reported`, `imported::neighbours_of_the_same_line_are_no_items`, `imported::a_missing_menu_is_taken_from_classes_that_agree`, `extract::the_extractor_reads_files_and_gives_the_same_bytes_twice`, `schema::menus_that_the_help_lists_twice_or_unclearly_are_known` | L: names that the help lacks |
| A text with a menu takes every text; an open menu never refuses | `native/parameter.rs`, `tdxn/strict.rs` | T `schema::a_text_with_a_menu_takes_every_text`, `schema::an_open_menu_never_refuses` (every menu of the catalog) | |
| Facts of another build or platform only warn and say so | `schema.rs` `takes`, `learning.rs` `Ports::fill`, `schema/adapters.rs`, `resolve/contracts.rs`, `validate.rs` `ports` | T `schema::ports_of_another_build_or_platform_only_warn`, `schema::an_adapter_supports_no_build_because_its_number_was_added`, `corrections::corrections_belong_to_builds_and_leave_the_fingerprint_alone` | L: ports of 2025.33550 |
| Hints stay hints, unknown stays unknown | `crates/tdc-schema/src/schema/import.rs`, `crates/tdc-compiler/src/native/parameter.rs` | T `schema::imported_facts_are_hints_and_menus_stay_open`, `schema::range_and_port_hints_do_not_reject`, `schema::unknown_facts_are_recorded_and_strict_mode_refuses_them` | L: real menus and ranges |
| Unknown default is neither a value nor a reset | `crates/tdc-sync/src/plan.rs` | T `schema::an_unknown_default_is_neither_a_value_nor_a_reset` | |
| A new build needs only its files: `generate`, `diff`, `audit`, `lock`; two builds side by side, no new compiler, no other program | `tdc-cli/src/command/generate.rs`, `command/upgrade.rs`, `tools/schema/extract/` | T `upgrade::an_unknown_build_needs_only_its_files`, `upgrade::a_change_that_concerns_the_program_is_named`, `upgrade::rules_that_do_not_hold_for_a_build_are_left_out_and_named`, `upgrade::a_folder_that_does_not_say_what_it_is_needs_an_option`, `upgrade::a_new_project_takes_its_own_copy`, `upgrade::a_real_installation_goes_the_same_way` (needs a copy of an installation) | L: version in the program file of Windows and macOS |
| The same files give the same bytes | `tools/schema/extract/`, `schema/import.rs` | T `upgrade::the_same_files_give_the_same_bytes_wherever_they_lie` | |
| Descriptions stand apart, once, in no fingerprint, and nothing needs them | `schema/texts.rs`, `show.rs`, `lsp/help.rs` | T `imported::descriptions_stand_apart_and_equal_ones_once`, `imported::a_better_description_changes_no_fingerprint`, `upgrade::texts_are_shown_and_found_and_never_needed`, `upgrade::the_editor_shows_what_the_help_says` | |
| Answers of a running TouchDesigner fill gaps, replace only what the help says, and close a menu only with the help; the same answers again change nothing | `learned.rs` | T `learned::a_touchdesigner_that_agrees_gives_no_conflict_and_closes_what_the_help_lists`, `learned::gaps_are_filled_and_declarations_stay`, `menus::a_numbered_list_is_no_news_and_its_limit_is_a_fact`, `learned::numbers_of_connectors_find_mistakes_offline`, `learned::an_answer_replaces_what_the_help_says`, `menus::a_menu_holds_what_touchdesigner_offers_and_the_help_only_adds_a_question`, `menus::suggestions_of_a_text_stay_and_are_as_sure_as_the_weakest`, `learned::numbers_are_compared_with_the_precision_of_their_parameter`, `learned::lines_are_those_of_the_parameter_window`, `learned::a_parameter_that_only_touchdesigner_names_is_news_and_no_conflict`, `learned::merging_again_changes_nothing`; `test_learn.py` | live run |
| What TouchDesigner has and does not show is kept apart with all that is known; hidden, read-only and missing are told apart; no program and no fingerprint depends on it | `learned.rs` `class`, `Class::hidden`, `resolve/states.rs` `status`, `command/schema.rs` `inspect` | T `learned::hidden_parameters_stand_apart_with_what_is_known`, `learned::the_shipped_catalog_loses_no_hidden_parameter`, `schema::what_a_fingerprint_leaves_out_decides_nothing` | whether a hidden parameter still does anything |
| Every fact of the declarations and of the answers reaches the catalog, or the catalog says why not; `schema audit` names the rest | `learned/losses.rs` `unexplained`, `command/enrich.rs` `sources` | T `audit::whatever_was_said_is_kept_or_explained`, `audit::every_kind_of_loss_is_found`, `audit::the_audit_names_what_got_lost`, `audit::a_loss_of_the_last_digit_is_found_where_the_parameter_can_hold_it`, `audit::every_measured_fact_names_the_touchdesigner_of_its_own_catalog`, `learned::merging_again_changes_nothing`, `learned::learning_again_changes_nothing_on_any_catalog` | none |
| What the compiler, `schema show`, `schema inspect` and the audit say follows from the facts of each shipped catalog | `resolve/values.rs`, `show.rs`, `command/schema.rs` | T `schema::verdicts_follow_from_the_facts_on_every_shipped_catalog`, `schema::every_fact_of_a_shipped_catalog_is_shown`, `schema::examples_stay_the_same_and_inspection_says_what_the_catalog_has`, `audit::audit_inspection_and_compiler_agree_about_every_parameter`, `schema::the_way_to_a_fingerprint_stays_the_same` | none |
| A menu is complete by the evidence about its parameter, whatever has to be asked before its operator is made | `learned.rs` `may_grow`, `menu`; `grows` in `learning.json` | T `menus::the_same_evidence_judges_a_menu_the_same_on_every_class` (every menu of the catalog), `menus::a_menu_that_may_grow_stays_open_on_every_class`, `learned::only_harmless_operators_are_made_unasked`; `test_learn.py` | menus that change and of which neither the list nor the help says so |
| What a TouchDesigner says about a menu reaches the compiler or is named as dynamic; names of fonts, devices and computers stay out | `shapes.py` `detail`, `learned.rs` `portable`, `menu` | T `menus::what_touchdesigner_says_about_a_menu_reaches_the_compiler_or_is_named_as_dynamic`, `menus::every_menu_of_an_operator_that_was_asked_is_known_or_dynamic`; `test_learn.py` `test_real_answers_about_menus_arrive_whole_and_are_kept_as_far_as_they_are_facts`; both read `tests/fixtures/bridge/menus.json` | defaults that an expression gives; when a parameter is switched off |
| A text stays in the answers only if the help or an accepted answer for such a parameter has it; known items of a menu stay without the private ones; what was left out and what differs are told apart | `learned.rs` `Public`, `settle`; `learning.rs` `review`; `resolve/states.rs` | T `menus::a_reviewed_text_counts_only_for_its_parameter`, `menus::a_menu_with_a_private_item_keeps_the_others_and_stays_open`, `audit::a_fact_that_was_left_out_is_told_apart_from_one_that_differs`, `learned::shipped_answers_hold_facts_about_operators_and_nothing_about_a_computer`; `menus.json` on both sides; `lsp::a_menu_without_names_and_a_fact_that_was_left_out_are_explained` | a list of known words can still depend on the computer |
| A menu has numbers only where a review of this build and platform and the answer agree; a number above the highest is no confirmed item | `learned.rs` `menu`; `numbered` in `learning.json`; `values.rs` `item` | T `menus::a_menu_has_numbers_only_where_a_review_and_the_answer_agree` | what TouchDesigner does with a higher number |
| A type that no file defines is known by answers that agree about its name, and `Par` alone never by the answer about another parameter | `learned.rs` `define`, `declarations.py` `read` | T `learned::one_declared_type_name_is_one_type_in_every_answer`, `learned::a_type_that_no_file_defines_gets_its_meaning_from_the_answers`, `learned::answers_that_do_not_agree_or_say_too_little_define_no_type`, `learned::every_shipped_catalog_says_why_a_type_is_not_known`, `extract::a_type_without_a_definition_stays_what_the_files_write` | parameters that are only `Par` on operators that nobody asked |
| What a difference means is typed and never read from its message; audit, inspection and compiler agree about every property | `schema/discrepancy.rs`, `resolve/findings.rs`, `resolve/states.rs`, `schema/coverage.rs` | T `audit::what_a_difference_means_is_not_read_from_its_words`, `audit::every_property_has_the_state_that_its_evidence_gives`, `audit::coverage_counts_everything_once_and_apart_for_operators_that_were_asked`, `audit::audit_inspection_and_compiler_agree_about_every_parameter` | whether an answer was left out because two operators differed or because it belongs to a computer: the file does not say |
| Contracts of the adapter promise no input that a TouchDesigner refused | `learned.rs` `contradictions`, `gen_adapters.py` | T `learned::contracts_agree_with_the_inputs_that_were_counted` | builds that nobody asked |
| They belong to one build, and labels decide nothing | `learned.rs` `resolve`, `schema.rs` `fingerprint` | T `learned::labels_decide_nothing_and_the_file_is_always_the_same`; `test_learn.py` `test_the_answers_of_another_build_never_get_in` | |
| A catalog follows from the declarations and all answers alone, in every order; a replaced answer leaves nothing, and a preview is what `--write` makes | `learned.rs` `resolve`, `command/enrich.rs` `with` | T `learned::a_replaced_answer_leaves_nothing_behind`, `learned::merging_again_changes_nothing`, `learned::learning_again_changes_nothing_on_any_catalog`; `test_learn.py` `test_a_preview_is_what_the_catalog_becomes`, `test_a_preview_judges_a_changed_type_by_the_new_answers` | contracts that change after an answer was noted: it has to be asked again |
| A catalog with answers is never replaced without them, and an audit claims nothing about sources that are not there | `schema.rs` `is_enriched`, `load_declared`, `learned.rs` `beside`, `command/enrich.rs` `sources`, `command/generate.rs` | T `learned::a_catalog_without_its_sources_works_and_is_never_replaced`, `learned::sources_that_cannot_be_used_are_named_and_older_answers_are_taken_in`, `upgrade::generating_never_drops_answers_and_changes_nothing_when_it_fails` | answers that somebody removes from the file by hand count as removed |
| Commands that only use a catalog read one file; it is what follows from its sources, also after an interrupted write or a new generation | `schema.rs` `load`, `learned.rs` `files`, `command/enrich.rs` `accept`, `command/generate.rs` | T `learned::every_shipped_catalog_is_what_follows_from_its_sources`, `learned::an_interrupted_write_leaves_a_whole_catalog_and_is_finished_later`, `learned::a_new_project_takes_the_answers_along`, `upgrade::generating_again_keeps_the_answers`, `upgrade::an_interrupted_generation_is_finished_by_the_same_command` | a source that somebody edits by hand: only `schema audit` notices |
| Shipped answers hold nothing about a computer, and a catalog with files of another build says so | `learned.rs` `portable`, `import.rs` `labelled`, `command/generate.rs` `another_platform` | T `learned::shipped_answers_hold_facts_about_operators_and_nothing_about_a_computer`, `learned::every_shipped_catalog_is_made_from_the_files_of_its_own_build`, `upgrade::a_folder_that_does_not_say_what_it_is_needs_an_option`, `upgrade::files_of_another_platform_are_doubted_if_a_catalog_has_the_same_declarations` | the names of a computer or a person that look like a word |
| A class that TouchDesigner has and does not list is made out of another operator, and its shared values are no facts; no approval is left out; numbers of inputs need no operator and name no plugin | `shapes.py` `sample`, `_turned`, `classes`; `learned.rs` `counted`; `except` in `learning.json` | T `learned::counted_inputs_belong_to_every_class_and_to_one_build`, `learned::a_reviewed_exception_is_only_about_its_own_reason`, `learned::a_sign_for_a_tab_is_no_path`; `test_learn.py` `test_a_class_that_nobody_can_create_is_made_out_of_another_operator`, `test_such_an_operator_goes_also_after_a_failure`, `test_neither_way_leads_around_an_approval_or_an_unsupported_class`, `test_the_numbers_of_inputs_come_without_an_operator` | live run |
| An operator that TouchDesigner refuses to make is named by `check` and stops a plan; one that nobody tried is neither | `shapes.py` `sample`, `Observed::refused`, `resolve/values.rs` `creates`, `refused`, `plan/build.rs` `create` | T `learned::an_operator_that_nobody_can_make_is_named_before_a_deployment`; `test_learn.py` `test_a_class_that_nobody_can_create_is_made_out_of_another_operator`, `test_where_nobody_tried_the_bridge_still_refuses`, `test_an_unlisted_class_that_can_be_created_is_no_refused_one` | live run |
| Numbers of inputs survive when operators fail, the connection breaks or an older bridge answers | `command/enrich.rs` `with`, `ask` | T `test_learn.py` `test_the_numbers_of_inputs_survive_when_no_operator_answers`, `test_waiting_numbers_survive_a_lost_connection_and_an_older_bridge` | none |
| Only harmless operators are made unasked, only in the bridge, and none stays | `learning.rs` `creations`, `shapes.py` `pen`, `clean`, `detail` | T `learned::only_harmless_operators_are_made_unasked`; `test_learn.py` `test_nothing_else_is_touched_and_nothing_stays`, `test_an_operator_that_fails_is_removed_and_reported_once`, `test_a_broken_connection_costs_no_answer`, `test_a_class_that_never_answers_does_not_block_the_others`, `test_a_question_without_an_answer_is_not_repeated` | live run |
| Plugins follow the same rule; the bridge makes nothing without `create:CLASS`, and nothing before build and platform agree | `command/learn/plugins.rs` `learn`, `runtime.py` `_classes` | T `test_learn.py` `test_a_class_that_the_catalog_lacks_is_not_made_on_another_build`, `test_without_names_only_plugins_of_the_project_are_made`, `test_the_bridge_makes_nothing_without_a_yes` | live run |
| No other command about declarations or programs asks TouchDesigner | `command/enrich.rs` | T `test_learn.py` `test_only_learning_asks_touchdesigner` | |
| Only `generate` starts an interpreter, with the scripts of `tdl` alone | `tdc-cli/src/extract.rs` | T `foreign::no_code_path_can_execute_foreign_code`, `foreign::only_generate_starts_an_interpreter` | |
| The lock file pins every fact that decides what is accepted; one that lacks a part is refused | `tdc-cli/src/project/lock.rs`, `resolve.rs` `facts` | T `cli::the_lock_pins_every_fact_that_decides_what_is_accepted`, `cli::corrections_reach_every_command` | |
| Second catalog as data; diff of classes, menus, fields, units, defaults | `schema::diff` | T `schema::synthetic_v2_loads_as_data_and_the_diff_names_each_change` (synthetic) | |
| Target mismatch blocks | `crates/tdc-sync/src/plan/build.rs`, `crates/tdc-cli/src/project/lock.rs` | T `schema::a_graph_for_another_target_cannot_be_planned`, `cli::a_changed_catalog_is_caught_by_the_lock` | |
| Stable fingerprints, malformed input | `crates/tdc-schema/src/schema.rs`, `crates/tdc-schema/src/schema/adapters.rs`, `crates/tdc-schema/src/canon.rs` | T `schema::fingerprints_survive_reload_and_key_order`, `schema::a_better_text_is_no_other_fact`, `schema::malformed_catalogs_and_adapters_are_rejected` | |
| A fingerprint covers what a program can depend on, and nothing that only explains; `schema diff` names each such change | `schema.rs` `fingerprint`, `schema/adapters.rs` `facts`, `resolve.rs` `facts`, `schema/diff.rs` | T `schema::every_change_of_a_fingerprint_is_named_and_an_explanation_changes_none`, `schema::rules_change_a_digest_and_their_explanations_do_not`, `schema::what_a_fingerprint_leaves_out_decides_nothing`, `cli::the_lock_pins_every_fact_that_decides_what_is_accepted` | none |

## A1 and A2: vertical slice (sections 1.1, 3.1, 7.1)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Lossless CST, UTF-8 spans, CRLF, comments | `crates/tdc-syntax/src/syntax.rs` | T `acceptance::every_fixture_is_covered` (F02) | |
| Stage example and rejected variants with distinct codes | `crates/tdc-compiler/src/check.rs`, `crates/tdc-compiler/src/native.rs` | T `language::stage_compiles_in_source_order`, `language::rejected_programs_have_distinct_codes` | |
| Native graph validity | `kernel::slice`, `crates/tdc-ir/src/graph/check.rs` | K K1; T `tdxn::semantic_check_rejects_what_the_schema_accepts` | |
| TDXN 2.2 output, schema and semantic checks | `crates/tdc-sync/src/tdxn.rs`, `crates/tdc-sync/src/tdxn/strict.rs`, `tools/check_tdxn.py` | T `tdxn::stage_documents_equal_the_fixtures`, `cli::emitted_tdxn_matches_the_fixture`; O second validator in Python | L: import by a real server |
| Exactly one SetParam 2 to 3, then an empty plan | `crates/tdc-sync/src/plan/build.rs`, `kernel::edits` | T `cli::plan_against_a_document_is_the_fixture_edit`; K K2; V V2 | |
| Synthetic identity is explicit | `crates/tdc-sync/src/tdxn.rs`, `crates/tdc-sync/src/client/authorize.rs` | T `acceptance::changes_from_the_document_need_a_real_snapshot` | |
| Deterministic build in different layouts | `crates/tdc-schema/src/canon.rs`, `crates/tdc-backend/src/lower.rs` | T `cli::build_is_deterministic_and_layout_independent`, `semantics::layout_and_names_of_definitions_do_not_change_the_native_graph` | |

## A3: client and protocol (sections 12.5, 12.6)

Everything in this table is M: it ran against the simulated host over MCP messages.

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Transport boundary, capability discovery, malformed replies | `crates/tdc-sync/src/mcp.rs`, `crates/tdc-sync/src/mcp/http.rs`, `crates/tdc-sync/src/client.rs`, `crates/tdc-sync/src/client/profile.rs` | T `protocol::malformed_servers_are_rejected`, `protocol::unusable_replies_are_unknown_not_success`, `protocol::http_transport_reads_json_and_event_streams` | L |
| Fresh write only with session, revision, identity, owner, capability, approval | `kernel::authz` | V V3; K K4; T `protocol::f07_and_f25_changed_network_is_stale`, `protocol::f24_substituted_object_is_not_written`, `protocol::f27_stale_session_and_unconfirmed_owner`, `protocol::approval_covers_one_exact_plan` | L: which guarantees a real host gives |
| Change between client check and write | `crates/tdc-sync/src/mock.rs` | T `protocol::a_race_after_the_client_check_is_stopped_by_the_host` | L: atomicity in a host |
| A request that ended keeps only id, hash, phase and receipt; all others keep every line; a crash leaves the old or the new journal | `crates/tdc-sync/src/journal.rs` `load` | T `protocol::a_request_that_ended_keeps_one_line_and_every_other_one_keeps_all`, `protocol::a_crash_around_the_replacement_leaves_a_valid_journal`, `protocol::a_journal_that_cannot_be_replaced_goes_on_as_it_is`, `protocol::many_at_once_lose_no_request_while_the_journal_is_replaced`, `protocol::an_open_request_beside_ended_ones_is_still_recovered` | Windows |
| Durable journal, lost replies, restart, no blind retry | `kernel::journal`, `crates/tdc-sync/src/journal.rs` | K K5; T `protocol::crash_points_never_lose_or_repeat_a_write`, `protocol::f12_lost_reply_is_resolved_by_status_and_snapshot`, `protocol::f38_ambiguous_timeout_stays_unknown`, `protocol::damaged_journal_and_second_process_are_refused` | L |
| Replay and reused IDs | `kernel::authz`, `crates/tdc-sync/src/client/authorize.rs`, `crates/tdc-sync/src/client/request.rs` | T `protocol::f22_replay_returns_the_receipt_without_writes`, `protocol::f23_reused_id_with_another_plan` | L |
| Partial batch and read-back mismatch keep the old base | `crates/tdc-sync/src/client/request.rs` | T `protocol::f26_partial_batch_and_read_back_mismatch` | L |
| Occupied root, incomplete snapshot, missing guarantees | `crates/tdc-sync/src/client/authorize.rs`, `crates/tdc-sync/src/client/change.rs`, `crates/tdc-sync/src/plan/build.rs` | T `protocol::f36_occupied_root_is_not_imported_into`, `protocol::f36_no_request_asks_for_a_destructive_import`, `protocol::partial_snapshots_do_not_allow_writes`, `protocol::f37_no_write_without_host_guarantees` | L |
| Embody arguments | `client::embody_calls` | T `protocol::single_edit_maps_to_the_reviewed_embody_call` | L: never sent |
| Mutations off by default | `crates/tdc-cli/src/project/manifest.rs` | T `cli::writes_are_disabled_by_default` | |
| F28 | none | none | L only. `acceptance::scalar_sanity_for_the_stage_example` is arithmetic, not F28 |

## A4: language and CPU model (sections 3, 4, 7, 11.1)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Evaluation once, left to right, sharing | `crates/tdc-compiler/src/elab.rs`, `crates/tdc-compiler/src/elab/forms.rs` | T `semantics::arguments_are_evaluated_once_from_left_to_right`, `language::cube_shares_one_envelope_and_computes_sizes` | |
| F32 rounding, literals, overflow | `crates/tdc-types/src/scalar.rs` | T `semantics::every_operation_rounds_to_f32_and_folds_from_the_left`, `semantics::literals_take_the_expected_type_and_report_lost_digits`, `semantics::integer_overflow_and_division_by_zero_are_errors` | L: TD arithmetic |
| Units and time domains | `crates/tdc-types/src/types.rs`, `crates/tdc-compiler/src/builtins/units.rs`, `crates/tdc-compiler/src/builtins/signals.rs` | T `semantics::units_do_not_mix`, `semantics::time_domains_need_an_explicit_resample` | |
| if, select, records, vectors, joins | `crates/tdc-compiler/src/check/forms.rs`, `crates/tdc-compiler/src/check/fit.rs`, `crates/tdc-compiler/src/elab/forms.rs` | T `semantics::select_keeps_both_branches_and_if_keeps_one`, `semantics::vectors_records_and_joins`, `language::static_if_types_both_branches_but_elaborates_one` | |
| Recursion, static loop size | `crates/tdc-compiler/src/check.rs`, `crates/tdc-compiler/src/check/forms.rs` | T `acceptance::every_fixture_is_covered` (F03, F30) | |
| Stable instance, state and loop identity | `crates/tdc-compiler/src/elab.rs`, `crates/tdc-compiler/src/elab/forms.rs`, `crates/tdc-compiler/src/elab/finish.rs` | T `semantics::f29_calls_are_identified_by_their_binder`, `semantics::f40_equal_loop_keys_stay_apart_and_survive_reordering`, `language::wall_has_twelve_stable_columns` | |
| Lag, pulse, restart, demand | `crates/tdc-simulator/src/sim.rs` | T `semantics::f32_lag_pulse_restart_and_initial_value`, `semantics::only_the_demanded_part_is_evaluated` | L: lagCHOP |
| One coefficient is one field | `crates/tdc-backend/src/lower/values.rs` | T `semantics::f05_a_coefficient_change_is_one_field`, `sync::cube_coefficient_changes_one_field` | L |
| Origins in both directions, many to many | `crates/tdc-ir/src/graph.rs`, `crates/tdc-backend/src/lower.rs` | T `semantics::origins_answer_both_directions`, `semantics::origins_are_many_to_many`, `semantics::an_edit_has_no_inverse_unless_one_literal_explains_it`, `cli::explain_works_in_both_directions` | |

## A5: import and synchronization (sections 12.1 to 12.4, 12.7)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Field decision table | `kernel::merge` | V V1; K K3; T `sync::divergent_edit_conflicts_and_each_choice_works` | |
| Inheritance, pin, release, masking | `crates/tdc-sync/src/sync/fields.rs`, `crates/tdc-sync/src/sync/overrides.rs` | T `sync::restoring_a_value_restores_inheritance`, `sync::a_pin_survives_program_changes`, `sync::a_released_field_belongs_to_the_user`, `sync::source_change_under_an_override_is_visible` | |
| A parameter that leaves the program goes back to its default, and nothing else does | `crates/tdc-sync/src/sync/merge.rs` `take_back`, `untouched` | T `sync::a_parameter_that_the_program_stops_setting_goes_back_to_its_default`, `sync::what_a_person_did_is_not_reset_with_the_program`, `sync::values_that_the_program_never_set_stay`, `sync::a_reset_asks_like_any_change_of_the_same_parameter`, `sync::a_reset_is_announced_with_the_value_that_goes`; `test_cli.py` `test_a_value_that_leaves_the_program_goes_back_to_its_default`, `test_round.py` `test_an_imported_program_takes_back_only_what_it_sets` | L: `Par.reset` in a real host |
| Slots, renames, tombstones, deletion evidence | `crates/tdc-sync/src/sync/merge.rs` | T `sync::independent_slots_merge_and_equal_slots_conflict`, `sync::renames_keep_identity_and_substitutions_do_not`, `sync::manual_deletion_becomes_a_tombstone_and_partial_snapshots_prove_nothing`, `sync::deletion_needs_evidence` | L: identity in a real host |
| What was deleted by hand comes back with its contents and with what the deletion took from its readers, and other edits stay | `crates/tdc-sync/src/sync/restore.rs` | T `histories::histories_agree_with_the_reference_model`; `test_restore.py` | L: what TouchDesigner cuts at a deletion |
| A project gives only `delete` and `state` in advance; everything else still stops the whole send, and the answer says what came from the project | `project/manifest.rs` `InAdvance`, `client/change.rs` `approve`, `command/plan.rs` | T `cli::a_project_approves_only_two_kinds_in_advance`; `test_cli.py` `test_a_project_may_approve_removals_in_advance`, `test_controls.py` `test_what_only_the_bridge_knows_is_approved_in_advance_as_well`, `test_tox.py` `test_code_is_never_approved_in_advance` | none |
| State changes need approval | `crates/tdc-sync/src/plan/state.rs` | T `sync::state_changes_need_approval` | L: retention |
| Generated edit histories against a separate reference model | `tests/histories.rs` | O `histories::extended_histories`, `histories::saved_histories_stay_fixed` | |
| Import, opaque preservation, deterministic re-export | `crates/tdc-sync/src/import.rs`, `crates/tdc-sync/src/import/read.rs`, `crates/tdc-sync/src/tdxn.rs`, `crates/tdc-sync/src/tdxn/read.rs` | T `tdxn::documents_survive_reading_and_the_second_round_is_a_fixed_point`, `tdxn::unknown_and_opaque_data_stays_in_the_overlay`, `cli::import_and_reuse` | L: real projects |
| Write-back of one literal | `crates/tdc-sync/src/writeback.rs` | T `cli::full_cycle_with_conflict_pin_and_release`; `scripts/e2e.sh` | |

## A6: time and REPL (sections 7.3, 13)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| A possible cycle through an operator outside the program is reported; strict mode refuses it | `crates/tdc-ir/src/validate.rs` | T `temporal::a_cycle_through_an_external_operator_is_not_excluded` | L |
| No instantaneous cycle, all references counted | `kernel::rank`, `crates/tdc-ir/src/flow.rs`, `crates/tdc-ir/src/validate.rs` | V V4; K K6; T `temporal::f13_a_delayed_edge_does_not_excuse_another_cycle`, `temporal::every_kind_of_reference_counts_as_an_edge` | L: which edges delay |
| Simultaneous commit, initial values, reset | `crates/tdc-simulator/src/sim.rs` | T `temporal::f14_both_cells_read_the_previous_tick`, `temporal::undemanded_state_is_held_and_reset_restarts_it`, `temporal::state_moves_to_a_compatible_program_only` | L: feedbackTOP |
| Effect order | `crates/tdc-ir/src/validate.rs` | T `temporal::f39_external_writes_need_an_order` | |
| Bounded regions | `crates/tdc-compiler/src/check/forms.rs`, `crates/tdc-compiler/src/elab/forms.rs`, `crates/tdc-simulator/src/sim.rs` | T `temporal::iterate_runs_within_its_bound`, `temporal::iterate_has_no_native_backend` | no native backend |
| REPL with failed redefinitions, plan, apply, undo | `crates/tdc-cli/src/repl.rs`, `crates/tdc-cli/src/repl/attached.rs` | T `cli::repl_session_with_failed_redefinition`, `cli::repl_plans_and_applies_on_the_simulated_host` | |

## A7 and A8: code, modules, macros (sections 5, 9)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Drivers compared by mode and text | `crates/tdc-ir/src/graph.rs`, `crates/tdc-sync/src/sync/fields.rs` | T `sync::drivers_are_compared_by_mode_and_text` | L: export and bind |
| External text conflicts, unknown consumers | `crates/tdc-sync/src/plan/build.rs`, `crates/tdc-sync/src/sync/merge.rs` | T `sync::external_text_conflicts_and_unknown_consumers_block` | |
| Code never appears through constants or import | `crates/tdc-backend/src/lower.rs`, `crates/tdc-sync/src/import/read.rs` | T `tdxn::constant_strings_never_become_code`, `tdxn::code_is_kept_as_observed_and_never_printed` | |
| Policy after expansion and after lowering | `crates/tdc-backend/src/lower/policy.rs`, `crates/tdc-backend/src/lower/operators.rs`, `crates/tdc-sync/src/plan/approvals.rs` | T `foreign::f15_each_level_permits_what_it_names`, `foreign::native_constructors_cannot_smuggle_code`, `foreign::policy_holds_for_the_plan_as_well` | |
| Four parameter modes, one writer | `crates/tdc-ir/src/graph.rs` | T `foreign::four_drivers_stay_distinct_through_a_host`, `foreign::a_driver_kind_is_never_guessed_from_a_value` | L |
| Typed expressions, escaping, renames, units | `crates/tdc-compiler/src/expression.rs`, `crates/tdc-ir/src/graph.rs` | T `foreign::td_expr_accepts_only_its_small_grammar`, `foreign::names_in_generated_text_are_escaped`, `foreign::a_renamed_source_is_printed_again`, `foreign::units_of_expression_targets_must_be_set` | L: evaluation |
| Declared files, includes, paths, exact bytes | `crates/tdc-backend/src/lower/policy.rs`, `crates/tdc-backend/src/lower/source.rs` | T `foreign::an_asset_needs_a_rule_and_its_pinned_bytes`, `foreign::needed_files_are_listed_checked_and_delivered_as_operators`, `foreign::asset_paths_stay_inside_the_project`, `foreign::asset_bytes_are_kept` | |
| Shaders, Python and extensions in ordinary operators | `native/parameter.rs` `blocks`, `lower/operators.rs` `listed` | T `foreign::shader_operators_take_their_code_and_uniforms_as_parameters`, `foreign::python_lives_in_ordinary_operators`, `foreign::native_constructors_cannot_smuggle_code`; `test_operators.py` | L: compilation and callbacks |
| Nothing goes that code may name; what code reads is not known | `compiler.rs` `cautious`, `validate.rs` `unknown_facts` | T `foreign::the_optimizer_keeps_what_code_may_name`, `temporal::effects_are_not_lost_in_loops_or_unused_names` | names that a text puts together |
| Data files become part of the source | `expand.rs` `data`, `project.rs` `Roots::data` | T `language::a_data_file_stands_for_what_it_holds`; `test_code.py` | |
| No box covers another one, groups hold what is theirs, parallel operators share a column, a control source stands before its readers, and the same graph gives the same layout | `tdc-layout` | T `random_graphs_keep_every_rule` and the others in `crates/tdc-layout/tests/arrange.rs` | read-only on 1,797 networks of a real TouchDesigner |
| `tdl arrange` changes nothing but places, moves only what still stands where it was seen, and puts everything back | `command/arrange.rs`, `networks.rs`, `networks.py` | T `test_arrange.py` Arrange | live run |
| `send` leaves a network alone in which a person moved something | `layout.rs` `keep`, `command/send.rs` `seen` | T `test_arrange.py` Kept | none |
| No picture is an error and leaves no older file; a larger image is scaled down, with both sizes in the answer | `command/host.rs` `observe`, `reading.py` `_picture` | T `test_cli.py` `test_no_picture_is_an_error_and_leaves_no_older_one`, `test_a_larger_image_is_scaled_down`, `test_an_older_bridge_is_told_apart` | 2025.33230, with the code of the bridge run there |
| Values for a look come back whatever happens, one wrong value refuses all, and no plan, base or journal knows of them | `trial.py`, `command/trial.rs` | T `test_trial.py` | 2025.33230: the whole command, and refusing with `trial.py` run there; not yet the deadline, the save and the stop |
| Several pictures keep what is finished and have the frame of each; the rate counts only what an operator did by itself, without the work of the bridge | `command/series.rs`, `reading.py` `count` | T `test_series.py` | 2025.33230: counters, and that a look cooks nothing, with `reading.py` run there; not yet the whole command |
| An exception in a callback is an error of `verify`, told once; an older bridge that cannot tell is no success | `reading.py` `script_errors`, `verify.rs` `problems` | T `test_operators.py` `test_an_exception_in_a_callback_is_an_error`, `test_silence_of_an_older_bridge_is_no_success` | 2025.33230, with the code of the bridge run there |
| Advice for a control in the place of a plain value works | `check/fit.rs` | T `interfaces::a_control_for_a_function_is_answered_with_what_works` | |
| `tdl explain` lists every word that the compiler takes, from its own tables | `lsp/words.rs` `list`, `expression.rs` `WORDS`, `native.rs` `COMPONENT` | T `the_list_has_every_word_that_the_compiler_takes_with_a_description` in `words.rs`, `cli::explain_without_a_subject_lists_the_language` | |
| A note says what the source of its own network says, in every file; nothing overlaps, and sorting changes only places | `layout.rs`, `compiler.rs` `texts`, `components` | `layout::each_network_is_named_by_the_file_and_the_form_that_it_is_written_in`, `layout::instances_of_functions_and_macros_are_told_apart`, `layout::comments_group_without_empty_lines_and_names_speak_without_comments`, `layout::a_note_keeps_its_key_when_others_come_and_go`, `layout::a_note_that_only_repeats_the_name_of_a_component_is_left_out`, `layout::texts_stand_below_the_one_operator_that_reads_them`, `layout::a_comment_does_not_make_a_wire_run_backwards`, `layout::examples_are_sorted_without_overlaps`; `test_components.py` `test_sorting_a_project_of_several_files_changes_nothing_but_places` |live run |
| Comments, colors and annotations | `contracts.json` `flags`, `custom`; `plan.rs` `switch`, `reading.py` `look_of` | `test_code.py` | L |
| DAT ownership | `crates/tdc-sync/src/plan/build.rs` | T `foreign::f35_text_with_unknown_or_foreign_consumers_is_not_replaced`, `foreign::f18_text_changed_on_both_sides_is_a_conflict` | L |
| Project code is never executed | whole workspace: `unsafe_code` in `Cargo.toml`, `clippy.toml` | T `foreign::no_code_path_can_execute_foreign_code`, `foreign::only_the_configured_server_is_started`, `foreign::building_a_project_with_a_hostile_script_leaves_no_trace` | |
| Modules and dependency errors | `crates/tdc-syntax/src/expand.rs` | T `macros::modules_resolve_or_explain_why_not`, `macros::names_of_other_modules_need_an_alias` | |
| Hygiene, literals, nested repetition, macros that define | `crates/tdc-syntax/src/expand.rs`, `crates/tdc-syntax/src/expand/rules.rs` | T `macros::introduced_binders_do_not_capture_caller_names`, `macros::literals_match_by_binding`, `macros::repetitions_nest_and_agree`, `macros::macros_define_functions_with_private_helpers` | |
| Budgets, determinism, macro stack | `crates/tdc-syntax/src/expand.rs` | T `macros::budgets_stop_expansion_and_evaluation`, `macros::expansion_is_deterministic`, `macros::diagnostics_show_the_call_site_and_the_template` | |
| No silent duplication of state | `crates/tdc-syntax/src/expand/rules.rs`, `crates/tdc-compiler/src/elab.rs` | T `macros::stateful_and_effectful_arguments_are_not_duplicated`, `macros::f19_let_shares_one_state_and_clone_makes_two` | |
| Seven library workloads | `stdlib/tdl/workloads.tdl` | O `workloads::controls_match_the_oracle`, `workloads::profile_appends_probes_and_keeps_the_originals`, `workloads::trails_match_the_oracle`, `workloads::bank_matches_the_oracle_and_normalizes_by_absolute_values`, `workloads::transition_pairs_by_name_and_smooths_the_progress`, `workloads::mapping_numbers_only_the_included_fields`, `workloads::project_connects_by_references_only` | L: operator mapping |

## Code review of 23 December 2026

| Finding | Correction | Regression |
|---|---|---|
| 1 Replaced operators during recovery | `crates/tdc-sync/src/plan.rs`, `crates/tdc-sync/src/sync/base.rs` | `review::r01_recovery_does_not_adopt_a_replaced_untouched_operator`, `review::r01_normal_acknowledgement_and_settlement_check_every_operator`, `review::r01_a_replacement_needs_a_named_decision`, `review::r01_lost_ownership_is_not_a_deletion` |
| 2 Import output | `publish` in `crates/tdc-sync/src/files.rs` | `review::r02_import_never_overwrites_user_files`, `review::r02_an_interrupted_import_is_completed_and_a_race_is_lost_cleanly`, and the property test `r02_publication_is_all_or_nothing` |
| 3 Target during recovery | `observe` in `crates/tdc-sync/src/client/authorize.rs` | `review::r03_a_pending_request_is_not_confirmed_with_another_catalog`, `review::r03_apply_settle_and_host_platform_are_checked_too` |
| 4 Embody interface | `schemas/adapters/hosts/embody.json` | `review::r04_embody_is_called_with_its_real_signature`, `review::r04_wrong_networks_errors_and_interfaces_are_refused` |
| 5 Strict validation | `crates/tdc-sync/src/tdxn/strict.rs` | `review::r05_strict_validation_uses_every_known_contract`, `review::r05_hints_and_gaps_stay_unknown` |
| 6 Unknown operators | `crates/tdc-cli/src/command/plan.rs`, `crates/tdc-cli/src/command/host.rs` | `review::r06_unknown_operators_survive_import_plan_and_reexport`, `review::r06_an_owned_operator_of_unknown_class_is_never_deleted` |
| 7 Readiness | `crates/tdc-cli/src/readiness.rs` | `review::r07_compiling_is_not_readiness`, `review::r07_only_a_full_plan_on_a_host_can_be_safe_and_it_says_modeled` |
| 8 Cached fingerprint | `crates/tdc-schema/src/schema.rs`, with a compile-fail example | `review::r08_a_rebuilt_target_has_its_own_fingerprint` |
| 9 Schema changes under one version | `crates/tdc-schema/src/schema/diff.rs` | `review::r09_schema_changes_under_one_version_need_a_review` |
| 10 Lock file | `crates/tdc-cli/src/project/lock.rs` | `review::r10_the_old_lock_survives_until_the_new_one_is_complete` |
| 11 Data-driven catalogs | `crates/tdc-schema/src/schema/adapters.rs` | `platforms::production_code_names_no_operator_count_or_platform`, `review::r11_a_new_build_says_what_to_do` |
| 12 Empty optimizer crate | removed | none |
| Generated protocol histories | `tests/review.rs` | `review::extended_protocol_histories` |

## Invariants of section 15.2

| No. | Evidence |
|---|---|
| 1 Same build, same fingerprint | `cli::build_is_deterministic_and_layout_independent`, `macros::expansion_is_deterministic` |
| 2 Empty plan after read-back | `protocol::f06_create_change_and_empty_replan`, `histories::extended_histories`, V2 |
| 3 No manual edit is lost; an unknown owner never allows deletion | `histories::extended_histories`, `sync::deletion_needs_evidence`, V1, V3 |
| 4 Undo restores inheritance, a pin stays | `sync::restoring_a_value_restores_inheritance`, `sync::a_pin_survives_program_changes` |
| 5 `native` blocks new code from source and macros | `acceptance::every_fixture_is_covered` (F15), `tdxn::constant_strings_never_become_code` |
| 6 Origin and compatibility of effects and state are known | `semantics::origins_answer_both_directions`, `sync::state_changes_need_approval` |
| 7 Missing simulation and unread parts are visible | `cli::simulation_and_suites`, `protocol::partial_snapshots_do_not_allow_writes` |
| 8 No false success after a failure | `protocol::crash_points_never_lose_or_repeat_a_write`, K5 |

## Excluded

Section 10 is covered below. Live items are marked with **L**.

## Bridge for TouchDesigner (task text "plain HTTP bridge")

The Python tests are in `tests/bridge` and run with `scripts/bridge-test.sh`. All of them use a stand-in for the TouchDesigner API.

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Same canonical text and hashes on both sides | `bridge/canon.py`, `tdc-schema/src/canon.rs` | **T** `bridge::canonical_form_agrees_with_the_python_host`, `test_host.py` Canonical, Golden | none |
| HTTP checks before any work, bounds, deadlines, no TouchDesigner object in a worker | `server.py`, `protocol.py`, `dispatcher.py` | **T** `test_host.py` Http, Dispatch; the stand-in reports access from other threads | **L** paused timeline, real frame callback |
| Anonymous by default, optional token, no redirect, private addresses only | `mcp/http.rs`, `project/host.rs`, `settings.py` | **T** `test_cli.py` Everyday; `test_access.py` Token, Addresses; `test_host.py` Redirect | none |
| Conditional writes, replay, partial result, recovery, replaced operators | `apply.py`, `feasible.py`, `execute.py`, `journal.py`, `client/request.rs` | **T** `test_cli.py` Everyday; `test_recovery.py` Trouble; `test_host.py` Records; `test_prepared.py` Prepared: what was checked is what is written | **L** |
| Host-side permission | removed at the request of the owner (bridge 2.0) | the network, the optional token and `mutations` limit access; `test_cli.py` Open | none |
| Install, upgrade, disable, remove, take marks off | `install.py`, `manage.py` | **T** `test_host.py` Installer, for a component that an older installer broke `test_a_bridge_broken_by_a_stale_installer_is_repaired`, `test_a_bridge_broken_by_a_stale_installer_can_be_disabled_and_removed`; `test_cli.py` Adoption | **L**; the firewall script was never executed |
| No module, order of loading, call of TouchDesigner or test module is forgotten; the component runs from its own texts | `tools/bridge/check_package.py`, `tools/bridge/check_api.py`, `install.py` | **T** `test_package.py` Modules, Interface, Selection, Stored | the comparison with the interface needs its files, which are not in the repository |
| Conformance steps 1 to 7, visual example, token test | `scripts/windows-conformance.py` | **T** the script itself runs in `test_conformance.py` | **L** all steps |

## Optimizer (Stage B0 to B2)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| O0 is the default and unchanged | `compiler.rs`, `project.rs` | **T** `optimizer::o0_is_the_reference_and_o1_is_deterministic_and_idempotent`, `optimizer::examples_keep_their_operators` | none |
| Scalar rules hold for every value | `kernel/identity.rs`, `rules.rs` | **K** K7; **T** `optimizer::every_rule_fires_and_keeps_every_value`, `optimizer::unsound_or_inexact_rewrites_do_not_happen` | the arithmetic of TouchDesigner |
| Same values and state as O0 | `logical.rs` | **O** `optimizer::generated_programs_behave_the_same`, `optimizer::extended_differential_run` | modeled operators only |
| Only pure, unneeded, computed values go | `facts.rs`, `kernel/live.rs` | **V** V5; **T** `optimizer::dead_code_goes_only_when_it_is_pure_and_computed`, `optimizer::operands_with_state_operators_or_failures_are_not_dropped` | none |
| Operators, state, drivers and outputs stay | `lib.rs` (`contract`) | **T** `optimizer::a_driven_parameter_stays_driven`, `optimizer::feedback_and_state_survive`, `optimizer::foreign_and_external_parts_are_untouched` | none |
| Manual edits keep their meaning | `project.rs`, `physical.rs` | **T** `optimizer::an_override_keeps_its_operator_and_all_readers`, `optimizer::write_back_refuses_a_literal_that_would_remove_its_operator_or_that_is_shared`, `optimizer::removal_from_a_live_network_needs_an_approval` | **L** |
| Provenance and reports | `report.rs`, `physical.rs` | **T** `optimizer::removed_values_can_be_traced`, `optimizer::command_line_and_configuration` | none |

## Optimizer (Stage B3 to B6)

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| Equal pure computations share one operator, F20 | `native.rs`, `kernel/share.rs` | **V** V6; **T** `sharing::equal_computations_share_one_operator`, `sharing::different_computations_stay_apart`, `sharing::state_authored_operators_and_outputs_are_never_shared` | that equal keys mean equal computations is tested |
| Operators are combined only with the same result | `native.rs`, `kernel/fuse.rs`, `gen_adapters.py` | **K** K8; **T** `sharing::operators_are_combined_only_where_the_result_is_exact`, `sharing::two_roundings_are_never_folded_into_one`; measured live | one build, one computer |
| Splitting, stable choice, little churn | `native.rs`, `sync.rs` | **T** `sharing::diverging_definitions_split_and_meet_again`, `sharing::a_new_equal_value_does_not_move_the_shared_operator` | none |
| Edits of shared and combined operators | `sync/fields.rs` | **T** `sharing::an_edit_of_a_shared_operator_needs_a_decision`, `sharing::an_edit_of_a_combined_operator_finds_its_value`, `sharing::manual_values_move_with_their_field`; measured live | none |
| Reviewed change of the level | `client/change.rs`, `project.rs` | **T** `sharing::changing_the_level_is_a_reviewed_migration`, `scripts/e2e.sh`; measured live | none |
| Optimizer and merge start from the same state: confirmed, lost, rebuilt in part, or a document | `command/plan.rs` `plan_in`, `Start`; `sync.rs` `optimizer_options`; `client/store.rs` `resumed` | **T** `cli::a_lost_network_is_planned_like_a_new_one`, `cli::a_document_is_compared_with_the_program_alone`, `cli::a_lost_network_that_was_rebuilt_in_part_goes_on`, `cli::an_edit_between_a_stop_and_the_next_plan_stays`, `cli::receipts_of_an_earlier_session_prove_nothing`, `cli::a_lost_network_is_not_recorded_as_deleted_by_hand` | |
| A build removes a report of an earlier build, and nothing else | `command/compile.rs` `remove_report`, `report.rs` `is_report` | **T** `cli::a_build_removes_only_its_own_report`, `cli::a_report_that_nobody_can_read_stops_the_build_before_it_writes` | |
| Artifacts name files of the project from the project on and with `/`, on every system | `project.rs` `inside`, `command/compile.rs` | **T** `a_file_has_the_same_name_from_every_system` in `crates/tdc-cli`; `cli::what_stops_a_network_is_named_the_same_in_every_directory` | no build ran on Windows |
| Settings of the host are no edits | `sync.rs`, `sync/base.rs` | **T** `sharing::settings_of_the_host_are_no_manual_edits`; found live | none |
| Same network behavior through edits and migrations | all | **O** `sharing::edits_and_migrations_keep_the_meaning_of_the_network`, `sharing::extended_histories` | modeled operators only |

## Offline cook model (stage C0 to C3)

"Open" always includes the comparison with a real build, which is Stage C4.

| Requirement | Code | Evidence | Open |
|---|---|---|---|
| C0 contracts with evidence levels, generated from the help | `tdc-cook/src/contract.rs`, `gen_cook.py` | **T** `cook::a_level_needs_its_evidence`, `cook::documentation_of_another_build_is_only_a_hint` | inferred facts |
| C0 coverage of the whole catalog | `contract.rs` | **T** `cook::coverage_counts_every_class_and_claims_no_measurement` | open classes, listed by `tdl cook coverage` |
| C1 dependencies of every kind, demand and reasons apart | `network.rs`, `network/reader.rs`, `kernel/cook.rs` | **V** V7; **K** K9; **T** `cook::references_expressions_and_exports_carry_requests_and_reasons`, `cook::a_reason_waits_for_a_request`, `cook::a_name_in_a_text_may_be_a_dependency` | patterns in text parameters |
| C1 shared operators, reuse, several requests | `simulate.rs` | **T** `cook::shared_operators_cook_once_per_frame`, `cook::a_second_request_in_a_frame_finds_nothing_new`, `cook::a_result_is_used_until_something_changes` | none |
| C1 unknown facts give ranges that hold | `network/reader.rs`, `simulate.rs` | **V** V7; **O** `cook::ranges_hold_however_the_open_facts_turn_out`; **T** `cook::unknown_behavior_is_a_range_and_is_named`, `cook::what_lies_outside_stays_open` | none |
| C2 frames, pause, skipped frames, slices, state | `simulate.rs`, `scenario.rs` | **T** `cook::time_slices_follow_the_timeline`, `cook::feedback_reads_the_previous_frame`; **O** `cook::known_networks_cook_as_the_help_words_it` | none |
| C2 determinism, termination, large graphs | `network/order.rs` | **T** `cook::equal_runs_and_reordered_rows_give_equal_counts`, `cook::a_cycle_within_a_frame_ends_and_stays_open`, `cook::a_long_chain_needs_no_deep_stack` | none |
| C3 branches, barriers, flags, outputs, processors | `network.rs`, `network/reader.rs`, `values.rs`, `analyze.rs` | **T** `cook::an_inactive_branch_does_not_cook`, `cook::the_help_does_not_say_that_inactive_branches_rest`, `cook::a_selective_null_stops_cooks_without_news`, `cook::selective_and_always_ask_without_a_reader`, `cook::flags_stop_and_forward`, `cook::output_operators_ask_for_themselves`, `cook::processor_boundaries_name_the_wait` | none |
| Commands and reports, O0 against O1 | `analyze.rs`, `command/cook.rs` | **T** `cli::cook_commands`, `cook::explanations_name_the_path_and_the_reason`, `cook::both_levels_agree_about_authored_operators` | none |
| Fixtures for a comparison | `tests/fixtures/cook` | **T** `cook::fixtures_hold_the_current_prediction` | all of them |

## Components

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| Operators stand in their component, wires stay inside | `elab/component.rs`, `lower/borders.rs` `components`, `graph/check.rs` `check_components` | **T** `components::a_component_holds_its_operators_and_wires_stay_inside`, `components::wires_pass_every_border_on_their_way`, `components::a_component_needs_a_name`, `components::equal_computations_in_two_components_stay_apart`, `components::programs_without_components_do_not_change` | TDXN export |
| `(direct x)` is `(ref x)` that no border leads, one reference at a time | `builtins/operators.rs` `direct`, `ir.rs` `named_directly`, `lower/borders.rs` `lead_driver` | **T** `components::a_direct_reference_names_the_operator_itself`, `components::a_direct_reference_stands_only_in_a_parameter`, `components::a_program_may_change_from_ref_to_direct`, `connections::a_direct_reference_closes_a_circle_like_any_other`, `connections::the_logical_program_depends_on_a_direct_reference_like_on_any_other`; `test_components.py` Components | none |
| Names are relative to the reader | `graph/names.rs` `relative`, `resolve`; `names.rs`, `rules.py` `inward`, `outward` | **T** `components::names_are_relative_to_the_component`; `test_components.py` Components | none |
| Components are made first, removed last, and only when empty | `plan/build.rs`, `plan/removal.rs`, `feasible.py`, `execute.py` | **T** `components::a_component_is_made_first_and_removed_last`, `components::a_component_with_work_of_a_person_is_not_removed`; `test_components.py` Components | none |
| E0 nothing that a person made or moved is lost silently | `kernel/own.rs`, `plan/approvals.rs` `control_approvals`, `rules.py` `fate`, `panel.py` | **K** K10; **T** `bridge::the_table_of_ownership_agrees_with_the_python_host`; `test_controls.py`, `test_ownership.py` Components | a live run with bridge 2.8 |

## Editor

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| Messages of the compiler while typing, repairs | `lsp/messages.rs`, `lsp/requests.rs` | **T** `lsp::errors_come_and_go_while_typing`, `lsp::a_text_with_a_menu_takes_any_names` | only the first error of a file |
| Suggestions by place, through macros and records | `lsp/suggest.rs`, `lsp/tree.rs` | **T** `lsp::suggestions_know_the_place`, `lsp::modules_are_suggested_and_followed` | records from functions of other modules |
| Help, definitions, arguments, outline | `lsp/navigate.rs`, `lsp/help.rs`, `lsp/words.rs`, `lsp/requests.rs` | **T** `lsp::help_definitions_arguments_and_outline` | none |
| Compiler, help, editor, guides and import know the same words, options and reserved names | `builtins.rs` `arity`, `keywords`, `lsp/words.rs`, `import/print.rs` `is_word`, `editors/nvim/syntax/tdl.vim` | **T** `guides::options_are_offered_exactly_where_the_compiler_takes_them`, `guides::every_special_form_works_with_the_keywords_of_its_help`, `guides::guides_and_highlighting_know_every_word_and_no_other`, `lsp::options_are_suggested_where_the_language_has_them`, `roundtrip::words_of_the_language_are_names_in_a_network`; unit tests in `words.rs` | prose |
| Examples and commands in the guides work | `README.md`, `docs/`, `agents/`, `examples/` | **T** `guides::every_example_of_the_guides_compiles`, `guides::every_file_among_the_examples_compiles`, `test_examples.py`, `guides::every_command_in_the_guides_exists` | forms inside of sentences |
| Code and operators in the network agree | `lsp/requests.rs`, `lsp/text.rs` | **T** `lsp::operators_under_the_cursor_have_their_network_names`, `lsp::positions_agree_in_both_encodings` | none |
| Values from TouchDesigner are only read | `lsp/live.rs`, `repl.rs` | checked by hand with Neovim and build 2025.33230 | no automatic test |

## Custom operators

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| Plugins are learned from the host and used like built-in operators | `custom.rs`, `project/declarations.rs`, `command/learn/plugins.rs`, `shapes.py` `describe` | **T** `lsp::learned_operators_are_suggested`; `test_cli.py` Plugins; live with five Essentia CHOPs on build 2025.33230: a 440 Hz tone was heard as 438.3 Hz | none |

## Contracts of references (stage E1)

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| A reference may take several families, or less than declared; the declaration is kept | `schemas/contracts.json`, `resolve.rs` | **T** `resolve::instances_take_data_from_every_family_that_has_it`, `resolve::a_reference_may_be_narrower_than_its_declaration`, `corrections::only_a_correction_changes_what_a_reference_takes` | the corrections come from the help, not from a running TouchDesigner |
| Every correction names real parameters and classes | `schemas/contracts.json` | **T** `corrections::every_correction_names_real_things`; a property test in the same file compares 4000 pairs of parameter and operator | none |
| Report of all discrepancies: settled, incomplete or contradicted | `resolve/findings.rs` `conflicts`, `schema/coverage.rs` | **T** `corrections::the_report_accounts_for_every_discrepancy`, `audit::the_audit_tells_settled_from_open_and_open_from_contradicted` | menus whose items the help mixes up |
| Corrections belong to builds | `resolve.rs`, `resolve/contracts.rs`, `registry.rs` `with_contracts` | **T** `corrections::corrections_belong_to_builds_and_leave_the_fingerprint_alone`, `cli::corrections_reach_every_command` | none |
| The same contracts in import and editor | `import/settle.rs`, `lsp/suggest.rs` | **T** `resolve::an_imported_network_keeps_its_instance_sources`, `lsp::references_and_reserved_names_are_suggested` | none |
| Parameters with reserved names | `native.rs` `reserved` | **T** `resolve::reserved_names_say_how_to_reach_the_parameter` | none |

## Typed components (stage E2)

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| A component has a class, parameters, controls and its own identity | `check/component.rs`, `elab/component.rs` `component`, `lower/borders.rs` `components` | **T** `components::a_component_has_a_class_and_parameters_of_its_own`, `components::a_component_can_be_named_by_its_id`, `components::mistakes_with_components_are_explained` | a live run |
| The component and what it gives are told apart | `check/component.rs` `choose`, `reader` | **T** `components::a_reference_to_a_component_means_what_fits`, `components::every_component_is_told_apart_from_its_operator_whatever_its_options`, `components::components_in_records_and_lists_keep_working`, `components::references_to_components_reach_functions_and_loops` | none |
| Only classes that a program can fill | `schemas/contracts.json`, `resolve.rs` `contents` | **T** `corrections::every_class_of_component_is_reviewed`, `components::mistakes_with_components_are_explained` | the list comes from the help |
| Updates keep the objects; another class needs another name | `plan/build.rs`, `writing.py` | **T** `components::a_component_of_another_class_is_not_changed_in_place`; `test_components.py` Components | a live run |
| What TouchDesigner puts into a component is protected once it was changed | `plan/removal.rs` `factory`, `reading.py` `state`, `factory`, `feasible.py` `untouched` | `test_ownership.py` Components | a live run |
| Components read their own parameters and controls without a circle | `validate.rs` `reads_only_settings`; `graph/check.rs` | **T** `components::reads_through_a_component_are_checked_and_controls_close_no_circle`, `components::mistakes_with_components_are_explained` | none |
| Both optimization levels | `lower/borders.rs` | **T** `components::both_levels_build_the_same_components`; `test_components.py` Components | none |
| Help and suggestions in the editor | `lsp/suggest.rs`, `lsp/navigate.rs`, `lsp/tree.rs` | **T** `lsp::components_offer_classes_and_their_parameters` | none |

## Flags and first contents (stage E3)

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| Flags are apart from parameters, and which operators have them is data | `schemas/contracts.json`, `resolve.rs` `has_flag`, `native.rs` `flags` | **T** `corrections::every_flag_names_real_classes`, `components::flags_are_fields_beside_the_parameters`, `components::mistakes_with_flags_are_explained` | the lock of POP and MAT is not named by the help |
| A flag that the program does not name is unmanaged | `snapshot.rs`, `sync/merge.rs`, `reading.py` | `test_flags.py` Components | none |
| Edits by hand, decisions, write-back, a base from before | `sync/merge.rs`, `sync/base.rs`, `plan.rs` `switch` | `test_flags.py` Components | none |
| Operators that the program locked take changes; data that a person froze stays; a failure locks all again; a host without the flag refuses before writing | `plan/state.rs` `reopen`, `execute.py` `_unlock`, `_relock`, `shapes.py` `switches` | `test_flags.py` Components | a live run |
| First contents go only when new, or untouched, unused and approved | `kernel/own.rs` `gift`, `plan/build.rs` `start_empty`, `feasible.py` `_first_contents` | **K** K10; **T** `bridge::the_table_of_gifts_agrees_with_the_python_host`; `test_ownership.py` Components | a live run |
| Nothing drawn, or more than the program, is reported | `validate.rs` `drawn`, `verify.rs` | **T** `components::an_object_of_which_nothing_or_too_much_is_drawn_is_reported` | none |
| Both levels, cook model, import, TDXN | `network.rs`, `import/print.rs`, `tdxn.rs` | **T** `components::flags_mean_the_same_at_both_levels`, `cook::flags_of_the_program_count_and_components_pass_them_on`, `components::an_import_keeps_flags_that_change_a_result`, `components::the_other_formats_say_what_they_cannot_hold` | TDXN export refuses them |
| Help and suggestions in the editor | `lsp/suggest.rs`, `lsp/navigate.rs` | **T** `lsp::flags_are_suggested_with_their_meaning` | none |

## Scenes and hardware instances (stage E4)

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| Several operators or a pattern where the type or a contract says so, each checked; one where the type says that; a warning where nobody knows | `resolve/values.rs` `several`, `schemas/contracts.json` `several`, `native/parameter.rs` `takes_several` | **T** `instances::a_type_for_several_operators_says_so_itself`, `instances::a_parameter_of_a_plain_type_takes_one_operator_only_where_that_is_known`, `instances::a_new_operator_needs_no_contract`, `tox::a_learned_reference_has_the_type_that_its_style_names`, `instances::a_parameter_may_name_several_operators`, `instances::every_operator_of_a_list_is_checked`, `instances::lists_reach_through_components` | what a pattern finds |
| Lists come back from the host as they were sent; edits by hand, renames, conflicts | `snapshot.rs`, `plan.rs`, `names.rs`, `rules.py` `inward`, `outward` | a property test in `tests/instances.rs`; `test_operators.py` Components, `test_host.py` | a live run |
| Cameras, objects and lights in the wrong place are refused | `contracts.json` | **T** `instances::every_operator_of_a_list_is_checked` | none |
| Numbers of instances and modes agree | `contracts.json` `settings`, `validate/settings.rs` `settings` | **T** `instances::numbers_of_instances_are_checked_before_anything_is_sent`, `instances::a_parameter_without_effect_is_reported_once` | the largest number that a graphics card takes |
| Channels of instances exist | `validate/provides.rs` `name_of`, `channels` | **T** `instances::channels_of_instances_have_to_exist`, `instances::names_with_ranges_are_written_out` | attributes of SOPs and POPs, columns of tables |
| Sources of instances are equally long | `validate/provides.rs` `length` | **T** `instances::sources_of_instances_have_to_be_equally_long` | lengths that only TouchDesigner knows |
| Ranges and the order of two values | `contracts.json` `settings`, `validate/settings.rs` `settings` | **T** `instances::no_reviewed_limit_refuses_what_touchdesigner_takes`, `agree::values_outside_a_range_are_refused_or_reported`, `agree::two_values_have_to_be_in_order`, and a property test for random orders | ranges that the help does not name |
| Compiler, documents and `schema show` decide alike about menus, ranges and wires | `resolve/values.rs` | **T** `decisions::a_menu_means_the_same_everywhere`, `decisions::a_range_means_the_same_everywhere`, `decisions::numbers_of_wires_mean_the_same_everywhere`, `decisions::the_family_of_a_component_says_nothing_about_its_wires`; `crates/tdc-schema/tests/values.rs` | the compiler does not mention a range that only the help names |
| Drivers have one form with ids and one of the host; what neither knows goes through unchanged | `graph/logical.rs` `LogicalDriver`, `snapshot.rs` `HostDriver` | **T** `every_form_splits_and_joins_without_loss`, `what_nobody_knows_is_no_value` in `crates/tdc-ir`; `a_driver_that_nobody_here_knows_goes_through_unchanged` in `crates/tdc-backend` | |
| Parameters of another mode, and values that need a companion | same | **T** `agree::a_parameter_of_another_mode_is_reported`, `agree::a_value_that_needs_another_parameter_is_reported` | start values of the modes; what a person set by hand |
| Channels that a CHOP or a script picks exist | `validate/provides.rs` `name_of` | **T** `agree::channels_that_an_operator_picks_have_to_exist` | attributes; names behind operators that rename |
| Errors, warnings and questions stay apart | `Logical::notes`, `command/compile.rs`, `lsp/messages.rs` | **T** `agree::what_only_the_host_can_tell_is_no_mistake`, `agree::check_keeps_mistakes_and_questions_apart`, `agree::rows_without_a_proof_are_no_errors`, `lsp::questions_are_shown_as_information` | none |
| Names of controls do not collide | `controls.rs` `bind`, `controls/print.rs` `print` | **T** `agree::controls_that_hide_or_replace_each_other_are_refused`, `components::controls_that_cannot_work_are_refused` | none |
| Import keeps values that do not agree | `import/rehearse.rs` `learn` | **T** `agree::an_import_keeps_values_that_do_not_agree` | none |
| Every row of the data names real parameters | `contracts.json` | **T** `instances::every_row_names_real_parameters` | none |
| Updates keep the object and touch only what changed | `plan/state.rs` `impact`, `resolve.rs` `stateless` | **T** `instances::an_object_keeps_nothing_so_a_change_does_not_ask`; `test_operators.py` Components | a live run |
| Import keeps lists and patterns | `import/read.rs`, `import/print.rs` | **T** `instances::an_import_keeps_lists_and_patterns` | none |
| Example with thousands of native instances, never copies or shaders | `examples/instances` | **T** `instances::the_example_draws_thousands_with_native_instances` | the picture itself |

## Interactive components (stage E5)

"Play" is a stand-in that evaluates the generated expressions, follows the help of six classes of CHOPs and cooks only what has changed. It is no evidence about TouchDesigner.

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| Place of the mouse on the picture for every fill, any size of panel and picture | `stdlib/tdl/panel.tdl` `covered`, `pointer` | `test_panel.py` Pointer, 100 random sizes against a calculation in pixels | that TouchDesigner puts the picture in the middle |
| Hover, press, release, drag, buttons apart; leaving; edit mode; strokes without gaps; clicks within a frame | `panel.tdl` | `test_panel.py` Paint, also with random mice | what `u` and `inside` do outside of the panel; the queue of the Panel CHOP; which value the Feedback CHOP gives in each frame; a button that is released in another window |
| Example with scene, edit button, brush, tools, preview, clearing | `examples/paint` | **T** `panel::the_example_is_complete_at_both_levels`; `test_panel.py` | the picture itself |
| Feedback loops have a wire that gives the size | `forms.tdl`, `lower/values.rs` | **T** `panel::every_feedback_loop_has_a_wire`, `workloads::trails_match_the_oracle`; measured inputs in `ports.json` | what the first frame shows |
| A drawing survives other changes; clearing asks | `plan/state.rs`, `contracts.json` `memory` | **T** `panel::a_new_size_of_a_loop_asks`, `panel::the_size_of_a_loop_is_followed_through_components`; `test_panel.py` | that another size clears it |
| Viewer Active is set once and then left alone | `contracts.json` `personal`, `sync/merge.rs` `merge`, `writing.py` `manage` | **T** `panel::a_personal_flag_counts_only_for_new_operators`; `test_panel.py` | a live run |
| The library needs no files in the project | `project.rs` `LIBRARY` | **T** `panel::the_library_comes_with_the_program` | none |
| A bind to a parameter of the component around it | `graph/names.rs` `call`, `form.py` `call` | **T** `panel::code_calls_a_component_around_it_parent`; `test_panel.py` | a live run |

## Components from .tox files (stage E6)

The format of a `.tox` is not public, so the tests use a stand-in that only `tests/bridge/fake_td.py` can read. No real file has been loaded yet.

| Requirement | Where | Evidence | Open |
|---|---|---|---|
| Parameters, menus and connectors are learned through the bridge and typed offline | `custom.rs`, `toxfile.py` `probe_tox` | **T** `tox::the_example_compiles_without_touchdesigner`, `tox::connectors_have_the_families_of_the_file`, `tox::parameters_are_checked_like_those_of_any_operator`; `test_tox.py` | a real file |
| Nothing is loaded without a yes to this file, whatever the client says; the hash is checked before loading | `plan.rs` `loads`, `feasible.py` `_component_files`, `toxfile.py` `load`, `runtime.py` `_component` | **T** `tox::loading_and_replacing_ask_first`; `test_tox.py` | none |
| The policy and pins of the project count for these files | `lower/policy.rs` `component` | **T** `tox::a_policy_covers_files_with_components`; `test_tox.py` | none |
| A path on the other computer needs policy `open` and a yes that says it was not checked | `contracts.json` `loads`, `lower/operators.rs`, `plan.rs` `unchecked`, `feasible.py` `_unchecked_files` | **T** `tox::a_file_of_the_other_computer_needs_an_open_policy_and_a_yes`; `test_tox.py` | files that a `.tox` names inside |
| The inside is never read, compared or written | `reading.py` `opaque`, `toxfile.py` `public` | **T** `tox::the_inside_belongs_to_the_file`; `test_tox.py` | none |
| Several components from one file | `writing.py` `create` | `test_tox.py` | a live run |
| Another version keeps values, wires, names; losses are asked for; a failure leaves the old one | `upgrade.py` `replace`, `upgrade_needs`, `plan/replace.rs` `replace` | **T** `tox::loading_and_replacing_ask_first`, `bridge::the_table_of_new_versions_agrees_with_the_python_host`; `test_tox.py` | a live run; expressions elsewhere that name the component |
| Import and TDXN | `import/read.rs`, `tdxn.rs` | **T** `tox::an_import_and_a_document_treat_it_as_one_operator` | TDXN has no form for it (E460) |
| A list in another format is refused with the repair | `custom.rs` | **T** `tox::lists_from_other_versions_and_builds` | none |

## Round trip (stage E7)

The host is the model of `tests/common` or the stand-in of `tests/bridge`; no live run yet.

| Promise | Where | Evidence | Open |
|---|---|---|---|
| Components come back with class, identity, parameters, flags, controls and contents | `import/borders.rs`, `import/print.rs`, `controls/print.rs` `print` | **T** `roundtrip::nested_components_come_back_as_components`, `roundtrip::class_parameters_controls_flags_and_scenes_come_back`, `roundtrip::controls_of_the_project_come_back`, `roundtrip::operators_may_name_the_component_around_them`; `test_round.py` | none |
| What no program can say stays in the overlay and is named | `import/borders.rs` `take_apart`, `import/rehearse.rs` `rehearse` | **T** `roundtrip::what_a_program_cannot_say_stays_in_the_overlay`, `roundtrip::a_component_that_needs_and_feeds_its_neighbour_twice_is_not_torn` | contents of components that a person made are not in a live snapshot |
| Connectors keep their places; the program may choose them | `graph/connectors.rs` `keep_connectors`, `sync.rs` `steady`, `lower/borders.rs` | **T** `roundtrip::a_new_reader_does_not_move_the_connectors_of_others`, `roundtrip::code_in_a_component_keeps_its_connector`, `roundtrip::values_named_like_a_border_are_values`; `test_round.py` | none |
| Wires that a person changed stay until somebody decides | `sync/merge.rs` `merge` | **T** `roundtrip::wires_that_a_person_swapped_are_not_swapped_back_unasked` | none |
| A component renamed by hand stays the same one | `sync/names.rs` `Names`, `sync/overrides.rs` `Overrides::apply` | **T** `roundtrip::a_component_renamed_by_hand_keeps_everything_in_it`; `test_round.py` | how TouchDesigner updates code after a new name |
| A move is a new operator, said and asked | `plan/build.rs` | **T** `roundtrip::an_operator_in_another_component_is_a_new_one_and_the_plan_says_so`, `roundtrip::a_component_keeps_its_id_under_another_let_name`; `test_round.py` | none |
| Source maps and write-back reach into components | `lower.rs`, `writeback.rs` | **T** `roundtrip::every_operator_in_a_component_knows_its_source` | none |
| Documents hold components | `tdxn.rs` `export`, `tdxn/read.rs` `read_network` | **T** `roundtrip::a_document_holds_components_and_gives_them_back`, `roundtrip::a_document_says_what_it_cannot_hold`; `test_round.py` | another importer of TDXN |
| Both levels, any shape of program | all of these | **T** `tests/roundtrip.rs` (random programs with components), `tests/tdxn.rs` (random networks) | none |
| A stopped request goes on with what it made; edits in between stay | `sync/base.rs` `Base::resume`, `client/store.rs` `Store::resumed` | **T** `roundtrip::a_stopped_request_goes_on_only_with_what_it_made`; `test_round.py` | none |
| First values of new operators are no edits while the network has the revision of the last receipt; without that evidence they may be. Edits, overrides and the base stay | `client/store.rs` `resumed`, `sync/base.rs` `as_far_as_set`, `sync/fields.rs` `field` | `test_recovery.py` Stopped; live with a value that TouchDesigner clamps | an edit after the stop: then other first values become overrides |

## Every native operator (stage F1)

The host is the model of `tests/common`, the simulated host or the stand-in of `tests/bridge`; no live run yet.

| Promise | Where | Evidence | Open |
|---|---|---|---|
| Every class of every shipped catalog, with a value for every parameter, a further block of every list, switches, content and the component above, is compiled, sent, imported and compiled again to the same network, at both levels | all | **T** `inventory::every_operator_of_the_catalogs_goes_out_and_comes_back`, `inventory::the_simulated_host_takes_every_operator` | the declarations are the source of the values |
| Every component that a program may fill holds a network with wires in and out | `graph/check.rs`, `lower/borders.rs` | **T** `inventory::every_component_that_a_program_may_fill_holds_a_network` | none |
| Operators without an adapter are not merged, removed, moved or calculated | `tdc-optimizer/native.rs` `pure`, `logical.rs` `computed`, `sim.rs`, `tdc-cook/network.rs` | **T** `inventory::operators_without_an_adapter_are_left_alone` | none |
| Second outputs, unknown connectors of components, long and sparse inputs | `graph/check.rs`, `schema.rs` `outlet`, `builtins/operators.rs` `port` | **T** `connections::an_output_above_the_first_needs_no_proof`, `connections::what_a_component_gives_is_not_judged_by_its_own_family`, `connections::long_and_sparse_lists_of_inputs` | which outputs exist |
| Connectors of components: any family, empty, unread, twice, with gaps, nested, named by a person | `graph/connectors.rs`, `lower/borders.rs`, `validate.rs` `connectors`, `import/rehearse.rs` `give_up` | **T** `handmade::a_component_keeps_its_connectors_of_every_family`, `handmade::components_in_components_keep_theirs`, `handmade::an_in_or_out_operator_of_the_program_is_the_connector`, `handmade::neighbours_read_an_out_operator_itself`, `handmade::connectors_stand_in_the_order_of_touchdesigner`, `roundtrip::a_connector_that_a_person_named_keeps_its_name`; a property test with random networks in `tests/tdxn.rs`; `test_connections.py` OwnConnectors | which of two with the same place comes first |
| Only confirmed knowledge refuses contents; components in loops; limits of the reader | `contracts.json` `components`, `import/settle.rs`, `tdxn.rs` | **T** `handmade::every_component_that_keeps_its_contents_can_be_filled`, `handmade::a_component_in_a_loop_is_never_written_wrong`, `handmade::a_limit_of_the_reader_is_not_a_fault_of_the_document` | references whose timing nobody documented |
| Wires merge by the number of an input only where this build told what it means; what comes back gives no wire to another input | `resolve/values.rs` `is_fixed`, `sync/merge.rs` `wires`, `sync/restore.rs` | **T** `sync::wires_merge_by_slot_only_where_this_build_told_the_slots`, `sync::an_operator_that_comes_back_keeps_the_places_of_its_wires`, `histories::histories_agree_with_the_reference_model` | none |
| No delay hides a value without a model; no number of an output is cut | `sim.rs` `coverage`, `builtins/operators.rs` | **T** `limits::a_chain_of_delays_hides_no_unknown_value`, `handmade::an_output_that_no_operator_can_have_is_an_error` | none |
| Native operators follow TouchDesigner, not the models | `schema.rs` `takes`, `outputs`, `unsure`, `validate.rs` `ports` | **T** `decisions::a_native_operator_takes_what_touchdesigner_told_and_not_what_a_model_uses`, `decisions::a_semantic_model_restricts_no_native_network`, `decisions::outputs_follow_the_same_rule_and_a_component_has_those_of_its_contents`, `decisions::where_nobody_counted_only_further_wires_are_open`, `decisions::the_output_of_a_component_is_assumed_where_somebody_wires_it`, `decisions::the_simulator_says_what_its_models_do_not_cover`, `decisions::an_import_keeps_every_wire_that_touchdesigner_has` | wires that nobody counted |
| What a model does not cover is `unsupported`, and the network compiles all the same | `sim.rs` `class_model`, `held`, `moved`, `coverage`, `native.rs` | **T** `limits::every_operator_of_the_catalog_compiles_with_or_without_a_model`, `limits::a_configuration_that_a_model_does_not_cover_has_no_value`, `limits::a_value_that_touchdesigner_moves_is_not_calculated_as_it_was_written`, `limits::an_operator_without_an_input_ignores_no_wire`, `limits::what_follows_from_an_unknown_frame_is_unknown`, `limits::another_output_is_not_the_first_one`, `limits::modeled_means_that_everything_was_evaluated`, `limits::what_a_model_leaves_out_changes_nothing_in_touchdesigner` | what TouchDesigner does with the same network |
| Questions about the program apart from missing models; strict mode refuses both; the optimizer leaves unknown operators alone | `validate.rs` `Certificate`, `readiness.rs`, `optimizer/native.rs` `pure` | **T** `limits::the_commands_count_missing_models_and_list_questions`, `limits::code_stays_a_question_about_the_program`, `limits::strict_mode_refuses_what_is_unknown_and_nothing_else_does`, `limits::the_optimizer_leaves_alone_what_it_does_not_know` | none |
| Loops through operators that wait a frame, by wire or by name | `contracts.json` `delays`, `validate.rs`, `graph/check.rs`, `feasible.py` | **T** `connections::loops_through_operators_that_wait_a_frame`; `test_connections.py` | whether TouchDesigner takes the wires in this order |
| Parameter reads, data, references, the hierarchy and delays are told apart, the same way in the program, the network and an import | `tdc-ir/src/flow.rs`, `validate.rs`, `graph/check.rs`, `import/settle.rs` | V V4; K K6; **T** a random test in `tests/temporal.rs`, `temporal::every_kind_of_reference_counts_as_an_edge`, `connections::documented_loops_need_nothing_opaque`, `connections::real_circles_stay_errors`; `test_connections.py` | whether TouchDesigner cooks loops that only the parameters open |
| A loop that is not confirmed is said, refused in strict mode, and gives no order | `flow.rs` `entangled`, `validate.rs` `effects` | **T** `connections::documented_loops_need_nothing_opaque`, `connections::the_cook_model_claims_nothing_about_an_unconfirmed_loop`, `temporal::writers_that_read_parameters_of_each_other_have_no_order` | none |
| Only data goes through the border of a component | `lower/borders.rs` `lead_data` | **T** `connections::a_parameter_is_read_where_it_is_and_only_data_goes_through_a_border` | none |
| Depth TOP: a Render TOP, a Render Pass TOP or a Light COMP | `contracts.json` `references` | **T** `connections::a_depth_top_looks_at_a_render_or_a_light` | the name of the parameter and the light on a live host |
| Wires between components from top to bottom | `native.rs` `under`, `graph/check.rs` `check_above`, `writing.py` `_hang` | **T** `connections::components_stand_under_each_other`, `connections::a_component_that_the_program_takes_from_under_another_one_is_free`; `test_connections.py` | a live run |
| No import, build or plan drops the component above in silence | `import/print.rs` `params_of`, `native.rs` `under`, `sync/merge.rs`, `command/compile.rs` | **T** `connections::an_import_never_drops_the_component_above`, `connections::a_kept_component_above_stays_whatever_a_person_does`, `connections::a_component_that_leaves_its_parent_is_told_how_to_stay`, `connections::a_new_component_has_no_wire_to_keep`; `test_round.py` | a live run |
| What a person's value names does not go, and an import says what it would lose | `plan/removal.rs`, `import.rs` `leave_out` | **T** `connections::an_operator_does_not_go_while_a_value_of_a_person_names_it`, `connections::a_component_does_not_go_while_a_kept_one_hangs_on_it`, `connections::an_import_says_which_operators_of_the_program_it_would_lose` | none |
| A reference that may mean a component or the operator in it asks, however the component is written | `check/component.rs` `decide`, `elab/component.rs` `told_apart`, `check/fit.rs` `join` | **T** `components::every_component_is_told_apart_from_its_operator_whatever_its_options`, `components::a_choice_or_a_list_of_components_still_asks_which_is_meant`, `components::a_type_that_hides_a_component_hides_no_ambiguity`, `components::a_reference_to_a_component_means_what_fits` | none |
| Texts and tables; the policy decides | `native.rs` `content`, `lower/operators.rs` `content`, `writing.py` `set_text` | **T** `drivers::texts_and_tables_belong_to_the_program`, `drivers::content_may_be_code_so_the_policy_decides`; `test_connections.py` | a live run |
| Expressions, binds and controls come back typed, the rest as text | `import/expression.rs` | **T** `drivers::expressions_binds_and_controls_come_back_in_their_typed_form`, `drivers::drivers_that_nobody_can_read_stay_as_text_where_the_policy_is_open` | none |
| An opaque value passes policy, approvals, merge and bridge | `lower/operators.rs` `opaque`, `plan/approvals.rs`, `sync/fields.rs`, `form.py` `writable` | **T** `drivers::an_opaque_value_says_what_it_is_and_passes_every_check`, `drivers::an_opaque_value_merges_like_any_other`; `test_connections.py` | none |
| Any channel of an operator on a parameter | `lower/values.rs` `channel`, `lower/operators.rs` `signal` | **T** `drivers::a_parameter_reads_any_channel_of_an_operator` | none |
| Python as text with declared reads; its contents stay as they are | `builtins/operators.rs` `opaque`, `lower/operators.rs` `opaque`, `validate.rs` `needs` | **T** `drivers::python_text_keeps_every_letter_and_names_the_operators_that_it_declares`; `test_exports.py` | none |
| Nothing goes that an opaque text may name | `compiler.rs` `cautious` | **T** `drivers::the_optimizer_leaves_alone_what_a_text_may_name` | names that a text puts together |
| Exports are made, changed, read back and removed | `lower/operators.rs` `export`, `rename.rs` `follow_exports`, `execute.py` `_exports`, `feasible.py` `_export` | **T** `drivers::an_export_is_an_operator_beside_its_target`; `test_exports.py` | L: when the mode of the target changes |
| Numbers keep the digits of the parameter | `native/parameter.rs` `wide` | **T** `drivers::a_number_keeps_the_digits_that_the_parameter_holds`; `test_exports.py` | L: which parameters store single precision |
| A pulse is pressed on request only, once for each request | `apply.py` `pulse`, `journal.py` `anywhere`, `command/send.rs` `pulse` | `test_exports.py` | a live run |
| Messages name a way out that works | `check/forms.rs` `defined_later`, `lower/values.rs` `no_operator`, `readiness.rs` `unsendable` | **T** `drivers::advice_says_what_to_write`; `test_exports.py` | none |
| Documents hold tables and the component above | `tdxn.rs`, `tdxn/read.rs` | **T** `drivers::a_document_holds_tables_and_the_component_above` | another importer of TDXN |

## Contents, binds and imports after the review of stage F1

| Promise | Where | Evidence | Open |
|---|---|---|---|
| The lock pins delays, hierarchy and texts; `schema show` and `audit` name them | `resolve.rs` `facts`, `show.rs`, `schema/coverage.rs` | **T** `cli::the_lock_pins_every_fact_that_decides_what_is_accepted`, `cli::schema_show_is_short_and_takes_several_classes` | none |
| A table that is too large to read is a conflict and is never replaced | `reading.py` `content`, `sync/merge.rs` `single`, `feasible.py` `_set_content` | **T** `drivers::a_content_that_nobody_could_read_is_not_unchanged`; `test_connections.py` | none |
| Both sides read a bind in the same way, however it is written | `snapshot.rs` `bind`, `form.py` `bound` | **T** `bridge::the_table_of_binds_agrees_with_the_python_host`; `test_host.py`, `test_connections.py` | none |
| After a stopped request new operators get the text of the program, and no component stays without the one above it | `sync/base.rs` `as_far_as_set`, `execute.py` `_rehang` | `test_recovery.py`, `test_connections.py` | the first text of an Execute DAT |
| Contents that the program does not write make no plan stale; those that it writes or removes still do | `snapshot.rs` `revision`, `removal.rs` `guard_contents`, `snapshot.py`, `apply.py`, `feasible.py` `_promises` | `test_connections.py` | none |
| Below `open` an override brings no text that no listed file holds | `client/change.rs` `listed_code` | **T** `cli::an_override_brings_no_code_that_the_project_does_not_list`; `test_connections.py` | none |
| The bridge holds a plan to the policy that the plan states | `feasible.py` `_policy` | `test_connections.py` | none |
| An import can be sent, or its report says why not | `import/rehearse.rs` `refusal`, `learn` | **T** `drivers::an_import_never_hands_out_a_program_that_cannot_be_sent`, `drivers::a_source_that_the_compiler_refuses_says_so` | none |
| An import loses no expression at a border and no empty text | `import/read.rs` `params`, `import/print.rs` | **T** `drivers::an_expression_that_goes_past_a_border_stays_as_text`, `drivers::an_empty_text_is_said_where_a_new_operator_would_have_another_one` | none |

## Interfaces of components

| Promise | Where | Evidence | Open |
|---|---|---|---|
| Controls are parameters like those of a class, so types, ranges, choices and names are checked by the same rules | `tdc-schema/src/controls.rs`, `check/component.rs` `settings`, `validate/settings.rs` `own` | **T** `interfaces::mistakes_with_controls_from_outside_are_explained`, `interfaces::controls_are_read_and_bound_from_outside_without_warnings` | none |
| Every instance has values and drivers of its own | `check/component.rs` `with`, `elab/component.rs` `configure` | **T** `interfaces::instances_of_a_component_have_values_of_their_own`, `interfaces::the_mixer_uses_one_component_several_times`, `interfaces::the_example_in_the_guide_compiles_and_the_outer_with_wins`; `test_interfaces.py`, `test_tox.py` | a live run |
| The interface goes through functions, choices and nested components | `check.rs` `signature`, `check/fit.rs` | **T** `interfaces::the_interface_goes_through_functions_and_choices`, `interfaces::a_function_that_gives_no_component_or_itself_is_refused`, `interfaces::a_nested_component_is_configured_by_its_parent` | none |
| A clone has the controls of its master | `native.rs`, `panel.py` `_from_master` | **T** `interfaces::a_clone_has_the_controls_of_its_master_with_its_own_values`; `test_interfaces.py` | when TouchDesigner itself updates a clone |
| Sequences are one thing, and blocks and values of a person stay | `panel.py` `_sequence_facts`, `_put_sequence` | **T** `interfaces::sequences_and_python_parameters_are_controls`, `interfaces::a_control_never_has_the_name_of_a_parameter_in_a_block`; `test_interfaces.py` | names and order of blocks on a live host |
| A position is taken over only with a yes, and given back | `plan.rs` `taken_controls`, `plan/approvals.rs` `control_approvals`, `feasible.py` | **T** `interfaces::a_changed_interface_comes_back_from_the_network`; `test_interfaces.py` | none |
| Code in a Python parameter needs the open policy | `lower/operators.rs` `code`, `plan/approvals.rs` `python`, `feasible.py` `_python` | **T** `interfaces::code_in_a_python_parameter_needs_the_policy_for_it`; `test_connections.py` | none |
| An import brings interfaces back with what drives them | `controls/print.rs`, `import/read.rs` `kind`, `import/rehearse.rs` | **T** `roundtrip::values_that_a_program_gives_to_controls_come_back`, `roundtrip::a_clone_with_controls_of_its_own_keeps_them`, `roundtrip::a_clone_without_the_controls_of_its_master_does_not_get_them_by_an_import`; `test_round.py` | none |

## Identities, operators of people and taking over

| Promise | Where | Evidence | Open |
|---|---|---|---|
| Identity, name in TouchDesigner and binding are independent | `ir.rs` `below`, `graph/rename.rs` `settle_names`, `native.rs` `named` | **T** `identity::identity_name_and_binding_are_three_things`, `identity::names_and_identities_that_cannot_be_are_refused` | none |
| An import keeps every identity, also of what macros, functions and arithmetic made | `import/borders.rs` `program_id`, `own_path`, `import/print.rs` | `test_adoption.py`; seven projects of the owner on the stand-in host | a live run |
| An operator of a person between ours stops no plan, and what flows through it is checked | `sync/overrides.rs` `apply_in`, `drop_lost`, `sync/others.rs` | **T** `identity::an_operator_between_ours_does_not_stop_the_next_plans`, `identity::an_operator_of_somebody_else_in_a_component_is_read_where_it_stands`; `test_adoption.py` | none |
| A certain loop through operators of people is found, also by references, binds, exports and expressions; delays and single parameters count | `sync/others.rs`, `flow.rs` `cycle_through`, `graph/check.rs` `circle` | V V4; K K6; **T** `mixed::a_certain_loop_through_an_operator_of_a_person_stops_the_plan`, `mixed::a_loop_goes_through_several_operators_of_people_and_through_components`, `mixed::valid_ways_back_stay_valid`, random networks in `tests/mixed.rs`; `test_adoption.py` | none |
| What is not certain is said and stops nothing, and so does a value that the program leaves to a person | `sync/others.rs` | **T** `mixed::what_is_not_certain_is_said_and_stops_nothing`, `mixed::code_that_may_reach_anything_is_named`, `mixed::values_of_people_on_our_operators_count`; `test_adoption.py` | paths that a script puts together |
| A loop that only people made is theirs | `flow.rs` `cycle_through`, `feasible.py` `no_cycles` | **T** `mixed::a_loop_that_only_people_made_is_theirs`; `test_adoption.py` | none |
| Taking over changes nothing but the mark, and only what the program describes | `sync/adopt.rs`, `client/change.rs` `take_over`, `introspect.py` `take_over` | **T** `identity::a_plan_takes_over_what_the_program_describes_and_nothing_else`; `test_adoption.py` | a live run |
| Clones, files, Replicators, docked operators and other projects keep what is theirs | `sync/adopt.rs` `openable`, `made_by`, `introspect.py` `closed`, `owner_of`, `apply.py` `may_adopt` | `test_adoption.py` | how a live Replicator marks its copies |
| Every conflict about identities says what can be done | `sync.rs` `help` | `test_adoption.py` | none |

## Second audit

"live" is TouchDesigner 2025.33230 with bridge 2.19.0, in a component made for the test.

| Promise | Where | Evidence | Open |
|---|---|---|---|
| A reference to a component around the operator names that component | `names.rs`, `rules.py` `inward`, `outward` | `test_code.py` `test_a_component_around_an_operator_is_called_as_touchdesigner_reads_it`; live with bridge 2.19.1: how names and dots are resolved, in parameters and in `op()`, and the repaired form | none |
| A clone that TouchDesigner has filled can go again | `reading.py` `_copied`, `plan/removal.rs` | `test_interfaces.py` `test_a_filled_clone_can_go_again`; live with bridge 2.19.1: the clone, its own value inside, the removal | none |
| A clone with contents of the program is a warning | `validate.rs` `replaced` | **T** `interfaces::a_clone_with_contents_of_its_own_is_a_warning`; live: TouchDesigner replaced them | none |
| Particles, bones, panels and components that read each other need nothing opaque | as above, `contracts.json` | live: no loop is reported, with bones driven by `export` | none |
| Both sides read a path alike, also in TDXN and after a new name | `names.rs` `walk`, `rules.py` `_walk`, `tdxn/read.rs` | **T** `bridge::the_table_of_paths_agrees_with_the_python_host`, `tdxn::dots_in_a_component_name_the_component_around`; `test_host.py` `test_the_table_of_paths` | none |
| The bridge takes every list of controls that compiles | `controls.rs` `problem`, `rules.py` `controls` | **T** `bridge::the_table_of_controls_agrees_with_the_python_host`, `interfaces::what_the_bridge_would_not_take_is_said_at_the_control`; `test_host.py` `test_the_table_of_controls` | none |
| What a person has in a clone does not go with it | `reading.py` `_copies` | `test_interfaces.py` `test_what_a_person_has_in_a_clone_keeps_it`, `test_equal_shape_does_not_make_the_work_of_a_person_a_copy` | a live run |
| Equal names, types and values never make the work of a person removable, at any depth, also as a utility node and after the project was opened again | `reading.py` `strangers`, `_copies`, `writing.py` `delete` | `test_ownership.py` `test_a_component_goes_only_with_what_touchdesigner_put_there`, `test_an_equal_operator_made_after_opening_the_project_keeps_its_component`, `test_work_of_a_person_is_kept_after_opening_the_project`; `test_interfaces.py` `test_a_clone_and_its_master_go_together` | an operator in a clone that equals the one of the master counts as a copy |
| Uses, restored references and code are read by one path rule, also with `.`, `..`, `//` and full paths | `rules.py` `place`, `names.rs` `place`, `uses.py` `_named` | **T** `bridge::the_table_of_paths_agrees_with_the_python_host`; `test_host.py` `test_the_table_of_paths`, `test_a_use_is_found_by_the_same_paths`; the rule was observed live in build 2025.33230 | `NAME/..` is read by its text; TouchDesigner found nothing there. Paths that a script puts together |
| An unknown read is said also when it is the only finding | `sync/others.rs` | **T** `mixed::an_unknown_read_is_said_also_when_it_is_the_only_finding` | none |
| Another protocol or another format of the confirmed state is refused with the way out | `client.rs` `greet`, `sync/base.rs` `parse` | `test_cli.py` Versions, `test_existing_operators_are_taken_over_explicitly` | none |
| Facts that the bridge repeats are those of the contracts | `rules.py` | `test_host.py` `test_constants_are_those_of_the_contracts` | none |
