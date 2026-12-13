// Only fixed startup stages and numeric clocks may leave the synthetic browser.
const stagePattern = /^\[preview-boot\] (boot-start|catalog-read-start|catalog-read-settled|queue-read-start|queue-read-settled|default-selection-start|default-selection-settled|thread-read-start|thread-read-settled|thread-read-failed|inspector-read-start|inspector-read-settled|boot-complete) (\d{1,12}) (\d{1,12})$/;

/** Attach before navigation; never print arbitrary browser messages or error details. */
export function capturePreviewBoot(page, emit = console.log) {
  let stages = 0, errors = 0;
  const stop = () => {
    page.off('console', onConsole);
    page.off('pageerror', onPageError);
  };
  const errorSignal = kind => {
    if (errors < 4) { errors++; emit(`[preview-boot-error] ${kind}`); }
  };
  const onPageError = () => errorSignal('pageerror');
  const onConsole = message => {
    if (message.type() === 'error') { errorSignal('console-error'); return; }
    if (message.type() !== 'debug') return;
    const match = stagePattern.exec(message.text());
    if (!match) return;
    if (stages < 64) { stages++; emit(match[0]); }
    if (match[1] === 'boot-complete') stop();
  };
  page.on('console', onConsole);
  page.on('pageerror', onPageError);
  return stop;
}
