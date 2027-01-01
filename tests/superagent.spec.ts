import { test, expect, chromium, type Page, type Locator, type BrowserContext } from '@playwright/test';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

// This suite loads the complete PandaCode preview, including cold Vite modules.
// The default 20-second test budget can expire before the existing 30-second
// native-readiness assertion completes. Keep all functional assertions intact.
test.describe.configure({ timeout: 60_000 });

/**
 * The v2 SuperAgent workspace has no manual-preset or manual-dispatch UI.
 * These tests exercise the new Team -> Demand -> native Run journey, with a
 * strict preview-only native contract. Real provider delivery is a separate
 * native integration acceptance gate and is never asserted by this fixture.
 */

async function openWorkspace(page: Page): Promise<Locator> {
  await page.evaluate(async () => { await import('/src/preview-superagent.ts'); });
  const bar = page.locator('.sidebar-bots-bar');
  if (await bar.getAttribute('aria-pressed') !== 'true') await bar.click();
  const sidebar = page.getByRole('region', {name:'Bots', exact:true});
  await expect(sidebar).toBeVisible();
  await sidebar.getByRole('button', {name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem', {name:'Orchestrations'}).click();
  const host = page.locator('#superagent-workspace #superagent-host');
  await expect(page.getByRole('region', {name:'Orchestrations', exact:true})).toBeVisible();
  await expect(page.getByRole('dialog', {name:'Orchestrations', exact:true})).toHaveCount(0);
  await expect(host).toHaveAttribute('aria-busy', 'false', {timeout:30_000});
  return host;
}

async function completeWizard(host: Locator, name: string, mode: 'approval'|'full' = 'approval') {
  await host.getByRole('button', {name:'New Team', exact:true}).click();
  const builder=host.getByRole('region', {name:'Guided Team Builder'});
  await expect(builder).toContainText('Step 1 of 5');
  await builder.getByRole('textbox', {name:'Team name'}).fill(name);
  await builder.getByRole('button', {name:'Next'}).click();
  await builder.getByRole('combobox', {name:'Coordinator'}).selectOption({label:'Scout'});
  await builder.locator('details[data-sa-multi="builderWorkers"] summary').click();
  await builder.locator('details[data-sa-multi="builderWorkers"]').getByRole('checkbox',{name:/Writer/}).check();
  await builder.locator('details[data-sa-multi="builderWorkers"]').getByRole('button',{name:'Done'}).click();
  await builder.getByRole('button', {name:'Next'}).click();
  await expect(builder).toContainText('Skill presence alone does not prove');
  await builder.getByRole('button', {name:'Next'}).click();
  await builder.getByRole('radio', {name:mode==='full' ? /Full Access/ : /With Approval/}).check();
  return builder;
}

async function openTeam(host: Locator, name: string): Promise<void> {
  await host.getByRole('button', {name:'Teams', exact:true}).click();
  const row=host.locator('.sa-teams-panel .sa-item').filter({hasText:name});
  await expect(row).toBeVisible();
  await row.getByRole('button', {name:'Details'}).click();
  await expect(host.locator('.sa-subtabs').getByRole('button', {name:'Execution and review'})).toBeVisible();
}

test('Orchestrations keeps the reference page and five-step wizard layout', async ({page}) => {
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  await expect(host.locator('.sa-pagehead h1')).toHaveText('Orchestrations');
  await expect(host.locator('.sa-navigation')).toBeVisible();
  await expect(host.locator('.sa-navigation').getByRole('button',{name:'Teams'})).toBeVisible();
  await host.getByRole('button',{name:'New Team'}).click();
  const wizard=host.getByRole('region',{name:'Guided Team Builder'});
  await expect(wizard.locator('.sa-wizard-layout .sa-step-nav')).toBeVisible();
  await expect(wizard).toContainText('Step 1 of 5');
  await expect(host.locator('.sa-teams-panel')).toHaveCount(0);
  await wizard.getByRole('button',{name:'Cancel team setup'}).click();
  await expect(host.getByText('Create your first Team')).toBeVisible();
});

/** A narrow, revision-guarded fake native service. No provider, file or GitHub
 * effect is performed; every mutation is recorded so incorrect dispatch fails. */
async function mountNativeFixture(page: Page, options: {
  reviewers?: number; council?: boolean; mode?: 'approval'|'full'|'off'; enabled?: boolean;
  withTicket?: boolean; ticketState?: string; blockedHasPlan?: boolean; revoked?: boolean;
  demandPlanFailsOnce?: boolean;
  demandPlanDeferFirst?: boolean;
  teamDemandFailOnRead?: number;
  longHistoryDisplay?: {demandObjective:string;workItemObjective:string;blockedReason:string};
  withOtherTeam?: boolean; omitOtherBlockedCount?: boolean;
  demandAdmission?: 'denied'|'launchFailed';
  archiveProviderUnsettled?: boolean;
  memberHistory?: boolean; memberHistoryCrossTeam?: boolean; memberHistoryDeferReads?: number[];
  memberHistoryFailReads?: number[];
  omitRunAssignmentOnRefresh?: boolean;
  activityRows?: number;
  activityFailsOnce?: boolean;
  activityDeferFirst?: boolean;
  activityFailOnRead?: number;
  snapshotDeferReads?: number[];
  snapshotFailOnReads?: number[];
  councilObservation?: {
    nativeStatus:string; nativeRound:number; nativeStale:boolean;
    nativePassVerified:boolean; ticketArtifactBound:boolean; nativeApproved:boolean;
    approvalReceipt?: {verdict:string;approved:boolean;cycleId:string;councilArtifactRevision:string};
  } | null;
}={}) {
  await page.evaluate(async opts => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-v2-fixture';
    host.style.cssText='position:fixed;inset:0;z-index:10000;overflow:auto;background:var(--bg);padding:20px';
    document.body.appendChild(host);
    const bots=[
      {id:'coord',name:'Coordinator',avatar:'panda:0',paused:false,projectId:'project-1',provider:'codex',model:'test-coord',mode:'ask',skills:[]},
      {id:'worker',name:'Worker',avatar:'panda:1',paused:false,projectId:'project-1',provider:'codex',model:'test-worker',mode:'ask',skills:['native-test']},
      {id:'worker2',name:'Worker Two',avatar:'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/Vy8AAAAASUVORK5CYII=',paused:false,projectId:'project-1',provider:'codex',model:'test-worker-2',mode:'ask',skills:[]},
      {id:'other',name:'Other Project Worker',avatar:'panda:3',paused:false,projectId:'project-2',provider:'codex',model:'other',mode:'ask',skills:[]},
      {id:'paused',name:'Paused Worker',avatar:'panda:2',paused:true,projectId:'project-1',provider:'codex',model:'paused',mode:'ask',skills:[]},
      {id:'rev1',name:'Reviewer One',avatar:'panda:4',paused:false,projectId:'review-1',provider:'claude',model:'review-a',mode:'ask',skills:[]},
      {id:'rev2',name:'Reviewer Two',avatar:'panda:5',paused:false,projectId:'review-2',provider:'claude',model:'review-b',mode:'ask',skills:[]},
    ];
    const requestedReviewers=opts.reviewers ?? 2;
    const cfg={
      id:'team-1',name:'Native Team',coordinatorBotId:'coord',workerBotId:'worker',
      workerBotIds:['worker'],reviewerBotIds:['rev1','rev2'].slice(0,requestedReviewers),
      councilRequired:requestedReviewers>0,enabled:opts.enabled===true,
      policyRevision:1,teamVersion:1,workerCount:1,reviewerCount:requestedReviewers,
      ticketCount:0,runningCount:0,blockedCount:0,
    };
    let mode=opts.mode ?? 'approval';
    let archivedTicket=false;
    let archiveProviderUnsettled=opts.archiveProviderUnsettled===true;
    (window as unknown as {saFixtureSettleArchiveProvider:()=>void})
      .saFixtureSettleArchiveProvider=()=>{archiveProviderUnsettled=false;};
    const otherCfg={...cfg,id:'team-2',name:'Other Private Team',ticketCount:1,
      blockedCount:opts.omitOtherBlockedCount ? undefined : cfg.blockedCount};
    const otherTicket=opts.withOtherTeam ? {
      id:'demand-other',orchestrationId:'team-2',objective:'Private demand from another Team',
      state:'completed',revision:1,evidence:null,
    } : null;
    let ticket: {id:string;orchestrationId:string;objective:string;state:string;revision:number;evidence:null}|null =
      opts.withTicket ? {
        id:'demand-1',orchestrationId:cfg.id,objective:opts.longHistoryDisplay?.demandObjective ?? 'Fix the native example',
        state:opts.ticketState ?? 'running',revision:2,evidence:null,
      } : null;
    let councilObservation=opts.councilObservation ?? null;
    (window as unknown as {saFixtureCouncilObservation:(value:unknown)=>void})
      .saFixtureCouncilObservation=value=>{councilObservation=value as typeof councilObservation;};
    const mutations:Array<{command:string;args:Record<string,unknown>}>=[];
    const reads:Array<{command:string;args:Record<string,unknown>}>=[];
    const timelineCalls:Array<{command:string;args:Record<string,unknown>}>=[];
    (window as unknown as {saFixtureTimelineCalls:typeof timelineCalls}).saFixtureTimelineCalls=timelineCalls;
    let omitRunAssignmentOnRefresh=false;
    (window as unknown as {saFixtureOmitRunAssignment:()=>void})
      .saFixtureOmitRunAssignment=()=>{omitRunAssignmentOnRefresh=true;};
    let demandPlanFailuresRemaining=opts.demandPlanFailsOnce ? 1 : 0;
    let rejectDemandPlanFirst:((cause:Error)=>void)|null=null;
    let resolveDemandPlanRetry:(()=>void)|null=null;
    if(opts.demandPlanDeferFirst){
      (window as unknown as {saFixtureFailDemandPlanFirst:(message:string)=>void})
        .saFixtureFailDemandPlanFirst=message=>rejectDemandPlanFirst?.(new Error(message));
      (window as unknown as {saFixtureFinishDemandPlanRetry:()=>void})
        .saFixtureFinishDemandPlanRetry=()=>resolveDemandPlanRetry?.();
    }
    const auditRows=Array.from({length:opts.activityRows??0},(_,index)=>({
      id:index+1,kind:'checkpoint',detail:`checkpoint-${String(index+1).padStart(3,'0')}`,
      at:1_700_000_000_000+index,
    })).reverse();
    const activityReads:Array<{command:string;args:Record<string,unknown>}> = [];
    (window as unknown as {saFixtureActivityReads:typeof activityReads}).saFixtureActivityReads=activityReads;
    const snapshotReads:Array<{args:Record<string,unknown>}> = [];
    (window as unknown as {saFixtureSnapshotReads:typeof snapshotReads}).saFixtureSnapshotReads=snapshotReads;
    let activityFailuresRemaining=opts.activityFailsOnce ? 1 : 0;
    let activityDeferred:((value:typeof auditRows)=>void)|null=null;
    (window as unknown as {saFixtureResolveActivity:()=>void}).saFixtureResolveActivity=()=>{
      if (!activityDeferred) throw Error('Expected pending native activity response');
      activityDeferred(auditRows); activityDeferred=null;
    };
    const demandQueries:Array<Record<string,unknown>>=[];
    let teamDemandReadCount=0;
    (window as unknown as {saFixtureDemandQueries:typeof demandQueries})
      .saFixtureDemandQueries=demandQueries;
    (window as unknown as {saFixtureReads:typeof reads}).saFixtureReads=reads;
    (window as unknown as {saFixtureMutations:typeof mutations;saFixtureEvents:unknown[]})
      .saFixtureMutations=mutations;
    (window as unknown as {saFixtureEvents:unknown[]}).saFixtureEvents=[];
    host.addEventListener('superagent-open-bot-chat',event=>{
      (window as unknown as {saFixtureEvents:unknown[]}).saFixtureEvents.push(
        (event as CustomEvent).detail
      );
    });
    const policy=()=>({
      orchestrationId:cfg.id,policyRevision:cfg.policyRevision,teamVersion:cfg.teamVersion,
      settings:{priority:'balanced',attemptTimeoutMs:300_000,subagentDelegationEnabled:false},
      executionMode:mode,maxAttemptsPerAssignment:2,maxConcurrentTasks:1,
      executableParallelWorkers:1,tokenMeteringAvailable:false,
      pricedCostMeteringAvailable:false,nestedChildAdmissionAvailable:true,enableBlockers:[],
    });
    const roster=()=>({
      orchestrationId:cfg.id,policyRevision:cfg.policyRevision,coordinatorBotId:cfg.coordinatorBotId,
      workerBotIds:[...cfg.workerBotIds],reviewerBotIds:[...cfg.reviewerBotIds],
      councilRequired:cfg.councilRequired,executionReady:true,
    });
    const snapshot=(id:string)=>{
      const isChild=id==='child-1';
      const entry=isChild ? {id:'child-1',orchestrationId:cfg.id,objective:'Implement isolated native WorkItem',
        state:'running',revision:1,evidence:null} : ticket;
      if(!entry)throw Error('No native Ticket matches the requested identity');
      return {ticket:entry,archived:!isChild && archivedTicket,
        mandate:{actor:'local-user',authorizationId:'fixture',policyRevision:cfg.policyRevision,
          projectId:'project-1',expiresAt:Date.now()+100000,revoked:opts.revoked===true,
          allowedTools:[],allowedSideEffects:false},
        assignments:omitRunAssignmentOnRefresh ? [] : [{id:isChild?'child-attempt':'attempt-1',botId:'worker',
          sessionId:isChild?'child-session-1':'worker-session-1',
          state:'running',attempt:1,createdAt:Date.now(),updatedAt:Date.now()}],
        attemptInsights:omitRunAssignmentOnRefresh ? [] : [{assignmentId:isChild?'child-attempt':'attempt-1',
          currentAssignment:true,hasResult:false,mandateRevoked:false,
          runBudgetExpired:false,remainingRunBudgetMs:20_000}],
        activity:auditRows.slice(0,50),teamSnapshot:null,
        council:councilObservation,
        finalizationGate:opts.councilObservation===undefined ? 'not_pending' : 'council_required',
      };
    };
    let resolveSnapshotRead:(()=>void)|null=null;
    (window as unknown as {saFixtureResolveSnapshot:()=>void}).saFixtureResolveSnapshot=()=>{
      if(!resolveSnapshotRead)throw Error('Expected pending native Ticket snapshot response');
      resolveSnapshotRead();
      resolveSnapshotRead=null;
    };
    const mounted=mountSuperagent(host,async(command,args={})=>{
      if(command==='bots_list')return bots as never;
      if(command==='superagent_list')return [
        {...cfg,ticketCount:ticket?1:0,runningCount:ticket?.state==='running'?1:0},
        ...(otherTicket?[otherCfg]:[]),
      ] as never;
      if(command==='superagent_tickets')return (
        args.orchestrationId===cfg.id && ticket && !archivedTicket ? [ticket] :
        args.orchestrationId==='team-2' && otherTicket ? [otherTicket] : []
      ) as never;
      if(command==='superagent_strategy_get')return policy() as never;
      if(command==='superagent_roster')return roster() as never;
      if(command==='superagent_capability_candidates'){
        reads.push({command,args});
        if(args.orchestrationId!==cfg.id)throw Error('Wrong Team');
        return {orchestrationId:cfg.id,policyRevision:cfg.policyRevision,
          observedAt:Date.now(),excludedByPrivacyPreference:1,truncated:false,
          selectionApplied:false,authorizationGranted:false,
          disclaimer:'Declared metadata only',candidates:[{
            botId:'worker2',name:'Worker Two',suggestedRole:'worker',
            alreadyAssigned:false,declaredMatchScore:3,matchedTerms:['testing'],
            evidenceSources:['assigned_skill_reference'],status:'declared_match',
            projectScope:{projectId:'project-1',status:'project_reference_only'},
            permissionMode:{value:'ask',status:'not_an_execution_grant'},
            availability:{status:'not_paused_runtime_unknown',paused:false},
            executionEligibility:'not_verified',sourceConfidence:'declarations_only',
          }]} as never;
      }
      if(command==='superagent_all_demands'){
        const query=(args.query ?? args) as {orchestrationId?:string;archived?:boolean};
        demandQueries.push(query as Record<string,unknown>);
        if(query.orchestrationId===cfg.id && query.archived===false){
          teamDemandReadCount++;
          if(opts.teamDemandFailOnRead===teamDemandReadCount)
            throw Error('Synthetic native Team Demand refresh failure');
        }
        const items=[
          ...(ticket?[{id:ticket.id,orchestrationId:ticket.orchestrationId,
            objective:ticket.objective,state:ticket.state,revision:ticket.revision,
            updatedAt:Date.now(),projectId:'project-1',archived:archivedTicket}]:[]),
          ...(otherTicket?[{id:otherTicket.id,orchestrationId:otherTicket.orchestrationId,
            objective:otherTicket.objective,state:otherTicket.state,
            revision:otherTicket.revision,updatedAt:Date.now()-1000,
            projectId:'project-2',archived:false}]:[]),
        ];
        return items.filter(item=>
          (!query.orchestrationId || item.orchestrationId===query.orchestrationId)
          && item.archived===Boolean(query.archived)) as never;
      }
      if(command==='superagent_review_inbox')return (ticket&&
        ['waiting_review','waiting_approval'].includes(ticket.state)
        ?[{...ticket,updatedAt:Date.now(),projectId:'project-1'}]:[]) as never;
      if(command==='superagent_source_thread_links')return [] as never;
      if(command==='superagent_member_history'){
        reads.push({command,args});
        if(!opts.memberHistory) return [] as never;
        const all=[...Array.from({length:21},(_,i)=>({
          id:`history-${String(i).padStart(2,'0')}`,ticketId:`ticket-${i}`,orchestrationId:'team-1',
          botId:'worker',sessionId:`session-${i}`,attempt:1,state:'finished',
          createdAt:1000+Math.floor(i/2),updatedAt:3000+i,archived:i===0,
        })),{id:'history-retry',ticketId:'ticket-0',orchestrationId:'team-1',botId:'worker',
          sessionId:'session-0-retry',attempt:2,state:'finished',createdAt:2000,updatedAt:4000,archived:true},
          {id:'other-history',ticketId:'other-team-ticket',orchestrationId:'team-2',botId:'worker',
            sessionId:'other-team-session',attempt:1,state:'finished',createdAt:3000,updatedAt:4000,archived:false}];
        const list=all.filter(row=>row.orchestrationId===args.orchestrationId && row.botId===args.botId)
          .filter(row=>args.beforeCreatedAt==null || row.createdAt<Number(args.beforeCreatedAt) ||
            (row.createdAt===args.beforeCreatedAt && row.id<String(args.beforeId)))
          .sort((a,b)=>b.createdAt-a.createdAt || (a.id<b.id?1:-1))
          .slice(0,Number(args.limit));
        const historyRead=reads.filter(read=>read.command==='superagent_member_history').length;
        if(opts.memberHistoryDeferReads?.includes(historyRead))
          return await new Promise<typeof list>(resolve=>{
            const fixture=window as unknown as {saResolveMemberHistory:Array<(rows:typeof list)=>void>};
            (fixture.saResolveMemberHistory??=[])[historyRead]=resolve;
          }) as never;
        if(opts.memberHistoryFailReads?.includes(historyRead))
          throw Error('Temporary native member history read failure');
        return (opts.memberHistoryCrossTeam ? [all.at(-1)] : list) as never;
      }
      if(command==='superagent_snapshot'){
        snapshotReads.push({args});
        const readNumber=snapshotReads.length;
        if(opts.snapshotDeferReads?.includes(readNumber))
          await new Promise<void>(resolve=>{resolveSnapshotRead=resolve;});
        if(opts.snapshotFailOnReads?.includes(readNumber))
          throw Error('Temporary native Ticket snapshot read failure');
        return snapshot(String(args.ticketId)) as never;
      }
      if(command==='superagent_activity'){
        activityReads.push({command,args});
        if(args.ticketId!=='demand-1')throw Error('Wrong native Ticket');
        if(activityFailuresRemaining>0){activityFailuresRemaining--;throw Error('Temporary native activity read failure');}
        if(opts.activityDeferFirst && activityReads.length===1)
          return await new Promise<typeof auditRows>((resolve,reject)=>{
            activityDeferred=rows=>opts.activityFailOnRead===1
              ? reject(Error('Temporary native activity read failure'))
              : resolve(rows.slice(0,Number(args.limit)));
          }) as never;
        if(opts.activityFailOnRead===activityReads.length)
          throw Error('Temporary native activity read failure');
        return auditRows.slice(0,Number(args.limit)) as never;
      }
      if(command==='superagent_graph')return {
        ticketId:'demand-1',ticketRevision:ticket?.revision??2,truncatedAttempts:false,
        nodes:[
          {id:'ticket:demand-1',kind:'ticket',state:ticket?.state??'running',label:'Demand',
            botId:null,attempt:null,active:true},
          {id:'assignment:attempt-1',kind:'assignment',state:'running',label:'Attempt 1',
            botId:'worker',attempt:1,active:true},
        ],
        edges:[{from:'ticket:demand-1',to:'assignment:attempt-1',relation:'owns_attempt'}],
      } as never;
      if(command==='superagent_demand_plan'){
        reads.push({command,args});
        const planReadCount=reads.filter(read=>read.command==='superagent_demand_plan').length;
        if(opts.demandPlanDeferFirst && planReadCount===1)
          return await new Promise<never>((_resolve,reject)=>{rejectDemandPlanFirst=reject;}) as never;
        if(opts.demandPlanDeferFirst && planReadCount===2)
          await new Promise<void>(resolve=>{resolveDemandPlanRetry=resolve;});
        if(demandPlanFailuresRemaining>0){demandPlanFailuresRemaining--;throw Error('Temporary native WorkItem read failure');}
        if(ticket?.state==='blocked' && !opts.blockedHasPlan) return null as never;
        return {
        ticketId:'demand-1',ticketRevision:ticket?.revision ?? 2,
        teamVersion:cfg.teamVersion,policyRevision:cfg.policyRevision,
        planSha256:'native-plan',state:'active',
        items:[{id:'item-1',key:'task-1',ordinal:0,workerBotId:'worker',
          objective:opts.longHistoryDisplay?.workItemObjective ?? 'Implement isolated native WorkItem',dependsOn:[],
          state:ticket?.state==='blocked'?'blocked':'running',
          childTicketId:'child-1',childTicketState:'running',
          lastReason:ticket?.state==='blocked'?(opts.longHistoryDisplay?.blockedReason ?? 'Native Worker delivery failed'):null,
          requiresWrite:false,writeAuthorized:false}],
        } as never;
      }
      if(command==='superagent_roster_update'){
        if(cfg.policyRevision!==args.expectedRevision||cfg.enabled)
          throw Error('Stale native roster policy revision or active Team');
        const input=args.input as {workerBotIds:string[];reviewerBotIds:string[];councilRequired:boolean};
        if(input.councilRequired !== (input.reviewerBotIds.length > 0) || input.reviewerBotIds.length === 1)
          throw Error('Configured Council requires two or more reviewers');
        mutations.push({command,args});
        cfg.workerBotIds=[...input.workerBotIds];cfg.workerCount=cfg.workerBotIds.length;
        cfg.reviewerBotIds=[...input.reviewerBotIds];cfg.reviewerCount=cfg.reviewerBotIds.length;
        cfg.councilRequired=input.councilRequired;cfg.policyRevision++;cfg.teamVersion++;
        return roster() as never;
      }
      if(command==='superagent_strategy_update'){
        if(cfg.policyRevision!==args.expectedRevision||cfg.enabled)throw Error('Stale Team strategy revision');
        const input=args.input as {executionMode:string};
        mutations.push({command,args});
        mode=input.executionMode as typeof mode;
        cfg.policyRevision++;cfg.teamVersion++;
        return policy() as never;
      }
      if(command==='superagent_set_enabled'){
        if(cfg.policyRevision!==args.expectedRevision)throw Error('Stale Team enabled revision');
        if(args.enabled&&mode==='off')throw Error('An explicit execution mode is required');
        mutations.push({command,args});cfg.enabled=Boolean(args.enabled);cfg.policyRevision++;
        return cfg as never;
      }
      if(command==='superagent_preflight'){
        reads.push({command,args});
        return {
          orchestrationId:cfg.id,policyRevision:cfg.policyRevision,
          projectId:'project-1',selectedBotId:'coord',selectedRole:'coordinator',
          eligible:false,reason:'Legacy manual runner cannot admit the selected multi-worker Team.',
          allowedTools:[],allowedSideEffects:false,attemptBudgetMs:300_000,
        } as never;
      }
      if(command==='superagent_start_demand'){
        if(!cfg.enabled||mode==='off')throw Error('Team is not enabled');
        if(opts.demandAdmission==='denied')throw Error('Native admission denied before commit');
        mutations.push({command,args});
        ticket={id:'demand-1',orchestrationId:cfg.id,
          objective:String(args.objective),state:opts.demandAdmission==='launchFailed'?'blocked':'running',revision:2,evidence:null};
        return {ticketId:ticket.id,orchestrationId:cfg.id,requestKey:args.requestKey,
          launchState:opts.demandAdmission==='launchFailed'?'launchFailed':'dispatched'} as never;
      }
      if(command==='superagent_retry'){
        if(!ticket||ticket.state!=='blocked')throw Error('Only a blocked native Demand can retry');
        mutations.push({command,args});ticket.state='running';ticket.revision++;
        return ticket as never;
      }
      if(command==='superagent_accept'||command==='superagent_reject'){
        if(!ticket||ticket.state!=='waiting_approval'||ticket.revision!==args.expectedRevision)
          throw Error('Stale native approval');
        if(command==='superagent_reject'&&!String(args.reason??'').trim())
          throw Error('Rejecting evidence requires a reason');
        mutations.push({command,args});
        ticket.state=command==='superagent_accept'?'completed':'blocked';
        ticket.revision++;
        return ticket as never;
      }
      if(command==='superagent_stop'){
        if(!ticket||ticket.revision!==args.expectedRevision ||
            ['completed','failed','stopped','interrupted','inconclusive'].includes(ticket.state))
          throw Error('Stale or terminal Demand');
        mutations.push({command,args});ticket.state='stopped';ticket.revision++;
        return ticket as never;
      }
      if(command==='superagent_archive_demand'){
        if(!ticket||ticket.revision!==args.expectedRevision ||
            !['completed','failed','stopped','interrupted','inconclusive'].includes(ticket.state))
          throw Error('Cancel Demand before deleting');
        if(archiveProviderUnsettled)
          throw Error('Demand provider has not settled; wait for native Stop to finish before archiving.');
        if(archivedTicket)throw Error('Demand already archived');
        mutations.push({command,args});archivedTicket=true;
        return undefined as never;
      }
      if(command==='superagent_restore_demand'){
        if(!ticket||ticket.revision!==args.expectedRevision || !archivedTicket)
          throw Error('Stale archived Demand');
        mutations.push({command,args});archivedTicket=false;
        return undefined as never;
      }
      if(command==='superagent_timeline_export'){
        timelineCalls.push({command,args});
        if(args.ticketId!=='demand-1')throw Error('Ticket not found.');
        const assignmentId=args.assignmentId;
        if(assignmentId!==undefined && assignmentId!=='attempt-1')
          throw Error('Assignment not found for Ticket.');
        const assignmentScope=assignmentId==='attempt-1';
        const events=assignmentScope
          ? [
              {relativeMs:0,kind:'assignment_created',attempt:1,localCorrelation:'attempt:1'},
              {relativeMs:110,kind:'audit_native_dispatch_claimed',attempt:1,localCorrelation:'attempt:1'},
              {relativeMs:250,kind:'assignment_terminal',attempt:1,localCorrelation:'attempt:1',state:'failed'},
            ]
          : [
              {relativeMs:0,kind:'ticket_created'},
              {relativeMs:120,kind:'audit_admitted'},
              {relativeMs:150,kind:'assignment_created',attempt:1,localCorrelation:'attempt:1'},
              {relativeMs:260,kind:'audit_native_dispatch_claimed',attempt:1,localCorrelation:'attempt:1'},
              {relativeMs:420,kind:'assignment_terminal',attempt:1,localCorrelation:'attempt:1',state:'finished'},
              {relativeMs:520,kind:'assignment_created',attempt:2,localCorrelation:'attempt:2'},
              {relativeMs:640,kind:'audit_manual_retry'},
              {relativeMs:780,kind:'assignment_terminal',attempt:2,localCorrelation:'attempt:2',state:'failed'},
              {relativeMs:900,kind:'ticket_terminal',state:'failed'},
            ];
        const json=JSON.stringify({
          root:'pandacode.superagent.redacted-timeline',version:1,
          scope:assignmentScope?{kind:'assignment',attempt:1}:{kind:'ticket'},
          captureCoverage:'unknown',
          omissions:assignmentScope?{kind:'unknown'}:{kind:'known',count:4},
          unknownAuditEventCount:assignmentScope?0:2,
          events,
        });
        (window as unknown as {saFixtureTimelineExportJson:string}).saFixtureTimelineExportJson=json;
        return json as never;
      }
      if(command==='superagent_timeline_import'){
        timelineCalls.push({command,args});
        const json=String(args.json??'');
        if(new TextEncoder().encode(json).length>65536)
          throw Error('Redacted timeline JSON exceeds the size limit.');
        let document:Record<string,unknown>;
        try{
          const parsed:unknown=JSON.parse(json);
          if(!parsed||typeof parsed!=='object'||Array.isArray(parsed))
            throw Error('Invalid');
          document=parsed as Record<string,unknown>;
        }catch{throw Error('Invalid redacted timeline JSON.');}
        if(document.root!=='pandacode.superagent.redacted-timeline')
          throw Error('Unsupported redacted timeline root.');
        if(document.version!==1)throw Error('Unsupported redacted timeline version.');
        return JSON.stringify(document) as never;
      }
      throw Error('Unexpected native command: '+command);
    });
    (window as unknown as {saFixtureRefresh:()=>Promise<void>}).saFixtureRefresh=mounted.refresh;
  },options);
  const host=page.locator('#sa-v2-fixture');
  await expect(host).toHaveAttribute('aria-busy','false',{timeout:30_000});
  return host;
}

test('Team wizard selects peer Workers from multiple projects with native bot images',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page);
  await host.getByRole('button',{name:'New Team',exact:true}).click();
  const wizard=host.getByRole('region',{name:'Guided Team Builder'});
  await wizard.getByRole('textbox',{name:'Team name'}).fill('Image-aware Team');
  await wizard.getByRole('button',{name:'Next'}).click();
  await wizard.getByRole('combobox',{name:'Coordinator'}).selectOption({label:'Coordinator'});
  await wizard.locator('details[data-sa-multi="builderWorkers"] summary').click();
  await wizard.locator('details[data-sa-multi="builderWorkers"]').locator('input[data-sa-multi-option][value="worker"]').check();
  await wizard.locator('details[data-sa-multi="builderWorkers"]').getByRole('button',{name:'Done'}).click();
  const workers=wizard.locator('details[data-sa-multi="builderWorkers"]');
  await expect(workers.locator('select[multiple]')).toHaveCount(0);
  await workers.locator('summary').click();
  await expect(workers.getByRole('checkbox',{name:/Paused Worker/})).toBeDisabled();
  await expect(workers.getByRole('checkbox',{name:/Other Project Worker/})).toBeEnabled();
  const search=workers.getByRole('searchbox',{name:/Search Workers/});
  await search.fill('worker two');
  await workers.getByRole('checkbox',{name:/Worker Two/}).check();
  await expect(workers).toHaveAttribute('open','');
  await expect(workers.getByRole('searchbox')).toHaveValue('worker two');
  await expect(workers.locator('.sa-multi-faces img')).toHaveAttribute('src',/^data:image\/png;base64,/);
  await expect(workers.locator('.sa-multi-count')).toContainText('2 / 16');
  await workers.getByRole('button',{name:'Done'}).click();
  await expect(workers).not.toHaveAttribute('open','');
  const council=wizard.locator('details[data-sa-multi="builderReviewers"]');
  await council.locator('summary').click();
  await expect(council.getByRole('checkbox',{name:/Worker Two/})).toBeDisabled();
  await council.getByRole('checkbox',{name:/Reviewer One/}).check();
  await council.getByRole('checkbox',{name:/Reviewer Two/}).check();
  await expect(council.locator('.sa-multi-faces svg')).toHaveCount(2);
  await council.getByRole('button',{name:'Done'}).click();
  await wizard.getByRole('button',{name:'Next'}).click();
  await expect(wizard.getByText(/Worker Two/).first()).toBeVisible();
});

