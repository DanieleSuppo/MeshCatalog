use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension, Row};

use crate::{
    contracts::{
        ContainerKind, FacetCount, FacetKey, FileCardDto, FolderCardDto, FolderOriginKind,
        FolderScrubItemDto, FolderTreeNode, GeometryMetricsDto, ModelCardDto, ModelDetailDto,
        ModelTagDto, SearchItemDto, SearchQuery, SearchResultPage, SourceFilter, StorageState,
        TagOrigin, TaxonomyTagDto, ThumbnailDto, ThumbnailOrigin, ViewMode,
    },
    error::IpcError,
    taxonomy::{
        dictionary,
        query_parser::{parse_bilingual_query, QueryGroup},
    },
};

use super::{
    sources::source_kind_from_row, Database, StoredScrubItem, FOLDER_MOSAIC_LIMIT,
    FOLDER_SCRUB_LIMIT,
};

const SOURCE_SCOPE: &str = "(?2 IS NULL OR i.source_id=?2)
    AND (?3 IS NULL OR i.source_id IN (SELECT id FROM sources WHERE kind=?3))";
const SUBTREE: &str = "WITH RECURSIVE subtree(id,source_id) AS (
    SELECT id,source_id FROM folders WHERE id=?1
    UNION ALL SELECT f.id,f.source_id FROM subtree p JOIN folders f ON f.source_id=p.source_id AND f.parent_id=p.id
) ";
const MODEL_COLUMNS: &str = "i.id,i.source_id,i.folder_id,i.container_kind,i.canonical_uri,i.display_title,
    i.raw_name,i.primary_ext,i.has_cloud_placeholder,i.file_count,i.total_bytes,i.updated_at,s.root_uri,
    t.id,t.origin,t.frame_count,t.width,t.height,s.kind";
const FILE_COLUMNS: &str =
    "i.id,i.model_id,i.source_id,i.folder_id,i.parent_archive_id,p.filename,i.uri,
    i.rel_path,i.filename,i.ext,i.storage_state,i.size_bytes,i.mtime_unix,s.root_uri,p.uri,
    t.id,t.origin,t.frame_count,t.width,t.height,i.triangle_count,i.bbox_x_mm,i.bbox_y_mm,i.bbox_z_mm,p.storage_state";

impl Database {
    pub fn get_folder_tree(&self, filter: SourceFilter) -> Result<Vec<FolderTreeNode>, IpcError> {
        self.with_reader(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT f.id,f.source_id,f.parent_id,f.rel_path,f.name,
                f.recursive_model_count,f.recursive_file_count,f.nested_folder_count
                FROM folders f JOIN sources s ON s.id=f.source_id
                WHERE f.is_visible=1 AND (?1 IS NULL OR s.kind=?1)
                ORDER BY f.name COLLATE NOCASE,f.id",
            )?;
            let rows = statement.query_map([source_kind(filter)], |row| {
                Ok(FolderTreeNode {
                    id: row.get(0)?,
                    source_id: row.get(1)?,
                    parent_id: row.get(2)?,
                    rel_path: row.get(3)?,
                    name: row.get(4)?,
                    recursive_model_count: row.get(5)?,
                    recursive_file_count: row.get(6)?,
                    nested_folder_count: row.get(7)?,
                    children: Vec::new(),
                })
            })?;
            let mut children: BTreeMap<_, Vec<_>> = BTreeMap::new();
            for row in rows {
                let node = row?;
                children.entry(node.parent_id).or_default().push(node);
            }
            Ok(build_tree(&mut children, None))
        })
    }

    pub fn search_catalog(&self, query: &SearchQuery) -> Result<SearchResultPage, IpcError> {
        let start = Instant::now();
        let browse = query.text.trim().is_empty();
        let groups = parse_bilingual_query(&query.text);
        let has_facets = query.facets.values().any(|slugs| !slugs.is_empty());
        let filtered = !browse || has_facets;
        // Symbol-only input alone matches nothing, but cannot disable facet-only filtering.
        let matchable = browse || !groups.is_empty() || has_facets;
        let mut page = SearchResultPage {
            total_models: 0,
            total_files: 0,
            subfolders: Vec::new(),
            items: Vec::new(),
            facet_counts: BTreeMap::new(),
            query_time_ms: 0.0,
        };
        self.with_reader(|conn| {
            // Results, tags and disjunctive counts all see the same catalog revision.
            let tx = conn.unchecked_transaction()?;
            let vocabulary = taxonomy_tags(&tx)?;
            let facets = active_facets(query, &vocabulary);
            let models = Selection::new(query, ViewMode::Models, filtered, &groups);
            let files = Selection::new(query, ViewMode::Files, filtered, &groups);
            let selection = match query.view_mode {
                ViewMode::Models => &models,
                ViewMode::Files => &files,
            };
            if matchable {
                if filtered || query.folder_id.is_some() {
                    let (count, items) = selection.count_and_items(&tx, query, &facets)?;
                    page.items = items;
                    match query.view_mode {
                        ViewMode::Models => {
                            page.total_models = count;
                            page.total_files = files.count(&tx, &facets)?;
                        }
                        ViewMode::Files => {
                            page.total_models = models.count(&tx, &facets)?;
                            page.total_files = count;
                        }
                    }
                } else {
                    page.total_models = models.count(&tx, &facets)?;
                    page.total_files = files.count(&tx, &facets)?;
                }
                if !filtered {
                    page.subfolders = subfolders(&tx, query)?;
                }
            }
            let counts = if !matchable || !has_active_tags(&tx)? {
                BTreeMap::new()
            } else if !filtered && query.folder_id.is_some() {
                Selection::new(query, query.view_mode, true, &groups).facet_counts(
                    &tx,
                    &facets,
                    &vocabulary,
                )?
            } else {
                selection.facet_counts(&tx, &facets, &vocabulary)?
            };
            page.facet_counts = format_facet_counts(query, vocabulary, counts);
            tx.commit()?;
            Ok(())
        })?;
        page.query_time_ms = start.elapsed().as_secs_f64() * 1000.0;
        Ok(page)
    }

    pub fn list_taxonomy_tags(&self) -> Result<Vec<TaxonomyTagDto>, IpcError> {
        self.with_reader(|conn| Ok(taxonomy_tags(conn)?))
    }

    pub fn get_model_detail(&self, model_id: i64) -> Result<ModelDetailDto, IpcError> {
        self.with_reader(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut detail = tx.query_row(
                "SELECT i.id,i.source_id,s.name,i.container_kind,i.canonical_uri,i.display_title,i.raw_name,
                  i.primary_ext,i.has_cloud_placeholder,i.file_count,i.total_bytes,i.updated_at,t.id,t.origin,t.frame_count,t.width,t.height,s.kind
                 FROM models i JOIN sources s ON s.id=i.source_id LEFT JOIN thumbnails t ON t.id=i.hero_thumb_id WHERE i.id=?1", [model_id], |row| Ok(ModelDetailDto {
                    id: row.get(0)?, source_id: row.get(1)?, source_name: row.get(2)?, container_kind: container(row, 3)?,
                    source_kind: source_kind_from_row(row, 17)?,
                    canonical_uri: row.get(4)?, display_title: row.get(5)?, raw_name: row.get(6)?,
                    primary_ext: row.get(7)?, has_cloud_placeholder: row.get(8)?, file_count: row.get(9)?,
                    total_bytes: row.get(10)?, updated_at: row.get(11)?, hero_thumbnail: thumbnail(row, 12)?, files: Vec::new(), tags: Vec::new(),
                 }),
            ).optional()?.ok_or(IpcError::ModelNotFound)?;
            detail.files = tx.prepare_cached(&format!("SELECT {FILE_COLUMNS} FROM files i
                    JOIN sources s ON s.id=i.source_id LEFT JOIN files p ON p.id=i.parent_archive_id AND p.source_id=i.source_id
                    LEFT JOIN thumbnails t ON t.id=i.thumb_id
                    WHERE i.model_id=?1 ORDER BY i.rel_path COLLATE NOCASE,i.id"))?
                .query_map([model_id], |row| file_card(row, false))?.collect::<Result<_, _>>()?;
            let mut refs = BTreeMap::<i64, Vec<String>>::new();
            {
                let mut stmt = tx.prepare_cached("SELECT r.file_id,r.ref_path FROM file_references r JOIN files f ON f.id=r.file_id WHERE f.model_id=?1 ORDER BY r.file_id,r.ord")?;
                let mut rows = stmt.query([model_id])?;
                while let Some(row) = rows.next()? {
                    refs.entry(row.get(0)?).or_default().push(row.get(1)?);
                }
            }
            for file in &mut detail.files {
                file.lyt_references = refs.remove(&file.id);
            }
            detail.tags = model_tags(&tx, &[model_id])?.remove(&model_id).unwrap_or_default();
            tx.commit()?;
            Ok(detail)
        })
    }
}

