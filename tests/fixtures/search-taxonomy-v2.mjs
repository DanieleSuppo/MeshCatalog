// Test-only corpus and hand-annotated oracle. No catalog/FTS reads or writes.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { crc32 } from 'node:zlib';

const manifest = JSON.parse(readFileSync(new URL('./search-taxonomy-v2.json', import.meta.url), 'utf8'));
const { background, cities, facets, packs, page, seed, sources } = manifest;
const pad = (n, width) => String(n).padStart(width, '0');
const key = (pack) => `${pack.source}:${pack.path}`;
const fileKey = (pack, member) => `${key(pack)}#${member}`;
const asciiFold = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
const cmp = (a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b));
const numbered = (parts, id) => parts.map((file) => file.replace(/\.stl$/, ` ${id}.stl`));
const isZip = (pack) => pack.path.endsWith('.zip');
const files = (pack) => isZip(pack) ? ['$archive', ...pack.members] : pack.members;
const title = (pack) => pack.title ?? basename(pack.path).replace(/\.(stl|zip)$/i, '');
const filename = (pack, member) => basename(member === '.' || member === '$archive' ? pack.path : member);

function corpus() {
  const rows = new Map(Object.entries(packs).map(([id, pack], n) => [id, {
    source: 'L', members: numbered(background.parts, `Z${pad(n, 3)}`), ...pack,
    tags: pack.orphan ? {} : { print_tech: 'unknown', ...pack.tags },
  }]));
  for (let b = 0; b < background.branches; b++) {
    for (let p = 0; p < background.packsPerBranch; p++) {
      const n = b * background.packsPerBranch + p;
      const cycle = n % background.cycle.length;
      const [tech, name, tags] = background.cycle[cycle];
      rows.set(`bg${pad(n, 5)}`, {
        source: 'L', path: `Q00/B${pad(b, 3)}/${tech}/${name} ${pad(n, 5)}`,
        members: numbered(background.parts, `B${pad(n, 5)}`), tags, group: `@bg${cycle}`,
      });
    }
  }
  for (let n = 0; n < cities.count; n++) {
    const scale = cities.scales[n % cities.scales.length];
    rows.set(`city${pad(n, 3)}`, {
      source: cities.source, path: `${cities.scope}/P${pad(n, 3)}/Fantasy/${scale}/Scenery/Città`,
      members: numbered(cities.parts, `C${pad(n, 3)}`),
      tags: { print_tech: 'unknown', category: 'scenery', theme: 'fantasy', scale }, group: '@cities',
    });
  }
  return rows;
}

