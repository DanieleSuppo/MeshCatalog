use std::{collections::BTreeSet, ops::Range, sync::LazyLock};

use regex::Regex;

use crate::{
    contracts::FacetKey,
    scanner::{grouping::technical, title::is_bare_pose_title},
};

use super::{creator_path, dictionary, CreatorMatch, RELEASES};

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}\p{M}]+").unwrap());
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{M}+").unwrap());
static SCALE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:\d+(?:[.,]\d+)?[\s_]*mm|1[_:-]\d+)$").unwrap());
static COMPOUND_WORDS: LazyLock<BTreeSet<&'static str>> = LazyLock::new(|| {
    dictionary()
        .compound_words
        .iter()
        .chain(
            dictionary()
                .subjects
                .iter()
                .flat_map(|rule| &rule.equivalents),
        )
        .map(String::as_str)
        .collect()
});

// A real indexed token (not punctuation) prevents FTS5 phrases crossing fields
// assembled from independent spans or members. Query code must not match it.
pub(crate) const SEARCH_RESERVED_PREFIX: char = 'ʬ';
pub(crate) const SEARCH_BOUNDARY: &str = "ʬmeshcatalogboundary";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Lexeme {
    pub(crate) span: Range<usize>,
    pub(crate) unit: String,
    pub(crate) parts: Vec<String>,
    joined: Vec<String>,
}

/// Keep original byte ranges and joined forms as well as natural word boundaries.
pub(crate) fn lexemes(text: &str) -> Vec<Lexeme> {
    WORD.find_iter(text)
        .map(|m| {
            let raw = m.as_str();
            let chars: Vec<_> = raw
                .char_indices()
                .filter(|(_, c)| c.is_ascii() || !MARK.is_match(c.encode_utf8(&mut [0; 4])))
                .collect();
            let mut start = 0;
            let mut parts = Vec::new();
            for (i, pair) in chars.windows(2).enumerate() {
                let [(_, prev), (offset, next)] = pair else {
                    unreachable!()
                };
                if (prev.is_alphabetic() && next.is_numeric())
                    || (prev.is_numeric() && next.is_alphabetic())
                    || (prev.is_lowercase() && next.is_uppercase())
                    || (prev.is_uppercase()
                        && next.is_uppercase()
                        && chars.get(i + 2).is_some_and(|(_, c)| c.is_lowercase()))
                {
                    parts.push(fold(&raw[start..*offset]));
                    start = *offset;
                }
            }
            parts.push(fold(&raw[start..]));
            let unit = fold(raw);
            parts.retain(|part| !part.is_empty());
            // Split a lowercase compound only if every character belongs to a
            // dictionary word. Keep the intact unit even when segmentation succeeds.
            let mut joined = Vec::new();
            for pair in parts.windows(2) {
                if (pair[1] == "mm" && pair[0].bytes().all(|c| c.is_ascii_digit()))
                    || (pair[0] == "3" && pair[1] == "mf")
                {
                    joined.push(pair.concat());
                }
            }
            let parts = parts
                .into_iter()
                .flat_map(|part| {
                    if !COMPOUND_WORDS.contains(part.as_str()) {
                        if let Some(split) = split_compound(&part) {
                            joined.push(part);
                            return split;
                        }
                    }
                    vec![part]
                })
                .collect();
            Lexeme {
                span: m.range(),
                unit,
                parts,
                joined,
            }
        })
        .filter(|lexeme| !lexeme.unit.is_empty())
        .collect()
}

fn fold(raw: &str) -> String {
    if raw.is_ascii() {
        return raw.to_ascii_lowercase();
    }
    MARK.replace_all(raw, "")
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'à' => 'a',
            'è' | 'é' => 'e',
            'ì' => 'i',
            'ò' | 'ó' => 'o',
            'ù' => 'u',
            _ => c,
        })
        .collect()
}

