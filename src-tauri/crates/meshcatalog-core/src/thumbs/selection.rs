use std::cmp::Reverse;

use super::extractors::ignored_name;

const BASE: &[&str] = &[
    "base", "bases", "basetta", "basette", "plinth", "plinths", "stand", "stands",
];
const PART: &[&str] = &[
    "part", "parts", "parte", "parti", "body", "corpo", "head", "testa", "arm", "braccio", "leg",
    "gamba", "piece", "pezzo",
];
const FASTENER: &[&str] = &[
    "screw", "screws", "vite", "viti", "bolt", "pin", "perno", "peg", "service", "spacer", "test",
];
const SUPPORT: &[&str] = &[
    "support",
    "supports",
    "supporti",
    "supported",
    "presupported",
    "supportata",
    "supportato",
    "pfv",
];
const CLEAN: &[&str] = &[
    "clean",
    "unsupported",
    "supportless",
    "pulito",
    "pulita",
    "nosupports",
];
const WHOLE: &[&str] = &[
    "complete",
    "whole",
    "assembled",
    "uncut",
    "full",
    "intero",
    "intera",
    "completo",
    "completa",
    "assemblato",
    "assemblata",
];
const SET: &[&str] = &[
    "set",
    "kit",
    "collection",
    "collezione",
    "comparison",
    "comparativa",
    "lineup",
    "tavola",
    "overview",
    "ensemble",
];
const GUIDE: &[&str] = &[
    "guide",
    "guida",
    "guides",
    "manual",
    "manuale",
    "instruction",
    "instructions",
    "istruzioni",
    "readme",
];

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn any(tokens: &[String], words: &[&str]) -> bool {
    tokens.iter().any(|token| words.contains(&token.as_str()))
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

pub(crate) struct Representation<'a> {
    pub name: &'a str,
    pub path: &'a str,
    pub cache_key: &'a str,
    pub origin: &'a str,
    pub quality: Option<i64>,
}

/// Lower is preferred. The first field ranks the subject independently of
/// representation; the remaining fields compare depictions of that subject.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Rank {
    subject: Reverse<u8>,
    relevance: Reverse<u8>,
    coverage: Reverse<u8>,
    legibility: Reverse<i64>,
    clean: Reverse<bool>,
    path_normalized: Vec<String>,
    path: String,
    cache_key: String,
}

pub(crate) fn subject_priority(name: &str, context: &str) -> u8 {
    let name = tokens(stem(name));
    let context = tokens(context);
    let role = subject(&name, &context);
    2 * role + u8::from(role > 0 && any(&name, WHOLE))
}

fn subject(name: &[String], context: &[String]) -> u8 {
    let accessory = [BASE, PART, FASTENER]
        .iter()
        .any(|words| any(name, words) && !any(context, words));
    let pfv = any(name, &["pfv"]) && !any(context, SUPPORT);
    if pfv || accessory {
        0
    } else if [BASE, PART, FASTENER, SUPPORT]
        .iter()
        .any(|words| any(name, words) && any(context, words))
    {
        3
    } else {
        2
    }
}

pub(crate) fn rank(candidate: Representation<'_>, context: &str) -> Option<Rank> {
    let name = tokens(stem(candidate.name));
    let context = tokens(context);
    let mut role = subject(&name, &context);
    let set = any(
        &name,
        &["comparison", "comparativa", "lineup", "tavola", "overview"],
    ) && any(&context, SET);
    let intrinsic = matches!(
        candidate.origin,
        "wgpu_render" | "3mf_plate" | "lys_preview"
    );
    if !intrinsic && (ignored_name(candidate.name) || (any(&name, GUIDE) && !set)) {
        return None;
    }
    let clean = any(&name, CLEAN) || !any(&name, SUPPORT);
    let complete = any(&name, WHOLE) && role > 0;
    let corroborated = name.iter().any(|word| {
        context.contains(word) && !WHOLE.contains(&word.as_str()) && !SET.contains(&word.as_str())
    });
    if set {
        role = 3;
    }
    let relevance = if corroborated {
        3
    } else if intrinsic {
        2
    } else {
        1
    };
    Some(Rank {
        subject: Reverse(role),
        relevance: Reverse(relevance),
        coverage: Reverse(if set {
            3
        } else if complete {
            2
        } else {
            1
        }),
        legibility: Reverse(candidate.quality.unwrap_or(0)),
        clean: Reverse(clean),
        path_normalized: tokens(candidate.path),
        path: candidate.path.to_owned(),
        cache_key: candidate.cache_key.to_owned(),
    })
}
