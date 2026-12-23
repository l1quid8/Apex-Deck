//! What a Helper receipt or refusal code means for the planner's next choice. The sentences are fixed
//! text: neither the code nor anything from the screen is ever repeated into them.

/// Drops the `refused:` wrapper and any trailing note, as the Helper's own short code does.
fn bare(detail: &str) -> &str {
  let detail = detail.strip_prefix("refused:").unwrap_or(detail);
  detail.split([';', ' ', ':']).next().unwrap_or("")
}

/// One plain sentence that helps choose differently; unknown -> None.
pub(super) fn explain(detail: &str) -> Option<&'static str> {
  Some(match bare(detail) {
    // Delivered, or possibly delivered.
    "changed" => "The step went through and the window changed.",
    "title_matched" => "The click went through and the title matches what was wanted.",
    "playback_advanced" => "The click went through and playback started.",
    "address_staged" => "The address is typed in but not opened yet.",
    "address_loaded" => "The page at that address has opened.",
    "no_input" => "Nothing needed to be sent for that step.",
    "no_visible_change" => "The step was sent but nothing visibly changed. Check the window, then try another way.",
    "not_checked" => "The step was sent but its result is unconfirmed. Look before doing anything again.",
    "delivery_uncertain" | "uncertain" => "The step may or may not have happened. Look before repeating it.",

    // The window or the control is not as it was when the step was chosen.
    "stale" | "ax_stale" | "stale_geometry" | "frame_changed" | "view_mismatch" => {
      "The window changed before the step could be sent. Look again and choose from what is there now."
    }
    "content_changed" | "ax_content_changed" => "What is shown there changed. Look again before choosing.",
    "moved" | "ax_moved" => "It moved. Look again and use its new place.",
    "target_changed" | "element_changed" | "ax_element_changed" | "role_changed" | "ax_role_changed" => {
      "That control is no longer the same. Look again and pick it afresh."
    }
    "target_gone" | "ax_target_gone" => "It is no longer there. Choose something that is shown now.",
    "unknown_ref" | "ax_unknown_ref" => "That item is not in the current view. Pick one that is listed now.",
    "revalidate_failed" | "hit_test_failed" => "It could not be checked just before acting. Look again or reach it another way.",
    "binding_mismatch" | "point_window_mismatch" => "That step belonged to a different window. Choose again in the current one.",
    "window_moved_or_closed" | "window_not_found" => "The window moved or closed. Choose another window or open it again.",
    "search_changed" => "The search box or its results changed. Look again before searching or picking.",

    // Something about the place or the control.
    "occluded" | "ax_occluded" | "window_covered" => {
      "Something else on the screen covers it. Move or close what covers it, or reach it another way."
    }
    "disabled" | "ax_disabled" => "That control is turned off right now. Do what enables it first, or choose another.",
    "outside_window" | "ax_outside_window" | "point_outside_window" | "outside_image" | "image_point_out_of_bounds" | "in_padding" => {
      "That spot is outside the window. Scroll it into view or pick a spot inside."
    }
    "island_area" | "ax_island_area" => "That spot is under the status overlay at the top of the screen. Reach it another way.",
    "point_on_computer_use_prompt" => "That spot is on a permission prompt, which the person has to answer.",
    "pixel_target_has_no_control" => "There is no control at that spot. Pick a listed control instead.",
    "protected_field" | "ax_protected_field" => "That is a protected field. The person has to fill it in.",
    "scroll_owner_unknown" => "It is unclear what would scroll there. Scroll a listed area or use the keyboard.",
    "minimized_or_hidden_window" => "That window is minimized or hidden. Switch to it so it is shown first.",

    // Typing and text boxes.
    "not_a_text_field" => "That is not a text box. Pick a text box.",
    "field_not_readable" | "editable_value_or_selection_unavailable" => {
      "What is in that box cannot be read. Click into it and type, or use another box."
    }
    "field_not_editable" => "That box cannot be edited. Choose another or make it editable first.",
    "field_already_matches" => "The box already holds that text. Go on to the next step.",
    "field_focus_failed" | "field_hit_unverified" | "field_preparation_failed" => {
      "The box could not be made ready for typing. Click it first, or use another box."
    }
    "field_focus_changed" | "focus_unknown" => "The typing cursor is not where expected. Click the box again first.",
    "field_changed" | "field_changed_before_dispatch" | "field_value_changed" | "editable_state_changed" => {
      "The box changed while it was being filled. Look at what it holds before typing again."
    }
    "selection_failed" | "selection_unverified" | "invalid_selection" | "selected_text_failed" => {
      "The existing text could not be selected. Click into the box and edit it another way."
    }
    "set_value_failed" | "write_failed" | "text_rejected" => "The box would not take the text. Try typing it, or use another box.",
    "character_too_long" => "Part of that text cannot be typed. Use simpler characters.",

    // Keys, delivery and what a step may ask for.
    "unsupported_key" => "That key is not available. Use another key or a control.",
    "shortcut_blocked" => "That shortcut is not allowed. Use a listed control or menu instead.",
    "return_not_allowed" | "submit_unarmed" => "Return is not allowed here. Use the visible button, or ask the person.",
    "background_click_unavailable" | "background_keyboard_auth_unavailable" => {
      "That cannot be sent while the app is in the background. Bring its window forward or use another control."
    }
    "foreground_keyboard_busy" => "The keyboard is in use. Wait a moment and try again.",
    "event_creation_failed" | "not_delivered" => "The step could not be sent. Look again and try another way.",
    "bad_value" | "invalid_element" | "bad_geometry" => "Part of that step was not valid. Choose a different value or target.",
    "bad_proposal" | "invalid_arguments" | "unexpected_arguments" | "unknown_tool" => {
      "That kind of step does not fit here. Choose a different one."
    }
    "not_allowed" | "not_approved" | "observation_only_access" | "read_access_cannot_launch_app" => {
      "That step is not permitted. Choose something else or ask the person."
    }
    "action_replayed" | "already_attempted" => "That step was already attempted. Look at the result before choosing again.",
    "cue_pending" => "A step is still waiting for the person to confirm it.",

    // Stops and the person.
    "cancelled_or_stopped" | "not_open" | "turn_unregistered_or_ended" => "The task was stopped, so nothing more can be sent.",
    "human_input_during_action" => "The person used the Mac during the step. Wait, then look again.",
    "fence_closed" => "Control is paused. Wait until it resumes.",
    "human_event_tap_unavailable" | "takeover_lock_unconfirmed" => {
      "Input cannot be watched safely right now, so the person has to check ApexDriver."
    }
    "session_locked_or_unavailable" => "The Mac is locked or unavailable. The person has to unlock it.",
    "accessibility_not_trusted" | "computer_use_disabled_or_access_denied" => {
      "ApexDriver lacks permission. The person has to grant it."
    }

    // Seeing the window.
    "capture_unavailable" | "ax_capture_unavailable" | "selected_window_capture_failed" | "screenshot_deadline"
    | "shareable_window_metadata_unavailable" | "image_geometry_unavailable" | "jpeg_encoding_failed"
    | "invalid_or_oversized_jpeg" | "no_screenshot" => "The window could not be pictured. Use listed controls or look again.",
    "window_identity_unavailable" | "window_unverified_or_protected" | "invalid_window_id" => {
      "That window cannot be safely worked in. Choose another."
    }

    // Choosing and opening apps.
    "app_not_found" => "No app by that name was found. Check the name or ask the person.",
    "app_ambiguous" | "target_ambiguous" => "More than one thing fits that name. Say which one, or ask the person.",
    "app_has_no_window" => "That app has no window. Open one first.",
    "app_would_not_come_forward" => "The app would not come to the front. Try its window again or ask the person.",
    "app_grant_required" | "app_grant_denied" | "app_grant_deadline" => "The person has to allow that app before it can be used.",
    "protected_or_invalid_app" | "protected_or_unavailable_app" | "browser_target" | "target_refused" => {
      "ApexDriver will not work in that app this way. Choose another way or leave it to the person."
    }
    "app_identity_changed" | "app_identity_unavailable" | "running_app_identity_changed" | "app_id_not_plain_ascii" => {
      "The app's identity could not be confirmed. Choose another or ask the person."
    }
    "target_unavailable" | "target_not_running_or_ambiguous" | "unavailable" => {
      "That is not available right now. Choose another window or open it first."
    }
    "browser_unavailable" | "browser_timeout" => "The browser did not respond. Wait, or work in its window directly.",
    "launch_deadline" | "entry_timeout" | "action_lease_expired" | "action_owner_busy" => {
      "That took too long or something else was busy. Wait, then look again."
    }
    "assistant_full_access_binding_invalid" | "authenticated_daemon_required" | "binding_must_precede_protocol"
    | "prompt_free_binding_invalid" | "turn_binding_invalid" | "turn_already_registered" => {
      "The connection to ApexDriver is not set up for this. The person has to restart the task."
    }
    _ => return None,
  })
}

