use std::sync::LazyLock;

use regex::Regex;

use super::{dictionary, QueryExpansion};

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}\p{M}]+").unwrap());
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{M}+").unwrap());

static PHRASES: LazyLock<Vec<(Vec<String>, &'static QueryExpansion)>> = LazyLock::new(|| {
    let mut phrases: Vec<_> = dictionary()
        .query_expansions
        .iter()
        .flat_map(|rule| {
            rule.phrases.iter().map(move |phrase| {
                (
                    tokens(phrase)
                        .iter()
                        .map(|word| lookup_word(word))
                        .collect::<Vec<_>>(),
                    rule,
                )
            })
        })
        .collect();
    phrases.sort_by_key(|(words, _)| std::cmp::Reverse(words.len()));
    phrases
});

pub(crate) struct QueryGroup {
    pub expansion: Option<&'static QueryExpansion>,
    pub fts: String,
}

pub(crate) fn parse_bilingual_query(text: &str) -> Vec<QueryGroup> {
    let lower = text.to_lowercase();
    let matches: Vec<_> = TOKEN.find_iter(&lower).collect();
    let words: Vec<_> = matches.iter().map(|m| m.as_str()).collect();
    let lookup: Vec<_> = words.iter().map(|word| lookup_word(word)).collect();
    let mut groups = Vec::new();
    let mut start = 0;
    while start < words.len() {
        let tail = &words[start..];
        let phrase = PHRASES
            .iter()
            .find(|(phrase, _)| lookup[start..].starts_with(phrase));
        // A joined spelling can identify a concept, but isn't another required FTS term.
        let joined = if phrase.is_none_or(|(phrase, _)| phrase.len() == 1) {
            joined_hyphenated(&lower, &matches[start..])
        } else {
            None
        };
        let concept = joined.or_else(|| phrase.map(|(words, rule)| (words.len(), *rule)));
        let (len, group) = match concept {
            Some((len, rule)) => {
                let mut alternatives: Vec<_> = rule
                    .synonyms
                    .iter()
                    .map(|s| quote(&tokens(s).join(" ")))
                    .collect();
                let original = quote(&tail[..len].join(" "));
                if !alternatives.contains(&original) {
                    alternatives.push(original);
                }
                (
                    len,
                    QueryGroup {
                        expansion: Some(rule),
                        fts: format!("({})", alternatives.join(" OR ")),
                    },
                )
            }
            None => (
                1,
                QueryGroup {
                    expansion: None,
                    fts: format!("{}*", quote(tail[0])),
                },
            ),
        };
        groups.push(group);
        start += len;
    }
    groups
}

fn joined_hyphenated(
    text: &str,
    matches: &[regex::Match<'_>],
) -> Option<(usize, &'static QueryExpansion)> {
    let mut joined = lookup_word(matches[0].as_str());
    let mut found = None;
    for (i, pair) in matches.windows(2).enumerate() {
        if !text[pair[0].end()..pair[1].start()]
            .chars()
            .all(|c| matches!(c, '-' | '‐' | '‑' | '–' | '—'))
        {
            break;
        }
        joined.push_str(&lookup_word(pair[1].as_str()));
        if let Some((_, rule)) = PHRASES
            .iter()
            .find(|(words, _)| words.as_slice() == [joined.as_str()])
        {
            found = Some((i + 2, *rule));
        }
    }
    found
}

// FTS5 handles accents when matching indexed text. Fold Italian accents separately for dictionary lookup.
fn lookup_word(word: &str) -> String {
    MARK.replace_all(word, "")
        .chars()
        .map(|c| match c {
            'à' => 'a',
            'è' | 'é' => 'e',
            'ì' => 'i',
            'ò' => 'o',
            'ù' => 'u',
            _ => c,
        })
        .collect()
}

fn tokens(text: &str) -> Vec<String> {
    TOKEN
        .find_iter(text)
        .map(|m| m.as_str().to_lowercase())
        .collect()
}

fn quote(words: &str) -> String {
    format!("\"{words}\"")
}
