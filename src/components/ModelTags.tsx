import { useEffect, useId, useRef, useState } from 'react';
import { userMessage } from '../api/useCatalogRead';
import type { FacetKey, ModelDetailDto, TagOverrideAction, TaxonomyTagDto } from '../types/catalog';
import { facetGroups } from './CatalogLabels';

export interface TagControls {
  taxonomyTags?: TaxonomyTagDto[];
  taxonomyError?: string;
  onRetryTaxonomy: () => void;
  onOverrideTag: (modelId: number, facet: FacetKey, slug: string, action: TagOverrideAction) => Promise<void>;
}

export function ModelTags({ detail, taxonomyTags, taxonomyError, onRetryTaxonomy, onOverrideTag }: TagControls & { detail: ModelDetailDto }) {
  const id = useId();
  const heading = useRef<HTMLHeadingElement>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const [hovered, setHovered] = useState<string>();
  const [focused, setFocused] = useState<string>();
  const tooltip = hovered ?? focused;
  useEffect(() => {
    if (!tooltip) return;
    const dismiss = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || !document.getElementById(tooltip) || document.querySelector('dialog[open]')) return;
      event.stopPropagation(); setHovered(undefined); setFocused(undefined);
    };
    document.addEventListener('keydown', dismiss, true);
    return () => document.removeEventListener('keydown', dismiss, true);
  }, [tooltip]);

  const available = (taxonomyTags ?? []).filter(tag => !detail.tags.some(t => t.facet === tag.facet && t.slug === tag.slug));
  const apply = async (tag: Pick<TaxonomyTagDto, 'facet' | 'slug' | 'labelIt'>, action: TagOverrideAction, trigger: HTMLElement) => {
    if (saving) return;
    setSaving(true); setError(''); setStatus('');
    try {
      await onOverrideTag(detail.id, tag.facet, tag.slug, action);
      setStatus(`${action === 'add' ? 'Tag aggiunto' : 'Tag escluso'}: ${tag.labelIt}.`);
      setHovered(undefined); setFocused(undefined);
      if ((action === 'exclude' || available.length === 1) && document.activeElement === trigger) heading.current?.focus({ preventScroll: true });
    } catch (e) { setError(userMessage(e)); }
    finally { setSaving(false); }
  };
  return <section className="model-tags" aria-labelledby={`${id}-title`}>
    <div className="tag-heading"><h4 id={`${id}-title`} ref={heading} tabIndex={-1}>Tag del modello</h4>
      <select className="tag-picker tag-add" aria-label="Aggiungi tag" disabled={!available.length} aria-disabled={saving || undefined} value="" onChange={e => {
        const tag = available.find(t => String(t.id) === e.currentTarget.value);
        if (tag) void apply(tag, 'add', e.currentTarget);
      }}>
        <option value="" disabled>{saving ? 'Salvataggio…' : '+ Aggiungi'}</option>
        {facetGroups.map(([facet, label]) => {
          const options = available.filter(t => t.facet === facet);
          return options.length > 0 && <optgroup key={facet} label={label}>{options.map(t => <option key={t.id} value={t.id} disabled={saving}>{t.labelIt}</option>)}</optgroup>;
        })}
      </select>
    </div>
    {detail.tags.length ? <div className="inspector-tags">{facetGroups.map(([facet, label]) => {
      const active = detail.tags.filter(t => t.facet === facet);
      return active.length > 0 && <fieldset className="facet-group" key={facet}><legend>{label}</legend><div className="facet-options">
        {active.map(tag => {
          const tipId = `${id}-${facet}-${tag.slug}`;
          return <span className="tag-pill" key={tag.slug} onPointerEnter={() => setHovered(tipId)} onPointerLeave={() => setHovered(undefined)}>
            {tag.labelIt}
            <button type="button" className="tag-exclude" aria-label={`Escludi ${tag.labelIt}`} aria-describedby={tipId} aria-disabled={saving || undefined}
              onFocus={() => setFocused(tipId)} onBlur={() => setFocused(undefined)} onClick={e => void apply(tag, 'exclude', e.currentTarget)}>×</button>
            <span id={tipId} role="tooltip" className="tag-motivation" hidden={tooltip !== tipId}>{tag.motivationIt}</span>
          </span>;
        })}
      </div></fieldset>;
    })}</div> : <p className="muted">Nessun tag assegnato.</p>}
    {taxonomyError ? <div className="notice" role="alert">Elenco tag non disponibile: {taxonomyError} <button onClick={onRetryTaxonomy}>Riprova</button></div>
      : !taxonomyTags && <p role="status" className="muted">Caricamento elenco tag…</p>}
    {error && <p className="notice" role="alert">{error}</p>}
    <span className="tag-status" role="status">{saving ? 'Salvataggio tag…' : status}</span>
  </section>;
}