struct ActiveFacet {
    key: Option<FacetKey>,
    tag_ids: Vec<i64>,
}

impl ActiveFacet {
    fn predicate_for(&self, alias: &str) -> String {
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

    fn predicate(&self) -> String {
        self.predicate_for("mt")
    }

    fn matches(&self, model: &str) -> String {
        format!(
            "EXISTS (SELECT 1 FROM model_tags mt WHERE mt.model_id={model} AND {})",
            self.predicate()
        )
    }
}

fn active_facets(query: &SearchQuery, vocabulary: &[TaxonomyTagDto]) -> Vec<ActiveFacet> {
    let mut facets = Vec::new();
    for (key, selected) in &query.facets {
        if selected.is_empty() {
            continue;
        }
        let tags = || vocabulary.iter().filter(|t| t.facet.as_str() == key);
        let key = tags().next().map(|t| t.facet);
        // Unknown facets cannot match or be counted. Collapse them to one failed predicate.
        if key.is_some() || !facets.iter().any(|f: &ActiveFacet| f.key.is_none()) {
            let tag_ids = tags()
                .filter(|t| selected.contains(&t.slug))
                .map(|t| t.id)
                .collect();
            facets.push(ActiveFacet { key, tag_ids });
        }
    }
    facets
}

struct FileGroup {
    fts_param: usize,
    models_sql: String,
}

struct Selection {
    view: ViewMode,
    recursive: bool,
    folder_param: Option<usize>,
    source_param: Option<usize>,
    kind_param: Option<usize>,
    cte: &'static str,
    model_groups: Vec<String>,
    file_groups: Vec<FileGroup>,
    params: Vec<Value>,
}

impl Selection {
    fn new(query: &SearchQuery, view: ViewMode, filtered: bool, groups: &[QueryGroup]) -> Self {
        let recursive = filtered && query.folder_id.is_some();
        let mut params = Vec::with_capacity(3 + groups.len() * 4);
        let folder_param = query.folder_id.map(|id| {
            params.push(Value::Integer(id));
            params.len()
        });
        let source_param = query.source_id.map(|id| {
            params.push(Value::Integer(id));
            params.len()
        });
        let kind_param = source_kind(query.source_filter).map(|kind| {
            params.push(Value::Text(kind.into()));
            params.len()
        });
        let mut selection = Self {
            view,
            recursive,
            folder_param,
            source_param,
            kind_param,
            cte: if recursive { SUBTREE } else { "" },
            model_groups: Vec::with_capacity(groups.len()),
            file_groups: Vec::with_capacity(groups.len()),
            params,
        };
        for group in groups {
            selection.add_group(group);
        }
        selection
    }