/// True only for codes that prove nothing was sent and mean the screen moved on: a fresh look may
/// simply try again. Codes that can follow a first click or selection stay out.
pub(super) fn retryable(detail: &str) -> bool {
  matches!(
    bare(detail),
    "stale" | "ax_stale" | "stale_geometry" | "frame_changed" | "view_mismatch" | "content_changed"
      | "ax_content_changed" | "moved" | "ax_moved" | "target_changed" | "element_changed" | "ax_element_changed"
      | "role_changed" | "ax_role_changed" | "target_gone" | "ax_target_gone" | "search_changed"
      | "field_changed_before_dispatch"
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  const CODES: &str = "changed title_matched playback_advanced address_staged address_loaded no_input no_visible_change
    not_checked delivery_uncertain uncertain stale ax_stale stale_geometry frame_changed view_mismatch content_changed
    ax_content_changed moved ax_moved target_changed element_changed ax_element_changed role_changed ax_role_changed
    target_gone ax_target_gone unknown_ref ax_unknown_ref revalidate_failed hit_test_failed binding_mismatch
    point_window_mismatch window_moved_or_closed window_not_found search_changed occluded ax_occluded window_covered
    disabled ax_disabled outside_window ax_outside_window point_outside_window outside_image image_point_out_of_bounds
    in_padding island_area ax_island_area point_on_computer_use_prompt pixel_target_has_no_control protected_field
    ax_protected_field scroll_owner_unknown minimized_or_hidden_window not_a_text_field field_not_readable
    editable_value_or_selection_unavailable field_not_editable field_already_matches field_focus_failed
    field_hit_unverified field_preparation_failed field_focus_changed focus_unknown field_changed
    field_changed_before_dispatch field_value_changed editable_state_changed selection_failed selection_unverified
    invalid_selection selected_text_failed set_value_failed write_failed text_rejected character_too_long
    unsupported_key shortcut_blocked return_not_allowed submit_unarmed background_click_unavailable
    background_keyboard_auth_unavailable foreground_keyboard_busy event_creation_failed not_delivered bad_value
    invalid_element bad_geometry bad_proposal invalid_arguments unexpected_arguments unknown_tool not_allowed
    not_approved observation_only_access read_access_cannot_launch_app action_replayed already_attempted cue_pending
    cancelled_or_stopped not_open turn_unregistered_or_ended human_input_during_action fence_closed
    human_event_tap_unavailable takeover_lock_unconfirmed session_locked_or_unavailable accessibility_not_trusted
    computer_use_disabled_or_access_denied capture_unavailable ax_capture_unavailable selected_window_capture_failed
    screenshot_deadline shareable_window_metadata_unavailable image_geometry_unavailable jpeg_encoding_failed
    invalid_or_oversized_jpeg no_screenshot window_identity_unavailable window_unverified_or_protected
    invalid_window_id app_not_found app_ambiguous target_ambiguous app_has_no_window app_would_not_come_forward
    app_grant_required app_grant_denied app_grant_deadline protected_or_invalid_app protected_or_unavailable_app
    browser_target target_refused app_identity_changed app_identity_unavailable running_app_identity_changed
    app_id_not_plain_ascii target_unavailable target_not_running_or_ambiguous unavailable browser_unavailable
    browser_timeout launch_deadline entry_timeout action_lease_expired action_owner_busy
    assistant_full_access_binding_invalid authenticated_daemon_required binding_must_precede_protocol
    prompt_free_binding_invalid turn_binding_invalid turn_already_registered";

  #[test]
  fn every_code_has_a_sentence_without_the_code() {
    for code in CODES.split_whitespace() {
      let sentence = explain(code).unwrap_or_else(|| panic!("no sentence for {code}"));
      assert!(sentence.ends_with('.'), "{code}");
      assert!(!code.contains('_') || !sentence.contains(code), "{code}");
    }
  }

  #[test]
  fn wrappers_unknowns_and_protected_fields() {
    assert_eq!(explain("refused:occluded"), explain("occluded"));
    assert_eq!(explain("frame_changed; again"), explain("frame_changed"));
    assert_eq!(explain("something_else"), None);
    assert_eq!(explain(""), None);
    assert!(explain("ax_protected_field").unwrap().contains("The person has to fill it in"));
  }

  #[test]
  fn only_unsent_and_moved_codes_retry() {
    let yes = [
      "stale", "ax_stale", "stale_geometry", "frame_changed", "view_mismatch", "content_changed", "ax_content_changed",
      "moved", "ax_moved", "target_changed", "element_changed", "ax_element_changed", "role_changed", "ax_role_changed",
      "target_gone", "ax_target_gone", "search_changed", "field_changed_before_dispatch",
    ];
    for code in CODES.split_whitespace() {
      assert_eq!(retryable(code), yes.contains(&code), "{code}");
    }
    assert!(!retryable("something_else"));
  }
}
