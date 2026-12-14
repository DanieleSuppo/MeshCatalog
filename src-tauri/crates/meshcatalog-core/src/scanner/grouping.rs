use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use regex::Regex;

use super::{
    title::{is_pose_code, is_pose_explicit},
    walker::{InventoryEntry, WalkCoverage},
};

static SCALE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:\d+(?:[.,]\d+)?\s*mm|1[_-]\d+)$").unwrap());

pub(crate) fn is_image(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "webp")
}

pub(crate) fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

pub(crate) fn technical(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "stl"
            | "stls"
            | "lys"
            | "3mf"
            | "presupported"
            | "pre-supported"
            | "supported"
            | "unsupported"
            | "images"
            | "renders"
            | "render"
            | "lychee"
            | "files"
    ) || SCALE.is_match(name)
}

pub(crate) fn absorbable_candidate(name: &str) -> bool {
    technical(name) || is_pose_explicit(name) || is_pose_code(name)
}

#[derive(Default)]
struct Directory<'a> {
    name: &'a str,
    children: Vec<&'a str>,
    files: Vec<Member<'a>>,
    opaque: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Member<'a> {
    pub path: &'a str,
    pub name: &'a str,
    pub ext: &'a str,
    pub cloud: bool,
}

pub(crate) struct Model<'a> {
    pub path: &'a str,
    pub folder: &'a str,
    pub name: &'a str,
    pub kind: &'static str,
    pub members: Vec<Member<'a>>,
}

#[derive(Default)]
pub(crate) struct Grouping<'a> {
    pub models: Vec<Model<'a>>,
    pub orphans: Vec<Member<'a>>,
    pub folded: BTreeSet<&'a str>,
    incomplete_packs: BTreeSet<String>,
}

impl Grouping<'_> {
    pub fn incomplete_pack(&self, path: &str) -> bool {
        !self.incomplete_packs.is_empty()
            && self.incomplete_packs.contains(&WalkCoverage::key(path))
    }
}

