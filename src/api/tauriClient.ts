import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { UnlistenFn } from '@tauri-apps/api/event';
import type {
  DropboxAccountStatusDto,
  DropboxConnectResultDto,
  DropboxRemoteFolderDto,
  FolderTreeNode,
  IndexerEvents,
  IndexerSettingsDto,
  ModelDetailDto,
  ScanStatusDto,
  SearchQuery,
  SearchResultPage,
  SourceDto,
  SourceFilter,
  TagOverrideAction,
  TaxonomyTagDto,
  ViewerMeshData,
  ViewerProgressEvent,
} from '../types/catalog';

export const list_sources = () => invoke<SourceDto[]>('list_sources');
export const add_local_source = (path: string, name?: string) =>
  invoke<number>('add_local_source', name === undefined ? { path } : { path, name });
export const remove_source = (sourceId: number) => invoke<void>('remove_source', { sourceId });
export const pick_local_folder = () => invoke<string | null>('pick_local_folder');
export const get_dropbox_account_status = () => invoke<DropboxAccountStatusDto>('get_dropbox_account_status');
export const connect_dropbox_oauth = () => invoke<DropboxConnectResultDto>('connect_dropbox_oauth');
export const disconnect_dropbox_account = () => invoke<void>('disconnect_dropbox_account');
export const browse_dropbox_folders = (parentPath?: string) =>
  invoke<DropboxRemoteFolderDto[]>('browse_dropbox_folders', parentPath === undefined ? undefined : { parentPath });
export const add_dropbox_source = (remotePath: string, name?: string) =>
  invoke<number>('add_dropbox_source', name === undefined ? { remotePath } : { remotePath, name });
export const get_indexer_settings = () => invoke<IndexerSettingsDto>('get_indexer_settings');
export const set_cloud_ram_render_enabled = (enabled: boolean) =>
  invoke<IndexerSettingsDto>('set_cloud_ram_render_enabled', { enabled });
export const start_index_scan = (sourceId?: number) =>
  invoke<void>('start_index_scan', sourceId === undefined ? undefined : { sourceId });
export const cancel_index_scan = (sourceId?: number) =>
  invoke<void>('cancel_index_scan', sourceId === undefined ? undefined : { sourceId });
export const get_scan_status = () => invoke<ScanStatusDto>('get_scan_status');
export const dismiss_scan_notices = (sourceId?: number | null, message?: string | null) =>
  invoke<void>('dismiss_scan_notices', {
    ...(sourceId === undefined ? {} : { sourceId }),
    ...(message === undefined ? {} : { message }),
  });
export const get_folder_tree = (sourceFilter: SourceFilter) =>
  invoke<FolderTreeNode[]>('get_folder_tree', { sourceFilter });
// Ordinary browsing always sends exactly { query }; only an explicit user action adds requestAffinity.
export const search_catalog = (query: SearchQuery, requestAffinity?: boolean) =>
  invoke<SearchResultPage>('search_catalog', requestAffinity ? { query, requestAffinity: true } : { query });
export const get_model_detail = (modelId: number) => invoke<ModelDetailDto>('get_model_detail', { modelId });
export const list_taxonomy_tags = () => invoke<TaxonomyTagDto[]>('list_taxonomy_tags');
export const override_model_tag = (modelId: number, facet: string, slug: string, action: TagOverrideAction) =>
  invoke<void>('override_model_tag', { modelId, facet, slug, action });

export const pause_index_scan = (sourceId?: number) =>
  invoke<void>('pause_index_scan', sourceId === undefined ? undefined : { sourceId });
export const resume_index_scan = (sourceId?: number) =>
  invoke<void>('resume_index_scan', sourceId === undefined ? undefined : { sourceId });
export const validate_viewer_cache = (fileId: number) => invoke<string | null>('validate_viewer_cache', { fileId });
export const load_mesh_bytes_for_viewer = (fileId: number, allowRemoteFetch = false, confirmLarge = false, expectedSizeBytes?: number) =>
  invoke<ArrayBuffer>('load_mesh_bytes_for_viewer', { fileId, allowRemoteFetch, confirmLarge,
    ...(allowRemoteFetch && expectedSizeBytes !== undefined ? { expectedSizeBytes } : {}) });
export const load_image_for_viewer = (fileId: number, allowRemoteFetch = false, expectedSizeBytes?: number) =>
  invoke<ArrayBuffer>('load_image_for_viewer', allowRemoteFetch ? { fileId, allowRemoteFetch,
    ...(expectedSizeBytes === undefined ? {} : { expectedSizeBytes }) } : { fileId });
export const cancel_viewer_fetch = (fileId: number) => invoke<void>('cancel_viewer_fetch', { fileId });

export function parseViewerMesh(buffer: ArrayBuffer): ViewerMeshData {
  const headerSize = 28;
  const invalid = () => new Error('Geometria MSH1 non valida.');
  if (buffer.byteLength < headerSize) throw invalid();
  const header = new DataView(buffer);
  if (header.getUint32(0) !== 0x4d534831 || header.getUint32(4, true) !== 1) throw invalid();
  const triangleCount = header.getUint32(8, true);
  const bboxXMm = header.getFloat32(12, true);
  const bboxYMm = header.getFloat32(16, true);
  const bboxZMm = header.getFloat32(20, true);
  const vertexCount = header.getUint32(24, true);
  const elements = vertexCount * 3;
  if (triangleCount === 0 || vertexCount !== triangleCount * 3 || buffer.byteLength !== headerSize + elements * 8 ||
      ![bboxXMm, bboxYMm, bboxZMm].every(n => Number.isFinite(n) && n >= 0)) throw invalid();
  return {
    triangleCount, bboxXMm, bboxYMm, bboxZMm, vertexCount,
    positions: new Float32Array(buffer, headerSize, elements),
    normals: new Float32Array(buffer, headerSize + elements * 4, elements),
  };
}

export function listenIndexer<Name extends keyof IndexerEvents>(
  name: Name,
  onPayload: (payload: IndexerEvents[Name]) => void,
): Promise<UnlistenFn> {
  return listen<IndexerEvents[Name]>(name, ({ payload }) => onPayload(payload));
}

export function listenViewerProgress(
  onPayload: (payload: ViewerProgressEvent) => void,
): Promise<UnlistenFn> {
  return listen<ViewerProgressEvent>('viewer://progress', ({ payload }) => onPayload(payload));
}