test('capability matching stages a Worker only after explicit native roster save',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page);
  await openTeam(host,'Native Team');
  await host.locator('.sa-subtabs').getByRole('button',{name:'Members and roles'}).click();
  const load=host.getByRole('button',{name:'Load native members'});
  if(await load.count())await load.click();
  const fit=host.getByRole('region',{name:'Bot capability matching'});
  await expect(fit).toBeVisible();
  await fit.getByRole('textbox',{name:'Work objective'}).fill('Rust testing');
  await fit.getByRole('button',{name:'Compare current capabilities'}).click();
  await expect(fit).toContainText('Worker Two');
  await expect(fit).toContainText('Execution eligibility not verified');
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations.length)).toBe(0);
  await fit.getByRole('button',{name:'Stage as Worker'}).click();
  const workers=host.locator('details[data-sa-multi="workers"]');
  await expect(workers.locator('input[data-sa-multi-option][value="worker2"]')).toBeChecked();
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations.length)).toBe(0);
  await host.getByRole('button',{name:'Save configured roles'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  const calls=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>}).saFixtureMutations);
  expect(calls.at(-1)?.command).toBe('superagent_roster_update');
  expect((calls.at(-1)?.args.input as {workerBotIds:string[]}).workerBotIds).toEqual(['worker','worker2']);
});

test('native Team role picker preserves checked bots and saves ordered IDs only on submit',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page);
  await openTeam(host,'Native Team');
  await host.locator('.sa-subtabs').getByRole('button',{name:'Members and roles'}).click();
  const load=host.getByRole('button',{name:'Load native members'});
  if (await load.count()) await load.click();
  const workers=host.locator('details[data-sa-multi="workers"]');
  await expect(workers).toBeVisible();
  await workers.locator('summary').click();
  await workers.getByRole('checkbox',{name:/Worker Two/}).check();
  await expect(workers.getByRole('checkbox',{name:/Worker Two/})).toBeChecked();
  await expect(workers).toHaveAttribute('open','');
  await expect(workers.locator('.sa-multi-faces img')).toHaveCount(1);
  await workers.getByRole('button',{name:'Done'}).click();
  const council=host.locator('details[data-sa-multi="reviewers"]');
  await council.locator('summary').click();
  await expect(workers).not.toHaveAttribute('open','');
  await expect(council.getByRole('checkbox',{name:/Worker Two/})).toBeDisabled();
  await expect(council.getByRole('checkbox',{name:/Reviewer One/})).toBeChecked();
  await council.getByRole('button',{name:'Done'}).click();
  // A closed native <details> hides its inputs from the accessibility tree.
  // Assert the actual checked input without reopening the picker.
  await expect(workers.locator('input[data-sa-multi-option][value="worker2"]')).toBeChecked();
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations.length)).toBe(0);
  await host.getByRole('button',{name:'Save configured roles'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  const calls=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>})
      .saFixtureMutations);
  expect(calls.at(-1)?.command).toBe('superagent_roster_update');
  expect((calls.at(-1)?.args.input as {workerBotIds:string[]}).workerBotIds)
    .toEqual(['worker','worker2']);
  expect((calls.at(-1)?.args.input as {reviewerBotIds:string[]}).reviewerBotIds)
    .toEqual(['rev1','rev2']);
});

test('Team member history opens exact attempts and pages beyond the recent Ticket summary',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true,memberHistory:true});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  await expect(history).toContainText('No automatic');
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(20);
  await expect(history.getByRole('status')).toHaveCount(1);
  await expect(history.getByRole('status')).toHaveText('Chat history loaded.');
  await expect(history).toContainText('ticket-0');
  await expect(history).not.toContainText('other-team-ticket');
  await history.getByRole('button',{name:'Load older chats'}).click();
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(22);
  await expect(history).toContainText('Archived');
  await history.locator('[data-sa-member-chat="history-00"]').click();
  await history.locator('[data-sa-member-chat="history-retry"]').click();
  expect(await page.evaluate(()=> (window as unknown as {saFixtureEvents:Array<{sessionId:string;botId:string;isCurrent:()=>boolean}>}).saFixtureEvents
    .map(({sessionId,botId,isCurrent})=>({sessionId,botId,current:isCurrent()}))))
    .toEqual([{sessionId:'session-0',botId:'worker',current:false},{sessionId:'session-0-retry',botId:'worker',current:true}]);
  await history.locator('[data-sa-member-chat="history-00"]').click();
  await page.evaluate(async()=>{
    const fixture=window as unknown as {saFixtureEvents:Array<{rememberReturn:()=>void}>;saFixtureRefresh:()=>Promise<void>};
    fixture.saFixtureEvents.at(-1)!.rememberReturn();
    await fixture.saFixtureRefresh();
  });
  await expect(history.locator('[data-sa-member-chat="history-00"]')).toBeFocused();
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(1);
  await openTeam(host,'Other Private Team');
  expect(await page.evaluate(()=> (window as unknown as {saFixtureEvents:Array<{isCurrent:()=>boolean}>}).saFixtureEvents
    .every(event=>!event.isCurrent()))).toBe(true);
  await host.locator('[data-sa-member-inspect="worker"]').click();
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(0);
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(1);
  await expect(history).toContainText('other-team-ticket');
  await expect(history).not.toContainText('ticket-0');
  expect(await page.evaluate(()=> (window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('Team member history exposes delayed loading and completion status',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,memberHistory:true,memberHistoryDeferReads:[1]});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect.poll(()=>page.evaluate(()=>Boolean(
    (window as unknown as {saResolveMemberHistory?:Array<unknown>}).saResolveMemberHistory?.[1]))).toBe(true);

  const status=history.getByRole('status');
  await expect(status).toHaveCount(1);
  await expect(status).toBeVisible();
  await expect(status).toHaveText('Loading chat history');

  await page.evaluate(()=>{
    (window as unknown as {saResolveMemberHistory:Array<(rows:unknown[])=>void>})
      .saResolveMemberHistory[1]([]);
  });
  await expect(status).toHaveCount(1);
  await expect(status).toBeVisible();
  await expect(status).toHaveText('No recorded native chats for this member in this Team.');
  await expect(status).not.toHaveText('Loading chat history');
});

test('Team member history returns keyboard focus to live load and retry controls',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,memberHistory:true,memberHistoryFailReads:[3]});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  const load=history.getByRole('button',{name:'Load chat history'});
  await load.focus();
  await load.press('Enter');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(20);
  const refresh=history.getByRole('button',{name:'Refresh chat history'});
  await expect(refresh).toBeFocused();

  const older=history.getByRole('button',{name:'Load older chats'});
  await older.focus();
  await older.press('Enter');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(22);
  await expect(history.getByRole('button',{name:'Load older chats'})).toHaveCount(0);
  await expect(refresh).toBeFocused();

  await refresh.press('Enter');
  const retry=history.getByRole('button',{name:'Load chat history'});
  await expect(host.getByRole('alert')).toContainText('Temporary native member history read failure');
  await expect(host.getByRole('alert')).toHaveCount(1);
  await expect(history.getByRole('status')).toHaveCount(1);
  await expect(history.getByRole('status')).toHaveText('Chat history could not be loaded. Try again.');
  await expect(history.getByRole('alert')).toHaveCount(0);
  await expect(retry).toBeFocused();
  await retry.press('Enter');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(20);
  await expect(history.getByRole('status')).toHaveText('Chat history loaded.');
  await expect(history.getByRole('button',{name:'Refresh chat history'})).toBeFocused();
});

