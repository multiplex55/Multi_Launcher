use eframe::egui::{Color32, Pos2, Rect};
use image::RgbaImage;
use multi_launcher::gui::{
    MarkupArrow, MarkupHistory, MarkupLayer, MarkupMarker, MarkupRect, MarkupStroke,
    render_markup_layers,
};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::screenshot::ScreenshotPlugin;
use multi_launcher::settings::{ScreenshotPreference, ScreenshotPreferencesError, Settings};
use serde_json::json;

#[test]
fn search_lists_screenshot_actions() {
    let plugin = ScreenshotPlugin;
    let results = plugin.search("ss");
    assert!(!results.is_empty());
    let prefixes = [
        "screenshot:window",
        "screenshot:region",
        "screenshot:region_markup",
        "screenshot:desktop",
        "screenshot:window_clip",
        "screenshot:region_clip",
        "screenshot:desktop_clip",
    ];
    assert_eq!(
        results[..prefixes.len()]
            .iter()
            .map(|action| action.action.as_str())
            .collect::<Vec<_>>(),
        prefixes
    );
    for prefix in prefixes.iter() {
        assert!(
            results.iter().any(|a| a.action == *prefix),
            "missing action {}",
            prefix
        );
    }
    let delayed = plugin.search("ss delay 5");
    assert_eq!(delayed.len(), 7);
    assert!(
        delayed
            .iter()
            .all(|action| action.action.starts_with("screenshot:delay:5:"))
    );
    assert!(plugin.search("ss delay 4").is_empty());
    assert!(plugin.search("ss delay nope").is_empty());
    let cancel = plugin.search("ss cancel");
    assert_eq!(cancel.len(), 1);
    assert_eq!(cancel[0].action, "screenshot:cancel");
}

#[test]
fn markup_layers_render_on_image() {
    let base = RgbaImage::from_pixel(10, 10, image::Rgba([255, 255, 255, 255]));
    let stroke = MarkupLayer::Stroke(MarkupStroke {
        points: vec![Pos2::new(1.0, 1.0), Pos2::new(1.0, 8.0)],
        color: Color32::from_rgb(255, 0, 0),
        thickness: 2.0,
    });
    let rect = MarkupLayer::Rectangle(MarkupRect {
        rect: Rect::from_min_max(Pos2::new(3.0, 3.0), Pos2::new(8.0, 8.0)),
        color: Color32::from_rgb(0, 0, 255),
        thickness: 1.0,
    });
    let arrow = MarkupLayer::Arrow(MarkupArrow {
        start: Pos2::new(8.0, 1.0),
        end: Pos2::new(2.0, 1.0),
        color: Color32::from_rgb(0, 255, 0),
        thickness: 1.0,
    });
    let rendered = render_markup_layers(&base, &[stroke, rect, arrow]).unwrap();
    let changed = rendered
        .pixels()
        .zip(base.pixels())
        .any(|(after, before)| after.0 != before.0);
    assert!(changed, "expected at least one pixel to change");
}

#[test]
fn markup_history_undo_redo() {
    let mut history = MarkupHistory::default();
    let layer_a = MarkupLayer::Rectangle(MarkupRect {
        rect: Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(2.0, 2.0)),
        color: Color32::from_rgb(0, 0, 0),
        thickness: 1.0,
    });
    let layer_b = MarkupLayer::Highlight(MarkupRect {
        rect: Rect::from_min_max(Pos2::new(2.0, 2.0), Pos2::new(4.0, 4.0)),
        color: Color32::from_rgba_unmultiplied(255, 255, 0, 96),
        thickness: 1.0,
    });
    history.push(layer_a.clone());
    history.push(layer_b.clone());
    assert_eq!(history.layers().len(), 2);
    assert!(history.undo());
    assert_eq!(history.layers().len(), 1);
    assert!(history.redo());
    assert_eq!(history.layers().len(), 2);
    assert_eq!(history.layers()[0], layer_a);
    assert_eq!(history.layers()[1], layer_b);
}

#[test]
fn screenshot_marker_number_follows_retained_history() {
    let mut history = MarkupHistory::default();
    let marker = |number| {
        MarkupLayer::Marker(MarkupMarker {
            center: Pos2::new(5.0, 5.0),
            number,
            color: Color32::RED,
            size: 18.0,
        })
    };
    assert_eq!(history.next_marker_number(), Some(1));
    history.push(marker(1));
    history.push(marker(2));
    assert_eq!(history.next_marker_number(), Some(3));
    assert!(!history.can_redo());
    assert!(history.undo());
    assert_eq!(history.next_marker_number(), Some(2));
    assert!(history.can_redo());
    assert!(history.redo());
    assert_eq!(history.next_marker_number(), Some(3));
    assert!(!history.can_redo());
    assert!(history.undo());
    history.push(marker(2));
    assert!(!history.can_redo());
}

