// From `vitest/config`, not `vite`: the `test` block below is only valid under
// this one, and a config file outside `tsconfig`'s reach would never have said
// so.
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vitest/config';

/**
 * Where `marquee serve` listens. The dev server owns the page; the file bridge
 * and the watcher stay with the binary, because they are the same code the
 * shipped build talks to.
 */
const API = 'http://127.0.0.1:8787';

/**
 * §3.3 wants these set from day one, and the dev server has to agree with the
 * shipped one — a page that is cross-origin isolated in production and not in
 * development would differ in exactly the capability a future worker pool
 * depends on.
 */
const CROSS_ORIGIN_ISOLATION = {
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
};

export default defineConfig({
  plugins: [svelte()],
  /**
   * Under the test runner, resolve Svelte's browser entry.
   *
   * Without this the runner gets `index-server.js` — where `mount` throws and
   * effects are inert — no matter what environment the tests declare, and the
   * component layer silently becomes untestable. Scoped to the runner so the
   * shipped build resolves the way Vite intends.
   */
  resolve: process.env.VITEST ? { conditions: ['browser'] } : {},
  server: {
    headers: CROSS_ORIGIN_ISOLATION,
    proxy: {
      '/api': { target: API, changeOrigin: true },
      '/ws': { target: API, ws: true, changeOrigin: true },
    },
  },
  preview: { headers: CROSS_ORIGIN_ISOLATION },
  test: {
    /**
     * `scripts/` is included because the manifest walker is the densest logic
     * in the build, and a build script nobody can test is one that gets tested
     * by whatever it generates — which only ever proves the output is stable,
     * never that it is right.
     */
    include: ['src/**/*.test.ts', 'src/**/*.test.svelte.ts', 'scripts/**/*.test.mjs'],
    /**
     * A DOM, because `node` is not merely DOM-less here: under it the Svelte
     * plugin compiles for the server, where effects never run at all. A suite
     * that cannot execute an effect cannot cover the component layer, and says
     * nothing about it while staying green.
     */
    environment: 'happy-dom',
  },
});
