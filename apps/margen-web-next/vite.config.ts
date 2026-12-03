import { fileURLToPath } from 'node:url';
import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';
import { BOOT_DATA, bootPreferences } from './src/theme.ts';

const fixtures = fileURLToPath(new URL('../../fixtures/sample-vault', import.meta.url));

// Applies the stored preferences before the first paint. The script is `bootPreferences` from
// src/theme.ts, the same function the Settings panel calls, so validation lives in one place. It
// runs before the stylesheet and the app bundle.
function preferencesBoot(): Plugin {
  const data = JSON.stringify(BOOT_DATA).replace(/</g, '\\u003c');
  return {
    name: 'margen-preferences-boot',
    transformIndexHtml: () => [
      { tag: 'script', children: `(${bootPreferences.toString()})(${data});`, injectTo: 'head-prepend' },
    ],
  };
}

export default defineConfig({
  // Relative asset URLs so the bundle works from any GitHub Pages subpath.
  base: './',
  plugins: [preferencesBoot(), react()],
  // The index worker imports the vault's note chunks, so it needs module output to split them.
  worker: {
    format: 'es',
    rollupOptions: {
      output: { chunkFileNames: (chunk) => `assets/${chunk.name.replace(/[^\w-]+/g, '-')}-[hash].js` },
    },
  },
  server: { fs: { allow: ['.', fixtures] } },
  build: {
    target: 'es2022',
    // Keep vault images out of the startup bundle; they load when a note embeds them.
    assetsInlineLimit: 0,
    rollupOptions: {
      // Note chunks are named after vault files; keep URLs free of spaces and `&`.
      output: { chunkFileNames: (chunk) => `assets/${chunk.name.replace(/[^\w-]+/g, '-')}-[hash].js` },
    },
  },
});
