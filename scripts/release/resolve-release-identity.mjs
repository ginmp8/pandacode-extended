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
  const sha = /^[a-f0-9]{40}$/;
  if (!candidate || !history || candidate.status !== 'unverified'
      || !sha.test(candidate.source_commit ?? '') || !sha.test(candidate.release_sha ?? '')
      || !sha.test(candidate.tree_sha ?? '') || candidate.release_sha !== history.release_sha
      || candidate.tree_sha !== history.tree_sha || version(candidate.version) !== version(history.version)
      || version(candidate.version) === version(source.version)) {
    throw new Error('Invalid reconciliation candidate provenance.');
  }
  return candidate;
}

export function resolveReleaseIdentity({ appVersion, refType, refName, hasNotes, sourceHistoryVersion, source, publishRequested = false }) {
  const app = version(appVersion);
  const candidate = reconciliationCandidate(source);
  if (candidate) {
    if (!isReconciliationBranch(refType, refName) || publishRequested !== false) {
      throw new Error('Unverified reconciliation candidates may only build artifacts on a reconciliation branch; publishing and tags are forbidden.');
    }
    if (app !== candidate.version || app !== version(sourceHistoryVersion)) {
      throw new Error(`Application version ${app} does not match reconciliation candidate ${candidate.version}.`);
    }
    const notes = 'docs/extended/reconciliation-candidate.md';
    if (!hasNotes(notes)) throw new Error('Reconciliation candidate notes are missing or empty.');
    return {
      version: app,
      release_version: app,
      release_notes: notes,
      release_tag: `v${app}`,
      release_title: `PandaCode ${app} (unverified reconciliation candidate)`,
      reconciliation_candidate: 'true',
      artifact_label: `${app}-reconciliation-candidate`,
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
