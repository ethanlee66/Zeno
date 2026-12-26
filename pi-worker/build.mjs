import fs from 'node:fs';
import { build } from 'esbuild';

fs.rmSync('dist', { recursive: true, force: true });
await build({
  entryPoints: { 'zeno-pi-worker': 'worker.ts' },
  outdir: 'dist',
  outExtension: { '.js': '.mjs' },
  chunkNames: 'chunks/[name]-[hash]',
  splitting: true,
  minify: true,
  platform: 'node', target: 'node22', format: 'esm', bundle: true,
  banner: {js: 'import {createRequire} from "node:module"; const require=createRequire(import.meta.url);'},
  legalComments: 'eof', logLevel: 'info',
});
