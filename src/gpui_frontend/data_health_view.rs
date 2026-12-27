//! Read-only Health and Diagnostics presentation for the retained Data & Recovery host.
//!
//! The host owns report acquisition, refresh admission, request generations,
//! and the attached window lifecycle. This module only presents the accepted
//! report rows and forwards explicit refresh and folder actions.

use super::*;
use multi_launcher::gui::theme::SemanticPalette;
use multi_launcher::persistence::{
    PersistentStoreId, SafeStartupDiagnostic, StoreHealth, StoreHealthReport, StoreOwnership,
    StoreOpenTarget, diagnostics_header, store_open_targets,
};

use multi_launcher::platform::app_data::AppDataRoot;

const BODY_ID: &str = "data-health-body";
const REFRESH_ID: &str = "data-health-refresh";
const PENDING_ID: &str = "data-health-pending";
const ERROR_ID: &str = "data-health-error";
const TABLE_ID: &str = "data-health-table-scroll";
const HEADER_ID: &str = "data-health-table-header";

const STORE_WIDTH: f32 = 136.0;
const STATUS_WIDTH: f32 = 180.0;
const OWNERSHIP_WIDTH: f32 = 150.0;
const BACKUP_WIDTH: f32 = 110.0;
const ACTIONS_WIDTH: f32 = 128.0;
const MIN_PATH_WIDTH: f32 = 440.0;