test('Team member history keeps deliberate focus through deferred success and stale rerenders',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,memberHistory:true,memberHistoryDeferReads:[2,3]});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  const load=history.getByRole('button',{name:'Load chat history'});
  await load.focus();
  await load.press('Enter');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(20);
  const refresh=history.getByRole('button',{name:'Refresh chat history'});
  await refresh.focus();
  await refresh.press('Enter');
  await expect.poll(()=>page.evaluate(()=>Boolean(
    (window as unknown as {saResolveMemberHistory?:Array<unknown>}).saResolveMemberHistory?.[2]))).toBe(true);
  const outside=page.getByRole('button',{name:'New chat',exact:true});
  await outside.focus();
  await expect(outside).toBeFocused();
  await page.evaluate(()=>{
    (window as unknown as {saResolveMemberHistory:Array<(rows:unknown[])=>void>})
      .saResolveMemberHistory[2]([]);
  });
  await expect(history).toContainText('No recorded native chats');
  await expect(outside).toBeFocused();

  const refreshed=history.getByRole('button',{name:'Refresh chat history'});
  await refreshed.focus();
  await refreshed.press('Enter');
  await expect.poll(()=>page.evaluate(()=>Boolean(
    (window as unknown as {saResolveMemberHistory?:Array<unknown>}).saResolveMemberHistory?.[3]))).toBe(true);
  await outside.focus();
  await page.evaluate(async()=>(window as unknown as {saFixtureRefresh:()=>Promise<void>}).saFixtureRefresh());
  await page.evaluate(()=>{
    (window as unknown as {saResolveMemberHistory:Array<(rows:unknown[])=>void>})
      .saResolveMemberHistory[3]([{id:'late-worker-assignment',ticketId:'late-worker-ticket',
        orchestrationId:'team-1',botId:'worker',sessionId:'late-worker-session',attempt:1,
        state:'finished',createdAt:5000,updatedAt:6000,archived:false}]);
  });
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(0);
  await expect(history).not.toContainText('late-worker-ticket');
  await expect(history.getByRole('status')).toHaveText('');
  await expect(history.getByRole('status')).not.toContainText('loaded');
  await expect(outside).toBeFocused();
});

test('Team member history does not recover focus after deliberate outside focus and blur',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,memberHistory:true,memberHistoryDeferReads:[2]});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(20);
  const older=history.getByRole('button',{name:'Load older chats'});
  await older.focus();
  await older.press('Enter');
  await expect.poll(()=>page.evaluate(()=>Boolean(
    (window as unknown as {saResolveMemberHistory?:Array<unknown>}).saResolveMemberHistory?.[2]))).toBe(true);
  const outside=page.getByRole('button',{name:'New chat',exact:true});
  await outside.focus();
  await expect(outside).toBeFocused();
  await outside.evaluate(button=>button.blur());
  await expect.poll(()=>page.evaluate(()=>document.activeElement===document.body)).toBe(true);
  await page.evaluate(()=>{
    (window as unknown as {saResolveMemberHistory:Array<(rows:unknown[])=>void>}).saResolveMemberHistory[2]([]);
  });
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(20);
  await expect(older).toHaveCount(0);
  await expect.poll(()=>page.evaluate(()=>document.activeElement===document.body)).toBe(true);
  await expect(history.getByRole('button',{name:'Refresh chat history'})).not.toBeFocused();
});

test('leaving and returning to Team overview invalidates the original member chat request',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,memberHistory:true});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(20);
  // The oldest assignment is on page two; use the initial page's latest retry.
  const first=history.locator('[data-sa-member-chat="history-retry"]');
  await first.click();
  const current=()=>page.evaluate(()=>
    (window as unknown as {saFixtureEvents:Array<{isCurrent:()=>boolean}>}).saFixtureEvents
      .map(event=>event.isCurrent()));
  expect(await current()).toEqual([true]);
  const tabs=host.getByRole('navigation',{name:'Team details'});
  await tabs.getByRole('button',{name:'Execution and review',exact:true}).click();
  expect(await current()).toEqual([false]);
  await tabs.getByRole('button',{name:'Overview',exact:true}).click();
  await expect(first).toBeVisible();
  expect(await current()).toEqual([false]);
  await first.click();
  expect(await current()).toEqual([false,true]);
});

test('Team member history refuses a native page from another Team',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true,memberHistory:true,memberHistoryCrossTeam:true});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect(host.getByRole('alert')).toContainText('another Team or member');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(0);
  expect(await page.evaluate(()=> (window as unknown as {saFixtureEvents:unknown[]}).saFixtureEvents)).toEqual([]);
});

test('Team member history discards a deferred read invalidated by a native refresh',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,memberHistory:true,memberHistoryDeferReads:[1]});
  await openTeam(host,'Native Team');
  await host.locator('[data-sa-member-inspect="worker"]').click();
  const history=host.getByRole('region',{name:'Native member chat history'});
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect.poll(()=>page.evaluate(()=>Boolean(
    (window as unknown as {saResolveMemberHistory?:Array<unknown>}).saResolveMemberHistory?.[1]))).toBe(true);
  // Use the real public refresh entry point, not a disabled button event.
  await page.evaluate(async()=>(window as unknown as {saFixtureRefresh:()=>Promise<void>}).saFixtureRefresh());
  await page.evaluate(()=>{
    (window as unknown as {saResolveMemberHistory:Array<(rows:unknown[])=>void>})
      .saResolveMemberHistory[1]([{id:'late-worker-assignment',ticketId:'late-worker-ticket',
        orchestrationId:'team-1',botId:'worker',sessionId:'late-worker-session',attempt:1,
        state:'finished',createdAt:5000,updatedAt:6000,archived:false}]);
  });
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(history.getByRole('button',{name:'Open chat',exact:true})).toHaveCount(0);
  await expect(history).not.toContainText('late-worker-ticket');
  await history.getByRole('button',{name:'Load chat history'}).click();
  await expect(history.locator('[data-sa-member-chat="history-retry"]')).toBeVisible();
  await expect(history.locator('[data-sa-member-chat="history-retry"]').locator('..')).toContainText('Attempt 2');
  await expect(history).not.toContainText('late-worker-ticket');
});

test('Team details expose native bot inspector and scoped Demand tasks tab',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page);
  await host.locator('[data-sa-select="team-1"]').click();
  await expect(host.locator('.sa-roster-panel')).toBeVisible();
  await expect(host.locator('.sa-member-inspector')).toBeVisible();
  await expect(host.locator('.sa-subtabs').getByRole('button',{name:'GitHub sources'})).toBeVisible();
  await expect(host.locator('.sa-subtabs').getByRole('button',{name:'Import / export'})).toBeVisible();
  await host.locator('[data-sa-member-inspect="worker"]').click();
  await expect(host.locator('.sa-member-inspector')).toContainText('test-worker');
  await host.locator('.sa-subtabs').getByRole('button',{name:'Import / export'}).click();
  await expect(host.locator('[data-sa-manifest]')).toBeVisible();
});

test('empty Teams view provides an intentional, accessible first-use path',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  await expect(host.getByRole('heading',{name:'Teams',exact:true})).toBeVisible();
  await expect(host.getByText('Create your first Team')).toBeVisible();
  await expect(host.getByRole('button',{name:'New Team',exact:true})).toBeEnabled();
  await expect(host.locator('form[data-sa-form="create"]')).toHaveCount(0);
  await expect(host.getByText('Dispatch manually')).toHaveCount(0);
  await expect(host.getByRole('navigation',{name:'Orchestration views'})).toBeVisible();
});

test('Team search keeps focus while the directory rerenders',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  // The reference first-use screen has no list controls until a Team exists.
  // Seed one through the same native preview journey before testing focus.
  const builder=await completeWizard(host,'Software Search Team');
  await builder.getByRole('button',{name:'Next'}).click();
  await builder.getByRole('button',{name:'Create Team (disabled)'}).click();
  const search=host.getByRole('searchbox',{name:'Search Teams'});
  await search.fill('So');
  await expect(search).toBeFocused();
  await search.press('f');
  await expect(search).toHaveValue('Sof');
});

test('five-step setup validates native bot identities and does not create a task',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  await host.getByRole('button',{name:'New Team',exact:true}).click();
  const builder=host.getByRole('region',{name:'Guided Team Builder'});
  await builder.getByRole('button',{name:'Next'}).click();
  await expect(builder.getByRole('alert')).toContainText('Choose a Team name');
  await builder.getByRole('textbox',{name:'Team name'}).fill('Evidence-first Team');
  await builder.getByRole('button',{name:'Next'}).click();
  await builder.getByRole('button',{name:'Next'}).click();
  await expect(builder.getByRole('alert')).toContainText('Choose one Coordinator and at least one Worker');
  await builder.getByRole('combobox',{name:'Coordinator'}).selectOption({label:'Scout'});
  await builder.locator('details[data-sa-multi="builderWorkers"] summary').click();
  await builder.locator('details[data-sa-multi="builderWorkers"]').getByRole('checkbox',{name:/Writer/}).check();
  await builder.locator('details[data-sa-multi="builderWorkers"]').getByRole('button',{name:'Done'}).click();
  await builder.getByRole('button',{name:'Next'}).click();
  await expect(builder).toContainText('Skill presence alone does not prove');
  await builder.getByRole('button',{name:'Next'}).click();
  await expect(builder.getByRole('radio',{name:/With Approval/})).toBeChecked();
});

test('With Approval Team persists its native execution mode and remains Off',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  const builder=await completeWizard(host,'Approval Delivery Team');
  await builder.getByRole('button',{name:'Next'}).click();
  await expect(builder).toContainText('With Approval');
  await builder.getByRole('button',{name:'Create Team (disabled)'}).click();
  await expect(host.getByRole('region',{name:'Guided Team Builder'})).toHaveCount(0);
  await openTeam(host,'Approval Delivery Team');
  await expect(host.getByText('With Approval · human acceptance')).toBeVisible();
  await host.locator('.sa-subtabs').getByRole('button',{name:'Execution and review'}).click();
  await expect(host.locator('form[data-sa-form="strategy-update"] input[value="approval"]')).toBeChecked();
  await expect(host.locator('form[data-sa-form="strategy-update"]')).toBeVisible();
});

test('Full Access wizard allows zero reviewers and configures native Full Access',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  const builder=await completeWizard(host,'Access Team','full');
  await expect(builder).toContainText('Configured reviewers are always invoked');
  await builder.getByRole('button',{name:'Next'}).click();
  await expect(builder).toContainText('Step 5 of 5');
  await builder.getByRole('button',{name:'Create Team (disabled)'}).click();
  await expect(host.getByRole('region',{name:'Guided Team Builder'})).toHaveCount(0);
  await openTeam(host,'Access Team');
  await expect(host).toContainText('Full Access');
  await expect(host.locator('.sa-team-policy'))
    .toContainText('Native Full Access; no separate WorkItem permission');
  await expect(host.locator('.sa-team-policy')).not.toContainText('Scoped write grants');
  await host.getByRole('button',{name:'Assign Demand',exact:true}).click();
  await expect(host.locator('.sa-admission-summary'))
    .toContainText('Native Full Access · no separate WorkItem grant');
  await expect(host.locator('.sa-admission-summary'))
    .toContainText('Off · zero reviewers allowed');
});

test('an enabled Team admits a Demand through the new screen and opens its native Run',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  const builder=await completeWizard(host,'Software Delivery');
  await builder.getByRole('button',{name:'Next'}).click();
  await builder.getByRole('button',{name:'Create Team (disabled)'}).click();
  await openTeam(host,'Software Delivery');
  await host.getByRole('button',{name:'Enable Team'}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm',exact:true}).click();
  await host.getByRole('button',{name:'Assign Demand',exact:true}).click();
  await expect(host.getByRole('heading',{name:'Assign a Demand'})).toBeVisible();
  await expect(host.getByRole('button',{name:'Start Demand'})).toBeEnabled();
  await expect(host.getByRole('combobox',{name:'Team for Demand'})).toHaveValue(
    await host.getByRole('combobox',{name:'Team for Demand'}).inputValue()
  );
  await host.getByRole('textbox',{name:'Task objective'}).fill('Fix issue and check native evidence');
  await host.getByRole('button',{name:'Start Demand'}).click();
  await expect(host.getByRole('region',{name:'Selected native Demand'}))
    .toContainText('Fix issue and check native evidence');
  await expect(host.getByRole('region',{name:'Selected native Demand'}))
    .toContainText('running');
  await expect(host.locator('form[data-sa-form="create"]')).toHaveCount(0);
});

test('a committed Demand with a failed Coordinator launch opens the durable Ticket',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{enabled:true,demandAdmission:'launchFailed'});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.getByRole('button',{name:'New Demand'}).click();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Inspect committed failed Demand');
  await host.getByRole('button',{name:'Start Demand'}).click();
  const selected=host.getByRole('region',{name:'Selected native Demand'});
  await expect(selected).toContainText('Inspect committed failed Demand');
  await expect(selected).toContainText('blocked');
  await expect(host).toContainText('Demand admitted; Coordinator launch failed.');
  const calls=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string}>}).saFixtureMutations);
  expect(calls.map(call=>call.command)).toEqual(['superagent_start_demand']);
});

test('precommit Demand denial retains the objective without a phantom Ticket',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{enabled:true,demandAdmission:'denied'});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.getByRole('button',{name:'New Demand'}).click();
  const objective=host.getByRole('textbox',{name:'Task objective'});
  await objective.fill('Keep the denied Demand draft');
  await host.getByRole('button',{name:'Start Demand'}).click();
  await expect(host).toContainText('Native admission denied before commit');
  await expect(objective).toHaveValue('Keep the denied Demand draft');
  await expect(host.getByRole('region',{name:'Selected native Demand'})).toHaveCount(0);
  const calls=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string}>}).saFixtureMutations);
  expect(calls).toEqual([]);
});

test('Demand preflight reads native manual eligibility without granting or starting work',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.getByRole('button',{name:'New Demand'}).click();
  await expect(host.locator('form[data-sa-form="run"]')).toContainText('existing native bot/chat permissions');
  await expect(host.getByRole('combobox',{name:'Native Demand test command'})).toHaveCount(0);
  await expect(host.locator('[name="initialAllowedPaths"]')).toHaveCount(0);
  const objective=host.getByRole('textbox',{name:'Task objective'});
  await objective.fill('Make an authorized source change');
  await host.getByRole('button',{name:'Review native preflight'}).click();
  const preview=host.getByRole('region',{name:'Native demand preflight'});
  await expect(preview).toContainText('Manual admission preview');
  await expect(preview).toContainText('Legacy manual runner cannot admit');
  await expect(preview).toContainText('not Full Access readiness');
  const evidence=await page.evaluate(()=>({
    reads:(window as unknown as {saFixtureReads:Array<{command:string;args:Record<string,unknown>}>}).saFixtureReads,
    mutations:(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations,
  }));
  expect(evidence.reads).toEqual([{
    command:'superagent_preflight',
    args:{orchestrationId:'team-1',objective:'Make an authorized source change',coordinated:true},
  }]);
  expect(evidence.mutations).toEqual([]);
  await objective.fill('Change the outcome');
  await expect(preview).toHaveCount(0);
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(preview).toContainText('Manual admission preview');
  expect(await page.evaluate(()=>(
    window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations.length)).toBe(0);
});

test('Run board separates navigation from task admission and retains Board/List options',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await expect(host.getByRole('heading',{name:'Demands / Runs',exact:true})).toBeVisible();
  await expect(host.getByRole('button',{name:'New Demand'})).toBeVisible();
  await expect(host.getByRole('region',{name:'All Demands across Teams'})).toBeVisible();
  await expect(host.locator('form[data-sa-form="run"]')).toHaveCount(0);
});

test('native Full Access mode does not modify Council settings',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page);
  await openTeam(host,'Native Team');
  await host.locator('.sa-subtabs').getByRole('button',{name:'Execution and review'}).click();
  const form=host.locator('form[data-sa-form="strategy-update"]');
  await form.getByRole('radio',{name:/Full Access/}).check();
  await form.getByRole('button',{name:'Save future-Team policy'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(host).toContainText('Full Access');
  const calls=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>})
      .saFixtureMutations);
  expect(calls.map(entry=>entry.command)).toEqual(['superagent_strategy_update']);
  expect(calls[0].args.expectedRevision).toBe(1);
  expect((calls[0].args.input as {executionMode:string}).executionMode).toBe('full');
});

test('switching Full Access back to With Approval leaves independent Council off',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{mode:'full'});
  await openTeam(host,'Native Team');
  await host.locator('.sa-subtabs').getByRole('button',{name:'Execution and review'}).click();
  const form=host.locator('form[data-sa-form="strategy-update"]');
  await form.getByRole('radio',{name:/With Approval/}).check();
  await form.getByRole('button',{name:'Save future-Team policy'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  const commands=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string}>}).saFixtureMutations.map(x=>x.command));
  expect(commands).toEqual(['superagent_strategy_update']);
  await expect(form.getByRole('radio',{name:/With Approval/})).toBeChecked();
});

test('native Full Access configuration accepts zero Council reviewers',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{reviewers:0});
  await openTeam(host,'Native Team');
  await host.locator('.sa-subtabs').getByRole('button',{name:'Execution and review'}).click();
  const form=host.locator('form[data-sa-form="strategy-update"]');
  await form.getByRole('radio',{name:/Full Access/}).check();
  await form.getByRole('button',{name:'Save future-Team policy'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  const calls=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string}>}).saFixtureMutations.map(x=>x.command));
  expect(calls).toEqual(['superagent_strategy_update']);
  await expect(form.getByRole('radio',{name:/Full Access/})).toBeChecked();
});

test('native run inspector opens the exact assigned bot conversation',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await expect(host.locator('[data-sa-open-demand="demand-1"]')).toBeVisible();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  await expect(host.getByRole('region',{name:'Selected native Demand'}))
    .toContainText('Fix the native example');
  await host.locator('[data-sa-inspect-assignment="attempt-1"]').click();
  await host.getByRole('button',{name:'Open Worker chat'}).click();
  const events=await page.evaluate(()=>
    (window as unknown as {saFixtureEvents:Array<{sessionId:string;botId:string;isCurrent:()=>boolean}>}).saFixtureEvents
      .map(({sessionId,botId,isCurrent})=>({sessionId,botId,current:isCurrent()})));
  expect(events).toEqual([{sessionId:'worker-session-1',botId:'worker',current:true}]);
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureEvents:Array<{isCurrent:()=>boolean}>}).saFixtureEvents[0].isCurrent())).toBe(false);
});

