//! `copilot-dispatch` runs a work order's agent through the Copilot command-line program.
//!
//! This test binary is also the stand-in for that program. When `STAND_IN_COPILOT` names a
//! directory, the binary records its arguments there and answers from that directory instead of
//! running an agent. A plain test harness lets one binary play both parts.
#![expect(
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "A plain harness has no cfg(test), so it reports through standard output, and its \
              tests and stand-in fail by panicking, as libtest tests do."
)]
mod dispatch;
#[path = "../shared/harness.rs"]
mod harness;
mod models;
mod outputs;
mod replies;
mod spending;
mod stand_in;
mod streams;
mod support;

use std::{env, path::Path, process::ExitCode};

/// Each test, by name.
const TESTS: &[harness::Test] = &[
    (
        "question_after_the_file_routes_back",
        outputs::question_after_the_file_routes_back,
    ),
    (
        "question_after_the_file_fails_without_a_route_back",
        outputs::question_after_the_file_fails_without_a_route_back,
    ),
    (
        "stale_output_file_is_not_the_output",
        outputs::stale_output_file_is_not_the_output,
    ),
    (
        "undeletable_earlier_result_refuses_the_call",
        outputs::undeletable_earlier_result_refuses_the_call,
    ),
    (
        "non_utf8_output_file_fails",
        outputs::non_utf8_output_file_fails,
    ),
    (
        "non_object_output_file_fails",
        outputs::non_object_output_file_fails,
    ),
    (
        "output_file_with_a_byte_order_mark_is_the_output",
        outputs::output_file_with_a_byte_order_mark_is_the_output,
    ),
    (
        "large_output_file_is_the_output",
        outputs::large_output_file_is_the_output,
    ),
    (
        "output_file_beats_a_cut_off_reply",
        outputs::output_file_beats_a_cut_off_reply,
    ),
    (
        "output_file_beats_a_reply_that_lost_events",
        outputs::output_file_beats_a_reply_that_lost_events,
    ),
    (
        "malformed_output_file_fails_at_its_position",
        outputs::malformed_output_file_fails_at_its_position,
    ),
    (
        "reply_result_is_used_without_an_output_file",
        outputs::reply_result_is_used_without_an_output_file,
    ),
    (
        "runs_the_step_agent_with_its_prompt",
        dispatch::runs_the_step_agent_with_its_prompt,
    ),
    (
        "a_unit_is_ten_ai_credits_by_default",
        dispatch::a_unit_is_ten_ai_credits_by_default,
    ),
    (
        "long_prompt_goes_to_a_file",
        dispatch::long_prompt_goes_to_a_file,
    ),
    (
        "missing_usage_charges_the_reservation",
        dispatch::missing_usage_charges_the_reservation,
    ),
    (
        "failed_copilot_still_reports_its_spending",
        dispatch::failed_copilot_still_reports_its_spending,
    ),
    (
        "reply_without_json_fails",
        dispatch::reply_without_json_fails,
    ),
    (
        "truncated_reply_is_not_json",
        replies::truncated_reply_is_not_json,
    ),
    (
        "malformed_reply_keeps_no_nested_object",
        replies::malformed_reply_keeps_no_nested_object,
    ),
    (
        "unmatched_brace_in_notes_keeps_the_result",
        replies::unmatched_brace_in_notes_keeps_the_result,
    ),
    ("array_reply_is_not_json", replies::array_reply_is_not_json),
    (
        "declined_question_routes_back_to_scope",
        replies::declined_question_routes_back_to_scope,
    ),
    (
        "behavior_question_routes_back_to_discovery",
        replies::behavior_question_routes_back_to_discovery,
    ),
    (
        "header_scope_and_select_questions_route_to_discovery",
        replies::header_scope_and_select_questions_route_to_discovery,
    ),
    (
        "question_without_a_route_back_fails_as_a_question",
        replies::question_without_a_route_back_fails_as_a_question,
    ),
    (
        "question_after_the_result_keeps_no_output",
        replies::question_after_the_result_keeps_no_output,
    ),
    (
        "question_reply_fails_the_attempt",
        replies::question_reply_fails_the_attempt,
    ),
    (
        "agent_reply_stays_out_of_the_report",
        dispatch::agent_reply_stays_out_of_the_report,
    ),
    (
        "step_without_a_prompt_is_refused",
        dispatch::step_without_a_prompt_is_refused,
    ),
    (
        "missing_copilot_spends_nothing",
        dispatch::missing_copilot_spends_nothing,
    ),
    (
        "limit_under_copilot_minimum_is_refused",
        dispatch::limit_under_copilot_minimum_is_refused,
    ),
    ("trust_folder_is_refused", dispatch::trust_folder_is_refused),
    (
        "missing_copilot_uses_no_attempt",
        dispatch::missing_copilot_uses_no_attempt,
    ),
    (
        "model_for_agent_replaces_the_shared_model",
        models::model_for_agent_replaces_the_shared_model,
    ),
    (
        "malformed_model_for_is_refused",
        models::malformed_model_for_is_refused,
    ),
    (
        "repair_attempt_runs_on_the_repair_model",
        models::repair_attempt_runs_on_the_repair_model,
    ),
    (
        "dropped_events_keep_no_output",
        streams::dropped_events_keep_no_output,
    ),
    (
        "other_dropped_events_keep_the_reply",
        streams::other_dropped_events_keep_the_reply,
    ),
    (
        "earlier_drops_leave_a_later_reply",
        streams::earlier_drops_leave_a_later_reply,
    ),
    (
        "dropped_events_fail_the_attempt",
        streams::dropped_events_fail_the_attempt,
    ),
    (
        "recorded_session_keeps_the_reply",
        streams::recorded_session_keeps_the_reply,
    ),
    (
        "reply_that_lost_events_keeps_its_record",
        streams::reply_that_lost_events_keeps_its_record,
    ),
    (
        "question_only_in_the_record_routes_back_despite_the_file",
        streams::question_only_in_the_record_routes_back_despite_the_file,
    ),
    (
        "valid_file_stands_without_a_usable_record",
        streams::valid_file_stands_without_a_usable_record,
    ),
    (
        "recorded_reply_without_a_result_keeps_no_output",
        streams::recorded_reply_without_a_result_keeps_no_output,
    ),
    (
        "recorded_reply_passes_the_attempt",
        streams::recorded_reply_passes_the_attempt,
    ),
    (
        "unfinished_or_unreadable_record_keeps_no_output",
        streams::unfinished_or_unreadable_record_keeps_no_output,
    ),
    (
        "record_with_a_blank_line_keeps_no_output",
        streams::record_with_a_blank_line_keeps_no_output,
    ),
    (
        "record_ending_in_a_message_without_text_keeps_no_output",
        streams::record_ending_in_a_message_without_text_keeps_no_output,
    ),
    (
        "drop_without_a_session_keeps_no_output",
        streams::drop_without_a_session_keeps_no_output,
    ),
    (
        "drop_with_a_path_for_a_session_keeps_no_output",
        streams::drop_with_a_path_for_a_session_keeps_no_output,
    ),
    (
        "drop_without_a_home_keeps_no_output",
        streams::drop_without_a_home_keeps_no_output,
    ),
    (
        "record_without_a_message_keeps_no_output",
        streams::record_without_a_message_keeps_no_output,
    ),
    (
        "time_limit_stop_charges_recorded_spending",
        spending::time_limit_stop_charges_recorded_spending,
    ),
    (
        "recorded_spending_matches_the_usage_report",
        spending::recorded_spending_matches_the_usage_report,
    ),
    (
        "time_limit_stop_without_a_record_charges_the_reservation",
        spending::time_limit_stop_without_a_record_charges_the_reservation,
    ),
    (
        "a_rewritten_record_withdraws_its_spending",
        spending::a_rewritten_record_withdraws_its_spending,
    ),
    (
        "chosen_sessions_get_no_session_id_or_spending",
        spending::chosen_sessions_get_no_session_id_or_spending,
    ),
];

#[expect(
    clippy::disallowed_methods,
    reason = "the test harness owns its environment, arguments, and scratch directories"
)]
fn main() -> ExitCode {
    if let Some(dir) = env::var_os(stand_in::VAR) {
        return stand_in::copilot(Path::new(&dir));
    }
    let args: Vec<String> = env::args().skip(1).collect();
    harness::main(TESTS, &args)
}
