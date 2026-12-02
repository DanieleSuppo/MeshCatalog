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
                Selection::new(query, query.view_mode, true, &groups).facet_counts(&tx, &facets)?
            } else {
                selection.facet_counts(&tx, &facets)?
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
    fn predicate(&self) -> String {
        if self.tag_ids.is_empty() {
            return "0".into();
        }
        let ids = self
            .tag_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        format!("mt.is_excluded=0 AND mt.tag_id IN ({ids})")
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

struct Selection {
    view: ViewMode,
    cte: &'static str,
    predicate: String,
    params: Vec<Value>,
}

impl Selection {
    fn new(query: &SearchQuery, view: ViewMode, filtered: bool, groups: &[QueryGroup]) -> Self {
        let recursive = filtered && query.folder_id.is_some();
        let folder = match (recursive, query.folder_id) {
            (true, _) => "i.folder_id IN (SELECT id FROM subtree)",
            (false, Some(_)) => "i.folder_id=?1",
            (false, None) => "?1 IS NULL",
        };
        let mut selection = Self {
            view,
            cte: if recursive { SUBTREE } else { "" },
            predicate: format!("{folder} AND {SOURCE_SCOPE}"),
            params: vec![
                query.folder_id.map_or(Value::Null, Value::Integer),
                query.source_id.map_or(Value::Null, Value::Integer),
                source_kind(query.source_filter).map_or(Value::Null, |s| Value::Text(s.into())),
            ],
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
            format!("SELECT rowid FROM models_fts WHERE models_fts MATCH ?{model_param}");
        if let Some(concept) = group.expansion {
            let facet = self.params.len() + 1;
            let slug = facet + 1;
            self.params.extend([
                Value::Text(concept.facet.as_str().into()),
                Value::Text(concept.slug.clone()),
            ]);
            models.push_str(&format!(
                " UNION SELECT mt.model_id FROM tags t JOIN model_tags mt ON mt.tag_id=t.id
                WHERE t.facet=?{facet} AND t.slug=?{slug} AND mt.is_excluded=0"
            ));
        }
        let hits = match self.view {
            ViewMode::Models => models,
            ViewMode::Files => format!("SELECT rowid FROM files_fts WHERE files_fts MATCH ?{fts_param}
                UNION ALL SELECT f.id FROM ({models}) hits JOIN files f INDEXED BY idx_files_model ON f.model_id=hits.rowid"),
        };
        self.predicate.push_str(&format!(" AND i.id IN ({hits})"));
    }

    fn table(&self) -> &'static str {
        match self.view {
            ViewMode::Models => "models i",
            ViewMode::Files => "files i",
        }
    }

    fn filter_sql(&self, facets: &[ActiveFacet]) -> String {
        match (self.view, facets.split_first()) {
            (ViewMode::Files, Some((first, rest))) => {
                // Match facets once per parent, rather than evaluating them for each child file.
                let other: String = rest
                    .iter()
                    .map(|facet| format!(" AND {}", facet.matches("m.id")))
                    .collect();
                let first = first.predicate();
                format!(
                    " AND i.model_id IN (SELECT m.id FROM models m
                    WHERE m.id IN (SELECT mt.model_id FROM model_tags mt WHERE {first}){other})"
                )
            }
            (ViewMode::Models, _) => facets
                .iter()
                .map(|facet| format!(" AND {}", facet.matches("i.id")))
                .collect(),
            (ViewMode::Files, None) => String::new(),
        }
    }

    fn count(&self, conn: &Connection, facets: &[ActiveFacet]) -> rusqlite::Result<i64> {
        let Self {
            cte,
            predicate,
            params,
            ..
        } = self;
        conn.prepare_cached(&format!(
            "{cte}SELECT count(*) FROM {} WHERE {predicate}{}",
            self.table(),
            self.filter_sql(facets)
        ))?
        .query_row(params_from_iter(params), |row| row.get(0))
    }

    fn count_and_items(
        &self,
        conn: &Connection,
        query: &SearchQuery,
        facets: &[ActiveFacet],
    ) -> rusqlite::Result<(i64, Vec<SearchItemDto>)> {
        let Self {
            cte,
            predicate,
            params,
            view,
        } = self;
        let (columns, joins, sort_name) = match view {
            ViewMode::Models => (MODEL_COLUMNS, "LEFT JOIN thumbnails t ON t.id=i.hero_thumb_id", "i.display_title"),
            ViewMode::Files => (
                FILE_COLUMNS,
                "LEFT JOIN files p ON p.id=i.parent_archive_id AND p.source_id=i.source_id LEFT JOIN thumbnails t ON t.id=i.thumb_id",
                "i.filename",
            ),
        };
        let with = if cte.is_empty() { "WITH " } else { ", " };
        let table = self.table();
        // Share the match work, then hydrate only the requested page. LEFT JOIN preserves the count on empty pages.
        let mut stmt = conn.prepare_cached(&format!(
            "{cte}{with}matched AS MATERIALIZED (
                SELECT i.id,{sort_name} AS sort_name FROM {table} WHERE {predicate}{}
            ), page AS (
                SELECT id,sort_name FROM matched ORDER BY sort_name COLLATE NOCASE,id LIMIT ? OFFSET ?
            )
            SELECT {columns},total.n AS result_count FROM (SELECT count(*) AS n FROM matched) total
            LEFT JOIN page ON 1 LEFT JOIN {table} ON i.id=page.id
            LEFT JOIN sources s ON s.id=i.source_id {joins}
            ORDER BY page.sort_name COLLATE NOCASE,page.id",
            self.filter_sql(facets)
        ))?;
        let mut rows = stmt.query(params_from_iter(
            params
                .iter()
                .cloned()
                .chain([Value::from(query.limit), Value::from(query.offset)]),
        ))?;
        let mut row = rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let count = row.get("result_count")?;
        let mut items = Vec::new();
        while row.get_ref(0)?.as_i64_or_null()?.is_some() {
            items.push(match view {
                ViewMode::Models => SearchItemDto::Model(model_card(row)?),
                ViewMode::Files => SearchItemDto::File(file_card(row, true)?),
            });
            let Some(next) = rows.next()? else { break };
            row = next;
        }
        if *view == ViewMode::Models && !items.is_empty() {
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
    ) -> rusqlite::Result<BTreeMap<i64, i64>> {
        let Self {
            cte,
            predicate,
            params,
            ..
        } = self;
        let candidates = match self.view {
            ViewMode::Models => format!("SELECT i.id FROM models i WHERE {predicate}"),
            ViewMode::Files => format!("SELECT DISTINCT i.model_id AS id FROM files i WHERE {predicate} AND i.model_id IS NOT NULL"),
        };
        let sql = if facets.is_empty() {
            format!(
                "{cte}SELECT mt.tag_id,count(*) FROM model_tags mt WHERE mt.is_excluded=0
                AND mt.model_id IN ({candidates}) GROUP BY mt.tag_id"
            )
        } else {
            // An option counts if its model fails no other facet. Compute that mask once per model.
            let mut failed = String::from("0");
            let mut ignored = Vec::new();
            for (index, facet) in facets.iter().enumerate() {
                let bit = 1 << index;
                failed.push_str(&format!(" + (NOT {}) * {bit}", facet.matches("c.id")));
                if let Some(key) = facet.key {
                    ignored.push(format!("WHEN '{}' THEN {bit}", key.as_str()));
                }
            }
            let ignored = if ignored.is_empty() {
                "0".into()
            } else {
                format!("CASE t.facet {} ELSE 0 END", ignored.join(" "))
            };
            let cte = if cte.is_empty() {
                "WITH ".into()
            } else {
                format!("{cte}, ")
            };
            format!("{cte}evaluated AS MATERIALIZED (SELECT c.id, {failed} AS failed FROM ({candidates}) c)
                SELECT mt.tag_id,count(*) FROM evaluated e JOIN model_tags mt ON mt.model_id=e.id AND mt.is_excluded=0
                JOIN tags t ON t.id=mt.tag_id WHERE (e.failed & ~({ignored}))=0 GROUP BY mt.tag_id")
        };
        conn.prepare_cached(&sql)?
            .query_map(params_from_iter(params), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect()
    }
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
