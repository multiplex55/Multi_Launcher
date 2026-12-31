//! Retained presentation of the shared Folder Size report.
use super::*;
use gpui_kit::base::Selectable;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::folder_size::report::{FolderSizeProjection, FolderSizeReport, KindFilter, ProjectionKey, SortColumn, SortDirection};
use multi_launcher::folder_size::{FolderSizeEntryKind, FolderSizeIssueKind, FolderSizeStatus};
use multi_launcher::folder_size::report::{TreemapLayout, TreemapTile};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode { Table, Treemap, Both }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct JumpScope {
    key: Option<ProjectionKey>,
    directory: Option<(u64, usize)>,
    selected: Option<(u64, usize)>,
    filter: KindFilter,
    sort: (SortColumn, SortDirection),
    mode: Mode,
    width: u32,
    details_open: bool,
    menu_serial: u64,
}

impl ReportUi {
    pub(super) fn jump_scope(&self) -> JumpScope {
        JumpScope {
            key: self.report.projection().map(|p| p.key()),
            directory: self.report.directory(),
            selected: self.report.selected(),
            filter: self.report.filter(),
            sort: (self.report.sort_column(), self.report.sort_direction()),
            mode: self.mode,
            width: self.width.to_bits(),
            details_open: self.details_open,
            menu_serial: self.menu_serial,
        }
    }
}

pub(super) struct ReportUi {
    pub(super) report: FolderSizeReport,
    mode: Mode,
    width: f32,
    scroll: gpui_kit::ListState,
    details_open: bool,
    details_scroll: gpui_kit::ScrollHandle,
    tile_generation: Option<u64>,
    tile_focus: HashMap<usize, FocusHandle>,
    pub(super) menu: Option<super::actions::Menu>,
    pub(super) menu_serial: u64,
}
impl ReportUi { pub(super) fn reset_host(&mut self) { self.width = 0.0; self.tile_focus.clear(); self.menu = None; self.menu_serial = self.menu_serial.wrapping_add(1); self.details_scroll = gpui_kit::ScrollHandle::new(); } }
impl ReportUi {
    pub(super) fn reset_navigation(&mut self) {
        if self.report.directory().is_some() { self.scroll.scroll_to(Default::default()); }
        self.report.reset_navigation();
    }
}
impl Default for ReportUi {
    fn default() -> Self { Self { report: FolderSizeReport::default(), mode: Mode::Table, width: 0.0,
        scroll: gpui_kit::ListState::new(0, gpui_kit::ListAlignment::Top, px(260.0)),
        details_open: false, details_scroll: gpui_kit::ScrollHandle::new(),
        tile_generation: None, tile_focus: HashMap::new(), menu: None, menu_serial: 0 } }
}

fn retain_mounted_focus<T>(focus: &mut HashMap<usize, T>, mounted: &HashSet<usize>) {
    focus.retain(|index, _| mounted.contains(index));
}

