use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    Models,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFilter {
    All,
    Local,
    Dropbox,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    #[default]
    LocalDir,
    Dropbox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceStatus {
    Idle,
    Scanning,
    Unavailable,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerKind {
    FolderPack,
    ZipArchive,
    SingleFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageState {
    LocalResident,
    CloudPlaceholder,
    DropboxRemote,
    ZipEntry,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDto {
    pub id: i64,
    pub kind: SourceKind,
    pub name: String,
    pub root_uri: String,
    pub root_display_path: String,
    pub status: SourceStatus,
    pub last_error: Option<String>,
    pub last_scan_at: Option<i64>,
    pub model_count: i64,
    pub file_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropboxConnectResultDto {
    pub account_email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropboxAccountStatusDto {
    pub connected: bool,
    pub account_id: Option<String>,
    pub account_email: Option<String>,
    pub needs_reauth: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropboxRemoteFolderDto {
    pub name: String,
    pub path_display: String,
    pub path_normalized: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerSettingsDto {
    pub render_cloud_stl_in_ram: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTreeNode {
    pub id: i64,
    pub source_id: i64,
    pub parent_id: Option<i64>,
    pub rel_path: String,
    pub name: String,
    pub recursive_model_count: i64,
    pub recursive_file_count: i64,
    pub nested_folder_count: i64,
    pub children: Vec<FolderTreeNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FacetKey {
    PrintTech,
    Category,
    Theme,
    SupportState,
    Scale,
    Creator,
}

impl FacetKey {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PrintTech => "print_tech",
            Self::Category => "category",
            Self::Theme => "theme",
            Self::SupportState => "support_state",
            Self::Scale => "scale",
            Self::Creator => "creator",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagOrigin {
    Auto,
    UserOverride,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderOriginKind {
    #[default]
    Local,
    Cloud,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TagOverrideAction {
    Add,
    Exclude,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxonomyTagDto {
    pub id: i64,
    pub facet: FacetKey,
    pub slug: String,
    pub label_it: String,
    pub label_en: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTagDto {
    pub facet: FacetKey,
    pub slug: String,
    pub label_it: String,
    pub label_en: String,
    pub origin: TagOrigin,
    /// Automatic tags: 0.55–1.0; user overrides: 1.0.
    pub confidence: f64,
    pub motivation_it: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderScrubItemDto {
    pub model_id: i64,
    pub display_title: String,
    pub thumbnail: ThumbnailDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderCardDto {
    pub id: i64,
    pub source_id: i64,
    pub rel_path: String,
    pub name: String,
    pub recursive_model_count: i64,
    pub recursive_file_count: i64,
    pub nested_folder_count: i64,
    pub sample_titles: Vec<String>,
    pub has_cloud_placeholder: bool,
    pub hero_thumbnail: Option<ThumbnailDto>,
    #[serde(default)]
    pub mosaic_thumbnails: Vec<ThumbnailDto>,
    #[serde(default)]
    pub scrub_items: Vec<FolderScrubItemDto>,
    #[serde(default)]
    pub resin_model_count: i64,
    #[serde(default)]
    pub fdm_model_count: i64,
    #[serde(default)]
    pub origin_kind: FolderOriginKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThumbnailOrigin {
    CreatorImage,
    #[serde(rename = "3mf_plate")]
    ThreeMfPlate,
    LysPreview,
    WgpuRender,
    DropboxThumb,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailDto {
    pub id: i64,
    pub origin: ThumbnailOrigin,
    pub frame_count: u8,
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_frame: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeometryMetricsDto {
    pub triangle_count: u32,
    pub bbox_x_mm: f32,
    pub bbox_y_mm: f32,
    pub bbox_z_mm: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCardDto {
    pub id: i64,
    pub source_id: i64,
    #[serde(default)]
    pub source_kind: SourceKind,
    pub folder_id: Option<i64>,
    pub container_kind: ContainerKind,
    pub canonical_uri: String,
    pub display_title: String,
    pub raw_name: String,
    pub relative_path: String,
    pub primary_ext: Option<String>,
    pub has_cloud_placeholder: bool,
    pub file_count: i64,
    pub total_bytes: i64,
    pub updated_at: i64,
    pub hero_thumbnail: Option<ThumbnailDto>,
    #[serde(default)]
    pub tags: Vec<ModelTagDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCardDto {
    pub id: i64,
    pub model_id: Option<i64>,
    pub source_id: i64,
    pub folder_id: Option<i64>,
    pub parent_archive_id: Option<i64>,
    pub parent_archive_name: Option<String>,
    pub uri: String,
    pub rel_path: String,
    pub filename: String,
    pub ext: String,
    pub storage_state: StorageState,
    pub size_bytes: i64,
    pub mtime_unix: Option<i64>,
    pub thumbnail: Option<ThumbnailDto>,
    pub geometry: Option<GeometryMetricsDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lyt_references: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SearchItemDto {
    Model(ModelCardDto),
    File(FileCardDto),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchQuery {
    pub text: String,
    pub view_mode: ViewMode,
    pub source_filter: SourceFilter,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<i64>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub folder_id: Option<i64>,
    pub facets: BTreeMap<String, Vec<String>>,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultPage {
    pub total_models: i64,
    pub total_files: i64,
    pub subfolders: Vec<FolderCardDto>,
    pub items: Vec<SearchItemDto>,
    pub facet_counts: BTreeMap<String, Vec<FacetCount>>,
    pub query_time_ms: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_request_affinity: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affinity: Option<AffinityPage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AffinityPage {
    pub total: i64,
    pub items: Vec<SearchItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FacetCount {
    pub slug: String,
    pub label_it: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDetailDto {
    pub id: i64,
    pub source_id: i64,
    #[serde(default)]
    pub source_kind: SourceKind,
    pub source_name: String,
    pub container_kind: ContainerKind,
    pub canonical_uri: String,
    pub display_title: String,
    pub raw_name: String,
    pub primary_ext: Option<String>,
    pub has_cloud_placeholder: bool,
    pub file_count: i64,
    pub total_bytes: i64,
    pub updated_at: i64,
    pub hero_thumbnail: Option<ThumbnailDto>,
    pub files: Vec<FileCardDto>,
    #[serde(default)]
    pub tags: Vec<ModelTagDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStatusDto {
    pub is_running: bool,
    #[serde(default)]
    pub is_paused: bool,
    pub active_source_id: Option<i64>,
    pub pass: Option<IndexerPass>,
    pub phase_label: Option<String>,
    pub processed: u64,
    pub total: u64,
    pub current_item: Option<String>,
    pub recent_errors: Vec<IndexerErrorEvent>,
    #[serde(default)]
    pub last_notice_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum IndexerPass {
    Inventory = 1,
    Metadata = 2,
    Geometry = 3,
}

impl TryFrom<u8> for IndexerPass {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Inventory),
            2 => Ok(Self::Metadata),
            3 => Ok(Self::Geometry),
            _ => Err("expected indexer pass 1, 2 or 3"),
        }
    }
}

impl From<IndexerPass> for u8 {
    fn from(pass: IndexerPass) -> Self {
        pass as Self
    }
}

pub const INDEXER_PROGRESS: &str = "indexer://progress";
pub const INDEXER_BATCH_UPDATED: &str = "indexer://batch_updated";
pub const INDEXER_ERROR: &str = "indexer://error";
pub const INDEXER_COMPLETED: &str = "indexer://completed";
pub const VIEWER_PROGRESS: &str = "viewer://progress";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewerLoadStage {
    Download,
    Extract,
    Read,
    Parse,
    Prepare,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerProgressEvent {
    pub file_id: i64,
    pub stage: ViewerLoadStage,
    pub loaded_bytes: u64,
    pub total_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parsed_triangles: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_triangles: Option<u64>,
    pub percent: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerProgressEvent {
    pub source_id: i64,
    pub pass: IndexerPass,
    pub phase_label: String,
    pub processed: u64,
    pub total: u64,
    pub current_item: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_paused: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerBatchUpdatedEvent {
    pub source_id: i64,
    pub updated_folder_ids: Vec<i64>,
    pub updated_model_ids: Vec<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preview_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerErrorEvent {
    pub source_id: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub recoverable: bool,
    /// Assigned by the desktop scanner when it records the event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_id: Option<u64>,
}

impl IndexerErrorEvent {
    /// A single persisted notice row and the IPC selector for this event.
    pub fn notice_line(&self) -> String {
        let line = match self.path.as_deref().filter(|path| !path.is_empty()) {
            Some(path) => format!("{path}: {}", self.message),
            None => self.message.clone(),
        };
        // Archive members can contain line breaks even on Windows.
        line.replace('%', "%25")
            .replace('\r', "%0D")
            .replace('\n', "%0A")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexerCompletedEvent {
    pub source_id: Option<i64>,
    pub cancelled: bool,
    pub duration_ms: u64,
    pub models_indexed: u64,
    pub files_indexed: u64,
    pub errors_count: u64,
}
