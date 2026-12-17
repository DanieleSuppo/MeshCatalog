import { cancel_viewer_fetch, load_mesh_bytes_for_viewer, parseViewerMesh, validate_viewer_cache } from './tauriClient';
import type { FileCardDto, IpcError, ViewerMeshData, ViewerProgressEvent } from '../types/catalog';

export interface MeshConfirmation extends IpcError { code: 'CONFIRMATION_REQUIRED'; stamp: string | null }
interface Slot {
  key: string;
  sourceId: number;
  modelId: number | null;
  stamp?: string | null;
  confirmation?: MeshConfirmation;
  fetching?: boolean;
  mesh?: Promise<ViewerMeshData>;
  retainedBytes?: number;
}

const slots = new Map<number, Slot>(); // Insertion order is least to most recently used.
const prompts = new WeakMap<MeshConfirmation, { key: string }>();
const pendingCancels = new Map<number, Promise<void>>();
const progressByFile = new Map<number, ViewerProgressEvent>();
const progressListeners = new Map<number, Set<(event: ViewerProgressEvent | undefined) => void>>();

export function reportViewerProgress(event: ViewerProgressEvent) {
  progressByFile.set(event.fileId, event);
  progressListeners.get(event.fileId)?.forEach(listener => listener(event));
}

export function clearViewerProgress(fileId: number) {
  progressByFile.delete(fileId);
  progressListeners.get(fileId)?.forEach(listener => listener(undefined));
}

export function subscribeViewerProgress(
  fileId: number,
  listener: (event: ViewerProgressEvent | undefined) => void,
): () => void {
  let set = progressListeners.get(fileId);
  if (!set) {
    set = new Set();
    progressListeners.set(fileId, set);
  }
  set.add(listener);
  listener(progressByFile.get(fileId));
  return () => {
    const current = progressListeners.get(fileId);
    if (!current) return;
    current.delete(listener);
    if (current.size === 0) progressListeners.delete(fileId);
  };
}

export const waitForViewerCancel = (id: number) => pendingCancels.get(id);
export function cancelViewerTransfer(id: number) {
  clearViewerProgress(id);
  const pending = cancel_viewer_fetch(id).catch(() => undefined).finally(() => {
    if (pendingCancels.get(id) === pending) pendingCancels.delete(id);
  });
  pendingCancels.set(id, pending);
}

export function confirmationDetails(error: Partial<IpcError>, fallback: number): {
  reason?: string; sizeBytes: number; triangleCount?: number;
} {
  try {
    const details = JSON.parse(error.details ?? '{}');
    return {
      reason: typeof details.reason === 'string' ? details.reason : undefined,
      sizeBytes: Number.isSafeInteger(details.sizeBytes) && details.sizeBytes >= 0 ? details.sizeBytes : fallback,
      triangleCount: Number.isSafeInteger(details.triangleCount) ? details.triangleCount : undefined,
    };
  } catch { return { sizeBytes: fallback }; }
}
const maxBytes = 256 * 1024 * 1024;
const changed = () => new Error('Il file è cambiato. Riapri l’anteprima.');
export const viewerFileKey = (file: FileCardDto) => JSON.stringify([
  file.id, file.sourceId, file.storageState, file.parentArchiveId, file.uri, file.relPath,
  file.filename, file.ext, file.sizeBytes, file.mtimeUnix,
]);

export function invalidateViewerMeshes(sourceId: number, modelIds?: ReadonlySet<number>) {
  for (const [id, slot] of slots) {
    if (slot.sourceId === sourceId && (!modelIds?.size || slot.modelId === null || modelIds.has(slot.modelId))) {
      clearViewerProgress(id);
      if (slot.fetching) cancelViewerTransfer(id);
      slots.delete(id);
    }
  }
}

function retain(id: number, slot: Slot, bytes: number) {
  slots.delete(id);
  if (bytes > maxBytes) return;
  slot.retainedBytes = bytes;
  slots.set(id, slot);
  const ready = [...slots].filter(([, entry]) => entry.retainedBytes !== undefined);
  let total = ready.reduce((sum, [, entry]) => sum + entry.retainedBytes!, 0);
  for (let i = 0; ready.length - i > 6 || total > maxBytes; i++) {
    const [oldId, oldest] = ready[i];
    slots.delete(oldId);
    total -= oldest.retainedBytes!;
  }
}

