// Use catalog.html?layout with Vite in a real browser. Only the IPC boundary is synthetic.
import { catalogFixture } from './catalog.mjs';
import rules from '../../src-tauri/crates/meshcatalog-core/src/taxonomy/rules_v1.json';

const vocabulary = Object.entries(rules.facets).flatMap(([facet, tags]) => tags.map(({ slug, labelIt, labelEn }) => ({ facet, slug, labelIt, labelEn })))
  .map((tag, index) => ({ ...tag, id: index + 1 }));
const tags = vocabulary.filter(tag => ['resin', 'presupported', 'terrain_28mm'].includes(tag.slug))
  .map(tag => ({ ...tag, confidence: 0.9, origin: 'auto', motivationIt: 'Dedotto dal nome' }));
const title = 'Cittadella del quadrante astronomico • Collezione delle costellazioni settentrionali';
const hero = { id: 1, origin: 'creator_image', frameCount: 1, width: 256, height: 256 };
const base = catalogFixture('get_folder_tree')[0];
let children = [];
for (let i = 17; i >= 0; i--) {
  children = [{ ...base, id: base.id + i, parentId: i ? base.id + i - 1 : null, name: `${title} ${i}`, children }];
}
const tree = children;
const folder = { ...tree[0], recursiveModelCount: 50010, recursiveFileCount: 200000, nestedFolderCount: 10000,
  originKind: 'cloud', hasCloudPlaceholder: true, resinModelCount: 40010, fdmModelCount: 10000,
  heroThumbnail: hero, mosaicThumbnails: [2, 3, 4].map(id => ({ ...hero, id })),
  scrubItems: [{ displayTitle: title, modelId: 20, thumbnail: hero }] };

export function layoutFixture(cmd, args) {
  if (cmd === 'get_folder_tree') return tree;
  if (cmd === 'list_taxonomy_tags') return vocabulary;
  if (cmd !== 'search_catalog') return catalogFixture(cmd, args);
  const hasFacets = Object.values(args.query.facets).some(values => values.length);
  const page = catalogFixture(cmd, { query: { ...args.query, text: hasFacets ? title : args.query.text } });
  const items = hasFacets && args.query.viewMode === 'files' ? page.items.filter(file => file.modelId !== null) : page.items;
  return { ...page, subfolders: page.subfolders.map(node => ({ ...folder, id: node.id })),
    totalFiles: hasFacets && args.query.viewMode === 'files' ? items.length : page.totalFiles,
    facetCounts: Object.fromEntries(Object.keys(rules.facets).map(facet => [facet,
      vocabulary.filter(tag => tag.facet === facet).map(tag => ({ ...tag, count: 50010 }))])),
    items: items.map(item => 'containerKind' in item
      ? { ...item, tags, displayTitle: `${title} ${item.id}`, relativePath: `${title}/${item.rawName}`, fileCount: 200000,
        totalBytes: 700 * 1024 ** 3, heroThumbnail: hero, hasCloudPlaceholder: true }
      : { ...item, filename: `${title}.${item.ext}`, thumbnail: hero, storageState: 'cloud_placeholder' }),
  };
}
