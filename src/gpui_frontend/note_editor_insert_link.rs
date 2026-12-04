use super::{PreparedMarkdownEdit, note};
use std::ops::Range;

pub(super) fn prepare_new_note_link(
    source: &str,
    range: Range<usize>,
    source_slug: &str,
    name: &str,
    is_current: impl Fn() -> bool,
) -> Result<Option<PreparedMarkdownEdit>, String> {
    note::resolve_or_create_named_note_link_if(name, source_slug, is_current, |target| {
        PreparedMarkdownEdit::prepare(source, range.clone(), format!("[[{target}]]"))
            .map_err(|error| anyhow::anyhow!("{error}"))
    })
    .map_err(|error| format!("{error:#}"))
}
