use std::sync::{Arc, OnceLock};

use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Image, ImageFormat, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div, img, px,
};
use multi_launcher::gui::theme::{SemanticPalette, ThemeMetrics};
use multi_launcher::settings::ThemeColor;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Branding {
    pub icon: bool,
    pub title: bool,
}

impl Branding {
    fn visible(self) -> bool {
        self.icon || self.title
    }
}

fn badge_size(heading_height: f32) -> f32 {
    (heading_height * 1.55).clamp(26.0, 34.0)
}

pub(super) fn search_frame_border(palette: SemanticPalette, focused: bool, hovered: bool) -> ThemeColor {
    if focused {
        palette.focus
    } else if hovered {
        palette.control_hover_border
    } else {
        palette.control_border
    }
}

pub(super) fn metadata_text(palette: SemanticPalette) -> ThemeColor {
    ThemeColor {
        a: (f32::from(palette.primary_text.a) * 0.6).round() as u8,
        ..palette.primary_text
    }
}

pub(super) fn identity(branding: Branding, metrics: ThemeMetrics) -> Option<impl IntoElement> {
    if !branding.visible() {
        return None;
    }
    static BADGE: OnceLock<Arc<Image>> = OnceLock::new();
    let heading_line_height = metrics.heading_text_size * 1.15;
    let size = badge_size(heading_line_height);
    Some(
        div()
            .id("launcher-identity")
            .flex()
            .items_center()
            .gap_x(px(metrics.window_padding))
            .when(branding.icon, |row| {
                row.child(
                    img(Arc::clone(BADGE.get_or_init(|| {
                        Arc::new(Image::from_bytes(
                            ImageFormat::Png,
                            include_bytes!("../../Resources/Green_MultiLauncher.png").to_vec(),
                        ))
                    })))
                    .size(px(size)),
                )
            })
            .when(branding.title, |row| {
                row.child(
                    div()
                        .id("launcher-identity-heading")
                        .role(Role::Heading)
                        .child(
                            Label::new("Multi Launcher")
                                .id("launcher-identity-title")
                                .text_size(px(metrics.heading_text_size))
                                .line_height(px(heading_line_height)),
                        ),
                )
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::{Branding, badge_size, metadata_text, search_frame_border};

    #[test]
    fn branding_controls_and_badge_size_are_independent() {
        assert!(!Branding::default().visible());
        assert!(
            Branding {
                icon: true,
                title: false
            }
            .visible()
        );
        assert!(
            Branding {
                icon: false,
                title: true
            }
            .visible()
        );
        assert_eq!(badge_size(10.0), 26.0);
        assert!((badge_size(18.0 * 1.15) - 32.085).abs() < 0.001);
        assert_eq!(badge_size(30.0), 34.0);
    }

    #[test]
    fn search_frame_and_completion_use_the_resolved_theme() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::settings::ThemeSettings;
        for appearance in [SystemAppearance::Dark, SystemAppearance::Light] {
            let palette = resolve_theme(&ThemeSettings::default(), appearance).palette;
            assert_eq!(search_frame_border(palette, false, false), palette.control_border);
            assert_eq!(search_frame_border(palette, false, true), palette.control_hover_border);
            assert_eq!(search_frame_border(palette, true, false), palette.focus);
            assert_eq!(search_frame_border(palette, true, true), palette.focus);
            assert_eq!(metadata_text(palette).r, palette.primary_text.r);
            assert!(metadata_text(palette).a < palette.primary_text.a);
        }
    }
}
