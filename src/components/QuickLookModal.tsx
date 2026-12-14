import { useEffect, useRef } from 'react';
import type { FileCardDto, ThumbnailDto } from '../types/catalog';
import { Icon } from './CatalogLabels';
import { ThumbnailPreview } from './ThumbnailPreview';
import { Metrics, ViewerAsset } from './ViewerAsset';

export function QuickLookModal({ title, file, pieces, preview, error, onSelect, onClose, onDropboxAuthRequired }: {
  title: string;
  file?: FileCardDto;
  pieces: FileCardDto[];
  preview?: ThumbnailDto | null;
  error?: string;
  onSelect: (id: number) => void;
  onClose: () => void;
  onDropboxAuthRequired?: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const node = dialog.current;
    if (!node) return;
    const restore = document.activeElement;
    if (typeof node.showModal === 'function') node.showModal();
    else node.open = true;
    close.current?.focus();
    return () => {
      if (node.open && typeof node.close === 'function') node.close();
      if (restore instanceof window.HTMLElement && restore.isConnected) restore.focus({ preventScroll: true });
    };
  }, []);
  return <dialog className="quick-look" ref={dialog} aria-labelledby="quick-look-title" onCancel={event => { event.preventDefault(); onClose(); }}>
    <div className="panel-head"><h2 id="quick-look-title">{title}</h2>
      <button ref={close} type="button" className="icon-button" aria-label="Chiudi QuickLook" onClick={onClose}><Icon name="close" /></button></div>
    {pieces.length > 1 && <label className="viewer-piece-label">Pezzo <select value={file?.id ?? ''} onChange={event => onSelect(Number(event.target.value))}>
      {file && !pieces.some(piece => piece.id === file.id) && <option value={file.id}>{file.relPath}</option>}
      {pieces.map(piece => <option key={piece.id} value={piece.id}>{piece.relPath}</option>)}
    </select></label>}
    {file && <Metrics value={file.geometry} />}
    {error ? <p className="notice" role="alert">{error}</p> : file ? <ViewerAsset key={file.id} file={file} preview={preview} onDropboxAuthRequired={onDropboxAuthRequired} />
      : <><ThumbnailPreview thumb={preview} /><p role="status" className="muted">Caricamento anteprima…</p></>}
  </dialog>;
}
