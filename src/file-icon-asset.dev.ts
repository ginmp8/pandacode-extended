// Vite's development server can serve the actual package SVG directly.
// A computed path avoids eagerly importing every icon as a JS URL module.
export function iconAssetUrl(file: string): string {
  const path = '../node_modules/material-icon-theme/icons/' + file;
  return new URL(path, import.meta.url).href;
}