    fn add_group(&mut self, group: &QueryGroup) {
        self.params.push(Value::Text(group.fts.clone()));
        let fts_param = self.params.len();
        let model_param = if self.view == ViewMode::Files {
            self.params.push(Value::Text(format!(
                "{{title path_tokens tags_it_en}} : ({})",
                group.fts
            )));
            self.params.len()
        } else {
            fts_param
        };
        let mut models =
            format!("SELECT rowid AS id FROM models_fts WHERE models_fts MATCH ?{model_param}");
        if let Some(concept) = group.expansion {
            let facet = self.params.len() + 1;
            let slug = facet + 1;
            self.params.extend([
                Value::Text(concept.facet.as_str().into()),
                Value::Text(concept.slug.clone()),
            ]);
            models.push_str(&format!(
                " UNION SELECT mt.model_id AS id FROM tags t JOIN model_tags mt ON mt.tag_id=t.id
                WHERE t.facet=?{facet} AND t.slug=?{slug} AND mt.is_excluded=0"
            ));
        }
        match self.view {
            ViewMode::Models => self.model_groups.push(models),
            ViewMode::Files => self.file_groups.push(FileGroup {
                fts_param,
                models_sql: models,
            }),
        }
    }

    fn has_scope(&self) -> bool {
        self.folder_param.is_some() || self.source_param.is_some() || self.kind_param.is_some()
    }

    fn source_clauses(&self, alias: &str) -> Vec<String> {
        let mut clauses = Vec::with_capacity(2);
        if let Some(param) = self.source_param {
            clauses.push(format!("{alias}.source_id=?{param}"));
        }
        if let Some(param) = self.kind_param {
            clauses.push(format!(
                "{alias}.source_id IN (SELECT id FROM sources WHERE kind=?{param})"
            ));
        }
        clauses
    }

    fn scope_clauses(&self, alias: &str) -> Vec<String> {
        let mut clauses = Vec::with_capacity(3);
        if let Some(param) = self.folder_param {
            if self.recursive {
                clauses.push(format!("{alias}.folder_id IN (SELECT id FROM subtree)"));
            } else {
                clauses.push(format!("{alias}.folder_id=?{param}"));
            }
        }
        clauses.extend(self.source_clauses(alias));
        clauses
    }

    fn scope_where(&self, alias: &str) -> String {
        let clauses = self.scope_clauses(alias);
        if clauses.is_empty() {
            "1=1".into()
        } else {
            clauses.join(" AND ")
        }
    }

    fn scope_where_clause(&self, alias: &str) -> String {
        let clauses = self.scope_clauses(alias);
        if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        }
    }

    fn scope_and(&self, alias: &str) -> String {
        let clauses = self.scope_clauses(alias);
        if clauses.is_empty() {
            String::new()
        } else {
            format!(" AND {}", clauses.join(" AND "))
        }
    }