#[derive(Clone)]
pub(super) struct Receipt {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) key: ProjectionKey,
    pub(super) directory: Option<(u64, usize)>,
    pub(super) filter: KindFilter,
    pub(super) root: ExplicitDirectoryRoot,
    mode: Mode,
}
fn report_receipt_current(report: &FolderSizeReport, key: ProjectionKey,
    directory: Option<(u64, usize)>, filter: KindFilter, row: Option<usize>) -> bool {
    report.projection().is_some_and(|projection| projection.key() == key)
        && report.directory() == directory && report.filter() == filter
        && row.is_none_or(|index| report.visible_rows().is_some_and(|rows| rows.contains(&index)))
}
impl Receipt {
    pub(super) fn capture(view: &FolderSizeView) -> Option<Self> {
        Some(Self { mount: view.mount.clone(), key: view.report_ui.report.projection()?.key(),
            directory: view.report_ui.report.directory(), filter: view.report_ui.report.filter(),
            root: view.report_root.clone()?, mode: view.report_ui.mode })
    }
    pub(super) fn current(&self, view: &mut FolderSizeView, window: &mut Window, cx: &mut Context<FolderSizeView>) -> bool {
        view.sync_report();
        self.mount.is_current() && self.mount.matches(&view.mount) && view.gesture_current(window, cx)
            && view.report_root.as_ref() == Some(&self.root) && view.root_choice.as_ref() == Some(&self.root)
            && view.report_ui.mode == self.mode
            && report_receipt_current(&view.report_ui.report, self.key, self.directory, self.filter, None)
    }
    pub(super) fn row_current(&self, view: &mut FolderSizeView, index: usize, window: &mut Window, cx: &mut Context<FolderSizeView>) -> bool {
        self.current(view, window, cx)
            && report_receipt_current(&view.report_ui.report, self.key, self.directory, self.filter, Some(index))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn folder_table_arrows_follow_display_order_and_clamp_at_edges() {
        let rows = [19, 4, 12];
        assert_eq!(super::table_step(&rows, Some(19), true), Some((1, 4)));
        assert_eq!(super::table_step(&rows, Some(12), false), Some((1, 4)));
        assert_eq!(super::table_step(&rows, Some(19), false), Some((0, 19)));
        assert_eq!(super::table_step(&rows, Some(12), true), Some((2, 12)));
        assert_eq!(super::table_step(&rows, None, true), Some((0, 19)));
        assert_eq!(super::table_step(&rows, Some(45), false), Some((2, 12)));
        assert_eq!(super::table_step(&[], None, true), None);
        assert_eq!(super::table_step_from(&rows, Some(19), Some(4), true), Some((2, 12)));
        assert_eq!(super::table_step_from(&rows, Some(12), Some(4), false), Some((0, 19)));
        assert_eq!(super::table_step_from(&rows, Some(19), Some(45), true), None);
        assert_eq!(super::table_step_from(&rows, Some(19), None, true), Some((1, 4)));
    }

    use super::{issue_lines, report_receipt_current, retain_mounted_focus, Mode, ReportUi};
    use multi_launcher::batch_rename::ExplicitDirectoryRoot;
    use multi_launcher::folder_size::report::KindFilter;
    use multi_launcher::folder_size::FolderSizeSession;
    use multi_launcher::folder_size::FolderSizeIssueKind;
    use std::time::{Duration, Instant};

    #[test]
    fn issue_details_preserve_path_kind_message_and_truncation() {
        let issues = vec![
            (Some(std::path::PathBuf::from("example")), FolderSizeIssueKind::Inaccessible, "access denied".into()),
            (None, FolderSizeIssueKind::ResourceLimit, "entry limit".into()),
        ];
        let (lines, notice) = issue_lines(&issues, true);
        assert_eq!(lines, ["example: access denied", "Resource limit: entry limit"]);
        assert_eq!(notice, Some("Some issue details were omitted by the scanner."));
        assert_eq!(issue_lines(&[], false), (Vec::new(), None));
    }

    #[::core::prelude::v1::test]
    fn unicode_row_tooltips_preserve_the_complete_path_name_and_status() {
        let name = "📦–東京–é.txt";
        let path = std::path::Path::new("目录").join("資料".repeat(100)).join(name);
        let status = "Skipped: unsupported identity";
        assert_eq!(super::row_tooltip(name, Some(&path), status),
            format!("{name}\n{}\n{status}", path.display()));
        assert_eq!(super::row_tooltip(name, None, status), format!("{name}\n{status}"));
    }

    #[::core::prelude::v1::test]
    fn tile_limit_and_clipped_rectangles_both_contribute_to_table_fallback() {
        assert_eq!(super::unmounted_tiles(512, 512), 0);
        assert_eq!(super::unmounted_tiles(550, 540), 38);
        assert_eq!(super::unmounted_tiles(550, 500), 50);
        assert_eq!(super::unmounted_tiles(550, 0), 550);
    }

    #[test]
    fn table_and_map_empty_messages_distinguish_filters_and_measured_zeroes() {
        assert_eq!(super::empty_table_message(KindFilter::All), "No measured entries in this folder yet.");
        for filter in [KindFilter::Files, KindFilter::Folders] {
            assert_eq!(super::empty_table_message(filter), "No entries match this filter.");
        }
        let mut layout = super::TreemapLayout { unknown_count: 1, ..Default::default() };
        assert!(super::empty_map_message(&layout).unwrap().contains("Include subfolders and Refresh"));
        layout.zero_count = 1;
        assert_eq!(super::empty_map_message(&layout), None);
    }

    #[test]
    fn map_summary_uses_exact_layout_total_and_label_thresholds() {
        use multi_launcher::folder_size::report::{TreemapLayout, TreemapRect, TreemapTile};
        let tile = |row, width, height| TreemapTile {
            row, bytes: u64::MAX, provisional: row == 0,
            rect: TreemapRect { x: 0., y: 0., width, height },
        };
        let layout = TreemapLayout {
            total: u128::from(u64::MAX) * 4,
            tiles: vec![tile(0, 80., 32.), tile(1, 2., 32.), tile(2, 80., 31.), tile(3, 1., 32.)],
            zero_count: 0, unknown_count: 3, omitted_count: 4, provisional_count: 1,
        };
        assert_eq!(super::empty_map_message(&layout), None);
        let (summary, hidden) = super::map_summary(&layout);
        assert_eq!(hidden, 1);
        assert_eq!(summary.join(" · "), format!("Displayed measured total: {} bytes · 1 tiny · 2 with clipped labels · 0 zero · 3 unknown · 4 skipped · 1 provisional · 1 not shown", layout.total));
    }

    #[cfg(debug_assertions)]
    #[::core::prelude::v1::test]
    fn logical_size_heading_fits_both_sort_arrows_with_jump_padding() {
        use super::*;
        use multi_launcher::settings::{HintAlphabet, JumpModeChord};
        struct Headings;
        impl Render for Headings {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let jump = scoped_jump::ScopedJump::new(
                    "folder-size",
                    JumpModeController::new(true, JumpModeChord::default(), HintAlphabet::default()),
                );
                let mut probes = div().flex().flex_col().items_start().w(px(TABLE_WIDTH));
                for (id, arrow) in [("ascending", "↑"), ("descending", "↓")] {
                    let button = Button::new(id).label(format!("Logical size {arrow}"))
                        .debug_selector(move || id.to_owned());
                    probes = probes.child(jump.reserve_button_hint(button, 128, 22, cx));
                }
                probes
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark, cx);
        });
        let host = app.open_window(size(px(900.), px(620.)), |_, _| Headings);
        let mut visual = gpui_test::VisualTestContext::from_window(host.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for id in ["ascending", "descending"] {
            let width = visual.debug_bounds(id).unwrap().size.width;
            assert!(width > px(0.) && width <= px(SIZE_WIDTH), "{id} requires {width:?}");
        }
    }

