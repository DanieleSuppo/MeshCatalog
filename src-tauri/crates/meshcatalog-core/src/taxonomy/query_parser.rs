use std::{ops::Range, sync::LazyLock};

use crate::contracts::FacetKey;

use super::{
    dictionary, leading_release, lexemes, QueryExpansion, SubjectRule, TagRule,
    SEARCH_RESERVED_PREFIX,
};

#[derive(Clone, Copy)]
enum Concept {
    Subject(&'static SubjectRule),
    Attribute(&'static QueryExpansion),
    Tag(FacetKey, &'static TagRule),
    Creator(&'static str),
}

static PHRASES: LazyLock<Vec<(Vec<String>, Concept)>> = LazyLock::new(|| {
    let dictionary = dictionary();
    let mut phrases: Vec<_> = dictionary
        .tags(FacetKey::Creator)
        .iter()
        .flat_map(|rule| {
            rule.aliases
                .iter()
                .map(|alias| (alias, Concept::Creator(&rule.slug)))
        })
        .chain(dictionary.subjects.iter().flat_map(|rule| {
            rule.equivalents
                .iter()
                .map(|word| (word, Concept::Subject(rule)))
        }))
        .chain(dictionary.query_expansions.iter().flat_map(|rule| {
            rule.phrases
                .iter()
                .map(|phrase| (phrase, Concept::Attribute(rule)))
        }))
        .chain(
            dictionary
                .vocabulary()
                .filter(|(facet, _)| matches!(facet, FacetKey::Theme | FacetKey::SupportState))
                .flat_map(|(facet, tag)| {
                    [&tag.slug, &tag.label_it, &tag.label_en]
                        .into_iter()
                        .map(move |label| (label, Concept::Tag(facet, tag)))
                }),
        )
        .map(|(phrase, concept)| (words(phrase), concept))
        .collect();
    phrases.sort_by_key(|(words, _)| std::cmp::Reverse(words.len()));
    phrases
});

#[derive(Clone)]
pub(crate) enum QueryGroup {
    Text {
        fts: String,
        theme: Option<&'static str>,
    },
    Attribute {
        facet: FacetKey,
        slug: &'static str,
        fts: String,
        literal: String,
    },
    Creator(&'static str),
    Theme(&'static str),
    Extension(String),
}

impl QueryGroup {
    pub(crate) fn theme(&self) -> Option<&'static str> {
        match self {
            Self::Text { theme, .. } => *theme,
            _ => None,
        }
    }
}

pub(crate) fn parse_bilingual_query(text: &str) -> Vec<QueryGroup> {
    let terms = lexemes(text);
    if let [term] = terms.as_slice() {
        if text.trim() == format!(".{}", &text[term.span.clone()])
            && !term.unit.starts_with(SEARCH_RESERVED_PREFIX)
        {
            return vec![QueryGroup::Extension(format!("{}*", quote(&term.unit)))];
        }
    }
    let tokens: Vec<_> = terms
        .iter()
        .flat_map(|term| {
            let mut tokens = Vec::new();
            if term.unit.chars().any(char::is_numeric) {
                let parts = term.parts.as_slice();
                // A subject and its attached scale are independent concepts; keep codes intact.
                if let [name @ .., number, mm] = parts {
                    if !name.is_empty() && mm == "mm" && digits(number) {
                        tokens.extend(name.iter().map(|part| Token::new(part, &term.span)));
                        tokens.push(Token {
                            word: format!("{number}mm"),
                            span: &term.span,
                            exact: Some(quote(&format!("{number} mm"))),
                        });
                        return tokens;
                    }
                }
                tokens.push(Token {
                    word: term.unit.clone(),
                    span: &term.span,
                    exact: Some(quote(&parts.join(" "))),
                });
            } else {
                tokens.extend(term.parts.iter().map(|part| Token::new(part, &term.span)));
            }
            tokens
        })
        .collect();
    let mut groups = Vec::new();
    let mut tail = tokens.as_slice();
    while let Some(token) = tail.first() {
        let next = tail.get(1);
        let (len, group) = if token.word.starts_with(SEARCH_RESERVED_PREFIX) {
            (
                1,
                QueryGroup::Text {
                    fts: quote(&format!("{SEARCH_RESERVED_PREFIX}unmatchable")),
                    theme: None,
                },
            )
        } else if let Some(next) = next.filter(|next| {
            token.exact.is_none()
                && digits(&next.word)
                && code_gap(text, token, next)
                && !matches!(find_concept(text, tail), Some((1, Concept::Creator(_)))
                    if leading_release(&text[next.span.start..]).is_some())
                && !tail.get(2).is_some_and(|t| t.word == "mm")
        }) {
            // OPR-12 is a code, not an author plus a loose number.
            (
                2,
                exact_unit(
                    &format!("{}{}", token.word, next.word),
                    &quote(&format!("{} {}", token.word, next.word)),
                ),
            )
        } else if let Some(next) = next.filter(|next| digits(&token.word) && next.word == "mm") {
            (
                2,
                exact_unit(
                    &format!("{}mm", token.word),
                    &quote(&format!("{} {}", token.word, next.word)),
                ),
            )
        } else if let Some(exact) = &token.exact {
            (1, exact_unit(&token.word, exact))
        } else if let Some((len, concept)) = find_concept(text, tail) {
            let original = tail[..len]
                .iter()
                .map(|t| t.word.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let group = match concept {
                Concept::Subject(rule) => QueryGroup::Text {
                    fts: alternatives(rule.equivalents.iter().map(|word| quote(word))),
                    theme: Some(&rule.theme),
                },
                Concept::Creator(slug) => QueryGroup::Creator(slug),
                Concept::Attribute(rule) => QueryGroup::Attribute {
                    facet: rule.facet,
                    slug: &rule.slug,
                    literal: quote(if original == "un supported" {
                        "unsupported"
                    } else {
                        &original
                    }),
                    fts: alternatives(
                        rule.synonyms
                            .iter()
                            .chain(&rule.phrases)
                            .map(|s| quote(&words(s).join(" ")))
                            .chain([quote(&original)]),
                    ),
                },
                Concept::Tag(facet, tag) => QueryGroup::Attribute {
                    facet,
                    slug: &tag.slug,
                    literal: quote(&original),
                    fts: alternatives(
                        tag.aliases
                            .iter()
                            .map(|s| quote(&words(s).join(" ")))
                            .chain([quote(&original)]),
                    ),
                },
            };
            (len, group)
        } else {
            let same_unit = tail
                .iter()
                .take_while(|t| t.span == token.span && t.exact.is_none())
                .count();
            // A compound that contains a known subject must still expose the subject concept.
            let len = (1..same_unit)
                .find(|&n| find_concept(text, &tail[n..]).is_some())
                .unwrap_or(same_unit);
            let parts: Vec<_> = tail[..len].iter().map(|t| t.word.as_str()).collect();
            let fts = if len > 1 {
                alternatives([
                    format!("{}*", quote(&parts.concat())),
                    format!("{}*", quote(&parts.join(" "))),
                ])
            } else {
                format!("{}*", quote(parts[0]))
            };
            (len, QueryGroup::Text { fts, theme: None })
        };
        groups.push(group);
        tail = &tail[len..];
    }
    groups
}

struct Token<'a> {
    word: String,
    span: &'a Range<usize>,
    exact: Option<String>,
}

impl<'a> Token<'a> {
    fn new(word: &str, span: &'a Range<usize>) -> Self {
        Self {
            word: word.into(),
            span,
            exact: None,
        }
    }
}

fn find_concept(text: &str, tail: &[Token<'_>]) -> Option<(usize, Concept)> {
    let direct = PHRASES
        .iter()
        .find(|(phrase, _)| {
            tail.get(..phrase.len())
                .is_some_and(|tokens| tokens.iter().map(|t| &t.word).eq(phrase.iter()))
        })
        .map(|(phrase, concept)| (phrase.len(), *concept));
    if direct.is_some_and(|(len, _)| len > 1) {
        return direct;
    }
    let mut joined = tail[0].word.clone();
    let mut best = direct;
    for (i, pair) in tail.windows(2).enumerate() {
        if !dash_gap(text, &pair[0], &pair[1]) || pair[1].exact.is_some() {
            break;
        }
        joined.push_str(&pair[1].word);
        if let Some((_, concept)) = PHRASES
            .iter()
            .find(|(phrase, _)| phrase.as_slice() == [joined.as_str()])
        {
            best = Some((i + 2, *concept));
        }
    }
    best
}

fn gap(text: &str, a: &Token<'_>, b: &Token<'_>, separator: impl Fn(char) -> bool) -> bool {
    text.get(a.span.end..b.span.start)
        .is_some_and(|gap| !gap.is_empty() && gap.chars().all(separator))
}

fn dash(c: char) -> bool {
    matches!(c, '-' | '‐' | '‑' | '–' | '—')
}

fn dash_gap(text: &str, a: &Token<'_>, b: &Token<'_>) -> bool {
    gap(text, a, b, dash)
}

fn code_gap(text: &str, a: &Token<'_>, b: &Token<'_>) -> bool {
    gap(text, a, b, |c| dash(c) || c == '_')
}

fn digits(word: &str) -> bool {
    word.bytes().all(|b| b.is_ascii_digit())
}

fn words(text: &str) -> Vec<String> {
    lexemes(text).into_iter().flat_map(|t| t.parts).collect()
}

fn exact_unit(word: &str, split: &str) -> QueryGroup {
    QueryGroup::Text {
        fts: alternatives([quote(word), split.to_owned()]),
        theme: None,
    }
}

fn quote(words: &str) -> String {
    format!("\"{words}\"")
}

fn alternatives(terms: impl IntoIterator<Item = String>) -> String {
    let mut terms: Vec<_> = terms.into_iter().collect();
    terms.sort_unstable();
    terms.dedup();
    if terms.len() == 1 {
        terms.pop().unwrap()
    } else {
        format!("({})", terms.join(" OR "))
    }
}