test('main host drops a bot chat request that goes stale while the navigation module loads',async({page})=>{
  let release!:()=>void, started!:()=>void;
  const gate=new Promise<void>(resolve=>{release=resolve;});
  const requested=new Promise<void>(resolve=>{started=resolve;});
  // superagent-ui statically imports the helper, so holding it also holds the lazy workspace
  // mount; the main-bound host and its event listener are already live.
  await page.route('**/src/superagent-member-chat-navigation.ts*',async route=>{started();await gate;await route.continue();});
  await page.route('**/src/preview-bots.ts*',async route=>{
    const response=await route.fetch();
    const source=await response.text();
    const marker=/switch\s*\(command\)\s*\{/;
    expect(source).toMatch(marker);
    await route.fulfill({response,body:source.replace(marker,`
      if (command==='bot_detail') {
        (window.__botDetailCalls??=[]).push(args.botId);
        if (args.botId==='current-bot') return {threads:[{channelId:'superagent',sessionId:'session-2'}]};
      }
      switch (command) {
    `)});
  });
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{await import('/src/preview-superagent.ts');});
  const bar=page.locator('.sidebar-bots-bar');
  if (await bar.getAttribute('aria-pressed')!=='true') await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const workspace=page.locator('#superagent-workspace');
  const host=workspace.locator('#superagent-host');
  await expect(workspace).toBeVisible();
  await expect(host).toHaveAttribute('data-chat-navigation-bound','true');
  await requested;
  const calls=()=>page.evaluate(()=>(window as unknown as {__botDetailCalls?:string[]}).__botDetailCalls??[]);

  await page.evaluate(()=>{
    (window as unknown as {saStaleCurrent:boolean}).saStaleCurrent=true;
    document.querySelector('#superagent-host')!.dispatchEvent(new CustomEvent('superagent-open-bot-chat',{
      detail:{botId:'stale-bot',sessionId:'stale-session',
        isCurrent:()=>(window as unknown as {saStaleCurrent:boolean}).saStaleCurrent},
    }));
  });
  await page.evaluate(()=>{(window as unknown as {saStaleCurrent:boolean}).saStaleCurrent=false;});
  await workspace.getByRole('button',{name:'Back to Bots'}).click();
  await expect(workspace).toBeHidden();
  release();
  await page.evaluate(async()=>{await import('/src/superagent-member-chat-navigation.ts');});
  expect(await calls()).toEqual([]);
  await expect(workspace).toBeHidden();

  // Positive control: a current request reaches the native thread read through the same handler.
  const reopened=await openWorkspace(page);
  await page.evaluate(()=>{
    document.querySelector('#superagent-host')!.dispatchEvent(new CustomEvent('superagent-open-bot-chat',{
      detail:{botId:'current-bot',sessionId:'session-2',isCurrent:()=>true},
    }));
  });
  await expect.poll(calls).toEqual(['current-bot']);
  await expect(reopened).toHaveAttribute('data-chat-navigation-bound','true');
  await expect(workspace).toBeHidden();
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id','session-2');
  expect(await calls()).toEqual(['current-bot']);
});

test('native activity expands older audit history from the selected Ticket',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,activityRows:55});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const activity=host.locator('.sa-activity-source').locator('xpath=..');
  await expect(activity).toContainText('checkpoint-055');
  await expect(activity).toContainText('checkpoint-006');
  await activity.locator('[data-sa-activity-filter]').fill('checkpoint-055');
  await expect(activity).toContainText('checkpoint-055');
  await activity.locator('[data-sa-activity-filter]').fill('checkpoint-001');
  await expect(activity).toContainText('No matching native events.');
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureActivityReads:Array<unknown>}).saFixtureActivityReads
  )).toEqual([]);
  await activity.getByRole('button',{name:/load older|older activity/i}).click();
  await expect(activity).toContainText('checkpoint-001');
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureActivityReads:Array<{args:Record<string,unknown>}>})
      .saFixtureActivityReads.map(read=>read.args)
  )).toEqual([{ticketId:'demand-1',limit:100}]);
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('native activity stops at 200 and keeps display mode and filter on Run refresh',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,activityRows:205});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const activity=host.locator('.sa-activity-source').locator('xpath=..');
  await expect(activity).toContainText('checkpoint-205');
  await activity.locator('[data-sa-activity-filter]').fill('checkpoint-1');
  await activity.getByRole('button',{name:'JSON'}).click();
  await activity.getByRole('button',{name:'Load older events (100)'}).click();
  await expect(activity).toContainText('checkpoint-106');
  await activity.getByRole('button',{name:'Load older events (200)'}).click();
  await expect(activity).toContainText('checkpoint-100');
  await activity.locator('[data-sa-activity-filter]').fill('');
  await expect(activity).toContainText('checkpoint-006');
  await expect(activity).not.toContainText('checkpoint-005');
  await expect(activity).toContainText('200 native events loaded');
  await expect(activity.locator('[data-sa-activity-mode="json"]')).toHaveAttribute('aria-pressed','true');
  await activity.locator('[data-sa-activity-filter]').fill('checkpoint-1');
  await expect(activity.locator('[data-sa-activity-filter]')).toHaveValue('checkpoint-1');
  await expect(activity.getByRole('button',{name:/Load older events|Retry older activity/})).toHaveCount(0);
  await page.evaluate(async()=>(window as unknown as {saFixtureRefresh:()=>Promise<void>}).saFixtureRefresh());
  await expect(activity.locator('.sa-audit-json')).toContainText('checkpoint-199');
  await expect(activity.locator('.sa-audit-json')).toContainText('checkpoint-100');
  const refreshedJson=await activity.locator('.sa-audit-json').innerText();
  expect(refreshedJson.indexOf('checkpoint-199')).toBeLessThan(refreshedJson.indexOf('checkpoint-100'));
  await expect(activity.locator('[data-sa-activity-mode="json"]')).toHaveAttribute('aria-pressed','true');
  await expect(activity.locator('[data-sa-activity-filter]')).toHaveValue('checkpoint-1');
  await expect(activity.getByRole('button',{name:'Compact'})).toBeVisible();
  await activity.getByRole('button',{name:'Compact'}).click();
  await page.evaluate(async()=>(window as unknown as {saFixtureRefresh:()=>Promise<void>}).saFixtureRefresh());
  await expect(activity.locator('[data-sa-activity-mode="compact"]')).toHaveAttribute('aria-pressed','true');
  await expect(activity.locator('[data-sa-activity-filter]')).toHaveValue('checkpoint-1');
  await expect(activity).toContainText('checkpoint-100');
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureActivityReads:Array<{args:Record<string,unknown>}>})
      .saFixtureActivityReads.map(read=>read.args)
  )).toEqual([
    {ticketId:'demand-1',limit:100},{ticketId:'demand-1',limit:200},
    {ticketId:'demand-1',limit:200},{ticketId:'demand-1',limit:200},
  ]);
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('native activity retries a failed scoped read',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,activityRows:55,activityFailsOnce:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  let activity=host.locator('.sa-activity-source').locator('xpath=..');
  await expect(activity.getByRole('button',{name:'Load older events (100)'})).toBeVisible();
  await activity.getByRole('button',{name:'Load older events (100)'}).click();
  await expect(activity.getByRole('alert')).toContainText('Temporary native activity read failure');
  await expect(activity).toContainText('50 native events loaded');
  await expect(activity).toContainText('checkpoint-006');
  await expect(activity).not.toContainText('checkpoint-001');
  await expect(activity.getByRole('button',{name:'Retry loading older activity'})).toBeVisible();
  await activity.getByRole('button',{name:'Retry loading older activity'}).click();
  await expect(activity).toContainText('checkpoint-001');
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  activity=host.locator('.sa-activity-source').locator('xpath=..');
  await activity.getByRole('button',{name:'Load older events (100)'}).click();
  await expect(activity).toContainText('checkpoint-001');
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureActivityReads:Array<{args:Record<string,unknown>}>})
      .saFixtureActivityReads.map(read=>read.args)
  )).toEqual([
    {ticketId:'demand-1',limit:100},{ticketId:'demand-1',limit:100},
    {ticketId:'demand-1',limit:100},
  ]);
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('native activity pagination preserves keyboard focus through pending, retry and the 200-event limit',async({page,baseURL})=>{
  const origin=new URL(baseURL!).origin;
  await page.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.routeWebSocket('**/*',socket=>{
    const url=new URL(socket.url()),local=new URL(origin);
    if(url.hostname===local.hostname && url.port===local.port)socket.connectToServer();
    else socket.close();
  });
  await page.goto('/?bots=sample');
  await expect(page.locator('#boot-prompt')).toHaveCount(0);
  await expect(page.locator('#prompt')).toBeVisible();
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,activityRows:205,
    activityDeferFirst:true,activityFailOnRead:2});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const activity=host.locator('.sa-activity-source').locator('xpath=..');
  await expect(activity).toContainText('50 native events loaded');
  await expect(activity).toContainText('checkpoint-156');
  await expect(activity).not.toContainText('checkpoint-155');
  await activity.locator('[data-sa-activity-filter]').fill('checkpoint-1');

  // Keyboard activation exposes the pending status while the first page is deferred.
  const load100=activity.getByRole('button',{name:'Load older events (100)'});
  await load100.focus();
  await page.keyboard.press('Enter');
  await expect(activity.getByRole('status')).toContainText('latest 50 snapshot remains visible');
  const pendingFocusRetained=await activity.evaluate(element=>element.contains(document.activeElement));
  await page.evaluate(()=>(window as unknown as {saFixtureResolveActivity:()=>void}).saFixtureResolveActivity());
  await expect(activity).toContainText('100 native events loaded');
  await expect(activity).toContainText('checkpoint-106');
  await expect(activity).not.toContainText('checkpoint-105');

  const successFocusRetained=await activity.locator('[data-sa-activity-filter]').evaluate(
    element=>document.activeElement===element);
  await activity.getByRole('button',{name:'Load older events (200)'}).focus();
  await page.keyboard.press('Enter');
  await expect(activity.getByRole('alert')).toContainText('Temporary native activity read failure');
  await expect(activity.locator('[data-sa-activity-filter]')).toHaveValue('checkpoint-1');
  await expect(activity).toContainText('50 native events loaded');
  await expect(activity).toContainText('checkpoint-156');
  await expect(activity).not.toContainText('checkpoint-106');
  const retry=activity.getByRole('button',{name:'Retry loading older activity'});
  await expect(retry).toBeVisible();
  const retryFocusRetained=await retry.evaluate(element=>document.activeElement===element);
  await retry.focus();
  await page.keyboard.press('Enter');
  await expect(activity).toContainText('200 native events loaded');
  await expect(activity.locator('[data-sa-activity-filter]')).toHaveValue('checkpoint-1');
  await expect(activity.getByRole('button',{name:/Load older events|Retry loading older activity/})).toHaveCount(0);
  const finalFocusRetained=await activity.locator('[data-sa-activity-filter]').evaluate(
    element=>document.activeElement===element);
  await activity.locator('[data-sa-activity-filter]').fill('');
  await expect(activity).toContainText('checkpoint-006');
  await expect(activity).not.toContainText('checkpoint-005');
  expect({pendingFocusRetained,successFocusRetained,retryFocusRetained,finalFocusRetained}).toEqual({
    pendingFocusRetained:true,successFocusRetained:true,retryFocusRetained:true,finalFocusRetained:true,
  });
  expect(await page.evaluate(()=>(window as unknown as {
    saFixtureActivityReads:Array<{args:Record<string,unknown>}>
  }).saFixtureActivityReads.map(read=>read.args))).toEqual([
    {ticketId:'demand-1',limit:100},{ticketId:'demand-1',limit:200},{ticketId:'demand-1',limit:200},
  ]);
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('native activity deferred pagination preserves deliberate outside focus',async({page,baseURL})=>{
  const origin=new URL(baseURL!).origin;
  await page.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.routeWebSocket('**/*',socket=>{
    const url=new URL(socket.url()),local=new URL(origin);
    if(url.hostname===local.hostname && url.port===local.port)socket.connectToServer();
    else socket.close();
  });
  await page.goto('/?bots=sample');
  await expect(page.locator('#boot-prompt')).toHaveCount(0);
  await expect(page.locator('#prompt')).toBeVisible();
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,activityRows:205,activityDeferFirst:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const activity=host.locator('.sa-activity-source').locator('xpath=..');
  await activity.getByRole('button',{name:'Load older events (100)'}).focus();
  await page.keyboard.press('Enter');
  await expect(activity.getByRole('status')).toContainText('latest 50 snapshot remains visible');
  const outside=host.getByRole('button',{name:'Teams',exact:true});
  await outside.focus();
  await expect(outside).toBeFocused();
  await page.evaluate(()=>(window as unknown as {saFixtureResolveActivity:()=>void}).saFixtureResolveActivity());
  await expect(activity).toContainText('100 native events loaded');
  await expect(outside).toBeFocused();
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('native activity pagination does not reclaim focus after moving away and back to the filter',async({page,baseURL})=>{
  const origin=new URL(baseURL!).origin;
  await page.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.routeWebSocket('**/*',socket=>{
    const url=new URL(socket.url()),local=new URL(origin);
    if(url.hostname===local.hostname && url.port===local.port)socket.connectToServer();
    else socket.close();
  });
  await page.goto('/?bots=sample');
  await expect(page.locator('#boot-prompt')).toHaveCount(0);
  await expect(page.locator('#prompt')).toBeVisible();
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,activityRows:205,activityDeferFirst:true,activityFailOnRead:1});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const activity=host.locator('.sa-activity-source').locator('xpath=..');
  await activity.getByRole('button',{name:'Load older events (100)'}).focus();
  await page.keyboard.press('Enter');
  await expect(activity.getByRole('status')).toBeVisible();
  const outside=host.getByRole('button',{name:'Teams',exact:true});
  await outside.focus();
  await activity.locator('[data-sa-activity-filter]').focus();
  await page.evaluate(()=>(window as unknown as {saFixtureResolveActivity:()=>void}).saFixtureResolveActivity());
  await expect(activity.getByRole('alert')).toContainText('Temporary native activity read failure');
  await expect(activity.locator('[data-sa-activity-filter]')).toBeFocused();
  await expect(activity.getByRole('button',{name:'Retry loading older activity'})).not.toBeFocused();
});

test('native activity drops a deferred response after leaving the selected Run',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,activityRows:55,activityDeferFirst:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  let activity=host.locator('.sa-activity-source').locator('xpath=..');
  await expect(activity.getByRole('button',{name:'Load older events (100)'})).toBeVisible();
  await activity.getByRole('button',{name:'Load older events (100)'}).click();
  await expect(activity.getByRole('status')).toContainText('latest 50 snapshot remains visible');
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  activity=host.locator('.sa-activity-source').locator('xpath=..');
  await expect(activity).toContainText('50 native events loaded');
  await expect(activity).toContainText('checkpoint-006');
  await expect(activity).not.toContainText('checkpoint-001');
  await page.evaluate(()=>(window as unknown as {saFixtureResolveActivity:()=>void}).saFixtureResolveActivity());
  await expect(activity).toContainText('50 native events loaded');
  await expect(activity).toContainText('checkpoint-006');
  await expect(activity).not.toContainText('checkpoint-001');
  await expect(activity.getByRole('status')).toHaveCount(0);
  expect(await page.evaluate(()=>(window as unknown as {
    saFixtureActivityReads:Array<{args:Record<string,unknown>}>
  }).saFixtureActivityReads.map(read=>read.args))).toEqual([{ticketId:'demand-1',limit:100}]);
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('returning from a native run worker chat restores the exact fresh attempt and focus',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const opener=host.locator('[data-sa-inspect-assignment="attempt-1"]');
  await opener.click();
  const inspector=host.getByRole('region',{name:'Native assignment inspector'});
  const chat=inspector.getByRole('button',{name:'Open Worker chat'});
  await chat.click();
  expect(await page.evaluate(()=>typeof (window as unknown as {
    saFixtureEvents:Array<{rememberReturn?:()=>void}>;
  }).saFixtureEvents.at(-1)?.rememberReturn)).toBe('function');
  await page.evaluate(async()=>{
    const fixture=window as unknown as {
      saFixtureEvents:Array<{rememberReturn?:()=>void}>;saFixtureRefresh:()=>Promise<void>;
    };
    fixture.saFixtureEvents.at(-1)?.rememberReturn?.();
    const host=document.querySelector<HTMLElement>('#sa-v2-fixture')!;
    host.hidden=true;
    host.hidden=false;
    await fixture.saFixtureRefresh();
  });
  await expect(host.getByRole('region',{name:'Selected native Demand'}))
    .toContainText('Fix the native example');
  await expect(host.locator('[data-sa-inspect-assignment="attempt-1"]')).toHaveAttribute('aria-expanded','true');
  await expect(host.getByRole('region',{name:'Native assignment inspector'})).toBeVisible();
  await expect(host.getByRole('region',{name:'Native assignment inspector'})
    .getByRole('button',{name:'Open Worker chat'})).toBeFocused();
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<unknown>}).saFixtureMutations)).toEqual([]);
});

test('native run chat return ignores a stale callback after leaving the Run',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  await host.locator('[data-sa-inspect-assignment="attempt-1"]').click();
  await host.getByRole('region',{name:'Native assignment inspector'})
    .getByRole('button',{name:'Open Worker chat'}).click();
  expect(await page.evaluate(()=>typeof (window as unknown as {
    saFixtureEvents:Array<{rememberReturn?:()=>void}>;
  }).saFixtureEvents.at(-1)?.rememberReturn)).toBe('function');
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  await page.evaluate(async()=>{
    const fixture=window as unknown as {
      saFixtureEvents:Array<{rememberReturn?:()=>void;isCurrent:()=>boolean}>;
      saFixtureRefresh:()=>Promise<void>;
    };
    const event=fixture.saFixtureEvents.at(-1);
    if (typeof event?.rememberReturn!=='function' || event.isCurrent())
      throw Error('Expected a stale run chat return callback');
    event.rememberReturn();
    await fixture.saFixtureRefresh();
  });
  await expect(host.getByRole('region',{name:'Selected native Demand'}))
    .toContainText('Fix the native example');
  await expect(host.locator('[data-sa-inspect-assignment="attempt-1"]')).toHaveAttribute('aria-expanded','false');
  await expect(host.getByRole('region',{name:'Native assignment inspector'})).toHaveCount(0);
  expect(await page.evaluate(()=>(document.querySelector<HTMLElement>('#sa-v2-fixture')?.dataset.memberHistoryRestored)))
    .toBeUndefined();
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<unknown>}).saFixtureMutations)).toEqual([]);
});

test('native run chat return does not restore an assignment missing from the fresh snapshot',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  await host.locator('[data-sa-inspect-assignment="attempt-1"]').click();
  await host.getByRole('region',{name:'Native assignment inspector'})
    .getByRole('button',{name:'Open Worker chat'}).click();
  await page.evaluate(async()=>{
    const fixture=window as unknown as {
      saFixtureEvents:Array<{rememberReturn?:()=>void;isCurrent:()=>boolean}>;
      saFixtureOmitRunAssignment:()=>void;saFixtureRefresh:()=>Promise<void>;
    };
    const event=fixture.saFixtureEvents.at(-1);
    if (typeof event?.rememberReturn!=='function' || !event.isCurrent())
      throw Error('Expected a current run chat return callback');
    event.rememberReturn();
    fixture.saFixtureOmitRunAssignment();
    await fixture.saFixtureRefresh();
  });
  await expect(host.getByRole('region',{name:'Selected native Demand'}))
    .toContainText('Fix the native example');
  await expect(host.locator('[data-sa-inspect-assignment="attempt-1"]')).toHaveCount(0);
  await expect(host.getByRole('region',{name:'Native assignment inspector'})).toHaveCount(0);
  expect(await page.evaluate(()=>(document.querySelector<HTMLElement>('#sa-v2-fixture')?.dataset.memberHistoryRestored)))
    .toBeUndefined();
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<unknown>}).saFixtureMutations)).toEqual([]);
});

test('closing a native assignment returns focus to the exact attempt trigger',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const opener=host.locator('[data-sa-inspect-assignment="attempt-1"]');
  await opener.focus();
  await page.keyboard.press('Enter');
  const inspector=host.getByRole('region',{name:'Native assignment inspector'});
  await expect(inspector).toBeVisible();
  await expect(opener).toHaveAttribute('aria-expanded','true');
  await expect(opener).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(inspector.getByRole('button',{name:'Open Worker chat'})).toBeFocused();
  await page.keyboard.press('Tab');
  const close=inspector.getByRole('button',{name:'Close attempt'});
  await expect(close).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(inspector).toHaveCount(0);
  await expect(opener).toHaveAttribute('aria-expanded','false');
  await expect(opener).toBeFocused();
});