    fn source_where(&self, alias: &str) -> String {
        let clauses = self.source_clauses(alias);
        if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        }
    }

    fn source_and(&self, alias: &str) -> String {
        let clauses = self.source_clauses(alias);
        if clauses.is_empty() {
            String::new()
        } else {
            format!(" AND {}", clauses.join(" AND "))
        }
    }

    fn table(&self) -> &'static str {
        match self.view {
            ViewMode::Models => "models i",
            ViewMode::Files => "files i",
        }
    }

    fn models_from_and_where(&self, facets: &[ActiveFacet]) -> (String, String) {
        let mut clauses = self.scope_clauses("i");
        let from_sql = if self.model_groups.is_empty() {
            if self.folder_param.is_none() {
                if let Some((first, rest)) = facets.split_first() {
                    clauses.push(format!(
                        "i.id IN (SELECT mt.model_id FROM model_tags mt WHERE {})",
                        first.predicate()
                    ));
                    for facet in rest {
                        clauses.push(facet.matches("i.id"));
                    }
                }
            } else {
                for facet in facets {
                    clauses.push(facet.matches("i.id"));
                }
            }
            "models i".to_owned()
        } else {
            let hm_sql = if self.model_groups.len() == 1 {
                self.model_groups[0].clone()
            } else {
                self.model_groups
                    .iter()
                    .map(|g| format!("SELECT id FROM ({g})"))
                    .collect::<Vec<_>>()
                    .join(" INTERSECT ")
            };
            for facet in facets {
                clauses.push(facet.matches("i.id"));
            }
            format!("({hm_sql}) hm CROSS JOIN models i ON i.id=hm.id")
        };
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        (from_sql, where_sql)
    }

    fn file_group_ctes(
        &self,
        facets: &[ActiveFacet],
        include_filtered_models: bool,
    ) -> (String, String, String, &'static str) {
        let mut ctes = Vec::with_capacity(self.file_groups.len() * 2 + 2);
        for (index, group) in self.file_groups.iter().enumerate() {
            ctes.push(format!(
                "mh_{index}(id) AS MATERIALIZED ({})",
                group.models_sql
            ));
        }
        let (ff_union, extra_checks) = if self.file_groups.len() == 1 {
            ctes.push("model_hits(id) AS (SELECT id FROM mh_0)".into());
            (
                format!(
                    "SELECT rowid AS id FROM files_fts WHERE files_fts MATCH ?{}",
                    self.file_groups[0].fts_param
                ),
                String::new(),
            )
        } else {
            for (index, group) in self.file_groups.iter().enumerate() {
                ctes.push(format!(
                    "ff_{index}(id) AS MATERIALIZED (SELECT rowid FROM files_fts WHERE files_fts MATCH ?{})",
                    group.fts_param
                ));
            }
            let intersect = (0..self.file_groups.len())
                .map(|index| format!("SELECT id FROM mh_{index}"))
                .collect::<Vec<_>>()
                .join(" INTERSECT ");
            ctes.push(format!("model_hits(id) AS MATERIALIZED ({intersect})"));
            let ff_union = (0..self.file_groups.len())
                .map(|index| format!("SELECT id FROM ff_{index}"))
                .collect::<Vec<_>>()
                .join(" UNION ");
            let extra_checks: String = (0..self.file_groups.len())
                .map(|index| {
                    format!(
                        " AND (i.id IN (SELECT id FROM ff_{index})
                          OR (i.model_id IS NOT NULL AND i.model_id IN (SELECT id FROM mh_{index})))"
                    )
                })
                .collect();
            (ff_union, extra_checks)
        };
        let model_source = if include_filtered_models && !facets.is_empty() {
            let facet_exists = facets
                .iter()
                .map(|facet| facet.matches("hm.id"))
                .collect::<Vec<_>>()
                .join(" AND ");
            ctes.push(format!(
                "filtered_models(id) AS MATERIALIZED (SELECT hm.id FROM model_hits hm WHERE {facet_exists})"
            ));
            "filtered_models"
        } else {
            "model_hits"
        };
        let prefix = if self.cte.is_empty() {
            format!("WITH {} ", ctes.join(", "))
        } else {
            format!("{}, {} ", self.cte, ctes.join(", "))
        };
        (prefix, ff_union, extra_checks, model_source)
    }

    fn files_match_arms(
        &self,
        facets: &[ActiveFacet],
        with_sort: bool,
    ) -> (String, String, String) {
        let select_cols = if with_sort {
            "i.id,i.filename AS sort_name"
        } else {
            "i.id"
        };
        let (prefix, ff_union, extra_checks, model_source) = self.file_group_ctes(facets, true);
        let first_arm = format!(
            "SELECT {select_cols} FROM {model_source} fm
             CROSS JOIN files i INDEXED BY idx_files_model ON i.model_id=fm.id{}",
            self.scope_where_clause("i")
        );
        let ff_facets = if facets.is_empty() {
            String::new()
        } else {
            let checks: String = facets
                .iter()
                .map(|facet| format!(" AND {}", facet.matches("i.model_id")))
                .collect();
            format!(" AND i.model_id IS NOT NULL{checks}")
        };
        let second_arm = format!(
            "SELECT {select_cols} FROM ({ff_union}) ff
             JOIN files i ON i.id=ff.id
             WHERE NOT EXISTS (SELECT 1 FROM model_hits hm_ex WHERE hm_ex.id=i.model_id){}{extra_checks}{ff_facets}",
            self.scope_and("i")
        );
        (prefix, first_arm, second_arm)
    }

    fn files_match_select(&self, facets: &[ActiveFacet], with_sort: bool) -> (String, String) {
        let select_cols = if with_sort {
            "i.id,i.filename AS sort_name"
        } else {
            "i.id"
        };
        if !self.file_groups.is_empty() {
            let (prefix, first_arm, second_arm) = self.files_match_arms(facets, with_sort);
            return (prefix, format!("{first_arm} UNION ALL {second_arm}"));
        }
        if self.folder_param.is_none() {
            if let Some((first, rest)) = facets.split_first() {
                let distinct = if first.tag_ids.len() > 1 {
                    "DISTINCT "
                } else {
                    ""
                };
                let rest_exists: String = rest
                    .iter()
                    .map(|facet| format!(" AND {}", facet.matches("ot.model_id")))
                    .collect();
                let prefix = format!(
                    "WITH filtered_models(id) AS MATERIALIZED (
                        SELECT {distinct}ot.model_id AS id FROM model_tags ot WHERE {}{rest_exists}
                    ) ",
                    first.predicate_for("ot")
                );
                let sql = format!(
                    "SELECT {select_cols} FROM filtered_models fm
                     CROSS JOIN files i INDEXED BY idx_files_model ON i.model_id=fm.id{}",
                    self.source_where("i")
                );
                return (prefix, sql);
            }
            return (
                String::new(),
                format!(
                    "SELECT {select_cols} FROM files i{}",
                    self.source_where("i")
                ),
            );
        }
        if let Some((first, rest)) = facets.split_first() {
            let distinct = if first.tag_ids.len() > 1 {
                "DISTINCT "
            } else {
                ""
            };
            let rest_exists: String = rest
                .iter()
                .map(|facet| format!(" AND {}", facet.matches("ot.model_id")))
                .collect();
            let sql = format!(
                "SELECT {select_cols} FROM files i
                 WHERE {} AND i.model_id IN (
                    SELECT {distinct}ot.model_id FROM model_tags ot WHERE {}{rest_exists}
                 )",
                self.scope_where("i"),
                first.predicate_for("ot")
            );
            return (self.cte.to_owned(), sql);
        }
        (
            self.cte.to_owned(),
            format!(
                "SELECT {select_cols} FROM files i WHERE {}",
                self.scope_where("i")
            ),
        )
    }

    fn count(&self, conn: &Connection, facets: &[ActiveFacet]) -> rusqlite::Result<i64> {
        if self.view == ViewMode::Files && !self.file_groups.is_empty() {
            let (prefix, first_arm, second_arm) = self.files_match_arms(facets, false);
            return conn
                .prepare_cached(&format!(
                    "{prefix}SELECT (SELECT count(*) FROM ({first_arm})) + (SELECT count(*) FROM ({second_arm}))"
                ))?
                .query_row(params_from_iter(&self.params), |row| row.get(0));
        }
        if self.view == ViewMode::Files {
            if facets.is_empty() && !self.has_scope() {
                return conn
                    .prepare_cached("SELECT count(*) FROM files")?
                    .query_row([], |row| row.get(0));
            }
            let (prefix, body) = self.files_match_select(facets, false);
            return conn
                .prepare_cached(&format!("{prefix}SELECT count(*) FROM ({body})"))?
                .query_row(params_from_iter(&self.params), |row| row.get(0));
        }
        let (from_sql, where_sql) = self.models_from_and_where(facets);
        let sql = format!("{}SELECT count(*) FROM {from_sql}{where_sql}", self.cte);
        conn.prepare_cached(&sql)?
            .query_row(params_from_iter(&self.params), |row| row.get(0))
    }

    fn count_and_items(
        &self,
        conn: &Connection,
        query: &SearchQuery,
        facets: &[ActiveFacet],
    ) -> rusqlite::Result<(i64, Vec<SearchItemDto>)> {
        let (columns, joins, sort_name) = match self.view {
            ViewMode::Models => (
                MODEL_COLUMNS,
                "LEFT JOIN thumbnails t ON t.id=i.hero_thumb_id",
                "i.display_title",
            ),
            ViewMode::Files => (
                FILE_COLUMNS,
                "LEFT JOIN files p ON p.id=i.parent_archive_id AND p.source_id=i.source_id LEFT JOIN thumbnails t ON t.id=i.thumb_id",
                "i.filename",
            ),
        };
        let table = self.table();
        let (prefix, matched_sql) = if self.view == ViewMode::Files {
            let (mut prefix, body) = self.files_match_select(facets, true);
            if prefix.is_empty() {
                prefix.push_str("WITH ");
            } else {
                prefix.push_str(", ");
            }
            (prefix, body)
        } else {
            let with = if self.cte.is_empty() { "WITH " } else { ", " };
            let (from_sql, where_sql) = self.models_from_and_where(facets);
            (
                format!("{}{with}", self.cte),
                format!("SELECT i.id,{sort_name} AS sort_name FROM {from_sql}{where_sql}"),
            )
        };
        let limit_param = self.params.len() + 1;
        let offset_param = limit_param + 1;
        // Share the match work, then hydrate only the requested page. LEFT JOIN preserves the count on empty pages.
        let mut stmt = conn.prepare_cached(&format!(
            "{prefix}matched AS MATERIALIZED (
                {matched_sql}
            ), page AS (
                SELECT id,sort_name FROM matched ORDER BY sort_name COLLATE NOCASE,id LIMIT ?{limit_param} OFFSET ?{offset_param}
            )
            SELECT {columns},total.n AS result_count FROM (SELECT count(*) AS n FROM matched) total
            LEFT JOIN page ON 1 LEFT JOIN {table} ON i.id=page.id
            LEFT JOIN sources s ON s.id=i.source_id {joins}
            ORDER BY page.sort_name COLLATE NOCASE,page.id",
        ))?;
        let mut rows = stmt.query(params_from_iter(
            self.params
                .iter()
                .cloned()
                .chain([Value::from(query.limit), Value::from(query.offset)]),
        ))?;
        let mut row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let count = row.get("result_count")?;
        let mut items = Vec::new();
        while row.get_ref(0)?.as_i64_or_null()?.is_some() {
            items.push(match self.view {
                ViewMode::Models => SearchItemDto::Model(model_card(row)?),
                ViewMode::Files => SearchItemDto::File(file_card(row, true)?),
            });
            let Some(next) = rows.next()? else { break };
            row = next;
        }
        if self.view == ViewMode::Models && !items.is_empty() {
            let ids: Vec<_> = items
                .iter()
                .filter_map(|item| match item {
                    SearchItemDto::Model(model) => Some(model.id),
                    SearchItemDto::File(_) => None,
                })
                .collect();
            let mut tags = model_tags(conn, &ids)?;
            for item in &mut items {
                if let SearchItemDto::Model(model) = item {
                    model.tags = tags.remove(&model.id).unwrap_or_default();
                }
            }
        }
        Ok((count, items))
    }

    fn facet_counts(
        &self,
        conn: &Connection,
        facets: &[ActiveFacet],
        vocabulary: &[TaxonomyTagDto],
    ) -> rusqlite::Result<BTreeMap<i64, i64>> {
        if facets.len() > 64 {
            return Err(rusqlite::Error::InvalidQuery);
        }
        if facets.iter().any(|f| f.key.is_none())
            || facets.iter().filter(|f| f.tag_ids.is_empty()).count() >= 2
        {
            return Ok(BTreeMap::new());
        }
        let (prefix, candidates) = match self.view {
            ViewMode::Models => {
                let (from_sql, where_sql) = self.models_from_and_where(&[]);
                (
                    self.cte.to_owned(),
                    format!("SELECT i.id FROM {from_sql}{where_sql}"),
                )
            }
            ViewMode::Files if self.file_groups.is_empty() && self.folder_param.is_none() => (
                self.cte.to_owned(),
                format!(
                    "SELECT m.id FROM models m WHERE EXISTS (SELECT 1 FROM files i WHERE i.model_id=m.id{})",
                    self.source_and("i")
                ),
            ),
            ViewMode::Files if self.file_groups.is_empty() => (
                self.cte.to_owned(),
                format!(
                    "SELECT DISTINCT i.model_id AS id FROM files i WHERE i.model_id IS NOT NULL AND {}",
                    self.scope_where("i")
                ),
            ),
            ViewMode::Files => {
                let (prefix, ff_union, extra_checks, _) = self.file_group_ctes(&[], false);
                let scope_and = self.scope_and("i");
                (
                    prefix,
                    format!(
                        "SELECT hm.id FROM model_hits hm
                         WHERE EXISTS (SELECT 1 FROM files i WHERE i.model_id=hm.id{scope_and})
                         UNION ALL
                         SELECT DISTINCT i.model_id AS id
                         FROM ({ff_union}) ff
                         JOIN files i ON i.id=ff.id
                         WHERE i.model_id IS NOT NULL
                           AND NOT EXISTS (SELECT 1 FROM model_hits hm_ex WHERE hm_ex.id=i.model_id){scope_and}{extra_checks}"
                    ),
                )
            }
        };
        let max_id = vocabulary.iter().map(|t| t.id).max().unwrap_or(0).max(0) as usize;
        let mut pass_mask = vec![0u64; max_id + 1];
        let mut ignore_mask = vec![0u64; max_id + 1];
        let mut counts = vec![0i64; max_id + 1];
        let mut all_mask = 0u64;
        for (index, facet) in facets.iter().enumerate() {
            let bit = 1u64 << index;
            all_mask |= bit;
            for &tag_id in &facet.tag_ids {
                if let Some(slot) = usize::try_from(tag_id)
                    .ok()
                    .and_then(|idx| pass_mask.get_mut(idx))
                {
                    *slot |= bit;
                }
            }
            if let Some(key) = facet.key {
                for tag in vocabulary.iter().filter(|t| t.facet == key) {
                    if let Some(slot) = usize::try_from(tag.id)
                        .ok()
                        .and_then(|idx| ignore_mask.get_mut(idx))
                    {
                        *slot |= bit;
                    }
                }
            }
        }
        let sql = format!(
            "{prefix}SELECT c.id, mt.tag_id
             FROM ({candidates}) c
             CROSS JOIN model_tags mt INDEXED BY idx_model_tags_model
             ON mt.model_id=c.id AND mt.is_excluded=0"
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut rows = stmt.query(params_from_iter(&self.params))?;
        if facets.is_empty() {
            while let Some(row) = rows.next()? {
                let tag_id = row.get::<_, i64>(1)?;
                if let Ok(tid) = usize::try_from(tag_id) {
                    if let Some(slot) = counts.get_mut(tid) {
                        *slot += 1;
                    }
                }
            }
        } else {
            let mut current_model: Option<i64> = None;
            let mut passed = 0u64;
            let mut group_tags = Vec::with_capacity(16);
            while let Some(row) = rows.next()? {
                let model_id: i64 = row.get(0)?;
                let tag_id: i64 = row.get(1)?;
                if current_model != Some(model_id) {
                    if current_model.is_some() {
                        flush_facet_group(
                            &mut group_tags,
                            passed,
                            all_mask,
                            &ignore_mask,
                            &mut counts,
                        );
                    }
                    current_model = Some(model_id);
                    passed = 0;
                }
                if let Ok(tid) = usize::try_from(tag_id) {
                    if tid < pass_mask.len() {
                        passed |= pass_mask[tid];
                        group_tags.push(tid);
                    }
                }
            }
            if current_model.is_some() {
                flush_facet_group(&mut group_tags, passed, all_mask, &ignore_mask, &mut counts);
            }
        }
        Ok(counts
            .into_iter()
            .enumerate()
            .filter_map(|(tid, count)| (count > 0).then_some((tid as i64, count)))
            .collect())
    }
}

