// Keep upstream application/build identity separate from Extended distribution tags.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { version } from './common.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));

const isReconciliationBranch = (refType, refName) => refType === 'branch' && typeof refName === 'string' && refName.startsWith('reconcile/');

// A buildable integration candidate is not a verified upstream baseline.
export function reconciliationCandidate(source) {
  if (!source || !Object.hasOwn(source, 'reconciliation_candidate')) return undefined;
  const candidate = source.reconciliation_candidate;
  const history = source.release_history;
  // Older registries use history as the anchor only while it describes the same release.
  const pinned = Object.hasOwn(source, 'reconciliation_candidate_source');
  const pin = pinned ? source.reconciliation_candidate_source : history;
  const isRecord = value => value !== null && typeof value === 'object' && !Array.isArray(value);
  const isSha = value => typeof value === 'string' && /^[a-f0-9]{40}$/.test(value);
  const isRelease = value => isRecord(value) && typeof value.version === 'string'
    && isSha(value.release_sha) && isSha(value.tree_sha);
  const sameRelease = (a, b) => a.version === b.version
    && a.release_sha === b.release_sha && a.tree_sha === b.tree_sha;
  const invalid = () => new Error('Invalid reconciliation candidate provenance.');
  if (!isRelease(candidate) || !isRelease(history) || !isRelease(pin)
      || candidate.status !== 'unverified' || !isSha(candidate.source_commit)
      || !sameRelease(candidate, pin)) throw invalid();

  const historyOrder = compareStableVersions(history.version, candidate.version);
  if (historyOrder < 0 || compareStableVersions(candidate.version, source.version) <= 0
      || (historyOrder === 0 && !sameRelease(candidate, history))) throw invalid();
  if (pinned && (!isSha(pin.source_commit) || pin.source_commit !== candidate.source_commit
      || !isSha(pin.release_note_sha) || !isRecord(history.release_notes)
      || !Object.hasOwn(history.release_notes, pin.version)
      || history.release_notes[pin.version] !== pin.release_note_sha)) throw invalid();
  return candidate;
}

function compareStableVersions(a, b) {
  const [ma, na, pa] = version(a).split('.').map(Number);
  const [mb, nb, pb] = version(b).split('.').map(Number);
  return ma - mb || na - nb || pa - pb;
}

export function resolveReleaseIdentity({ appVersion, refType, refName, hasNotes, sourceHistoryVersion, source, publishRequested = false }) {
  const app = version(appVersion);
  const candidate = reconciliationCandidate(source);
  if (candidate) {
    if (!isReconciliationBranch(refType, refName) || publishRequested !== false) {
      throw new Error('Unverified reconciliation candidates may only build artifacts on a reconciliation branch; publishing and tags are forbidden.');
    }
    if (app !== candidate.version) {
      throw new Error(`Application version ${app} does not match reconciliation candidate ${candidate.version}.`);
    }
    const history = version(sourceHistoryVersion);
    if (history !== source.release_history.version) {
      throw new Error('Workflow history ' + history + ' does not match reconciliation candidate history pin ' + source.release_history.version + '.');
    }
    const notes = 'docs/extended/reconciliation-candidate.md';
    if (!hasNotes(notes)) throw new Error('Reconciliation candidate notes are missing or empty.');
    return {
      version: app,
      release_version: app,
      release_notes: notes,
      release_tag: `v${app}`,
      release_title: `PandaCode ${app}`,
      reconciliation_candidate: 'true',
    };
  }
  if (isReconciliationBranch(refType, refName)) {
    const history = version(sourceHistoryVersion);
    if (app !== history) throw new Error(`Application version ${app} does not match imported upstream history ${history}; finish source reconciliation before building artifacts.`);
  }
  const releaseTag = refType === 'tag' ? refName : `v${app}`;
  if (typeof releaseTag !== 'string' || !releaseTag.startsWith('v')) throw new Error('Release tag must be vX.Y.Z.');
  const release = version(releaseTag.slice(1));
  const extendedNotes = `releases/extended/${release}.md`;
  const extended = refType === 'tag' && (release !== app || hasNotes(extendedNotes));
  const notes = extended ? extendedNotes : `releases/${release}.md`;
  if (!hasNotes(notes)) throw new Error(`Release notes ${notes} are missing or empty.`);
  return {
    version: app,
    release_version: release,
    release_notes: notes,
    release_tag: releaseTag,
    release_title: `${extended ? 'PandaCode Extended' : 'PandaCode'} ${release}`,
  };
}

function main() {
  const appVersion = JSON.parse(readFileSync(resolve(root, 'src-tauri/tauri.conf.json'), 'utf8')).version;
  const refType = process.env.GITHUB_REF_TYPE, refName = process.env.GITHUB_REF_NAME;
  const source = JSON.parse(readFileSync(resolve(root, 'docs/extended/upstream/source-baseline.json'), 'utf8'));
  const sourceHistoryVersion = source.release_history === undefined ? source.version : source.release_history?.version;
  const identity = resolveReleaseIdentity({
    appVersion, refType, refName, sourceHistoryVersion, source,
    publishRequested: process.env.RELEASE_PUBLISH_REQUESTED === 'true',
    hasNotes: path => {
      try { return Boolean(readFileSync(resolve(root, path), 'utf8').trim()); }
      catch (error) { if (error.code === 'ENOENT') return false; throw error; }
    },
  });
  for (const [key, value] of Object.entries(identity)) console.log(`${key}=${value}`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { main(); } catch (error) { console.error(`::error::${error.message}`); process.exitCode = 1; }
}