    #[cfg(debug_assertions)]
    #[::core::prelude::v1::test]
    fn both_panes_fit_at_stock_breakpoint_and_footer_spans_both() {
        use super::*;
        struct Both;
        impl Render for Both {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let table = table_pane(div())
                    .h(px(BOTH_HEIGHT)).debug_selector(|| "table".into());
                let map = map_pane(div())
                    .h(px(BOTH_HEIGHT)).debug_selector(|| "map".into());
                let (values, _) = map_summary(&TreemapLayout::default());
                div().flex().flex_col().w(px(850.))
                    .child(report_outputs().child(table).child(map))
                    .child(map_footer(values).debug_selector(|| "footer".into()))
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let host = app.open_window(size(px(900.), px(620.)), |_, _| Both);
        let mut visual = gpui_test::VisualTestContext::from_window(host.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let table = visual.debug_bounds("table").unwrap();
        let map = visual.debug_bounds("map").unwrap();
        let footer = visual.debug_bounds("footer").unwrap();
        assert_eq!(table.top(), map.top());
        assert!(table.size.width >= px(TABLE_WIDTH));
        assert_eq!(footer.left(), table.left());
        assert_eq!(footer.right(), map.right());
        assert!(footer.top() >= map.bottom());
        assert!(footer.size.height > px(0.));
        assert!(footer.bottom() <= px(280.));
    }

    #[test]
    fn tile_focus_cache_keeps_only_mounted_rows() {
        let mut handles = [(1, "one"), (2, "two"), (3, "three")].into_iter().collect();
        let mounted = [2, 4].into_iter().collect();
        retain_mounted_focus(&mut handles, &mounted);
        assert_eq!(handles.len(), 1);
        assert_eq!(handles.get(&2), Some(&"two"));
    }

    #[test]
    fn mode_changes_keep_selection_without_rescan_and_receipts_expire() {
        let parent = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("productivity_expansion");
        std::fs::create_dir_all(&parent).unwrap();
        let fixture = tempfile::tempdir_in(parent).unwrap();
        std::fs::write(fixture.path().join("file.txt"), b"abc").unwrap();
        let root = ExplicitDirectoryRoot::new(fixture.path().to_path_buf()).unwrap();
        let session = FolderSizeSession::new(|| {});
        session.refresh(root.clone(), true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let view = loop {
            let view = session.view();
            if view.result_is_current() { break view; }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        let mut ui = ReportUi::default();
        ui.report.sync(&view, Some(&root), Some(&root));
        ui.report.sync_visible_rows();
        let key = ui.report.projection().unwrap().key();
        let publication = session.publication_guard();
        assert!(publication.is_current(key));
        let row = ui.report.visible_rows().unwrap()[0];
        assert!(ui.report.select(key.generation(), row));
        let before_sort = ui.jump_scope();
        ui.report.set_sort(ui.report.sort_column());
        assert_ne!(before_sort, ui.jump_scope());
        for mode in [Mode::Treemap, Mode::Both, Mode::Table] {
            ui.mode = mode;
            assert_eq!(ui.report.selected(), Some((key.generation(), row)));
            assert_eq!(session.view().generation(), key.generation());
            assert!(report_receipt_current(&ui.report, key, None, KindFilter::All, Some(row)));
        }
        ui.activate_row(key.generation(), row, true);
        assert_eq!(ui.report.directory(), None, "files cannot be drilled into");
        ui.report.set_filter(KindFilter::Folders);
        assert!(!report_receipt_current(&ui.report, key, None, KindFilter::All, Some(row)));
        assert!(!report_receipt_current(&ui.report, key, None, KindFilter::Folders, Some(row)));
        std::fs::create_dir(fixture.path().join("child")).unwrap();
        session.refresh(root.clone(), true).unwrap();
        assert!(!publication.is_current(key));
        let next = loop {
            let view = session.view();
            if view.result_is_current() && view.generation() != key.generation() { break view; }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        ui.report.sync(&next, Some(&root), Some(&root));
        ui.report.set_filter(KindFilter::Folders);
        ui.report.sync_visible_rows();
        assert!(!report_receipt_current(&ui.report, key, None, KindFilter::Folders, Some(row)));
        let child = ui.report.visible_rows().unwrap()[0];
        ui.activate_row(key.generation(), child, true);
        assert_eq!(ui.report.directory(), None);
        ui.activate_row(next.generation(), child, false);
        assert_eq!(ui.report.selected(), Some((next.generation(), child)));
        assert_eq!(ui.report.directory(), None);
        let before_drill = ui.jump_scope();
        ui.activate_row(next.generation(), child, true);
        assert_ne!(before_drill, ui.jump_scope());
        assert_eq!(ui.report.directory(), Some((next.generation(), child)));
        let projection = ui.report.projection().unwrap().clone();
        let sort = (ui.report.sort_column(), ui.report.sort_direction());
        let filter = ui.report.filter();
        let mode = ui.mode;
        ui.reset_navigation();
        ui.report.sync_visible_rows();
        assert_eq!(ui.report.directory(), None);
        assert_eq!(ui.report.directory_path(), None);
        assert_eq!(ui.report.selected(), None);
        assert_eq!((ui.report.sort_column(), ui.report.sort_direction()), sort);
        assert_eq!(ui.report.filter(), filter);
        assert_eq!(ui.mode, mode);
        assert!(std::sync::Arc::ptr_eq(ui.report.projection().unwrap(), &projection));
        assert_eq!(session.view().generation(), next.generation());
        session.close();
    }
}

fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 { return format!("{bytes} B"); }
    let mut amount = bytes as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit + 1 < UNITS.len() { amount /= 1024.0; unit += 1; }
    format!("{amount:.1} {}", UNITS[unit])
}

fn row_status(row: &multi_launcher::folder_size::report::FolderSizeRow) -> String {
    use multi_launcher::folder_size::FolderSizeOmission;
    match row.kind() {
        FolderSizeEntryKind::Directory if row.complete() => "Complete".into(),
        FolderSizeEntryKind::Directory => "Incomplete".into(),
        FolderSizeEntryKind::File => "Measured".into(),
        FolderSizeEntryKind::Omitted(reason) => format!("Skipped: {}", match reason {
            FolderSizeOmission::ReparsePoint => "reparse point",
            FolderSizeOmission::CloudPlaceholder => "cloud placeholder",
            FolderSizeOmission::Inaccessible => "inaccessible",
            FolderSizeOmission::UnsupportedEntry => "unsupported entry",
            FolderSizeOmission::UnsupportedIdentity => "unsupported identity",
            FolderSizeOmission::RepeatedDirectoryIdentity => "repeated directory identity",
        }),
    }
}

/// Render the result as a separate element after the host view has finished
/// building its controls. This keeps the combined render stack bounded.
#[derive(IntoElement)]
pub(super) struct ReportPane {
    view: WeakEntity<FolderSizeView>,
}

impl ReportPane {
    pub(super) fn new(view: WeakEntity<FolderSizeView>) -> Self {
        Self { view }
    }
}

impl RenderOnce for ReportPane {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.view
            .update(app, |view, cx| {
                if view.is_mounted_in(window.window_handle().window_id(), view.popout) {
                    render_report(view, window, cx)
                } else {
                    Empty.into_any_element()
                }
            })
            .unwrap_or_else(|_| Empty.into_any_element())
    }
}

#[inline(never)]
fn render_report(view: &mut FolderSizeView, window: &mut Window, cx: &mut Context<FolderSizeView>) -> AnyElement {
    let Some(receipt) = Receipt::capture(view) else {
        view.report_ui.tile_focus.clear();
        return div().child("Waiting for scan results.").into_any_element();
    };
    let mut controls = div().flex().flex_wrap().gap_1();
    for (position, (mode, label)) in [(Mode::Table, "Table"), (Mode::Treemap, "Treemap"), (Mode::Both, "Both")].into_iter().enumerate() {
        let issued = receipt.clone();
        controls = controls.child(view.paint.button(Button::new(SharedString::from(format!("folder-size-mode-{label}"))).label(label)
            .selected(view.report_ui.mode == mode).on_click(cx.listener(move |view, _, window, cx| {
                if issued.current(view, window, cx) { view.report_ui.mode = mode; cx.notify(); }
            })), label, label, 10 + position as u64, true, cx));
    }
    for (position, (filter, label)) in [(KindFilter::All, "All"), (KindFilter::Files, "Files"), (KindFilter::Folders, "Folders")].into_iter().enumerate() {
        let issued = receipt.clone();
        controls = controls.child(view.paint.button(Button::new(SharedString::from(format!("folder-size-filter-{label}"))).label(label)
            .selected(view.report_ui.report.filter() == filter).on_click(cx.listener(move |view, _, window, cx| {
                if issued.current(view, window, cx) { view.report_ui.report.set_filter(filter); cx.notify(); }
            })), label, label, 13 + position as u64, true, cx));
    }
    let selected = view.report_ui.report.selected();
    let can_open = selected.is_some_and(|(generation, index)| generation == receipt.key.generation()
        && view.report_ui.report.visible_rows().is_some_and(|rows| rows.contains(&index))
        && view.report_ui.report.projection().and_then(|p| p.row(index)).is_some_and(|r| r.kind() == FolderSizeEntryKind::Directory));
    let issued = receipt.clone();
    controls = controls.child(view.paint.button(Button::new("folder-size-open-directory").label("Open folder").disabled(!can_open)
        .on_click(cx.listener(move |view, _, window, cx| {
            if let Some((generation, index)) = selected
                && issued.row_current(view, index, window, cx)
                && view.report_ui.report.selected() == Some((generation, index)) {
                view.report_ui.report.drill(generation, index); cx.notify();
            }
        })), "open", "Open folder", 16, can_open, cx));
    let issued = receipt.clone();
    controls = controls.child(view.paint.button(Button::new("folder-size-up").label("Up").disabled(receipt.directory.is_none())
        .on_click(cx.listener(move |view, _, window, cx| {
            if issued.current(view, window, cx) && let Some((generation, index)) = issued.directory {
                view.report_ui.report.up(generation, index); cx.notify();
            }
        })), "up", "Up", 17, receipt.directory.is_some(), cx));
    let directory = view.report_ui.report.directory_path().or_else(|| view.report_root.as_ref().map(|r| r.as_path()))
        .map_or_else(String::new, |p| p.display().to_string());
    let panel = div().flex().flex_col().gap_2().min_w(px(0.0)).child(controls)
        .child(path_label("folder-size-directory", directory));
    let menu = render_row_menu(view, window, cx);
    let both = view.report_ui.mode == Mode::Both;
    let mut outputs = report_outputs();
    let mut footer = None;
    if matches!(view.report_ui.mode, Mode::Table | Mode::Both) {
        outputs = outputs.child(render_table(view, cx, &receipt, selected, both));
    }
    if matches!(view.report_ui.mode, Mode::Treemap | Mode::Both) {
        let (map, summary) = render_treemap(view, window, cx, &receipt, selected, both);
        outputs = outputs.child(map);
        footer = summary.map(map_footer);
    } else {
        view.report_ui.tile_focus.clear();
    }
    let details = render_details(view, cx, &receipt);
    panel.child(details).child(outputs).children(footer).children(menu).into_any_element()
}

// Wrap the two panes together at the stock 850px breakpoint. The summary
// spans the report so its height does not depend on the narrower map column.
const TABLE_WIDTH: f32 = 580.;
const MAP_WIDTH: f32 = 258.;
const BOTH_HEIGHT: f32 = 192.;
// Keep room for the active sort arrow and Jump badge in every heading.
const TYPE_WIDTH: f32 = 88.;
const SIZE_WIDTH: f32 = 164.;
const SHARE_WIDTH: f32 = 96.;
const STATUS_WIDTH: f32 = 108.;

fn table_pane<T: gpui::Styled>(pane: T) -> T {
    pane.min_w(px(0.)).flex_basis(px(TABLE_WIDTH)).flex_grow(3.)
}

fn map_pane<T: gpui::Styled>(pane: T) -> T {
    pane.min_w(px(0.)).flex_basis(px(MAP_WIDTH)).flex_grow(2.)
}

fn report_outputs() -> gpui::Div {
    div().flex().flex_wrap().items_start().gap(px(12.)).w_full().min_w(px(0.)).flex_shrink_0()
}

type MapSummary = [String; 8];

fn map_footer(summary: MapSummary) -> gpui::Div {
    div().flex().flex_wrap().gap_x(px(12.)).w_full().min_w(px(0.)).flex_shrink_0()
        .children(summary.map(|part| div().max_w_full().child(part)))
}

fn issue_label(kind: FolderSizeIssueKind) -> &'static str {
    match kind {
        FolderSizeIssueKind::Inaccessible => "Inaccessible",
        FolderSizeIssueKind::UnsupportedIdentity => "Unsupported identity",
        FolderSizeIssueKind::ReparsePointExcluded => "Reparse point excluded",
        FolderSizeIssueKind::RootChanged => "Root changed",
        FolderSizeIssueKind::ParentChanged => "Parent changed",
        FolderSizeIssueKind::PathEscapedRoot => "Path escaped root",
        FolderSizeIssueKind::InvalidEntry => "Invalid entry",
        FolderSizeIssueKind::ResourceLimit => "Resource limit",
        FolderSizeIssueKind::AccountingOverflow => "Accounting overflow",
    }
}

fn issue_text(path: Option<&std::path::Path>, kind: FolderSizeIssueKind, message: &str) -> String {
    match path {
        Some(path) => format!("{}: {message}", path.display()),
        None => format!("{}: {message}", issue_label(kind)),
    }
}

fn issue_lines(issues: &[(Option<std::path::PathBuf>, FolderSizeIssueKind, String)], truncated: bool) -> (Vec<String>, Option<&'static str>) {
    let lines = issues.iter().map(|(path, kind, message)| issue_text(path.as_deref(), *kind, message)).collect();
    (lines, truncated.then_some("Some issue details were omitted by the scanner."))
}

#[inline(never)]
fn render_details(view: &FolderSizeView, cx: &mut Context<FolderSizeView>, receipt: &Receipt) -> AnyElement {
    if !view.session.publication_guard().is_current(receipt.key) {
        return Empty.into_any_element();
    }
    let Some(projection) = view.report_ui.report.projection().filter(|p| p.key() == receipt.key) else {
        return Empty.into_any_element();
    };
    let issued = receipt.clone();
    let mut section = div().flex().flex_col().gap_1().child(
        view.paint.button(Button::new("folder-size-scan-details").label(if view.report_ui.details_open { "Hide scan details" } else { "Scan details" })
            .on_click(cx.listener(move |view, _, window, cx| {
                if issued.current(view, window, cx) && view.session.publication_guard().is_current(issued.key) {
                    view.report_ui.details_open = !view.report_ui.details_open;
                    cx.notify();
                }
            })), "details", "Scan details", 18, true, cx));
    if view.report_ui.details_open {
        let counts = projection.counts();
        let mut body = div().id("folder-size-scan-details-body").flex().flex_col().gap_1()
            .max_h(px(160.0)).overflow_y_scroll().track_scroll(&view.report_ui.details_scroll)
            .child(Label::new(format!("{} files · {} directories seen · {} enumerated", counts.files(), counts.directories(), counts.scanned())).id("folder-size-details-counts"))
            .child(Label::new(format!("Skipped: {} reparse, {} cloud, {} inaccessible", counts.reparse(), counts.cloud(), counts.inaccessible())).id("folder-size-details-skipped"));
        if let Some(admitted) = counts.directories_admitted() {
            body = body.child(Label::new(format!("{admitted} directories admitted")).id("folder-size-details-admitted"));
        }
        if let Some(status) = projection.status() {
            body = body.child(Label::new(match status {
                FolderSizeStatus::Complete => "Result complete.",
                FolderSizeStatus::Partial => "Partial result: incomplete branches are marked below.",
                FolderSizeStatus::Cancelled => "Cancelled: showing verified entries only.",
                FolderSizeStatus::Failed => "Failed: verified subtotal is retained.",
            }).id("folder-size-details-status"));
        }
        let (issues, notice) = issue_lines(projection.issues(), counts.issues_truncated());
        if let Some(notice) = notice {
            body = body.child(Label::new(notice).id("folder-size-details-truncated"));
        }
        for (index, issue) in issues.into_iter().enumerate() {
            body = body.child(Label::new(issue).id(("folder-size-issue", index)));
        }
        section = section.child(body);
    }
    section.into_any_element()
}

#[inline(never)]
fn render_row_menu(view: &mut FolderSizeView, window: &mut Window, cx: &mut Context<FolderSizeView>) -> Option<AnyElement> {
    if let Some(menu) = view.report_ui.menu.clone() {
        let serial = menu.serial;
        if menu.receipt.row_current(view, menu.index, window, cx)
            && view.report_ui.report.selected() == Some((menu.receipt.key.generation(), menu.index)) {
            let omitted = view.report_ui.report.projection().and_then(|p| p.row(menu.index))
                .is_none_or(|row| matches!(row.kind(), FolderSizeEntryKind::Omitted(_)));
            let popup = div().id("folder-size-row-menu").role(Role::Menu).aria_label("Folder Size entry actions")
                .track_focus(&view.menu_focus).occlude().flex().flex_col().gap_1().p_2().rounded_md()
                .border_1().border_color(cx.theme().border).bg(cx.theme().background)
                .on_mouse_down_out(cx.listener(move |view, _, _, cx| {
                    if view.report_ui.menu.as_ref().is_some_and(|menu| menu.serial == serial) {
                        view.dismiss_report_menu(); cx.notify();
                    }
                }))
                .child(Button::new("folder-size-menu-copy").label("Copy path").on_click(cx.listener(move |view, _, window, cx|
                    view.choose_menu_action(serial, super::actions::Action::Copy, window, cx))))
                .child(Button::new("folder-size-menu-reveal").label("Reveal in Explorer").disabled(omitted).on_click(cx.listener(move |view, _, window, cx|
                    view.choose_menu_action(serial, super::actions::Action::RevealRow, window, cx))));
            return Some(deferred(anchored().position(menu.position).anchor(Anchor::TopLeft)
                .snap_to_window_with_margin(px(8.0)).child(popup))
                .with_priority(gpui_kit::base::POPUP_PRIORITY).into_any_element());
        } else { view.dismiss_report_menu(); }
    }
    None
}

fn table_step(rows: &[usize], selected: Option<usize>, down: bool) -> Option<(usize, usize)> {
    let last = rows.len().checked_sub(1)?;
    let position = match selected.and_then(|index| rows.iter().position(|row| *row == index)) {
        Some(position) if down => (position + 1).min(last),
        Some(position) => position.saturating_sub(1),
        None if down => 0,
        None => last,
    };
    Some((position, rows[position]))
}

// A Jump-focused button may differ from the selected row. Navigate from the
// focused row, and reject it if it is no longer in the current projection.
fn table_step_from(rows: &[usize], selected: Option<usize>, focused: Option<usize>, down: bool) -> Option<(usize, usize)> {
    if focused.is_some_and(|index| !rows.contains(&index)) { return None; }
    table_step(rows, focused.or(selected), down)
}

impl FolderSizeView {
    fn move_table_selection(&mut self, receipt: &Receipt, focused: Option<usize>, down: bool,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picker || self.report_ui.menu.is_some() || !receipt.current(self, window, cx) { return false; }
        let report = &mut self.report_ui.report;
        let generation = receipt.key.generation();
        let selected = report.selected().filter(|(g, _)| *g == generation).map(|(_, i)| i);
        let Some((position, index)) = report.visible_rows()
            .and_then(|rows| table_step_from(rows, selected, focused, down)) else { return false; };
        if !report.select(generation, index) { return false; }
        self.report_ui.scroll.scroll_to_reveal_item(position);
        true
    }
}

impl ReportUi {
    fn activate_row(&mut self, generation: u64, index: usize, double: bool) {
        if self.report.select(generation, index) && double && self.report.drill(generation, index).is_some() {
            self.scroll.scroll_to(Default::default());
        }
    }
}

fn empty_table_message(filter: KindFilter) -> &'static str {
    match filter {
        KindFilter::All => "No measured entries in this folder yet.",
        KindFilter::Files | KindFilter::Folders => "No entries match this filter.",
    }
}

#[inline(never)]
fn render_table(
    view: &FolderSizeView,
    cx: &mut Context<FolderSizeView>,
    receipt: &Receipt,
    selected: Option<(u64, usize)>,
    both: bool,
) -> AnyElement {
    let mut headings = div().flex().items_center().gap_1().w_full();
    for (position, (column, label)) in [(SortColumn::Name, "Name"), (SortColumn::Type, "Type"), (SortColumn::Size, "Logical size"), (SortColumn::Share, "Share"), (SortColumn::Status, "Status")].into_iter().enumerate() {
        let issued = receipt.clone();
        let suffix = if view.report_ui.report.sort_column() == column {
            if view.report_ui.report.sort_direction() == SortDirection::Ascending { " ↑" } else { " ↓" }
        } else { "" };
        let button = Button::new(SharedString::from(format!("folder-size-sort-{label}"))).label(format!("{label}{suffix}"))
            .on_click(cx.listener(move |view, _, window, cx| {
                if issued.current(view, window, cx) { view.report_ui.report.set_sort(column); cx.notify(); }
            }));
        let cell = div().overflow_hidden().child(view.paint.button(button, label, label, 20 + position as u64, true, cx));
        headings = headings.child(match column {
            SortColumn::Name => cell.flex_1().min_w(px(0.0)),
            SortColumn::Type => cell.w(px(TYPE_WIDTH)),
            SortColumn::Size => cell.w(px(SIZE_WIDTH)),
            SortColumn::Share => cell.w(px(SHARE_WIDTH)),
            SortColumn::Status => cell.w(px(STATUS_WIDTH)),
        });
    }
    let rows = view.report_ui.report.visible_rows().cloned().unwrap_or_default();
    let projection = view.report_ui.report.projection().unwrap().clone();
    let owner = cx.entity().downgrade();
    let issued = receipt.clone();
    let scroll = &view.report_ui.scroll;
    if scroll.item_count() != rows.len() {
        let offset = scroll.logical_scroll_top();
        scroll.reset_with_uniform_height(rows.len(), px(32.0));
        scroll.scroll_to(offset);
    }
    let paint = view.paint.clone();
    let list = if rows.is_empty() {
        div().child(empty_table_message(view.report_ui.report.filter())).into_any_element()
    } else {
        gpui_kit::list(scroll.clone(), move |position, _, app| {
            rows.get(position)
                .and_then(|&index| render_table_row(&projection, &owner, &issued, selected, index, &paint, position, app))
                .unwrap_or_else(|| Empty.into_any_element())
        }).h(px(if both { BOTH_HEIGHT - 32. } else { 260. })).w_full().into_any_element()
    };
    let keyboard = receipt.clone();
    div().id("folder-size-table-scroll").min_w(px(0.0)).max_w_full().overflow_x_scroll()
        .track_focus(&view.table_focus).tab_stop(true)
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            let down = match event.keystroke.key.as_str() {
                "up" => false,
                "down" => true,
                _ => return,
            };
            if event.keystroke.modifiers != Modifiers::default() || window.default_prevented()
                || !view.table_focus.is_focused(window) { return; }
            if view.move_table_selection(&keyboard, None, down, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .when(both, table_pane)
        .when(!both, |table| table.w_full())
        .child(div().min_w(px(TABLE_WIDTH)).w_full().flex().flex_col().child(headings).child(list))
        .into_any_element()
}

#[inline(never)]
fn render_table_row(
    projection: &FolderSizeProjection,
    owner: &WeakEntity<FolderSizeView>,
    receipt: &Receipt,
    selected: Option<(u64, usize)>,
    index: usize,
    paint: &jump::Paint,
    position: usize,
    app: &mut App,
) -> Option<AnyElement> {
    let row = projection.row(index)?;
    let (bytes, share) = row.measurement(projection.total_logical_bytes());
    let kind = match row.kind() { FolderSizeEntryKind::File => "File", FolderSizeEntryKind::Directory => "Folder", FolderSizeEntryKind::Omitted(_) => "Skipped" };
    let target = owner.clone(); let issued = receipt.clone();
    let menu_owner = owner.clone(); let menu_receipt = issued.clone();
    let right_owner = owner.clone(); let right_receipt = issued.clone();
    let key_owner = owner.clone(); let key_receipt = issued.clone();
    let name = Button::new(SharedString::from(format!("folder-size-row-{index}"))).label(row.name().to_owned())
        .selected(selected == Some((issued.key.generation(), index)))
        .on_click(move |event, window, app| { let _ = target.update(app, |view, cx| {
            if !view.picker && view.report_ui.menu.is_none() && issued.row_current(view, index, window, cx) {
                view.report_ui.activate_row(issued.key.generation(), index, event.click_count() == 2);
                view.table_focus.focus(window, cx);
                cx.notify();
            }
        }); });
    let menu = Button::new(SharedString::from(format!("folder-size-row-menu-{index}"))).label("…")
        .on_click(move |event, window, app| { let _ = menu_owner.update(app, |view, cx|
            view.open_row_menu(menu_receipt.clone(), index, event.position(), window, cx)); });
    let name = paint.button(name.w_full(), &format!("row/{index}"), row.name(), 100 + position as u64 * 2, true, app);
    let menu = paint.button(menu, &format!("menu/{index}"), "Row actions", 101 + position as u64 * 2, true, app);
    let source = projection.clone();
    let fallback = row.name().to_owned();
    let status = row_status(row);
    Some(div().id(SharedString::from(format!("folder-size-report-row-{index}"))).flex().items_center().gap_1().w_full().h(px(32.0))
        .on_key_down(move |event: &KeyDownEvent, window, app| {
            let down = match event.keystroke.key.as_str() { "up" => false, "down" => true, _ => return };
            if event.keystroke.modifiers != Modifiers::default() || window.default_prevented() { return; }
            let _ = key_owner.update(app, |view, cx| {
                if view.move_table_selection(&key_receipt, Some(index), down, window, cx) {
                    view.table_focus.focus(window, cx);
                    window.prevent_default(); cx.stop_propagation(); cx.notify();
                }
            });
        })
        .tooltip(move |_, cx| {
            let text = row_tooltip(&fallback, source.path_at(index).as_deref(), &status);
            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(text)).into()
        })
        .on_mouse_down(MouseButton::Right, move |event, window, app| {
            let _ = right_owner.update(app, |view, cx| view.open_row_menu(right_receipt.clone(), index, event.position, window, cx));
            app.stop_propagation();
        })
        .child(div().flex_1().min_w(px(0.0)).overflow_hidden().flex().child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(name)).child(div().flex_shrink_0().child(menu)))
        .child(div().w(px(TYPE_WIDTH)).overflow_hidden().child(Label::new(kind)))
        .child(div().w(px(SIZE_WIDTH)).overflow_hidden().child(Label::new(bytes.map_or_else(|| "—".into(), format_bytes))))
        .child(div().w(px(SHARE_WIDTH)).overflow_hidden().child(Label::new(share.map_or_else(|| "—".into(), |n| format!("{n:.1}%")))))
        .child(div().w(px(STATUS_WIDTH)).overflow_hidden().child(Label::new(row_status(row))))
        .into_any_element())
}

