import type { ProviderId } from './types';

export interface WorkerProfile {
  id: string;
  name: string;
  provider: ProviderId;
  model: string;
  reasoningEffort?: string | null;
}
/** What a council must reach: every reviewer at `target`, within `maxRounds` completed rounds (1-100), with `reviewers` seats (0 = the lead decides). */
export interface CouncilReviewGrant { tool: string; action: string; resourceArgument: string; resource: string; actionArgument?: string | null }
export interface CouncilPermissionSelection { authorizationId: string; grants: CouncilReviewGrant[] }
export type CouncilCriteriaSource = 'architect' | 'user' | 'hybrid';
export type CouncilExecutionStrategy = 'parallel' | 'escalated' | 'two_phase';
/** Frozen child plan only; native admission rejects it until task-owned child sessions exist. */
export interface CouncilNestedReviewer {
  botId: string; childReviewers: number; childTarget: number; childMaxRounds: number;
  /** Omission preserves AlwaysNested. OnTrigger requires native preliminary admission in S2. */
  escalationPolicy?: 'always_nested' | 'on_trigger';
}
export type CouncilCriterionNativeEvidence =
  | { kind: 'pinned_input_integrity'; skillId: string }
  | { kind: 'reviewed_file_sha256'; path: string; expectedSha256: string; skillId?: '' }
  | { kind: 'reviewed_file_text_contains'; path: string; expectedText: string; skillId?: '' }
  | { kind: 'reviewed_file_json_valid'; path: string; skillId?: '' }
  | { kind: 'reviewed_file_toml_valid'; path: string; skillId?: '' };
export interface CouncilCriterion { id: string; lens: string; description?: string; required: boolean; target: number; evidenceRequired?: boolean; nativeEvidence?: CouncilCriterionNativeEvidence }
export interface CouncilConfig {
  target: number;
  maxRounds: number;
  reviewers: number;
  /** Task-scoped persistent reviewer identities; absent means automatic native workers. */
  reviewerBotIds?: string[];
  /** Independent coordinating bots (one child native Council per root seat). Not executable yet. */
  nestedBotReviewers?: CouncilNestedReviewer[];
  /** Extra automatic root seats, opt-in only when direct bot seats are selected. */
  automaticReviewers?: number;
  /** Native task strategy; default parallel keeps M1/M2 behavior unchanged. */
  strategy?: CouncilExecutionStrategy;
  /** An explicit S2 escalation trigger requires a second fresh native review round. */
  forceEscalation?: boolean;
  /** Missing source/criteria preserves the original Council semantics. */
  criteriaSource?: CouncilCriteriaSource;
  criteria?: CouncilCriterion[];
  optionalSkillIds?: string[];
  requiredCheckSkillIds?: string[];
  reviewPermissions?: CouncilPermissionSelection | null;
  postAcceptanceIssue?: { authorizationId: string; repository: string } | null;
}
/** A worker's seat on the council: the round it reviews, what it looks at, and its score once given. */
export interface CouncilSeat { round: number; lens: string; score?: number | null; /** First launch; a round begins with its earliest seat. */ startedAt?: number }
/** `dispatch`: the latest round is open but no seat is live, so it waits on the lead; `asking`: the team rests for the user. */
export type CouncilState = 'waiting' | 'reviewing' | 'dispatch' | 'fixing' | 'passed' | 'limit' | 'asking' | 'accepted' | 'blocked';
/** Native's own reading of the council, which also sees edits the webview cannot (the lead's own). `stale`: the latest round passed, then the work changed. */
/** `accepted`: the user accepted this cycle's result (Council stays on). `notice`: a plain sentence for the user whenever `team.error`
 *  holds a Council refusal written for the lead (asking or paused), which is then never shown; null otherwise. */
export interface CouncilStatus { state: CouncilState; round: number; lowest: number | null; target: number; stale: boolean; notice?: string | null }

