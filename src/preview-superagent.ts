/** Deterministic preview-only SuperAgent adapter. No real harness or external writes. */
import { previewCapabilityVisibility } from './preview-bots';
import {
  REDACTED_TIMELINE_ROOT, REDACTED_TIMELINE_VERSION,
  normalizeRawTimelineJson, validateRedactedTimeline,
  type RedactedTimeline, type TimelineEvent,
} from './superagent-timeline';
type Bot = { id:string; name:string; paused:boolean; projectId:string;
  provider?:string; model?:string; mode?:string; skills?:string[]; reasoningEffort?:string };
type Config = { id:string; name:string; coordinatorBotId:string; workerBotId:string;
  workerBotIds:string[]; reviewerBotIds:string[]; teamVersion:number;
  projectId:string; enabled:boolean; policyRevision:number; councilRequired?:boolean };
type StrategyPolicy = {
  priority:string; attemptTimeoutMs:number; tokenCeiling?:number;
  estimatedCostCeilingMinor?:number; subagentDelegationEnabled:boolean;
};
type Strategy = {settings:StrategyPolicy;maxConcurrentTasks:number;maxAttemptsPerAssignment:number;executionMode:'off'|'approval'|'full'};
const defaultStrategy = ():Strategy => ({
  settings:{priority:'balanced',attemptTimeoutMs:1_800_000,
    subagentDelegationEnabled:false},
  maxConcurrentTasks:1,maxAttemptsPerAssignment:2,executionMode:'off',
});
type Ticket = { id:string; orchestrationId:string; objective:string;
  state:string; revision:number; evidence:null };
type TeamSnapshot = {
  snapshotVersion:number; provenance:string; orchestrationId:string; teamVersion:number;
  name:string; projectId:string; coordinatorBotId:string; workerBotIds:string[];
  reviewerBotIds:string[];
  policy:{policyRevision:number;autonomy:string;maxConcurrentTasks:number;
    maxAttemptsPerAssignment:number;councilEnabled:boolean;strategy:StrategyPolicy};
  roles:Array<{role:string;ordinal:number;botId:string;effectiveConfig:null;effectiveConfigSha256:null}>;
};
type Activity = { id:number; kind:string; detail:string; at:number };
type Assignment = { id:string; botId:string; sessionId:string; attempt:number; state:string; createdAt:number; updatedAt:number };
const activity = new Map<string,Activity[]>(), assignments = new Map<string,Assignment[]>();
const PREVIEW_OBSERVE_EVENT_KINDS = [
  'issues.opened','issues.edited','issue_comment.created','pull_request.opened',
  'pull_request_review.submitted','check_run.completed',
] as const;
const threadLinks = new Map<string,Array<{sourceId:string;ticketId:string;repository:string;subjectKey:string;
  actorFilter:string;eventKind:string;mode:'off'|'observe';createdAt:number}>>();
