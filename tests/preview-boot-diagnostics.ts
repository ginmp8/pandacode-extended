import type { ConsoleMessage, Page, Request, Response } from '@playwright/test';

// Browser startup is a test precondition, not the duration budget of a user journey.
// Keep this bounded and leave Playwright's normal action and assertion limits intact.
export const PREVIEW_BOOT_TIMEOUT_MS = 15_000;
export const PREVIEW_FIXTURE_TIMEOUT_MS = 30_000;

/** Preserve the original boot assertion and expose bounded browser evidence only when it fails. */
export async function withPreviewBootDiagnostics(page: Page, boot: () => Promise<void>): Promise<void> {
  const events: string[] = [];
  const record = (kind: string, detail: string) => {
    if (events.length < 12) events.push(`${kind}: ${detail.replace(/https?:\/\/\S+/g, '[url]').slice(0, 300)}`);
  };
  const onPageError = (error: Error) => record('pageerror', `${error.name}: ${error.message}`);
  const onConsole = (message: ConsoleMessage) => { if (message.type() === 'error') record('console error', message.text()); };
  const onRequestFailed = (request: Request) => {
    const url = new URL(request.url());
    if (url.hostname === '127.0.0.1' && request.resourceType() === 'script') record('script request failed', `${url.pathname}: ${request.failure()?.errorText ?? 'unknown'}`);
  };
  const onResponse = (response: Response) => {
    const url = new URL(response.url());
    if (url.hostname === '127.0.0.1' && url.pathname === '/src/preview.ts') record('preview response', `${response.status()} ${response.headers()['content-type'] ?? 'unknown content type'}`);
  };
  page.on('pageerror', onPageError);
  page.on('console', onConsole);
  page.on('requestfailed', onRequestFailed);
  page.on('response', onResponse);
  try {
    await boot();
  } catch (error) {
    console.error('Preview boot diagnostics:', JSON.stringify(events));
    throw error;
  } finally {
    page.off('pageerror', onPageError);
    page.off('console', onConsole);
    page.off('requestfailed', onRequestFailed);
    page.off('response', onResponse);
  }
}