test('closing a graph-opened assignment returns focus to its graph trigger',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  await host.getByRole('button',{name:'Inspect graph'}).click();
  const opener=host.getByRole('button',{name:'Inspect graph attempt 1'});
  await expect(opener).toBeVisible();
  await opener.focus();
  await page.keyboard.press('Enter');
  const inspector=host.getByRole('region',{name:'Native assignment inspector'});
  const attemptTrigger=host.locator('[data-sa-inspect-assignment="attempt-1"]');
  await expect(inspector).toBeVisible();
  await expect(attemptTrigger).toHaveAttribute('aria-expanded','true');
  await expect(inspector).toBeFocused();
  const close=inspector.getByRole('button',{name:'Close attempt'});
  await close.focus();
  await page.keyboard.press('Enter');
  await expect(inspector).toHaveCount(0);
  await expect(attemptTrigger).toHaveAttribute('aria-expanded','false');
  await expect(opener).toBeFocused();
});

test('a native child WorkItem opens its own bot session, not a separate SuperAgent chat',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  await host.getByRole('button',{name:'Inspect WorkItems'}).click();
  await host.getByRole('button',{name:'Open Worker chat'}).click();
  await expect.poll(async()=>page.evaluate(()=>
    (window as unknown as {saFixtureEvents:unknown[]}).saFixtureEvents.length)).toBe(1);
  const events=await page.evaluate(()=>
    (window as unknown as {saFixtureEvents:Array<{sessionId:string;botId:string;isCurrent:()=>boolean}>}).saFixtureEvents
      .map(({sessionId,botId,isCurrent})=>({sessionId,botId,current:isCurrent()})));
  expect(events).toEqual([{sessionId:'child-session-1',botId:'worker',current:true}]);
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  expect(await page.evaluate(()=>
    (window as unknown as {saFixtureEvents:Array<{isCurrent:()=>boolean}>}).saFixtureEvents[0].isCurrent())).toBe(false);
});

test('review inbox shows pending Council as pending, not as accepted evidence',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,ticketState:'waiting_review'});
  await host.getByRole('button',{name:'Review inbox'}).click();
  await expect(host.getByRole('region',{name:'Cross-Team native review inbox'}))
    .toContainText('Awaiting native Council (not approved)');
  await expect(host.getByRole('button',{name:'Accept evidence'})).toHaveCount(0);
});

test('Run inspector presents only the adapter-reported task-bound Council receipt',async({page})=>{
  await page.goto('/?bots=sample');
  const approved={nativeStatus:'passed',nativeRound:3,nativeStale:false,
    nativePassVerified:true,ticketArtifactBound:true,nativeApproved:true,
    approvalReceipt:{verdict:'approved',approved:true,cycleId:'synthetic-cycle-3',
      councilArtifactRevision:'synthetic-artifact-3'}};
  const cases=[
    {name:'unbound passed observation',observation:{...approved,ticketArtifactBound:false,
      nativeApproved:false,approvalReceipt:undefined},status:'passed',expected:'No current task-bound Council receipt reported'},
    {name:'stale approval record',observation:{...approved,nativeStale:true},status:'passed',
      expected:'No current task-bound Council receipt reported'},
    {name:'inconsistent approval flag',observation:{...approved,nativeApproved:false},status:'passed',
      expected:'No current task-bound Council receipt reported'},
    {name:'inconsistent missing receipt',observation:{...approved,approvalReceipt:undefined},status:'passed',
      expected:'No current task-bound Council receipt reported'},
    {name:'inconsistent false-approved verdict',observation:{...approved,nativeApproved:false,
      approvalReceipt:{...approved.approvalReceipt,approved:false}},status:'passed',
      expected:'No current task-bound Council receipt reported'},
    ...(['limit','fixing'] as const).map((status,index)=>({
      name:'reported not_approved:'+status+' receipt',status,
      observation:{...approved,nativeStatus:status,nativePassVerified:false,nativeApproved:false,
        approvalReceipt:{...approved.approvalReceipt,verdict:'not_approved:'+status,approved:false,
          cycleId:'synthetic-negative-cycle-'+(index+1),councilArtifactRevision:''}},
      expected:'Adapter-reported current task-bound Council receipt: not_approved:'+status+
        ' · Cycle synthetic-negative-cycle-'+(index+1),
    })),
    {name:'absent receipt',observation:{...approved,ticketArtifactBound:false,nativeApproved:false,
      approvalReceipt:undefined},status:'passed',expected:'No current task-bound Council receipt reported'},
  ] as const;
  const host=await mountNativeFixture(page,{withTicket:true,ticketState:'waiting_approval',
    councilObservation:approved});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const details=host.getByRole('region',{name:'Selected native Demand'});
  const council=details.getByRole('note',{name:'Native Council observation'});
  await expect(council).toContainText('Adapter-reported current task-bound Council receipt: approved');
  await expect(council).toContainText('synthetic-cycle-3');
  await expect(council).toContainText('synthetic-artifact-3');
  await expect(council).toContainText('Native team status: passed · Round 3');
  await expect(details.getByRole('button',{name:'Accept evidence'})).toBeDisabled();
  for(const item of cases){
    await page.evaluate(observation=>{
      (window as unknown as {saFixtureCouncilObservation:(value:unknown)=>void})
        .saFixtureCouncilObservation(observation);
    },item.observation);
    await details.getByRole('button',{name:'Refresh',exact:true}).click({timeout:1500});
    await expect(council, item.name).toContainText(item.expected,{timeout:1500});
    await expect(council, item.name).toContainText('Native team status: '+item.status+' · Round 3');
    await expect(council).not.toContainText('Adapter-reported current task-bound Council receipt: approved');
    await expect(council).not.toContainText('synthetic-cycle-3');
    await expect(council).not.toContainText('synthetic-artifact-3');
    if(item.name.startsWith('reported not_approved:'))
      await expect(council).not.toContainText('Reviewed artifact');
    await expect(details.getByRole('button',{name:'Accept evidence'})).toBeDisabled();
  }
  const state=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string}>;
  }).saFixtureMutations);
  expect(state).toEqual([]);
});

test('Team tasks board shows only its own native Demands and per-Demand WorkItems',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  await expect(team).toBeVisible();
  await expect(team).toContainText('Fix the native example');
  await expect(team).not.toContainText('Private demand from another Team');
  await expect(host.locator('.sa-subtabs').getByRole('button',{name:'Demands & Tasks'}))
    .toHaveAttribute('aria-current','page');
  await team.locator('[data-sa-team-demand-tasks="demand-1"]').click();
  await expect(team.getByRole('region',{name:'Demand task timeline'}))
    .toContainText('Implement isolated native WorkItem');
  await expect(team.getByRole('region',{name:'Demand task timeline'}))
    .toContainText('Worker: Worker');
  const queries=await page.evaluate(()=>
    (window as unknown as {saFixtureDemandQueries:Array<Record<string,unknown>>})
      .saFixtureDemandQueries);
  expect(queries.some(q=>q.orchestrationId==='team-1' && q.archived===false)).toBe(true);
  await team.getByRole('button',{name:'Open full Demand timeline'}).click();
  const details=host.getByRole('region',{name:'Selected native Demand'});
  await expect(details).toContainText('Fix the native example');
  await details.getByRole('button',{name:'Back to Team Tasks'}).click();
  await expect(host.getByRole('region',{name:'Team Demands and Tasks'})).toBeVisible();
});

test('UX17 failed Team task refresh shows scoped failure and retries',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{
    withTicket:true,withOtherTeam:true,teamDemandFailOnRead:2,
  });
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  const teamDemandCards=team.locator('.sa-demand-card[data-sa-demand-team="team-1"]');
  await expect(teamDemandCards).toHaveCount(1);
  await expect(team).toContainText('Fix the native example');
  await expect(team).not.toContainText('Private demand from another Team');
  const selectedTeamQueries=()=>page.evaluate(()=>(window as unknown as {
    saFixtureDemandQueries:Array<Record<string,unknown>>;
  }).saFixtureDemandQueries.filter(query=>
    query.orchestrationId==='team-1' && query.archived===false));
  expect(await selectedTeamQueries()).toHaveLength(1);

  const refresh=team.getByRole('button',{name:'Refresh Team Tasks',exact:true});
  await refresh.click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(host.getByRole('alert'))
    .toHaveText('Synthetic native Team Demand refresh failure');
  expect(await selectedTeamQueries()).toHaveLength(2);
  await expect(teamDemandCards).toHaveCount(0);
  await expect(team).not.toContainText('Fix the native example');
  const status=team.getByRole('status');
  await expect(status).toContainText("Could not load this Team's native Demands.");
  await expect(status).not.toContainText('Loading');
  await expect(refresh).toBeVisible();
  await expect(refresh).toBeEnabled();

  await refresh.click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(teamDemandCards).toHaveCount(1);
  await expect(team).toContainText('Fix the native example');
  await expect(team).not.toContainText('Private demand from another Team');
  await expect(team.getByRole('status')).toContainText('1 Team Demands loaded.');
  expect(await selectedTeamQueries()).toHaveLength(3);
  const mutations=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>;
  }).saFixtureMutations);
  expect(mutations).toEqual([]);
});

test('UX17 failed Team task refresh clears its status when archive scope changes',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,teamDemandFailOnRead:2});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  const refresh=team.getByRole('button',{name:'Refresh Team Tasks',exact:true});
  await refresh.click();
  await expect(host.getByRole('alert'))
    .toHaveText('Synthetic native Team Demand refresh failure');
  await expect(team.getByRole('status'))
    .toHaveText("Could not load this Team's native Demands.");

  await team.getByRole('button',{name:'Archived (restore)'}).click();
  await expect(team.getByRole('status')).toContainText('0 Team Demands loaded.');
  await expect(team.getByRole('status'))
    .not.toContainText("Could not load this Team's native Demands.");
});

test('UX17 failed Team task refresh clears its status when Team changes',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{
    withTicket:true,withOtherTeam:true,teamDemandFailOnRead:2,
  });
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  await team.getByRole('button',{name:'Refresh Team Tasks',exact:true}).click();
  await expect(team.getByRole('status'))
    .toHaveText("Could not load this Team's native Demands.");

  await host.getByRole('button',{name:'All Teams'}).click();
  await host.locator('[data-sa-team-tasks="team-2"]').click();
  const otherTeam=host.getByRole('region',{name:'Team Demands and Tasks'});
  await expect(otherTeam).toContainText('Private demand from another Team');
  await expect(otherTeam.getByRole('status')).toContainText('1 Team Demands loaded.');
  await expect(otherTeam.getByRole('status'))
    .not.toContainText("Could not load this Team's native Demands.");
});

test('Team task timeline reports a failed native WorkItem read and retries it',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,demandPlanFailsOnce:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  await team.locator('[data-sa-team-demand-tasks="demand-1"]').click();
  await expect(host).toHaveAttribute('aria-busy','false');
  const timeline=team.getByRole('region',{name:'Demand task timeline'});
  await expect(timeline).not.toContainText('Loading native WorkItems…');
  await expect(timeline).toContainText('Could not load native WorkItems.');
  await expect(host.getByRole('alert')).toContainText('Temporary native WorkItem read failure');
  await timeline.getByRole('button',{name:'Retry WorkItems'}).click();
  await expect(timeline).toContainText('Implement isolated native WorkItem');
  const reads=await page.evaluate(()=>(window as unknown as {
    saFixtureReads:Array<{command:string;args:Record<string,unknown>}>
  }).saFixtureReads.filter(read=>read.command==='superagent_demand_plan'));
  expect(reads).toHaveLength(2);
  expect(reads.every(read=>read.args.ticketId==='demand-1')).toBe(true);
  const mutations=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>
  }).saFixtureMutations);
  expect(mutations).toEqual([]);
});

for(const moveFocus of [false,true]){
  test(`Team WorkItem status stays scoped through delayed failure and keyboard retry (${moveFocus?'outside focus retained':'timeline focus restored'})`,async({page})=>{
  await page.goto('/?bots=sample');
  await expect(page.locator('#boot-prompt')).toHaveCount(0);
  await expect(page.locator('#prompt')).toBeVisible();
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true,demandPlanDeferFirst:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  const taskButton=team.locator('[data-sa-team-demand-tasks="demand-1"]:not([data-sa-retry-team-plan])');
  await taskButton.press('Enter');
  await expect(host).toHaveAttribute('aria-busy','true');
  const timeline=team.getByRole('region',{name:'Demand task timeline'});
  const status=timeline.getByRole('status');
  await expect(status).toHaveText('Loading native WorkItems…');
  await expect(taskButton).toHaveAttribute('aria-expanded','true');
  await expect(timeline).not.toContainText('No native WorkItem plan has been issued');
  await page.evaluate(()=>(window as unknown as {
    saFixtureFailDemandPlanFirst:(message:string)=>void;
  }).saFixtureFailDemandPlanFirst('Temporary delayed native WorkItem read failure'));
  await expect(status).toHaveText('Could not load native WorkItems.');
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(host.getByRole('alert')).toContainText('Temporary delayed native WorkItem read failure');
  await expect(timeline).not.toContainText('No native WorkItem plan has been issued');
  const retry=timeline.getByRole('button',{name:'Retry WorkItems'});
  await expect(retry).toBeFocused();
  await retry.press('Enter');
  await expect(status).toHaveText('Loading native WorkItems…');
  await expect(host).toHaveAttribute('aria-busy','true');
  if(moveFocus){
    await page.evaluate(()=>{
      const control=document.createElement('button');
      control.id='outside-workitem-focus';control.textContent='Unrelated control';
      document.body.append(control);control.focus();
    });
    await expect(page.locator('#outside-workitem-focus')).toBeFocused();
  }
  await page.evaluate(()=>(window as unknown as {saFixtureFinishDemandPlanRetry:()=>void}).saFixtureFinishDemandPlanRetry());
  await expect(timeline).toContainText('Implement isolated native WorkItem');
  await expect(status).toHaveText('1 native WorkItem loaded.');
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(taskButton).toHaveAttribute('aria-expanded','true');
  await expect(timeline).not.toContainText('No native WorkItem plan has been issued');
  if(moveFocus)await expect(page.locator('#outside-workitem-focus')).toBeFocused();
  else await expect(taskButton).toBeFocused();
  const reads=await page.evaluate(()=>(window as unknown as {
    saFixtureReads:Array<{command:string;args:Record<string,unknown>}>
  }).saFixtureReads.filter(read=>read.command==='superagent_demand_plan'));
  expect(reads).toHaveLength(2);
  expect(reads.every(read=>read.args.ticketId==='demand-1')).toBe(true);
  const mutations=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>
  }).saFixtureMutations);
  expect(mutations).toEqual([]);
});
}

test('hiding a failed Team task timeline does not retry its native WorkItem read',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,demandPlanFailsOnce:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  await team.locator('[data-sa-team-demand-tasks="demand-1"]').click();
  const timeline=team.getByRole('region',{name:'Demand task timeline'});
  await expect(timeline).toContainText('Could not load native WorkItems.');
  await team.getByRole('button',{name:'Tasks (Hide)'}).click();
  await expect(timeline).toHaveCount(0);
  const reads=()=>page.evaluate(()=>(window as unknown as {
    saFixtureReads:Array<{command:string;args:Record<string,unknown>}>
  }).saFixtureReads.filter(read=>read.command==='superagent_demand_plan'));
  expect(await reads()).toHaveLength(1);
  await team.getByRole('button',{name:'Tasks (View)'}).click();
  await expect(timeline).toContainText('Implement isolated native WorkItem');
  expect(await reads()).toHaveLength(2);
  const mutations=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>
  }).saFixtureMutations);
  expect(mutations).toEqual([]);
});

test('Close evidence returns from a full Run to the global Demands board',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).press('Enter');
  const board=host.getByRole('region',{name:'All Demands across Teams'});
  await expect(board).toBeVisible();
  await board.locator('[data-sa-open-demand="demand-1"]').press('Enter');
  const run=host.getByRole('region',{name:'Selected native Demand'});
  await expect(run).toContainText('Fix the native example');
  await run.getByRole('button',{name:'View evidence'}).press('Enter');
  const evidence=run.getByRole('region',{name:'Ticket evidence'});
  await expect(evidence).toBeVisible();
  await evidence.getByRole('button',{name:'Close evidence'}).press('Enter');
  await expect(board).toBeVisible();
  await expect(board).toContainText('Fix the native example');
  await expect(run).toHaveCount(0);
  await expect(host.getByRole('region',{name:'Team Demands and Tasks'})).toHaveCount(0);
  await expect(host.getByText('Open a native Demand from Demands / Runs.',{exact:true}))
    .toHaveCount(0);
  const mutations=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string}>;
  }).saFixtureMutations);
  expect(mutations).toEqual([]);
});

for(const layout of ['Board','List'] as const){
 test(`Keyboard Close evidence restores focus to the originating Team Demand timeline (${layout})`,async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true});
  const teamButton=host.locator('[data-sa-team-tasks="team-1"]');
  await teamButton.focus();
  await teamButton.press('Enter');
  const board=host.getByRole('region',{name:'Team Demands and Tasks'});
  await expect(board).toBeVisible();
  const presentation=board.getByRole('group',{name:'Team Demand presentation'});
  const choice=presentation.getByRole('button',{name:layout,exact:true});
  await choice.press('Enter');
  await expect(choice).toHaveAttribute('aria-pressed','true');
  const taskButton=board.locator('[data-sa-team-demand-tasks="demand-1"]');
  await taskButton.focus();
  await taskButton.press('Enter');
  const task=board.getByRole('region',{name:'Demand task timeline'});
  await expect(task).toBeVisible();
  const origin=task.getByRole('button',{name:'Open full Demand timeline'});
  await origin.focus();
  await origin.press('Enter');
  const run=host.getByRole('region',{name:'Selected native Demand'});
  await expect(run).toContainText('Fix the native example');
  const viewEvidence=run.getByRole('button',{name:'View evidence'});
  await viewEvidence.focus();
  await viewEvidence.press('Enter');
  const evidence=run.getByRole('region',{name:'Ticket evidence'});
  await expect(evidence).toBeVisible();
  const closeEvidence=evidence.getByRole('button',{name:'Close evidence'});
  await closeEvidence.focus();
  await closeEvidence.press('Enter');
  await expect(board).toBeVisible();
  await expect(board).toContainText('Fix the native example');
  await expect(run).toHaveCount(0);
  await expect(board.locator('[data-sa-team-demand-tasks="demand-1"]')).toHaveAttribute('aria-expanded','true');
  await expect(choice).toHaveAttribute('aria-pressed','true');
  await expect(board.getByRole('button',{name:'Open full Demand timeline'})).toBeFocused();
  await expect(board.getByRole('button',{name:'Open demand',exact:true})).not.toBeFocused();
  await expect(host.getByText('Open a native Demand from Demands / Runs.',{exact:true}))
    .toHaveCount(0);
  const mutations=await page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string}>;
  }).saFixtureMutations);
  expect(mutations).toEqual([]);
});
}

test('Delete Demand cancels an active native Ticket and archives it reversibly',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  await team.getByRole('button',{name:'Delete Demand'}).click();
  const confirmation=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
  await expect(confirmation).toContainText('reversible archive');
  await confirmation.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  const first=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>})
      .saFixtureMutations);
  expect(first.map(x=>x.command)).toEqual([
    'superagent_stop','superagent_archive_demand',
  ]);
  expect(first[0].args).toEqual({ticketId:'demand-1',expectedRevision:2});
  expect(first[1].args).toEqual({ticketId:'demand-1',expectedRevision:3});
  await expect(team).not.toContainText('Fix the native example');
  await team.getByRole('button',{name:'Archived (restore)'}).click();
  await expect(team.getByRole('button',{name:'Restore Demand'})).toBeVisible();
  await team.getByRole('button',{name:'Restore Demand'}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(team).toContainText('Fix the native example');
  await team.getByRole('button',{name:'Active Demands'}).click();
  await expect(team).toContainText('Fix the native example');
  const all=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string}>})
      .saFixtureMutations.map(x=>x.command));
  expect(all).toEqual(['superagent_stop','superagent_archive_demand',
    'superagent_restore_demand']);
  expect(all).not.toContain('superagent_start_demand');
});

