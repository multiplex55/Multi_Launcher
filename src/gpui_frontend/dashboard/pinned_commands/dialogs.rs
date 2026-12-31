//! Shared payload-free dialog openers for checked pinned and frequent commands.
use super::*;
use multi_launcher::commands::{
    DataCommand, DiffCommand, HotFolderCommand, JsonUtilityCommand, JsonUtilityIntent, MacroCommand, MultiManagerCommand,
    TableUtilityCommand, TimerCommand, XmlToolkitCommand,
};
use multi_launcher::diff::query::{DiffOpenPayload, OPEN_PREFIX, encode_payload};
use multi_launcher::table_utility::TableUtilityProfile;

/// A durable lookup must not apply over a later command or provider change.
pub(in crate::gpui_frontend::dashboard) struct Request {
    query: String,
    command: u64,
    settings: u64,
}

impl Request {
    pub(in crate::gpui_frontend::dashboard) fn begin(root: &mut RootWindow, cx: &App) -> Self {
        root.claim_search_command_epoch();
        Self {
            query: root.query.read(cx).value().to_string(),
            command: root.search_command_epoch,
            settings: root.favorite_effect_settings_epoch.load(Ordering::Acquire),
        }
    }

    fn accepts(&self, command: u64, settings: u64, query: &str) -> bool {
        self.command == command && self.settings == settings && self.query == query
    }

    pub(in crate::gpui_frontend::dashboard) fn current_query<'a>(
        &'a self, root: &RootWindow, window: &Window, cx: &App,
    ) -> Option<&'a str> {
        (self.accepts(root.search_command_epoch, root.favorite_effect_settings_epoch.load(Ordering::Acquire),
            root.query.read(cx).value().as_str()) && !window.has_active_prompt()
            && !root.root_menu_or_dialog_open(&window.context_stack())).then_some(&self.query)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend::dashboard) enum Route {
    Settings,
    Help,
    Activity,
    Markdown,
    Diagram,
    Regex,
    Table(TableUtilityProfile),
    Json(JsonUtilityIntent),
    Xml,
    Convert,
    DateStudio,
    CalculationPad,
    Qr,
    Password,
    DataDialog,
    DataHealth,
    Timer,
    Alarm,
    ImageCompare,
    BlankDiff,
    MultiManager,
    MkMacro,
    HotFolder,
    FolderSize,
    DuplicateFinder,
    BatchRename,
    SearchReplace,
    #[cfg(windows)]
    FileOperations,
    #[cfg(windows)]
    FileLock,
    #[cfg(windows)]
    ZipExtractor,
}

impl Route {
    pub(super) fn owns(action: &Action) -> bool {
        // Diff encodes even a blank opener. Never accept a path-bearing or
        // noncanonical encoding as an empty dialog shortcut.
        if let Some(encoded) = action.action.strip_prefix(OPEN_PREFIX) {
            return encode_payload(&DiffOpenPayload { left: None, right: None })
                .is_ok_and(|blank| encoded == blank);
        }
        matches!(
            action.action.as_str(),
            "settings:dialog"
                | "help:show"
                | "activity:open"
                | "markdown:studio"
                | "diagram:studio"
                | "regex:open"
                | "table:open"
                | "csv:open"
                | "json_utility:open"
                | "json_utility:format"
                | "json_utility:minify"
                | "xml:open"
                | "convert:panel"
                | "date:studio"
                | "calc:pad"
                | "qr:open"
                | "password:generator"
                | "data:dialog"
                | "data:health"
                | "timer:dialog:timer"
                | "timer:dialog:alarm"
                | "imgdiff:open"
                | "mm:open"
                | "mkmacro:dialog"
                | "hotfolder:open"
                | "foldersize:open"
                | "dff:open"
                | "rename:open"
                | "replace:open"
                | "file_operations:open"
                | "filelock:open"
                | "zip:open"
        )
    }