pub(super) fn path_label(id: &'static str, path: String) -> AnyElement {
    div().id(id).w_full().min_w(px(0.0)).overflow_hidden()
        .child(Label::new(path.clone()).truncate().max_w_full())
        .tooltip(move |_, cx| cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(path.clone())).into())
        .into_any_element()
}

fn row_tooltip(name: &str, path: Option<&std::path::Path>, status: &str) -> String {
    match path {
        Some(path) => format!("{name}\n{}\n{status}", path.display()),
        None => format!("{name}\n{status}"),
    }
}

const MAX_TILES: usize = 512;

fn unmounted_tiles(total: usize, eligible: usize) -> usize {
    total.saturating_sub(eligible.min(MAX_TILES))
}

fn empty_map_message(layout: &TreemapLayout) -> Option<&'static str> {
    (layout.tiles.is_empty() && layout.zero_count == 0).then_some(
        "No retained measured children here. For an unscanned folder, enable Include subfolders and Refresh, or choose this folder as the scan root."
    )
}

fn tile_eligible(tile: &TreemapTile) -> bool {
    tile.rect.width >= 2.0 && tile.rect.height >= 2.0
}

fn tile_label_visible(tile: &TreemapTile) -> bool {
    tile.rect.width >= 80.0 && tile.rect.height >= 32.0
}

