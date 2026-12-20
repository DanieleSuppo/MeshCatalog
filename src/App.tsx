import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import * as ipc from './api/tauriClient';
import { invalidateViewerMeshes, reportViewerProgress } from './api/viewerMeshCache';
import { useCatalogRead, userMessage, type ReadFailure } from './api/useCatalogRead';
import { CatalogGrid, EmptyCatalog } from './components/CatalogGrid';
import { formatNumber, Icon, modelCountLabel } from './components/CatalogLabels';
import { SourceSidebar } from './components/SourceSidebar';
import { DropboxFolderPickerModal } from './components/DropboxFolderPickerModal';
import { InspectorPanel } from './components/InspectorPanel';
import { QuickLookModal } from './components/QuickLookModal';
import { isEmbeddedPreview, isImage, isMesh, isOnlineOnly } from './components/ViewerAsset';
import { canonicalNoticeLine, type DismissTarget } from './components/ScanNoticeCenter';
import { TopCommandBar } from './components/TopCommandBar';
import type { FacetKey, FileCardDto, FolderTreeNode, IndexerErrorEvent, IndexerProgressEvent, ModelCardDto, ScanStatusDto, SearchQuery, SourceFilter, ViewMode } from './types/catalog';

const PANEL_STORAGE_KEY = 'meshcatalog.panelWidths';
const PANEL_BOUNDS = {
  rail: { min: 190, max: 480, step: 16, defaultWide: 292, defaultDesktop: 256 },
  inspector: { min: 220, max: 560, step: 16, defaultWide: 340, defaultDesktop: 296 },
} as const;
type PanelSide = keyof typeof PANEL_BOUNDS;
type PanelWidths = Partial<Record<PanelSide, number>>;

function clampPanelWidth(side: PanelSide, value: number) {
  const { min, max } = PANEL_BOUNDS[side];
  return Math.round(Math.max(min, Math.min(max, value)));
}