#[test]
fn screenshot_preferences_save_syncs_stale_legacy_mirror_and_preserves_unowned_data() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    std::fs::write(
        &path,
        br#"{"screenshot_dir":"canonical shots","screenshot_save_file":true,"screenshot_use_editor":false,"screenshot_auto_save":false,"opaque":{"wide":123456789012345678901},"plugin_settings":{"other":{"keep":[1,2,3]},"screenshot":{"screenshot_dir":"legacy shots","screenshot_save_file":true,"screenshot_use_editor":false,"screenshot_auto_save":false,"future":{"keep":true}}}}"#,
    )
    .unwrap();

    let baseline = Settings::screenshot_preferences_snapshot(&path).unwrap();
    let mut desired = baseline.values.clone();
    desired.screenshot_save_file = false;
    let acknowledgement =
        Settings::save_screenshot_preferences_checked(&path, &baseline, &desired).unwrap();
    assert!(acknowledgement.persisted);
    assert_eq!(acknowledgement.snapshot.values, desired);

    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["screenshot_dir"], "canonical shots");
    assert_eq!(saved["screenshot_save_file"], false);
    assert_eq!(saved["screenshot_use_editor"], false);
    assert_eq!(saved["screenshot_auto_save"], false);
    assert_eq!(saved["plugin_settings"]["other"]["keep"], json!([1, 2, 3]));
    assert_eq!(
        saved["plugin_settings"]["screenshot"]["screenshot_dir"],
        "canonical shots"
    );
    assert_eq!(
        saved["plugin_settings"]["screenshot"]["screenshot_save_file"],
        false
    );
    assert_eq!(
        saved["plugin_settings"]["screenshot"]["screenshot_use_editor"],
        false
    );
    assert_eq!(
        saved["plugin_settings"]["screenshot"]["screenshot_auto_save"],
        false
    );
    assert_eq!(
        saved["plugin_settings"]["screenshot"]["future"]["keep"],
        true
    );
    assert!(
        String::from_utf8(std::fs::read(&path).unwrap())
            .unwrap()
            .contains("\"wide\":123456789012345678901")
    );
}

#[test]
fn screenshot_preferences_save_rejects_a_stale_changed_legacy_leaf() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    std::fs::write(
        &path,
        br#"{"screenshot_dir":"before","screenshot_save_file":true,"screenshot_use_editor":true,"screenshot_auto_save":true,"plugin_settings":{"screenshot":{"screenshot_dir":"before","screenshot_save_file":true,"screenshot_use_editor":true,"screenshot_auto_save":true}}}"#,
    )
    .unwrap();
    let baseline = Settings::screenshot_preferences_snapshot(&path).unwrap();
    let mut desired = baseline.values.clone();
    desired.screenshot_dir = "draft".into();

    let mut external: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    external["plugin_settings"]["screenshot"]["screenshot_dir"] = json!("external");
    std::fs::write(&path, serde_json::to_vec(&external).unwrap()).unwrap();
    let changed_bytes = std::fs::read(&path).unwrap();

    assert_eq!(
        Settings::save_screenshot_preferences_checked(&path, &baseline, &desired),
        Err(ScreenshotPreferencesError::Conflict(
            ScreenshotPreference::Directory
        ))
    );
    assert_eq!(std::fs::read(&path).unwrap(), changed_bytes);
}

#[test]
fn screenshot_preferences_save_keeps_incomplete_legacy_mirror_sparse() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    std::fs::write(
        &path,
        br#"{"screenshot_dir":"canonical","screenshot_save_file":true,"screenshot_use_editor":true,"screenshot_auto_save":true,"plugin_settings":{"screenshot":{"screenshot_dir":"legacy","opaque":{"keep":true}}}}"#,
    )
    .unwrap();

    let baseline = Settings::screenshot_preferences_snapshot(&path).unwrap();
    let mut desired = baseline.values.clone();
    desired.screenshot_auto_save = false;
    Settings::save_screenshot_preferences_checked(&path, &baseline, &desired).unwrap();

    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mirror = &saved["plugin_settings"]["screenshot"];
    assert_eq!(mirror["screenshot_dir"], "legacy");
    assert_eq!(mirror["screenshot_auto_save"], false);
    assert!(mirror.get("screenshot_save_file").is_none());
    assert!(mirror.get("screenshot_use_editor").is_none());
    assert_eq!(mirror["opaque"]["keep"], true);
    assert!(
        !Settings::screenshot_preferences_snapshot(&path)
            .unwrap()
            .values
            .screenshot_auto_save
    );
}
