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

fn visible_controls(config: &NowPlayingConfig) -> impl Iterator<Item = (usize, MediaCommand, &'static str)> {
    controls(config).into_iter().enumerate().filter_map(|(order, (command, shown, caption))|
        shown.then_some((order, command, caption)))
}

fn allows(widget: &Widget, command: MediaCommand) -> bool {
    matches!(widget, Widget::NowPlaying { config, valid: true }
        if visible_controls(config).any(|(_, op, _)| op == command))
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
    pub(super) fn jump_current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        !self.claimed.load(Ordering::Acquire)
            && Arc::ptr_eq(&self.source, &root.dashboard_source) && self.current()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
    }
    pub(in crate::gpui_frontend) fn current_ui(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        Arc::ptr_eq(&self.source, &root.dashboard_source) && self.current()
            && root.dashboard_action_current(self.generation, &self.slot, self.epoch, self.revision, window, cx)
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
    }
}

impl RootWindow {
    pub(super) fn dashboard_now_playing_tile(&mut self, slot: &Slot, config: &NowPlayingConfig, valid: bool,
        generation: u64, epoch: u64, revision: u64, jump: Option<DashboardJumpDraft>, cx: &Context<Self>) -> AnyElement {
        let tile = div().flex().flex_col().gap_1()
            .child(Label::new(super::slot_heading(&slot.identity))
                .text_size(px(appearance::current(cx).metrics.heading_text_size)));
        if !valid { return tile.child(Label::new("Invalid Now Playing settings.")).into_any_element(); }
        let mut controls = div().flex().flex_wrap().gap_1();
        let lease = self.dashboard_ui.now_playing.lease(generation);
        for (order, command, caption) in visible_controls(config) {
            let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(),
                generation, epoch, revision, command, lease: lease.clone(), claimed: Arc::new(AtomicBool::new(false)) };
            let target = pinned_commands::CardControl::Media(origin.clone(), caption, order);
            let button = Button::new(SharedString::from(format!("dashboard-media-{caption}"))).small()
                .label(caption).on_click(cx.listener(move |root, _, window, cx| {
                    if origin.current_ui(root, window, cx) {
                        root.start_dashboard_media(origin.clone(), window, cx);
                    }
                }));
            controls = controls.child(self.dashboard_ui.pinned_commands.wrap_card_control(
                button, &slot.identity, target, jump.clone(), cx));
        }
        tile.child(controls).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn dashboard_jump_hidden_media_preserves_stock_control_order() {
        let config = NowPlayingConfig {
            show_play: false, show_pause: true, show_prev: false, show_next: true,
        };
        assert_eq!(visible_controls(&config).collect::<Vec<_>>(), [
            (1, MediaCommand::Pause, "Pause"), (3, MediaCommand::Next, "Next"),
        ]);
    }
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