    pub(in crate::gpui_frontend::dashboard) fn classify(action: &Action) -> Option<Self> {
        if action.args.is_some() || !Self::owns(action) {
            return None;
        }
        match parse_action(action).ok()? {
            Command::Dialog(DialogCommand::Settings) => Some(Self::Settings),
            Command::Dialog(DialogCommand::Help) => Some(Self::Help),
            Command::Dialog(DialogCommand::Activity) => Some(Self::Activity),
            Command::Dialog(DialogCommand::MarkdownStudio) => Some(Self::Markdown),
            Command::Dialog(DialogCommand::DiagramStudio) => Some(Self::Diagram),
            Command::Dialog(DialogCommand::RegexTester) => Some(Self::Regex),
            Command::TableUtility(TableUtilityCommand::Open { profile }) => {
                Some(Self::Table(profile))
            }
            Command::JsonUtility(JsonUtilityCommand::Open { intent }) => Some(Self::Json(intent)),
            Command::XmlToolkit(XmlToolkitCommand::Open) => Some(Self::Xml),
            Command::Dialog(DialogCommand::Convert) => Some(Self::Convert),
            Command::Dialog(DialogCommand::DateTimeStudio) => Some(Self::DateStudio),
            Command::Dialog(DialogCommand::CalculationPad) => Some(Self::CalculationPad),
            Command::Dialog(DialogCommand::Qr { initial_text: None }) => Some(Self::Qr),
            Command::Dialog(DialogCommand::PasswordGenerator) => Some(Self::Password),
            Command::Data(DataCommand::Dialog) => Some(Self::DataDialog),
            Command::Data(DataCommand::Health) => Some(Self::DataHealth),
            Command::Timer(TimerCommand::TimerDialog) => Some(Self::Timer),
            Command::Timer(TimerCommand::AlarmDialog) => Some(Self::Alarm),
            Command::Dialog(DialogCommand::ImageCompare) => Some(Self::ImageCompare),
            Command::Diff(DiffCommand::Open(DiffOpenPayload { left: None, right: None })) => Some(Self::BlankDiff),
            Command::MultiManager(MultiManagerCommand::Open) => Some(Self::MultiManager),
            Command::Macro(MacroCommand::MkDialog) => Some(Self::MkMacro),
            Command::HotFolder(HotFolderCommand::Open) => Some(Self::HotFolder),
            Command::Dialog(DialogCommand::FolderSize) => Some(Self::FolderSize),
            Command::Dialog(DialogCommand::DuplicateFinder) => Some(Self::DuplicateFinder),
            Command::BatchRename(multi_launcher::commands::BatchRenameCommand::Open) => {
                Some(Self::BatchRename)
            }
            Command::SearchReplace(multi_launcher::commands::SearchReplaceCommand::Open) => {
                Some(Self::SearchReplace)
            }
            #[cfg(windows)]
            Command::Dialog(DialogCommand::FileOperationsCenter) => Some(Self::FileOperations),
            #[cfg(windows)]
            Command::Dialog(DialogCommand::FileLock { path: None }) => Some(Self::FileLock),
            #[cfg(windows)]
            Command::ZipExtractor(multi_launcher::commands::ZipExtractorCommand::Open) => {
                Some(Self::ZipExtractor)
            }
            _ => None,
        }
    }

    pub(super) fn resolve(
        row: &PinnedRow,
        lookup: &ActionIdLookup,
        favorites: &[FavEntry],
        catalog: &[Action],
    ) -> Option<Self> {
        let route = Self::classify(&row.action)?;
        if resolve_pinned_action(lookup, favorites, &row.key).as_ref() != Some(&row.action) {
            return None;
        }
        // The stock lookup collapses duplicate IDs. Check the original catalog
        // before accepting its winner, including identical duplicate records.
        let unique = if let Some(name) = row.key.strip_prefix("fav:") {
            favorites
                .iter()
                .filter(|f| f.label.eq_ignore_ascii_case(name))
                .count()
                == 1
        } else if lookup.get(&row.key).is_some() {
            let mut matches = catalog.iter().filter(|a| a.action == row.key);
            matches.next() == Some(&row.action) && matches.next().is_none()
        } else {
            favorites.iter().filter(|f| f.action == row.key).count() == 1
        };
        unique.then_some(route)
    }

