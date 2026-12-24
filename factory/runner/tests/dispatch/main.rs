//! `runner run` dispatches agent steps through a dispatch program and keeps its own record.
//!
//! This test binary is also the stand-in dispatch program. The runner starts it as
//! `<this binary> stand-in <script> <order>`, and it answers from the script instead of an agent.
//! `<this binary> heartbeat <file>` is a grandchild process the stand-in can start.
//! `<this binary> judge <expected> <actual>` is a check program that a test can replace.
//! `<this binary> listed <expected> <actual>` is a check program that exits 3 for an empty list.
//! `<this binary> noisy <expected> <actual>` is a check program that prints a long log on failure.
//! A plain test harness lets one binary play both parts.
#![expect(
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "A plain harness has no cfg(test), so it reports through standard output, and its \
              tests and stand-in fail by panicking, as libtest tests do."
)]
mod check_fixture;
mod evidence;
#[path = "../../../../xtask/tests/support/executable.rs"]
mod executable;
#[path = "../../../../xtask/tests/support/executable_copy.rs"]
mod executable_copy;
mod folder;
#[path = "../shared/harness.rs"]
mod harness;
mod harness_options;
mod interruption;
mod lookup;
mod older_records;
mod pinned;
mod pins;
mod repair;
mod revalidate;
mod run;
mod shipped;
mod stand_in;
mod support;
mod timeout;

use std::{env, process::ExitCode};

