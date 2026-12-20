export type ViewMode = 'models' | 'files';
export type SourceFilter = 'all' | 'local' | 'dropbox';
export type SourceKind = 'local_dir' | 'dropbox';
export type SourceStatus = 'idle' | 'scanning' | 'unavailable' | 'error';
export type ContainerKind = 'folder_pack' | 'zip_archive' | 'single_file';
export type StorageState = 'local_resident' | 'cloud_placeholder' | 'dropbox_remote' | 'zip_entry';

export type FacetKey = 'print_tech' | 'category' | 'theme' | 'support_state' | 'scale' | 'creator';
export type TagOrigin = 'auto' | 'user_override';
export type FolderOriginKind = 'local' | 'cloud' | 'mixed';
export type TagOverrideAction = 'add' | 'exclude';

export interface TaxonomyTagDto {
  id: number;
  facet: FacetKey;
  slug: string;
  labelIt: string;
  labelEn: string;
}

export interface ModelTagDto {
  facet: FacetKey;
  slug: string;
  labelIt: string;
  labelEn: string;
  origin: TagOrigin;
  confidence: number; // 0.55–1.0 for automatic tags; 1.0 for user overrides.
  motivationIt: string;
}

export interface FolderScrubItemDto {
  modelId: number;
  displayTitle: string;
  thumbnail: ThumbnailDto;
}

export interface FacetCountDto {
  slug: string;
  labelIt: string;
  count: number;
}

export interface DropboxConnectResultDto {
  accountEmail: string;
}

export interface DropboxAccountStatusDto {
  connected: boolean;
  accountId: string | null;
  accountEmail: string | null;
  needsReauth: boolean;
}

export interface DropboxRemoteFolderDto {
  name: string;
  pathDisplay: string;
  pathNormalized: string;
}

export interface IndexerSettingsDto {
  renderCloudStlInRam: boolean;
}

export interface SourceDto {
  id: number;
  kind: SourceKind;
  name: string;
  rootUri: string;
  rootDisplayPath: string;
  status: SourceStatus;
  lastError: string | null;
  lastScanAt: number | null;
  modelCount: number;
  fileCount: number;
}

export interface FolderTreeNode {
  id: number;
  sourceId: number;
  parentId: number | null;
  relPath: string;
  name: string;
  recursiveModelCount: number;
  recursiveFileCount: number;
  nestedFolderCount: number;
  children: FolderTreeNode[];
}

export interface FolderCardDto {
  id: number;
  sourceId: number;
  relPath: string;
  name: string;
  recursiveModelCount: number;
  recursiveFileCount: number;
  nestedFolderCount: number;
  sampleTitles: string[];
  hasCloudPlaceholder: boolean;
  heroThumbnail: ThumbnailDto | null;
  mosaicThumbnails: ThumbnailDto[];
  scrubItems: FolderScrubItemDto[];
  resinModelCount: number;
  fdmModelCount: number;
  originKind: FolderOriginKind;
}

export type ThumbnailOrigin = 'creator_image' | '3mf_plate' | 'lys_preview' | 'wgpu_render' | 'dropbox_thumb';

export interface ThumbnailDto {
  id: number;
  origin: ThumbnailOrigin;
  frameCount: 1 | 4;
  width: number;
  height: number;
  preferredFrame?: number | null;
}

export interface GeometryMetricsDto {
  triangleCount: number;
  bboxXMm: number;
  bboxYMm: number;
  bboxZMm: number;
}

export interface ViewerMeshData extends GeometryMetricsDto {
  vertexCount: number;
  positions: Float32Array;
  normals: Float32Array;
}

export interface ModelCardDto {
  id: number;
  sourceId: number;
  sourceKind: SourceKind;
  folderId: number | null;
  containerKind: ContainerKind;
  canonicalUri: string;
  displayTitle: string;
  rawName: string;
  relativePath: string;
  primaryExt: string | null;
  hasCloudPlaceholder: boolean;
  fileCount: number;
  totalBytes: number;
  updatedAt: number;
  heroThumbnail: ThumbnailDto | null;
  tags: ModelTagDto[];
}

