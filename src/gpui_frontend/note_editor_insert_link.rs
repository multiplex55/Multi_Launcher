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
    .map_err(link_new_error)
}

fn link_new_error(error: anyhow::Error) -> String {
    // The inventory scan can fail before the writer adds its own context.
    // Keep validation, stale-owner and already contextualized errors intact.
    if error.chain().next().is_some_and(|cause| cause.is::<std::io::Error>()) {
        format!("Failed to create note while linking: {error:#}")
    } else {
        format!("{error:#}")
    }
}

#[cfg(test)]
mod tests {
    use super::link_new_error;

    #[test]
    fn note_link_new_error_context_is_added_once_only_for_raw_io() {
        let raw = || anyhow::Error::new(std::io::Error::other("blocked"));
        let context = "Failed to create note while linking";
        assert_eq!(link_new_error(raw()), format!("{context}: blocked"));
        assert_eq!(link_new_error(raw().context(context)), format!("{context}: blocked"));
        assert_eq!(link_new_error(anyhow::anyhow!("Name is required.")), "Name is required.");
    }
}
