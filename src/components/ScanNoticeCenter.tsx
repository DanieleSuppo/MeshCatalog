import { useState } from 'react';
import type { IndexerErrorEvent, SourceDto } from '../types/catalog';

// Display value of Rust's IpcError::DropboxAuthRequired, persisted in sources.last_error.
export const REAUTH_MARKER = 'Riautorizza Dropbox per accedere ai file remoti.';

export interface ExtraNotice {
  id: string;
  tone: 'warn' | 'error';
  sourceLabel?: string;
  message: string;
  retryLabel?: string;
  onRetry?: () => void;
  onDismiss?: () => void;
}

export interface ScanNotice {
  key: string;
  noticeId?: number | null;
  sourceId: number | null;
  sourceName: string | null;
  path: string | null;
  message: string;
  // Exact canonical lastError row used as the dismiss_scan_notices selector.
  // Null for operation errors, which are dismissed in session only.
  canonical: string | null;
  recoverable: boolean;
  retryLabel?: string;
  onRetry?: () => void;
  onDismiss?: () => void;
  onActionLabel?: string;
  onAction?: () => void;
}

// Canonical selector for dismiss_scan_notices: "path: message" when a path is
// present, otherwise the bare message, with %, CR and LF escaped in this order.
export function canonicalNoticeLine(message: string, path?: string | null): string {
  const line = path ? `${path}: ${message}` : message;
  return line.replace(/%/g, '%25').replace(/\r/g, '%0D').replace(/\n/g, '%0A');
}

export function unescapeNoticeLine(line: string): string {
  return line.replace(/%0A/g, '\n').replace(/%0D/g, '\r').replace(/%25/g, '%');
}

// Splits a canonical lastError row into path and message. The first ": "
// separates them, so Windows drive prefixes ("C:\...") stay inside the path.
export function splitNoticeLine(line: string): { path: string | null; message: string } {
  const separator = line.indexOf(': ');
  if (separator < 0) return { path: null, message: unescapeNoticeLine(line) };
  return {
    path: unescapeNoticeLine(line.slice(0, separator)),
    message: unescapeNoticeLine(line.slice(separator + 2)),
  };
}

export function noticeKey(sourceId: number | null, path: string | null, message: string): string {
  return JSON.stringify([sourceId, path, message]);
}

export interface CollectedNotices {
  live: IndexerErrorEvent[];
  recent: IndexerErrorEvent[];
  sources: SourceDto[];
}

// Merges live indexer://error events, status.recentErrors and persisted
// sources.lastError rows. Sort sequenced events by recency; persisted rows
// have no global clock and follow in reverse insertion order per source.
export function collectScanNotices({ live, recent, sources }: CollectedNotices): ScanNotice[] {
  const names = new Map(sources.map(source => [source.id, source.name]));
  const seen = new Set<string>();
  const eventRows = new Set<string>();
  const notices: ScanNotice[] = [];
  const pushEvent = (event: IndexerErrorEvent) => {
    const path = event.path ?? null;
    const key = noticeKey(event.sourceId, path, event.message);
    if (seen.has(key)) return;
    seen.add(key);
    eventRows.add(JSON.stringify([event.sourceId, canonicalNoticeLine(event.message, path)]));
    notices.push({
      key,
      noticeId: event.noticeId,
      sourceId: event.sourceId,
      sourceName: names.get(event.sourceId) ?? null,
      path,
      message: event.message,
      canonical: canonicalNoticeLine(event.message, event.path),
      recoverable: event.recoverable,
    });
  };
  const events = [...recent, ...live].reverse();
  events.sort((a, b) => (b.noticeId ?? Infinity) - (a.noticeId ?? Infinity));
  for (const event of events) pushEvent(event);
  for (const source of sources) {
    if (!source.lastError) continue;
    const rows = source.lastError.split('\n');
    const summaryRow = /^Altri avvisi: \d+$/.test(rows.at(-1) ?? '') ? rows.pop() : undefined;
    rows.reverse();
    if (summaryRow) rows.push(summaryRow);
    for (const row of rows) {
      if (!row || eventRows.has(JSON.stringify([source.id, row]))) continue;
      // The backend overflow summary is a single message, not a path row.
      const summary = row === summaryRow;
      const { path, message } = summary ? { path: null, message: row } : splitNoticeLine(row);
      const key = noticeKey(source.id, path, message);
      if (seen.has(key)) continue;
      seen.add(key);
      notices.push({
        key,
        sourceId: source.id,
        sourceName: source.name,
        path,
        message,
        canonical: row,
        recoverable: source.status !== 'error',
      });
    }
  }
  return notices;
}

