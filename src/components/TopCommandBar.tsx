import { useMemo } from 'react';
import type { IndexerErrorEvent, ScanStatusDto, SourceDto, ViewMode } from '../types/catalog';
import { formatNumber, Icon } from './CatalogLabels';
import {
  REAUTH_MARKER,
  ScanNoticeCenter,
  collectScanNotices,
  type DismissTarget,
  type ExtraNotice,
  type ScanNotice,
} from './ScanNoticeCenter';

export interface TopCommandBarProps {
  version?: string;
  status: ScanStatusDto | null;
  scanError?: string | null;
  onScanAll: () => void;
  onCancelScan: () => void;
  onPauseScan: () => void;
  onResumeScan: () => void;
  viewMode: ViewMode;
  onView: (mode: ViewMode) => void;
  searchText: string;
  onSearch: (text: string) => void;
  queryTimeMs?: number;
  hasSources: boolean;
  navOpen: boolean;
  onToggleNav: () => void;
  cloudRamEnabled?: boolean;
  cloudRamBusy?: boolean;
  cloudRamError?: string;
  onToggleCloudRam?: (enabled: boolean) => void;
  onRetryCloudRam?: () => void;
  sources?: SourceDto[];
  liveErrors?: IndexerErrorEvent[];
  settingsError?: string | null;
  actionError?: string | null;
  onRetryReads?: () => void;
  dropboxError?: string | null;
  taxonomyError?: string | null;
  onRetryTaxonomy?: () => void;
  catalogError?: string | null;
  onRetryCatalog?: () => void;
  dismissError?: string | null;
  onDismissNotice?: (target: DismissTarget) => void;
  onDismissAll?: () => void;
  onReauthDropbox?: () => void;
  viewerNotices?: ScanNotice[];
}

