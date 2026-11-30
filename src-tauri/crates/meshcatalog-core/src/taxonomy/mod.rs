use std::{collections::BTreeMap, sync::LazyLock};

use serde::Deserialize;

use crate::contracts::FacetKey;

pub const TAXONOMY_RULES_VERSION: i64 = 1;

static DICTIONARY: LazyLock<TaxonomyDictionary> = LazyLock::new(|| {
    serde_json::from_str(include_str!("rules_v1.json")).expect("invalid embedded taxonomy rules")
});

pub fn dictionary() -> &'static TaxonomyDictionary {
    &DICTIONARY
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxonomyDictionary {
    facets: BTreeMap<FacetKey, Vec<TagRule>>,
    pub weights: SignalWeights,
    pub release_patterns: Vec<String>,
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