export interface DismissTarget {
  sourceId: number | null;
  message: string | null;
  extraId?: string;
}

export interface ScanNoticeCenterProps {
  notices: ScanNotice[];
  dismissError?: string | null;
  onDismissNotice?: (target: DismissTarget) => void;
  onDismissAll?: () => void;
}

function NoticeRow({ notice, onDismissNotice }: { notice: ScanNotice; onDismissNotice?: (target: DismissTarget) => void }) {
  const dismissible = notice.canonical !== null || notice.onDismiss !== undefined;
  const dismiss = () => {
    if (notice.canonical !== null) onDismissNotice?.({ sourceId: notice.sourceId, message: notice.canonical });
    else notice.onDismiss?.();
  };
  return <div className="scan-notice-row">
    <span className="notice-badge" data-tone={notice.recoverable ? 'warn' : 'error'}>{notice.recoverable ? 'Avviso' : 'Errore'}</span>
    {notice.sourceName && <span className="notice-source" title={notice.sourceName}>{notice.sourceName}</span>}
    {notice.path ? <span className="break-path" title={notice.path}>{notice.path}</span> : null}
    <span className="notice-text" title={notice.message}>{notice.message}</span>
    {notice.onAction && <button type="button" onClick={notice.onAction}>{notice.onActionLabel ?? 'Riautorizza Dropbox'}</button>}
    {notice.onRetry && <button type="button" onClick={notice.onRetry}>{notice.retryLabel ?? 'Riprova'}</button>}
    {dismissible && <button type="button" aria-label="Chiudi avviso" onClick={dismiss}>×</button>}
  </div>;
}

// Unified notice center: zero notices render nothing (0px). Otherwise a single
// row previews the newest notice; N > 1 adds an expandable scrollable drawer.
export function ScanNoticeCenter({ notices, dismissError, onDismissNotice, onDismissAll }: ScanNoticeCenterProps) {
  const [expanded, setExpanded] = useState(false);
  if (expanded && notices.length < 2) setExpanded(false);
  // Operational failures have no scanner sequence. Keep surviving rows in
  // arrival order and promote only newly observed occurrences.
  const occurrences = notices.map(n => JSON.stringify([n.key, n.message, n.noticeId]));
  const [order, setOrder] = useState(occurrences);
  const positions = new Map(occurrences.map((key, index) => [key, index]));
  const previous = new Set(order);
  const current = [...occurrences.filter(key => !previous.has(key)), ...order.filter(key => positions.has(key))];
  if (current.length !== order.length || current.some((key, i) => key !== order[i])) setOrder(current);
  if (notices.length === 0 && !dismissError) return null;
  const [first, ...rest] = current.map(key => notices[positions.get(key)!]);
  const hasError = notices.some(notice => !notice.recoverable);
  const collapse = () => setExpanded(false);
  return <section className="scan-notice-center" aria-label="Avvisi di scansione" role={hasError ? 'alert' : undefined}
    onKeyDownCapture={event => {
      if (event.key === 'Escape' && expanded) {
        event.stopPropagation();
        event.currentTarget.querySelector<HTMLButtonElement>('[aria-expanded]')?.focus();
        collapse();
      }
    }}>
    {first && <NoticeRow notice={first} onDismissNotice={onDismissNotice} />}
    {notices.length > 0 && <div className="scan-notice-controls">
      {notices.length > 1 && <button type="button" aria-expanded={expanded} onClick={() => setExpanded(open => !open)}>
        {expanded ? `Comprimi (${notices.length})` : `Mostra tutti (${notices.length})`}
      </button>}
      <button type="button" onClick={onDismissAll}>Chiudi tutti</button>
    </div>}
    {expanded && rest.length > 0 && <ul className="scan-notice-drawer">
      {rest.map(notice => <li key={notice.key}>
        <NoticeRow notice={notice} onDismissNotice={onDismissNotice} />
      </li>)}
    </ul>}
    {dismissError && <p className="notice" role="alert">{dismissError}</p>}
  </section>;
}