fn flush_facet_group(
    group_tags: &mut Vec<usize>,
    passed: u64,
    all_mask: u64,
    ignore_mask: &[u64],
    counts: &mut [i64],
) {
    let failed = all_mask & !passed;
    if (failed & failed.wrapping_sub(1)) == 0 {
        for &tid in group_tags.iter() {
            if (failed & !ignore_mask[tid]) == 0 {
                counts[tid] += 1;
            }
        }
    }
    group_tags.clear();
}

fn has_active_tags(conn: &Connection) -> rusqlite::Result<bool> {
    // Avoid materializing text candidates on large catalogs pending taxonomy backfill.
    conn.prepare_cached("SELECT EXISTS (SELECT 1 FROM model_tags WHERE is_excluded=0)")?
        .query_row([], |row| row.get(0))
}

fn format_facet_counts(
    query: &SearchQuery,
    vocabulary: Vec<TaxonomyTagDto>,
    counts: BTreeMap<i64, i64>,
) -> BTreeMap<String, Vec<FacetCount>> {
    let mut result = BTreeMap::<String, Vec<FacetCount>>::new();
    for tag in vocabulary {
        let key = tag.facet.as_str();
        let values = result.entry(key.into()).or_default();
        let count = counts.get(&tag.id).copied().unwrap_or_default();
        if count > 0
            || query
                .facets
                .get(key)
                .is_some_and(|slugs| slugs.contains(&tag.slug))
        {
            values.push(FacetCount {
                slug: tag.slug,
                label_it: tag.label_it,
                count,
            });
        }
    }
    result
}