export function TopCommandBar({ version, status, scanError, onScanAll, onCancelScan, onPauseScan, onResumeScan, viewMode, onView, searchText, onSearch,
  queryTimeMs, hasSources, navOpen, onToggleNav, cloudRamEnabled = false, cloudRamBusy, cloudRamError, onToggleCloudRam, onRetryCloudRam,
  sources = [], liveErrors = [], settingsError, actionError, onRetryReads, dropboxError, taxonomyError, onRetryTaxonomy,
  catalogError, onRetryCatalog, dismissError, onDismissNotice, onDismissAll, onReauthDropbox, viewerNotices = [] }: TopCommandBarProps) {
  const running = status?.isRunning;
  const paused = running && status.isPaused;
  const phase = status?.phaseLabel || 'Inventario';
  const notices = useMemo<ScanNotice[]>(() => {
    const scan = collectScanNotices({ live: liveErrors, recent: status?.recentErrors ?? [], sources }).map(notice =>
      notice.canonical === REAUTH_MARKER && onReauthDropbox
        ? { ...notice, onAction: onReauthDropbox }
        : notice);
    const extras: ExtraNotice[] = [];
    if (scanError) extras.push({ id: 'scan', tone: 'error', message: scanError, retryLabel: 'Riprova', onRetry: onScanAll,
      onDismiss: () => onDismissNotice?.({ sourceId: null, message: null, extraId: 'scan' }) });
    const cloudError = cloudRamError ?? settingsError ?? null;
    if (cloudError) extras.push({ id: 'cloud-ram', tone: 'error', message: cloudError, retryLabel: 'Riprova', onRetry: onRetryCloudRam,
      onDismiss: () => onDismissNotice?.({ sourceId: null, message: null, extraId: 'cloud-ram' }) });
    if (actionError) extras.push({ id: 'reads', tone: 'error', message: actionError, retryLabel: 'Riprova', onRetry: onRetryReads,
      onDismiss: () => onDismissNotice?.({ sourceId: null, message: null, extraId: 'reads' }) });
    if (dropboxError) extras.push({ id: 'dropbox', tone: 'error', message: dropboxError,
      onDismiss: () => onDismissNotice?.({ sourceId: null, message: null, extraId: 'dropbox' }) });
    if (taxonomyError) extras.push({ id: 'taxonomy', tone: 'error', message: `Filtri non disponibili: ${taxonomyError}`,
      retryLabel: 'Riprova', onRetry: onRetryTaxonomy,
      onDismiss: () => onDismissNotice?.({ sourceId: null, message: null, extraId: 'taxonomy' }) });
    if (catalogError) extras.push({ id: 'catalog', tone: 'error', message: catalogError, retryLabel: 'Riprova', onRetry: onRetryCatalog,
      onDismiss: () => onDismissNotice?.({ sourceId: null, message: null, extraId: 'catalog' }) });
    return [...scan, ...viewerNotices, ...extras.map(extra => ({
      key: `extra:${extra.id}`,
      sourceId: null,
      sourceName: extra.sourceLabel ?? null,
      path: null,
      message: extra.message,
      canonical: null,
      recoverable: extra.tone === 'warn',
      retryLabel: extra.retryLabel,
      onRetry: extra.onRetry,
      onDismiss: extra.onDismiss,
    }))];
  }, [liveErrors, status, sources, scanError, cloudRamError, settingsError, actionError, dropboxError,
    taxonomyError, catalogError, onScanAll, onRetryCloudRam, onRetryReads, onRetryTaxonomy, onRetryCatalog,
    onDismissNotice, onReauthDropbox, viewerNotices]);
  return <header className="command-area">
    <div className="top-command-bar">
      <div className="brand"><Icon name="catalog" /><span>MeshCatalog</span></div>
      <button className="nav-trigger" aria-controls="sources" aria-expanded={navOpen} onClick={onToggleNav}>Sorgenti</button>
      <label className="search-control"><Icon name="search" /><input type="search" aria-label="Cerca nel catalogo" placeholder="Cerca titoli, percorsi o formati…" value={searchText ?? ''} onChange={e => onSearch(e.target.value)} /></label>
      <div className="view-switch" role="group" aria-label="Vista del catalogo">{(['models', 'files'] as const).map(mode => <button key={mode} type="button" aria-pressed={viewMode === mode} onClick={() => onView(mode)}>{mode === 'models' ? 'Modelli / Pack' : 'Singoli File'}</button>)}</div>
      <button className="scan-action" onClick={onScanAll} disabled={running || !hasSources}><Icon name="scan" />Scansiona tutto</button>
    </div>
    <div className="index-status">
      <span className={`status-dot${paused ? ' paused' : running ? ' running' : ''}`} aria-hidden="true" />
      <span className="scan-label" role="status">{running ? `${/^passata/i.test(phase) ? phase : `Passata ${status.pass ?? 1} — ${phase}`}${paused ? ' · In pausa' : ''}` : status ? 'Pronto' : 'Stato scansione non disponibile'}</span>
      {running && <><span className="number">{formatNumber(status.processed)}{status.total > 0 ? ` / ${formatNumber(status.total)}` : ' elaborati'}</span>
        <progress role="progressbar" aria-label="Avanzamento scansione" value={status.total ? status.processed : undefined} max={status.total || undefined} />
        {status.currentItem && <span className="current-item truncate" title={status.currentItem}>{status.currentItem}</span>}
        <span className="scan-controls">
          {paused ? <button onClick={onResumeScan} aria-label="Riprendi scansione">Riprendi</button>
            : <button onClick={onPauseScan} aria-label="Metti in pausa la scansione">Pausa</button>}
          <button onClick={onCancelScan} aria-label="Annulla scansione">Annulla</button>
        </span></>}
      {onToggleCloudRam && <button type="button" className="cloud-ram-switch" role="switch" aria-checked={cloudRamEnabled}
        disabled={cloudRamBusy} onClick={() => onToggleCloudRam(!cloudRamEnabled)}>Genera render 3D in RAM per modelli Cloud privi di foto</button>}
      {version && <span className="number" aria-label={`Versione ${version}`}>v{version}</span>}
      <span className="query-time">Query <span className="number">{queryTimeMs == null ? '—' : `${formatNumber(queryTimeMs)} ms`}</span></span>
    </div>
    <ScanNoticeCenter notices={notices} dismissError={dismissError} onDismissNotice={onDismissNotice} onDismissAll={onDismissAll} />
  </header>;
}