pub(crate) fn group<'a>(
    entries: &'a [InventoryEntry],
    coverage: &WalkCoverage,
    was_pack: impl Fn(&str) -> bool,
) -> Grouping<'a> {
    let mut dirs = BTreeMap::<&str, Directory>::new();
    for entry in entries {
        match entry {
            InventoryEntry::Directory {
                rel_path,
                name,
                opaque,
            } => {
                let dir = dirs.entry(rel_path).or_default();
                dir.name = name;
                dir.opaque = *opaque;
                if !rel_path.is_empty() {
                    dirs.entry(parent_path(rel_path))
                        .or_default()
                        .children
                        .push(rel_path);
                }
            }
            InventoryEntry::File {
                rel_path,
                name,
                ext,
                metadata,
            } => {
                dirs.entry(parent_path(rel_path))
                    .or_default()
                    .files
                    .push(Member {
                        path: rel_path,
                        name,
                        ext,
                        cloud: metadata.flags.is_placeholder(),
                    });
            }
            InventoryEntry::UnobservedLink { .. } => {}
        }
    }
    let mut result = Grouping::default();
    // A failed metadata lookup may leave no Directory in the inventory.
    // Only gaps in technical/pose subtrees can justify keeping a partial pack.
    let mut gaps = BTreeMap::new();
    for gap in coverage.gaps().filter(|path| !path.is_empty()) {
        let name = gap.rsplit('/').next().unwrap_or(gap);
        let status = if absorbable_candidate(name) {
            Absorption::Partial
        } else {
            Absorption::Blocked
        };
        let parent = gaps.entry(parent_path(gap)).or_insert(Absorption::Complete);
        *parent = (*parent).max(status);
    }
    let mut frozen_packs = BTreeSet::new();
    for (&path, dir) in &dirs {
        if result.folded.contains(path) {
            continue;
        }
        let direct_zip = dir.files.iter().any(|file| file.ext == "zip");
        result
            .models
            .extend(dir.files.iter().filter(|f| f.ext == "zip").map(|f| Model {
                path: f.path,
                folder: path,
                name: f.name,
                kind: "zip_archive",
                members: vec![*f],
            }));
        if coverage.unobserved(path) && was_pack(path) {
            frozen_packs.insert(path);
            continue;
        }
        let mut frozen_descendant = false;
        let mut anc = path;
        while !parent_path(anc).is_empty() {
            let seg = anc.rsplit('/').next().unwrap_or(anc);
            if !absorbable_candidate(seg) {
                break;
            }
            let parent = parent_path(anc);
            if frozen_packs.contains(parent) {
                frozen_descendant = true;
                break;
            }
            anc = parent;
        }
        if frozen_descendant {
            continue;
        }
        let mut members: Vec<_> = dir
            .files
            .iter()
            .copied()
            .filter(|f| f.ext != "zip")
            .collect();
        let has_direct_non_zip = !members.is_empty();
        let mut absorbed_dirs = Vec::new();
        let key = WalkCoverage::key(path);
        let mut status = gaps
            .get(key.as_str())
            .copied()
            .unwrap_or(Absorption::Complete);
        if !path.is_empty() {
            for &child in &dir.children {
                let child_status =
                    subtree_status(child, &dirs, coverage, &gaps, false, has_direct_non_zip);
                status = status.max(child_status);
                if child_status == Absorption::Complete {
                    collect_subtree(child, &dirs, &mut members, &mut absorbed_dirs);
                }
            }
        }
        let eligible =
            !path.is_empty() && !technical(dir.name) && !direct_zip && !coverage.unobserved(path);
        let leaf = eligible && status == Absorption::Complete;
        let partial_pack = eligible && status == Absorption::Partial;
        if partial_pack {
            result.incomplete_packs.insert(key);
            if was_pack(path) {
                frozen_packs.insert(path);
                continue;
            }
        }
        let shapes = members.iter().filter(|f| !is_image(f.ext)).count();
        if shapes == 0 {
            result
                .orphans
                .extend(dir.files.iter().copied().filter(|f| is_image(f.ext)));
            continue;
        }
        members.sort_unstable_by_key(|f| (is_image(f.ext), f.path));
        result.folded.extend(absorbed_dirs.iter().copied());
        let indirect_leaf = leaf && parent_path(members[0].path) != path;
        if ((leaf || partial_pack) && members.len() >= 2) || indirect_leaf {
            if leaf {
                result.folded.insert(path);
            }
            result.models.push(Model {
                path,
                folder: if leaf { parent_path(path) } else { path },
                name: dir.name,
                kind: "folder_pack",
                members,
            });
        } else {
            for file in members {
                if is_image(file.ext) {
                    result.orphans.push(file);
                } else {
                    result.models.push(Model {
                        path: file.path,
                        folder: path,
                        name: file.name,
                        kind: "single_file",
                        members: vec![file],
                    });
                }
            }
        }
    }
    result.models.sort_unstable_by_key(|model| model.path);
    result
}

// A known container anywhere below a technical child outweighs a gap elsewhere.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Absorption {
    Complete,
    Partial,
    Blocked,
}

fn subtree_status(
    node: &str,
    dirs: &BTreeMap<&str, Directory<'_>>,
    coverage: &WalkCoverage,
    gaps: &BTreeMap<&str, Absorption>,
    under_tech_or_pose: bool,
    parent_has_direct_non_zip_files: bool,
) -> Absorption {
    let d = &dirs[node];
    if !absorbable_candidate(d.name) || d.files.iter().any(|f| f.ext == "zip") {
        return Absorption::Blocked;
    }
    if d.opaque || coverage.unobserved(node) {
        return Absorption::Partial;
    }
    if is_pose_code(d.name)
        && !under_tech_or_pose
        && !parent_has_direct_non_zip_files
        && !d
            .children
            .iter()
            .any(|&c| technical(dirs[c].name) || is_pose_explicit(dirs[c].name))
    {
        return Absorption::Blocked;
    }
    let mut status = gaps
        .get(WalkCoverage::key(node).as_str())
        .copied()
        .unwrap_or(Absorption::Complete);
    for &child in &d.children {
        status = status.max(subtree_status(child, dirs, coverage, gaps, true, false));
        if status == Absorption::Blocked {
            break;
        }
    }
    status
}

fn collect_subtree<'a>(
    node: &'a str,
    dirs: &BTreeMap<&'a str, Directory<'a>>,
    members: &mut Vec<Member<'a>>,
    absorbed_dirs: &mut Vec<&'a str>,
) {
    let d = &dirs[node];
    members.extend(&d.files);
    absorbed_dirs.push(node);
    for &c in &d.children {
        collect_subtree(c, dirs, members, absorbed_dirs);
    }
}
