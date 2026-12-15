import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';
import ts from 'typescript';
import { commentLabel, pinPoint } from '../src/ui/design/geometry.ts';

const source = readFileSync(new URL('../src/ui/design/CommentRow.tsx', import.meta.url), 'utf8');
const { outputText } = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX } });
const jsx = (type: unknown, props: Record<string, unknown>) => ({ type, props });
const modules: Record<string, unknown> = {
  'react/jsx-runtime': { jsx, jsxs: jsx },
  'react-native': { StyleSheet: { create: (s: unknown) => s, hairlineWidth: 0.5 }, Text: 'Text', View: 'View' },
  '../ds/index.ts': { Button: 'Button', PressScale: 'PressScale', geometry: { rowHeightSubtitle: 58, innerRadius: 14, chipRadius: 7, hairline: 0.5 }, type: { body: {}, caption: {}, subhead: {} } },
  '../theme.ts': { useColors: () => ({ muted: 'muted', text: 'text', tintFill: 'tintFill', tint: 'tint', cardInner: 'cardInner', border: 'border' }) },
  './geometry.ts': { commentLabel },
};
interface Element { type: string; props: Record<string, unknown> & { children?: unknown } }
const children = (node: Element) => (Array.isArray(node.props.children) ? node.props.children : [node.props.children]);
function elements(node: unknown): Element[] {
  if (!node || typeof node !== 'object' || !('props' in node)) return [];
  const el = node as Element;
  return [el, ...children(el).flatMap(elements)];
}
const comment = { id: 'c', artboard: 'home.html', selector: 'body', bbox: { x: 100, y: 200, width: 0, height: 0 }, text: 'First line\nSecond line', status: 'open', createdAt: 0, number: 2 };
function render(overrides: Record<string, unknown> = {}) {
  return runInNewContext(`${outputText}\nexports.CommentRow(props)`, {
    exports: {}, props: { comment, subtitle: 'Page', selected: false, onPress: () => {}, ...overrides },
    require: (name: string) => { assert.ok(name in modules, name); return modules[name]; },
  }) as Element;
}

test('comment row wraps full text and keeps the status button outside the row pressable', () => {
  const tree = render({ status: { disabled: false, loading: false, onPress: () => {} } });
  const row = children(tree)[0] as Element;
  assert.equal(row.type, 'PressScale');
  assert.equal(row.props.accessibilityLabel, 'Comment 2: First line\nSecond line. Page');
  assert.equal(elements(row).some(el => el.type === 'Button'), false);
  assert.equal(elements(row).find(el => el.props.children === '2. First line\nSecond line')?.props.numberOfLines, undefined);
  assert.ok(elements(row).some(el => el.props.children === '2. First line\nSecond line'));
  assert.equal(elements(tree).find(el => el.type === 'Button')?.props.accessibilityLabel, 'Resolve comment 2');
});

test('resolved rows announce status and have no pin hint, even if passed pinned', () => {
  const tree = render({ comment: { ...comment, status: 'resolved' }, pinned: true, selected: true, status: { disabled: false, loading: false, onPress: () => {} } });
  const row = children(tree)[0] as Element;
  assert.equal(row.props.accessibilityLabel, 'Comment 2, resolved: First line\nSecond line. Page');
  assert.equal(row.props.accessibilityHint, undefined);
  assert.ok(elements(tree).some(el => el.props.children === 'Resolved'));
  assert.equal(elements(tree).find(el => el.type === 'Button')?.props.accessibilityLabel, 'Reopen comment 2');
  assert.equal((row.props.accessibilityState as { selected: boolean }).selected, true);
});

test('status accessibility action is available only with permission and while idle', () => {
  for (const status of [undefined, { disabled: true, loading: false }, { disabled: false, loading: true }, { disabled: false, loading: false }]) {
    let calls = 0;
    const row = children(render({ status: status && { ...status, onPress: () => { calls++; } } }))[0] as Element;
    const act = row.props.onAccessibilityAction as (event: { nativeEvent: { actionName: string } }) => void;
    act({ nativeEvent: { actionName: 'wrong' } });
    assert.equal(calls, 0);
    act({ nativeEvent: { actionName: 'toggleStatus' } });
    const allowed = !!status && !status.disabled && !status.loading;
    assert.equal(calls, allowed ? 1 : 0);
    assert.equal(Array.isArray(row.props.accessibilityActions), allowed);
  }
});

test('pin hint requires a visible open pin', () => {
  const size = { width: 1024, height: 2048, scale: 2 };
  assert.ok(pinPoint(comment.bbox, size, 256));
  assert.equal(pinPoint({ ...comment.bbox, y: 5000 }, size, 256), null);
  for (const pinned of [false, true]) {
    const row = children(render({ pinned }))[0] as Element;
    assert.equal(row.props.accessibilityHint, pinned ? 'Shows its pin on the preview' : undefined);
  }
});