fn split_compound(unit: &str) -> Option<Vec<String>> {
    if !unit.bytes().all(|c| c.is_ascii_lowercase())
        || !COMPOUND_WORDS.iter().any(|word| unit.starts_with(word))
    {
        return None;
    }
    let mut next = vec![None; unit.len() + 1];
    next[unit.len()] = Some(unit.len());
    for i in (0..unit.len()).rev() {
        next[i] = COMPOUND_WORDS
            .iter()
            .filter_map(|word| {
                let end = i + word.len();
                (unit[i..].starts_with(word) && next[end].is_some()).then_some(end)
            })
            .max();
    }
    let mut i = 0;
    let mut words = Vec::new();
    while i < unit.len() {
        let end = next[i]?;
        words.push(unit[i..end].to_owned());
        i = end;
    }
    (words.len() > 1).then_some(words)
}

fn project<'a>(lexemes: impl IntoIterator<Item = &'a Lexeme>) -> String {
    let mut primary = Vec::new();
    let mut units = Vec::new();
    for lexeme in lexemes {
        if lexeme.unit.starts_with(SEARCH_RESERVED_PREFIX) {
            // Names cannot forge reserved author tokens.
            primary.push(SEARCH_BOUNDARY);
            continue;
        }
        for part in lexeme.parts.iter().map(String::as_str) {
            // FTS must not read the positive token inside an explicit negative preparation.
            if part == "supported" && primary.last() == Some(&"un") {
                *primary.last_mut().expect("negative prefix") = "unsupported";
            } else {
                primary.push(part);
            }
        }
        if lexeme.parts.len() > 1 {
            units.extend([SEARCH_BOUNDARY, lexeme.unit.as_str()]);
        }
        for joined in &lexeme.joined {
            if joined != &lexeme.unit {
                units.extend([SEARCH_BOUNDARY, joined.as_str()]);
            }
        }
    }
    primary.extend(units);
    primary.join(" ")
}

pub(crate) fn creator_token(slug: &str) -> String {
    format!(
        "{SEARCH_RESERVED_PREFIX}meshcatalogauthor{}",
        slug.replace('_', "")
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Technology,
    Creator,
    Release,
    Collection,
    Subject,
    Scale,
    Preparation,
    Part,
}

pub(crate) struct Segment<'a> {
    pub original: &'a str,
    pub creator: Option<CreatorMatch>,
    pub terms: Vec<(Lexeme, Role)>,
}

impl Segment<'_> {
    pub fn projection(&self, include: impl Fn(Role) -> bool) -> String {
        // Removed spans must not make unrelated neighbors a contiguous phrase.
        self.terms
            .split(|(_, role)| !include(*role))
            .filter(|chunk| !chunk.is_empty())
            .map(|chunk| project(chunk.iter().map(|(lexeme, _)| lexeme)))
            .collect::<Vec<_>>()
            .join(&format!(" {SEARCH_BOUNDARY} "))
    }
}

/// The vector order is source → ancestors → leaf; `member` keeps all ordinary
/// member names below subject rank, even when they happen to contain a subject.
pub(crate) fn role_path<'a>(
    source: &'a str,
    folder: &'a str,
    name: &'a str,
    pack: bool,
    member: bool,
) -> Vec<Segment<'a>> {
    let mut path: Vec<_> = creator_path(source, folder, name, pack)
        .into_iter()
        .map(|(original, creator)| {
            let mut terms: Vec<_> = lexemes(original)
                .into_iter()
                .map(|lexeme| (lexeme, Role::Collection))
                .collect();
            let releases: Vec<_> = RELEASES
                .iter()
                .flat_map(|pattern| pattern.find_iter(original).map(|m| m.range()))
                .collect();
            for (term, role) in &mut terms {
                if creator
                    .as_ref()
                    .is_some_and(|m| overlaps(&term.span, &(m.start..m.end)))
                {
                    *role = Role::Creator;
                } else if releases.iter().any(|range| overlaps(&term.span, range)) {
                    *role = Role::Release;
                }
            }
            mark_aliases(&mut terms, FacetKey::PrintTech, Role::Technology);
            mark_aliases(&mut terms, FacetKey::Scale, Role::Scale);
            mark_aliases(&mut terms, FacetKey::SupportState, Role::Preparation);
            if technical(original) || SCALE.is_match(original) || is_bare_pose_title(original) {
                for (_, role) in &mut terms {
                    if *role == Role::Collection {
                        *role = Role::Preparation;
                    }
                }
            }
            for (term, role) in &mut terms {
                if *role == Role::Collection
                    && (term.unit == "hollow"
                        || term
                            .unit
                            .strip_prefix('v')
                            .or_else(|| term.unit.strip_prefix("rev"))
                            .is_some_and(|n| {
                                !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
                            }))
                {
                    *role = Role::Preparation;
                }
            }
            Segment {
                original,
                creator,
                terms,
            }
        })
        .collect();
    if member {
        if let Some(leaf) = path.last_mut() {
            set_role(leaf, Role::Part);
        }
    } else if let Some(subject) = path.iter_mut().skip(1).rfind(|section| {
        section
            .terms
            .iter()
            .any(|(_, role)| *role == Role::Collection)
    }) {
        set_role(subject, Role::Subject);
    }
    path
}