fn map_summary(layout: &TreemapLayout) -> (MapSummary, usize) {
    let mut tiny = 0;
    let mut clipped = 0;
    for tile in &layout.tiles {
        if !tile_eligible(tile) {
            tiny += 1;
        } else if !tile_label_visible(tile) {
            clipped += 1;
        }
    }
    let hidden = unmounted_tiles(layout.tiles.len(), layout.tiles.len() - tiny);
    let summary = [
        format!("Displayed measured total: {} bytes", layout.total),
        format!("{tiny} tiny"),
        format!("{clipped} with clipped labels"),
        format!("{} zero", layout.zero_count),
        format!("{} unknown", layout.unknown_count),
        format!("{} skipped", layout.omitted_count),
        format!("{} provisional", layout.provisional_count),
        format!("{hidden} not shown"),
    ];
    (summary, hidden)
}

#[inline(never)]
fn render_treemap(
    view: &mut FolderSizeView,
    window: &mut Window,
    cx: &mut Context<FolderSizeView>,
    receipt: &Receipt,
    selected: Option<(u64, usize)>,
    both: bool,
) -> (AnyElement, Option<MapSummary>) {
    let width = view.report_ui.width;
    let height = if both { BOTH_HEIGHT } else { 260. };
    let layout = (width > 0.0).then(|| view.report_ui.report.treemap(width as f64, height as f64)).flatten();
    let mut area = div().id("folder-size-treemap").relative().w_full().h(px(height)).overflow_hidden();
    let mut summary = None;
    let mut offer_table = false;
    if let Some(layout) = layout {
        if view.report_ui.tile_generation != Some(receipt.key.generation()) {
            view.report_ui.tile_generation = Some(receipt.key.generation());
            view.report_ui.tile_focus.clear();
        }
        if let Some(message) = empty_map_message(&layout) {
            area = area.child(div().w_full().child(message));
        }
        let mounted = layout.tiles.iter().filter(|tile| tile_eligible(tile))
            .take(MAX_TILES).map(|tile| tile.row).collect::<HashSet<_>>();
        retain_mounted_focus(&mut view.report_ui.tile_focus, &mounted);
        let (text, hidden) = map_summary(&layout);
        summary = Some(text);
        offer_table = !both && (hidden > 0 || layout.zero_count + layout.unknown_count + layout.omitted_count > 0);
        for (position, tile) in layout.tiles.iter().filter(|tile| tile_eligible(tile)).take(MAX_TILES).enumerate() {
            let index = tile.row;
            let Some(projection) = view.report_ui.report.projection().cloned() else { continue; };
            let Some(row) = projection.row(index) else { continue; };
            let issued = receipt.clone();
            let key_receipt = issued.clone();
            let menu_receipt = issued.clone();
            let label = row.name().to_owned();
            let kind = if row.kind() == FolderSizeEntryKind::Directory { "Folder" } else { "File" };
            let detail = format!("{kind} · {} · {}{}", row_status(row), format_bytes(tile.bytes),
                if tile.provisional { " (provisional subtotal)" } else { "" });
            let fallback = label.clone();
            let tile_name = label.clone();
            let color = if selected == Some((issued.key.generation(), index)) { 0x3979a5 } else { 0x466273 };
            let label_visible = tile_label_visible(tile);
            let focus = view.report_ui.tile_focus.entry(index).or_insert_with(|| cx.focus_handle()).clone();
            let focused = focus.is_focused(window);
            let click_focus = focus.clone();
            let key_focus = focus.clone();
            let body = div().id(SharedString::from(format!("folder-size-tile-{index}")))
                .w(px(tile.rect.width as f32)).h(px(tile.rect.height as f32))
                .track_focus(&focus).tab_stop(true).role(Role::Button).aria_label(label.clone())
                .tooltip(move |_, cx| {
                    let text = row_tooltip(&fallback, projection.path_at(index).as_deref(), &detail);
                    cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(text)).into()
                })
                .overflow_hidden().bg(rgb(color)).when(label_visible, |tile| tile.child(Label::new(label)))
                .when(focused, |tile| tile.border_1().border_color(rgb(0xffffff)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if (view.report_ui.width - width).abs() <= 0.5 {
                        view.open_row_menu(menu_receipt.clone(), index, event.position, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    if key_focus.is_focused(window) && matches!(event.keystroke.key.as_str(), "enter" | "space")
                        && (view.report_ui.width - width).abs() <= 0.5
                        && key_receipt.row_current(view, index, window, cx) {
                        view.report_ui.report.select(key_receipt.key.generation(), index);
                        cx.stop_propagation(); cx.notify();
                    }
                }))
                .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                    if !view.picker && view.report_ui.menu.is_none()
                        && (view.report_ui.width - width).abs() <= 0.5 && issued.row_current(view, index, window, cx) {
                        click_focus.focus(window, cx);
                        view.report_ui.activate_row(issued.key.generation(), index, event.click_count() == 2);
                        cx.notify();
                    }
                }));
            let body = if tile.rect.width >= 48.0 && tile.rect.height >= 24.0 {
                view.paint.tracked(body, &format!("tile/{index}"), &tile_name, 1_000_000_000 + position as u64, &focus, cx)
            } else { body.into_any_element() };
            area = area.child(div().absolute().left(px(tile.rect.x as f32)).top(px(tile.rect.y as f32))
                .w(px(tile.rect.width as f32)).h(px(tile.rect.height as f32)).overflow_hidden().child(body));
        }
    } else {
        view.report_ui.tile_focus.clear();
    }
    let owner = cx.entity().downgrade(); let mount = receipt.mount.clone(); let host = view.host;
    let view_width = view.report_ui.width;
    area = area.child(canvas(move |bounds, window, app| {
        let width = bounds.size.width.as_f32();
        let owner = owner.clone(); let mount = mount.clone();
        if window.window_handle().window_id() == host.window_id() && (width - view_width).abs() > 0.5 {
            window.defer(app, move |_, app| { let _ = owner.update(app, |view, cx| {
                if mount.is_current() && mount.matches(&view.mount) && (view.report_ui.width - width).abs() > 0.5 {
                    view.report_ui.width = width; cx.notify();
                }
            }); });
        }
    }, |_, _, _, _| {}).absolute().size_full());
    let pane = div().id("folder-size-treemap-pane").flex().flex_col().gap_1()
        .min_w(px(0.0)).max_w_full()
        .when(both, map_pane)
        .when(!both, |treemap| treemap.w_full())
        .child(area)
        .when(offer_table, |pane| {
            let issued = receipt.clone();
            let button = Button::new("folder-size-show-table").label("Show all entries in table")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if issued.current(view, window, cx) {
                        view.report_ui.mode = Mode::Table;
                        view.table_focus.focus(window, cx);
                        cx.notify();
                    }
                }));
            pane.child(view.paint.button(button, "show-table", "Show all entries in table", 2_000_000_000, true, cx))
        })
        .into_any_element();
    (pane, summary)
}
