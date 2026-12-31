//! Register only this launcher's producers. TimerSession shutdown closes the
//! shared Inbox publisher even when a producer outlives the UI.
use super::mkmacro::playback::Lifetime;
use multi_launcher::{activity::ActivityCenter, plugins::timer_session::TimerSession};
use std::sync::Arc;

pub(super) fn attach(
    session: Option<&Arc<TimerSession>>,
    activity: &ActivityCenter,
    macros: &Lifetime,
) {
    // Playback has its own activity lifecycle and remains available without
    // the timer session.
    macros.bind_activity(activity.clone());
    let Some(session) = session else { return };
    session.enable_calendar();
    // TransferJobs reports through this same center. Its terminal facts are
    // classified by the shared producer, so a second observer would duplicate them.
    session.attach_activity_inbox(activity);
    if let Some(register) = session.macro_inbox_registration() {
        macros.bind_inbox(register);
    }
}