// 'matches' declares the complete text-only set before scope and facet filtering.
// A '#member' selector still selects its model, but selects only that file in File view.
// Tags are annotations, not promises about the reference classifier. Unlisted values count zero.
function compile(rows) {
  const expand = (selector) => {
    const [id, member] = selector.split('#');
    const entries = id.startsWith('@') ? [...rows.values()].filter((p) => id === '@all' || p.group === id) : [rows.get(id)];
    assert(entries.length && entries.every(Boolean), `Unknown selector: ${selector}`);
    for (const p of entries) if (member) assert(files(p).includes(member), selector);
    return entries.map((pack) => ({ pack, member }));
  };
  const pick = (selectors, view, forNegative = false) => {
    const entries = new Map();
    for (const { pack, member } of selectors.flatMap(expand)) {
      if (view === 'models') {
        if (!pack.orphan && !(member && forNegative)) entries.set(key(pack), { pack, name: title(pack) });
      } else {
        for (const m of member ? [member] : files(pack)) {
          entries.set(fileKey(pack, m), { pack, name: filename(pack, m) });
        }
      }
    }
    return entries;
  };
  const tags = ({ pack }, facet) => [pack.tags[facet]].flat().filter(Boolean);
  return manifest.requests.flatMap((request) => request.texts.map((text, idx) => {
    const [folderSource, folderPath] = request.scope?.split(':') ?? [];
    const query = { text, sourceFilter: request.sourceFilter ?? 'all',
      sourceId: request.sourceId ?? null,
      folder: folderSource ? { source: folderSource, path: folderPath } : null,
      facets: request.facets ?? {}, limit: page.limit, offset: page.offset };
    const inScope = ({ pack }) => (!query.sourceId || query.sourceId === pack.source)
      && (query.sourceFilter === 'all' || query.sourceFilter === sources[pack.source])
      && (!folderSource || (pack.source === folderSource && pack.path.startsWith(`${folderPath}/`)));
    const passes = (entry, skip) => Object.entries(query.facets).every(([facet, values]) =>
      facet === skip || values.some((value) => tags(entry, facet).includes(value)));
    const tiers = (request.tiers ?? []).map((tier) => new Set(tier.flatMap(expand).map(({ pack }) => key(pack))));
    const rank = ({ pack }) => {
      const tier = tiers.findIndex((ids) => ids.has(key(pack)));
      return tier === -1 ? tiers.length : tier;
    };
    const expected = Object.fromEntries(['models', 'files'].map((view) => {
      const scoped = [...pick(request.matches, view)].filter(([, entry]) => inScope(entry));
      const ordered = scoped.filter(([, entry]) => passes(entry)).sort(([ak, a], [bk, b]) =>
        rank(a) - rank(b) || cmp(asciiFold(a.name), asciiFold(b.name)) || cmp(ak, bk));
      const facetCounts = Object.fromEntries(Object.entries(facets).map(([facet, options]) => {
        const counts = Object.fromEntries(options.map((slug) => [slug, 0]));
        for (const [, entry] of scoped) {
          if (passes(entry, facet)) for (const slug of tags(entry, facet)) counts[slug]++;
        }
        return [facet, counts];
      }));
      const negative = [...pick(request.negative ?? [], view, true).keys()];
      const positives = request.browse ? [] : ordered.map(([id]) => id);
      assert(negative.every((id) => !ordered.some(([found]) => found === id)), request.id);
      return [view, { positives, negative, facetCounts,
        ...(request.explicitAffinity ? { explicitAffinity: [...pick(request.explicitAffinity, view).keys()] } : {}),
      }];
    }));
    const totals = request.browse === 'source-roots'
      ? { totalModels: [...rows.values()].filter((p) => !p.orphan).length,
          totalFiles: [...rows.values()].reduce((sum, p) => sum + files(p).length, 0) }
      : { totalModels: expected.models.positives.length, totalFiles: expected.files.positives.length };
    return { id: `${request.id}/${idx + 1}`, query, expected, totals,
      order: 'evidence tier, ASCII NOCASE display name, id for ties (city models allocated in logical pack order)',
      tiers: tiers.map((tier) => [...tier]), walk: request.walk ?? false,
      ...(request.browse ? { subfolders: request.browse === 'source-roots' ? ['L:', 'R:'] :
        [...Array.from({ length: cities.count }, (_, n) => `L:Q06/P${pad(n, 3)}`), 'L:Q06/P996', 'L:Q06/P997'] } : {}),
    };
  }));
}

function stl(identity) {
  const hash = createHash('sha256').update(`${seed}:${identity}`).digest('hex');
  return Buffer.from(`solid ${hash}\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid ${hash}\n`);
}

// Small stored ZIP for local real archive inspection. UTF-8 names, fixed DOS date.
function zip(entries) {
  const local = [], central = [];
  let offset = 0, centralSize = 0;
  for (const [member, contents] of entries) {
    const name = Buffer.from(member);
    const header = Buffer.alloc(30);
    header.writeUInt32LE(0x04034b50, 0);
    header.writeUInt16LE(20, 4);
    header.writeUInt16LE(0x800, 6);
    header.writeUInt16LE(33, 12);
    header.writeUInt32LE(crc32(contents), 14);
    header.writeUInt32LE(contents.length, 18);
    header.writeUInt32LE(contents.length, 22);
    header.writeUInt16LE(name.length, 26);
    const descriptor = Buffer.alloc(46);
    descriptor.writeUInt32LE(0x02014b50, 0);
    descriptor.writeUInt16LE(20, 4);
    header.copy(descriptor, 6, 4);
    descriptor.writeUInt32LE(offset, 42);
    local.push(header, name, contents);
    central.push(descriptor, name);
    offset += header.length + name.length + contents.length;
    centralSize += descriptor.length + name.length;
  }
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(centralSize, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...local, ...central, end]);
}

