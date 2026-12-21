//! Receipts for the stock Layout actions admitted by the Layout search owner.
use multi_launcher::{
    actions::{Action, layout::{layout_command_checked, show_layout_checked}, tempfiles::CreateAndOpenOutcome},
    commands::{CommandBus, CommandOutcome, HistoryPolicy, LauncherRunPreferences, LayoutCommand, ActivationSource},
    plugins::layout::{LayoutCommandReceipt, LayoutOperation, LayoutPreviewReceipt, LayoutPreviewRow},
};
use super::{Command, parse_action};

#[derive(Clone)]
pub(super) enum Receipt {
    Preview(LayoutPreviewReceipt),
    Command(LayoutCommandReceipt),
}

pub(super) enum Outcome {
    Preview(CreateAndOpenOutcome),
    Command(CommandOutcome),
}

impl Receipt {
    pub(super) fn from_row(row: &LayoutPreviewRow, query: &str) -> Option<Self> {
        match (&row.receipt, &row.command, parse_action(&row.action).ok()?) {
            (Some(receipt), None, Command::Layout(LayoutCommand::Show { .. }))
                if receipt.matches(query, &row.action) => Some(Self::Preview(receipt.clone())),
            (None, Some(receipt), Command::Layout(command))
                if receipt.matches(query, &row.action) && matches!(
                    (receipt.operation(), &command),
                    (LayoutOperation::Save, LayoutCommand::Save { .. }) |
                    (LayoutOperation::Load, LayoutCommand::Load { .. }) |
                    (LayoutOperation::Remove, LayoutCommand::Remove { .. }) |
                    (LayoutOperation::Edit, LayoutCommand::Edit)
                ) => Some(Self::Command(receipt.clone())),
            _ => None,
        }
    }

    pub(super) fn matches(&self, query: &str, action: &Action) -> bool {
        match self {
            Self::Preview(receipt) => receipt.matches(query, action),
            Self::Command(receipt) => receipt.matches(query, action),
        }
    }

    pub(super) fn removes_layout(&self) -> bool {
        matches!(self, Self::Command(receipt) if receipt.operation() == LayoutOperation::Remove)
    }

    pub(super) fn execute(&self, current: impl Fn() -> bool, claim: impl Fn() -> bool,
        query: &str, effective: &str, action: &Action, source: ActivationSource, preferences: LauncherRunPreferences,
        history_limit: usize) -> anyhow::Result<Outcome> {
        match self {
            Self::Preview(receipt) => show_layout_checked(receipt, current, claim).map(Outcome::Preview),
            Self::Command(receipt) => {
                anyhow::ensure!(receipt.matches(effective, action)
                    && matches!(source, ActivationSource::Click | ActivationSource::Enter),
                    "Invalid checked Layout Search action");
                let result = layout_command_checked(receipt, current, claim);
                let outcome = CommandBus.complete_checked_layout_search_action(receipt, effective, action, source, preferences, result)
                    .map_err(|error| anyhow::anyhow!("{error:?}"))?;
                if outcome.history == HistoryPolicy::Record {
                    if let Err(error) = multi_launcher::history::append_history(multi_launcher::history::HistoryEntry {
                        query: query.to_owned(), query_lc: String::new(), action: action.clone(),
                        source: Some(source.label().to_owned()), timestamp: 0,
                    }, history_limit) { tracing::warn!(%error, "Could not record Layout history"); }
                    if let Err(error) = multi_launcher::usage::record_usage(multi_launcher::usage::USAGE_FILE, &action.action) {
                        tracing::warn!(%error, "Could not record Layout usage");
                    }
                }
                Ok(Outcome::Command(outcome))
            }
        }
    }
}
