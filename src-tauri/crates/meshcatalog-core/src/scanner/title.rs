use std::sync::LazyLock;

use regex::Regex;

use crate::{
    contracts::FacetKey,
    taxonomy::{alias_prefix, dictionary, leading_release, without_releases, words},
};

static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:\[[^\]]+\][\s_.-]*|(?:19|20)\d{2}[\s_.-]+(?:0[1-9]|1[0-2])(?:[\s_.-]+(?:0[1-9]|[12]\d|3[01]))?[\s_.-]+)").unwrap()
});
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:v\d+|rev\d+|stls?|3mf|lys|lyt|obj|ply|glb|step|stp|gcode|zip)$").unwrap()
});
static TECHNICAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\d+(?:[.,]\d+)?[\s_]*mm|1[_:-]\d+|pre[-_ ]?supported|presupp|un[-_ ]?supported|no[-_ ]supports?|supported|ps|supp|hollow|chitu|rev\d+|v\d+").unwrap()
});
static EXTENSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\.(?:gcode\.3mf|stl|3mf|lys|lyt|obj|ply|glb|step|stp|gcode|zip)$").unwrap()
});

pub(crate) fn stem(raw: &str) -> &str {
    EXTENSION.find(raw).map_or(raw, |ext| &raw[..ext.start()])
}
static POSE_EXPLICIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:pose|poses|variant|variants|var|version|ver)[\s_.-]*(?:[a-z]|\d{1,2})?|v\d{1,2})$").unwrap()
});
static POSE_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[A-Za-z]|\d{1,2})$").unwrap());

pub(crate) fn is_pose_explicit(name: &str) -> bool {
    POSE_EXPLICIT.is_match(name.trim())
}

pub(crate) fn is_pose_code(name: &str) -> bool {
    POSE_CODE.is_match(name.trim())
}

pub(crate) fn is_bare_pose_title(title: &str) -> bool {
    is_pose_code(title) || is_pose_explicit(title)
}

pub(crate) fn contextual_display_title(
    folder_rel_path: &str,
    raw_name: &str,
    folder_pack: bool,
    is_technical_dir: impl Fn(&str) -> bool,
) -> String {
    let clean = display_title(raw_name, folder_pack);
    if !folder_rel_path.is_empty() && is_bare_pose_title(&clean) {
        if let Some(seg) = folder_rel_path
            .rsplit('/')
            .find(|seg| !seg.is_empty() && !is_technical_dir(seg) && !is_bare_pose_title(seg))
        {
            let parent = display_title(seg, true);
            return format!("{parent} - {clean}");
        }
    }
    clean
}

pub(crate) fn display_title(raw: &str, folder_pack: bool) -> String {
    let mut title = stem(raw);
    let mut recognized_prefix = false;
    let mut studio_removed = false;
    let separator = |c: char| c.is_whitespace() || matches!(c, '_' | '.' | '-');
    loop {
        title = title.trim_start_matches(separator);
        let studio = (!studio_removed)
            .then(|| {
                dictionary()
                    .tags(FacetKey::Creator)
                    .iter()
                    .flat_map(|tag| &tag.aliases)
                    .filter_map(|alias| alias_prefix(title, alias))
                    .filter(|&end| title[end..].chars().next().is_some_and(separator))
                    .max()
            })
            .flatten();
        if let Some(end) = studio {
            title = &title[end..];
            studio_removed = true;
            recognized_prefix = true;
        } else if let Some(prefix) = PREFIX.find(title) {
            recognized_prefix |= !title.starts_with('[');
            title = &title[prefix.end()..];
        } else if let Some(end) = leading_release(title) {
            title = &title[end..];
            recognized_prefix = true;
        } else {
            break;
        }
    }
    let title = without_releases(title);
    // Remove compound noise before splitting separators, but keep hyphenated subjects.
    let mut unscaled = String::with_capacity(title.len());
    let mut end = 0;
    for token in TECHNICAL.find_iter(&title) {
        if title[..token.start()]
            .chars()
            .next_back()
            .is_none_or(separator)
            && title[token.end()..].chars().next().is_none_or(separator)
        {
            unscaled.push_str(&title[end..token.start()]);
            unscaled.push(' ');
            end = token.end();
        }
    }
    unscaled.push_str(&title[end..]);
    let clean = unscaled
        .split(|c: char| c.is_whitespace() || matches!(c, '_' | '.'))
        .map(|token| token.trim_matches('-'))
        .filter(|token| !token.is_empty() && !NOISE.is_match(token))
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() {
        if folder_pack && !raw.trim().is_empty() {
            return raw.to_owned();
        }
        let fallback = stem(raw)
            .split(separator)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        return if fallback.is_empty() {
            "Senza titolo".into()
        } else {
            fallback
        };
    }
    if recognized_prefix {
        for collection in &dictionary().collections {
            if let Some(end) = alias_prefix(&clean, collection) {
                let subject = clean[end..].trim_start_matches(separator);
                if words(subject).len() >= 2 {
                    return format!("{subject} ({})", &clean[..end]);
                }
            }
        }
    }
    clean
}
