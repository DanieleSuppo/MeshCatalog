mod classifier;
pub(crate) mod query_parser;
pub use classifier::{
    classify_model, ClassificationInput, ClassificationOutput, ClassifiedTag, Evidence,
    TaxonomyFile,
};

use std::{collections::BTreeMap, sync::LazyLock};

use regex::Regex;

use serde::Deserialize;

use crate::contracts::FacetKey;

pub const TAXONOMY_RULES_VERSION: i64 = 1;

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
pub struct QueryExpansion {
    pub facet: FacetKey,
    pub slug: String,
    pub phrases: Vec<String>,
    pub synonyms: Vec<String>,
}