test('Delete Demand keeps a stopped Demand visible until its provider settles',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,archiveProviderUnsettled:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  const mutations=()=>page.evaluate(()=>(window as unknown as {
    saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>
  }).saFixtureMutations);
  const confirmDelete=async()=>{
    await team.getByRole('button',{name:'Delete Demand'}).click();
    await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
      .getByRole('button',{name:'Confirm',exact:true}).click();
    await expect(host).toHaveAttribute('aria-busy','false');
  };
  await confirmDelete();
  await expect(host.getByRole('alert')).toContainText('Demand was cancelled but not archived: Demand provider has not settled');
  await expect(team).toContainText('Fix the native example');
  await expect(team).toContainText('stopped');
  expect(await mutations()).toEqual([
    {command:'superagent_stop',args:{ticketId:'demand-1',expectedRevision:2}},
  ]);
  await page.evaluate(()=>(window as unknown as {saFixtureSettleArchiveProvider:()=>void})
    .saFixtureSettleArchiveProvider());
  // Settlement itself is not permission to retry or launch work.
  await expect(team).toContainText('Fix the native example');
  expect(await mutations()).toHaveLength(1);
  await confirmDelete();
  await expect(team).not.toContainText('Fix the native example');
  expect(await mutations()).toEqual([
    {command:'superagent_stop',args:{ticketId:'demand-1',expectedRevision:2}},
    {command:'superagent_archive_demand',args:{ticketId:'demand-1',expectedRevision:3}},
  ]);
});

test('Cancel Demand is available in its Team board, not only the global board',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  await team.getByRole('button',{name:'Cancel Demand'}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(team).toContainText('stopped');
  await expect(team.getByRole('button',{name:'Cancel Demand'})).toHaveCount(0);
  await expect(team.getByRole('button',{name:'Delete Demand'})).toBeVisible();
});

test('a native Stop rechecks the exact Ticket revision and records no other effects',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  await host.getByRole('button',{name:'Cancel Demand',exact:true}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm',exact:true}).click();
  const calls=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>})
      .saFixtureMutations);
  expect(calls.map(x=>x.command)).toEqual(['superagent_stop']);
  expect(calls[0].args.ticketId).toBe('demand-1');
  expect(calls[0].args.expectedRevision).toBe(2);
});

test('native Team settings and Demand pages remain reachable in a compact viewport',async({page})=>{
  await page.setViewportSize({width:390,height:844});
  await page.goto('/?bots=sample');
  const host=await openWorkspace(page);
  await host.getByRole('button',{name:'New Team',exact:true}).click();
  await expect(host.getByRole('region',{name:'Guided Team Builder'})).toBeVisible();
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await expect(host.getByRole('button',{name:'New Demand'})).toBeVisible();
  await expect(host.locator('form[data-sa-form="create"]')).toHaveCount(0);
});

test('Team details expose the native enable toggle beside Configure on every tab',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{mode:'full'});
  await openTeam(host,'Native Team');
  const header=host.locator('.sa-team-detail-title .sa-detail-actions');
  await expect(header.getByRole('button',{name:'Enable Team'})).toBeVisible();
  await host.locator('.sa-subtabs').getByRole('button',{name:'Members and roles'}).click();
  await expect(header.getByRole('button',{name:'Enable Team'})).toBeVisible();
  await header.getByRole('button',{name:'Enable Team'}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(header.getByRole('button',{name:'Disable Team'})).toBeVisible();
  const writes=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>}).saFixtureMutations);
  expect(writes).toEqual([{command:'superagent_set_enabled',
    args:{orchestrationId:'team-1',expectedRevision:1,enabled:true}}]);
});

test('Worker checkbox and Council selection have consistent label alignment',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{mode:'full'});
  await openTeam(host,'Native Team');
  await host.locator('.sa-subtabs').getByRole('button',{name:'Members and roles'}).click();
  const workersPicker=host.locator('details[data-sa-multi="workers"]');
  await expect(workersPicker).toBeVisible();
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('button',{name:'New Team',exact:true}).click();
  const builder=host.getByRole('region',{name:'Guided Team Builder'});
  await builder.getByRole('textbox',{name:'Team name'}).fill('Checkbox alignment Team');
  await builder.getByRole('button',{name:'Next'}).click();
  await builder.getByRole('combobox',{name:'Coordinator'}).selectOption({label:'Coordinator'});
  await builder.locator('details[data-sa-multi="builderWorkers"] summary').click();
  await builder.locator('details[data-sa-multi="builderWorkers"]').locator('input[data-sa-multi-option][value="worker"]').check();
  // Both role pickers should align the checkbox alongside its label.
  const workerRow=builder.locator('details[data-sa-multi="builderWorkers"] .sa-multi-option').first();
  const reviewerRow=builder.locator('details[data-sa-multi="builderReviewers"] .sa-multi-option').first();
  await expect(workerRow).toHaveCSS('flex-direction','row');
  await expect(workerRow).toHaveCSS('align-items','center');
  await expect(reviewerRow).toHaveCSS('flex-direction','row');
  await expect(reviewerRow).toHaveCSS('align-items','center');
  await builder.locator('details[data-sa-multi="builderWorkers"]').getByRole('button',{name:'Done'}).click();
  await builder.getByRole('button',{name:'Next'}).click();
  await builder.getByRole('button',{name:'Next'}).click();
  await builder.getByRole('radio',{name:/Full Access/}).check();
  await expect(builder.getByRole('radio',{name:/Full Access/})).toBeChecked();
  await expect(builder).toContainText('Configured reviewers are always invoked');
});

test('Team Builder validation is a highlighted visible warning, not muted footer text',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page);
  await host.getByRole('button',{name:'New Team',exact:true}).click();
  const builder=host.getByRole('region',{name:'Guided Team Builder'});
  await builder.getByRole('button',{name:'Next'}).click();
  const warning=builder.getByRole('alert');
  await expect(warning).toContainText('Choose a Team name');
  const visual=await warning.evaluate(el=>({
    background:getComputedStyle(el).backgroundColor,
    left:getComputedStyle(el).borderLeftWidth,
  }));
  expect(visual.background).not.toBe('rgba(0, 0, 0, 0)');
  expect(parseFloat(visual.left)).toBeGreaterThanOrEqual(2);
});

test('blocked Demand offers genuine Retry and a fresh-run alternative',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{mode:'full',enabled:true,withTicket:true,ticketState:'blocked'});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.getByRole('button',{name:'Resolve demand'}).click();
  const attention=host.getByRole('region',{name:'Demand needs attention'});
  await expect(attention.getByRole('button',{name:'Retry current Demand'})).toBeVisible();
  await expect(attention.getByRole('button',{name:'Start new Demand'})).toBeVisible();
  await attention.getByRole('button',{name:'Retry current Demand'}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm',exact:true}).click();
  const writes=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>}).saFixtureMutations);
  expect(writes.map(x=>x.command)).toEqual(['superagent_retry']);
});

test('blocked DAG and a revoked mandate cannot expose invalid native Retry',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{
    mode:'full',enabled:true,withTicket:true,ticketState:'blocked',blockedHasPlan:true,
  });
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.getByRole('button',{name:'Resolve demand'}).click();
  const panel=host.getByRole('region',{name:'Demand needs attention'});
  await expect(panel.getByRole('button',{name:'Retry current Demand'})).toHaveCount(0);
  await expect(panel.getByRole('button',{name:'Start new Demand'})).toBeVisible();
  await expect(panel).toContainText('Native retry is not available');
  await expect(panel).toContainText('Blocked WorkItem task-1: Native Worker delivery failed');
});

test('Needs attention explains revoked native authorization without offering Retry',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{
    mode:'full',enabled:true,withTicket:true,ticketState:'blocked',revoked:true,
  });
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.getByRole('button',{name:'Resolve demand'}).click();
  const attention=host.getByRole('region',{name:'Demand needs attention'});
  await expect(attention).toContainText('original native authorization was revoked');
  await expect(attention.getByRole('button',{name:'Retry current Demand'})).toHaveCount(0);
  await expect(attention.getByRole('button',{name:'Start new Demand'})).toBeVisible();
});

test('failed Demand cannot be falsely approved and pre-fills a separately authorized new run',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{mode:'full',enabled:true,withTicket:true,ticketState:'failed'});
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.getByRole('button',{name:'Resolve demand'}).click();
  const attention=host.getByRole('region',{name:'Demand needs attention'});
  await expect(attention.getByRole('button',{name:'Retry current Demand'})).toHaveCount(0);
  await expect(attention.getByRole('button',{name:'Start new Demand'})).toBeVisible();
  await attention.getByRole('button',{name:'Start new Demand'}).click();
  await expect(host.getByRole('heading',{name:'Assign a Demand'})).toBeVisible();
  await expect(host.getByRole('textbox',{name:'Task objective'})).toHaveValue('Fix the native example');
  const writes=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string}>}).saFixtureMutations);
  expect(writes).toEqual([]);
});

test('With Approval exposes a native reasoned rejection without self-approval',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{
    mode:'approval',enabled:true,withTicket:true,ticketState:'waiting_approval',
  });
  await host.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await host.locator('[data-sa-open-demand="demand-1"]').click();
  const details=host.getByRole('region',{name:'Selected native Demand'});
  await expect(details.getByRole('button',{name:'Accept evidence'})).toBeVisible();
  await details.getByRole('button',{name:'Reject evidence'}).click();
  await details.getByRole('textbox',{name:'Rejection reason'}).fill('Native test evidence is missing');
  await details.getByRole('button',{name:'Submit rejection'}).click();
  const actions=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string;args:Record<string,unknown>}>}).saFixtureMutations);
  expect(actions).toEqual([{command:'superagent_reject',args:{
    ticketId:'demand-1',expectedRevision:2,reason:'Native test evidence is missing',
  }}]);
});

test('native bot Conversations identifies SuperAgent threads and never calls them removed channels',async({page})=>{
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {renderPanel}=await import('/src/bots-panels.ts');
    const element=document.createElement('div');
    element.id='sa-bot-native-history-test';
    document.body.appendChild(element);
    const detail={
      bot:{id:'worker',name:'Worker'},
      threads:[
        {channelId:'superagent',externalId:'demand-child-7f0c1d2a',sessionId:'native-worker-session',
         updatedAt:Date.now()},
        {channelId:'desktop',externalId:'desktop',sessionId:'original-bot-chat',
         updatedAt:Date.now()-1000},
        {channelId:'schedule',externalId:'schedule-1',sessionId:'latest-scheduled-chat',
         updatedAt:Date.now()+1000},
      ],
      channels:[],
    };
    element.innerHTML=renderPanel('conversations',detail as never,
      {running:()=>false} as never);
  });
  const section=page.getByRole('region',{name:'SuperAgent tasks'});
  await expect(section).toContainText('SuperAgent task');
  await expect(section).not.toContainText('Removed channel');
  await expect(section.locator('[data-open-task="native-worker-session"]')).toHaveText('Open chat');
  const ordinary=page.getByRole('region',{name:'Other bot conversations'});
  await expect(ordinary).toContainText('This app');
  await expect(ordinary.locator('.bots-items li').first()).toContainText('This app');
  await expect(ordinary.locator('[data-open-task="latest-scheduled-chat"]'))
    .toHaveText('Open chat');
});


test('Orchestrations reference Teams cards use native counters, avatars and status states',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,withOtherTeam:true,omitOtherBlockedCount:true});
  const teams=host.getByRole('region',{name:'Saved Teams'});
  await expect(host.getByRole('group',{name:'Native workspace metrics'})).toBeVisible();
  const first=teams.locator('.sa-team-card').filter({hasText:'Native Team'});
  await expect(first).toContainText('1 Demands');
  await expect(first.locator('.sa-ux-avatar-stack .bot-avatar').first()).toBeVisible();
  await expect(first.locator('[data-native-tone="success"]')).toContainText('Enabled');
  await expect(teams.locator('.sa-team-card')).toHaveCount(2);
  // One Team has no native blocked count. Never turn an unknown aggregate into zero.
  const metrics=host.getByRole('group',{name:'Native workspace metrics'});
  await expect(metrics).toContainText('Counts unavailable');
  const blocked=metrics.locator('.sa-ux-metric').filter({hasText:'Needs attention'});
  await expect(blocked.locator('.sa-ux-metric-value')).toHaveText('—');
  const running=metrics.locator('.sa-ux-metric').filter({hasText:'Running Demands'});
  await expect(running.locator('.sa-ux-metric-value')).toHaveText('1');
  await expect(host.getByRole('button',{name:'New Team',exact:true})).toBeVisible();
  await host.getByRole('button',{name:'Team workspace',exact:true}).click();
  await expect(host.getByRole('region',{name:'Team overview'})).toBeVisible();
  await expect(host.locator('.sa-enable-toggle')).toHaveAttribute('aria-pressed','true');
});

test('known native Team counts retain the actual zero',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,withOtherTeam:true});
  const metrics=host.getByRole('group',{name:'Native workspace metrics'});
  const blocked=metrics.locator('.sa-ux-metric').filter({hasText:'Needs attention'});
  await expect(blocked.locator('.sa-ux-metric-value')).toHaveText('0');
  await expect(blocked).toContainText('Native Team counters');
  await expect(metrics).not.toContainText('Counts unavailable');
});

test('reference Team board preserves native WorkItems and worker conversation evidence',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const board=host.getByRole('region',{name:'Team Demands and Tasks'});
  await expect(host.getByRole('group',{name:'Native workspace metrics'})).toBeVisible();
  await expect(board.locator('.sa-demand-column[data-native-tone="info"]')).toContainText('Working');
  const card=board.locator('.sa-demand-card');
  await expect(card.locator('[data-native-tone="info"]')).toContainText('Working');
  await expect(card).toContainText('WorkItems: Inspect native tasks');
  await card.locator('[data-sa-team-demand-tasks="demand-1"]').click();
  const task=board.getByRole('region',{name:'Demand task timeline'});
  await expect(task).toContainText('Implement isolated native WorkItem');
  await expect(task.locator('.bot-avatar').first()).toBeVisible();
  await expect(card).toContainText('0 / 1 tasks recorded');
  await task.getByRole('button',{name:'Open full Demand timeline'}).click();
  const run=host.getByRole('region',{name:'Selected native Demand'});
  await expect(run).toContainText('Native execution timeline');
  await expect(run.locator('.sa-run-milestones li')).toHaveCount(5);
  await run.locator('details.sa-ux-accordion summary').click();
  await expect(run.locator('details.sa-ux-accordion')).toContainText('Worker');
  const mutations=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string}>})
      .saFixtureMutations);
  expect(mutations).toEqual([]);
});

test('reference Review inbox separates human decisions from unverified Council pending',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,ticketState:'waiting_review'});
  await host.getByRole('button',{name:'Review inbox'}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await expect(inbox.locator('.sa-review-card')).toHaveCount(1);
  await expect(inbox).toContainText('Awaiting native Council (not approved)');
  await expect(inbox.locator('[data-native-tone="warning"]')).toContainText('Council pending');
  await inbox.locator('[data-sa-review-tab="human"]').click();
  await expect(inbox.locator('.sa-review-card')).toHaveCount(0);
  await inbox.locator('[data-sa-review-tab="council"]').click();
  await expect(inbox.locator('.sa-review-card')).toHaveCount(1);
  await expect(inbox.getByRole('button',{name:'Accept evidence'})).toHaveCount(0);
});


test('Team member activity is native, bounded, read-only and scoped to its Team',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true});
  await host.getByRole('button',{name:'Details'}).first().click();
  const activity=host.getByRole('region',{name:'Recent native Team activity'});
  await expect(activity).toContainText('No automatic polling or execution');
  await activity.getByRole('button',{name:'Inspect Worker activity'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(activity).toContainText('Last recorded bot assignments');
  await expect(activity).toContainText('Worker');
  await expect(activity).toContainText('Attempt 1');
  const mutations=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string}>})
      .saFixtureMutations);
  expect(mutations).toEqual([]);
});

test('Team activity keeps its last snapshot visible when a later inspection fails',async({page})=>{
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{
    withTicket:true,withOtherTeam:true,snapshotFailOnReads:[2,4,5],
  });
  await host.getByRole('button',{name:'Details'}).first().click();
  const activity=host.getByRole('region',{name:'Recent native Team activity'});
  const snapshotReads=()=>page.evaluate(()=>(window as unknown as {
    saFixtureSnapshotReads:Array<{args:Record<string,unknown>}>
  }).saFixtureSnapshotReads);
  expect(await snapshotReads()).toEqual([]);

  await activity.getByRole('button',{name:'Inspect Worker activity'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(activity).toContainText('Last recorded bot assignments');
  await expect(activity).toContainText('Worker');
  await expect(activity).toContainText('Attempt 1');
  expect(await snapshotReads()).toEqual([{args:{ticketId:'demand-1',limit:1}}]);

  await activity.getByRole('button',{name:'Inspect Worker activity'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(host.getByRole('alert')).toHaveText('Temporary native Ticket snapshot read failure');
  await expect(activity.locator('.sa-team-activity-list')).toBeVisible();
  await expect(activity).toContainText('Worker');
  await expect(activity).toContainText('Attempt 1');
  const retainedStatus=activity.getByRole('status').filter({
    hasText:'Latest inspection failed. Showing previously recorded assignments.',
  });
  await expect(retainedStatus).toHaveCount(1);
  await expect(retainedStatus).toBeVisible();
  expect(await snapshotReads()).toEqual([
    {args:{ticketId:'demand-1',limit:1}},
    {args:{ticketId:'demand-1',limit:1}},
  ]);

  await activity.getByRole('button',{name:'Inspect Worker activity'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(retainedStatus).toHaveCount(0);
  await expect(activity.locator('.sa-team-activity-list')).toBeVisible();
  await expect(activity).toContainText('Attempt 1');
  expect(await snapshotReads()).toEqual([
    {args:{ticketId:'demand-1',limit:1}},
    {args:{ticketId:'demand-1',limit:1}},
    {args:{ticketId:'demand-1',limit:1}},
  ]);

  await activity.getByRole('button',{name:'Inspect Worker activity'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(retainedStatus).toHaveCount(1);
  await openTeam(host,'Other Private Team');
  const otherActivity=host.getByRole('region',{name:'Recent native Team activity'});
  await expect(otherActivity.getByRole('status').filter({
    hasText:'Latest inspection failed. Showing previously recorded assignments.',
  })).toHaveCount(0);
  await openTeam(host,'Native Team');
  await expect(activity.getByRole('status').filter({
    hasText:'Latest inspection failed. Showing previously recorded assignments.',
  })).toHaveCount(1);
  await expect(activity.locator('.sa-team-activity-list')).toBeVisible();
  await expect(activity).toContainText('Attempt 1');

  await activity.getByRole('button',{name:'Inspect Worker activity'}).click();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(activity.locator('.sa-team-activity-list')).toBeVisible();
  await expect(activity).toContainText('Attempt 1');
  await expect(activity.getByRole('status').filter({
    hasText:'Latest inspection failed. Showing previously recorded assignments.',
  })).toHaveCount(1);
  await page.evaluate(async()=>(window as unknown as {
    saFixtureRefresh:()=>Promise<void>
  }).saFixtureRefresh());
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(activity.getByRole('status').filter({
    hasText:'Latest inspection failed. Showing previously recorded assignments.',
  })).toHaveCount(0);
  await expect(activity.locator('.sa-team-activity-list')).toHaveCount(0);
  expect(await snapshotReads()).toEqual([
    {args:{ticketId:'demand-1',limit:1}},
    {args:{ticketId:'demand-1',limit:1}},
    {args:{ticketId:'demand-1',limit:1}},
    {args:{ticketId:'demand-1',limit:1}},
    {args:{ticketId:'demand-1',limit:1}},
  ]);
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]})
    .saFixtureMutations)).toEqual([]);
});

test('Team activity restores keyboard focus after deferred inspection succeeds and fails',async({page})=>{
  await page.goto('/?bots=sample');
  // Wait for the real launch-composer handoff before mounting the fixture.
  await expect(page.locator('#boot-prompt')).toHaveCount(0);
  await expect(page.locator('#prompt')).toBeVisible();
  const host=await mountNativeFixture(page,{
    withTicket:true,withOtherTeam:true,snapshotDeferReads:[1,2,3],snapshotFailOnReads:[2],
  });
  await host.getByRole('button',{name:'Details'}).first().click();
  const activity=host.getByRole('region',{name:'Recent native Team activity'});
  const inspect=activity.getByRole('button',{name:'Inspect Worker activity'});
  const snapshotReads=()=>page.evaluate(()=>(window as unknown as {
    saFixtureSnapshotReads:Array<{args:Record<string,unknown>}>
  }).saFixtureSnapshotReads);
  const resolveSnapshot=()=>page.evaluate(()=>(window as unknown as {
    saFixtureResolveSnapshot:()=>void
  }).saFixtureResolveSnapshot());

  await inspect.focus();
  await expect(inspect).toBeFocused();
  await page.keyboard.press('Enter');
  await expect.poll(async()=>(await snapshotReads()).length).toBe(1);
  await expect(host).toHaveAttribute('aria-busy','true');
  expect(await snapshotReads()).toEqual([{args:{ticketId:'demand-1',limit:1}}]);
  await expect.poll(()=>page.evaluate(()=>document.activeElement===document.body)).toBe(true);
  await resolveSnapshot();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(activity).toContainText('Last recorded bot assignments');
  await expect(activity).toContainText('Attempt 1');
  await expect(inspect).toBeEnabled();
  await expect(inspect).toBeFocused();

  await page.keyboard.press('Enter');
  await expect.poll(async()=>(await snapshotReads()).length).toBe(2);
  await expect(host).toHaveAttribute('aria-busy','true');
  await expect.poll(()=>page.evaluate(()=>document.activeElement===document.body)).toBe(true);
  await resolveSnapshot();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(host.getByRole('alert')).toHaveText('Temporary native Ticket snapshot read failure');
  await expect(inspect).toBeEnabled();
  await expect(inspect).toBeFocused();
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]})
    .saFixtureMutations)).toEqual([]);

  await page.keyboard.press('Enter');
  await expect.poll(async()=>(await snapshotReads()).length).toBe(3);
  await expect(host).toHaveAttribute('aria-busy','true');
  await page.evaluate(async()=>(window as unknown as {
    saFixtureRefresh:()=>Promise<void>
  }).saFixtureRefresh());
  await resolveSnapshot();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect.poll(()=>page.evaluate(()=>document.activeElement===document.body)).toBe(true);
  await expect(inspect).not.toBeFocused();
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]})
    .saFixtureMutations)).toEqual([]);
});