export interface FileCardDto {
  id: number;
  modelId: number | null; // Standalone images have no model Inspector.
  sourceId: number;
  folderId: number | null;
  parentArchiveId: number | null;
  parentArchiveName: string | null;
  uri: string;
  relPath: string;
  filename: string;
  ext: string;
  storageState: StorageState;
  sizeBytes: number;
  mtimeUnix: number | null;
  thumbnail: ThumbnailDto | null;
  geometry: GeometryMetricsDto | null;
  lytReferences?: string[];
}

export interface SearchQuery {
  text: string;
  viewMode: ViewMode;
  sourceFilter: SourceFilter;
  sourceId?: number | null;
  folderId: number | null;
  facets: Partial<Record<FacetKey, string[]>> | Record<string, string[]>;
  limit: number;
  offset: number;
}

export interface SearchResultPage {
  totalModels: number;
  totalFiles: number;
  subfolders: FolderCardDto[];
  items: ModelCardDto[] | FileCardDto[];
  facetCounts: Record<string, FacetCountDto[]>;
  queryTimeMs: number;
  canRequestAffinity?: true;
  affinity?: { total: number; items: ModelCardDto[] | FileCardDto[] };
}

export interface ModelDetailDto {
  id: number;
  sourceId: number;
  sourceKind: SourceKind;
  sourceName: string;
  containerKind: ContainerKind;
  canonicalUri: string;
  displayTitle: string;
  rawName: string;
  primaryExt: string | null;
  hasCloudPlaceholder: boolean;
  fileCount: number;
  totalBytes: number;
  updatedAt: number;
  heroThumbnail: ThumbnailDto | null;
  files: FileCardDto[];
  tags: ModelTagDto[];
}

export interface ScanStatusDto {
  isRunning: boolean;
  isPaused: boolean;
  activeSourceId: number | null;
  pass: 1 | 2 | 3 | null;
  phaseLabel: string | null;
  processed: number;
  total: number;
  currentItem: string | null;
  recentErrors: IndexerErrorEvent[];
  lastNoticeId: number;
}

export type IpcErrorCode =
  | 'SOURCE_NOT_FOUND'
  | 'SOURCE_UNAVAILABLE'
  | 'SOURCE_OVERLAP'
  | 'INVALID_PATH'
  | 'SCAN_ALREADY_RUNNING'
  | 'MODEL_NOT_FOUND'
  | 'DATABASE_ERROR'
  | 'INTERNAL_ERROR'
  | 'FILE_NOT_FOUND'
  | 'CLOUD_PLACEHOLDER_BLOCKED'
  | 'UNSUPPORTED_VIEWER_FORMAT'
  | 'CONFIRMATION_REQUIRED'
  | 'MESH_TOO_LARGE_BLOCKED'
  | 'CORRUPT_MESH_OR_ASSET'
  | 'INVALID_TAG'
  | 'DROPBOX_AUTH_REQUIRED'
  | 'DROPBOX_AUTH_FAILED'
  | 'DROPBOX_RATE_LIMITED'
  | 'DROPBOX_NETWORK_ERROR'
  | 'REMOTE_RANGE_UNSUPPORTED';

export interface IpcError {
  code: IpcErrorCode;
  message: string;
  details?: string;
}

export interface IndexerProgressEvent {
  sourceId: number;
  pass: 1 | 2 | 3;
  phaseLabel: string;
  processed: number;
  total: number;
  currentItem: string;
  isPaused?: boolean;
}

export interface IndexerBatchUpdatedEvent {
  sourceId: number;
  updatedFolderIds: number[];
  updatedModelIds: number[];
  previewOnly?: true;
}

export interface IndexerErrorEvent {
  sourceId: number;
  message: string;
  path?: string;
  recoverable: boolean;
  noticeId?: number;
}

export interface IndexerCompletedEvent {
  sourceId: number | null;
  cancelled: boolean;
  durationMs: number;
  modelsIndexed: number;
  filesIndexed: number;
  errorsCount: number;
}

export type ViewerLoadStage = 'download' | 'extract' | 'read' | 'parse' | 'prepare';

export interface ViewerProgressEvent {
  fileId: number;
  stage: ViewerLoadStage;
  loadedBytes: number;
  totalBytes: number;
  parsedTriangles?: number;
  totalTriangles?: number;
  percent: number;
}

export interface IndexerEvents {
  'indexer://progress': IndexerProgressEvent;
  'indexer://batch_updated': IndexerBatchUpdatedEvent;
  'indexer://error': IndexerErrorEvent;
  'indexer://completed': IndexerCompletedEvent;
}
