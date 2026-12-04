use std::ops::Range;

use multi_launcher::notes_markdown::{
    MarkdownBlockSnippet, MarkdownInlineFormat, PreparedMarkdownEdit, prepare_block_snippet,
    prepare_inline_format,
    tables::{
        ParsedMarkdownTable, TableEditError, parse_markdown_tables, prepare_insert_column,
        prepare_insert_row, prepare_insert_table, prepare_remove_column, prepare_remove_row,
        prepare_set_cell, table_at_byte,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Bold,
    Italic,
    Strike,
    InlineCode,
    Link,
    Image,
    Heading(u8),
    Quote,
    Bullet,
    Task,
    CodeFence,
    WikiLink,
    TwoColumnTable,
    Table(TableAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TableAction {
    InsertRowBelow,
    InsertColumn,
    RemoveLastRow,
    RemoveLastColumn,
    SetFirstCell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TableContext {
    pub rows: usize,
    pub columns: usize,
}

pub(super) type TableIndex = Vec<(Range<usize>, TableContext)>;

pub(super) fn table_index(source: &str) -> TableIndex {
    parse_markdown_tables(source)
        .unwrap_or_default()
        .into_iter()
        .map(|table| {
            (
                table.byte_range(),
                TableContext {
                    rows: table.rows().len(),
                    columns: table.alignments().len(),
                },
            )
        })
        .collect()
}

pub(super) fn table_context_at(index: &TableIndex, byte_index: usize) -> Option<TableContext> {
    index
        .iter()
        .find(|(range, _)| byte_index >= range.start && byte_index <= range.end)
        .map(|(_, context)| *context)
}

impl TableContext {
    pub fn at_selection(source: &str, selection: &Range<usize>) -> Option<Self> {
        let table = table_at_byte(source, selection.start).ok()??;
        Some(Self {
            rows: table.rows().len(),
            columns: table.alignments().len(),
        })
    }

    pub fn has_insert_row(self) -> bool {
        self.rows > 0
    }

    pub fn has_remove_row(self) -> bool {
        self.rows > 1
    }

    pub fn has_insert_column(self) -> bool {
        self.columns > 0
    }

    pub fn has_remove_column(self) -> bool {
        self.columns > 1
    }

    pub fn has_first_cell(self) -> bool {
        self.rows > 0 && self.columns > 0
    }
}

pub(super) fn prepare(
    source: &str,
    selection: Range<usize>,
    action: Action,
) -> Result<PreparedMarkdownEdit, String> {
    let result = match action {
        Action::Bold => prepare_inline_format(source, selection, MarkdownInlineFormat::Strong)
            .map_err(|error| error.to_string()),
        Action::Italic => prepare_inline_format(source, selection, MarkdownInlineFormat::Emphasis)
            .map_err(|error| error.to_string()),
        Action::Strike => prepare_inline_format(source, selection, MarkdownInlineFormat::Strike)
            .map_err(|error| error.to_string()),
        Action::InlineCode => prepare_inline_format(source, selection, MarkdownInlineFormat::Code)
            .map_err(|error| error.to_string()),
        Action::Link => prepare_inline_format(
            source,
            selection,
            MarkdownInlineFormat::Link {
                destination: "https://".into(),
            },
        )
        .map_err(|error| error.to_string()),
        Action::Image => prepare_inline_format(
            source,
            selection,
            MarkdownInlineFormat::Image {
                destination: "images/".into(),
            },
        )
        .map_err(|error| error.to_string()),
        Action::Heading(level) => {
            prepare_block_snippet(source, selection, MarkdownBlockSnippet::Heading { level })
                .map_err(|error| error.to_string())
        }
        Action::Quote => prepare_block_snippet(source, selection, MarkdownBlockSnippet::Quote)
            .map_err(|error| error.to_string()),
        Action::Bullet => prepare_block_snippet(source, selection, MarkdownBlockSnippet::Bullet)
            .map_err(|error| error.to_string()),
        Action::Task => prepare_block_snippet(
            source,
            selection,
            MarkdownBlockSnippet::Task { checked: false },
        )
        .map_err(|error| error.to_string()),
        Action::CodeFence => prepare_block_snippet(
            source,
            selection,
            MarkdownBlockSnippet::CodeFence {
                language: String::new(),
            },
        )
        .map_err(|error| error.to_string()),
        Action::WikiLink => {
            prepare_block_snippet(source, selection, MarkdownBlockSnippet::WikiLink)
                .map_err(|error| error.to_string())
        }
        Action::TwoColumnTable => prepare_insert_table(
            source,
            selection.start,
            &["Column 1".into(), "Column 2".into()],
        )
        .map_err(|error| error.to_string()),
        Action::Table(action) => {
            prepare_table(source, &selection, action).map_err(|error| error.to_string())
        }
    };
    result
}

fn prepare_table(
    source: &str,
    selection: &Range<usize>,
    action: TableAction,
) -> Result<PreparedMarkdownEdit, TableEditError> {
    let table = table_at_byte(source, selection.start)?.ok_or(TableEditError::NotFound)?;
    prepare_table_in(source, &table, action)
}

fn prepare_table_in(
    source: &str,
    table: &ParsedMarkdownTable,
    action: TableAction,
) -> Result<PreparedMarkdownEdit, TableEditError> {
    let rows = table.rows().len();
    let columns = table.alignments().len();
    match action {
        TableAction::InsertRowBelow if rows > 0 => {
            prepare_insert_row(source, table, rows - 1, &vec![String::new(); columns])
        }
        TableAction::InsertRowBelow => Err(TableEditError::InvalidRow),
        TableAction::InsertColumn if columns > 0 => {
            prepare_insert_column(source, table, columns, "Column")
        }
        TableAction::InsertColumn => Err(TableEditError::InvalidColumn),
        TableAction::RemoveLastRow if rows > 1 => prepare_remove_row(source, table, rows - 1),
        TableAction::RemoveLastRow => Err(TableEditError::InvalidRow),
        TableAction::RemoveLastColumn if columns > 1 => {
            prepare_remove_column(source, table, columns - 1)
        }
        TableAction::RemoveLastColumn => Err(TableEditError::InvalidColumn),
        TableAction::SetFirstCell if rows > 0 && columns > 0 => {
            prepare_set_cell(source, table, 0, 0, "Cell")
        }
        TableAction::SetFirstCell if rows == 0 => Err(TableEditError::InvalidRow),
        TableAction::SetFirstCell => Err(TableEditError::InvalidColumn),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::notes_markdown::tables::parse_markdown_tables;

    #[test]
    fn formatting_uses_utf8_byte_selection_and_stock_inline_defaults() {
        let source = "λ 🐈 notes";
        let start = source.find('🐈').unwrap();
        let selection = start..source.len();
        let edit = prepare(source, selection.clone(), Action::Bold).unwrap();
        let applied = edit.apply(source).unwrap();

        assert_eq!(applied.source, "λ **🐈 notes**");
        assert_eq!(applied.selection, start..applied.source.len());
        assert!(source.is_char_boundary(selection.start));
        assert!(source.is_char_boundary(selection.end));

        let link = prepare(source, selection.clone(), Action::Link)
            .unwrap()
            .apply(source)
            .unwrap();
        assert_eq!(link.source, "λ [🐈 notes](<https://>)");
        let image = prepare(source, selection, Action::Image)
            .unwrap()
            .apply(source)
            .unwrap();
        assert_eq!(image.source, "λ ![🐈 notes](<images/>)");
    }

    #[test]
    fn table_actions_match_stock_last_row_last_column_and_first_cell_targets() {
        let source = "| Name | Value |\n| --- | --- |\n| first | one |\n| last | two |\n";
        let selection = source.find("first").unwrap()..source.find("first").unwrap();
        let table = parse_markdown_tables(source).unwrap().remove(0);
        let context = TableContext {
            rows: table.rows().len(),
            columns: table.alignments().len(),
        };
        assert_eq!(
            context,
            TableContext {
                rows: 3,
                columns: 2
            }
        );
        assert!(context.has_remove_row());
        assert!(context.has_remove_column());

        let appended = prepare_table_in(source, &table, TableAction::InsertRowBelow)
            .unwrap()
            .apply(source)
            .unwrap();
        let appended_table = parse_markdown_tables(&appended.source).unwrap().remove(0);
        assert_eq!(appended_table.rows().len(), 4);
        assert!(source[appended_table.rows()[2].byte_range()].contains("last"));
        assert!(
            appended.source[appended_table.rows()[3].byte_range()]
                .trim()
                .starts_with('|')
        );

        let widened = prepare_table_in(source, &table, TableAction::InsertColumn)
            .unwrap()
            .apply(source)
            .unwrap();
        let widened_table = parse_markdown_tables(&widened.source).unwrap().remove(0);
        assert_eq!(widened_table.alignments().len(), 3);
        let last_header = widened_table.rows()[0].cell_ranges()[2].clone();
        assert_eq!(widened.source[last_header].trim(), "Column");

        let set_first = prepare_table_in(source, &table, TableAction::SetFirstCell)
            .unwrap()
            .apply(source)
            .unwrap();
        let set_table = parse_markdown_tables(&set_first.source).unwrap().remove(0);
        let first_header = set_table.rows()[0].cell_ranges()[0].clone();
        assert_eq!(set_first.source[first_header].trim(), "Cell");

        let header_only = "| Name | Value |\n| --- | --- |\n";
        let header_table = parse_markdown_tables(header_only).unwrap().remove(0);
        let header_context = TableContext {
            rows: header_table.rows().len(),
            columns: header_table.alignments().len(),
        };
        assert_eq!(
            header_context,
            TableContext {
                rows: 1,
                columns: 2
            }
        );
        assert!(header_context.has_insert_row());
        assert!(!header_context.has_remove_row());
        let after_header =
            prepare_table_in(header_only, &header_table, TableAction::InsertRowBelow)
                .unwrap()
                .apply(header_only)
                .unwrap();
        assert_eq!(
            parse_markdown_tables(&after_header.source).unwrap()[0]
                .rows()
                .len(),
            2
        );
        let header_cell = prepare_table_in(header_only, &header_table, TableAction::SetFirstCell)
            .unwrap()
            .apply(header_only)
            .unwrap();
        let first = parse_markdown_tables(&header_cell.source)
            .unwrap()
            .remove(0);
        assert_eq!(
            header_cell.source[first.rows()[0].cell_ranges()[0].clone()].trim(),
            "Cell"
        );
        assert!(prepare_table_in(header_only, &header_table, TableAction::RemoveLastRow).is_err());

        assert!(prepare_table(source, &selection, TableAction::RemoveLastRow).is_ok());
        assert!(prepare_table(source, &selection, TableAction::RemoveLastColumn).is_ok());
    }
}