type CellId = (&'static str, usize);

// Label text repeats both within and across rows. Give every accessible label
// an identity independent of its content and the current report ordering.
fn cell_ids(store: Option<PersistentStoreId>) -> [CellId; 6] {
    let row = store.map_or(0, |id| id as usize + 1);
    [
        ("data-health-store", row),
        ("data-health-status", row),
        ("data-health-ownership", row),
        ("data-health-backup", row),
        ("data-health-actions", row),
        ("data-health-path", row),
    ]
}

/// Render the stock Storage Health report without taking ownership of its
/// service or window lifecycle. The Refresh callback is invoked only by the
/// explicit button and the host decides whether its current mount may submit.
pub(super) fn render_storage_health<F>(
    rows: &[StoreHealthReport],
    busy: bool,
    error: Option<&str>,
    open_enabled: bool,
    open_failed: bool,
    cx: &App,
    on_refresh: F,
    on_open: impl Fn(PersistentStoreId, StoreOpenTarget, &mut Window, &mut App) + 'static,
) -> AnyElement
where
    F: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let theme = appearance::current(cx);
    let on_open = std::rc::Rc::new(on_open);
    let palette = theme.palette;
    let text_size = theme.metrics.body_text_size;
    let border = appearance::to_hsla(palette.control_border);
    let panel = appearance::to_hsla(palette.panel_surface);
    let background = appearance::to_hsla(palette.window_surface);

    let refresh = Button::new(REFRESH_ID)
        .label("Refresh")
        .small()
        .compact()
        .disabled(busy)
        .on_click(on_refresh);

    let mut toolbar = div()
        .id("data-health-toolbar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .child(refresh);
    if busy {
        toolbar = toolbar.child(Label::new("Checking storage…").id(PENDING_ID));
    }
    if open_failed {
        toolbar = toolbar.child(Label::new("Could not open the store path.")
            .id("data-health-open-error")
            .text_color(appearance::to_hsla(palette.error)));
    }

    // The final column shares the table's horizontal scroll. Reserve room for
    // the longest path without letting an offscreen path set the row height.
    let path_width = rows.iter().fold(MIN_PATH_WIDTH, |width, report| {
        let ems = report
            .path
            .to_string_lossy()
            .chars()
            .map(|ch| if ch.is_ascii() { 0.65 } else { 1.0 })
            .sum::<f32>();
        width.max(ems * text_size + 24.0)
    });
    let headers = cell_ids(None);
    let table = div()
        .id(TABLE_ID)
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_scroll()
        .child(
            div()
                .id("data-health-table")
                .flex()
                .flex_col()
                .text_size(px(text_size))
                .min_w(px(STORE_WIDTH
                    + STATUS_WIDTH
                    + OWNERSHIP_WIDTH
                    + BACKUP_WIDTH
                    + ACTIONS_WIDTH
                    + path_width))
                .child(
                    div()
                        .id(HEADER_ID)
                        .flex()
                        .flex_shrink_0()
                        .bg(panel)
                        .border_b_1()
                        .border_color(border)
                        .children([
                            header_cell(headers[0], STORE_WIDTH, "Store"),
                            header_cell(headers[1], STATUS_WIDTH, "Status"),
                            header_cell(headers[2], OWNERSHIP_WIDTH, "Ownership"),
                            header_cell(headers[3], BACKUP_WIDTH, "Backup"),
                            header_cell(headers[4], ACTIONS_WIDTH, "Actions"),
                            header_cell(headers[5], path_width, "Path"),
                        ]),
                )
                .children(rows.iter().enumerate().map(|(index, report)| {
                    let row_background = if index % 2 == 0 { background } else { panel };
                    let [store, status, ownership, backup, actions, path] =
                        cell_ids(Some(report.id));
                    let targets = store_open_targets(report);
                    let id = report.id;
                    let controls = div()
                        .id(actions)
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_1()
                        .when(report.ownership == StoreOwnership::External, |column| {
                            column.child(Label::new("Inspect only").id(("data-health-inspect", id as usize)))
                        })
                        .when(targets.is_empty(), |column| {
                            column.child(Label::new("Unavailable").id(("data-health-unavailable", id as usize)))
                        })
                        .children(targets.into_iter().map(|target| {
                            let (key, label) = match &target {
                                StoreOpenTarget::File(_) => ("data-health-open-file", "Open file"),
                                StoreOpenTarget::Folder(_) => ("data-health-open-folder", "Open folder"),
                            };
                            let open = on_open.clone();
                            Button::new((key, id as usize))
                                .label(label)
                                .small()
                                .compact()
                                .disabled(!open_enabled)
                                .on_click(move |_, window, app| open(id, target.clone(), window, app))
                        }));
                    div()
                        .id(("data-health-row", report.id as usize))
                        .flex()
                        .flex_shrink_0()
                        .min_h(px(32.0))
                        .items_center()
                        .bg(row_background)
                        .border_b_1()
                        .border_color(border)
                        .children([
                            data_cell(
                                STORE_WIDTH,
                                Label::new(report.label)
                                    .id(store)
                                    .w_full()
                                    .min_w(px(0.0))
                                    .whitespace_normal(),
                            ),
                            data_cell(STATUS_WIDTH, health_status(status, report, palette)),
                            data_cell(
                                OWNERSHIP_WIDTH,
                                Label::new(format!("{:?}", report.ownership))
                                    .id(ownership)
                                    .w_full()
                                    .min_w(px(0.0))
                                    .whitespace_normal(),
                            ),
                            data_cell(
                                BACKUP_WIDTH,
                                Label::new(format!("{:?}", report.backup_policy))
                                    .id(backup)
                                    .w_full()
                                    .min_w(px(0.0))
                                    .whitespace_normal(),
                            ),
                            data_cell(ACTIONS_WIDTH, controls),
                            div()
                                .min_w(px(path_width))
                                .flex_shrink_0()
                                .px_2()
                                .py_1()
                                .child(
                                    Label::new(report.path.display().to_string())
                                        .id(path)
                                        .whitespace_nowrap(),
                                ),
                        ])
                })),
        );

    let mut body = div()
        .id(BODY_ID)
        .role(Role::Group)
        .aria_label("Storage health report")
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .child(toolbar);

    if let Some(error) = error {
        body = body.child(
            Label::new(error.to_owned())
                .id(ERROR_ID)
                .w_full()
                .min_w(px(0.0))
                .text_color(appearance::to_hsla(palette.error))
                .whitespace_normal(),
        );
    }

    body.child(table).into_any_element()
}

// Diagnostics never formats a parser or OS error, or a free-form schema value.
fn diagnostic_health(health: &StoreHealth) -> String {
    match health {
        StoreHealth::Healthy => "Healthy".into(),
        StoreHealth::Missing => "Missing (valid until created)".into(),
        StoreHealth::Empty => "Empty".into(),
        StoreHealth::Malformed { .. } => {
            "Malformed: stored data does not match the expected format".into()
        }
        StoreHealth::Unreadable { .. } => "Unreadable".into(),
        StoreHealth::UnsupportedSchema { version } => version.parse::<u64>().map_or_else(
            |_| "Unsupported schema".into(),
            |version| format!("Unsupported schema: {version}"),
        ),
    }
}

pub(super) fn render_diagnostics(
    root: &AppDataRoot,
    startup: &[SafeStartupDiagnostic],
    rows: &[StoreHealthReport],
    busy: bool,
    failed: bool,
    cx: &App,
    folder_failed: bool,
    on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let palette = appearance::current(cx).palette;
    let [version, path] = diagnostics_header(root);
    let mut lines = div()
        .id("data-diagnostics-lines")
        .flex()
        .flex_col()
        .items_start()
        .gap_1()
        .p_2()
        .child(
            Button::new("data-diagnostics-open-folder")
                .label("Open data folder")
                .small()
                .compact()
                .on_click(on_open),
        )
        .when(folder_failed, |lines| {
            lines.child(
                Label::new("Could not open the application data folder.")
                    .id("data-diagnostics-folder-error")
                    .text_color(appearance::to_hsla(palette.error)),
            )
        })
        .child(
            Label::new(version)
                .id("data-diagnostics-version")
                .whitespace_nowrap(),
        )
        .child(
            Label::new(path)
                .id("data-diagnostics-root")
                .whitespace_nowrap(),
        );
    for (index, notice) in startup.iter().enumerate() {
        lines = lines.child(
            Label::new(notice.label.clone())
                .id(("data-diagnostics-heading", index))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap(),
        );
        if let Some(path) = &notice.path {
            lines = lines.child(
                Label::new(path.display().to_string())
                    .id(("data-diagnostics-path", index))
                    .whitespace_nowrap(),
            );
        }
        lines = lines.child(
            Label::new(notice.summary.clone())
                .id(("data-diagnostics-summary", index))
                .text_color(appearance::to_hsla(palette.warning))
                .whitespace_nowrap(),
        );
    }
    if busy {
        lines = lines.child(Label::new("Checking storage…").id("data-diagnostics-busy"));
    } else if failed {
        lines = lines.child(
            Label::new("Storage Health scan failed. Refresh in Storage Health.")
                .id("data-diagnostics-error")
                .text_color(appearance::to_hsla(palette.error)),
        );
    }
    for report in rows {
        lines = lines.child(
            Label::new(format!(
                "{} | {} | {}",
                report.label,
                report.path.display(),
                diagnostic_health(&report.health)
            ))
            .id(("data-diagnostics-store", report.id as usize))
            .whitespace_nowrap(),
        );
    }
    div()
        .id("data-diagnostics-scroll")
        .role(Role::Group)
        .aria_label("Diagnostics report")
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_scroll()
        .child(lines)
        .into_any_element()
}

fn header_cell(id: CellId, width: f32, label: &'static str) -> Div {
    data_cell(
        width,
        Label::new(label)
            .id(id)
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap(),
    )
}

fn data_cell(width: f32, content: impl IntoElement) -> Div {
    div()
        .w(px(width))
        .min_w(px(width))
        .max_w(px(width))
        .flex_shrink_0()
        .px_2()
        .py_1()
        .child(content)
}

fn health_status(id: CellId, report: &StoreHealthReport, palette: SemanticPalette) -> Div {
    let (label, color) = match &report.health {
        StoreHealth::Healthy => ("Healthy".to_owned(), appearance::to_hsla(palette.success)),
        StoreHealth::Missing => (
            "Missing (valid until created)".to_owned(),
            appearance::to_hsla(palette.warning),
        ),
        StoreHealth::Empty => ("Empty".to_owned(), appearance::to_hsla(palette.warning)),
        StoreHealth::Malformed { message } => (
            format!("Malformed: {message}"),
            appearance::to_hsla(palette.error),
        ),
        StoreHealth::Unreadable { message } => (
            format!("Unreadable: {message}"),
            appearance::to_hsla(palette.error),
        ),
        StoreHealth::UnsupportedSchema { version } => (
            format!("Unsupported schema: {version}"),
            appearance::to_hsla(palette.error),
        ),
    };

    let diagnostic = matches!(
        report.health,
        StoreHealth::Missing
            | StoreHealth::Malformed { .. }
            | StoreHealth::Unreadable { .. }
            | StoreHealth::UnsupportedSchema { .. }
    );
    div()
        .flex()
        .items_start()
        .gap_1()
        .child(
            div()
                .mt(px(5.0))
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .rounded(px(4.0))
                .bg(color),
        )
        .child(
            Label::new(label)
                .id(id)
                .w_full()
                .min_w(px(0.0))
                .text_color(color)
                .when(diagnostic, |label| label.whitespace_normal())
                .when(!diagnostic, |label| label.whitespace_nowrap()),
        )
}

#[cfg(test)]
mod tests {
    use super::{PersistentStoreId, StoreHealth, cell_ids, diagnostic_health};
    use gpui_kit::ElementId;
    use std::collections::HashSet;

    #[test]
    fn data_health_diagnostics_never_display_free_form_health_errors() {
        let marker = "untrusted source value";
        for health in [
            StoreHealth::Unreadable {
                message: marker.into(),
            },
            StoreHealth::Malformed {
                message: marker.into(),
            },
            StoreHealth::UnsupportedSchema {
                version: marker.into(),
            },
        ] {
            assert!(!diagnostic_health(&health).contains(marker));
        }
        assert_eq!(
            diagnostic_health(&StoreHealth::UnsupportedSchema {
                version: "17".into()
            }),
            "Unsupported schema: 17"
        );
        assert_eq!(
            diagnostic_health(&StoreHealth::Missing),
            "Missing (valid until created)"
        );
    }

    #[test]
    fn data_health_header_and_all_store_labels_have_distinct_element_ids() {
        let mut ids = HashSet::new();
        for store in std::iter::once(None).chain(PersistentStoreId::ALL.into_iter().map(Some)) {
            for id in cell_ids(store) {
                assert!(ids.insert(ElementId::from(id)), "duplicate label {id:?}");
            }
        }
    }
}