fn set_role(segment: &mut Segment<'_>, assigned: Role) {
    for (_, role) in &mut segment.terms {
        if *role == Role::Collection {
            *role = assigned;
        }
    }
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn mark_aliases(terms: &mut [(Lexeme, Role)], facet: FacetKey, assigned: Role) {
    for alias in dictionary()
        .tags(facet)
        .iter()
        .flat_map(|rule| &rule.aliases)
    {
        for start in 0..terms.len() {
            let mut words = alias.split_whitespace().peekable();
            for (end, (term, role)) in (start..).zip(&terms[start..]) {
                if *role != Role::Collection {
                    break;
                }
                if words.peek().copied() == Some(term.unit.as_str()) {
                    words.next();
                } else if !term
                    .parts
                    .iter()
                    .all(|part| words.next() == Some(part.as_str()))
                {
                    break;
                }
                if words.peek().is_none() {
                    for (_, role) in &mut terms[start..=end] {
                        *role = assigned;
                    }
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_keep_source_spans_scales_formats_codes_and_complete_compounds() {
        let text = "Citta\u{300} FDMShield Bluedragon32mm 3mf AB007 sci-fi xbluedragon";
        let terms = lexemes(text);
        assert_eq!(&text[terms[0].span.clone()], "Citta\u{300}");
        assert_eq!(terms[0].unit, "citta");
        assert_eq!(terms[1].parts, ["fdm", "shield"]);
        assert_eq!(terms[2].parts, ["blue", "dragon", "32", "mm"]);
        assert_eq!(terms[3].unit, "3mf");
        assert_eq!(terms[4].parts, ["ab", "007"]);
        assert_eq!(terms[4].unit, "ab007");
        assert_eq!(&text[terms[5].span.start..terms[6].span.end], "sci-fi");
        assert_eq!(terms[7].parts, ["xbluedragon"]);
        let projection = project(&terms);
        assert!(projection
            .starts_with("citta fdm shield blue dragon 32 mm 3 mf ab 007 sci fi xbluedragon"));
        assert!(projection.split_whitespace().any(|token| token == "32mm"));
    }

    #[test]
    fn roles_keep_path_context_and_member_names_below_subject() {
        let path = role_path(
            "Library",
            "Resina/Dragon’s Rest/Città/Wall/32mm",
            "Hollow",
            true,
            false,
        );
        assert_eq!(
            path.iter().map(|s| s.terms[0].1).collect::<Vec<_>>(),
            [
                Role::Collection,
                Role::Technology,
                Role::Creator,
                Role::Collection,
                Role::Subject,
                Role::Scale,
                Role::Preparation,
            ]
        );
        assert_eq!(path[2].creator.as_ref().unwrap().rule.slug, "dragons_rest");
        let member = role_path("Library", "Dragon's Rest", "DragonWing.stl", false, true);
        assert_eq!(member[2].terms[0].1, Role::Part);
        assert_eq!(
            member[2]
                .projection(|role| role == Role::Part)
                .split_whitespace()
                .next(),
            Some("dragon")
        );
    }
}
