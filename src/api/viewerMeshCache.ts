import { load_mesh_bytes_for_viewer, parseViewerMesh, validate_viewer_cache } from './tauriClient';
import type { FileCardDto, IpcError, ViewerMeshData } from '../types/catalog';

export interface MeshConfirmation extends IpcError { code: 'CONFIRMATION_REQUIRED'; stamp: string | null }
interface Slot {
  key: string;
  sourceId: number;
  modelId: number | null;
  stamp?: string | null;
  confirmation?: MeshConfirmation;
  mesh?: Promise<ViewerMeshData>;
  retainedBytes?: number;
}

const slots = new Map<number, Slot>(); // Insertion order is least to most recently used.
const unstampedPrompts = new WeakMap<MeshConfirmation, string>();
const maxBytes = 256 * 1024 * 1024;
const changed = () => new Error('Il file è cambiato. Riapri l’anteprima.');
export const viewerFileKey = (file: FileCardDto) => JSON.stringify([
  file.id, file.sourceId, file.storageState, file.parentArchiveId, file.uri, file.relPath,
  file.filename, file.ext, file.sizeBytes, file.mtimeUnix,
]);

export function invalidateViewerMeshes(sourceId: number, modelIds?: ReadonlySet<number>) {
  for (const [id, slot] of slots) {
    if (slot.sourceId === sourceId && (!modelIds?.size || slot.modelId === null || modelIds.has(slot.modelId))) slots.delete(id);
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

async function fill(id: number, slot: Slot) {
  try {
    const bytes = await load_mesh_bytes_for_viewer(id, false, !!slot.confirmation);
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
    if (slots.get(id) !== slot) throw changed();
    slots.delete(id);
    if ((error as Partial<IpcError>)?.code === 'CONFIRMATION_REQUIRED') {
      const prompt = { ...error as MeshConfirmation, stamp: slot.stamp ?? null };
      if (prompt.stamp === null) unstampedPrompts.set(prompt, slot.key);
      throw prompt;
    }
    throw error;
  }
}

export async function loadViewerMesh(file: FileCardDto, consent?: MeshConfirmation) {
  const { id, sourceId, modelId } = file;
  if (file.storageState !== 'local_resident' && file.storageState !== 'zip_entry') {
    slots.delete(id);
    throw { code: 'CLOUD_PLACEHOLDER_BLOCKED', message: 'File Online-Only.' } satisfies IpcError;
  }
  const key = viewerFileKey(file);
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
  if (slot.mesh && stamp !== null && stamp === slot.stamp) {
    if (slot.confirmation && consent?.stamp !== stamp) throw slot.confirmation;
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
  if (consent?.stamp === stamp && (stamp !== null || unstampedPrompts.get(consent) === key)) {
    slot.confirmation = consent;
    // No live identity to bind consent to: authorize only this fresh read of the prompted asset.
    if (stamp === null) unstampedPrompts.delete(consent);
  }
  slot.mesh = fill(id, slot);
  return slot.mesh;
}
