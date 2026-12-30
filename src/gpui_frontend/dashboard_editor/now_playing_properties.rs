//! Checked visibility settings for the Now Playing card.
use super::*;
use super::jump::MediaControl as Role;
use multi_launcher::dashboard::checked_editor::NowPlayingProperty as Property;
use multi_launcher::dashboard::widgets::NowPlayingConfig;

pub(super) fn config(settings: serde_json::Value) -> Result<NowPlayingConfig, serde_json::Error> {
    if settings.is_null() { Ok(NowPlayingConfig::default()) } else { serde_json::from_value(settings) }
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}
impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor.update(cx, |editor, cx| editor.now_playing_properties(self.disabled, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}
impl Editor {
    fn set_now_playing_property(&mut self, token: SlotToken, property: Property, cx: &mut Context<Self>) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting { return false; }
        let Some((expected, _)) = self.slot_metadata(token) else { return false; };
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_now_playing_property(token, &expected, property).map_err(|e| e.to_string()));
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(error) => { self.status = Some(error); cx.notify(); false }
        }
    }

    fn now_playing_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "now_playing" { return None; }
        let config = config(slot.settings);
        let disabled = disabled || self.rehosting;
        let revision = self.revision;
        let mount = self.mount.clone();
        let reset_mount = mount.clone();
        let mut panel = div().id("dashboard-now-playing-properties").flex().flex_col().gap_1()
            .child(Label::new("Show controls"))
            .child(self.jump_reset(token, "now_playing", disabled, Button::new("dashboard-now-playing-reset").small().label("Reset to defaults")
                .disabled(disabled).on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected != Some(token) || !view.mount_is_current(&reset_mount)
                        || view.revision != revision || !view.current(window, cx) || window.has_active_dialog(cx) { return; }
                    let Some(authority) = view.host_authority(cx) else { return; };
                    let Some((expected, _)) = view.slot_metadata(token) else { return; };
                    let weak = cx.weak_entity();
                    view.open_widget_reset_confirmation(window, cx, move |window, app| {
                        weak.update(app, |view, cx| view.selected == Some(token)
                            && view.slot_metadata(token).is_some_and(|(slot, _)| slot == expected)
                            && view.review_is_current(&authority, revision, window, cx)
                            && view.set_now_playing_property(token, Property::Reset, cx)).unwrap_or(false)
                    });
                })), cx));
        let Ok(config) = config else { return Some(panel.child(Label::new("Invalid Now Playing settings.")).into_any_element()); };
        let jump = self.media_bindings(token, "now_playing", disabled);
        for (index, (role, label, shown, property)) in [
            (Role::Play, "Show play", config.show_play, Property::Play(!config.show_play)),
            (Role::Pause, "Show pause", config.show_pause, Property::Pause(!config.show_pause)),
            (Role::Previous, "Show previous", config.show_prev, Property::Previous(!config.show_prev)),
            (Role::Next, "Show next", config.show_next, Property::Next(!config.show_next)),
        ].into_iter().enumerate() {
            let mount = mount.clone();
            panel = panel.child(jump.button(role, Button::new(SharedString::from(format!("now-playing-property-{index}"))).small()
                .label(format!("{label}: {}", if shown { "On" } else { "Off" }))
                .disabled(disabled).on_click(cx.listener(move |view, _, window, cx| {
                    if view.selected == Some(token) && view.mount_is_current(&mount) && view.revision == revision
                        && view.current(window, cx) && !window.has_active_dialog(cx) {
                        view.set_now_playing_property(token, property, cx);
                    }
                })), cx));
        }
        Some(panel.into_any_element())
    }
}
