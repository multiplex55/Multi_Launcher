use multi_launcher::plugins::mouse_gestures::MouseGestureSettings;

/// The form shows persisted values on open and reload, while the runtime can
/// still contain live changes that the user closed without saving.
pub(super) struct Session {
    durable: MouseGestureSettings,
    shown: MouseGestureSettings,
    live: MouseGestureSettings,
}

pub(super) struct LiveEdit {
    pub(super) baseline: MouseGestureSettings,
    pub(super) desired: MouseGestureSettings,
    shown: MouseGestureSettings,
}

impl Session {
    pub(super) fn new(durable: MouseGestureSettings, live: MouseGestureSettings) -> Self {
        Self {
            shown: durable.clone(),
            durable,
            live,
        }
    }

    pub(super) fn shown(&self) -> &MouseGestureSettings {
        &self.shown
    }

    pub(super) fn pending_save(&self) -> Option<(&MouseGestureSettings, &MouseGestureSettings)> {
        (self.durable != self.shown).then_some((&self.durable, &self.shown))
    }

    pub(super) fn stage_live_edit(
        &self,
        edit: impl Fn(&mut MouseGestureSettings),
    ) -> Option<LiveEdit> {
        let mut shown = self.shown.clone();
        edit(&mut shown);
        if shown == self.shown {
            return None;
        }
        let mut desired = self.live.clone();
        edit(&mut desired);
        Some(LiveEdit {
            baseline: self.live.clone(),
            desired,
            shown,
        })
    }

    pub(super) fn finish_live_edit(&mut self, edit: LiveEdit, live: MouseGestureSettings) {
        self.shown = edit.shown;
        self.live = live;
    }

    pub(super) fn finish_save(&mut self) {
        self.durable = self.shown.clone();
    }

    pub(super) fn reload(&mut self, durable: MouseGestureSettings, live: MouseGestureSettings) {
        *self = Self::new(durable, live);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloading_the_form_preserves_unrelated_live_changes() {
        let durable = MouseGestureSettings::default();
        let live = MouseGestureSettings {
            debug_logging: true,
            ..durable.clone()
        };
        let mut session = Session::new(durable.clone(), durable.clone());
        session.reload(durable, live);
        assert!(!session.shown().debug_logging);

        let edit = session
            .stage_live_edit(|settings| settings.show_trail = false)
            .unwrap();
        assert!(edit.baseline.debug_logging);
        assert!(edit.desired.debug_logging);
        let live = edit.desired.clone();
        session.finish_live_edit(edit, live);
        let (before, after) = session.pending_save().unwrap();
        assert!(before.show_trail);
        assert!(!after.show_trail);
        assert!(!after.debug_logging);
        session.finish_save();
        assert!(session.pending_save().is_none());
    }
}
