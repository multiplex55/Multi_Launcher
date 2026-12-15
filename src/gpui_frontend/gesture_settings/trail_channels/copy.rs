//! Trail-specific clipboard admission for the current gesture editor host.
use super::*;
use crate::gpui_frontend::settings_color_picker::popup::copy::{CopyHost, CopySource};

impl CopyHost for GestureSettingsEditor {
    const COPY_ID: &'static str = "trail-color-copy";

    fn numeric_channels_mut(&mut self) -> Option<&mut NumericChannels> {
        self.trail_channels.as_mut().map(|row| &mut row.numeric)
    }

    fn copy_source(
        &self,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CopySource> {
        let root = self.root.upgrade()?;
        let native = self.native?;
        if !root
            .read(cx)
            .external_owner_is_current(Some(focus), window, cx)
        {
            return None;
        }
        let mount = self.mount.clone();
        let popout = self.popout;
        let visibility = root.read(cx).root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        Some(CopySource {
            root,
            current: Box::new(move || {
                mount.is_current()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        popout,
                    )
            }),
        })
    }
}