/** Informational terminal projection: not a transferable authorization or artifact digest receipt. */
export interface CouncilVerifiedCompletion {
  sessionId: string; cycleId: string; teamRevision: number; round: number; lowest: number;
}
/** Read-only native Council projection, never an approval token. */
export interface CouncilInspectionAttempt {
  workerId: string; round: number; lens: string;
  reviewerSource: 'automatic' | 'direct_bot';
  name: string; status: string; score: number | null; abandoned: boolean;
  provider: string; model: string; attempt: number;
  createdAt: number; startedAt: number; lastUpdatedAt: number;
  /** Native event timestamps in ms. Never infer provider-billed duration from these values. */
  queueWaitMs?: number | null; observedSpanMs?: number | null;
  tokenCount: number | null; costAmount: number | null;
  costCurrency: string | null; usageProvenance: 'unknown';
}
/** Native-attributed reviewer report claim, not independently verified evidence or a pass. */
export interface CouncilReportedFinding {
  schemaVersion: number; id: string; cycleId: string; round: number;
  workerId: string; reportMessageId: number; lens: string;
  severity: 'critical' | 'high' | 'medium' | 'low' | 'info';
  category: string; title: string; explanation: string;
  /** Unverified advice for display only; not a command or remediation receipt. */
  suggestedFix?: string;
  artifactRevision: string | null;
  verifiedEvidenceRefs: string[]; evidenceVerified: boolean; locationVerified: boolean;
}
/** Observed native queue and settled spans, cumulative across unique attempt IDs (not wall-clock or billing). */
export interface CouncilUsageTotals {
  uniqueAttempts: number; queueMeasuredAttempts: number; spanMeasuredAttempts: number;
  cumulativeQueueWaitMs: number | null; cumulativeObservedSpanMs: number | null;
  /** Settled reviewer wall-clock window, with overlapping reviewers counted once; not billing time. */
  settledReviewWindowMs?: number | null;
  tokenCount: number | null; costAmount: number | null; costCurrency: string | null;
  usageProvenance: 'unknown';
}
/** Root-only native usage; groups have disjoint attempt IDs and exclude child reservations. */
export interface CouncilUsageGroup {
  round: number; reviewerSource: 'automatic' | 'direct_bot' | 'nested_child'; usage: CouncilUsageTotals;
}
/** Native evidence derived from fresh independently admitted child leaves, not a root approval. */
export interface CouncilVerifiedChildReceipt {
  rootCycleId: string; childSessionId: string; botId: string;
  objectiveSha256: string; policySha256: string; childConfigSha256: string;
  lowestScore: number; leafWorkerIds: string[];
}
/** Native phase-two evidence from distinct child reviewers; still not an approval. */
export interface CouncilVerifiedChildChallengeReceipt {
  rootCycleId: string; childSessionId: string; botId: string;
  phaseOneReceiptSha256: string; phaseTwo: CouncilVerifiedChildReceipt;
}
/** Native composite parent identity, separate from the leaf receipts and root verdict. */
export interface CouncilAuthenticatedParentSeat {
  rootSessionId: string; rootCycleId: string; parentWorkerId: string;
  childSessionId: string; botId: string; objectiveSha256: string;
  policySha256: string; childReceiptSha256: string; lowestScore: number;
}
/** Read-only task-owned native reservation, never authorization to approve the root. */
export interface CouncilChildReservation {
  botId: string; childSessionId: string; rootCycleId: string;
  requiredLeafReviewers: number; status: string;
  /** Native authenticated first-wave S2 trigger signals; not a second-wave receipt. */
  automaticEscalationTriggers?: ('below_target' | 'high_severity_finding' | 'conflicting_verdict' |
    'required_criterion' | 'required_evidence')[];
  /** Native child-leaf lifecycle measurements; no reservation or fabricated billing. */
  observedLeafUsage?: CouncilUsageTotals | null;
  /** Actual native child leaves, scoped to this task; never additional root votes. */
  leafAttempts?: CouncilInspectionAttempt[];
  /** Claims scoped to native child leaf sessions; never independent evidence or root votes. */
  reportedFindings?: CouncilReportedFinding[];
  historicalReportedFindings?: CouncilReportedFinding[];
  /** Absent for unadmitted, incomplete, failed, or legacy child reviews. */
  verifiedChildReceipt?: CouncilVerifiedChildReceipt | null;
  /** Fresh child S2 native receipt; does not authorize a terminal parent vote. */
  verifiedEscalationReceipt?: CouncilVerifiedChildReceipt | null;
  /** Independently authenticated S3 phase-two receipt, not a terminal approval. */
  verifiedChallengeReceipt?: CouncilVerifiedChildChallengeReceipt | null;
  /** Native-authenticated composite seat; it is not another leaf or a terminal root approval. */
  authenticatedParentSeat?: CouncilAuthenticatedParentSeat | null;
}
/** Native subtotal of local log observations, not provider billing. */
export interface CouncilLocalLogTotals {
  admittedAttempts: number; observedAttempts: number; observedTokens: number | null;
  pricedAttempts: number; estimatedApiCostUsd: number | null;
  source: 'local_harness_log'; priceSource: 'bundled_litellm' | null;
}
export interface CouncilInspection {
  localLogUsage?: { root: CouncilLocalLogTotals; composed: CouncilLocalLogTotals;
    byRoundSource: { round: number; reviewerSource: string; usage: CouncilLocalLogTotals }[];
    children: { childSessionId: string; usage: CouncilLocalLogTotals }[] };
  /** Optional local session log observations; never provider receipts or billing. */
  localLogObservations?: { workerId: string; provider: 'claude' | 'codex'; tokenCount: number; source: 'local_harness_log';
    estimatedApiCostUsd?: number | null; priceSource?: 'bundled_litellm' | null }[];
  /** Native root task identity. Older builds may omit it; that disables verified-pass display. */
  sessionId?: string;
  mode: 'm1' | 'm2' | 'm3' | 'm4' | 'm5' | 'm6' | 'm7';
  /** Configured native policy, not proof that escalation or challenge work ran. */
  strategy?: CouncilExecutionStrategy; forceEscalation?: boolean; criteriaSource?: CouncilCriteriaSource;
  cycleStartedAt: number; teamRevision: number; status: CouncilStatus;
  verifiedPass: boolean; verifiedCompletion?: CouncilVerifiedCompletion | null;
  /** Current direct user exception only; not a native pass or authorization token. */
  directAcceptance?: { sessionId: string; cycleStartedAt: number; displayedRevision: number; actor: 'local_user'; reason: string };
  criteria: CouncilCriterion[];
  /** Host-observed root-only scored coverage. Never native evidence or root/child approval. */
  criterionObservations?: {
    id: string; round: number; rootScoredSeats: number; lowestRootScore: number | null;
    state: 'optional' | 'awaiting_review' | 'missing_root_score' | 'invalid_root_score' | 'below_target' |
      'native_evidence_unverified' | 'pinned_input_integrity_verified' | 'reviewed_file_sha256_verified' | 'reviewed_file_text_contains_verified' | 'reviewed_file_json_verified' | 'reviewed_file_toml_verified' | 'root_scores_observed';
  }[];
  attempts: CouncilInspectionAttempt[];
  /** Optional for older native builds / existing preview fixtures. */
  usage?: CouncilUsageTotals;
  /** Root and child native attempts, excluding reservations and composite seats; provider billing remains unknown. */
  composedUsage?: CouncilUsageTotals | null;
  /** Deduplicated retired same-cycle child leaves included in composed usage; absent on older builds. */
  retiredChildAttempts?: number | null;
  /** Absent in older builds; all groups together count each root worker ID at most once. */
  usageByRoundSource?: CouncilUsageGroup[];
  /** Root and actual child leaves grouped by round/source; no composite votes or inferred billing. */
  composedUsageByRoundSource?: CouncilUsageGroup[];
  reportedFindings?: CouncilReportedFinding[];
  /** Prior scored claims from this cycle, never verified fixes or native approval. */
  historicalReportedFindings?: CouncilReportedFinding[];
  /** Native current-cycle claim counts, never verified defects or approval. */
  findingTriage?: { reported: number; highPriorityClaims: number; unverifiedClaims: number };
  /** Absent on legacy builds; pending children cannot be presented as a passing quorum. */
  reservedChildren?: CouncilChildReservation[];
}
export interface TeamConfig {
  /** The task's own model leads and picks each worker's model (from `workers`, a roster of
   * installed models, or as the prompt asks). Configured teams name fixed worker profiles. */
  auto?: boolean;
  /** Named agent teams (Settings → Agent teams): the lead may only orchestrate `workers`. */
  rosterOnly?: boolean;
  /** The agent team's name, shown in the model picker and composer. */
  name?: string;
  workers: WorkerProfile[];
  /** Every model of every installed harness, up to 1000, round-robin across harnesses. `workers` stays the short
   * roster shown to the lead; Panda Router picks worker models from this wider list. */
  catalog?: WorkerProfile[];
  /** Zero means unlimited; positive values preserve a user-selected limit. */
  maxParallel: number;
  /** Ignored natively, like `maxAssignments` and `summaryLimit`; kept so old saves still parse. */
  maxRounds: number;
  maxAssignments: number;
  workspace: 'shared';
  summaryLimit: number;
  /** Extra instructions for the lead, added to the built-in team rules. Empty means the
   * built-in rules alone. */
  leadGuidance?: string | null;
  /** Independent reviewers score the work until they all reach the target. Off on each new thread. */
  council?: CouncilConfig | null;
}
export type ModelSelection = Pick<WorkerProfile, 'provider' | 'model' | 'reasoningEffort'>;
export interface TeamSetup { architect: ModelSelection; config: TeamConfig }
export interface TeamProfile { id: string; name: string; setup: TeamSetup; updatedAt: number }
export interface TeamLibrary {
  enabled: boolean;
  lastSetup: TeamSetup | null;
  activeProfileId: string | null;
  profiles: TeamProfile[];
  /** Lead guidance for every team that does not set its own (Settings → Agents). */
  leadGuidance?: string | null;
}
export interface WorkerCheckpoint {
  summary: string;
  nextSteps: string;
  blocker: string | null;
  updatedAt: number;
}
export interface TeamMessage {
  id: number;
  sender: string;
  recipient: string;
  message: string;
  createdAt: number;
}
export interface TeamMessagePage {
  messages: TeamMessage[];
  nextCursor: number;
  hasMore: boolean;
}
export interface TeamWorker extends WorkerProfile {
  sessionId: string;
  profileId: string;
  /** `parked`: its run ended while its sub-workers work; it resumes with their results. */
  status: 'queued' | 'running' | 'waiting' | 'parked' | 'completed' | 'failed' | 'stopped';
  /** The direct worker that dispatched this sub-worker. */
  parentWorker?: string;
  assignment: string;
  summary: string;
  error?: string | null;
  dependsOn: string[];
  files: string[];
  /** Advisory no-edit assignment; legacy workers reserve their declared edit scope. */
  readOnly?: boolean;
  attempt: number;
  abandoned?: boolean;
  checkpoint?: WorkerCheckpoint | null;
  council?: CouncilSeat | null;
  /** S1/S2 native authority, with a pinned persistent bot ID where selected. */
  reviewerBinding?: {
    reviewerBotId?: string | null;
    artifactRevision?: string;
    skillEvidence?: Record<string, { contentSha256: string; artifactRevision: string; invoked: boolean; checkExecuted: boolean; evidenceVerified: boolean; checkKind?: string | null }>;
    snapshot?: {
      skills?: {
        pins: { id: string; contentSha256: string; supplied: boolean; invoked: boolean; checkExecuted: boolean; evidenceVerified: boolean; requiredForAcceptance?: boolean; checkRequired?: boolean }[];
        skipped?: { id: string; reason: string }[];
      } | null;
    };
  } | null;
  /** When a writing run last started or ended; 0 or absent for one that never ran. */
  wroteAt?: number;
  createdAt: number;
  updatedAt: number;
}
export interface TeamSnapshot {
  sessionId: string;
  config: TeamConfig;
  /** Selected during an architect turn; becomes effective at the next turn. */
  pendingSetup?: TeamSetup | null;
  status: 'ready' | 'running' | 'waiting' | 'paused' | 'completed' | 'failed' | 'interrupted';
  round: number;
  revision: number;
  coordinationRevision?: number;
  reviewedCoordinationRevision?: number;
  workers: TeamWorker[];
  error?: string | null;
  summary?: string | null;
  /** The lead's failed turn, while its retry waits; `heldUntil` is the reset of a usage limit holding it. */
  leadFailure?: { error: string; heldUntil?: number | null } | null;
  /** When the user's latest objective began: reviewers created before it belong to an earlier cycle. */
  councilSince?: number;
  /** Native's reading, the only source of the council's state: the webview never derives it (a host that sends none reads as waiting). */
  councilStatus?: CouncilStatus | null;
  updatedAt: number;
}
/** The note on a team whose failed lead turn PandaCode is retrying. */
export const LEAD_RETRY = /^The lead's turn failed:/;
export const teamActive = (team?: TeamSnapshot | null): boolean => team?.status === 'running' || team?.status === 'waiting';
/** The reset a working team's retry is waiting for, while it is still ahead. A paused or stopped team retries nothing. */
export const teamHeldUntil = (team?: TeamSnapshot | null, now = Date.now()): number | null => {
  const until = team?.leadFailure?.heldUntil;
  return teamActive(team) && until && until > now ? until : null;
};

export type TeamEvent = TeamSnapshot | { sessionId: string; removed: true };
