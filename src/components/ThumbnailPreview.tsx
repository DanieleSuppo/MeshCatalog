import { convertFileSrc } from '@tauri-apps/api/core';
import type { CSSProperties, PointerEvent } from 'react';
import type { ThumbnailDto } from '../types/catalog';

function scrubFrame(event: PointerEvent<HTMLSpanElement>) {
  if (event.pointerType === 'touch') return;
  const node = event.currentTarget;
  const { left, width } = node.getBoundingClientRect();
  const frame = width > 0 ? Math.max(0, Math.min(3, Math.floor((event.clientX - left) * 4 / width))) : 0;
  node.style.setProperty('--scrub-frame', String(frame));
}

export function ThumbnailPreview({ thumb, scrub = false, context }: {
  thumb?: ThumbnailDto | null; scrub?: boolean; context?: string;
}) {
  if (!thumb || !Number.isSafeInteger(thumb.id) || thumb.id <= 0) return null;
  const src = convertFileSrc(String(thumb.id), 'mcthumb');
  const atlas = thumb.frameCount === 4 && thumb.width === 1024 && thumb.height === 256;
  const frame = thumb.preferredFrame;
  const preferred = atlas && typeof frame === 'number' && Number.isInteger(frame) && frame >= 0 && frame <= 3 ? frame : 0;
  const interactive = scrub && atlas;
  return <span key={`${context ?? ''}:${thumb.id}:${atlas}:${preferred}:${interactive}`} className="thumbnail" data-frames={thumb.frameCount} aria-hidden="true"
    style={{ backgroundImage: `url("${src}")`, '--preferred-frame': preferred } as CSSProperties}
    onPointerMove={interactive ? scrubFrame : undefined}
    onPointerLeave={interactive ? event => event.currentTarget.style.removeProperty('--scrub-frame') : undefined}>
    {interactive && <span className="scrub-dots"><i /><i /><i /><i /></span>}
  </span>;
}
