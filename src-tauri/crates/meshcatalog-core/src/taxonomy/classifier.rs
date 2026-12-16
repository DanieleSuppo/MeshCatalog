use std::collections::BTreeMap;

use serde::Serialize;

use crate::{
    contracts::FacetKey::{self, *},
    scanner::{
        grouping::technical,
        title::{contextual_display_title, stem},
    },
};

use super::{dictionary, role_path, Role, TAXONOMY_RULES_VERSION};

const MIN_CONFIDENCE: f64 = 0.55;

pub struct ClassificationInput<'a> {
    pub raw_name: &'a str,
    pub folder_path: &'a str,
    pub source_name: &'a str,
    pub primary_ext: &'a str,
    pub folder_pack: bool,
    pub cloud_placeholder: bool,
    pub files: &'a [TaxonomyFile],
}

pub struct TaxonomyFile {
    pub rel_path: String,
    pub filename: String,
    pub ext: String,
    pub has_plate: bool,
}

#[derive(Debug, PartialEq)]
pub struct ClassificationOutput {
    pub display_title: String,
    pub tags: Vec<ClassifiedTag>,
}

#[derive(Debug, PartialEq)]
pub struct ClassifiedTag {
    pub facet: FacetKey,
    pub slug: &'static str,
    pub confidence: f64,
    pub evidence: Evidence,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub version: i64,
    pub source: &'static str,
    pub token: String,
    pub weight: f64,
    pub motivation_it: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Signal {
    CreatorPrior,
    Path,
    FileStructure,
    MixedRule,
    Fallback,
}

impl Signal {
    fn evidence(self, facet: FacetKey, token: String, weight: f64) -> Evidence {
        let role = match facet {
            PrintTech => "tecnologia",
            Category => "categoria",
            Theme => "tema",
            SupportState => "preparazione",
            Scale => "scala",
            Creator => "autore",
        };
        let (source, motivation) = match self {
            Self::CreatorPrior => (
                "creator_prior",
                format!("Deducibile dal catalogo del creator '{token}'"),
            ),
            Self::Path => (
                "path",
                format!("Rilevato nel percorso o nel nome '{token}'"),
            ),
            Self::FileStructure => (
                "file_structure",
                format!("Rilevato nella struttura dei file: '{token}'"),
            ),
            Self::MixedRule => (
                "mixed_rule",
                "Il pacchetto contiene file con e senza supporti".into(),
            ),
            Self::Fallback => (
                "fallback",
                "Nessun segnale Resina o FDM sopra soglia 0,55".into(),
            ),
        };
        Evidence {
            version: TAXONOMY_RULES_VERSION,
            source,
            token,
            weight,
            motivation_it: format!("{motivation} · {role}, regole v{TAXONOMY_RULES_VERSION}"),
        }
    }
}

// Keep only the strongest evidence of each kind. Repeated parts must not turn a weak hint into a tag.
type Scores = BTreeMap<(FacetKey, &'static str), BTreeMap<Signal, (f64, String)>>;

fn record(
    scores: &mut Scores,
    facet: FacetKey,
    slug: &'static str,
    source: Signal,
    weight: f64,
    token: &str,
) {
    let best = scores
        .entry((facet, slug))
        .or_default()
        .entry(source)
        .or_insert((0.0, String::new()));
    if weight > best.0 || (weight == best.0 && token < best.1.as_str()) {
        *best = (weight, token.to_owned());
    }
}

fn contains(tokens: &[&str], phrase: &str) -> bool {
    let words = phrase.split_whitespace();
    let count = words.clone().count();
    count != 0
        && tokens
            .windows(count)
            .any(|window| window.iter().copied().eq(words.clone()))
}

fn leading_phrase(tokens: &[&str], phrase: &str) -> Option<usize> {
    let words = phrase.split_whitespace();
    let count = words.clone().count();
    (count != 0
        && tokens
            .get(..count)
            .is_some_and(|prefix| prefix.iter().copied().eq(words)))
    .then_some(count)
}

fn support(tokens: &[&str]) -> (bool, bool) {
    let aliases = |slug| &dictionary().tag(SupportState, slug).unwrap().aliases;
    let mut positive = false;
    let mut unsupported = false;
    let mut remaining = tokens;
    while let Some((_, rest)) = remaining.split_first() {
        if let Some(len) = aliases("unsupported")
            .iter()
            .find_map(|term| leading_phrase(remaining, term))
        {
            unsupported = true;
            remaining = &remaining[len..];
        } else {
            positive |= aliases("presupported")
                .iter()
                .any(|term| leading_phrase(remaining, term).is_some());
            remaining = rest;
        }
    }
    (positive, unsupported)
}

fn semantic(
    scores: &mut Scores,
    tokens: &[&str],
    signal: Signal,
    weight: f64,
    context: &str,
    subject: bool,
) {
    let subject_word = |word: &str| {
        dictionary()
            .subjects
            .iter()
            .any(|rule| rule.equivalents.iter().any(|s| s == word))
    };
    for facet in [Theme, Scale] {
        for rule in dictionary().tags(facet) {
            if rule.aliases.iter().any(|a| {
                (signal != Signal::FileStructure || !subject_word(a)) && contains(tokens, a)
            }) {
                record(scores, facet, &rule.slug, signal, weight, context);
            }
        }
    }
    for (slug, parts) in &dictionary().part_vocabularies {
        let Some(rule) = dictionary().tag(Category, slug) else {
            continue;
        };
        // "mount" alone cannot distinguish a creature from a mounting bracket.
        if parts.iter().any(|part| {
            part != "mount" && (subject || !subject_word(part)) && contains(tokens, part)
        }) || [
            rule.slug.as_str(),
            rule.label_it.as_str(),
            rule.label_en.as_str(),
        ]
        .iter()
        .map(|label| label.to_lowercase().replace('_', " "))
        .any(|label| contains(tokens, &label))
        {
            record(scores, Category, &rule.slug, signal, weight, context);
        }
    }
}

pub fn classify_model(input: &ClassificationInput<'_>) -> ClassificationOutput {
    let weights = &dictionary().weights;
    let path = role_path(
        input.source_name,
        input.folder_path,
        input.raw_name,
        input.folder_pack,
        false,
    );
    let display_title = contextual_display_title(
        input.raw_name,
        input.folder_pack,
        input.source_name,
        input.folder_path,
        technical,
    );
    let mut scores = Scores::new();
    let minimum_ancestor = weights.path_ancestor - weights.leaf_proximity_bonus;
    let mut path_has_support = false;
    for (depth, section) in path.into_iter().rev().enumerate() {
        let segment = section.original;
        let weight = match depth {
            0 => weights.path_leaf + weights.leaf_proximity_bonus,
            1 => weights.path_intermediate + weights.leaf_proximity_bonus,
            _ => weights.path_ancestor - (depth - 2) as f64 * 0.01,
        }
        .clamp(minimum_ancestor, 1.0);
        let text = section.projection(|role| !matches!(role, Role::Creator | Role::Release));
        let tokens: Vec<_> = text.split_whitespace().collect();
        let subject = section.terms.iter().any(|(_, role)| *role == Role::Subject);
        semantic(&mut scores, &tokens, Signal::Path, weight, segment, subject);
        for rule in dictionary().tags(PrintTech) {
            for alias in &rule.aliases {
                if contains(&tokens, alias) {
                    let weak = dictionary().weak_print_aliases.contains(alias);
                    record(
                        &mut scores,
                        PrintTech,
                        &rule.slug,
                        Signal::Path,
                        if weak { weight * 0.45 } else { weight },
                        segment,
                    );
                }
            }
        }
        let (positive, negative) = support(&tokens);
        if positive && !path_has_support {
            record(
                &mut scores,
                SupportState,
                "presupported",
                Signal::Path,
                weight,
                segment,
            );
            // Filename support hints also apply to resin, but do not override explicit technology.
            record(
                &mut scores,
                PrintTech,
                "resin",
                Signal::Path,
                MIN_CONFIDENCE,
                segment,
            );
        }
        if negative && !path_has_support {
            record(
                &mut scores,
                SupportState,
                "unsupported",
                Signal::Path,
                weight,
                segment,
            );
        }
        path_has_support |= positive || negative;
        if let Some(super::CreatorMatch {
            alias,
            rule,
            start,
            end,
        }) = section.creator
        {
            record(
                &mut scores,
                Creator,
                &rule.slug,
                Signal::Path,
                weight,
                &segment[start..end],
            );
            for (&facet, slug) in &rule.priors {
                if let Some(prior) = dictionary().tag(facet, slug) {
                    record(
                        &mut scores,
                        facet,
                        &prior.slug,
                        Signal::CreatorPrior,
                        MIN_CONFIDENCE + (weight - minimum_ancestor) * 0.2,
                        alias,
                    );
                }
            }
        }
    }

    let mut positive_file = false;
    let mut negative_file = false;
    let mut has_3mf = input.primary_ext.eq_ignore_ascii_case("3mf");
    let mut plate = None;
    for file in input.files.iter().filter(|_| !input.cloud_placeholder) {
        if matches!(
            file.ext.as_str(),
            "png" | "jpeg" | "jpg" | "webp" | "bmp" | "gif"
        ) {
            let path = file.rel_path.to_ascii_lowercase();
            if path.starts_with("metadata/plate_") || path.contains("/metadata/plate_") {
                plate =
                    Some(plate.map_or(file.rel_path.as_str(), |old: &str| old.min(&file.rel_path)));
            }
            continue;
        }
        let path = file.rel_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let sections = role_path(input.source_name, path, stem(&file.filename), false, true);
        let mut support_state = (false, false);
        for section in sections.iter().skip(1).rev() {
            let text = section.projection(|role| !matches!(role, Role::Creator | Role::Release));
            let tokens: Vec<_> = text.split_whitespace().collect();
            semantic(
                &mut scores,
                &tokens,
                Signal::FileStructure,
                weights.file_structure,
                &file.rel_path,
                false,
            );
            if support_state == (false, false) {
                support_state = support(&tokens);
            }
            if let Some(super::CreatorMatch {
                rule, start, end, ..
            }) = &section.creator
            {
                record(
                    &mut scores,
                    Creator,
                    &rule.slug,
                    Signal::FileStructure,
                    weights.file_structure,
                    &section.original[*start..*end],
                );
            }
        }
        let (positive, negative) = support_state;
        if positive && !negative {
            positive_file = true;
            record(
                &mut scores,
                SupportState,
                "presupported",
                Signal::FileStructure,
                weights.file_structure,
                &file.rel_path,
            );
            record(
                &mut scores,
                PrintTech,
                "resin",
                Signal::FileStructure,
                weights.file_structure,
                &file.rel_path,
            );
        }
        if negative && !positive {
            negative_file = true;
            record(
                &mut scores,
                SupportState,
                "unsupported",
                Signal::FileStructure,
                weights.file_structure,
                &file.rel_path,
            );
        }
        if file.ext.eq_ignore_ascii_case("3mf") {
            has_3mf = true;
            if file.has_plate {
                plate = Some(plate.map_or(file.rel_path.as_str(), |old| old.min(&file.rel_path)));
            }
        }
        extension(&mut scores, &file.ext, &file.filename, &file.rel_path);
    }
    if has_3mf {
        if let Some(path) = plate {
            record(
                &mut scores,
                PrintTech,
                "fdm",
                Signal::FileStructure,
                (weights.file_extension + weights.leaf_proximity_bonus).min(1.0),
                path,
            );
        }
    }
    if input.cloud_placeholder || input.files.is_empty() {
        extension(
            &mut scores,
            input.primary_ext,
            input.raw_name,
            input.raw_name,
        );
    }
    // Explicit member evidence takes precedence over the enclosing path.
    if negative_file {
        scores.remove(&(SupportState, "presupported"));
    }
    if positive_file {
        scores.remove(&(SupportState, "unsupported"));
    }
    if positive_file && negative_file {
        record(
            &mut scores,
            SupportState,
            "mixed",
            Signal::MixedRule,
            1.0,
            "presupported + unsupported",
        );
    }
    let mut ranked = Vec::new();
    for ((facet, slug), signals) in scores {
        let score: f64 = signals.values().map(|&(weight, _)| weight).sum();
        if score < MIN_CONFIDENCE {
            continue;
        }
        let (signal, (weight, token)) = signals
            .into_iter()
            .max_by(|a, b| {
                // A studio on the model's own path is authoritative over a member's studio.
                let authoritative = |signal| facet == Creator && signal == Signal::Path;
                authoritative(a.0)
                    .cmp(&authoritative(b.0))
                    .then_with(|| a.1 .0.total_cmp(&b.1 .0))
                    .then_with(|| a.0.cmp(&b.0))
            })
            .unwrap();
        // Rank explicit file/leaf evidence above a collection of older tech priors.
        let rank = match facet {
            Creator if signal == Signal::Path => weight + 1.0,
            Creator | PrintTech => weight,
            _ => score,
        };
        ranked.push((
            rank,
            ClassifiedTag {
                facet,
                slug,
                confidence: score.min(1.0),
                evidence: signal.evidence(facet, token, weight),
            },
        ));
    }
    if !ranked.iter().any(|(_, tag)| tag.facet == PrintTech) {
        ranked.push((MIN_CONFIDENCE, unknown_print_tech()));
    }
    ranked.sort_by(|(a, x), (b, y)| {
        x.facet
            .cmp(&y.facet)
            // Bases that accompany a recognizable subject are not a pack of bases.
            .then_with(|| {
                (x.facet == Category && x.slug == "base_bit")
                    .cmp(&(y.facet == Category && y.slug == "base_bit"))
            })
            .then_with(|| b.total_cmp(a))
            .then_with(|| y.confidence.total_cmp(&x.confidence))
            .then_with(|| x.slug.cmp(y.slug))
    });
    let mut tags: Vec<_> = ranked.into_iter().map(|(_, tag)| tag).collect();
    tags.dedup_by(|a, b| a.facet == b.facet && matches!(a.facet, PrintTech | Category | Creator));
    ClassificationOutput {
        display_title,
        tags,
    }
}

pub(crate) fn unknown_print_tech() -> ClassifiedTag {
    ClassifiedTag {
        facet: PrintTech,
        slug: "unknown",
        confidence: MIN_CONFIDENCE,
        evidence: Signal::Fallback.evidence(PrintTech, "resin / fdm".into(), MIN_CONFIDENCE),
    }
}

fn extension(scores: &mut Scores, ext: &str, name: &str, token: &str) {
    let weights = &dictionary().weights;
    let ext = ext.to_ascii_lowercase();
    let sliced = crate::mesh::is_sliced_3mf_name(&ext, name);
    let strong = (weights.file_extension + weights.leaf_proximity_bonus).min(1.0);
    let (tech, project, weight) = match ext.as_str() {
        "lys" | "lyt" => ("resin", true, strong),
        "gcode" => ("fdm", true, strong),
        "3mf" if sliced => ("fdm", true, strong),
        "3mf" => ("fdm", false, weights.file_extension * 0.5),
        _ => return,
    };
    record(
        scores,
        PrintTech,
        tech,
        Signal::FileStructure,
        weight,
        token,
    );
    if project {
        record(
            scores,
            SupportState,
            "slicer_project",
            Signal::FileStructure,
            weight,
            token,
        );
    }
}
