import { build } from 'esbuild';
await build({
  entryPoints: ['worker.ts'], outfile: 'dist/zeno-pi-worker.mjs',
  platform: 'node', target: 'node22', format: 'esm', bundle: true,
  banner: {js: 'import {createRequire} from "node:module"; const require=createRequire(import.meta.url);'},
  legalComments: 'eof', logLevel: 'info',
});
