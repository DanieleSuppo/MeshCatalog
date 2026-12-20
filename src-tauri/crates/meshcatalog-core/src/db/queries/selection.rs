use std::collections::BTreeMap;

use rusqlite::{params_from_iter, types::Value, Connection};

use crate::{
    contracts::{FacetKey, SearchItemDto, SearchQuery, TaxonomyTagDto, ViewMode},
    taxonomy::{creator_token, query_parser::QueryGroup},
};

use super::{file_card, model_card, model_tags, source_kind, FILE_COLUMNS, MODEL_COLUMNS, SUBTREE};

pub(super) struct ActiveFacet {
    key: Option<FacetKey>,
    tag_ids: Vec<i64>,
}

impl ActiveFacet {
    fn predicate(&self, alias: &str) -> String {
        if self.tag_ids.is_empty() {
            return "0".into();
        }
        let ids = self
            .tag_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        format!("{alias}.is_excluded=0 AND {alias}.tag_id IN ({ids})")
    }

    fn matches(&self, model: &str) -> String {
        format!(
            "EXISTS (SELECT 1 FROM model_tags mt WHERE mt.model_id={model} AND {})",
            self.predicate("mt")
        )
    }
}

pub(super) fn active_facets(
    query: &SearchQuery,
    vocabulary: &[TaxonomyTagDto],
) -> Vec<ActiveFacet> {
    query
        .facets
        .iter()
        .filter(|(_, selected)| !selected.is_empty())
        .map(|(key, selected)| {
            let tags = || vocabulary.iter().filter(|t| t.facet.as_str() == key);
            ActiveFacet {
                key: tags().next().map(|t| t.facet),
                tag_ids: tags()
                    .filter(|t| selected.contains(&t.slug))
                    .map(|t| t.id)
                    .collect(),
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Field {
    Title,
    ModelMember,
    ModelContext,
    FileName,
    FileExtension,
    FileContext,
    ModelTextWithMembers,
    ModelNames,
    ModelText,
    FileText,
}

impl Field {
    fn columns(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::ModelMember => "file_tokens",
            Self::ModelContext => "path_tokens",
            Self::FileName => "{filename ext}",
            Self::FileExtension => "ext",
            Self::FileContext => "rel_path",
            Self::ModelTextWithMembers => "{title file_tokens path_tokens}",
            Self::ModelNames => "{title file_tokens}",
            Self::ModelText => "{title path_tokens}",
            Self::FileText => "{filename ext rel_path}",
        }
    }

    fn is_model(self) -> bool {
        !matches!(
            self,
            Self::FileName | Self::FileExtension | Self::FileContext | Self::FileText
        )
    }

    fn literal_field(self) -> Option<Self> {
        match self {
            Self::Title | Self::ModelMember | Self::FileName => Some(self),
            // Flat counts use the same literal evidence as ranked page selection.
            Self::ModelTextWithMembers => Some(Self::ModelNames),
            Self::ModelText => Some(Self::Title),
            Self::FileText => Some(Self::FileName),
            Self::ModelContext | Self::FileContext | Self::FileExtension => None,
            Self::ModelNames => Some(self),
        }
    }

    fn table(self) -> &'static str {
        if self.is_model() {
            "models_fts"
        } else {
            "files_fts"
        }
    }
}

pub(super) struct Selection<'a> {
    query: &'a SearchQuery,
    view: ViewMode,
    recursive: bool,
    groups: &'a [QueryGroup],
}

struct Statement {
    ctes: Vec<String>,
    params: Vec<Value>,
    recursive: bool,
    ranked: bool,
}

impl Statement {
    fn param(&mut self, value: Value) -> usize {
        self.params.push(value);
        self.params.len()
    }

    fn prefix(&self) -> String {
        let ctes = self.ctes.join(", ");
        match (self.recursive, ctes.is_empty()) {
            (true, false) => format!("{SUBTREE}, {ctes} "),
            (true, true) => SUBTREE.into(),
            (false, false) => format!("WITH {ctes} "),
            (false, true) => String::new(),
        }
    }

    fn fts_param(&mut self, field: Field, fts: &str) -> usize {
        self.param(Value::Text(format!("{} : ({fts})", field.columns())))
    }

    fn evidence(&self, id: &str, rank: i32) -> String {
        if self.ranked {
            format!("{id} AS id,{rank} AS class")
        } else {
            format!("{id} AS id")
        }
    }
}

impl<'a> Selection<'a> {
    pub(super) fn new(
        query: &'a SearchQuery,
        view: ViewMode,
        filtered: bool,
        groups: &'a [QueryGroup],
    ) -> Self {
        Self {
            query,
            view,
            recursive: filtered && query.folder_id.is_some(),
            groups,
        }
    }

    fn scope(&self, stmt: &mut Statement) -> Vec<String> {
        let mut clauses = Vec::new();
        if let Some(id) = self.query.folder_id {
            let param = stmt.param(id.into());
            clauses.push(if self.recursive {
                "i.folder_id IN (SELECT id FROM subtree)".into()
            } else {
                format!("i.folder_id=?{param}")
            });
        }
        if let Some(id) = self.query.source_id {
            let param = stmt.param(id.into());
            clauses.push(format!("i.source_id=?{param}"));
        }
        if let Some(kind) = source_kind(self.query.source_filter) {
            let param = stmt.param(Value::Text(kind.into()));
            clauses.push(format!(
                "i.source_id IN (SELECT id FROM sources WHERE kind=?{param})"
            ));
        }
        clauses
    }

    fn table(&self) -> &'static str {
        match self.view {
            ViewMode::Models => "models",
            ViewMode::Files => "files",
        }
    }

    fn tag_arm(&self, stmt: &Statement, tag: usize) -> String {
        let tags = format!(
            "FROM model_tags mt WHERE mt.tag_id=(SELECT id FROM tag_{tag}) AND mt.is_excluded=0"
        );
        match self.view {
            ViewMode::Models => format!("SELECT {} {tags}", stmt.evidence("mt.model_id", 0)),
            ViewMode::Files => format!(
                "SELECT {} FROM (SELECT mt.model_id {tags}) m
                CROSS JOIN files f INDEXED BY idx_files_model ON f.model_id=m.model_id",
                stmt.evidence("f.id", 0)
            ),
        }
    }

    fn text_arm(
        &self,
        stmt: &mut Statement,
        field: Field,
        rank: i32,
        fts: &str,
        attribute: Option<(usize, &str)>,
        orphan: bool,
    ) -> String {
        let table = field.table();
        let param = stmt.fts_param(field, fts);
        let (id, model, join) = match (self.view, field.is_model()) {
            (ViewMode::Models, true) => ("v.rowid", "v.rowid", ""),
            (ViewMode::Models, false) => (
                "f.model_id",
                "f.model_id",
                " CROSS JOIN files f ON f.id=v.rowid",
            ),
            (ViewMode::Files, true) => (
                "f.id",
                "v.rowid",
                " CROSS JOIN files f INDEXED BY idx_files_model ON f.model_id=v.rowid",
            ),
            (ViewMode::Files, false) if orphan || attribute.is_some() => (
                "v.rowid",
                "f.model_id",
                " CROSS JOIN files f ON f.id=v.rowid",
            ),
            (ViewMode::Files, false) => ("v.rowid", "", ""),
        };
        let mut predicate = if orphan {
            " AND f.model_id IS NULL".into()
        } else if self.view == ViewMode::Models && !field.is_model() {
            " AND f.model_id IS NOT NULL".into()
        } else {
            String::new()
        };
        if let Some((tag, literal)) = attribute {
            let literal = field
                .literal_field()
                .map(|field| {
                    let param = stmt.fts_param(field, literal);
                    format!(
                        " OR v.rowid IN (SELECT rowid FROM {table} WHERE {table} MATCH ?{param})"
                    )
                })
                .unwrap_or_default();
            // An exclusion suppresses inferred synonyms and context, not a literal name.
            predicate.push_str(&format!(" AND ({model} IS NULL OR {model} NOT IN (
                SELECT model_id FROM model_tags WHERE tag_id=(SELECT id FROM tag_{tag}) AND is_excluded=1
            ){literal})"));
        }
        format!(
            "SELECT {} FROM {table} v{join} WHERE v.{table} MATCH ?{param}{predicate}",
            stmt.evidence(id, rank)
        )
    }

    fn add_tag_lookup(stmt: &mut Statement, index: usize, facet: FacetKey, slug: &str) {
        let facet = stmt.param(Value::Text(facet.as_str().into()));
        let slug = stmt.param(Value::Text(slug.into()));
        // Tag ids are looked up in the same read snapshot as FTS and overrides.
        stmt.ctes.push(format!(
            "tag_{index}(id) AS (SELECT id FROM tags WHERE facet=?{facet} AND slug=?{slug})"
        ));
    }

    fn add_group(&self, stmt: &mut Statement, index: usize, group: &QueryGroup) {
        let mut arms = Vec::new();
        let (fts, attribute) = match group {
            QueryGroup::Text { fts, .. } => (Some(fts.as_str()), None),
            QueryGroup::Attribute {
                facet,
                slug,
                fts,
                literal,
            } => {
                Self::add_tag_lookup(stmt, index, *facet, slug);
                arms.push(self.tag_arm(stmt, index));
                (Some(fts.as_str()), Some((index, literal.as_str())))
            }
            QueryGroup::Creator(slug) => {
                Self::add_tag_lookup(stmt, index, FacetKey::Creator, slug);
                arms.push(self.tag_arm(stmt, index));
                if self.view == ViewMode::Files {
                    let fts = format!("\"{}\"", creator_token(slug));
                    arms.push(self.text_arm(stmt, Field::FileContext, 2, &fts, None, true));
                }
                (None, None)
            }
            QueryGroup::Theme(slug) => {
                Self::add_tag_lookup(stmt, index, FacetKey::Theme, slug);
                arms.push(self.tag_arm(stmt, index));
                (None, None)
            }
            QueryGroup::Extension(fts) => {
                let arm = self.text_arm(stmt, Field::FileExtension, 1, fts, None, false);
                arms.push(if self.view == ViewMode::Models {
                    format!("SELECT DISTINCT * FROM ({arm})")
                } else {
                    arm
                });
                (None, None)
            }
        };
        if let Some(fts) = fts {
            let fields: &[(Field, i32)] = match (stmt.ranked, self.view) {
                (true, ViewMode::Models) => &[
                    (Field::Title, 0),
                    (Field::ModelMember, 1),
                    (Field::ModelContext, 2),
                    (Field::FileContext, 2),
                ],
                (true, ViewMode::Files) => &[
                    (Field::Title, 0),
                    (Field::FileName, 1),
                    (Field::ModelContext, 2),
                    (Field::FileContext, 2),
                ],
                (false, ViewMode::Models) => {
                    &[(Field::ModelTextWithMembers, 0), (Field::FileContext, 0)]
                }
                (false, ViewMode::Files) => &[(Field::ModelText, 0), (Field::FileText, 0)],
            };
            arms.extend(
                fields
                    .iter()
                    .map(|&(field, rank)| self.text_arm(stmt, field, rank, fts, attribute, false)),
            );
        }
        let sql = if stmt.ranked && arms.len() > 1 {
            format!(
                "SELECT id,min(class) AS class FROM ({}) GROUP BY id",
                arms.join(" UNION ALL ")
            )
        } else if arms.len() > 1 {
            format!("SELECT DISTINCT id FROM ({})", arms.join(" UNION ALL "))
        } else {
            arms.pop().expect("at least one proof for any concept")
        };
        let materialized = if self.groups.len() > 1 {
            "MATERIALIZED "
        } else {
            ""
        };
        stmt.ctes.push(format!("g{index} AS {materialized}({sql})"));
    }

    fn candidates(&self, stmt: &mut Statement, facets: &[ActiveFacet], projection: &str) -> String {
        let mut clauses = self.scope(stmt);
        let table = self.table();
        let model = if self.view == ViewMode::Models {
            "i.id"
        } else {
            "i.model_id"
        };
        if let Some((first, rest)) = facets.split_first() {
            let pred = first.predicate("seed");
            let distinct = if first.tag_ids.len() > 1 {
                "DISTINCT "
            } else {
                ""
            };
            let rest: String = rest
                .iter()
                .map(|facet| format!(" AND {}", facet.matches("seed.model_id")))
                .collect();
            stmt.ctes.push(format!(
                "selected AS (SELECT {distinct}seed.model_id FROM model_tags seed WHERE {pred}{rest})"
            ));
        }
        let from = if self.groups.is_empty() {
            if facets.is_empty() {
                format!("{table} i")
            } else {
                let index = if self.view == ViewMode::Files {
                    " INDEXED BY idx_files_model"
                } else {
                    ""
                };
                format!("selected s CROSS JOIN {table} i{index} ON {model}=s.model_id")
            }
        } else {
            for (index, group) in self.groups.iter().enumerate() {
                self.add_group(stmt, index, group);
            }
            if !facets.is_empty() {
                clauses.push(format!("{model} IN (SELECT model_id FROM selected)"));
            }
            if self.groups.len() == 1 {
                format!("g0 h CROSS JOIN {table} i ON i.id=h.id")
            } else {
                let indices = 0..self.groups.len();
                let sql = if stmt.ranked {
                    let classes = indices
                        .clone()
                        .map(|n| format!("g{n}.class"))
                        .collect::<Vec<_>>()
                        .join(",");
                    let joins: String = indices
                        .skip(1)
                        .map(|n| format!(" JOIN g{n} USING(id)"))
                        .collect();
                    format!("SELECT g0.id,max({classes}) AS class FROM g0{joins}")
                } else {
                    let rest = indices
                        .skip(1)
                        .map(|n| format!("id IN (SELECT id FROM g{n})"))
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    format!("SELECT id FROM g0 WHERE {rest}")
                };
                stmt.ctes.push(format!("hits AS ({sql})"));
                format!("hits h CROSS JOIN {table} i ON i.id=h.id")
            }
        };
        let predicate = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        format!("SELECT {projection} FROM {from}{predicate}")
    }

    fn statement(&self, ranked: bool) -> Statement {
        Statement {
            ctes: Vec::new(),
            params: Vec::new(),
            recursive: self.recursive,
            ranked,
        }
    }

    fn count_statement(&self, facets: &[ActiveFacet]) -> (Statement, String) {
        let mut stmt = self.statement(false);
        let candidates = self.candidates(&mut stmt, facets, "1");
        let sql = format!("{}SELECT count(*) FROM ({candidates})", stmt.prefix());
        (stmt, sql)
    }

    pub(super) fn count(&self, conn: &Connection, facets: &[ActiveFacet]) -> rusqlite::Result<i64> {
        let (stmt, sql) = self.count_statement(facets);
        conn.prepare_cached(&sql)?
            .query_row(params_from_iter(&stmt.params), |row| row.get(0))
    }

    fn items_statement(&self, facets: &[ActiveFacet]) -> (Statement, String) {
        let (columns, joins, name) = match self.view {
            ViewMode::Models => (MODEL_COLUMNS, "LEFT JOIN ready_thumbnails t ON t.id=i.hero_thumb_id", "i.display_title"),
            ViewMode::Files => (FILE_COLUMNS, "LEFT JOIN files p ON p.id=i.parent_archive_id AND p.source_id=i.source_id LEFT JOIN ready_thumbnails t ON t.id=i.thumb_id", "i.filename"),
        };
        let ranked = !self.groups.is_empty();
        let (class, order) = if ranked {
            (", h.class", "class,sort_name COLLATE NOCASE,i.id")
        } else {
            ("", "sort_name COLLATE NOCASE,i.id")
        };
        let mut stmt = self.statement(ranked);
        let body = self.candidates(
            &mut stmt,
            facets,
            &format!("i.id,{name} AS sort_name{class}"),
        );
        let limit = stmt.param(Value::from(self.query.limit));
        let offset = stmt.param(Value::from(self.query.offset));
        let order_page = if ranked {
            "page.class,page.sort_name COLLATE NOCASE,page.id"
        } else {
            "page.sort_name COLLATE NOCASE,page.id"
        };
        let prefix = stmt.prefix();
        let with = if prefix.is_empty() { "WITH " } else { ", " };
        let table = self.table();
        let sql = format!(
            "{prefix}{with}page AS MATERIALIZED (
            {body} ORDER BY {order} LIMIT ?{limit} OFFSET ?{offset}
        ) SELECT {columns} FROM page CROSS JOIN {table} i ON i.id=page.id
           JOIN sources s ON s.id=i.source_id {joins} ORDER BY {order_page}"
        );
        (stmt, sql)
    }

    pub(super) fn items(
        &self,
        conn: &Connection,
        facets: &[ActiveFacet],
    ) -> rusqlite::Result<Vec<SearchItemDto>> {
        if self.query.limit == 0 {
            return Ok(Vec::new());
        }
        let (stmt, sql) = self.items_statement(facets);
        let mut items = conn
            .prepare_cached(&sql)?
            .query_map(params_from_iter(&stmt.params), |row| match self.view {
                ViewMode::Models => Ok(SearchItemDto::Model(model_card(row)?)),
                ViewMode::Files => Ok(SearchItemDto::File(file_card(row, true)?)),
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if self.view == ViewMode::Models && !items.is_empty() {
            let ids: Vec<_> = items
                .iter()
                .filter_map(|item| match item {
                    SearchItemDto::Model(model) => Some(model.id),
                    _ => None,
                })
                .collect();
            let mut tags = model_tags(conn, &ids)?;
            for item in &mut items {
                if let SearchItemDto::Model(model) = item {
                    model.tags = tags.remove(&model.id).unwrap_or_default();
                }
            }
        }
        Ok(items)
    }

    fn statistics_statement(&self) -> (Statement, String) {
        let mut stmt = self.statement(false);
        let model = if self.view == ViewMode::Models {
            "i.id"
        } else {
            "i.model_id"
        };
        let body = self.candidates(&mut stmt, &[], &format!("{model} AS model_id"));
        let weighted = if self.view == ViewMode::Files {
            // File matches are distinct first. Files of one model share its complete facet mask.
            format!("SELECT model_id,count(*) AS weight FROM ({body}) GROUP BY model_id")
        } else {
            format!("SELECT model_id,1 AS weight FROM ({body})")
        };
        let sql = format!("{}SELECT c.model_id,mt.tag_id,c.weight FROM ({weighted}) c
            LEFT JOIN model_tags mt INDEXED BY idx_model_tags_model ON mt.model_id=c.model_id AND mt.is_excluded=0", stmt.prefix());
        (stmt, sql)
    }

    pub(super) fn statistics(
        &self,
        conn: &Connection,
        facets: &[ActiveFacet],
        vocabulary: &[TaxonomyTagDto],
    ) -> rusqlite::Result<(i64, BTreeMap<i64, i64>)> {
        if facets.iter().any(|f| f.key.is_none())
            || facets.iter().filter(|f| f.tag_ids.is_empty()).count() >= 2
        {
            return Ok((0, BTreeMap::new()));
        }
        let max_id = vocabulary.iter().map(|t| t.id).max().unwrap_or(0) as usize;
        let mut pass_mask = vec![0u64; max_id + 1];
        let mut ignore_mask = vec![0u64; max_id + 1];
        let mut counts = vec![0i64; max_id + 1];
        for (index, facet) in facets.iter().enumerate() {
            let bit = 1u64 << index;
            for &id in &facet.tag_ids {
                pass_mask[id as usize] |= bit;
            }
            for tag in vocabulary.iter().filter(|t| Some(t.facet) == facet.key) {
                ignore_mask[tag.id as usize] |= bit;
            }
        }
        let all_mask = (1u64 << facets.len()) - 1;
        let (stmt, sql) = self.statistics_statement();
        let mut sql = conn.prepare_cached(&sql)?;
        let mut rows = sql.query(params_from_iter(&stmt.params))?;
        let mut current = None;
        let mut passed = 0;
        let mut weight = 0i64;
        let mut total = 0;
        let mut group = Vec::with_capacity(16);
        let mut flush = |group: &mut Vec<usize>, passed: u64, weight| {
            let failed = all_mask & !passed;
            if failed == 0 {
                total += weight;
            }
            for tag in group.drain(..) {
                if failed & !ignore_mask[tag] == 0 {
                    counts[tag] += weight;
                }
            }
        };
        while let Some(row) = rows.next()? {
            let id: Option<i64> = row.get(0)?;
            if current != Some(id) {
                flush(&mut group, passed, weight);
                current = Some(id);
                passed = 0;
                weight = row.get(2)?;
            }
            if let Some(tag) = row
                .get::<_, Option<i64>>(1)?
                .and_then(|id| usize::try_from(id).ok())
            {
                if tag < pass_mask.len() {
                    passed |= pass_mask[tag];
                    group.push(tag);
                }
            }
        }
        flush(&mut group, passed, weight);
        Ok((
            total,
            counts
                .into_iter()
                .enumerate()
                .filter_map(|(id, count)| (count > 0).then_some((id as i64, count)))
                .collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        contracts::SourceFilter, db::Database, taxonomy::query_parser::parse_bilingual_query,
    };

    #[test]
    fn matching_uses_set_based_fts_in_both_page_and_count_plans() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(&dir.path().join("query-plan.sqlite")).unwrap();
        db.with_reader(|conn| {
            for text in [".st", "dragon city", "fantasy wall", "ZZZ999999"] {
                let query = SearchQuery {
                    text: text.into(),
                    view_mode: ViewMode::Models,
                    source_filter: SourceFilter::Local,
                    source_id: Some(1),
                    folder_id: Some(2),
                    facets: BTreeMap::new(),
                    limit: 96,
                    offset: 49_000,
                };
                let groups = parse_bilingual_query(text);
                for view in [ViewMode::Models, ViewMode::Files] {
                    let selection = Selection::new(&query, view, true, &groups);
                    let facets = [ActiveFacet {
                        key: Some(FacetKey::Category),
                        tag_ids: vec![1],
                    }];
                    for (shape, (stmt, sql)) in [
                        ("count", selection.count_statement(&facets)),
                        ("facets", selection.statistics_statement()),
                        ("page", selection.items_statement(&facets)),
                    ] {
                        let mut explain = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                        let lines: BTreeMap<i64, (i64, String)> = explain
                            .query_map(params_from_iter(&stmt.params), |r| {
                                Ok((r.get(0)?, (r.get(1)?, r.get(3)?)))
                            })?
                            .collect::<Result<_, _>>()?;
                        assert!(
                            lines
                                .values()
                                .any(|(_, detail)| detail.contains("VIRTUAL TABLE INDEX")),
                            "{lines:?}"
                        );
                        for (parent, _) in lines
                            .values()
                            .filter(|(_, detail)| detail.contains("VIRTUAL TABLE INDEX"))
                        {
                            let mut ancestor = lines.get(parent);
                            while let Some((parent, detail)) = ancestor {
                                assert!(!detail.contains("CORRELATED"), "{lines:?}");
                                ancestor = lines.get(parent);
                            }
                        }
                        let detail_count = |needle: &str| {
                            lines
                                .values()
                                .filter(|(_, detail)| detail.contains(needle))
                                .count()
                        };
                        match shape {
                            "count" => {
                                assert_eq!(detail_count("ORDER BY"), 0, "{lines:?}");
                                assert_eq!(detail_count("GROUP BY"), 0, "{lines:?}");
                            }
                            "facets" => {
                                assert_eq!(detail_count("ORDER BY"), 0, "{lines:?}");
                                // Files may group distinct matching files by model for facet weights, not rank.
                                assert!(
                                    detail_count("GROUP BY")
                                        <= usize::from(view == ViewMode::Files),
                                    "{lines:?}"
                                );
                            }
                            _ => {
                                assert_eq!(detail_count("MATERIALIZE page"), 1, "{lines:?}");
                                assert!(detail_count("ORDER BY") >= 1, "{lines:?}");
                            }
                        }
                        for value in &stmt.params {
                            if let Value::Text(value) = value {
                                if value.contains('"') {
                                    assert!(value.contains(" : ("), "unscoped MATCH: {value}");
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        })
        .unwrap();
    }
}
