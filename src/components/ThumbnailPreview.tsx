import { convertFileSrc } from '@tauri-apps/api/core';
import type { PointerEvent } from 'react';
import type { ThumbnailDto } from '../types/catalog';

function scrubFrame(event: PointerEvent<HTMLSpanElement>) {
  if (event.pointerType === 'touch') return;
  const node = event.currentTarget;
  const { left, width } = node.getBoundingClientRect();
  const frame = width > 0 ? Math.max(0, Math.min(3, Math.floor((event.clientX - left) * 4 / width))) : 0;
  node.style.setProperty('--scrub-frame', String(frame));
}

export function ThumbnailPreview({ thumb, scrub = false }: { thumb?: ThumbnailDto | null; scrub?: boolean }) {
  if (!thumb || !Number.isSafeInteger(thumb.id) || thumb.id <= 0) return null;
  const src = convertFileSrc(String(thumb.id), 'mcthumb');
  const interactive = scrub && thumb.frameCount === 4;
  return <span key={thumb.id} className="thumbnail" data-frames={thumb.frameCount} aria-hidden="true"
    style={{ backgroundImage: `url("${src}")` }}
    onPointerMove={interactive ? scrubFrame : undefined}
    onPointerLeave={interactive ? event => event.currentTarget.style.setProperty('--scrub-frame', '0') : undefined}>
    {interactive && <span className="scrub-dots"><i /><i /><i /><i /></span>}
  </span>;
}