test('Team activity does not steal focus after a deliberate move or blur',async({page})=>{
  await page.goto('/?bots=sample');
  await expect(page.locator('#boot-prompt')).toHaveCount(0);
  await expect(page.locator('#prompt')).toBeVisible();
  const host=await mountNativeFixture(page,{
    withTicket:true,withOtherTeam:true,snapshotDeferReads:[1,2],
  });
  await host.getByRole('button',{name:'Details'}).first().click();
  const outside=page.getByRole('button',{name:'New chat',exact:true});
  const activity=host.getByRole('region',{name:'Recent native Team activity'});
  const inspect=activity.getByRole('button',{name:'Inspect Worker activity'});
  const snapshotReads=()=>page.evaluate(()=>(window as unknown as {
    saFixtureSnapshotReads:Array<{args:Record<string,unknown>}>
  }).saFixtureSnapshotReads);
  const resolveSnapshot=()=>page.evaluate(()=>(window as unknown as {
    saFixtureResolveSnapshot:()=>void
  }).saFixtureResolveSnapshot());

  await inspect.focus();
  await page.keyboard.press('Enter');
  await expect.poll(async()=>(await snapshotReads()).length).toBe(1);
  await expect(host).toHaveAttribute('aria-busy','true');
  await outside.focus();
  await expect(outside).toBeFocused();
  await resolveSnapshot();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect(outside).toBeFocused();

  await inspect.focus();
  await page.keyboard.press('Enter');
  await expect.poll(async()=>(await snapshotReads()).length).toBe(2);
  await expect(host).toHaveAttribute('aria-busy','true');
  await outside.focus();
  await outside.evaluate(element=>(element as HTMLElement).blur());
  await expect.poll(()=>page.evaluate(()=>document.activeElement===document.body)).toBe(true);
  await resolveSnapshot();
  await expect(host).toHaveAttribute('aria-busy','false');
  await expect.poll(()=>page.evaluate(()=>document.activeElement===document.body)).toBe(true);
  await expect(inspect).not.toBeFocused();
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]})
    .saFixtureMutations)).toEqual([]);
});


test('reference UX keeps Team tile rows and native Demand actions aligned',async({page})=>{
  await page.setViewportSize({width:1600,height:900});
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true,withOtherTeam:true});
  // The fixture is intentionally outside #superagent-workspace, so duplicate
  // its actual shipped CSS with that scope remapped to the fixture. This tests
  // the real cascade against the legacy .sa-item > div column rule.
  await page.evaluate(async()=>{
    const paths=['/src/superagent.css','/src/superagent-reference-ux.css'];
    const css=await Promise.all(paths.map(async path=>{
      const response=await fetch(path+'?direct');
      if(!response.ok)throw Error('Cannot load direct orchestration CSS: '+path);
      return (await response.text()).replaceAll('#superagent-workspace','#sa-v2-fixture');
    }));
    const style=document.createElement('style');
    style.setAttribute('data-sa-reference-layout-test','');
    style.textContent=css.join('\n');
    document.head.appendChild(style);
  });
  const tile=host.locator('.sa-team-card').filter({hasText:'Native Team'});
  await expect(tile).toBeVisible();
  const tileLayout=await tile.evaluate(element=>{
    const top=element.querySelector<HTMLElement>('.sa-team-card-top')!;
    const foot=element.querySelector<HTMLElement>('.sa-team-card-foot')!;
    const actions=element.querySelector<HTMLElement>('.sa-team-card-actions')!;
    const avatar=element.querySelector<HTMLElement>('.sa-ux-avatar-stack')!;
    const badge=top.querySelector<HTMLElement>('.sa-native-state')!;
    const buttons=[...actions.querySelectorAll<HTMLElement>('button')];
    const baseline=(el:HTMLElement)=>el.getBoundingClientRect().top;
    return {
      topDirection:getComputedStyle(top).flexDirection,
      footDirection:getComputedStyle(foot).flexDirection,
      actionsDirection:getComputedStyle(actions).flexDirection,
      topDelta:Math.abs(baseline(avatar)-baseline(badge)),
      footDelta:Math.abs(baseline(foot.firstElementChild as HTMLElement)-
        baseline(foot.lastElementChild as HTMLElement)),
      buttonDelta:Math.abs(baseline(buttons[0])-baseline(buttons[1])),
      cardHeight:element.getBoundingClientRect().height,
    };
  });
  expect(tileLayout.topDirection).toBe('row');
  expect(tileLayout.footDirection).toBe('row');
  expect(tileLayout.actionsDirection).toBe('row');
  expect(tileLayout.topDelta).toBeLessThan(15);
  expect(tileLayout.footDelta).toBeLessThan(15);
  expect(tileLayout.buttonDelta).toBeLessThan(15);
  expect(tileLayout.cardHeight).toBeLessThan(310);

  await tile.locator('[data-sa-team-tasks="team-1"]').click();
  const teamBoard=host.getByRole('region',{name:'Team Demands and Tasks'});
  await expect(teamBoard).toBeVisible();
  const toolbar=teamBoard.locator('.sa-demand-toolbar');
  const history=toolbar.getByRole('group',{name:'Team Demand history'});
  const presentation=toolbar.getByRole('group',{name:'Team Demand presentation'});
  await expect(history).toBeVisible();
  await expect(presentation).toBeVisible();
  const [historyBounds,presentationBounds]=await Promise.all([
    history.boundingBox(),presentation.boundingBox(),
  ]);
  expect(historyBounds).not.toBeNull();
  expect(presentationBounds).not.toBeNull();
  expect(Math.abs(historyBounds!.y-presentationBounds!.y)).toBeLessThan(15);
  const demand=teamBoard.locator('.sa-demand-board .sa-demand-card').first();
  await expect(demand).toBeVisible();
  const demandLayout=await demand.evaluate(element=>{
    const actions=element.querySelector<HTMLElement>('.sa-demand-actions')!;
    const buttons=[...actions.querySelectorAll<HTMLElement>('button')];
    const bounds=element.getBoundingClientRect();
    return {
      direction:getComputedStyle(actions).flexDirection,
      buttonDelta:Math.abs(buttons[0].getBoundingClientRect().top-
        buttons[1].getBoundingClientRect().top),
      overflow:element.scrollWidth-element.clientWidth,
      cardWidth:bounds.width,
    };
  });
  expect(demandLayout.direction).toBe('row');
  expect(demandLayout.buttonDelta).toBeLessThan(15);
  expect(demandLayout.overflow).toBeLessThanOrEqual(2);
  const empty=teamBoard.locator('.sa-demand-board .sa-demand-column .sa-empty').first();
  await expect(empty).toHaveCSS('text-align','center');
  const writes=await page.evaluate(()=>
    (window as unknown as {saFixtureMutations:Array<{command:string}>})
      .saFixtureMutations);
  expect(writes).toEqual([]);
});

test('Team Demand history keeps long scoped blocked evidence and passive controls within wide and narrow layouts', async ({page,baseURL})=>{
  const origin=new URL(baseURL!).origin;
  await page.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.routeWebSocket('**/*',socket=>{
    const url=new URL(socket.url()),local=new URL(origin);
    if(url.hostname===local.hostname && url.port===local.port)socket.connectToServer();
    else socket.close();
  });
  const longHistoryDisplay={
    demandObjective:'SyntheticDemand'+ 'D'.repeat(200),
    workItemObjective:'SyntheticWorkItem'+ 'W'.repeat(200),
    blockedReason:'SyntheticBlockedReason'+ 'R'.repeat(220),
  };
  await page.setViewportSize({width:1600,height:900});
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true,ticketState:'blocked',blockedHasPlan:true,longHistoryDisplay});
  // Reuse the existing reference layout test's exact shipped CSS scope remap.
  // No synthetic width, wrapping or overflow override is added.
  await page.evaluate(async()=>{
    const paths=['/src/superagent.css','/src/superagent-reference-ux.css'];
    const css=await Promise.all(paths.map(async path=>{
      const response=await fetch(path+'?direct');
      if(!response.ok)throw Error('Cannot load direct orchestration CSS: '+path);
      return (await response.text()).replaceAll('#superagent-workspace','#sa-v2-fixture');
    }));
    const style=document.createElement('style');
    style.setAttribute('data-sa-reference-layout-test','');
    style.textContent=css.join('\n');
    document.head.appendChild(style);
  });
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  const toolbar=team.locator('.sa-demand-toolbar');
  const presentation=toolbar.getByRole('group',{name:'Team Demand presentation'});
  await expect(team).toBeVisible();
  await team.locator('[data-sa-team-demand-tasks="demand-1"]').click();
  let wideRegionWidth=0;
  for(const viewport of [{width:1600,height:900},{width:390,height:844}]){
    await page.setViewportSize(viewport);
    for(const layout of ['Board','List']){
      const view= presentation.getByRole('button',{name:layout,exact:true});
      if(await view.getAttribute('aria-pressed')!=='true')await view.click();
      await expect(view).toHaveAttribute('aria-pressed','true');
      const container=team.locator(layout==='Board'?'.sa-demand-board':'.sa-global-demand-list');
      const card=container.locator('.sa-demand-card[data-sa-demand-team="team-1"]');
      const timeline=card.getByRole('region',{name:'Demand task timeline'});
      const workItem=timeline.locator('.sa-team-task-timeline > li');
      await expect(container).toHaveCount(1);
      await expect(team.locator('.sa-demand-card')).toHaveCount(1);
      await expect(card).toBeVisible();
      await expect(card.locator('.sa-demand-card-title')).toHaveText(longHistoryDisplay.demandObjective);
      await expect(card.locator('.sa-demand-main .sa-native-state')).toContainText('Needs attention');
      await expect(timeline).toBeVisible();
      await expect(workItem).toHaveCount(1);
      await expect(workItem).toContainText(longHistoryDisplay.workItemObjective);
      await expect(workItem).toContainText('Blocked reason: '+longHistoryDisplay.blockedReason);
      await expect(workItem).toHaveAttribute('data-native-tone','danger');
      await expect(team).not.toContainText('Private demand from another Team');
      const measured=await team.evaluate((region,mode)=>{
        const host=region.closest<HTMLElement>('#sa-v2-fixture')!;
        const toolbar=region.querySelector<HTMLElement>('.sa-demand-toolbar')!;
        const container=region.querySelector<HTMLElement>(mode==='Board'?'.sa-demand-board':'.sa-global-demand-list')!;
        const card=container.querySelector<HTMLElement>('.sa-demand-card')!;
        const timeline=card.querySelector<HTMLElement>('.sa-team-task-detail')!;
        const item=timeline.querySelector<HTMLElement>('.sa-team-task-timeline > li')!;
        const title=card.querySelector<HTMLElement>('.sa-demand-card-title')!;
        const objective=item.querySelector<HTMLElement>('strong')!;
        const reason=Array.from(item.querySelectorAll<HTMLElement>('small')).find(element=>element.textContent?.startsWith('Blocked reason:'))!;
        const width=(element:Element)=>Math.round(element.getBoundingClientRect().width);
        const overflow=(element:Element)=>element.scrollWidth-element.clientWidth;
        return {
          viewport:window.innerWidth,fixtureWidth:width(host),regionWidth:width(region),
          toolbarWidth:width(toolbar),containerWidth:width(container),cardWidth:width(card),
          timelineWidth:width(timeline),itemWidth:width(item),
          titleWidth:width(title),objectiveWidth:width(objective),reasonWidth:width(reason),
          fixtureOverflow:overflow(host),regionOverflow:overflow(region),toolbarOverflow:overflow(toolbar),
          containerOverflow:overflow(container),cardOverflow:overflow(card),timelineOverflow:overflow(timeline),
          itemOverflow:overflow(item),titleOverflow:overflow(title),
          objectiveOverflow:overflow(objective),reasonOverflow:overflow(reason),
        };
      },layout);
      console.log('UX18 inert Team history layout:',JSON.stringify({layout,...measured}));
      expect(measured.viewport).toBe(viewport.width);
      expect(measured.fixtureWidth).toBeLessThanOrEqual(viewport.width+2);
      expect(measured.regionWidth).toBeLessThanOrEqual(measured.fixtureWidth+2);
      if(viewport.width===1600)wideRegionWidth=Math.max(wideRegionWidth,measured.regionWidth);
      else expect(wideRegionWidth-measured.regionWidth).toBeGreaterThan(300);
      for(const [name,delta] of Object.entries(measured).filter(([name])=>name.endsWith('Overflow'))){
        expect(delta,`${layout} ${viewport.width}px ${name}`).toBeLessThanOrEqual(2);
      }
      // Long content may scroll vertically. Only measure each passive affordance
      // after deliberately scrolling it into view, against the actual panel bounds.
      for(const control of [
        team.getByRole('button',{name:'Refresh Team Tasks',exact:true}),
        presentation.getByRole('button',{name:'Board',exact:true}),
        presentation.getByRole('button',{name:'List',exact:true}),
        card.getByRole('button',{name:'Tasks (Hide)',exact:true}),
        timeline.getByRole('button',{name:'Open full Demand timeline',exact:true}),
      ]){
        await control.scrollIntoViewIfNeeded();
        await expect(control).toBeVisible();
        const box=(await control.boundingBox())!;
        const regionBox=(await team.boundingBox())!;
        console.log('UX18 passive bounds:',JSON.stringify({layout,viewport:viewport.width,
          control:await control.innerText(),left:box.x,right:box.x+box.width,regionLeft:regionBox.x,regionRight:regionBox.x+regionBox.width}));
        expect(box.x).toBeGreaterThanOrEqual(Math.max(0,regionBox.x)-2);
        expect(box.x+box.width).toBeLessThanOrEqual(Math.min(viewport.width,regionBox.x+regionBox.width)+2);
      }
    }
  }
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('Team Demand blocked badges and reason retain meaning and WCAG contrast in light and dark themes',async({page,baseURL})=>{
  const origin=new URL(baseURL!).origin;
  await page.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
  await page.routeWebSocket('**/*',socket=>{
    const url=new URL(socket.url()),local=new URL(origin);
    if(url.hostname===local.hostname && url.port===local.port)socket.connectToServer();
    else socket.close();
  });
  const blockedReason='Synthetic blocked reason: waiting for native recovery.';
  await page.goto('/?bots=sample');
  await expect(page.locator('#boot-prompt')).toHaveCount(0);
  await expect(page.locator('#prompt')).toBeVisible();
  const host=await mountNativeFixture(page,{withTicket:true,ticketState:'blocked',blockedHasPlan:true,
    longHistoryDisplay:{demandObjective:'Blocked Demand contrast fixture',workItemObjective:'Blocked WorkItem contrast fixture',blockedReason}});
  await page.evaluate(async()=>{
    const paths=['/src/superagent.css','/src/superagent-reference-ux.css'];
    const css=await Promise.all(paths.map(async path=>{
      const response=await fetch(path+'?direct');
      if(!response.ok)throw Error('Cannot load direct orchestration CSS: '+path);
      return(await response.text()).replaceAll('#superagent-workspace','#sa-v2-fixture');
    }));
    const style=document.createElement('style');
    style.setAttribute('data-sa-reference-layout-test','');style.textContent=css.join('\n');
    document.head.appendChild(style);
  });
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const team=host.getByRole('region',{name:'Team Demands and Tasks'});
  await team.locator('[data-sa-team-demand-tasks="demand-1"]').click();
  const demand=team.locator('.sa-demand-card[data-sa-demand-team="team-1"]');
  const timeline=demand.getByRole('region',{name:'Demand task timeline'});
  const workItem=timeline.locator('.sa-team-task-timeline > li');
  const badges=[
    {locator:demand.locator('.sa-demand-main > .sa-native-state'),label:'Needs attention',tone:'danger'},
    {locator:workItem.locator('.sa-native-state'),label:'Needs attention',tone:'danger'},
  ];
  await expect(demand.locator('.sa-demand-card-title')).toHaveText('Blocked Demand contrast fixture');
  await expect(workItem.locator('strong')).toHaveText('task-1 · Blocked WorkItem contrast fixture');
  await expect(workItem).toHaveAttribute('data-native-tone','danger');
  await expect(workItem.locator('small').filter({hasText:'Blocked reason:'})).toHaveText('Blocked reason: '+blockedReason);
  for(const badge of badges){
    await expect(badge.locator).toHaveText(badge.label);
    await expect(badge.locator).toHaveAttribute('data-native-tone',badge.tone);
  }
  const contrast=async(element:Locator)=>element.evaluate(node=>{
    const rgb=(value:string)=>{
      const match=value.match(/rgba?\(([^)]+)\)/);
      const srgb=value.match(/^color\(srgb\s+([^)]*)\)$/);
      const parts=(match?.[1]??srgb?.[1]??'').split(/[\s,/]+/).filter(Boolean).map(Number);
      if(parts.length<3 || !parts.every(Number.isFinite))throw Error('Unsupported computed color: '+value);
      const scale=srgb?255:1;
      return {r:parts[0]*scale,g:parts[1]*scale,b:parts[2]*scale,a:parts[3]??1};
    };
    const composite=(front:{r:number;b:number;g:number;a:number},back:{r:number;b:number;g:number;a:number})=>{
      const a=front.a+back.a*(1-front.a);
      return a===0?{r:0,g:0,b:0,a:0}:{r:(front.r*front.a+back.r*back.a*(1-front.a))/a,
        g:(front.g*front.a+back.g*back.a*(1-front.a))/a,b:(front.b*front.a+back.b*back.a*(1-front.a))/a,a};
    };
    const foreground=rgb(getComputedStyle(node).color);
    if(!foreground)throw Error('Could not read rendered text color');
    let background={r:0,g:0,b:0,a:0};
    for(let current:Element|null=node;current;current=current.parentElement){
      const computed=getComputedStyle(current);
      if(computed.backgroundImage!=='none')throw Error('Unsupported image background: '+computed.backgroundImage);
      const layer=rgb(computed.backgroundColor);
      background=composite(background,layer);
      if(background.a>=.999)break;
    }
    if(background.a<.999)background=composite(background,{r:255,g:255,b:255,a:1});
    const luminance=(c:{r:number;g:number;b:number})=>{
      const channel=(n:number)=>{const x=n/255;return x<=.04045?x/12.92:((x+.055)/1.055)**2.4};
      return .2126*channel(c.r)+.7152*channel(c.g)+.0722*channel(c.b);
    };
    for(let current:Element|null=node;current;current=current.parentElement){
      if(Number(getComputedStyle(current).opacity)!==1)throw Error('Unsupported ancestor opacity');
    }
    const text=luminance(composite(foreground,background)),surface=luminance(background);
    const ratio=(Math.max(text,surface)+.05)/(Math.min(text,surface)+.05);
    const style=getComputedStyle(node),size=parseFloat(style.fontSize),weight=parseInt(style.fontWeight,10)||400;
    const largeText=size>=24||(size>=18.66&&weight>=700);
    return {ratio,size,weight,largeText,disabled:node.matches(':disabled'),opacity:Number(style.opacity),
      foreground:style.color,background:{r:Math.round(background.r),g:Math.round(background.g),b:Math.round(background.b)}};
  });
  const presentation=team.getByRole('group',{name:'Team Demand presentation'});
  for(const theme of ['light','dark'] as const){
    await page.evaluate(async mode=>{
      document.documentElement.dataset.theme=mode;
      const {palette}=await import('/src/palette.ts');palette.refresh();
    },theme);
    await expect(page.locator('html')).toHaveAttribute('data-theme',theme);
    for(const layout of ['Board','List']){
      const view=presentation.getByRole('button',{name:layout,exact:true});
      if(await view.getAttribute('aria-pressed')!=='true')await view.click();
      await expect(view).toHaveAttribute('aria-pressed','true');
      const container=team.locator(layout==='Board'?'.sa-demand-board':'.sa-global-demand-list');
      await expect(container.locator('.sa-demand-card[data-sa-demand-team="team-1"]')).toBeVisible();
      await expect(timeline).toBeVisible();
      for(const badge of badges){
        await expect(badge.locator).toHaveText(badge.label);
        await expect(badge.locator).toHaveAttribute('data-native-tone',badge.tone);
        const measured=await contrast(badge.locator);
        expect(measured,`${theme} ${layout} ${badge.label} badge`).toMatchObject({largeText:false,disabled:false,opacity:1});
        expect(measured.ratio,`${theme} ${layout} ${badge.label} badge foreground ${measured.foreground} on ${JSON.stringify(measured.background)}`).toBeGreaterThanOrEqual(4.5);
      }
      const reason=workItem.locator('small').filter({hasText:'Blocked reason:'});
      const measured=await contrast(reason);
      expect(measured,`${theme} ${layout} blocked reason`).toMatchObject({largeText:false,disabled:false,opacity:1});
      expect(measured.ratio,`${theme} ${layout} blocked reason foreground ${measured.foreground} on ${JSON.stringify(measured.background)}`).toBeGreaterThanOrEqual(4.5);
      await expect(reason).toBeVisible();
    }
  }
  expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
});