function readStoredPanelWidths(): PanelWidths {
  try {
    const raw = window.localStorage?.getItem(PANEL_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const next: PanelWidths = {};
    for (const side of ['rail', 'inspector'] as const) {
      if (typeof parsed[side] === 'number' && Number.isFinite(parsed[side])) {
        next[side] = clampPanelWidth(side, parsed[side]);
      }
    }
    return next;
  } catch {
    return {};
  }
}

function defaultPanelWidth(side: PanelSide) {
  return window.innerWidth >= 1500 ? PANEL_BOUNDS[side].defaultWide : PANEL_BOUNDS[side].defaultDesktop;
}

function pathTo(nodes: FolderTreeNode[], id: number | null): FolderTreeNode[] {
  if (id === null) return [];
  for (const node of nodes) {
    if (node.id === id) return [node];
    const trail = pathTo(node.children, id);
    if (trail.length) return [node, ...trail];
  }
  return [];
}

function useIndexer(refresh: (changedModels?: ReadonlySet<number>) => void) {
  const [status, setStatus] = useState<ScanStatusDto | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [liveErrors, setLiveErrors] = useState<IndexerErrorEvent[]>([]);
  const [dismissError, setDismissError] = useState<string | null>(null);
  const generation = useRef(0);
  // Reject late deliveries only up to the last confirmed dismissal for each selector.
  const masks = useRef(new Map<string, number>());
  const isMasked = useCallback(({ noticeId, sourceId, message, path }: IndexerErrorEvent) => {
    if (noticeId == null) return false;
    const line = canonicalNoticeLine(message, path);
    return [[null, null], [sourceId, null], [null, line], [sourceId, line]]
      .some(selector => (masks.current.get(JSON.stringify(selector)) ?? -1) >= noticeId);
  }, []);
  const syncStatus = useCallback(async () => {
    const request = ++generation.current;
    try {
      const next = await ipc.get_scan_status();
      if (generation.current === request) setStatus({ ...next, recentErrors: next.recentErrors.filter(event => !isMasked(event)) });
    } catch (e) { if (generation.current === request) setScanError(userMessage(e)); }
  }, [isMasked]);
  useEffect(() => {
    let alive = true;
    let batchTimer: number | undefined, progressTimer: number | undefined;
    let latest: IndexerProgressEvent | undefined;
    let changedModels = new Set<number>();
    const disposers: (() => void)[] = [];
    const flushProgress = () => {
      progressTimer = undefined;
      if (!alive || !latest) return;
      const p = latest;
      setStatus(prev => {
        const next = { isRunning: true, isPaused: p.isPaused ?? prev?.isPaused ?? false, activeSourceId: p.sourceId, pass: p.pass,
          phaseLabel: p.phaseLabel, processed: p.processed, total: p.total, currentItem: p.currentItem,
          recentErrors: prev?.recentErrors ?? [], lastNoticeId: prev?.lastNoticeId ?? 0 };
        return next;
      });
    };
    const subscriptions = [
      ipc.listenIndexer('indexer://progress', p => {
        if (!alive) return;
        ++generation.current; latest = p;
        if (progressTimer === undefined) progressTimer = window.setTimeout(flushProgress, 80);
      }),
      ipc.listenIndexer('indexer://batch_updated', batch => {
        if (!alive) return;
        if (batch.previewOnly !== true) invalidateViewerMeshes(batch.sourceId, new Set(batch.updatedModelIds));
        for (const id of batch.updatedModelIds) changedModels.add(id);
        if (batchTimer === undefined) batchTimer = window.setTimeout(() => {
          batchTimer = undefined; refresh(changedModels);
          changedModels = new Set();
        }, 300);
      }),
      ipc.listenIndexer('indexer://error', p => {
        if (!alive || isMasked(p)) return;
        setLiveErrors(prev => {
          const next = [...prev, p];
          return next.length > 40 ? next.slice(-40) : next;
        });
      }),
      ipc.listenIndexer('indexer://completed', () => {
        if (!alive) return;
        window.clearTimeout(batchTimer); window.clearTimeout(progressTimer);
        batchTimer = progressTimer = undefined;
        changedModels = new Set(); refresh(); void syncStatus();
      }),
      ipc.listenViewerProgress(progress => {
        if (alive) reportViewerProgress(progress);
      }),
    ];
    void Promise.all(subscriptions.map(sub => sub.then(dispose => { if (alive) disposers.push(dispose); else dispose(); })))
      .then(() => { if (alive) { void syncStatus(); refresh(); } })
      .catch(e => { if (alive) setScanError(userMessage(e)); });
    return () => { alive = false; ++generation.current; window.clearTimeout(batchTimer); window.clearTimeout(progressTimer); disposers.forEach(fn => fn()); };
  }, [refresh, syncStatus, isMasked]);
  const scan = async (sourceId?: number) => {
    setScanError(null);
    try { await ipc.start_index_scan(sourceId); await syncStatus(); refresh(); } catch (e) { setScanError(userMessage(e)); }
  };
  const control = async (action: () => Promise<void>) => {
    try { await action(); await syncStatus(); } catch (e) { setScanError(userMessage(e)); }
  };
  const dismissNotice = async (sourceId: number | null, message: string | null, onDismissed: () => void) => {
    setDismissError(null);
    try {
      await ipc.dismiss_scan_notices(sourceId ?? undefined, message ?? undefined);
      const request = ++generation.current;
      const matches = (event: IndexerErrorEvent) => (sourceId === null || sourceId === event.sourceId)
        && (message === null || message === canonicalNoticeLine(event.message, event.path));
      const next = await ipc.get_scan_status().catch(error => {
        if (generation.current === request) setScanError(userMessage(error));
        return null;
      });
      // Matching entries still in the post-write snapshot arrived after the delete.
      const baseline = next ? Math.min(next.lastNoticeId ?? 0, ...next.recentErrors
        .filter(matches).map(event => (event.noticeId ?? Infinity) - 1))
        : Math.max(status?.lastNoticeId ?? 0, ...liveErrors.map(event => event.noticeId ?? 0));
      const key = JSON.stringify([sourceId, message]);
      if (sourceId === null && message === null) {
        for (const [selector, id] of masks.current) if (id <= baseline) masks.current.delete(selector);
      }
      masks.current.set(key, Math.max(masks.current.get(key) ?? 0, baseline));
      const keep = (event: IndexerErrorEvent) => !isMasked(event) && !(event.noticeId == null && matches(event));
      setLiveErrors(prev => prev.filter(keep));
      setStatus(prev => {
        const snapshot = next && generation.current === request ? next : prev;
        return snapshot && { ...snapshot, recentErrors: snapshot.recentErrors.filter(keep) };
      });
      onDismissed();
    } catch (e) { setDismissError(userMessage(e)); }
  };
  return { status, scanError, liveErrors, dismissError, scan, cancel: () => control(ipc.cancel_index_scan),
    pause: () => control(ipc.pause_index_scan), resume: () => control(ipc.resume_index_scan),
    dismissNotice, clearScanError: () => setScanError(null) };
}

export function App() {
  const [version, setVersion] = useState<string>();
  useEffect(() => {
    let mounted = true;
    void getVersion().then(value => { if (mounted) setVersion(value); }).catch(() => {
      // Version metadata is optional; the local catalog does not depend on it.
    });
    return () => { mounted = false; };
  }, []);
  const [revision, setRevision] = useState(0);
  const [accountRevision, setAccountRevision] = useState(0);
  const refreshDropboxStatus = useCallback(() => setAccountRevision(v => v + 1), []);
  const [selection, select] = useState<{
    modelId: number | null; itemId: number; item: FileCardDto | ModelCardDto; revision: number;
  } | null>(null);
  const [pieceId, selectPiece] = useState<number>();
  const [quickLook, setQuickLook] = useState(false);
  const modelId = selection?.modelId ?? null;
  const loadDetail = useCallback(() => modelId === null ? Promise.resolve(null) : ipc.get_model_detail(modelId), [modelId]);
  const detail = useCatalogRead(loadDetail, selection?.revision ?? 0);
  const selectedItem = selection?.item;
  const itemFile = selectedItem && 'modelId' in selectedItem ? selectedItem : undefined;
  const orphanId = modelId === null ? itemFile?.id : undefined;
  const refreshOrphan = useCallback((file: FileCardDto) => select(s =>
    s?.modelId === null && s.itemId === file.id && s.item.sourceId === file.sourceId && s.item !== file
      ? { ...s, item: file } : s), []);
  const modelCard = selectedItem && 'containerKind' in selectedItem ? selectedItem : undefined;
  const { files, pieces, defaultPiece } = useMemo(() => {
    const files = detail.value?.files ?? [];
    const pieces = files.filter(piece => isMesh(piece) || isImage(piece) || isEmbeddedPreview(piece));
    const defaultPiece = pieces.find(piece => isMesh(piece) && !isOnlineOnly(piece))
      ?? pieces.find(piece => !isOnlineOnly(piece)) ?? pieces[0] ?? files[0];
    return { files, pieces, defaultPiece };
  }, [detail.value]);
  const requestedFile = pieceId ?? itemFile?.id;
  const matchedFile = useMemo(() => requestedFile === undefined ? undefined : files.find(piece => piece.id === requestedFile), [files, requestedFile]);
  const selectedFile = matchedFile ?? itemFile ?? defaultPiece;
  useEffect(() => {
    if (!selectedItem) return;
    const keyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && quickLook) { event.preventDefault(); setQuickLook(false); return; }
      if (event.key !== ' ' || event.repeat || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.defaultPrevented) return;
      const target = event.target;
      if (!(target instanceof window.Element)) return;
      const inScope = quickLook ? target.closest('dialog.quick-look') : target === document.body || target.closest('main.catalog-main, #inspector');
      if (!inScope) return;
      const control = target.closest('button,a[href],input,textarea,select,summary,[role="button"],[contenteditable]');
      // Space on the selected grid card is the one exception to native control activation.
      if (control && !control.matches('.grid-viewport .item-card[aria-pressed="true"]')) return;
      event.preventDefault();
      setQuickLook(open => !open);
    };
    window.addEventListener('keydown', keyDown);
    return () => window.removeEventListener('keydown', keyDown);
  }, [selectedItem, quickLook]);
  const refresh = useCallback((changedModels?: ReadonlySet<number>) => {
    setRevision(v => v + 1);
    if (!changedModels) refreshDropboxStatus();
    select(s => {
      if (!s) return s;
      if (s.modelId !== null && (!changedModels || changedModels.has(s.modelId))) return { ...s, revision: s.revision + 1 };
      return s;
    });
  }, [refreshDropboxStatus]);
  const overrideTag: typeof ipc.override_model_tag = async (id, facet, slug, action) => {
    await ipc.override_model_tag(id, facet, slug, action);
    refresh(new Set([id]));
  };
  const indexer = useIndexer(refresh);
  const [activeSourceFilter, setFilter] = useState<SourceFilter>('all');
  const [activeSourceId, setSource] = useState<number | null>(null);
  const [activeFolderId, setFolder] = useState<number | null>(null);
  const [viewMode, setView] = useState<ViewMode>('models');
  const [searchText, setSearchText] = useState('');
  const [text, setText] = useState('');
  const [activeFacets, setFacets] = useState<Partial<Record<FacetKey, string[]>>>({});
  const hasActiveFacets = Object.keys(activeFacets).length > 0;
  const isFiltered = !!text || hasActiveFacets;
  const toggleFacet = (facet: FacetKey, slug: string) => setFacets(current => {
    const values = current[facet] ?? [];
    const next = { ...current };
    if (!values.includes(slug)) next[facet] = [...values, slug];
    else if (values.length > 1) next[facet] = values.filter(value => value !== slug);
    else delete next[facet];
    return next;
  });
  const clearFacets = () => setFacets({});
  const [navOpen, setNavOpen] = useState(false);
  const [busy, setBusy] = useState<number | null>(null);
  const [actionError, setActionError] = useState<{ message: string; retry: () => void } | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const opener = useRef<HTMLElement | null>(null);
  const sources = useCatalogRead(ipc.list_sources, revision);
  const account = useCatalogRead(ipc.get_dropbox_account_status, accountRevision);
  const settings = useCatalogRead(ipc.get_indexer_settings, 0);
  const [cloudRamSaved, setCloudRamSaved] = useState<boolean>();
  const [cloudRamBusy, setCloudRamBusy] = useState(false);
  const [cloudRamError, setCloudRamError] = useState<string>();
  const toggleCloudRam = async (enabled: boolean) => {
    setCloudRamBusy(true); setCloudRamError(undefined);
    try { setCloudRamSaved((await ipc.set_cloud_ram_render_enabled(enabled)).renderCloudStlInRam); }
    catch (error) { setCloudRamError(userMessage(error)); }
    finally { setCloudRamBusy(false); }
  };
  const [dropboxPicker, setDropboxPicker] = useState(false);
  const [dropboxBusy, setDropboxBusy] = useState(false);
  const [dropboxError, setDropboxError] = useState<string>();
  const dropboxAuthRequired = useCallback(() => { setDropboxPicker(false); refreshDropboxStatus(); }, [refreshDropboxStatus]);
  const updateDropboxAccount = async (connect: boolean) => {
    setDropboxBusy(true); setDropboxError(undefined);
    try {
      if (connect) {
        await ipc.connect_dropbox_oauth();
        if (!account.value?.needsReauth) setDropboxPicker(true);
      } else {
        await ipc.disconnect_dropbox_account();
        setDropboxPicker(false);
      }
      refresh();
    } catch (error) { setDropboxError(userMessage(error)); }
    finally { setDropboxBusy(false); }
  };
  const taxonomy = useCatalogRead(ipc.list_taxonomy_tags, 0);
  const loadTree = useCallback(() => ipc.get_folder_tree(activeSourceFilter), [activeSourceFilter]);
  const tree = useCatalogRead(loadTree, revision);
  const trail = useMemo(() => pathTo(tree.value ?? [], activeFolderId), [tree.value, activeFolderId]);
  const source = sources.value?.find(s => s.id === activeSourceId);
  const scope = trail.at(-1)?.name ?? source?.name ?? ({ local: 'Sorgenti locali', dropbox: 'Sorgenti Dropbox', all: 'Tutte le sorgenti' }[activeSourceFilter]);

  const navigate = (sourceId: number | null, folderId: number | null) => {
    setSource(sourceId); setFolder(folderId); select(null); setQuickLook(false); setNavOpen(false); heading.current?.focus({ preventScroll: true });
  };
  const changeFilter = (filter: SourceFilter) => { setFilter(filter); navigate(null, null); };
  useEffect(() => {
    if (activeSourceId === null || !tree.value || !sources.value) return;
    if (!source) { setSource(null); setFolder(null); select(null); setQuickLook(false); return; }
    // Pass 2 may absorb a provisional folder. Stay inside the source instead of showing a dead scope.
    if (!trail.length) {
      const rootId = tree.value.find(n => n.sourceId === activeSourceId)?.id ?? null;
      if (rootId !== activeFolderId) { setFolder(rootId); select(null); setQuickLook(false); }
    }
  }, [activeSourceId, activeFolderId, tree.value, sources.value, source, trail]);
  useEffect(() => {
    const timer = window.setTimeout(() => setText(searchText.trim()), 45);
    return () => window.clearTimeout(timer);
  }, [searchText]);
  const query: SearchQuery = useMemo(() => ({ text, viewMode, sourceFilter: activeSourceFilter, sourceId: activeSourceId,
    folderId: activeFolderId, offset: 0, limit: 96, facets: activeFacets }), [text, viewMode, activeSourceFilter, activeSourceId, activeFolderId, activeFacets]);
  const load = useCallback(() => ipc.search_catalog(query), [query]);
  const catalog = useCatalogRead(load, revision);
  const page = catalog.value;
  // Affinity is a separate explicit read: never derived from direct items, totals, or errors.
  const affinityCriteriaKey = JSON.stringify([text, viewMode, activeSourceFilter, activeSourceId, activeFolderId, activeFacets]);
  const [affinityRequested, setAffinityRequested] = useState(false);
  useEffect(() => { setAffinityRequested(false); }, [affinityCriteriaKey]);
  useEffect(() => { if (page && page.canRequestAffinity !== true) setAffinityRequested(false); }, [page]);
  const affinityGateOpen = affinityRequested && page?.canRequestAffinity === true;
  const loadAffinity = useCallback(() => affinityGateOpen
    ? ipc.search_catalog({ ...query, offset: 0 }, true)
    : Promise.resolve(null), [query, affinityGateOpen]);
  const affinityRead = useCatalogRead(loadAffinity, revision);
  useEffect(() => { if (affinityRead.value && !affinityRead.value.affinity) setAffinityRequested(false); }, [affinityRead.value]);
  const affinity = affinityGateOpen ? affinityRead.value?.affinity : undefined;
  const loadAffinityPage = useCallback((offset: number) =>
    ipc.search_catalog({ ...query, offset }, true).then(result => result.affinity?.items ?? []), [query]);
  const [hiddenFailures, setHiddenFailures] = useState<ReadonlySet<ReadFailure>>(new Set());
  const [hiddenRows, setHiddenRows] = useState<ReadonlySet<string>>(new Set());
  const [viewerFailures, setViewerFailures] = useState<ReadonlyArray<{ key: string; sourceId: number; relPath: string; message: string }>>([]);
  const reportViewerFailure = useCallback((file: FileCardDto, message: string) => {
    const key = `viewer:${file.id}:${message}`;
    const relPath = file.relPath === file.filename ? file.uri : file.relPath;
    setViewerFailures(prev => prev.some(entry => entry.key === key)
      ? prev : [...prev, { key, sourceId: file.sourceId, relPath, message }]);
  }, []);
  const readers = [settings, account, sources, tree, taxonomy, catalog];
  const visibleFailure = (failure?: ReadFailure) => failure && !hiddenFailures.has(failure) ? failure : undefined;
  const failedRead = visibleFailure(sources.failure) ? sources : visibleFailure(tree.failure) ? tree : undefined;
  const hideFailures = (...failures: (ReadFailure | undefined)[]) => setHiddenFailures(prev => new Set(
    readers.flatMap(({ failure }) => failure && (prev.has(failure) || failures.includes(failure)) ? [failure] : []),
  ));
  const noticeSources = useMemo(() => (sources.value ?? []).map(source => ({
    ...source,
    lastError: source.lastError?.split('\n').filter(row => !hiddenRows.has(JSON.stringify([source.id, row]))).join('\n') || null,
  })), [sources.value, hiddenRows]);
  const dismissScanNotices = (sourceId: number | null, message: string | null) => {
    void indexer.dismissNotice(sourceId, message, () => {
      const selected = (id: number) => sourceId === null || sourceId === id;
      // Hide stale rows (including the durable Dropbox marker). New events bypass this filter.
      setHiddenRows(prev => {
        const hidden = new Set(prev);
        const hide = (id: number, row: string) => {
          if (selected(id) && (message === null || message === row)) hidden.add(JSON.stringify([id, row]));
        };
        for (const source of sources.value ?? []) source.lastError?.split('\n').forEach(row => hide(source.id, row));
        for (const event of [...indexer.liveErrors, ...(indexer.status?.recentErrors ?? [])]) {
          hide(event.sourceId, canonicalNoticeLine(event.message, event.path));
        }
        return hidden;
      });
      sources.updateValue(current => current.map(source => {
        if (!selected(source.id) || !source.lastError) return source;
        const remaining = message === null ? null : source.lastError.split('\n').filter(line => line !== message).join('\n') || null;
        return { ...source, lastError: remaining };
      }));
    });
  };
  const viewerNotices = useMemo(() => {
    const names = new Map((sources.value ?? []).map(s => [s.id, s.name]));
    return viewerFailures.map(entry => ({
      key: entry.key,
      sourceId: entry.sourceId,
      sourceName: names.get(entry.sourceId) ?? null,
      path: entry.relPath,
      message: entry.message,
      canonical: null,
      recoverable: false,
      onDismiss: () => setViewerFailures(prev => prev.filter(v => v.key !== entry.key)),
    }));
  }, [viewerFailures, sources.value]);
  const dismissTarget = ({ extraId, sourceId, message }: DismissTarget) => {
    switch (extraId) {
      case 'scan': indexer.clearScanError(); break;
      case 'cloud-ram': if (cloudRamError) setCloudRamError(undefined); else hideFailures(settings.failure); break;
      case 'reads': if (actionError) setActionError(null); else hideFailures(failedRead?.failure); break;
      case 'dropbox': if (dropboxError) setDropboxError(undefined); else hideFailures(account.failure); break;
      case 'taxonomy': hideFailures(taxonomy.failure); break;
      case 'catalog': hideFailures(catalog.failure); break;
      default: dismissScanNotices(sourceId, message);
    }
  };
  const dismissAllTargets = () => {
    hideFailures(...readers.map(({ failure }) => failure));
    indexer.clearScanError();
    setCloudRamError(undefined);
    setActionError(null);
    setDropboxError(undefined);
    setViewerFailures([]);
    dismissScanNotices(null, null);
  };
  const retryCloudRam = cloudRamError ? () => void toggleCloudRam(!((cloudRamSaved ?? settings.value?.renderCloudStlInRam) ?? false))
    : settings.retry;
  const addFolder = async () => {
    setActionError(null);
    try {
      const picked = await ipc.pick_local_folder();
      if (picked !== null) { const id = await ipc.add_local_source(picked); refresh(); await indexer.scan(id); }
    } catch (e) { setActionError({ message: userMessage(e), retry: () => void addFolder() }); setNavOpen(true); }
  };
  const removeSource = async (id: number) => {
    setBusy(id); setActionError(null);
    try {
      await ipc.remove_source(id);
      invalidateViewerMeshes(id);
      select(s => s?.item.sourceId === id ? null : s);
      refresh();
    } catch (e) { setActionError({ message: userMessage(e), retry: () => void removeSource(id) }); } finally { setBusy(null); }
  };
  const inspect = (modelId: number | null, itemId: number, item: FileCardDto | ModelCardDto) => {
    opener.current = document.activeElement as HTMLElement;
    select({ modelId, itemId, item, revision: 0 }); selectPiece(undefined); setQuickLook(false);
  };
  const closeInspector = () => { select(null); setQuickLook(false); (opener.current?.isConnected ? opener.current : heading.current)?.focus(); };
  const [panelWidths, setPanelWidths] = useState<PanelWidths>(readStoredPanelWidths);
  const [draggingSide, setDraggingSide] = useState<PanelSide | null>(null);
  const dragCleanup = useRef<(() => void) | null>(null);
  useEffect(() => {
    try {
      if (panelWidths.rail === undefined && panelWidths.inspector === undefined) {
        window.localStorage?.removeItem(PANEL_STORAGE_KEY);
      } else {
        window.localStorage?.setItem(PANEL_STORAGE_KEY, JSON.stringify(panelWidths));
      }
    } catch {
      // Persistence is optional when storage is unavailable.
    }
  }, [panelWidths]);
  useEffect(() => () => dragCleanup.current?.(), []);
  const startResize = (side: PanelSide, event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    dragCleanup.current?.();
    const startX = event.clientX;
    const base = panelWidths[side] ?? (side === 'rail'
      ? document.getElementById('sources')?.getBoundingClientRect().width
      : document.getElementById('inspector')?.getBoundingClientRect().width) ?? defaultPanelWidth(side);
    setDraggingSide(side);
    const onMove = (move: PointerEvent) => {
      const delta = side === 'rail' ? move.clientX - startX : startX - move.clientX;
      setPanelWidths(prev => ({ ...prev, [side]: clampPanelWidth(side, base + delta) }));
    };
    const onStop = () => {
      setDraggingSide(null);
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onStop);
      window.removeEventListener('pointercancel', onStop);
      dragCleanup.current = null;
    };
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onStop);
    window.addEventListener('pointercancel', onStop);
    dragCleanup.current = onStop;
  };
  const resetPanel = (side: PanelSide) => setPanelWidths(prev => {
    const next = { ...prev };
    delete next[side];
    return next;
  });
  const resizeByKey = (side: PanelSide, event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight' && event.key !== 'Home') return;
    event.preventDefault();
    if (event.key === 'Home') { resetPanel(side); return; }
    const direction = event.key === 'ArrowRight' ? 1 : -1;
    const delta = (side === 'rail' ? direction : -direction) * PANEL_BOUNDS[side].step;
    setPanelWidths(prev => ({ ...prev, [side]: clampPanelWidth(side, (prev[side] ?? defaultPanelWidth(side)) + delta) }));
  };
  const shellStyle: CSSProperties = {
    ...(panelWidths.rail !== undefined ? { '--rail-user': `${panelWidths.rail}px` } : {}),
    ...(panelWidths.inspector !== undefined ? { '--inspector-user': `${panelWidths.inspector}px` } : {}),
  } as CSSProperties;
  const firstRun = sources.value?.length === 0;
  const hasContent = page && (page.subfolders.length > 0 || page.items.length > 0);
  return <div className="studio-shell" data-nav-open={navOpen} style={shellStyle}>
    <TopCommandBar version={version} status={indexer.status} scanError={indexer.scanError} onScanAll={() => void indexer.scan()} onCancelScan={indexer.cancel}
      onPauseScan={indexer.pause} onResumeScan={indexer.resume}
      viewMode={viewMode} onView={mode => { setView(mode); select(null); setQuickLook(false); }} searchText={searchText} onSearch={value => { setSearchText(value); select(null); setQuickLook(false); }}
      queryTimeMs={page?.queryTimeMs} hasSources={!!sources.value?.length} navOpen={navOpen} onToggleNav={() => setNavOpen(open => !open)}
      cloudRamEnabled={cloudRamSaved ?? settings.value?.renderCloudStlInRam} cloudRamBusy={cloudRamBusy || !settings.value}
      cloudRamError={cloudRamError} onToggleCloudRam={enabled => void toggleCloudRam(enabled)}
      onRetryCloudRam={retryCloudRam}
      sources={noticeSources} liveErrors={indexer.liveErrors} settingsError={visibleFailure(settings.failure)?.message}
      actionError={actionError?.message ?? failedRead?.error} onRetryReads={actionError?.retry ?? failedRead?.retry}
      dropboxError={dropboxError ?? visibleFailure(account.failure)?.message}
      taxonomyError={visibleFailure(taxonomy.failure)?.message} onRetryTaxonomy={taxonomy.retry}
      catalogError={visibleFailure(catalog.failure)?.message} onRetryCatalog={catalog.retry} dismissError={indexer.dismissError}
      onDismissNotice={dismissTarget} onDismissAll={dismissAllTargets} viewerNotices={viewerNotices}
      onReauthDropbox={() => void updateDropboxAccount(true)} />
    <SourceSidebar sources={sources.value ?? []} tree={tree.value ?? []} activeFolderId={activeFolderId} activeSourceId={activeSourceId} activePath={trail}
      filter={activeSourceFilter} onFilter={changeFilter} onNavigate={navigate}
      busySourceId={busy ?? (indexer.status?.activeSourceId ?? null)} onAddFolder={addFolder} onRemoveSource={removeSource} onScanSource={indexer.scan}
      taxonomyTags={taxonomy.value} facetCounts={page?.facetCounts} activeFacets={activeFacets} onToggleFacet={toggleFacet} onClearFacets={clearFacets}
      dropboxStatus={account.value} dropboxBusy={dropboxBusy}
      onConnectDropbox={() => void updateDropboxAccount(true)} onDisconnectDropbox={() => void updateDropboxAccount(false)}
      onAddDropboxFolder={() => setDropboxPicker(true)}
      loading={!sources.value && !sources.error} loadFailed={!!sources.failure} />
    <div role="separator" tabIndex={0} className="panel-resizer" data-side="rail" data-dragging={draggingSide === 'rail'}
      aria-orientation="vertical" aria-label="Ridimensiona pannello cartelle"
      aria-valuemin={PANEL_BOUNDS.rail.min} aria-valuemax={PANEL_BOUNDS.rail.max} aria-valuenow={panelWidths.rail ?? defaultPanelWidth('rail')}
      title="Trascina per allargare (doppio clic per ripristinare)"
      onPointerDown={event => startResize('rail', event)} onDoubleClick={() => resetPanel('rail')} onKeyDown={event => resizeByKey('rail', event)} />
    <main className="catalog-main">
      <div className="catalog-heading">
        <nav className="breadcrumbs" aria-label="Percorso del catalogo"><button onClick={() => changeFilter(activeSourceFilter)}>Catalogo</button>{trail.slice(0, -1).map(n => <span key={n.id}><Icon name="arrow" /><button onClick={() => navigate(n.sourceId, n.id)}>{n.name}</button></span>)}</nav>
        <h1 ref={heading} tabIndex={-1}>{scope}</h1>
        <p role="status">{page ? `${modelCountLabel(page.totalModels)} · ${formatNumber(page.totalFiles)} file${hasActiveFacets ? ' con i filtri attivi' : text ? ' nella ricerca' : ''}` : catalog.error ? 'Conteggi non disponibili' : 'Lettura del catalogo…'}</p>
      </div>
      {hasContent ? <CatalogGrid query={query} firstPage={page} revision={revision} selectedItemId={selection?.itemId ?? null} orphanId={orphanId} onOrphanRead={refreshOrphan} onOpen={f => navigate(f.sourceId, f.id)} onInspect={inspect} />
        : page && !catalog.error ? <EmptyCatalog title={isFiltered ? 'Nessun risultato' : firstRun ? 'Il catalogo è vuoto' : 'Nessun elemento indicizzato'}>
          <p>{hasActiveFacets ? 'Prova a rimuovere un filtro per ampliare i risultati.' : text ? 'Prova un altro titolo, percorso o formato.' : firstRun ? 'Aggiungi la prima cartella dei modelli. I file originali restano sul disco, in sola lettura.' : 'Avvia una scansione o scegli un’altra cartella.'}</p>
          {page.canRequestAffinity === true && !affinityRequested ? <button type="button" onClick={() => setAffinityRequested(true)}>Mostra affinità tematiche</button> : null}
          {isFiltered ? <button onClick={() => { setSearchText(''); setText(''); clearFacets(); heading.current?.focus(); }}>
            {text && hasActiveFacets ? 'Cancella ricerca e filtri' : text ? 'Cancella ricerca' : 'Azzera filtri'}
          </button> : firstRun ? <button onClick={addFolder}>Aggiungi cartella</button> : null}
        </EmptyCatalog> : null}
      {affinityGateOpen && affinityRead.error ? <div role="alert" className="notice">{affinityRead.error} <button type="button" onClick={affinityRead.retry}>Riprova</button></div> : null}
      {affinity ? <section className="affinity-section">
        <CatalogGrid query={query} firstPage={{ ...page!, items: affinity.items, subfolders: [] }} revision={revision}
          selectedItemId={selection?.itemId ?? null} orphanId={orphanId} onOrphanRead={refreshOrphan} onOpen={f => navigate(f.sourceId, f.id)} onInspect={inspect}
          loadPage={loadAffinityPage} headingText="Affinità tematiche" totalOverride={affinity.total}
          viewportLabel="Affinità tematiche" sectionKey={affinityCriteriaKey} />
        {affinity.total === 0 ? <p role="status">Nessuna affinità tematica disponibile per i criteri correnti.</p> : null}
      </section> : null}
    </main>
    <div role="separator" tabIndex={0} className="panel-resizer" data-side="inspector" data-dragging={draggingSide === 'inspector'}
      aria-orientation="vertical" aria-label="Ridimensiona pannello Inspector"
      aria-valuemin={PANEL_BOUNDS.inspector.min} aria-valuemax={PANEL_BOUNDS.inspector.max} aria-valuenow={panelWidths.inspector ?? defaultPanelWidth('inspector')}
      title="Trascina per allargare (doppio clic per ripristinare)"
      onPointerDown={event => startResize('inspector', event)} onDoubleClick={() => resetPanel('inspector')} onKeyDown={event => resizeByKey('inspector', event)} />
    <InspectorPanel key={selectedItem ? `${itemFile ? 'file' : 'model'}:${selectedItem.id}` : 'empty'} item={selectedItem}
      detail={detail.value} file={selectedFile} error={detail.error} onRetry={detail.retry} onSelectFile={selectPiece}
      taxonomyTags={taxonomy.value} taxonomyError={taxonomy.error} onRetryTaxonomy={taxonomy.retry} onOverrideTag={overrideTag}
      onClose={closeInspector} quickLook={quickLook} onQuickLook={() => setQuickLook(true)} onDropboxAuthRequired={refreshDropboxStatus} onViewerFailure={reportViewerFailure} />
    {dropboxPicker && <DropboxFolderPickerModal onClose={() => setDropboxPicker(false)} onAuthRequired={dropboxAuthRequired}
      onAdded={id => { setDropboxPicker(false); setFilter('dropbox'); navigate(id, null); refresh(); void indexer.scan(id); }} />}
    {quickLook && selectedItem && <QuickLookModal title={detail.value?.displayTitle ?? modelCard?.displayTitle ?? itemFile?.filename ?? 'QuickLook'}
      file={selectedFile} pieces={pieces} preview={detail.value?.heroThumbnail ?? modelCard?.heroThumbnail} error={detail.error}
      onSelect={selectPiece} onClose={() => setQuickLook(false)} onDropboxAuthRequired={refreshDropboxStatus} />}
  </div>;
}
