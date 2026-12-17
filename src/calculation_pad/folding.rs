//! Authoritative Calculation Pad fold discovery for the stock and GPUI editors.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldRegion {
    pub header: usize,
    pub hidden: Range<usize>,
}

/// Find physical loop and explicit comment-region bodies without changing the source.
pub fn fold_regions(source: &str) -> Vec<FoldRegion> {
    let analysis = crate::calculation_pad::SourceAnalysis::new(source);
    let mut lines = Vec::new();
    let mut offset = 0;
    for raw in source.split_inclusive('\n') {
        let content = raw
            .strip_suffix('\n')
            .unwrap_or(raw)
            .strip_suffix('\r')
            .unwrap_or(raw.strip_suffix('\n').unwrap_or(raw));
        lines.push((offset, offset + raw.len(), content));
        offset += raw.len();
    }
    if source.is_empty() || source.ends_with('\n') {
        lines.push((offset, offset, ""));
    }
    let mut regions = Vec::new();
    let mut stack = Vec::new();
    for (index, &(start, end, text)) in lines.iter().enumerate() {
        let trimmed = text.trim();
        if trimmed == "# region" || trimmed.starts_with("# region ") {
            stack.push((index, end));
        } else if trimmed == "# endregion"
            && let Some((header, hidden_start)) = stack.pop()
            && hidden_start < end
        {
            regions.push(FoldRegion {
                header,
                hidden: hidden_start..end,
            });
        }
        let Some(row) = analysis.rows.get(index) else { continue; };
        if row.owner.is_some() { continue; }
        let statement_end = analysis.rows.iter().enumerate().skip(index + 1)
            .take_while(|(_, next)| next.owner == Some(index))
            .map(|(index, _)| index)
            .last().unwrap_or(index);
        if crate::calculation_pad::editor_loop_header(&row.text) {
            let indent = text.len() - text.trim_start().len();
            let mut body_end = lines[statement_end].1;
            let mut has_body = false;
            for (body_index, &(line_start, line_end, line)) in lines.iter().enumerate().skip(statement_end + 1) {
                if analysis.rows.get(body_index).is_some_and(|row| row.owner.is_some()) {
                    body_end = line_end;
                    continue;
                }
                let content = line.trim();
                if content.is_empty() || content.starts_with('#') || content.starts_with("//") {
                    body_end = line_end;
                    continue;
                }
                let next_indent = line.len() - line.trim_start().len();
                if next_indent <= indent {
                    body_end = line_start;
                    break;
                }
                has_body = true;
                body_end = line_end;
            }
            if has_body && end < body_end {
                regions.push(FoldRegion {
                    header: index,
                    hidden: end..body_end,
                });
            }
        } else if statement_end > index && end < lines[statement_end].1 {
            regions.push(FoldRegion { header: index, hidden: end..lines[statement_end].1 });
        }
        let _ = start;
    }
    regions.sort_by_key(|region| (region.header, region.hidden.end));
    regions
}
