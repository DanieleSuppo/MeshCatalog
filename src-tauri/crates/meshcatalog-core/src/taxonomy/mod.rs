mod classifier;
pub(crate) mod query_parser;
mod segments;
pub(crate) use classifier::unknown_print_tech;
pub use classifier::{
    classify_model, ClassificationInput, ClassificationOutput, ClassifiedTag, Evidence,
    TaxonomyFile,
};
pub(crate) use segments::{
    creator_token, lexemes, role_path, Role, SEARCH_BOUNDARY, SEARCH_RESERVED_PREFIX,
};

use std::{collections::BTreeMap, sync::LazyLock};

use regex::Regex;

use serde::Deserialize;

use crate::contracts::FacetKey;

pub const TAXONOMY_RULES_VERSION: i64 = 4;

static DICTIONARY: LazyLock<TaxonomyDictionary> = LazyLock::new(|| {
    serde_json::from_str(include_str!("rules_v1.json")).expect("invalid embedded taxonomy rules")
});

pub fn dictionary() -> &'static TaxonomyDictionary {
    &DICTIONARY
}

static RELEASES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    dictionary()
        .release_patterns
        .iter()
        .map(|pattern| Regex::new(pattern).expect("invalid embedded release pattern"))
        .collect()
});

pub(crate) fn without_releases(value: &str) -> String {
    let mut value = value.to_owned();
    for pattern in RELEASES.iter() {
        while pattern.is_match(&value) {
            value = pattern.replace_all(&value, " ").into_owned();
        }
    }
    value
}

pub(crate) fn words(value: &str) -> Vec<&str> {
    value
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect()
}

pub(crate) fn alias_prefix(value: &str, alias: &str) -> Option<usize> {
    let mut rest = value;
    for word in alias.split_whitespace() {
        rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        let end = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        if !rest[..end].eq_ignore_ascii_case(word) {
            return None;
        }
        rest = &rest[end..];
    }
    Some(value.len() - rest.len())
}

pub(crate) struct CreatorMatch {
    pub alias: &'static str,
    pub rule: &'static TagRule,
    pub start: usize,
    pub end: usize,
}

pub(crate) fn creator_path<'a>(
    source: &'a str,
    folder: &'a str,
    name: &'a str,
    pack: bool,
) -> Vec<(&'a str, Option<CreatorMatch>)> {
    creator_path_impl(source, folder, name, pack, false)
}

// Freeze M3 title cleanup separately from semantic creator recognition.
pub(crate) fn editorial_creator_path<'a>(
    source: &'a str,
    folder: &'a str,
    name: &'a str,
    pack: bool,
) -> Vec<(&'a str, Option<CreatorMatch>)> {
    creator_path_impl(source, folder, name, pack, true)
}

fn creator_path_impl<'a>(
    source: &'a str,
    folder: &'a str,
    name: &'a str,
    pack: bool,
    editorial: bool,
) -> Vec<(&'a str, Option<CreatorMatch>)> {
    let mut segments = vec![source];
    segments.extend(folder.split('/').filter(|s| !s.is_empty()));
    if pack && segments.len() > 1 && segments.last() == Some(&name) {
        segments.pop();
    }
    let leaf_index = segments.len();
    let mut confirmed = Vec::new();
    segments
        .into_iter()
        .chain([crate::scanner::title::stem(name)])
        .enumerate()
        .map(|(i, segment)| {
            let found = match_creator(segment, i == leaf_index, &confirmed, editorial);
            if let Some(creator) = &found {
                confirmed.push(creator.rule.slug.as_str());
            }
            (segment, found)
        })
        .collect()
}

