import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vite';
// Compile every module, including the shared pure modules under mobile/, with the desktop tsconfig's target (the only field Vite would read from it): Vite only skips the nearest tsconfig (mobile's extends Expo, absent from desktop installs) when tsconfigRaw is a string.
const { target } = JSON.parse(readFileSync(new URL('./tsconfig.json', import.meta.url), 'utf8')).compilerOptions;
const tsconfigRaw = JSON.stringify({ compilerOptions: { target } });
// ES-module workers: the diff highlighter worker (@pierre/diffs) imports Shiki chunks.
// In dev the installed SVGs are directly served; keep the production URL glob
// in the build so all packaged desktop assets remain statically discoverable.
export default defineConfig(({ command }) => ({
  resolve: { alias: command === 'serve' ? [{ find: /^\.\/file-icon-asset\.ts$/, replacement: fileURLToPath(new URL('./src/file-icon-asset.dev.ts', import.meta.url)) }] : [] },
  clearScreen: false, esbuild: { tsconfigRaw }, server: { port: 1420, strictPort: true, watch: { ignored: ['**/src-tauri/**'] } }, build: { target: 'es2022', assetsInlineLimit: 0, rollupOptions: { input: { main: 'index.html', 'agents-dock': 'agents-dock.html' } } }, worker: { format: 'es' } }));
