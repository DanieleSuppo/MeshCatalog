import { useCallback, useEffect, useRef, useState } from 'react';
import { add_dropbox_source, browse_dropbox_folders } from '../api/tauriClient';
import { useCatalogRead, userMessage } from '../api/useCatalogRead';
import type { DropboxRemoteFolderDto, IpcError } from '../types/catalog';
import { Icon } from './CatalogLabels';

export function DropboxFolderPickerModal({ onAdded, onClose, onAuthRequired }: {
  onAdded: (id: number) => void; onClose: () => void; onAuthRequired: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const busy = useRef(false);
  const [trail, setTrail] = useState<DropboxRemoteFolderDto[]>([]);
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState<{ message: string; overlap: boolean }>();
  const selected = trail.at(-1);
  const path = selected?.pathNormalized ?? '';
  const load = useCallback(async () => {
    try { return await browse_dropbox_folders(path); }
    catch (e) {
      if ((e as Partial<IpcError>)?.code === 'DROPBOX_AUTH_REQUIRED') onAuthRequired();
      throw e;
    }
  }, [path, onAuthRequired]);
  const folders = useCatalogRead(load, 0);
  useEffect(() => {
    const node = dialog.current;
    if (!node) return;
    const restore = document.activeElement;
    if (typeof node.showModal === 'function') node.showModal(); else node.open = true;
    close.current?.focus();
    return () => {
      if (node.open && typeof node.close === 'function') node.close();
      if (restore instanceof window.HTMLElement && restore.isConnected) restore.focus({ preventScroll: true });
    };
  }, []);
  const add = async (target: string) => {
    if (busy.current) return;
    busy.current = true; setAdding(true); setError(undefined);
    try { onAdded(await add_dropbox_source(target)); }
    catch (e) {
      const code = (e as Partial<IpcError>)?.code;
      if (code === 'DROPBOX_AUTH_REQUIRED') onAuthRequired();
      setError({ message: userMessage(e), overlap: code === 'SOURCE_OVERLAP' });
    } finally { busy.current = false; setAdding(false); }
  };
  return <dialog className="dropbox-folder-picker" ref={dialog} aria-labelledby="dropbox-picker-title"
    onCancel={event => { event.preventDefault(); if (!busy.current) onClose(); }}>
    <div className="panel-head"><h2 id="dropbox-picker-title">Scegli una cartella Dropbox</h2>
      <button ref={close} className="icon-button" type="button" aria-label="Chiudi selettore Dropbox" disabled={adding} onClick={onClose}><Icon name="close" /></button></div>
    <p className="break-path" aria-live="polite">{selected?.pathDisplay ?? 'Radice Dropbox'}</p>
    {error && <p className={error.overlap ? 'dropbox-overlap-error' : 'notice'} role="alert">{error.message}</p>}
    <div className="dropbox-folder-tree" aria-label="Sottocartelle Dropbox" aria-busy={!folders.value && !folders.error}>
      {selected && <button type="button" disabled={adding} onClick={() => { setError(undefined); setTrail(trail.slice(0, -1)); }}>Cartella superiore</button>}
      {folders.error ? <p role="alert">{folders.error} <button type="button" onClick={folders.retry}>Riprova</button></p>
        : !folders.value ? <p role="status">Caricamento cartelle…</p>
        : folders.value.length ? <ul>{folders.value.map(folder => <li key={folder.pathNormalized}>
          <button type="button" className="tree-select" disabled={adding} onClick={() => { setError(undefined); setTrail([...trail, folder]); }}>
            <Icon name="folder" /><span className="break-path">{folder.name}</span>
          </button>
        </li>)}</ul> : <p className="muted">Nessuna sottocartella.</p>}
    </div>
    <div className="action-row">
      <button type="button" disabled={adding} onClick={() => void add('')}>Intero spazio Dropbox</button>
      {selected && <button type="button" disabled={adding} onClick={() => void add(selected.pathDisplay || path)}>Aggiungi questa cartella</button>}
    </div>
  </dialog>;
}