    fn provider(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Help => "help",
            Self::Activity => "activity",
            Self::Markdown => "markdown_studio",
            Self::Diagram => "diagram_studio",
            Self::Regex => "regex_tester",
            Self::Table(TableUtilityProfile::Table) => "table_utility",
            Self::Table(TableUtilityProfile::Csv) => "csv",
            Self::Json(_) => "json_utility",
            Self::Xml => "xml_toolkit",
            Self::Convert => "convert_panel",
            Self::DateStudio => "date_arithmetic",
            Self::CalculationPad => "calculator",
            Self::Qr => "qr",
            Self::Password => "random",
            Self::DataDialog | Self::DataHealth => "data",
            Self::Timer | Self::Alarm => "timer",
            Self::ImageCompare => "image_compare",
            Self::BlankDiff => "diff",
            Self::MultiManager => "MultiManager",
            Self::MkMacro => "mkmacro",
            Self::HotFolder => "hotfolder",
            Self::FolderSize => "folder_size",
            Self::DuplicateFinder => "duplicate_finder",
            Self::BatchRename => "batch_rename",
            Self::SearchReplace => "search_replace",
            #[cfg(windows)]
            Self::FileOperations => "file_operations",
            #[cfg(windows)]
            Self::FileLock => "file_lock",
            #[cfg(windows)]
            Self::ZipExtractor => "zip_extractor",
        }
    }

    fn permitted(
        self,
        membership: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        membership.is_none_or(|enabled| enabled.contains(self.provider()))
            && multi_launcher::settings::provider_search_capability_enabled(caps, self.provider())
    }

    pub(in crate::gpui_frontend::dashboard) fn enabled(self, root: &RootWindow) -> bool {
        let membership = plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        );
        !root.plugin_membership_uncertain
            && (self != Self::HotFolder || root.hotfolder_control_pending.is_none())
            && !root.pending_search_save.pending_for(self.provider())
            && self.permitted(membership.as_deref(), root.enabled_capabilities.as_ref())
            && root
                .search_catalog
                .providers
                .plugins()
                .filter(|p| p.name() == self.provider())
                .count()
                == 1
    }

    pub(in crate::gpui_frontend::dashboard) fn search_label(self, action: &Action) -> Option<&str> {
        match self {
            Self::Settings
            | Self::Help
            | Self::Activity
            | Self::Table(_)
            | Self::Convert
            | Self::Password
            | Self::DataDialog
            | Self::DataHealth
            | Self::Timer
            | Self::Alarm
            | Self::ImageCompare
            | Self::MultiManager
            | Self::MkMacro
            | Self::FolderSize
            | Self::DuplicateFinder
            | Self::SearchReplace => Some(&action.label),
            Self::Markdown
            | Self::Diagram
            | Self::Regex
            | Self::CalculationPad
            | Self::DateStudio
            | Self::Qr
            | Self::BlankDiff
            | Self::HotFolder
            | Self::BatchRename
            | Self::Json(_)
            | Self::Xml => None,
            #[cfg(windows)]
            Self::FileOperations | Self::FileLock => Some(&action.label),
            #[cfg(windows)]
            Self::ZipExtractor => None,
        }
    }

    pub(super) fn open(
        self,
        origin: &Origin,
        issued_query: &str,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        if let Some(label) = self.search_label(&origin.row.action) {
            if !root.publish_dashboard_dialog_label(
                issued_query,
                label,
                origin.revision,
                window,
                cx,
            ) || !Arc::ptr_eq(&origin.source, &root.dashboard_source)
                || !origin.layout_current()
                || !matches!(origin.activation(root), Some(PinActivation::Dialog(route)) if route == self)
            {
                return;
            }
        }
        self.dispatch(root, window, cx);
    }

    // The owning card must validate its painted row and any label publication first.
    pub(in crate::gpui_frontend::dashboard) fn dispatch(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        let epoch = root.search_command_epoch;
        match self {
            Self::Settings => root.open_settings_from_result(epoch, window, cx),
            Self::Help => root.open_command_help(window, cx, CommandHelpOpenOrigin::Search, None),
            Self::Activity => root.open_activity(window.focused(cx), window, cx),
            Self::Markdown => root.open_markdown_studio(window, cx),
            Self::Diagram => root.open_diagram_studio(window, cx),
            Self::Regex => root.open_regex_tester(window, cx),
            Self::Table(profile) => {
                if let Err(error) = root.open_table_utility(profile, window, cx) {
                    root.launcher_search_error = Some(error);
                    cx.notify();
                }
            }
            Self::Json(intent) => root.open_json_utility(intent, window.focused(cx), window, cx),
            Self::Xml => root.open_xml_toolkit(window, cx),
            Self::Convert => root.open_convert_panel(window, cx),
            Self::DateStudio => root.open_date_studio(window, cx),
            Self::CalculationPad => root.open_calculation_pad(window, cx),
            Self::Qr => root.open_qr_generator(None, window, cx),
            Self::Password => root.open_password_generator(window, cx),
            Self::DataDialog | Self::DataHealth => root.open_data_health(window, cx),
            Self::Timer => root.open_timer(false, window, cx),
            Self::Alarm => root.open_timer(true, window, cx),
            Self::ImageCompare => root.open_image_compare(window, cx),
            Self::BlankDiff => root.open_diff_view(DiffOpenPayload { left: None, right: None }, window, cx),
            Self::MultiManager => root.open_multi_manager(window, cx),
            Self::MkMacro => root.open_mkmacro(window, cx),
            Self::HotFolder => root.open_hotfolder_view(window, cx),
            Self::FolderSize => root.open_folder_size(window, cx),
            Self::DuplicateFinder => root.open_duplicate_finder(window, cx),
            Self::BatchRename => root.open_batch_rename_view(window, cx),
            Self::SearchReplace => root.open_search_replace_view(window, cx),
            #[cfg(windows)]
            Self::FileOperations => root.open_file_operations_center_view(None, window, cx),
            #[cfg(windows)]
            Self::FileLock => root.open_file_lock(window, cx),
            #[cfg(windows)]
            Self::ZipExtractor => root.open_zip_extractor(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(wire: &str) -> Action {
        Action {
            label: "Pinned".into(),
            desc: "Test".into(),
            action: wire.into(),
            args: None,
        }
    }

    #[::core::prelude::v1::test]
    fn later_requests_reject_older_completions_even_with_identical_query_and_focus() {
        let request = |command, settings| Request { command, settings, query: String::new() };
        let first = request(8, 4);
        let second = request(9, 4);
        let arrival = [second, first];
        assert!(arrival[0].accepts(9, 4, ""));
        assert!(!arrival[1].accepts(9, 4, ""));
        assert!(!arrival[0].accepts(9, 5, ""));
        assert!(!arrival[0].accepts(9, 4, "changed"));
    }

    #[::core::prelude::v1::test]
    fn pinned_dialog_search_override_preserves_the_resolved_label_only_for_stock_routes() {
        for wire in ["settings:dialog", "help:show", "activity:open"] {
            let mut action = pin(wire);
            action.label = "  Café • saved label  ".into();
            let route = Route::classify(&action).unwrap();
            assert_eq!(route.search_label(&action), Some("  Café • saved label  "));
            let query = CommandOutcome::query(route.search_label(&action).unwrap().to_owned());
            assert_eq!(query_set_outcome_text(&query), Some(action.label.as_str()));
        }
        for wire in ["markdown:studio", "diagram:studio", "regex:open"] {
            let action = pin(wire);
            assert_eq!(
                Route::classify(&action).unwrap().search_label(&action),
                None
            );
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_editor_route_opens_only_the_stock_passive_dialog() {
        let opener = multi_launcher::plugins::mkmacro::open_action();
        assert_eq!(Route::classify(&opener), Some(Route::MkMacro));
        assert_eq!(Route::MkMacro.provider(), "mkmacro");
        assert_eq!(Route::MkMacro.search_label(&opener), Some(opener.label.as_str()));
        assert_eq!(
            query_set_outcome_text(&CommandOutcome::query(opener.label.clone())),
            Some(opener.label.as_str())
        );
        let enabled = HashSet::from(["mkmacro".to_owned()]);
        assert!(Route::MkMacro.permitted(Some(&enabled), None));
        assert!(!Route::MkMacro.permitted(Some(&HashSet::new()), None));
        let denied = HashMap::from([("mkmacro".to_owned(), Vec::new())]);
        assert!(!Route::MkMacro.permitted(Some(&enabled), Some(&denied)));
        let mut payload = opener.clone();
        payload.args = Some(String::new());
        assert_eq!(Route::classify(&payload), None);
        for wire in ["mkmacro:run:1", "mkmacro:record", "mkmacro:dialog ", "macro:dialog", "paste:open"] {
            assert_eq!(Route::classify(&pin(wire)), None);
        }
    }

    #[::core::prelude::v1::test]
    fn dialog_pins_allow_only_exact_payload_free_enabled_commands() {
        for (wire, route) in [
            ("settings:dialog", Route::Settings),
            ("help:show", Route::Help),
            ("activity:open", Route::Activity),
            ("markdown:studio", Route::Markdown),
            ("diagram:studio", Route::Diagram),
            ("regex:open", Route::Regex),
        ] {
            let mut action = pin(wire);
            assert_eq!(Route::classify(&action), Some(route));
            assert!(matches!(
                multi_launcher::commands::parse_action(&action),
                Ok(Command::Dialog(_))
            ));
            let enabled = HashSet::from([route.provider().to_owned()]);
            assert!(route.permitted(Some(&enabled), None));
            assert!(!route.permitted(Some(&HashSet::new()), None));
            let denied = HashMap::from([(route.provider().to_owned(), Vec::new())]);
            assert!(!route.permitted(Some(&enabled), Some(&denied)));
            action.args = Some(String::new());
            assert_eq!(Route::classify(&action), None);
        }
        for wire in [
            "settings:search",
            "help:show ",
            "regex:run",
            "launcher:hide",
            "query:help",
        ] {
            assert_eq!(Route::classify(&pin(wire)), None);
        }
    }

    #[::core::prelude::v1::test]
    fn shared_management_routes_admit_only_stock_dialog_openers() {
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (route, seed, publish_label) in [
            (Route::DataDialog, "data", true),
            (Route::DataHealth, "data health", true),
            (Route::Timer, "timer", true),
            (Route::Alarm, "alarm", true),
            (Route::ImageCompare, "imgdiff", true),
            (Route::BlankDiff, "diff", false),
            (Route::MultiManager, "mm", true),
            (Route::HotFolder, "hotfolder", false),
        ] {
            let plugin = providers.plugins().find(|p| p.name() == route.provider()).unwrap();
            let mut rows = plugin.search(seed).into_iter()
                .filter(|row| Route::classify(row) == Some(route));
            let mut row = rows.next().unwrap();
            assert!(rows.next().is_none());
            assert_eq!(route.search_label(&row), publish_label.then_some(row.label.as_str()));
            let enabled = HashSet::from([route.provider().to_owned()]);
            assert!(route.permitted(Some(&enabled), None));
            assert!(!route.permitted(Some(&HashSet::new()), None));
            let denied = HashMap::from([(route.provider().to_owned(), Vec::new())]);
            assert!(!route.permitted(Some(&enabled), Some(&denied)));
            row.args = Some(String::new());
            assert_eq!(Route::classify(&row), None);
        }
        for wire in ["data:backup", "data:folder", "timer:pause:1", "timer:start:5", "timer:cancel:1", "mm:save",
            "mm:reconnect", "mm:send-all-home", "hotfolder:pause", "hotfolder:resume",
            "imgdiff:open:sample", "diff:open:", "diff:open:e30"] {
            assert_eq!(Route::classify(&pin(wire)), None);
        }
        for (left, right) in [(Some("sample".into()), None), (None, Some(String::new()))] {
            let encoded = encode_payload(&DiffOpenPayload { left, right }).unwrap();
            assert_eq!(Route::classify(&pin(&format!("{OPEN_PREFIX}{encoded}"))), None);
        }
    }

    #[::core::prelude::v1::test]
    fn utility_dialog_pins_preserve_stock_profile_intent_and_favorite_label() {
        let providers =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (route, seed, publish_label) in [
            (Route::Table(TableUtilityProfile::Table), "table", true),
            (Route::Table(TableUtilityProfile::Csv), "csv", true),
            (Route::Json(JsonUtilityIntent::General), "json", false),
            (Route::Json(JsonUtilityIntent::Format), "json format", false),
            (Route::Json(JsonUtilityIntent::Minify), "json minify", false),
            (Route::Xml, "xml", false),
            (Route::Convert, "conv", true),
            (Route::DateStudio, "date studio", false),
            (Route::CalculationPad, "calc pad", false),
            (Route::Qr, "qr", false),
            (Route::Password, "password", true),
        ] {
            let plugin = providers
                .plugins()
                .find(|p| p.name() == route.provider())
                .unwrap();
            // The date provider's general projection is time-dependent. Only
            // its constant Studio opener is used as a fixture here.
            let action = if route == Route::DateStudio {
                plugin.search(seed)
            } else {
                providers.retained_projection(plugin, seed).unwrap()
            }
            .remove(0);
            assert_eq!(Route::classify(&action), Some(route));
            let lookup = ActionIdLookup::default();
            let mut favorites = vec![FavEntry {
                label: "Saved utility".into(),
                action: action.action,
                args: None,
            }];
            let config = PinnedCommandsConfig {
                action_ids: vec!["fav:Saved utility".into()],
                layout: PinnedLayout::List,
            };
            let row = project(&config, &lookup, &favorites).remove(0);
            assert_eq!(Route::resolve(&row, &lookup, &favorites, &[]), Some(route));
            assert_eq!(
                route.search_label(&row.action),
                publish_label.then_some("Saved utility")
            );
            let denied = HashMap::from([(route.provider().to_owned(), Vec::new())]);
            assert!(!route.permitted(None, Some(&denied)));
            assert!(!route.permitted(Some(&HashSet::new()), None));
            for payload in ["", "sample.csv"] {
                favorites[0].args = Some(payload.into());
                assert_eq!(Route::resolve(&row, &lookup, &favorites, &[]), None);
                let changed = project(&config, &lookup, &favorites).remove(0);
                assert!(Route::owns(&changed.action));
                assert_eq!(Route::classify(&changed.action), None);
            }
        }
        for wire in [
            "csv:open:sample.csv",
            "table:save",
            "json_utility:format:{}",
            "xml:open:input",
            "convert:panel ",
            "password:copy:16",
            "password:generator ",
            "qr:open:sample",
            "calc:pad:1+2",
            "date:studio:today",
        ] {
            assert_eq!(Route::classify(&pin(wire)), None);
        }
    }

    #[::core::prelude::v1::test]
    fn file_dialog_pins_bind_installed_openers_without_paths_or_operations() {
        let providers =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        for (route, seed, publish_label) in [
            (Route::FolderSize, "foldersize", true),
            (Route::DuplicateFinder, "dff", true),
            (Route::BatchRename, "rename", false),
            (Route::SearchReplace, "replace", true),
            #[cfg(windows)]
            (Route::FileOperations, "fileops", true),
            #[cfg(windows)]
            (Route::FileLock, "filelock", true),
            #[cfg(windows)]
            (Route::ZipExtractor, "zip", false),
        ] {
            let plugin = providers
                .plugins()
                .find(|p| p.name() == route.provider())
                .unwrap();
            let mut action = providers
                .retained_projection(plugin, seed)
                .unwrap()
                .remove(0);
            assert_eq!(Route::classify(&action), Some(route));
            assert_eq!(
                route.search_label(&action),
                publish_label.then_some(action.label.as_str())
            );
            let lookup = ActionIdLookup::new(Arc::new(vec![action.clone()]));
            let config = PinnedCommandsConfig {
                action_ids: vec![action.action.clone()],
                layout: PinnedLayout::List,
            };
            let row = project(&config, &lookup, &[]).remove(0);
            assert_eq!(
                Route::resolve(&row, &lookup, &[], &[action.clone()]),
                Some(route)
            );
            let denied = HashMap::from([(route.provider().to_owned(), Vec::new())]);
            assert!(!route.permitted(None, Some(&denied)));
            assert!(!route.permitted(Some(&HashSet::new()), None));
            action.label.push('!');
            assert_eq!(Route::resolve(&row, &lookup, &[], &[action.clone()]), None);
            for payload in ["", "sample.txt"] {
                action.args = Some(payload.into());
                assert!(Route::owns(&action));
                assert_eq!(Route::classify(&action), None);
            }
        }
        for wire in [
            "rename:apply",
            "replace:run",
            "zip:extract",
            "filelock:open:sample.txt",
        ] {
            assert_eq!(Route::classify(&pin(wire)), None);
        }
    }

    #[::core::prelude::v1::test]
    fn dialog_pins_reject_duplicate_ids_ambiguous_aliases_and_changed_rows() {
        let action = pin("help:show");
        let config = PinnedCommandsConfig {
            action_ids: vec!["help:show".into(), "fav:PINNED".into()],
            layout: PinnedLayout::List,
        };
        let saved = vec![action.clone()];
        let lookup = ActionIdLookup::new(Arc::new(saved.clone()));
        let favorites = vec![FavEntry {
            label: "Pinned".into(),
            action: action.action.clone(),
            args: None,
        }];
        let rows = project(&config, &lookup, &favorites);
        for row in &rows {
            assert_eq!(
                Route::resolve(row, &lookup, &favorites, &saved),
                Some(Route::Help)
            );
        }
        let duplicates = vec![action.clone(), action];
        assert_eq!(
            Route::resolve(&rows[0], &lookup, &favorites, &duplicates),
            None
        );
        let mut aliases = favorites.clone();
        aliases.push(FavEntry {
            label: "pinned".into(),
            ..favorites[0].clone()
        });
        assert_eq!(Route::resolve(&rows[1], &lookup, &aliases, &saved), None);
        let empty = ActionIdLookup::default();
        let legacy = project(&config, &empty, &favorites);
        assert_eq!(
            Route::resolve(&legacy[0], &empty, &favorites, &[]),
            Some(Route::Help)
        );
        assert_eq!(Route::resolve(&legacy[0], &empty, &aliases, &[]), None);
        let mut changed = rows[1].clone();
        changed.action.label.push('!');
        assert_eq!(Route::resolve(&changed, &lookup, &favorites, &saved), None);
    }
}