export function generate(destination) {
  const parent = realpathSync(dirname(resolve(destination)));
  const output = join(parent, basename(destination));
  const repo = realpathSync(fileURLToPath(new URL('../../', import.meta.url)));
  const fromRepo = relative(repo, output);
  assert(isAbsolute(fromRepo) || fromRepo === '..' || fromRepo.startsWith('../') || fromRepo.startsWith('..\\'),
    'Use a new fixture directory outside the repository');
  const rows = corpus();
  const requests = compile(rows);
  const remote = [];
  const inventory = [];
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNoaGgAAAMEAYFL09IQAAAAAElFTkSuQmCC', 'base64');
  mkdirSync(output);
  mkdirSync(join(output, 'L'));
  for (const pack of rows.values()) {
    // City packs deliberately share content while keeping distinct file names and logical keys.
    const data = (m) => stl(pack.group === '@cities'
      ? `@cities#${m.slice(0, m.lastIndexOf(' '))}` : `${key(pack)}#${m}`);
    const entries = pack.members.map((m) => [m, pack.orphan ? png : data(m)]);
    const physical = isZip(pack) ? [['.', zip(entries)]] : entries;
    for (const [m, contents] of physical) {
      const path = m === '.' ? pack.path : `${pack.path}/${m}`;
      if (pack.source === 'R') {
        // Dropbox content_hash for a file with one 4 MiB block; no credentials or network.
        const sha256 = (bytes) => createHash('sha256').update(bytes).digest();
        remote.push({ path: `/Synthetic/${path}`, size: contents.length,
          hash: pack.noHash ? null : sha256(sha256(contents)).toString('hex') });
      } else {
        const target = join(output, 'L', path);
        mkdirSync(dirname(target), { recursive: true });
        writeFileSync(target, contents, { flag: 'wx' });
      }
    }
    inventory.push({ key: key(pack), source: pack.source, path: pack.path,
      orphan: pack.orphan ?? false, members: files(pack), placeholder: pack.placeholder ?? false,
      noHash: pack.noHash ?? false });
  }
  const overrides = manifest.overrides.map(([id, ...edit]) => [key(rows.get(id)), ...edit]);
  const renames = Object.fromEntries(Object.entries(manifest.renames).map(([id, rename]) => {
    const pack = rows.get(id);
    assert.equal(rename.from, pack.path);
    const logical = (path) => `${pack.source}:${path}`;
    return [logical(rename.from), { pack: logical(rename.to), members: Object.fromEntries(
      files(pack).map((m) => [fileKey(pack, m), `${logical(rename.to)}#${rename.members === 'unchanged' ? m : rename.members[m]}`]),
    ) }];
  }));
  const prepared = { seed, page, sources, inventory, remote, overrides, renames, requests };
  writeFileSync(join(output, 'plan.json'), `${JSON.stringify(prepared)}\n`, { flag: 'wx' });
  return { requests: requests.length, models: inventory.filter((p) => !p.orphan).length };
}

export function check() {
  const rows = corpus();
  assert.equal(new Set([...rows.values()].map(key)).size, rows.size);
  assert.equal([...rows.values()].filter((p) => p.group?.startsWith('@bg')).length, 10240);
  for (const pack of rows.values()) {
    assert(Object.hasOwn(sources, pack.source));
    assert(!pack.path.split('/').some((part) => part === '.' || part === '..' || !part));
    assert.equal(new Set(files(pack)).size, files(pack).length);
    for (const [facet, values] of Object.entries(pack.tags)) {
      for (const value of [values].flat()) assert(facets[facet].includes(value), value);
    }
  }
  const requests = compile(rows);
  assert(requests.length >= 20);
  assert.equal(new Set(requests.map(({ query }) => JSON.stringify(query))).size, requests.length);
  const sample = (id) => requests.find((q) => q.id === `${id}/1`);
  assert.deepEqual(sample('ranger-title').totals, { totalModels: 1, totalFiles: 2 });
  assert.deepEqual(sample('ranger-part').totals, { totalModels: 1, totalFiles: 1 });
  assert.equal(sample('ranger-title').expected.files.facetCounts.category.miniature, 2);
  const city = sample('city-pages');
  assert.deepEqual(city.totals, { totalModels: 196, totalFiles: 392 });
  assert.equal(city.expected.models.facetCounts.category.miniature, 1);
  assert.equal(city.expected.files.facetCounts.scale['75mm'], 2);
  assert.deepEqual(sample('orphan-literal').totals, { totalModels: 0, totalFiles: 1 });
  assert.equal(sample('orphan-literal').expected.files.facetCounts.creator.dragons_rest, 0);
  return `${requests.length} requests × 2 views`;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  assert.equal(process.argv.length, 3, 'Usage: node search-taxonomy-v2.mjs --check | <new out-of-repo directory>');
  console.log(check());
  if (process.argv[2] !== '--check') console.log(generate(process.argv[2]));
}