test('Team Demand Board and List stay usable at real 200% desktop tab zoom',async({baseURL})=>{
  const origin=new URL(baseURL!).origin;
  const extensionDir=await mkdtemp(join(tmpdir(),'pandacode-ux18-zoom-extension-'));
  const profileDir=join(extensionDir,'profile');
  let context:BrowserContext|undefined;
  try{
    await writeFile(join(extensionDir,'manifest.json'),JSON.stringify({
      manifest_version:3,name:'PandaCode UX-18 zoom test',version:'1.0.0',
      permissions:['tabs'],host_permissions:[`${origin}/*`],background:{service_worker:'worker.js'},
    }));
    await writeFile(join(extensionDir,'worker.js'),'chrome.runtime.onInstalled.addListener(()=>{});');
    context=await chromium.launchPersistentContext(profileDir,{
      channel:'chromium',chromiumSandbox:true,headless:process.env.PANDACODE_UX18_HEADED!=='1',viewport:null,
      baseURL:origin,args:['--window-size=1600,900','--disable-gpu',`--disable-extensions-except=${extensionDir}`,
        `--load-extension=${extensionDir}`],
    });
    const worker=context.serviceWorkers()[0]??await context.waitForEvent('serviceworker',{timeout:10_000});
    const page=context.pages()[0]??await context.newPage();
    await page.route('**/*',route=>new URL(route.request().url()).origin===origin?route.continue():route.abort());
    await page.routeWebSocket('**/*',socket=>{
      const url=new URL(socket.url()),local=new URL(origin);
      if(url.hostname===local.hostname&&url.port===local.port)socket.connectToServer();
      else socket.close();
    });
    await page.goto('/?bots=sample');
    const longHistoryDisplay={
      demandObjective:'SyntheticDemand'+'D'.repeat(200),
      workItemObjective:'SyntheticWorkItem'+'W'.repeat(200),
      blockedReason:'SyntheticBlockedReason'+'R'.repeat(220),
    };
    const host=await mountNativeFixture(page,{withTicket:true,withOtherTeam:true,
      ticketState:'blocked',blockedHasPlan:true,longHistoryDisplay});
    await page.evaluate(async()=>{
      const paths=['/src/superagent.css','/src/superagent-reference-ux.css'];
      const css=await Promise.all(paths.map(async path=>{
        const response=await fetch(path+'?direct');
        if(!response.ok)throw Error('Cannot load direct orchestration CSS: '+path);
        return(await response.text()).replaceAll('#superagent-workspace','#sa-v2-fixture');
      }));
      const style=document.createElement('style');
      style.setAttribute('data-sa-reference-layout-test','');
      style.textContent=css.join('\n');document.head.appendChild(style);
    });
    const baseline=await page.evaluate(()=>({width:window.innerWidth,height:window.innerHeight,
      scale:window.devicePixelRatio}));
    const zoom=await worker.evaluate(async(url)=>{
      const tabs=(globalThis as unknown as {chrome:{tabs:{query(q:object):Promise<Array<{id?:number;url?:string}>>;getZoom(id:number):Promise<number>;setZoom(id:number,factor:number):Promise<void>}}}).chrome.tabs;
      const tab=(await tabs.query({})).find(item=>item.url===url);
      if(!tab?.id)throw Error('No active browser tab for actual tab zoom');
      const before=await tabs.getZoom(tab.id);
      await tabs.setZoom(tab.id,2);
      return{tabId:tab.id,before,after:await tabs.getZoom(tab.id)};
    },page.url());
    await expect.poll(()=>page.evaluate(()=>window.innerWidth),{timeout:5_000}).toBeLessThan(baseline.width*0.6);
    const zoomed=await page.evaluate(()=>({width:window.innerWidth,height:window.innerHeight,
      scale:window.devicePixelRatio}));
    // Actual Chromium tab zoom changes CSS viewport width and DPR; neither
    // a manual viewport resize nor deviceScaleFactor alone satisfies this oracle.
    expect(zoom.before).toBe(1);
    expect(zoom.after).toBe(2);
    expect(Math.abs(zoomed.width-baseline.width/2)).toBeLessThanOrEqual(1);
    expect(zoomed.scale).toBeCloseTo(baseline.scale*2,1);
    console.log('UX18 real browser tab zoom:',JSON.stringify({baseline,zoom,zoomed}));

    await host.locator('[data-sa-team-tasks="team-1"]').click();
    const team=host.getByRole('region',{name:'Team Demands and Tasks'});
    const presentation=team.getByRole('group',{name:'Team Demand presentation'});
    await team.locator('[data-sa-team-demand-tasks="demand-1"]').click();
    for(const layout of ['Board','List']){
      const switchTo=presentation.getByRole('button',{name:layout,exact:true});
      await switchTo.scrollIntoViewIfNeeded();
      await switchTo.focus();
      await expect(switchTo).toBeFocused();
      await switchTo.press('Enter');
      await expect(switchTo).toHaveAttribute('aria-pressed','true');
      const container=team.locator(layout==='Board'?'.sa-demand-board':'.sa-global-demand-list');
      const card=container.locator('.sa-demand-card[data-sa-demand-team="team-1"]');
      const timeline=card.getByRole('region',{name:'Demand task timeline'});
      const workItem=timeline.locator('.sa-team-task-timeline > li');
      await expect(card).toBeVisible();
      await expect(card.locator('.sa-demand-card-title')).toHaveText(longHistoryDisplay.demandObjective);
      await expect(workItem).toContainText(longHistoryDisplay.workItemObjective);
      await expect(workItem).toContainText('Blocked reason: '+longHistoryDisplay.blockedReason);
      await expect(team).not.toContainText('Private demand from another Team');
      const overflow=await team.evaluate(region=>{
        const selectors=['.sa-demand-toolbar','.sa-demand-board','.sa-global-demand-list',
          '.sa-demand-card','.sa-team-task-detail','.sa-team-task-timeline > li',
          '.sa-demand-card-title','.sa-team-task-timeline strong','.sa-team-task-timeline small'];
        return selectors.flatMap(selector=>Array.from(region.querySelectorAll<HTMLElement>(selector))
          .map(element=>({selector,delta:element.scrollWidth-element.clientWidth}))
          .filter(item=>item.delta>2));
      });
      expect(overflow,`${layout} has clipped long text at 200% tab zoom`).toEqual([]);
      for(const control of [
        team.getByRole('button',{name:'Refresh Team Tasks',exact:true}),
        presentation.getByRole('button',{name:'Board',exact:true}),
        presentation.getByRole('button',{name:'List',exact:true}),
        card.getByRole('button',{name:'Tasks (Hide)',exact:true}),
        timeline.getByRole('button',{name:'Open full Demand timeline',exact:true}),
      ]){
        await control.scrollIntoViewIfNeeded();
        await expect(control).toBeVisible();
        const box=(await control.boundingBox())!,regionBox=(await team.boundingBox())!;
        expect(box.x).toBeGreaterThanOrEqual(Math.max(0,regionBox.x)-2);
        expect(box.x+box.width).toBeLessThanOrEqual(Math.min(zoomed.width,regionBox.x+regionBox.width)+2);
        const hit=await control.evaluate(el=>{
          const bounds=el.getBoundingClientRect();
          const at=document.elementFromPoint(bounds.x+bounds.width/2,bounds.y+bounds.height/2);
          return at===el||(at!==null&&el.contains(at));
        });
        expect(hit,'Action center is obscured or outside the visible viewport').toBe(true);
      }
      await switchTo.focus();
      await expect(switchTo).toBeFocused();
    }
    expect(await page.evaluate(()=>(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations)).toEqual([]);
  }finally{
    try{await context?.close();}
    finally{await rm(extensionDir,{recursive:true,force:true});}
  }
});

test('redacted timeline preview, bounded save and inert local file open stay isolated', async ({page}) => {
  await page.goto('/?bots=sample');
  const host=await mountNativeFixture(page,{withTicket:true,enabled:true});
  await host.locator('[data-sa-team-tasks="team-1"]').click();
  const board=host.getByRole('region',{name:'Team Demands and Tasks'});
  await board.locator('[data-sa-team-demand-tasks="demand-1"]').click();
  await board.getByRole('button',{name:'Open full Demand timeline'}).click();
  const run=host.getByRole('region',{name:'Selected native Demand'});
  const panel=run.getByRole('region',{name:'Redacted timeline export and viewer'});
  await expect(panel).toBeVisible();
  await expect(panel.locator('[data-timeline-included]')).toContainText('Relative millisecond event times');
  await expect(panel.locator('[data-timeline-excluded]')).toContainText('Objectives, prompts');
  const save=panel.getByRole('button',{name:'Save redacted JSON'});
  const previewButton=panel.getByRole('button',{name:'Preview redacted timeline'});
  await expect(save).toBeDisabled();
  const panelOrder=await panel.evaluate(element=>{
    const included=element.querySelector('[data-timeline-included]');
    const excluded=element.querySelector('[data-timeline-excluded]');
    const preview=element.querySelector('[data-sa-timeline-preview]');
    return Boolean(included&&excluded&&preview&&
      (included.compareDocumentPosition(preview)&Node.DOCUMENT_POSITION_FOLLOWING)&&
      (excluded.compareDocumentPosition(preview)&Node.DOCUMENT_POSITION_FOLLOWING));
  });
  expect(panelOrder).toBe(true);

  await previewButton.click();
  await expect(panel.locator('[data-sa-timeline-summary]')).toContainText('Preview ready · Ticket');
  const viewer=panel.getByRole('region',{name:'Redacted timeline viewer'});
  await expect(viewer).toContainText('Local desktop native snapshot');
  await expect(viewer).toContainText('pandacode.superagent.redacted-timeline');
  await expect(viewer).toContainText('Capture coverage unknown');
  await expect(viewer).toContainText('Omissions: 4 omitted events (known)');
  await expect(viewer).toContainText('Unknown audit event kinds counted: 2');
  await expect(viewer.locator('[data-timeline-gap="4"]')).toBeVisible();
  await expect(viewer.locator('.tool-trace-verb').first()).toBeVisible();
  await expect(viewer.locator('.tool-trace-object').first()).toBeVisible();
  await expect(viewer).toContainText('Attempt 1 · local correlation attempt:1');
  await expect(viewer).toContainText('Attempt 2 · local correlation attempt:2');
  const terminal=viewer.locator('[data-timeline-event-kind="ticket_terminal"]');
  await expect(terminal).toContainText('Ticket state · failed');
  const gapBeforeTerminal=await viewer.evaluate(element=>{
    const gap=element.querySelector('[data-timeline-gap]');
    const terminalRow=element.querySelector('[data-timeline-event-kind="ticket_terminal"]');
    return Boolean(gap&&terminalRow&&
      (gap.compareDocumentPosition(terminalRow)&Node.DOCUMENT_POSITION_FOLLOWING));
  });
  expect(gapBeforeTerminal).toBe(true);
  await expect(save).toBeEnabled();

  const exportJson=await page.evaluate(()=>
    (window as unknown as {saFixtureTimelineExportJson:string}).saFixtureTimelineExportJson);
  const [download]=await Promise.all([page.waitForEvent('download'),save.click()]);
  expect(download.suggestedFilename()).toBe('superagent-redacted-timeline.json');
  const downloadPath=await download.path();
  expect(downloadPath).toBeTruthy();
  const savedContent=await readFile(downloadPath!,'utf8');
  expect(savedContent).toBe(exportJson);
  expect(new TextEncoder().encode(savedContent).length).toBeLessThanOrEqual(65_536);
  expect(JSON.parse(savedContent)).toMatchObject({
    root:'pandacode.superagent.redacted-timeline',version:1,captureCoverage:'unknown',
    omissions:{kind:'known',count:4},
  });

  // Choosing an Assignment attempt changes the scope and clears the old preview.
  await run.getByRole('button',{name:'Inspect attempt 1'}).click();
  await expect(viewer).toHaveCount(0);
  await expect(save).toBeDisabled();
  await expect(panel).toContainText('Assignment attempt 1');
  await previewButton.click();
  await expect(panel.locator('[data-sa-timeline-summary]')).toContainText('Preview ready · Assignment attempt 1');
  const assignmentViewer=panel.getByRole('region',{name:'Redacted timeline viewer'});
  await expect(assignmentViewer).toContainText('Assignment attempt 1 · local correlation attempt:1');
  await expect(assignmentViewer).toContainText('Capture coverage unknown');
  await expect(assignmentViewer).toContainText('Omissions: unknown (count not recorded)');
  await expect(assignmentViewer).not.toContainText('attempt:2');
  await expect(save).toBeEnabled();

  // Open the previously saved file locally: view-only, not saveable again.
  const fileInput=panel.locator('input[data-sa-timeline-file]');
  await fileInput.setInputFiles({name:'saved-timeline.json',mimeType:'application/json',
    buffer:Buffer.from(savedContent,'utf8')});
  await expect(panel.locator('[data-sa-timeline-status]')).toContainText('Opened exported file');
  const openedViewer=panel.getByRole('region',{name:'Redacted timeline viewer'});
  await expect(openedViewer).toContainText('Ticket scope');
  await expect(openedViewer).toContainText('Capture coverage unknown');
  await expect(openedViewer.locator('[data-timeline-gap="4"]')).toBeVisible();
  await expect(save).toBeDisabled();

  // Wrong root/version and oversized files fail clearly and clear any partial viewer.
  const savedDocument=JSON.parse(savedContent) as Record<string,unknown>;
  await panel.locator('input[data-sa-timeline-file]').setInputFiles({
    name:'wrong-root.json',mimeType:'application/json',
    buffer:Buffer.from(JSON.stringify({...savedDocument,root:'wrong.root'}),'utf8'),
  });
  await expect(panel.locator('[data-sa-timeline-error]')).toHaveText('Unsupported redacted timeline root.');
  await expect(panel.getByRole('region',{name:'Redacted timeline viewer'})).toHaveCount(0);
  await expect(panel.locator('[data-sa-timeline-status]')).toHaveCount(0);

  await panel.locator('input[data-sa-timeline-file]').setInputFiles({
    name:'wrong-version.json',mimeType:'application/json',
    buffer:Buffer.from(JSON.stringify({...savedDocument,version:2}),'utf8'),
  });
  await expect(panel.locator('[data-sa-timeline-error]')).toHaveText('Unsupported redacted timeline version.');
  await expect(panel.getByRole('region',{name:'Redacted timeline viewer'})).toHaveCount(0);

  const importsBefore=await page.evaluate(()=>
    (window as unknown as {saFixtureTimelineCalls:Array<{command:string}>}).saFixtureTimelineCalls
      .filter(call=>call.command==='superagent_timeline_import').length);
  await panel.locator('input[data-sa-timeline-file]').setInputFiles({
    name:'oversized.json',mimeType:'application/json',
    buffer:Buffer.alloc(65_537,0x20),
  });
  await expect(panel.locator('[data-sa-timeline-error]')).toHaveText('Redacted timeline JSON exceeds the size limit.');
  await expect(panel.getByRole('region',{name:'Redacted timeline viewer'})).toHaveCount(0);
  const finalState=await page.evaluate(()=>({
    timelineCalls:(window as unknown as {saFixtureTimelineCalls:Array<{command:string;args:Record<string,unknown>}>}).saFixtureTimelineCalls,
    mutations:(window as unknown as {saFixtureMutations:unknown[]}).saFixtureMutations,
    events:(window as unknown as {saFixtureEvents:unknown[]}).saFixtureEvents,
  }));
  expect(finalState.mutations).toEqual([]);
  expect(finalState.events).toEqual([]);
  expect(finalState.timelineCalls.map(call=>call.command)).toEqual([
    'superagent_timeline_export','superagent_timeline_export','superagent_timeline_import',
  ]);
  expect(finalState.timelineCalls[0].args).toEqual({ticketId:'demand-1'});
  expect(finalState.timelineCalls[1].args).toEqual({ticketId:'demand-1',assignmentId:'attempt-1'});
  expect(finalState.timelineCalls[2].args).toEqual({json:savedContent});
  expect(finalState.timelineCalls.filter(call=>call.command==='superagent_timeline_import').length)
    .toBe(importsBefore);
});
