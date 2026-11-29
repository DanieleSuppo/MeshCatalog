import { createServer } from 'vite';

export function createSsrTestServer(plugins = []) {
  // These suites only load SSR modules. Skip the client config and its dependency optimizer,
  // which otherwise starts work against a shared cache in each parallel Node test process.
  return createServer({
    configFile: false,
    appType: 'custom',
    server: { middlewareMode: true, ws: false, watch: null },
    optimizeDeps: { noDiscovery: true },
    plugins,
  });
}
