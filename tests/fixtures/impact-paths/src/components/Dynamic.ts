export async function loadSearch() {
  const mod = await import('../features/search/index.ts');
  return mod;
}