async function fill(id: number, slot: Slot, remote: boolean) {
  try {
    // Explicit 3D requests pre-authorize the remote fetch (cancellable).
    // Only the large-file confirmation still gates the transfer.
    slot.fetching = remote;
    const expectedSize = slot.confirmation && confirmationDetails(slot.confirmation, 0).sizeBytes;
    const bytes = await load_mesh_bytes_for_viewer(id, remote, !!slot.confirmation, expectedSize || undefined);
    slot.fetching = false;
    if (slots.get(id) !== slot) throw changed();
    // Bind the payload to one live revision, including changes during the byte transfer.
    const after = await validate_viewer_cache(id);
    if (slots.get(id) !== slot || after !== slot.stamp) throw changed();
    const mesh = parseViewerMesh(bytes);
    // Both Float32Arrays view this same MSH1 buffer; count its whole backing allocation once.
    if (after === null) slots.delete(id);
    else retain(id, slot, bytes.byteLength);
    return mesh;
  } catch (error) {
    slot.fetching = false;
    if (slots.get(id) !== slot) throw changed();
    slots.delete(id);
    if ((error as Partial<IpcError>)?.code === 'CONFIRMATION_REQUIRED') {
      const prompt = { ...error as MeshConfirmation, stamp: slot.stamp ?? null };
      prompts.set(prompt, { key: slot.key });
      throw prompt;
    }
    throw error;
  }
}

export async function loadViewerMesh(file: FileCardDto, consent?: MeshConfirmation, signal?: AbortSignal) {
  const { id, sourceId, modelId } = file;
  if (file.storageState === 'cloud_placeholder') {
    slots.delete(id);
    throw { code: 'CLOUD_PLACEHOLDER_BLOCKED', message: 'File Online-Only.' } satisfies IpcError;
  }
  const cancelling = waitForViewerCancel(id);
  if (cancelling) await cancelling;
  signal?.throwIfAborted();
  const key = viewerFileKey(file);
  const remote = file.storageState === 'dropbox_remote';
  let slot = slots.get(id);
  if (!slot || slot.key !== key || slot.sourceId !== sourceId || slot.modelId !== modelId) {
    slot = { key, sourceId, modelId };
    slots.set(id, slot);
  }
  // Reserve the slot before awaiting metadata: removal or a batch can revoke even this request.
  let stamp: string | null;
  try { stamp = await validate_viewer_cache(id); }
  catch (error) {
    if (slots.get(id) === slot) slots.delete(id);
    throw error;
  }
  if (slots.get(id) !== slot) throw changed();
  signal?.throwIfAborted();
  if (slot.mesh && stamp !== null && stamp === slot.stamp) {
    if (slot.confirmation) {
      if (consent === slot.confirmation || slot.retainedBytes !== undefined) {
        slots.delete(id);
        slots.set(id, slot);
        return slot.mesh;
      }
      throw slot.confirmation;
    }
    slots.delete(id);
    slots.set(id, slot);
    return slot.mesh;
  }
  // New object identity revokes an older fill even when the catalog key hasn't changed.
  if (slot.mesh) {
    slot = { key, sourceId, modelId };
    slots.set(id, slot);
  }
  slot.stamp = stamp;
  const proof = consent && prompts.get(consent);
  if (consent && proof?.key === key && consent.stamp === stamp) {
    // Single large-file confirmation (size and possible triangles).
    // Remote fetching is already authorized by the explicit 3D request.
    slot.confirmation = consent;
    // An unstamped consent applies to one fresh read only.
    if (stamp === null) prompts.delete(consent);
  }
  const active = slot;
  const abort = () => {
    if (slots.get(id) !== active || !active.fetching) return;
    slots.delete(id);
    cancelViewerTransfer(id);
  };
  signal?.addEventListener('abort', abort, { once: true });
  slot.mesh = fill(id, slot, remote).finally(() => {
    signal?.removeEventListener('abort', abort);
    clearViewerProgress(id);
  });
  return slot.mesh;
}