/// Each test, by name.
const TESTS: &[harness::Test] = &[
    (
        "dispatch_uses_runner_work_order",
        run::dispatch_uses_runner_work_order,
    ),
    (
        "dispatch_renders_the_step_check",
        run::dispatch_renders_the_step_check,
    ),
    (
        "agent_without_a_definition_gets_the_draft_check",
        run::agent_without_a_definition_gets_the_draft_check,
    ),
    (
        "rejected_agent_definition_fails_the_dispatch",
        run::rejected_agent_definition_fails_the_dispatch,
    ),
    #[cfg(unix)]
    (
        "rendered_check_survives_a_shell",
        run::rendered_check_survives_a_shell,
    ),
    ("run_completes_a_workflow", run::run_completes_a_workflow),
    ("run_shows_a_held_block", run::run_shows_a_held_block),
    (
        "resume_after_kill_skips_completed_steps",
        run::resume_after_kill_skips_completed_steps,
    ),
    (
        "called_step_resumes_in_place_after_a_kill",
        run::called_step_resumes_in_place_after_a_kill,
    ),
    (
        "resume_keeps_cumulative_spending",
        run::resume_keeps_cumulative_spending,
    ),
    (
        "failed_dispatch_keeps_runner_record",
        run::failed_dispatch_keeps_runner_record,
    ),
    (
        "stop_before_pauses_without_dispatching_the_step",
        run::stop_before_pauses_without_dispatching_the_step,
    ),
    (
        "time_limit_stops_the_whole_process_tree",
        timeout::time_limit_stops_the_whole_process_tree,
    ),
    (
        "slot_waits_do_not_count_toward_the_time_limit",
        timeout::slot_waits_do_not_count_toward_the_time_limit,
    ),
    (
        "work_past_the_time_limit_is_stopped_despite_slot_waits",
        timeout::work_past_the_time_limit_is_stopped_despite_slot_waits,
    ),
    (
        "reported_waits_extend_the_limit_at_most_once",
        timeout::reported_waits_extend_the_limit_at_most_once,
    ),
    (
        "reported_waits_count_no_more_than_the_time_run",
        timeout::reported_waits_count_no_more_than_the_time_run,
    ),
    (
        "a_malformed_wait_line_does_not_hide_valid_waits",
        timeout::a_malformed_wait_line_does_not_hide_valid_waits,
    ),
    (
        "invalid_time_limit_leaves_a_new_run_id_free",
        timeout::invalid_time_limit_leaves_a_new_run_id_free,
    ),
    (
        "invalid_time_limit_leaves_a_waiting_run_unchanged",
        timeout::invalid_time_limit_leaves_a_waiting_run_unchanged,
    ),
    (
        "invalid_time_limit_leaves_an_interrupted_run_unchanged",
        timeout::invalid_time_limit_leaves_an_interrupted_run_unchanged,
    ),
    (
        "unstarted_work_uses_no_attempt",
        interruption::unstarted_work_uses_no_attempt,
    ),
    (
        "failure_before_starting_uses_no_attempt",
        interruption::failure_before_starting_uses_no_attempt,
    ),
    (
        "long_dispatch_error_keeps_its_end",
        interruption::long_dispatch_error_keeps_its_end,
    ),
    (
        "missing_dispatch_program_names_path",
        interruption::missing_dispatch_program_names_path,
    ),
    (
        "interrupted_work_reruns_past_attempt_limit",
        interruption::interrupted_work_reruns_past_attempt_limit,
    ),
    (
        "interrupted_work_is_charged_its_saved_report",
        interruption::interrupted_work_is_charged_its_saved_report,
    ),
    (
        "settle_ends_a_stopped_runners_work",
        interruption::settle_ends_a_stopped_runners_work,
    ),
    (
        "free_interruptions_use_up_attempts",
        interruption::free_interruptions_use_up_attempts,
    ),
    (
        "interrupted_unstarted_work_uses_no_attempt",
        interruption::interrupted_unstarted_work_uses_no_attempt,
    ),
    (
        "results_cite_the_prompt_file_their_dispatch_reported",
        interruption::results_cite_the_prompt_file_their_dispatch_reported,
    ),
    (
        "running_run_keeps_its_workflow_and_reads_prompts_and_checks_live",
        pinned::running_run_keeps_its_workflow_and_reads_prompts_and_checks_live,
    ),
    (
        "summary_lists_commands_state_and_actions",
        evidence::summary_lists_commands_state_and_actions,
    ),
    (
        "summary_names_each_terminal_state",
        evidence::summary_names_each_terminal_state,
    ),
    (
        "summary_hides_forwarded_arguments",
        evidence::summary_hides_forwarded_arguments,
    ),
    (
        "summary_names_a_run_that_has_not_finished",
        evidence::summary_names_a_run_that_has_not_finished,
    ),
    (
        "summary_separates_a_blocked_pass_from_a_failure",
        evidence::summary_separates_a_blocked_pass_from_a_failure,
    ),
    (
        "test_git_ignores_host_configuration",
        evidence::test_git_ignores_host_configuration,
    ),
    (
        "action_needs_a_commit_from_the_workdir",
        evidence::action_needs_a_commit_from_the_workdir,
    ),
    (
        "action_supersedes_recorded_commits",
        evidence::action_supersedes_recorded_commits,
    ),
    (
        "action_supersedes_chains_and_pruned_commits",
        evidence::action_supersedes_chains_and_pruned_commits,
    ),
    (
        "supply_and_authorize_are_recorded",
        evidence::supply_and_authorize_are_recorded,
    ),
    (
        "next_submit_and_act_are_recorded",
        evidence::next_submit_and_act_are_recorded,
    ),
    (
        "next_that_fails_is_not_recorded",
        evidence::next_that_fails_is_not_recorded,
    ),
    (
        "supply_refused_for_the_clock_leaves_nothing_behind",
        evidence::supply_refused_for_the_clock_leaves_nothing_behind,
    ),
    (
        "malformed_clock_is_refused",
        evidence::malformed_clock_is_refused,
    ),
    (
        "commands_recorded_without_a_time_still_read",
        older_records::commands_recorded_without_a_time_still_read,
    ),
    (
        "the_first_command_of_an_older_record_is_not_a_start",
        older_records::the_first_command_of_an_older_record_is_not_a_start,
    ),
    (
        "summary_matches_the_evidence_check_fixture",
        check_fixture::summary_matches_the_evidence_check_fixture,
    ),
    (
        "start_accepts_a_prepared_run_folder",
        folder::start_accepts_a_prepared_run_folder,
    ),
    (
        "standalone_start_records_the_run_once",
        folder::standalone_start_records_the_run_once,
    ),
    (
        "start_takes_over_a_folder_a_stopped_start_left",
        folder::start_takes_over_a_folder_a_stopped_start_left,
    ),
    (
        "start_refuses_names_the_runner_writes_even_as_links",
        folder::start_refuses_names_the_runner_writes_even_as_links,
    ),
    (
        "overlapping_starts_claim_the_run_once",
        folder::overlapping_starts_claim_the_run_once,
    ),
    (
        "retry_prompt_names_earlier_failure",
        repair::retry_prompt_names_earlier_failure,
    ),
    (
        "failure_transition_redispatches_with_repair_task",
        repair::failure_transition_redispatches_with_repair_task,
    ),
    (
        "changed_input_drops_earlier_repair_tasks",
        repair::changed_input_drops_earlier_repair_tasks,
    ),
    (
        "changed_input_drops_a_later_steps_repair_task",
        repair::changed_input_drops_a_later_steps_repair_task,
    ),
    (
        "changed_input_drops_a_repair_read_through_an_intermediate_step",
        repair::changed_input_drops_a_repair_read_through_an_intermediate_step,
    ),
    (
        "repair_prompt_quotes_check_output_as_data",
        repair::repair_prompt_quotes_check_output_as_data,
    ),
    (
        "repair_prompt_keeps_the_end_of_a_long_check_output",
        repair::repair_prompt_keeps_the_end_of_a_long_check_output,
    ),
    (
        "repair_prompt_carries_the_check_findings",
        repair::repair_prompt_carries_the_check_findings,
    ),
    (
        "repair_prompt_quotes_only_findings_before_trailing_output",
        repair::repair_prompt_quotes_only_findings_before_trailing_output,
    ),
    (
        "repair_prompt_bounds_many_cut_finding_details",
        repair::repair_prompt_bounds_many_cut_finding_details,
    ),
    (
        "repair_prompt_shares_the_limit_among_finding_details",
        repair::repair_prompt_shares_the_limit_among_finding_details,
    ),
    (
        "repair_prompt_keeps_the_end_of_a_finding_detail",
        repair::repair_prompt_keeps_the_end_of_a_finding_detail,
    ),
    (
        "repair_prompt_keeps_the_last_whole_findings",
        repair::repair_prompt_keeps_the_last_whole_findings,
    ),
    (
        "committed_work_without_its_list_is_asked_again",
        repair::committed_work_without_its_list_is_asked_again,
    ),
    (
        "missing_list_without_new_commits_fails_the_attempt",
        repair::missing_list_without_new_commits_fails_the_attempt,
    ),
    (
        "status_three_without_opting_in_fails_the_attempt",
        repair::status_three_without_opting_in_fails_the_attempt,
    ),
    (
        "second_missing_list_fails_the_attempt",
        repair::second_missing_list_fails_the_attempt,
    ),
    (
        "resumed_attempt_on_earlier_commits_is_asked_again",
        repair::resumed_attempt_on_earlier_commits_is_asked_again,
    ),
    (
        "answer_on_earlier_commits_is_not_asked_again",
        repair::answer_on_earlier_commits_is_not_asked_again,
    ),
    (
        "resumed_attempt_without_any_commits_fails_the_attempt",
        repair::resumed_attempt_without_any_commits_fails_the_attempt,
    ),
    (
        "commit_already_asked_about_is_not_asked_again",
        repair::commit_already_asked_about_is_not_asked_again,
    ),
    (
        "commits_of_a_failed_attempt_are_asked_about",
        repair::commits_of_a_failed_attempt_are_asked_about,
    ),
    (
        "interrupted_answer_is_not_asked_again",
        repair::interrupted_answer_is_not_asked_again,
    ),
    (
        "shipped_check_asks_a_committed_build_for_its_list",
        shipped::shipped_check_asks_a_committed_build_for_its_list,
    ),
    (
        "agent_runs_the_step_check_on_its_draft",
        shipped::agent_runs_the_step_check_on_its_draft,
    ),
    (
        "steps_that_commit_go_to_an_agent_with_a_shell",
        shipped::steps_that_commit_go_to_an_agent_with_a_shell,
    ),
    (
        "agent_with_a_shell_gets_the_draft_check",
        shipped::agent_with_a_shell_gets_the_draft_check,
    ),
    (
        "agent_without_a_shell_gets_no_draft_check",
        shipped::agent_without_a_shell_gets_no_draft_check,
    ),
    (
        "reply_without_a_draft_check_still_fails_the_step_check",
        shipped::reply_without_a_draft_check_still_fails_the_step_check,
    ),
    (
        "target_base_notes_do_not_repeat_the_crate_step",
        shipped::target_base_notes_do_not_repeat_the_crate_step,
    ),
    (
        "revalidate_keeps_a_passing_step",
        revalidate::revalidate_keeps_a_passing_step,
    ),
    (
        "revalidate_sends_a_failing_step_to_repair",
        revalidate::revalidate_sends_a_failing_step_to_repair,
    ),
    (
        "revalidate_step_limits_the_scope",
        revalidate::revalidate_step_limits_the_scope,
    ),
    (
        "revalidate_records_each_check_and_its_hash",
        revalidate::revalidate_records_each_check_and_its_hash,
    ),
    (
        "revalidate_rejects_what_it_cannot_check",
        revalidate::revalidate_rejects_what_it_cannot_check,
    ),
    (
        "revalidate_reports_a_block_when_the_failure_has_no_repair",
        revalidate::revalidate_reports_a_block_when_the_failure_has_no_repair,
    ),
    (
        "rejected_result_no_longer_covers_required_checks",
        revalidate::rejected_result_no_longer_covers_required_checks,
    ),
    (
        "each_spelling_of_a_program_finds_its_file",
        lookup::each_spelling_of_a_program_finds_its_file,
    ),
    #[cfg(unix)]
    (
        "relative_and_empty_path_entries_start_from_the_workdir",
        lookup::relative_and_empty_path_entries_start_from_the_workdir,
    ),
    #[cfg(unix)]
    (
        "path_entry_without_an_executable_file_is_skipped",
        lookup::path_entry_without_an_executable_file_is_skipped,
    ),
    #[cfg(windows)]
    (
        "program_beside_the_runner_comes_before_path",
        lookup::program_beside_the_runner_comes_before_path,
    ),
    #[cfg(windows)]
    (
        "system_folders_come_before_path",
        lookup::system_folders_come_before_path,
    ),
    (
        "changed_check_blocks_before_its_step_runs",
        pins::changed_check_blocks_before_its_step_runs,
    ),
    (
        "changed_check_does_not_judge_finished_work",
        pins::changed_check_does_not_judge_finished_work,
    ),
    (
        "revalidate_refuses_a_changed_check",
        pins::revalidate_refuses_a_changed_check,
    ),
    (
        "revalidate_refuses_a_check_replaced_before_it_starts",
        pins::revalidate_refuses_a_check_replaced_before_it_starts,
    ),
    (
        "revalidate_runs_the_check_file_it_records",
        pins::revalidate_runs_the_check_file_it_records,
    ),
    (
        "run_keeps_work_that_finished_while_its_check_changed",
        pins::run_keeps_work_that_finished_while_its_check_changed,
    ),
    (
        "check_found_after_start_is_pinned_when_needed",
        pins::check_found_after_start_is_pinned_when_needed,
    ),
    (
        "worker_count_forms_select_the_same_tests",
        harness_options::worker_count_forms_select_the_same_tests,
    ),
    (
        "invalid_worker_count_fails",
        harness_options::invalid_worker_count_fails,
    ),
    (
        "skip_and_exact_narrow_the_selection",
        harness_options::skip_and_exact_narrow_the_selection,
    ),
    (
        "arguments_after_the_separator_are_name_filters",
        harness_options::arguments_after_the_separator_are_name_filters,
    ),
    (
        "explicit_worker_count_limits_the_tests_that_run_at_once",
        harness_options::explicit_worker_count_limits_the_tests_that_run_at_once,
    ),
    (
        "default_worker_count_limits_the_tests_that_run_at_once",
        harness_options::default_worker_count_limits_the_tests_that_run_at_once,
    ),
];

#[expect(
    clippy::disallowed_methods,
    reason = "the test harness owns its environment, arguments, and scratch directories"
)]
fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if let [mode, script, order] = args.as_slice()
        && mode == "stand-in"
    {
        return stand_in::dispatch(script, order);
    }
    if let [mode, expected, actual] = args.as_slice()
        && mode == "judge"
    {
        return stand_in::judge(expected, actual);
    }
    if let [mode, expected, actual] = args.as_slice()
        && mode == "listed"
    {
        return stand_in::listed(expected, actual);
    }
    if let [mode, expected, actual] = args.as_slice()
        && mode == "noisy"
    {
        return stand_in::noisy(expected, actual);
    }
    if let [mode, file] = args.as_slice()
        && mode == "heartbeat"
    {
        return stand_in::heartbeat(file);
    }
    harness::main(TESTS, &args)
}
