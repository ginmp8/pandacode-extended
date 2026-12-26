// Keep the production asset URL statically discoverable by Vite's build.
export function iconAssetUrl(file: string): string {
  return new URL(`../node_modules/material-icon-theme/icons/${file}`, import.meta.url).href;
}
