use crate::actions::Action;
use crate::plugin::Plugin;

pub struct LoremPlugin;

const WORDS_PER_SENTENCE: usize = 12;
const SENTENCES_PER_PARAGRAPH: usize = 5;

/// Bound synchronous search generation before it allocates or loops over user input.
/// This permits long clipboard-ready passages while keeping Search work finite.
pub(crate) const MAX_GENERATED_WORDS: usize = 10_000;

fn checked_word_work(kind: &str, count: usize) -> Option<usize> {
    let words = match kind {
        "w" => count,
        "s" => count.checked_mul(WORDS_PER_SENTENCE)?,
        "p" => count
            .checked_mul(SENTENCES_PER_PARAGRAPH)?
            .checked_mul(WORDS_PER_SENTENCE)?,
        _ => return None,
    };
    (words <= MAX_GENERATED_WORDS).then_some(words)
}

fn gen_sentences(n: usize) -> String {
    let mut sentences = Vec::new();
    for _ in 0..n {
        sentences.push(lipsum::lipsum_words(WORDS_PER_SENTENCE));
    }
    sentences.join(" ")
}

fn gen_paragraphs(n: usize) -> String {
    let mut paras = Vec::new();
    for _ in 0..n {
        paras.push(gen_sentences(SENTENCES_PER_PARAGRAPH));
    }
    paras.join("\n\n")
}

impl Plugin for LoremPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        const PREFIX: &str = "lorem ";
        if let Some(rest) = crate::common::strip_prefix_ci(query.trim_start(), PREFIX) {
            let mut parts = rest.split_whitespace();
            if let (Some(kind), Some(num)) = (parts.next(), parts.next()) {
                if parts.next().is_some() {
                    return Vec::new();
                }
                if let Ok(n) = num.parse::<usize>() {
                    if checked_word_work(kind, n).is_none() {
                        return Vec::new();
                    }
                    let text = match kind {
                        "w" => lipsum::lipsum_words(n),
                        "s" => gen_sentences(n),
                        "p" => gen_paragraphs(n),
                        _ => return Vec::new(),
                    };
                    return vec![Action {
                        label: text.clone(),
                        desc: "Lorem".into(),
                        action: format!("clipboard:{text}"),
                        args: None,
                    }];
                }
            }
        }
        Vec::new()
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Generate lorem ipsum text (prefix: `lorem`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "lorem w <n>".into(),
                desc: "Lorem words".into(),
                action: "query:lorem w ".into(),
                args: None,
            },
            Action {
                label: "lorem s <n>".into(),
                desc: "Lorem sentences".into(),
                action: "query:lorem s ".into(),
                args: None,
            },
            Action {
                label: "lorem p <n>".into(),
                desc: "Lorem paragraphs".into(),
                action: "query:lorem p ".into(),
                args: None,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::{checked_word_work, LoremPlugin, MAX_GENERATED_WORDS};
    use crate::plugin::Plugin;

    #[test]
    fn word_budget_accepts_the_largest_complete_work_for_each_mode() {
        assert_eq!(
            checked_word_work("w", MAX_GENERATED_WORDS),
            Some(MAX_GENERATED_WORDS)
        );
        assert_eq!(
            checked_word_work("s", MAX_GENERATED_WORDS / 12),
            Some((MAX_GENERATED_WORDS / 12) * 12)
        );
        assert_eq!(
            checked_word_work("p", MAX_GENERATED_WORDS / (12 * 5)),
            Some((MAX_GENERATED_WORDS / (12 * 5)) * 12 * 5)
        );
    }

    #[test]
    fn word_budget_rejects_one_over_and_checked_multiplication_overflow() {
        assert_eq!(checked_word_work("w", MAX_GENERATED_WORDS + 1), None);
        assert_eq!(
            checked_word_work("s", MAX_GENERATED_WORDS / 12 + 1),
            None
        );
        assert_eq!(
            checked_word_work("p", MAX_GENERATED_WORDS / (12 * 5) + 1),
            None
        );
        assert_eq!(checked_word_work("s", usize::MAX), None);
        assert_eq!(checked_word_work("p", usize::MAX), None);
        assert_eq!(checked_word_work("w", usize::MAX), None);
        assert_eq!(checked_word_work("unknown", 1), None);
    }

    #[test]
    fn oversized_and_malformed_search_queries_publish_no_result() {
        let plugin = LoremPlugin;
        for query in [
            format!("lorem w {}", MAX_GENERATED_WORDS + 1),
            format!("lorem s {}", MAX_GENERATED_WORDS / 12 + 1),
            format!("lorem p {}", MAX_GENERATED_WORDS / (12 * 5) + 1),
            format!("lorem s {}", usize::MAX),
        ] {
            assert!(plugin.search(&query).is_empty(), "{query}");
        }
        for query in ["lorem w", "lorem x 1", "lorem w 1 extra"] {
            assert!(plugin.search(query).is_empty(), "{query}");
        }
    }
}
