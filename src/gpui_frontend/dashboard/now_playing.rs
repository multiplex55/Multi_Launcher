//! Stock media controls with checked Dashboard slot authority.
use super::*;
use multi_launcher::commands::MediaCommand;
use multi_launcher::dashboard::widgets::NowPlayingConfig;

fn controls(config: &NowPlayingConfig) -> [(MediaCommand, bool, &'static str); 4] {
    [
        (MediaCommand::Play, config.show_play, "Play"),
        (MediaCommand::Pause, config.show_pause, "Pause"),
        (MediaCommand::Previous, config.show_prev, "Prev"),
        (MediaCommand::Next, config.show_next, "Next"),
    ]
}

fn allows(widget: &Widget, command: MediaCommand) -> bool {
    matches!(widget, Widget::NowPlaying { config, valid: true }
        if controls(config).iter().any(|(op, shown, _)| *op == command && *shown))
}

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    lease: Option<Arc<AtomicBool>>,
}
impl State {
    pub(super) fn revoke(&mut self) {
        if let Some(lease) = self.lease.take() { lease.store(false, Ordering::Release); }
        self.generation = None;
    }
    fn lease(&mut self, generation: u64) -> Arc<AtomicBool> {
        if self.generation != Some(generation) { self.revoke(); }
        self.generation = Some(generation);
        self.lease.get_or_insert_with(|| Arc::new(AtomicBool::new(true))).clone()
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    command: MediaCommand,
    lease: Arc<AtomicBool>,
    claimed: Arc<AtomicBool>,
}
impl Origin {
    pub(in crate::gpui_frontend) fn command(&self) -> MediaCommand { self.command }
    pub(in crate::gpui_frontend) fn action(&self) -> Action { super::super::media_search::dashboard_action(self.command) }
    pub(in crate::gpui_frontend) fn query(&self) -> &'static str { super::super::media_search::dashboard_query(self.command) }
    pub(in crate::gpui_frontend) fn current(&self) -> bool {
        self.lease.load(Ordering::Acquire) && self.source.claim(|snapshot| {
            snapshot.generation == self.generation && snapshot.slots.iter()
                .any(|slot| slot.identity == self.slot && allows(&slot.widget, self.command))
        })
    }
    pub(in crate::gpui_frontend) fn claim(&self) -> bool {
        self.current() && self.claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
    pub(in crate::gpui_frontend) fn current_ui(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source) && self.current()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
    }
}

impl RootWindow {
    pub(super) fn dashboard_now_playing_tile(&mut self, slot: &Slot, config: &NowPlayingConfig, valid: bool,
        generation: u64, epoch: u64, revision: u64, cx: &Context<Self>) -> AnyElement {
        let mut tile = div().flex().flex_wrap().gap_1();
        if !valid { return tile.child(Label::new("Invalid Now Playing settings.")).into_any_element(); }
        let lease = self.dashboard_ui.now_playing.lease(generation);
        for (command, shown, caption) in controls(config) {
            if !shown { continue; }
            let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(),
                generation, epoch, revision, command, lease: lease.clone(), claimed: Arc::new(AtomicBool::new(false)) };
            tile = tile.child(Button::new(SharedString::from(format!("dashboard-media-{caption}"))).small()
                .label(caption).on_click(cx.listener(move |root, _, window, cx| {
                    if origin.current_ui(root, window, cx) {
                        root.start_dashboard_media(origin.clone(), window, cx);
                    }
                })));
        }
        tile.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn stock_controls_and_hidden_operations() {
        let config = NowPlayingConfig::default();
        assert_eq!(controls(&config).map(|(op, _, _)| op),
            [MediaCommand::Play, MediaCommand::Pause, MediaCommand::Previous, MediaCommand::Next]);
        let config = NowPlayingConfig { show_prev: false, ..config };
        let widget = Widget::NowPlaying { config: config.clone(), valid: true };
        assert!(allows(&widget, MediaCommand::Play));
        assert!(!allows(&widget, MediaCommand::Previous));
        assert!(!allows(&Widget::NowPlaying { config, valid: false }, MediaCommand::Play));
    }
    #[::core::prelude::v1::test]
    fn replaced_and_revoked_layout_leases_stay_retired() {
        let mut state = State::default();
        let first = state.lease(1);
        assert!(Arc::ptr_eq(&first, &state.lease(1)));
        let second = state.lease(2);
        assert!(!first.load(Ordering::Acquire));
        state.revoke();
        assert!(!second.load(Ordering::Acquire));
        assert!(state.lease(2).load(Ordering::Acquire));
    }
}
