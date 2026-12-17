//! Source transformations used by the Note Editor alias controls.

use std::collections::HashSet;

fn alias_metadata_line(alias: &str) -> String {
    format!("Alias: {}", alias.trim())
}

fn alias_metadata_key(alias: &str) -> String {
    alias.trim().to_lowercase()
}

fn aliases_metadata_line(aliases: &[String]) -> String {
    if aliases.len() == 1 {
        alias_metadata_line(&aliases[0])
    } else {
        format!("Aliases: {}", aliases.join(", "))
    }
}

fn alias_metadata_indexes_and_values(lines: &[&str]) -> (Vec<usize>, Vec<String>) {
    let mut indexes = Vec::new();
    let mut aliases = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if let Some(alias) = trimmed.strip_prefix("Alias:") {
            indexes.push(idx);
            let alias = alias.trim();
            let key = alias_metadata_key(alias);
            if !alias.is_empty()
                && !aliases
                    .iter()
                    .any(|a: &String| alias_metadata_key(a) == key)
            {
                aliases.push(alias.to_string());
            }
        } else if let Some(alias_list) = trimmed.strip_prefix("Aliases:") {
            indexes.push(idx);
            for alias in alias_list
                .split(',')
                .map(str::trim)
                .filter(|a| !a.is_empty())
            {
                let key = alias_metadata_key(alias);
                if !aliases
                    .iter()
                    .any(|a: &String| alias_metadata_key(a) == key)
                {
                    aliases.push(alias.to_string());
                }
            }
        }
    }
    (indexes, aliases)
}

pub fn add_alias_metadata(content: &str, alias: &str) -> String {
    let alias = alias.trim();
    if alias.is_empty() {
        return content.to_string();
    }
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let line_refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (indexes, mut aliases) = alias_metadata_indexes_and_values(&line_refs);
    let key = alias_metadata_key(alias);
    if aliases.iter().any(|a| alias_metadata_key(a) == key) {
        return content.to_string();
    }
    aliases.push(alias.to_string());
    if let Some(first_idx) = indexes.first().copied() {
        lines[first_idx] = aliases_metadata_line(&aliases);
        let index_set: HashSet<usize> = indexes.into_iter().skip(1).collect();
        lines = lines
            .into_iter()
            .enumerate()
            .filter_map(|(idx, line)| (!index_set.contains(&idx)).then_some(line))
            .collect();
    } else {
        let insert_at = usize::from(lines.first().is_some_and(|line| line.starts_with("# ")));
        lines.insert(insert_at, alias_metadata_line(alias));
    }
    let mut out = lines.join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub fn remove_alias_metadata(content: &str, alias: &str) -> String {
    let alias = alias.trim();
    if alias.is_empty() {
        return content.to_string();
    }
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let line_refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (indexes, aliases) = alias_metadata_indexes_and_values(&line_refs);
    let remove_key = alias_metadata_key(alias);
    let aliases: Vec<String> = aliases
        .into_iter()
        .filter(|a| alias_metadata_key(a) != remove_key)
        .collect();
    if indexes.is_empty() {
        return content.to_string();
    }
    let index_set: HashSet<usize> = indexes.iter().copied().skip(1).collect();
    if let Some(first_idx) = indexes.first().copied() {
        if aliases.is_empty() {
            lines = lines
                .into_iter()
                .enumerate()
                .filter_map(|(idx, line)| (!indexes.contains(&idx)).then_some(line))
                .collect();
        } else {
            lines[first_idx] = aliases_metadata_line(&aliases);
            lines = lines
                .into_iter()
                .enumerate()
                .filter_map(|(idx, line)| (!index_set.contains(&idx)).then_some(line))
                .collect();
        }
    }
    let mut out = lines.join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub fn rename_alias_metadata(content: &str, old_alias: &str, new_alias: &str) -> String {
    let new_alias = new_alias.trim();
    if new_alias.is_empty() {
        remove_alias_metadata(content, old_alias)
    } else {
        add_alias_metadata(&remove_alias_metadata(content, old_alias), new_alias)
    }
}
