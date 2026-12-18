import { useCallback, useEffect, useRef, useState } from 'react';
import type { IpcError } from '../types/catalog';

export function userMessage(error: unknown): string {
  if (typeof error === 'object' && error && 'message' in error) {
    const messages: Partial<Record<IpcError['code'], string>> = {
      SOURCE_OVERLAP: 'Cartella già registrata o sovrapposta a una sorgente esistente.',
      INVALID_PATH: 'Percorso non valido o non leggibile.',
      INVALID_TAG: 'Tag non valido. Seleziona un valore del catalogo.',
      SOURCE_NOT_FOUND: 'Sorgente non trovata.',
      SOURCE_UNAVAILABLE: 'Sorgente non disponibile: controlla il disco o il percorso.',
      SCAN_ALREADY_RUNNING: 'Scansione già in corso per questa sorgente.',
      MODEL_NOT_FOUND: 'Il modello non è più nel catalogo.',
      FILE_NOT_FOUND: 'Il file non è più disponibile.',
      CLOUD_PLACEHOLDER_BLOCKED: 'File Online-Only: nessun download avviato.',
      UNSUPPORTED_VIEWER_FORMAT: 'Formato non supportato dal visualizzatore.',
      CONFIRMATION_REQUIRED: 'Conferma richiesta per caricare un file pesante.',
      MESH_TOO_LARGE_BLOCKED: 'Risorse insufficienti o limite di sicurezza del formato superato.',
      CORRUPT_MESH_OR_ASSET: 'Il file è cambiato, è corrotto o non può essere letto.',
      DROPBOX_AUTH_REQUIRED: 'Riautorizza Dropbox per accedere ai file remoti.',
      DROPBOX_AUTH_FAILED: 'Autorizzazione Dropbox non riuscita. Controlla l’account e riprova.',
      DROPBOX_RATE_LIMITED: 'Troppe richieste a Dropbox. Attendi e riprova.',
      DROPBOX_NETWORK_ERROR: 'Dropbox non raggiungibile. Controlla la connessione e riprova.',
      REMOTE_RANGE_UNSUPPORTED: 'Dropbox non consente la lettura parziale di questo file. L’archivio non è stato scaricato.',
    };
    if ('code' in error && messages[error.code as IpcError['code']]) return messages[error.code as IpcError['code']]!;
    if (error instanceof TypeError) return 'Catalogo non raggiungibile. Apri MeshCatalog nell’app desktop e riprova.';
    return String(error.message);
  }
  return 'Operazione non riuscita. Riprova.';
}

export interface ReadFailure { message: string }

// A new scope never displays the previous scope. A background refresh keeps the current view in place.
export function useCatalogRead<T>(load: () => Promise<T>, revision: number) {
  const [snapshot, setSnapshot] = useState<{ load: typeof load; value?: T; failure?: ReadFailure }>();
  const [attempt, setAttempt] = useState(0);
  const invalidation = useRef(0);
  const retry = useCallback(() => {
    ++invalidation.current;
    setAttempt(n => n + 1);
  }, []);
  // After a successful write keep the patched view while reading back the committed value.
  const updateValue = useCallback((update: (value: T) => T) => {
    retry();
    setSnapshot(previous => previous?.load === load && previous.value !== undefined
      ? { ...previous, value: update(previous.value) }
      : previous);
  }, [load, retry]);
  useEffect(() => {
    let current = true;
    const request = invalidation.current;
    const isCurrent = () => current && request === invalidation.current;
    load().then(value => { if (isCurrent()) setSnapshot({ load, value }); }, error => {
      if (isCurrent()) setSnapshot(previous => ({ load, value: previous?.load === load ? previous.value : undefined,
        failure: { message: userMessage(error) } }));
    });
    return () => { current = false; };
  }, [load, revision, attempt]);
  const result = snapshot?.load === load ? snapshot : undefined;
  return { value: result?.value, failure: result?.failure, error: result?.failure?.message, retry, updateValue };
}
