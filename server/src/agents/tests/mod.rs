//! agents module unit tests, grouped by what they cover. Shared fixtures (test database,
//! metadata and agent session builders) live in `fixtures.rs`.
mod activity_and_ownership;
mod draft_coordinator_move;
mod first_prompt;
mod fixtures;
mod hook_and_state_events;
mod lead_links;
mod level_lasts;
mod live_process_identity;
mod metadata_title_reconcile;
mod model_follow;
mod neon_hub;
mod own_permission_mode;
mod settings_and_launch_plans;
mod subworker_backfill;
mod title_capture;

use fixtures::*;

use super::*;