fn taxonomy_tags(conn: &Connection) -> rusqlite::Result<Vec<TaxonomyTagDto>> {
    let mut stmt = conn.prepare_cached("SELECT facet,slug,id FROM tags")?;
    let mut ids = BTreeMap::<String, BTreeMap<String, i64>>::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        ids.entry(row.get(0)?)
            .or_default()
            .insert(row.get(1)?, row.get(2)?);
    }
    dictionary()
        .vocabulary()
        .map(|(facet, tag)| {
            let id = *ids
                .get(facet.as_str())
                .and_then(|tags| tags.get(&tag.slug))
                .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            Ok(TaxonomyTagDto {
                id,
                facet,
                slug: tag.slug.clone(),
                label_it: tag.label_it.clone(),
                label_en: tag.label_en.clone(),
            })
        })
        .collect()
}

fn model_tags(
    conn: &Connection,
    model_ids: &[i64],
) -> rusqlite::Result<BTreeMap<i64, Vec<ModelTagDto>>> {
    let mut stmt = conn.prepare_cached("SELECT mt.model_id,t.facet,t.slug,mt.origin,mt.confidence,
        CASE WHEN json_valid(mt.evidence_json) THEN json_extract(mt.evidence_json,'$.motivationIt') END
        FROM model_tags mt JOIN tags t ON t.id=mt.tag_id
        WHERE mt.model_id IN (SELECT value FROM json_each(?1)) AND mt.is_excluded=0")?;
    let mut rows = stmt.query([serde_json::json!(model_ids).to_string()])?;
    let vocabulary: BTreeMap<_, _> = dictionary()
        .vocabulary()
        .enumerate()
        .map(|(rank, (facet, tag))| ((facet.as_str(), tag.slug.as_str()), (rank, facet, tag)))
        .collect();
    let mut assigned = BTreeMap::<i64, Vec<_>>::new();
    while let Some(row) = rows.next()? {
        let key = (row.get_ref(1)?.as_str()?, row.get_ref(2)?.as_str()?);
        let Some(&(rank, facet, tag)) = vocabulary.get(&key) else {
            continue;
        };
        let origin = match row.get_ref(3)?.as_str()? {
            "auto" => TagOrigin::Auto,
            "user_override" => TagOrigin::UserOverride,
            _ => return Err(rusqlite::Error::InvalidQuery),
        };
        assigned.entry(row.get(0)?).or_default().push((
            rank,
            ModelTagDto {
                facet,
                slug: tag.slug.clone(),
                label_it: tag.label_it.clone(),
                label_en: tag.label_en.clone(),
                origin,
                confidence: row.get(4)?,
                motivation_it: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
            },
        ));
    }
    Ok(assigned
        .into_iter()
        .map(|(id, mut tags)| {
            tags.sort_unstable_by_key(|(rank, _)| *rank);
            (id, tags.into_iter().map(|(_, tag)| tag).collect())
        })
        .collect())
}

fn json_array<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    col: usize,
) -> rusqlite::Result<Vec<T>> {
    let Some(text) = row.get_ref(col)?.as_str_or_null()? else {
        return Ok(Vec::new());
    };
    serde_json::from_str(text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(col, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn subfolders(conn: &Connection, query: &SearchQuery) -> rusqlite::Result<Vec<FolderCardDto>> {
    let rows = conn.prepare_cached(&format!("SELECT i.id,i.source_id,i.rel_path,i.name,i.recursive_model_count,i.recursive_file_count,
        i.nested_folder_count,i.sample_titles_json,coalesce(json_extract(i.summary_json,'$.cloud'),0),
        coalesce(json_extract(i.summary_json,'$.local'),0),coalesce(json_extract(i.summary_json,'$.resin'),0),
        coalesce(json_extract(i.summary_json,'$.fdm'),0),coalesce(json_extract(i.summary_json,'$.placeholders'),json_extract(i.summary_json,'$.cloud'),0),
        i.hero_thumb_id,i.preview_json,i.scrub_json
        FROM folders i WHERE i.is_visible=1 AND i.parent_id IS ?1 AND {SOURCE_SCOPE} ORDER BY i.name COLLATE NOCASE,i.id"))?
        .query_map(params![query.folder_id,query.source_id,source_kind(query.source_filter)], |r| {
            let cloud = r.get::<_, i64>(8)? > 0;
            let local = r.get::<_, i64>(9)? > 0;
            let origin_kind = match (cloud, local) {
                (true, true) => FolderOriginKind::Mixed,
                (true, false) => FolderOriginKind::Cloud,
                _ => FolderOriginKind::Local,
            };
            let card = FolderCardDto { id: r.get(0)?, source_id: r.get(1)?, rel_path: r.get(2)?, name: r.get(3)?,
                recursive_model_count: r.get(4)?, recursive_file_count: r.get(5)?, nested_folder_count: r.get(6)?,
                sample_titles: json_array(r,7)?, has_cloud_placeholder: r.get::<_, i64>(12)? > 0, origin_kind,
                hero_thumbnail: None, mosaic_thumbnails: Vec::new(), scrub_items: Vec::new(),
                resin_model_count: r.get(10)?, fdm_model_count: r.get(11)? };
            let hero = r.get::<_, Option<i64>>(13)?;
            let mut seen: BTreeSet<_> = hero.into_iter().collect();
            let mosaic: Vec<_> = json_array(r,14)?.into_iter().filter(|&id| seen.insert(id)).take(FOLDER_MOSAIC_LIMIT).collect();
            let mut seen = BTreeSet::new();
            let scrub: Vec<_> = json_array::<StoredScrubItem>(r,15)?.into_iter()
                .filter(|item| seen.insert(item.model_id)).take(FOLDER_SCRUB_LIMIT).collect();
            Ok((card,hero,mosaic,scrub))
        })?.collect::<Result<Vec<_>, _>>()?;
    let ids: BTreeSet<_> = rows
        .iter()
        .flat_map(|(_, hero, mosaic, scrub)| {
            hero.iter()
                .copied()
                .chain(mosaic.iter().copied())
                .chain(scrub.iter().map(|item| item.thumb_id))
        })
        .collect();
    let mut thumbs = BTreeMap::new();
    if !ids.is_empty() {
        // One batch lookup, even when the number of IDs exceeds SQLite's variable limit.
        let mut stmt = conn.prepare_cached(
            "SELECT t.id,t.origin,t.frame_count,t.width,t.height
            FROM json_each(?1) j JOIN thumbnails t ON t.id=j.value",
        )?;
        let mut rows = stmt.query([serde_json::json!(ids).to_string()])?;
        while let Some(row) = rows.next()? {
            if let Some(thumb) = thumbnail(row, 0)? {
                thumbs.insert(thumb.id, thumb);
            }
        }
    }
    Ok(rows
        .into_iter()
        .map(|(mut card, hero, mosaic, scrub)| {
            card.hero_thumbnail = hero.and_then(|id| thumbs.get(&id).cloned());
            card.mosaic_thumbnails = mosaic
                .into_iter()
                .filter_map(|id| thumbs.get(&id).cloned())
                .collect();
            card.scrub_items = scrub
                .into_iter()
                .filter_map(|item| {
                    Some(FolderScrubItemDto {
                        model_id: item.model_id,
                        display_title: item.display_title,
                        thumbnail: thumbs.get(&item.thumb_id)?.clone(),
                    })
                })
                .collect();
            card
        })
        .collect())
}

fn build_tree(
    children: &mut BTreeMap<Option<i64>, Vec<FolderTreeNode>>,
    parent: Option<i64>,
) -> Vec<FolderTreeNode> {
    let mut nodes = children.remove(&parent).unwrap_or_default();
    for node in &mut nodes {
        node.children = build_tree(children, Some(node.id));
    }
    nodes
}

fn source_kind(filter: SourceFilter) -> Option<&'static str> {
    match filter {
        SourceFilter::All => None,
        SourceFilter::Local => Some("local_dir"),
        SourceFilter::Dropbox => Some("dropbox"),
    }
}

fn relative_to_root<'a>(uri: &'a str, root: &str) -> &'a str {
    uri.strip_prefix(root)
        .map(|path| path.trim_start_matches('/'))
        .unwrap_or(uri)
}

fn model_card(row: &Row<'_>) -> rusqlite::Result<ModelCardDto> {
    let uri: String = row.get(4)?;
    let relative_path = relative_to_root(&uri, row.get_ref(12)?.as_str()?).to_owned();
    Ok(ModelCardDto {
        id: row.get(0)?,
        source_id: row.get(1)?,
        folder_id: row.get(2)?,
        source_kind: source_kind_from_row(row, 18)?,
        container_kind: container(row, 3)?,
        canonical_uri: uri,
        display_title: row.get(5)?,
        raw_name: row.get(6)?,
        primary_ext: row.get(7)?,
        has_cloud_placeholder: row.get(8)?,
        file_count: row.get(9)?,
        total_bytes: row.get(10)?,
        updated_at: row.get(11)?,
        relative_path,
        hero_thumbnail: thumbnail(row, 13)?,
        tags: Vec::new(),
    })
}

fn file_card(row: &Row<'_>, contextual: bool) -> rusqlite::Result<FileCardDto> {
    let uri: String = row.get(6)?;
    let internal_path: String = row.get(7)?;
    let rel_path = if contextual {
        let root = row.get_ref(13)?.as_str()?;
        match row.get::<_, Option<String>>(14)? {
            Some(parent) => format!("{}/{internal_path}", relative_to_root(&parent, root)),
            None => relative_to_root(&uri, root).to_owned(),
        }
    } else {
        internal_path
    };
    let parent_storage: Option<&str> = row.get_ref(24)?.as_str_or_null()?;
    let storage_state =
        match super::assets::effective_storage(row.get_ref(10)?.as_str()?, parent_storage) {
            "local_resident" => StorageState::LocalResident,
            "cloud_placeholder" => StorageState::CloudPlaceholder,
            "dropbox_remote" => StorageState::DropboxRemote,
            "zip_entry" => StorageState::ZipEntry,
            _ => return Err(rusqlite::Error::InvalidQuery),
        };
    Ok(FileCardDto {
        id: row.get(0)?,
        model_id: row.get(1)?,
        source_id: row.get(2)?,
        folder_id: row.get(3)?,
        parent_archive_id: row.get(4)?,
        parent_archive_name: row.get(5)?,
        uri,
        rel_path,
        filename: row.get(8)?,
        ext: row.get(9)?,
        storage_state,
        size_bytes: row.get(11)?,
        mtime_unix: row.get(12)?,
        thumbnail: thumbnail(row, 15)?,
        geometry: match row.get::<_, Option<u32>>(20)? {
            Some(triangle_count) => Some(GeometryMetricsDto {
                triangle_count,
                bbox_x_mm: row.get(21)?,
                bbox_y_mm: row.get(22)?,
                bbox_z_mm: row.get(23)?,
            }),
            None => None,
        },
        lyt_references: None,
    })
}

fn thumbnail(row: &Row<'_>, start: usize) -> rusqlite::Result<Option<ThumbnailDto>> {
    let Some(id) = row.get::<_, Option<i64>>(start)? else {
        return Ok(None);
    };
    let origin = match row.get_ref(start + 1)?.as_str()? {
        "creator_image" => ThumbnailOrigin::CreatorImage,
        "3mf_plate" => ThumbnailOrigin::ThreeMfPlate,
        "lys_preview" => ThumbnailOrigin::LysPreview,
        "wgpu_render" => ThumbnailOrigin::WgpuRender,
        "dropbox_thumb" => ThumbnailOrigin::DropboxThumb,
        _ => return Ok(None),
    };
    let frame_count = row.get(start + 2)?;
    if !matches!(frame_count, 1 | 4) {
        return Ok(None);
    }
    Ok(Some(ThumbnailDto {
        id,
        origin,
        frame_count,
        width: row.get(start + 3)?,
        height: row.get(start + 4)?,
    }))
}

fn container(row: &Row<'_>, column: usize) -> rusqlite::Result<ContainerKind> {
    match row.get_ref(column)?.as_str()? {
        "folder_pack" => Ok(ContainerKind::FolderPack),
        "zip_archive" => Ok(ContainerKind::ZipArchive),
        "single_file" => Ok(ContainerKind::SingleFile),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}