const configs = new Map<string,Config>(), tickets = new Map<string,Ticket[]>();
const teamSnapshots = new Map<string,TeamSnapshot>();
const teamStrategies = new Map<string,Strategy>();
const strategyFor = (id:string):Strategy => teamStrategies.get(id) ?? defaultStrategy();
const get = (id:string):Config => { const c=configs.get(id); if(!c)throw Error('Orchestration not found.'); return c; };
export async function invokeSuperagent<T>(
  command:string,args:Record<string,any>,listBots:()=>Promise<Bot[]>,
):Promise<T> {
  // Pure listing must not race the preview's first bots_list seed. Only
  // commands that actually resolve portable bot identities may load bots.
  const needsBots=['superagent_create','superagent_duplicate','superagent_update',
    'superagent_manifest_export','superagent_manifest_preview','superagent_manifest_import',
    'superagent_capability_candidates'].includes(command);
  const bots=needsBots?await listBots():[];
  const find=(id:string)=>{ const b=bots.find(b=>b.id===id); if(!b)throw Error('Bot no longer exists.'); return b; };
  const configName=(name:string)=>[...configs.values()].find(c=>c.name.toLowerCase()===name.toLowerCase());
  const resolveRoles=(input:any)=>{
    if(!input||typeof input!=='object')throw Error('Invalid Team input.');
    const workerBotIds=Array.isArray(input.workerBotIds)?input.workerBotIds:[input.workerBotId];
    const reviewerBotIds=Array.isArray(input.reviewerBotIds)?input.reviewerBotIds:[];
    if(workerBotIds.length<1||workerBotIds.length>16||reviewerBotIds.length>8||
      workerBotIds.some((id:unknown)=>typeof id!=='string'||!id)||
      reviewerBotIds.some((id:unknown)=>typeof id!=='string'||!id)||
      workerBotIds[0]!==input.workerBotId)
      throw Error('A Team needs one coordinator, 1–16 workers and at most 8 reviewers, with workerBotId matching the first worker.');
    const coordinator=find(input.coordinatorBotId);
    const workers=(workerBotIds as string[]).map(find);
    const reviewers=(reviewerBotIds as string[]).map(find);
    const ids=[coordinator.id,...workers.map(bot=>bot.id),...reviewers.map(bot=>bot.id)];
    if(new Set(ids).size!==ids.length)throw Error('A bot can have only one role in a Team.');
    // Match native Team admission: each existing bot retains its own project;
    // only executor Workers must share the scoped checkout. Independent
    // coordinator and read-only reviewer bots may own different projects.
    if(workers.some(bot=>bot.projectId!==workers[0].projectId))
      throw Error('Executor Workers must share one project scope.');
    if(input.councilRequired && reviewerBotIds.length < 2)
      throw Error('Council-required Teams need two independent reviewers.');
    return {coordinator,workers,reviewers,workerBotIds:[...workerBotIds] as string[],
      reviewerBotIds:[...reviewerBotIds] as string[]};
  };
  const makeTeamSnapshot=(config:Config):TeamSnapshot=>({
    snapshotVersion:1,provenance:'native',orchestrationId:config.id,teamVersion:config.teamVersion,
    name:config.name,projectId:config.projectId,coordinatorBotId:config.coordinatorBotId,
    workerBotIds:[...config.workerBotIds],reviewerBotIds:[...config.reviewerBotIds],
    policy:{policyRevision:config.policyRevision,autonomy:strategyFor(config.id).executionMode,
      maxConcurrentTasks:strategyFor(config.id).maxConcurrentTasks,
      maxAttemptsPerAssignment:strategyFor(config.id).maxAttemptsPerAssignment,
      councilEnabled:config.councilRequired===true,strategy:strategyFor(config.id).settings},
    roles:[
      {role:'coordinator',ordinal:0,botId:config.coordinatorBotId,effectiveConfig:null,effectiveConfigSha256:null},
      ...config.workerBotIds.map((botId,ordinal)=>({role:'worker',ordinal,botId,
        effectiveConfig:null as null,effectiveConfigSha256:null as null})),
      ...config.reviewerBotIds.map((botId,ordinal)=>({role:'reviewer',ordinal,botId,
        effectiveConfig:null as null,effectiveConfigSha256:null as null})),
    ],
  });
  let value:unknown;
  switch(command){
    case 'superagent_list': value=[...configs.values()].map(config=>({
      ...config,
      ticketCount:(tickets.get(config.id)||[]).length,
      runningCount:(tickets.get(config.id)||[]).filter(ticket=>ticket.state==='running').length,
      blockedCount:(tickets.get(config.id)||[]).filter(ticket=>ticket.state==='blocked').length,
      lastActivityAt:Date.now(),
    }));break;
    case 'superagent_roster':{
      const c=get(args.orchestrationId);
      value={orchestrationId:c.id,policyRevision:c.policyRevision,
        coordinatorBotId:c.coordinatorBotId,workerBotIds:[...c.workerBotIds],
        reviewerBotIds:[...c.reviewerBotIds],councilRequired:!!c.councilRequired,
        executionReady:c.workerBotIds.length===1 && c.reviewerBotIds.length===0};
      break;
    }
    case 'superagent_capability_candidates': {
      const c = get(args.orchestrationId);
      const objective = String(args.objective ?? '').trim();
      if (!objective || objective.length > 2000 || /[\x00-\x1f\x7f]/.test(objective))
        throw Error('Provide a one-line objective of at most 2000 characters.');
      const words = new Set(objective.toLowerCase().split(/[^a-z0-9]+/).filter(word => word.length >= 3));
      let excludedByPrivacyPreference = 0;
      const candidates = bots.filter(bot => bot.id !== c.coordinatorBotId).flatMap(bot => {
        if (previewCapabilityVisibility(bot.id) === 'owner_only') {
          excludedByPrivacyPreference++;
          return [];
        }
        const matchedTerms = [...new Set(
          [String((bot as Bot & {role?:string}).role ?? ''), ...(bot.skills ?? [])]
            .flatMap(text => text.toLowerCase().split(/[^a-z0-9]+/))
            .filter(word => words.has(word)),
        )];
        return [{
          botId:bot.id, name:bot.name, suggestedRole:'worker' as const,
          alreadyAssigned:c.workerBotIds.includes(bot.id) || c.reviewerBotIds.includes(bot.id),
          declaredMatchScore:matchedTerms.length * 2,
          matchedTerms, evidenceSources:matchedTerms.length ? ['user_declared_role','assigned_skill_reference'] : [],
          status:bot.paused ? 'unavailable' : matchedTerms.length ? 'declared_match' : 'no_matching_declaration',
          projectScope:{projectId:bot.projectId,status:'project_reference_only'},
          permissionMode:{value:bot.mode ?? 'ask',status:'not_an_execution_grant'},
          availability:{status:bot.paused?'unavailable':'not_paused_runtime_unknown',paused:bot.paused},
          executionEligibility:'not_verified', sourceConfidence:'declarations_only',
        }];
      }).sort((a,b) => b.declaredMatchScore-a.declaredMatchScore || a.name.localeCompare(b.name));
      value = {orchestrationId:c.id,policyRevision:c.policyRevision,observedAt:Date.now(),
        candidates:candidates.slice(0,30),excludedByPrivacyPreference,truncated:candidates.length>30,
        selectionApplied:false,authorizationGranted:false,
        disclaimer:'Current declared configuration only; native Team admission is required.'};
      break;
    }
    case 'superagent_strategy_get':
    case 'superagent_strategy_update': {
      const config = get(args.orchestrationId);
      let saved = strategyFor(config.id);
      if(command==='superagent_strategy_update'){
        const request=args.input;
        if(config.enabled || config.policyRevision!==args.expectedRevision ||
           (tickets.get(config.id)||[]).some(ticket=>!['completed','failed','stopped','interrupted','inconclusive'].includes(ticket.state)))
          throw Error('Settle Tickets and disable this Team before changing strategy.');
        const validPriority=['balanced','cost','latency','throughput','quality'].includes(request?.priority);
        const mode = request?.executionMode ?? saved.executionMode;
        if(!['off','approval','full'].includes(mode) ||
           (request?.executionMode !== undefined && !['approval','full'].includes(request.executionMode)))
          throw Error('Execution mode must be approval or full.');
        if(mode === 'approval' && config.councilRequired)
          throw Error('With Approval requires human acceptance; disable automatic Council finalization.');
        if(!validPriority || !Number.isInteger(request.maxConcurrentTasks) ||
           request.maxConcurrentTasks<1 || request.maxConcurrentTasks>8 ||
           !Number.isInteger(request.maxAttemptsPerAssignment) ||
           request.maxAttemptsPerAssignment<1 || request.maxAttemptsPerAssignment>8 ||
           !Number.isInteger(request.attemptTimeoutMs) ||
           request.attemptTimeoutMs<60_000 || request.attemptTimeoutMs>1_800_000 ||
           [request.tokenCeiling,request.estimatedCostCeilingMinor]
            .some(value=>value!==undefined && (!Number.isSafeInteger(value)||value<=0)))
          throw Error('Invalid bounded Team strategy.');
        const next:Strategy={
          settings:{priority:request.priority,attemptTimeoutMs:request.attemptTimeoutMs,
            tokenCeiling:request.tokenCeiling,
            estimatedCostCeilingMinor:request.estimatedCostCeilingMinor,
            subagentDelegationEnabled:request.subagentDelegationEnabled===true},
          maxConcurrentTasks:request.maxConcurrentTasks,
          maxAttemptsPerAssignment:request.maxAttemptsPerAssignment,
          executionMode:mode,
        };
        if(JSON.stringify(saved)!==JSON.stringify(next)){
          saved=next;teamStrategies.set(config.id,saved);
          config.policyRevision++;config.teamVersion++;
        }
      }
      const enableBlockers = [
        ...(saved.maxConcurrentTasks!==1
          ? ['Parallel writes over one leased checkout are not supported; the current native scheduler serializes conflicting workers.'] : []),
        ...(saved.settings.tokenCeiling!==undefined
          ? ['A native provider token meter is not available for a hard token ceiling.'] : []),
        ...(saved.settings.estimatedCostCeilingMinor!==undefined
          ? ['A verified price/usage meter is not available for a hard monetary ceiling.'] : []),
        ...(saved.settings.subagentDelegationEnabled
          ? ['The Team strategy alone cannot authorize descendant execution; a separate exact native delegation policy is required.'] : []),
      ];
      value={orchestrationId:config.id,policyRevision:config.policyRevision,
        teamVersion:config.teamVersion,settings:{...saved.settings},
        executionMode:saved.executionMode,
        maxConcurrentTasks:saved.maxConcurrentTasks,
        maxAttemptsPerAssignment:saved.maxAttemptsPerAssignment,
        executableParallelWorkers:1,tokenMeteringAvailable:false,
        pricedCostMeteringAvailable:false,nestedChildAdmissionAvailable:true,enableBlockers};
      break;
    }
    case 'superagent_tickets':value=tickets.get(args.orchestrationId)||[];break;
    case 'superagent_observed_child_tree':{
      const ticket=[...tickets.values()].flat().find(t=>t.id===args.ticketId);
      if(!ticket)throw Error('Ticket not found.');
      const team=get(ticket.orchestrationId);
      value={ticketId:ticket.id,teamVersion:team.teamVersion,
        configuredWorkers:team.workerBotIds.length,councilReviewers:team.reviewerBotIds.length,
        observedChildren:0,reportedRunning:0,reportedWaiting:0,reportedNested:0,
        hasUnresolvedLineage:false,truncated:false,canSpawnNativeChildren:false,
        providerStatusIsNotVerification:true,nodes:[]};
      break;
    }
    case 'superagent_delivery_inspect':{
      const ticket=[...tickets.values()].flat().find(t=>t.id===args.ticketId);
      if(!ticket)throw Error('Ticket not found.');
      const state=ticket.state;
      value={
        ticketId:ticket.id,ticketRevision:ticket.revision,ticketState:state,
        deliveryState:state==='completed'?'native_complete_delivery_unverified':
          ['blocked','failed','stopped','interrupted','inconclusive'].includes(state)?'blocked':
          ['waiting_approval','waiting_review'].includes(state)?'awaiting_native_review':'in_progress',
        totalWorkItems:0,verifiedWorkItems:0,unresolvedExternalEffects:0,
        repositoryHeadSha:null,worktreeStatusSha256:null,worktreeDiffSha256:null,
        observedStatusEntries:null,checkoutObservation:'preview_only_no_native_git',
        sourceAttribution:'not_attributed_to_ticket',
        testExecutionVerified:false,ciResultVerified:false,
        externalDeliveryVerified:false,checkedAt:Date.now(),readOnly:true,
      };break;
    }
    case 'superagent_member_history':{
      const c=get(args.orchestrationId);
      if (![c.coordinatorBotId,...c.workerBotIds,...c.reviewerBotIds].includes(args.botId))
        throw Error('Bot is not a configured Team member.');
      value=(tickets.get(c.id)||[]).flatMap(t=>(assignments.get(t.id)||[])
        .filter(a=>a.botId===args.botId).map(a=>({...a,ticketId:t.id,orchestrationId:c.id,archived:false})))
        .filter(a=>args.beforeCreatedAt==null || a.createdAt<args.beforeCreatedAt ||
          (a.createdAt===args.beforeCreatedAt && a.id<args.beforeId))
        .sort((a,b)=>b.createdAt-a.createdAt || (a.id<b.id?1:-1)).slice(0,args.limit??20);
      break;
    }
    case 'superagent_snapshot':
    case 'superagent_mandate':
    case 'superagent_assignments':
    case 'superagent_activity':{
      const t=[...tickets.values()].flat().find(item=>item.id===args.ticketId);
      if(!t)throw Error('Ticket not found.');
      const cfg=get(t.orchestrationId);
      const mandate={ticketId:t.id,actor:'local-user',authorizationId:'preview-only-'+t.id,
        policyRevision:cfg.policyRevision,projectId:cfg.projectId,
        expiresAt:Date.now()+4*60*60*1000,revoked:t.state==='stopped',
        allowedTools:[],allowedSideEffects:false,createdAt:Date.now()};
      if(command==='superagent_assignments')value=assignments.get(t.id)||[];
      else if(command==='superagent_activity')value=activity.get(t.id)||[];
      else if(command==='superagent_mandate')value=mandate;
      else value={ticket:t,teamSnapshot:teamSnapshots.get(t.id)||null,mandate,
        assignments:assignments.get(t.id)||[],activity:activity.get(t.id)||[]};
      break;
    }
    case 'superagent_source_thread_links':
      value=threadLinks.get(args.ticketId)||[];break;
    case 'superagent_source_fetch_thread':
      value={previewOnly:true,message:`Preview only. Manual Observe supports ${PREVIEW_OBSERVE_EVENT_KINDS.join(', ')}. No GitHub request was sent and no event or decision receipt was stored.`};break;
    // These are preview-only references. Real native code verifies source and
    // Ticket orchestration ownership and rejects conflicting thread reuse.
    case 'superagent_source_link_thread':
      throw Error('Source linking requires a native trusted event source.');
    case 'superagent_duplicate': {
      const original=get(args.sourceId);
      if(original.policyRevision!==args.expectedRevision)
        throw Error('Source Team policy revision changed; reload before duplicating.');
      const name=String(args.name??'').trim();
      if(!name||new TextEncoder().encode(name).length>120||configName(name))
        throw Error('Choose a unique Team name before duplicating.');
      const roles=resolveRoles({
        coordinatorBotId:original.coordinatorBotId,
        workerBotId:original.workerBotId,
        workerBotIds:[...original.workerBotIds],
        reviewerBotIds:[...original.reviewerBotIds],
        councilRequired:original.councilRequired===true,
      });
      const created:Config={
        id:crypto.randomUUID(),name,
        coordinatorBotId:roles.coordinator.id,
        workerBotId:roles.workerBotIds[0],
        workerBotIds:[...roles.workerBotIds],
        reviewerBotIds:[...roles.reviewerBotIds],
        projectId:roles.workers[0].projectId,
        teamVersion:1,enabled:false,policyRevision:1,
        councilRequired:original.councilRequired===true,
      };
      configs.set(created.id,created);
      teamStrategies.set(created.id,{...strategyFor(original.id),
        settings:{...strategyFor(original.id).settings}});
      value=created;
      break;
    }
    case 'superagent_create':{
      const input=args.input,roles=resolveRoles(input),b=roles.workers[0];
      if(!input.name?.trim()||configName(input.name))throw Error('Invalid or duplicate orchestration.');
      const c:Config={id:crypto.randomUUID(),name:input.name,coordinatorBotId:roles.coordinator.id,
        workerBotId:b.id,workerBotIds:roles.workerBotIds,reviewerBotIds:roles.reviewerBotIds,
        teamVersion:1,projectId:b.projectId,enabled:false,policyRevision:1,
        councilRequired:!!input.councilRequired};
      configs.set(c.id,c);teamStrategies.set(c.id,defaultStrategy());value=c;break;
    }
    case 'superagent_update':{
      const c=get(args.orchestrationId),input=args.input;
      if(c.policyRevision!==args.expectedRevision)
        throw Error('Team policy changed; reload before editing future-only configuration.');
      const roles=resolveRoles(input),b=roles.workers[0];
      if(!input.name?.trim()||configName(input.name)?.id!==undefined&&configName(input.name)?.id!==c.id)
        throw Error('Invalid or duplicate preset.');
      if((tickets.get(c.id)?.length||0)>0 && (
        c.coordinatorBotId!==roles.coordinator.id || c.workerBotId!==b.id ||
        c.projectId!==b.projectId))
        throw Error('Existing Tickets freeze primary Team identities and project.');
      c.name=input.name;c.coordinatorBotId=roles.coordinator.id;c.workerBotId=b.id;
      c.workerBotIds=roles.workerBotIds;c.reviewerBotIds=roles.reviewerBotIds;
      c.projectId=b.projectId;c.teamVersion++;c.policyRevision++;
      value=c;break;
    }
    case 'superagent_set_enabled':{
      const c=get(args.orchestrationId);if(c.policyRevision!==args.expectedRevision)throw Error('Stale policy.');
      const strategy=strategyFor(c.id);
      if(args.enabled && strategy.executionMode === 'approval' && c.councilRequired)
        throw Error('With Approval requires human acceptance; disable native Council finalization.');
      if(args.enabled && (strategy.maxConcurrentTasks!==1 ||
          strategy.settings.tokenCeiling!==undefined ||
          strategy.settings.estimatedCostCeilingMinor!==undefined ||
          strategy.settings.subagentDelegationEnabled))
          throw Error('Requested Team policy cannot run with current native capabilities.');
      if(c.enabled!==args.enabled){c.enabled=args.enabled;c.policyRevision++;}
      value=c;break;
    }
    case 'superagent_delete':{
      const c=get(args.orchestrationId);if(c.enabled||c.policyRevision!==args.expectedRevision||
        (tickets.get(c.id)?.length||0)>0)throw Error('Cannot delete used or enabled preset.');
      configs.delete(c.id);teamStrategies.delete(c.id);value=null;break;
    }
    case 'superagent_start_demand':{
      const c=get(args.orchestrationId);
      if(!c.enabled || strategyFor(c.id).executionMode === 'off')
        throw Error('Enable a Team with a configured execution mode first.');
      if(!args.objective?.trim())throw Error('A Demand needs an objective.');
      const t:Ticket={id:crypto.randomUUID(),orchestrationId:c.id,objective:args.objective,
        state:'running',revision:0,evidence:null};
      teamSnapshots.set(t.id,makeTeamSnapshot(c));
      tickets.set(c.id,[...(tickets.get(c.id)||[]),t]);
      assignments.set(t.id,[{id:'preview-coordinator-'+t.id,botId:c.coordinatorBotId,
        sessionId:'preview-coordinator-session-'+t.id,attempt:1,state:'running',createdAt:Date.now(),updatedAt:Date.now()}]);
      activity.set(t.id,[{id:1,kind:'demand_auto_plan_requested',
        detail:'Preview-only Coordinator plan; no native scheduler or bot session was started.',at:Date.now()}]);
      value={ticketId:t.id,orchestrationId:c.id,requestKey:args.requestKey,
        launchState:'dispatched'};break;
    }
    case 'superagent_stop':
    case 'superagent_retry':
    case 'superagent_accept':
    case 'superagent_reject':{
      const t=[...tickets.values()].flat().find(t=>t.id===args.ticketId);
      if(!t)throw Error('Ticket not found.');
      if(command==='superagent_stop') {
        if(['completed','stopped','failed'].includes(t.state))throw Error('Ticket already finished.');
        t.state='stopped';
      }else if(command==='superagent_retry') {
        if(t.state!=='blocked')throw Error('Ticket is not blocked.');
        t.state='running';
      }else {
        if(t.state!=='waiting_approval'||t.revision!==args.expectedRevision)throw Error('Stale worker evidence.');
        t.state=command==='superagent_accept'?'completed':'blocked';
      }
      t.revision++;
      if(command==='superagent_stop'){
        for(const entry of assignments.get(t.id)||[])if(entry.state==='running')entry.state='stopped';
      }
      const events=activity.get(t.id)||[];
      events.unshift({id:events.length+1,kind:command.slice('superagent_'.length),
        detail:'Preview-only state transition',at:Date.now()});
      activity.set(t.id,events);
      value=t;break;
    }
    case 'superagent_issue_comment':{
      value={previewOnly:true,message:'Preview only. No GitHub comment was sent.'};
      break;
    }
    case 'superagent_manifest_export':{
      const profile=(id:string)=>{
        const b=find(id);
        return {bot:b.name,provider:b.provider??'codex',
          model:b.model??'default',mode:b.mode??'plan',skills:b.skills??[],
          reasoningEffort:b.reasoningEffort??'medium'};
      };
      value={schemaVersion:5,orchestrations:[...configs.values()].map(c=>{
        const policy=strategyFor(c.id);
        return {
          name:c.name,coordinatorBot:find(c.coordinatorBotId).name,
          workerBot:find(c.workerBotId).name,
          extraWorkerBots:c.workerBotIds.slice(1).map(id=>find(id).name),
          reviewerBots:c.reviewerBotIds.map(id=>find(id).name),
          botProfiles:[c.coordinatorBotId,...c.workerBotIds,...c.reviewerBotIds].map(profile),
          enabled:false,autonomy:'off',
          maxConcurrentTasks:policy.maxConcurrentTasks,
          maxAttemptsPerAssignment:policy.maxAttemptsPerAssignment,
          council:{enabled:c.councilRequired===true},
          strategy:{...policy.settings},
        };
      })};break;
    }
    case 'superagent_manifest_preview':
    case 'superagent_manifest_import':{
      const doc=args.document,version=doc?.schemaVersion;
      if(![1,2,3,4,5].includes(version)||!Array.isArray(doc?.orchestrations)||
         doc.orchestrations.length>64)throw Error('Unsupported portable Team manifest.');
      const seen=new Set<string>();
      const pending:string[]=[],unchanged:string[]=[];
      const prepared:Array<{name:string;coordinator:Bot;workers:Bot[];
        reviewers:Bot[];councilRequired:boolean;policy:Strategy}>=[];
      const botProfile=(bot:Bot)=>({
        bot:bot.name,provider:bot.provider??'codex',
        model:bot.model??'default',mode:bot.mode??'plan',
        skills:bot.skills??[],reasoningEffort:bot.reasoningEffort??'medium',
      });
      const lookup=(name:unknown):Bot=>{
        if(typeof name!=='string'||!name.trim()||name.length>120)
          throw Error('Portable role name is invalid.');
        const matches=bots.filter(b=>b.name.toLowerCase()===name.toLowerCase());
        if(matches.length!==1||matches[0].paused)
          throw Error('Portable role is missing, ambiguous or paused.');
        return matches[0];
      };
      for(const preset of doc.orchestrations){
        if(!preset||typeof preset.name!=='string'||preset.name.trim()!==preset.name||
           preset.name.length===0||preset.name.length>120||
           /[\x00-\x1f\x7f]/.test(preset.name)||seen.has(preset.name.toLowerCase()))
          throw Error('Invalid or repeated portable Team name.');
        seen.add(preset.name.toLowerCase());
        const coordinator=lookup(preset.coordinatorBot);
        const workerNames=version===2?preset.workers:
          version>=3?[preset.workerBot,...(preset.extraWorkerBots??[])]:
          [preset.workerBot];
        const reviewerNames=version===2?(preset.reviewers??[]):
          version>=3?(preset.reviewerBots??[]):[];
        if(!Array.isArray(workerNames)||workerNames.length<1||workerNames.length>16||
           !Array.isArray(reviewerNames)||reviewerNames.length>8)
          throw Error('Portable Team role bounds are invalid.');
        const workers=workerNames.map(lookup),reviewers=reviewerNames.map(lookup);
        const identities=[coordinator,...workers,...reviewers].map(bot=>bot.id);
        if(new Set(identities).size!==identities.length ||
           workers.some(bot=>bot.projectId!==workers[0].projectId))
          throw Error('Portable Team contains duplicate roles or cross-project Workers.');
        const policySource=version===2?preset.policy:preset;
        const autonomy=policySource?.autonomy;
        const councilRequired=version===2?policySource?.councilEnabled===true:
          preset.council?.enabled===true;
        const maxConcurrentTasks=policySource?.maxConcurrentTasks;
        const maxAttemptsPerAssignment=policySource?.maxAttemptsPerAssignment;
        if(autonomy!=='off'||!Number.isInteger(maxConcurrentTasks)||
           maxConcurrentTasks<1||maxConcurrentTasks>8||
           !Number.isInteger(maxAttemptsPerAssignment)||
           maxAttemptsPerAssignment<1||maxAttemptsPerAssignment>8||
           (councilRequired && reviewers.length<2))
          throw Error('Portable Team autonomy, worker budget or Council review policy is unsupported.');
        let settings=defaultStrategy().settings;
        if(version===5){
          const raw=preset.strategy;
          if(!raw || !['balanced','cost','latency','throughput','quality'].includes(raw.priority)||
             !Number.isInteger(raw.attemptTimeoutMs)||raw.attemptTimeoutMs<60_000||
             raw.attemptTimeoutMs>1_800_000||
             [raw.tokenCeiling,raw.estimatedCostCeilingMinor].some((value:any)=>
               value!==undefined && (!Number.isSafeInteger(value)||value<=0))||
             typeof raw.subagentDelegationEnabled!=='boolean')
            throw Error('Invalid portable v5 bounded strategy.');
          settings={priority:raw.priority,attemptTimeoutMs:raw.attemptTimeoutMs,
            tokenCeiling:raw.tokenCeiling,
            estimatedCostCeilingMinor:raw.estimatedCostCeilingMinor,
            subagentDelegationEnabled:raw.subagentDelegationEnabled};
        }else if(preset.strategy!==undefined) {
          throw Error('Portable strategy requires Team schema v5.');
        }
        if(version>=3){
          const profiles=preset.botProfiles;
          const expected=[coordinator,...workers,...reviewers].map(botProfile);
          if(!Array.isArray(profiles)||profiles.length!==expected.length)
            throw Error('Portable role profile count does not match its Team.');
          for(let index=0;index<expected.length;index++){
            const actual=profiles[index],effective=expected[index];
            if(!actual||String(actual.bot).toLowerCase()!==effective.bot.toLowerCase()||
               actual.provider!==effective.provider||actual.model!==effective.model||
               actual.mode!==effective.mode||JSON.stringify(actual.skills)!==JSON.stringify(effective.skills)||
               (version>=4 && actual.reasoningEffort!==effective.reasoningEffort)||
               (version===3 && actual.reasoningEffort!==undefined))
              throw Error('Portable role profile mismatch; inspect native bot settings.');
          }
        }
        const policy:Strategy={settings,maxConcurrentTasks,maxAttemptsPerAssignment,executionMode:'off'};
        const found=configName(preset.name);
        if(found){
          const original=strategyFor(found.id);
          if(found.coordinatorBotId!==coordinator.id ||
             JSON.stringify(found.workerBotIds)!==JSON.stringify(workers.map(bot=>bot.id))||
             JSON.stringify(found.reviewerBotIds)!==JSON.stringify(reviewers.map(bot=>bot.id))||
             (found.councilRequired===true)!==councilRequired||
             JSON.stringify(original)!==JSON.stringify(policy))
            throw Error('Existing Team conflicts with portable role or strategy snapshot.');
          unchanged.push(preset.name);
        }else pending.push(preset.name);
        prepared.push({name:preset.name,coordinator,workers,reviewers,councilRequired,policy});
      }
      if(command==='superagent_manifest_import'){
        if(args.confirmed!==true)throw Error('Confirmation required.');
        // All references, role bounds and strategy contracts are validated
        // before any new preview state is committed.
        for(const candidate of prepared.filter(item=>pending.includes(item.name))){
          const c:Config={id:crypto.randomUUID(),name:candidate.name,
            coordinatorBotId:candidate.coordinator.id,workerBotId:candidate.workers[0].id,
            workerBotIds:candidate.workers.map(bot=>bot.id),
            reviewerBotIds:candidate.reviewers.map(bot=>bot.id),
            councilRequired:candidate.councilRequired,
            teamVersion:1,projectId:candidate.workers[0].projectId,
            enabled:false,policyRevision:1};
          configs.set(c.id,c);teamStrategies.set(c.id,candidate.policy);
        }
        value={created:pending,unchanged};
      }else value={wouldCreate:pending,unchanged,importedPresetsDisabled:true};
      break;
    }
    case 'superagent_timeline_export': {
      const ticketId = typeof args.ticketId === 'string' ? args.ticketId : '';
      if (!ticketId) throw Error('Ticket not found.');
      const ticket = [...tickets.values()].flat().find(item => item.id === ticketId);
      if (!ticket) throw Error('Ticket not found.');
      const assignmentArg = args.assignmentId;
      if (assignmentArg !== undefined && typeof assignmentArg !== 'string') {
        throw Error('Assignment not found for Ticket.');
      }
      let assignmentAttempt: number | null = null;
      if (typeof assignmentArg === 'string') {
        if (!assignmentArg) throw Error('Assignment not found for Ticket.');
        const selected = (assignments.get(ticketId) || []).find(item => item.id === assignmentArg);
        if (!selected) throw Error('Assignment not found for Ticket.');
        assignmentAttempt = selected.attempt;
      }
      if (assignmentAttempt !== null && (!Number.isSafeInteger(assignmentAttempt) || assignmentAttempt <= 0)) {
        throw Error('Assignment not found for Ticket.');
      }
      const ticketEvents: TimelineEvent[] = [
        { relativeMs: 0, kind: 'ticket_created' },
        { relativeMs: 120, kind: 'audit_admitted' },
        { relativeMs: 150, kind: 'assignment_created', attempt: 1, localCorrelation: 'attempt:1' },
        { relativeMs: 260, kind: 'audit_native_dispatch_claimed', attempt: 1, localCorrelation: 'attempt:1' },
        { relativeMs: 420, kind: 'assignment_terminal', attempt: 1, localCorrelation: 'attempt:1', state: 'finished' },
        { relativeMs: 520, kind: 'assignment_created', attempt: 2, localCorrelation: 'attempt:2' },
        { relativeMs: 640, kind: 'audit_manual_retry' },
        { relativeMs: 780, kind: 'assignment_terminal', attempt: 2, localCorrelation: 'attempt:2', state: 'failed' },
        { relativeMs: 900, kind: 'ticket_terminal', state: 'failed' },
      ];
      const assignmentEvents: TimelineEvent[] = assignmentAttempt === null ? [] : [
        { relativeMs: 0, kind: 'assignment_created', attempt: assignmentAttempt, localCorrelation: `attempt:${assignmentAttempt}` },
        { relativeMs: 110, kind: 'audit_native_dispatch_claimed', attempt: assignmentAttempt, localCorrelation: `attempt:${assignmentAttempt}` },
        { relativeMs: 250, kind: 'assignment_terminal', attempt: assignmentAttempt, localCorrelation: `attempt:${assignmentAttempt}`, state: 'failed' },
      ];
      const timeline: RedactedTimeline = {
        root: REDACTED_TIMELINE_ROOT,
        version: REDACTED_TIMELINE_VERSION,
        scope: assignmentAttempt === null
          ? { kind: 'ticket' }
          : { kind: 'assignment', attempt: assignmentAttempt },
        captureCoverage: 'unknown',
        omissions: assignmentAttempt === null
          ? { kind: 'known', count: 4 }
          : { kind: 'unknown' },
        unknownAuditEventCount: assignmentAttempt === null ? 2 : 0,
        events: assignmentAttempt === null ? ticketEvents : assignmentEvents,
      };
      const validated = validateRedactedTimeline(timeline);
      if (!validated.ok) throw Error(validated.error);
      value = JSON.stringify(validated.timeline);
      break;
    }
    case 'superagent_timeline_import': {
      if (typeof args.json !== 'string') throw Error('Invalid redacted timeline JSON.');
      const normalized = normalizeRawTimelineJson(args.json);
      if (!normalized.ok) throw Error(normalized.error);
      value = JSON.stringify(normalized.timeline);
      break;
    }
    default: throw Error('Unknown preview SuperAgent command: '+command);
  }
  return structuredClone(value) as T;
}