fn match_creator(
    name: &str,
    leaf: bool,
    confirmed: &[&str],
    editorial: bool,
) -> Option<CreatorMatch> {
    let separator = |c: char| c.is_whitespace() || matches!(c, '_' | '.' | '-');
    let mut prefix = name.trim_start_matches(separator);
    let mut release = false;
    while let Some(end) = leading_release(prefix) {
        release = true;
        prefix = prefix[end..].trim_start_matches(separator);
    }
    let bracket = prefix.strip_prefix('[').and_then(|s| s.split_once(']'));
    let alias_text = bracket.map_or(prefix, |(label, _)| label);
    dictionary()
        .tags(FacetKey::Creator)
        .iter()
        .filter(|rule| !editorial || rule.slug != "dragons_rest")
        .flat_map(|rule| {
            rule.aliases.iter().filter_map(move |alias| {
                let end = alias_prefix(alias_text, alias)?;
                let rest = &alias_text[end..];
                let ambiguous = matches!(alias.as_str(), "ag" | "ls" | "avg" | "opr" | "loot");
                let end = if let Some((_, tail)) = bracket {
                    if !rest.trim().is_empty()
                        || (!editorial
                            && alias == "opr"
                            && !(release
                                || leading_release(tail.trim_start_matches(separator)).is_some()
                                || confirmed.contains(&rule.slug.as_str())))
                    {
                        return None;
                    }
                    name.len() - tail.len()
                } else {
                    // A code such as AG-12 is not evidence of a studio release.
                    let suffix = rest.trim_start_matches(separator);
                    let dated = leading_release(suffix).is_some();
                    if (!editorial
                        && ambiguous
                        && !suffix.is_empty()
                        && suffix.bytes().all(|c| c.is_ascii_digit()))
                        || (!suffix.is_empty()
                            && (!rest.starts_with(separator)
                                || (!leaf && !dated && (editorial || ambiguous))))
                        || (ambiguous
                            && !(release || dated || confirmed.contains(&rule.slug.as_str())))
                    {
                        return None;
                    }
                    name.len() - rest.len()
                };
                Some(CreatorMatch {
                    alias,
                    rule,
                    start: name.len() - prefix.len(),
                    end,
                })
            })
        })
        .max_by_key(|creator| creator.alias.len())
}

pub(crate) fn leading_release(value: &str) -> Option<usize> {
    RELEASES
        .iter()
        .filter_map(|p| p.find(value))
        .find(|m| m.start() == 0)
        .map(|m| m.end())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxonomyDictionary {
    facets: BTreeMap<FacetKey, Vec<TagRule>>,
    pub weights: SignalWeights,
    pub release_patterns: Vec<String>,
    pub collections: Vec<String>,
    pub weak_print_aliases: Vec<String>,
    pub part_vocabularies: BTreeMap<String, Vec<String>>,
    pub query_expansions: Vec<QueryExpansion>,
    pub subjects: Vec<SubjectRule>,
    pub compound_words: Vec<String>,
}

impl TaxonomyDictionary {
    pub fn vocabulary(&self) -> impl Iterator<Item = (FacetKey, &TagRule)> {
        self.facets
            .iter()
            .flat_map(|(&facet, rules)| rules.iter().map(move |rule| (facet, rule)))
    }

    pub fn tags(&self, facet: FacetKey) -> &[TagRule] {
        self.facets.get(&facet).map_or(&[], Vec::as_slice)
    }

    pub fn tag(&self, facet: FacetKey, slug: &str) -> Option<&TagRule> {
        self.tags(facet).iter().find(|rule| rule.slug == slug)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagRule {
    pub slug: String,
    pub label_it: String,
    pub label_en: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub priors: BTreeMap<FacetKey, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalWeights {
    pub path_ancestor: f64,
    pub path_intermediate: f64,
    pub path_leaf: f64,
    pub leaf_proximity_bonus: f64,
    pub file_extension: f64,
    pub file_structure: f64,
}

#[derive(Debug, Deserialize)]
pub struct SubjectRule {
    pub equivalents: Vec<String>,
    pub theme: String,
}

#[derive(Debug, Deserialize)]
pub struct QueryExpansion {
    pub facet: FacetKey,
    pub slug: String,
    pub phrases: Vec<String>,
    pub synonyms: Vec<String>,
}
