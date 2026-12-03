import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

const fixtures = fileURLToPath(new URL('../../fixtures/sample-vault', import.meta.url));

export default defineConfig({
  // Relative asset URLs so the bundle works from any GitHub Pages subpath.
  base: './',
  plugins: [react()],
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
