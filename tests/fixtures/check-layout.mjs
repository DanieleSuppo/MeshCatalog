// On the Vite fixture page, run: await (await import('./check-layout.mjs')).checkLayout(1.25)
// Uses Chromium layout, not jsdom. The zoomed iframe has a 1366 × 768 physical footprint at DPR 1.
export async function checkLayout(scale = 1) {
  const check = (condition, message) => { if (!condition) throw Error(message); };
  const until = async (read, message) => {
    for (let i = 0; i < 100; i++) { const value = read(); if (value) return value; await new Promise(r => setTimeout(r, 20)); }
    throw Error(message);
  };
  const frame = document.createElement('iframe');
  frame.style.cssText = `display:block;border:0;width:${1366 / scale}px;height:${768 / scale}px;zoom:${scale}`;
  frame.src = new URL('./catalog.html?layout', import.meta.url).href;
  document.body.append(frame);
  try {
    await until(() => frame.contentDocument.querySelector('.folder-card'), 'Fixture did not mount');
    const w = frame.contentWindow, d = frame.contentDocument;
    const $ = selector => d.querySelector(selector), all = selector => [...d.querySelectorAll(selector)];
    const rect = node => node.getBoundingClientRect();
    const report = { viewport: [w.innerWidth, w.innerHeight], dpr: w.devicePixelRatio, cards: [] };
    async function checkCards(selector, kind) {
      let grid = $('.grid-viewport');
      for (const target of [0, 212, 235]) {
        // Stress the actual grid column, including its scrollbar gutter and row padding.
        grid.style.width = target ? `${target + 4 + grid.offsetWidth - grid.clientWidth}px` : '';
        await until(() => $(selector) && (target ? Math.abs(rect($(selector)).width - target) < 1 : rect($(selector)).width > 235), 'Column not settled');
        const card = $(selector), bounds = rect(card);
        const parts = card.querySelectorAll('.card-line,.card-counts,.folder-badge,.card-foot > *,.semantic-chip,.truncate,.clamp-2');
        for (const part of parts) {
          const b = rect(part);
          check(b.height > 0 && b.top >= bounds.top && b.left >= bounds.left && b.bottom <= bounds.bottom && b.right <= bounds.right, `Outside ${selector}: ${part.textContent}`);
          if (!part.matches('.clamp-2')) check(part.scrollHeight <= part.clientHeight + 1, `Vertically clipped: ${part.textContent}`);
          if (!part.matches('.truncate, .clamp-2, .card-line')) check(part.scrollWidth <= part.clientWidth + 1, `Horizontally clipped: ${part.textContent}`);
        }
        const title = card.querySelector('.card-line strong, .card-title');
        check(title.title === title.textContent && title.scrollHeight > title.clientHeight && w.getComputedStyle(title).webkitLineClamp === '2', 'Long title lacks full text or 2-line clamp');
        const thumb = rect(card.querySelector('.thumbnail'));
        check(thumb.height > 0 && (!card.matches('.item-card') || Math.abs(thumb.width - thumb.height) < 1), 'Preview collapsed or distorted');
        report.cards.push({ kind, width: +bounds.width.toFixed(1), footerInset: +(bounds.bottom - rect(card.querySelector('.card-foot')).bottom).toFixed(1) });
      }
      grid.style.width = '';
    }
    await checkCards('.folder-card', 'folder');
    const folder = $('.folder-card');
    folder.focus();
    const key = key => folder.dispatchEvent(new w.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
    key('ArrowRight'); await until(() => $('.folder-scrub-title'), 'Missing keyboard preview');
    key('Escape'); await until(() => !$('.folder-scrub-title') && d.activeElement === folder, 'Escape lost folder focus');
    for (let i = 1; i < 18; i++) {
      const toggle = await until(() => $('.tree-toggle[aria-expanded="false"]'), 'Missing next tree level');
      toggle.click();
      await until(() => all('.tree-select').length === i + 1, `Folder level ${i + 1} missing`);
    }
    const sidebar = $('#sources'), tree = $('.tree-nav');
    check(tree.scrollHeight === tree.clientHeight && tree.scrollWidth === tree.clientWidth, 'Nested tree overflows');
    check(rect(all('.tree-select .tree-name').at(-1)).width > 40, 'Deepest name is not readable');
    check(all('#sources legend').length === 6 && sidebar.scrollHeight > sidebar.clientHeight && sidebar.scrollWidth === sidebar.clientWidth, 'Sidebar cannot scroll all six facets on one axis');
    const facet = all('.facet-option input').at(-1);
    facet.focus(); check(sidebar.scrollTop > 0 && rect(facet).bottom <= rect(sidebar).bottom, 'Focus did not reveal the last filter');
    facet.click(); await until(() => $('.item-card .semantic-chip'), 'Missing model chips');
    await checkCards('.item-card', 'model');
    const opener = $('.item-card'); opener.focus(); opener.click();
    await until(() => d.activeElement === $('#inspector h2'), 'Inspector did not receive focus');
    d.activeElement.dispatchEvent(new w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await until(() => d.activeElement === opener, 'Escape did not restore model card focus');
    $('.grid-viewport').scrollTop = 400000;
    await until(() => Number($('.card-title')?.textContent.split(' ').at(-1)) > 96, 'No later page rendered');
    report.deepCardsMounted = all('.item-card').length;
    check(report.deepCardsMounted < 50 && !$('.grid-viewport canvas'), 'Unbounded or 3D grid');
    all('.view-switch button').at(-1).click();
    await until(() => $('.card-title')?.textContent.endsWith('.zip') && $('.grid-viewport').scrollTop === 0, 'View switch did not reset the scroll');
    check(facet.checked && !$('.semantic-chip'), 'File view lost filter or inherited model chips');
    await checkCards('.item-card', 'file');
    return report;
  } finally { frame.remove(); }
}
