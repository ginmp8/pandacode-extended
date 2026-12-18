import { test, expect } from '@playwright/test';
test('native SuperAgent preset UI stays manual and imports disabled portable configurations', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  const bar=page.locator('.sidebar-bots-bar');
  if(await bar.getAttribute('aria-pressed')!=='true')await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await expect(sidebar).toBeVisible();
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const dialog=page.getByRole('region',{name:'Orchestrations'});
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText('No orchestrations created.')).toBeVisible();
  await dialog.getByRole('textbox',{name:'Name'}).fill('Software Development');
  const coordinator=dialog.getByRole('combobox',{name:'Coordinator'});
  const worker=dialog.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'});
  await coordinator.selectOption({label:'Scout'});
  await worker.check();
  // The separate attempt budget must not ambiguously match the Worker selector.
  await expect(dialog.getByRole('combobox',{name:'Maximum attempts per Demand',exact:true}))
    .toHaveValue('2');
  // The directory is independent of the unsaved Team: redraws retain role selections.
  await dialog.locator('details.sa-new-members summary').click();
  await dialog.getByRole('combobox',{name:'Team status'}).selectOption('disabled');
  await expect(dialog.locator('details.sa-new-members')).toHaveAttribute('open','');
  await dialog.getByRole('searchbox',{name:'Search Teams'}).fill('not-yet-created');
  await expect(coordinator.locator('option:checked')).toHaveText('Scout');
  await expect(worker).toBeChecked();
  await dialog.getByRole('searchbox',{name:'Search Teams'}).fill('');
  await dialog.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(dialog.locator('.sa-list .sa-item strong')).toHaveText('Software Development');
  await expect(dialog.locator('.sa-list .sa-counts')).toHaveText('0 tasks · 0 running · 0 blocked');
  await expect(dialog.locator('.sa-list .sa-last-activity')).toContainText('Last activity: ');
  await expect(dialog.locator('.sa-list .sa-last-activity')).not.toContainText('Unavailable');
  await expect(dialog.getByRole('button',{name:'Enable manual'})).toBeVisible();
  await expect(dialog.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  // Selecting Team Details must reveal persisted Team configuration, not
  // silently keep the Demand/Run inspector. The two views are independent.
  await dialog.locator('.sa-directory .sa-item')
    .getByRole('button',{name:'Details'}).click();
  await expect(dialog.getByRole('region',{name:'Team overview'}))
    .toContainText('Software Development');
  await expect(dialog.getByRole('region',{name:'Selected orchestration'})).toHaveCount(0);
  await dialog.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(dialog.getByRole('region',{name:'Selected orchestration'}))
    .toContainText('Software Development');
  await dialog.getByRole('button',{name:'Portable configuration'}).click();
  await dialog.getByRole('button',{name:'Export'}).click();
  const text=dialog.getByRole('textbox',{name:'Companion manifest JSON'});
  await expect(text).toContainText('"schemaVersion": 1');
  await dialog.getByRole('button',{name:'Preview import'}).click();
  await expect(dialog.getByText(/0 new; 1 unchanged/)).toBeVisible();
  await dialog.getByRole('button',{name:'Confirm import'}).click();
  await dialog.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(dialog.getByRole('status').filter({hasText:'0 presets imported; 1 unchanged.'})).toBeVisible();
  await dialog.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(dialog.getByRole('button',{name:'Enable manual'})).toBeVisible();
});



for (const dispatchMode of ['direct', 'coordinated'] as const) {
test(`explicit secondary Worker selection uses native preflight and read-only task admission (${dispatchMode})`, async ({page}) => {
  // This test injects its own native adapter and mounts the production UI.
  // Do not concurrently boot the unrelated conversation/diff workspace: a
  // first Details click took 46s during shell startup in the CI trace.
  // The full-shell Orchestrations and manual dispatch journeys remain separate.
  test.setTimeout(60_000);
  await page.goto('/tests/fixtures/superagent-mounted.html');
  await expect(page.locator('#app')).toHaveCount(0);
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.getElementById('sa-direct-worker-test');
    if (!host) throw new Error('Missing mounted SuperAgent fixture host.');
    const calls:Array<{command:string;args:unknown}>=[];
    (window as unknown as {saDirectCalls:typeof calls}).saDirectCalls=calls;
    const team={id:'team',name:'Team',coordinatorBotId:'coordinator',
      workerBotId:'worker-a',enabled:true,policyRevision:2,workerCount:2,reviewerCount:0};
    const other={...team,id:'another-team',name:'Other team'};
    const ticket={id:'task',orchestrationId:'team',objective:'Inspect safely',
      state:'running',revision:1,evidence:null};
    let submitted=false;
    (window as unknown as {saTamperAdmission:boolean}).saTamperAdmission=true;
    mountSuperagent(host,async(command,args)=>{
      calls.push({command,args});
      if(command==='bots_list') return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker-a',name:'Worker A',paused:false},
        {id:'worker-b',name:'Worker B',paused:false},
      ] as never;
      if(command==='superagent_list') return [team,other] as never;
      // Simulate a native Ticket outside the Team's latest 50 results.
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_snapshot') {
        if(!submitted) throw Error('Ticket has not been admitted.');
        return {
        ticket,mandate:{actor:'local-user',authorizationId:'native',
          policyRevision:2,projectId:'project',expiresAt:Date.now()+60000,
          revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],finalizationGate:'not_pending',
      } as never;
      }
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_team_usage') return {
        orchestrationId:(window as unknown as {saTamperTeamUsage?:boolean}).saTamperTeamUsage
          ? 'another-team' : 'team',
        policyRevision:2,demandCount:102,assignmentCount:102,observedAssignmentCount:1,
        usage:{input:30,cacheRead:0,cacheWrite:0,output:7,
          costEstimate:{estimatedUsd:null,pricedRecords:0,unpricedRecords:2,source:"bundled",fetchedAt:null}},
      } as never;
      if(command==='superagent_demand_usage') return {
        orchestrationId: (window as unknown as {saTamperUsage?:boolean}).saTamperUsage
          ? 'another-team' : 'team',
        ticketId:'task', ticketRevision:1, assignmentCount:101, observedAssignmentCount:1,
        usage:{input:25,cacheRead:0,cacheWrite:0,output:5,
          costEstimate:{estimatedUsd:0.125,pricedRecords:1,unpricedRecords:1,source:"saved",fetchedAt:1767225600000}},
      } as never;
      if(command==='superagent_roster') return {
        orchestrationId:(args as {orchestrationId:string}).orchestrationId,
        policyRevision:2,coordinatorBotId:'coordinator',
        workerBotIds:['worker-a','worker-b'],reviewerBotIds:[],
        maxWorkerAttempts:2,purpose:'',strategy:'balanced',executionReady:false,
      } as never;
      if(command==='superagent_preflight_worker') return {
        orchestrationId:'team',policyRevision:2,projectId:'project',
        selectedBotId:(args as {coordinated?:boolean}).coordinated
          ? 'coordinator' : (args as {workerBotId:string}).workerBotId,
        selectedRole:(args as {coordinated?:boolean}).coordinated ? 'coordinator' : 'worker',
        eligible:true,reason:null,canStageBlocked:false,
        allowedTools:[],allowedSideEffects:false,attemptBudgetMs:60000,
      } as never;
      if(command==='superagent_submit_to_worker' || command==='superagent_submit_coordinated') {
        submitted=true;
        return ((window as unknown as {saTamperAdmission:boolean}).saTamperAdmission
          ? {...ticket,orchestrationId:'another-team'} : ticket) as never;
      }
      throw Error('Unexpected command '+command);
    });
  });
  const host=page.locator('#sa-direct-worker-test');
  await host.locator('[data-sa-select="team"]').click();
  await page.evaluate(() => {
    (window as unknown as {saTamperTeamUsage:boolean}).saTamperTeamUsage=true;
  });
  await host.getByRole('button',{name:'Load Team usage'}).click();
  await expect(host.getByRole('alert')).toContainText('Invalid or stale Team usage');
  await expect(host.getByRole('region',{name:'Team usage'})).not.toContainText('30 input');
  await page.evaluate(() => {
    (window as unknown as {saTamperTeamUsage:boolean}).saTamperTeamUsage=false;
  });
  await host.getByRole('button',{name:'Load Team usage'}).click();
  await expect(host.getByRole('region',{name:'Team usage'})).toContainText('30 input');
  await expect(host.getByRole('region',{name:'Team usage'})).toContainText('102 Demands');
  await expect(host.getByRole('region',{name:'Team usage'})).toContainText('1 / 102');
  await expect(host.getByRole('region',{name:'Team usage'})).toContainText('Cost unknown');
  await expect(host.getByRole('region',{name:'Team usage'})).toContainText('2 unpriced records');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await host.getByRole('button',{name:'Load configured Workers'}).click();
  const workers=host.getByRole('combobox',{name:'Worker for this Demand'});
  await workers.selectOption('worker-b');
  await host.getByRole('textbox',{name:'Task objective'}).fill('Inspect safely');
  await host.getByRole('combobox',{name:'Dispatch'}).selectOption('coordinated');
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(host.getByRole('region',{name:'Native demand preflight'})).toContainText('Coordinator');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeEnabled();
  await workers.selectOption('worker-a');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await workers.selectOption('worker-b');
  await host.getByRole('combobox',{name:'Dispatch'}).selectOption(dispatchMode);
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(host.getByRole('region',{name:'Native demand preflight'}))
    .toContainText('Worker B');
  if (dispatchMode==='coordinated') {
    await expect(host.getByRole('region',{name:'Native demand preflight'})).toContainText('Worker after coordination');
  }
  await host.getByRole('button',{name:'Dispatch manually'}).click();
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('inconsistent Ticket identity');
  await expect(host.getByRole('region',{name:'Ticket evidence'})).toHaveCount(0);
  // A foreign ACK must not advance the request key or claim admission success.
  // Native request-key replay returns the original Ticket, not another launch.
  await page.evaluate(() => {
    (window as unknown as {saTamperAdmission:boolean}).saTamperAdmission=false;
  });
  await host.getByRole('button',{name:'Dispatch manually'}).click();
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('region',{name:'Ticket evidence'})).toContainText('task');
  await expect(host.locator('[data-sa-inspect-ticket="task"]')).toHaveAttribute('aria-expanded','true');
  await expect(host.getByRole('status').filter({hasText:'Native Demand task opened'}))
    .toContainText('No completion or Council approval inferred.');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await page.evaluate(() => {
    (window as unknown as {saTamperUsage:boolean}).saTamperUsage=true;
  });
  await host.getByRole('button',{name:'Load observed usage'}).click();
  await expect(host.getByRole('alert')).toContainText('Invalid or stale Demand usage');
  await expect(host.getByRole('region',{name:'Demand usage'})).not.toContainText('25 input');
  await page.evaluate(() => {
    (window as unknown as {saTamperUsage:boolean}).saTamperUsage=false;
  });
  await host.getByRole('button',{name:'Load observed usage'}).click();
  await expect(host.getByRole('region',{name:'Demand usage'})).toContainText('25 input');
  await expect(host.getByRole('region',{name:'Demand usage'})).toContainText('1 / 101');
  await expect(host.getByRole('region',{name:'Demand usage'})).toContainText('Partial estimated API cost: $0.125');
  await expect(host.getByRole('region',{name:'Demand usage'})).toContainText('LiteLLM saved prices');
  await expect(host.getByRole('region',{name:'Demand usage'})).toContainText('1 unpriced records');
  const calls=await page.evaluate(()=>
    (window as unknown as {saDirectCalls:Array<{command:string;args:unknown}>}).saDirectCalls);
  expect(calls.filter(call=>call.command==='superagent_demand_usage').map(call=>call.args))
    .toEqual([{orchestrationId:'team',ticketId:'task'}, {orchestrationId:'team',ticketId:'task'}]);
  const expectedCommand=dispatchMode==='coordinated' ? 'superagent_submit_coordinated' : 'superagent_submit_to_worker';
  const otherCommand=dispatchMode==='coordinated' ? 'superagent_submit_to_worker' : 'superagent_submit_coordinated';
  const submitted=calls.filter(call=>call.command===expectedCommand);
  expect(submitted).toHaveLength(2);
  expect(submitted.map(call=>(call.args as {expectedTeamRevision:number}).expectedTeamRevision)).toEqual([2,2]);
  expect((submitted[0].args as {workerBotId:string}).workerBotId).toBe('worker-b');
  expect((submitted[0].args as {requestKey:string}).requestKey)
    .toBe((submitted[1].args as {requestKey:string}).requestKey);
  expect(calls.some(call=>call.command==='superagent_submit'
    || call.command===otherCommand)).toBe(false);
  // Choosing a different Team must never carry an old Worker selection forward,
  // even when that same bot is a valid member of both native rosters.
  await host.locator('[data-sa-select="another-team"]').click();
  // Details opens the Team workspace; reopen Runs before inspecting its roster.
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'Load configured Workers'}).click();
  await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toHaveValue('');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
});
}

test('new multi-role Team draft survives workspace redraw and submits exact native roster', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-new-team-draft';
    document.body.appendChild(host);
    const configs: Array<Record<string, unknown>> = [];
    (window as unknown as {saCreateTeamPayload: unknown}).saCreateTeamPayload = null;
    mountSuperagent(host, async (command, args) => {
      if (command === 'bots_list') return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker A',paused:false},
        {id:'worker-b',name:'Worker B',paused:false,avatar:'panda:2'},
        {id:'reviewer',name:'Reviewer',paused:false,avatar:'panda:2'},
      ] as never;
      if (command === 'superagent_list') return [...configs] as never;
      if (command === 'superagent_tickets') return [] as never;
      if (command === 'superagent_roster') return {
        orchestrationId:'created-team',policyRevision:1,coordinatorBotId:'coordinator',
        workerBotIds:['worker','worker-b'],reviewerBotIds:['reviewer'],
        maxWorkerAttempts:3,purpose:'Prioritize thorough verification within explicit time and cost budgets.',
        strategy:'performance',executionReady:false,
      } as never;
      if (command === 'superagent_create') {
        (window as unknown as {saCreateTeamPayload: unknown}).saCreateTeamPayload = args;
        const input = args?.input as Record<string, string>;
        const cfg = {id:'created-team',...input,enabled:false,policyRevision:1,
          workerCount:2,reviewerCount:1};
        configs.push(cfg);
        return cfg as never;
      }
      throw Error('Unexpected command: ' + command);
    });
  });
  const host = page.locator('#sa-new-team-draft');
  await expect(host.getByRole('button',{name:'Create disabled preset'})).toBeDisabled();
  await host.getByRole('combobox',{name:'Example preset'}).selectOption('Economy');
  await expect(host.getByRole('combobox',{name:'Maximum attempts per Demand'})).toHaveValue('1');
  await host.getByRole('combobox',{name:'Example preset'}).selectOption('Performance');
  await expect(host.getByRole('combobox',{name:'Maximum attempts per Demand'})).toHaveValue('3');
  await expect(host.getByRole('combobox',{name:'Optimization strategy'})).toHaveValue('performance');
  await expect(host.getByRole('textbox',{name:'Team purpose'}))
    .toHaveValue('Prioritize thorough verification within explicit time and cost budgets.');
  await host.getByRole('textbox',{name:'Name',exact:true}).fill('Persisted roles');
  await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coordinator');
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker A'}).check();
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker B'}).check();
  await expect(host.getByRole('button',{name:'Create disabled preset'})).toBeEnabled();
  await host.locator('details.sa-new-members summary').click();
  await host.getByRole('group',{name:'Optional Reviewers'}).getByRole('checkbox',{name:/Reviewer/}).check();
  // Worker and Reviewer fixtures both have real native avatar metadata.
  // Selected roles remain exclusive while each picker renders the bot art.
  await expect(host.getByRole('group',{name:'Workers'})
    .locator('.sa-member-choice .bot-avatar.has-art svg')).toHaveCount(1);
  await expect(host.getByRole('group',{name:'Optional Reviewers'})
    .locator('.sa-member-choice .bot-avatar.has-art svg')).toHaveCount(1);
  await host.getByRole('combobox',{name:'Team status'}).selectOption('enabled');
  await host.getByRole('searchbox',{name:'Search Teams'}).fill('another Team');
  await expect(host.locator('details.sa-new-members')).toHaveAttribute('open','');
  await expect(host.locator('input[name="workers"][value="worker-b"]')).toBeChecked();
  await expect(host.locator('input[name="workers"][value="worker"]')).toBeChecked();
  await expect(host.getByRole('group',{name:'Optional Reviewers'})
    .getByRole('checkbox',{name:'Worker A'})).toHaveCount(0);
  await expect(host.locator('input[name="reviewers"][value="reviewer"]')).toBeChecked();
  await expect(host.locator('select[name="coordinatorBotId"]')).toHaveValue('coordinator');
  await expect(host.locator('input[name="workers"][value="worker"]')).toBeChecked();
  await expect(host.locator('select[name="maxWorkerAttempts"]')).toHaveValue('3');
  await expect(host.getByRole('combobox',{name:'Optimization strategy'})).toHaveValue('performance');
  await expect(host.getByRole('textbox',{name:'Team purpose'}))
    .toHaveValue('Prioritize thorough verification within explicit time and cost budgets.');
  await host.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(host.getByRole('button',{name:'Demands / Runs'})).toHaveAttribute('aria-current','page');
  const payload = await page.evaluate(() =>
    (window as unknown as {saCreateTeamPayload: Record<string, unknown>}).saCreateTeamPayload);
  expect(payload).toEqual({
    input:{name:'Persisted roles',coordinatorBotId:'coordinator',workerBotId:'worker'},
    roster:{workerBotIds:['worker','worker-b'],reviewerBotIds:['reviewer']},
    maxWorkerAttempts:3,
    purpose:'Prioritize thorough verification within explicit time and cost budgets.',
    strategy:'performance',
  });
});


test('new multi-role Team rejects a stale native roster after creation without repeating the write', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-stale-created-roster';
    document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {saStaleRosterCalls:string[]}).saStaleRosterCalls=calls;
    let created:Record<string,unknown>|null=null;
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
        {id:'reviewer',name:'Reviewer',paused:false},
      ] as never;
      if(command==='superagent_list')return (created ? [created] : []) as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_create'){
        const input=args?.input as {name:string;coordinatorBotId:string;workerBotId:string};
        created={...input,id:'stale-roster-team',enabled:false,policyRevision:1,
          workerCount:1,reviewerCount:0};
        return created as never;
      }
      if(command==='superagent_roster')return {
        orchestrationId:'stale-roster-team',policyRevision:1,
        coordinatorBotId:'coordinator',workerBotIds:['worker'],
        reviewerBotIds:[],maxWorkerAttempts:2,purpose:'',strategy:'balanced',
        executionReady:true,
      } as never;
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-stale-created-roster');
  await host.getByRole('textbox',{name:'Name',exact:true}).fill('Reviewed Team');
  await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coordinator');
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'}).check();
  await host.locator('details.sa-new-members summary').click();
  await host.getByRole('group',{name:'Optional Reviewers'})
    .getByRole('checkbox',{name:'Reviewer'}).check();
  await host.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(host.getByRole('alert')).toContainText('configured roles could not be verified');
  const calls=await page.evaluate(()=>
    (window as unknown as {saStaleRosterCalls:string[]}).saStaleRosterCalls);
  expect(calls.filter(command=>command==='superagent_create')).toHaveLength(1);
  expect(calls.filter(command=>command==='superagent_roster')).toHaveLength(1);
  expect(calls).not.toContain('superagent_submit');
});


test('Team directory Assign demand opens native scoped Runs without inherited drafts or dispatch', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-assign-demand-route';document.body.appendChild(host);
    const calls:Array<{command:string;args?:Record<string,unknown>}>=[];
    (window as unknown as {saAssignRouteCalls:typeof calls}).saAssignRouteCalls=calls;
    const teams=[
      {id:'team-a',name:'Design Team',coordinatorBotId:'coordinator',
        workerBotId:'worker',enabled:false,policyRevision:1,workerCount:1,reviewerCount:0},
      {id:'team-b',name:'Build Team',coordinatorBotId:'coordinator',
        workerBotId:'worker',enabled:false,policyRevision:1,workerCount:1,reviewerCount:0},
    ];
    mountSuperagent(host,async(command,args)=>{
      calls.push({command,args});
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return teams as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        if((args?.query as {orchestrationId?:string} | undefined)?.orchestrationId!=='team-b')
          throw Error('Native Demand query was not Team scoped');
        return [{id:'demand-b',orchestrationId:'team-b',objective:'Persisted build activity',
          state:'blocked',revision:2,updatedAt:1000,projectId:'project-b'}] as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-assign-demand-route');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Draft for Design Team only');
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('button',{name:'Assign demand to Build Team'}).click();
  await expect(host.getByRole('button',{name:'Demands / Runs'})).toHaveAttribute('aria-current','page');
  await expect(host.getByRole('region',{name:'Selected orchestration'})).toContainText('Build Team');
  await expect(host.getByRole('combobox',{name:'Filter Demands by Team'})).toHaveValue('team-b');
  await expect(host.getByRole('textbox',{name:'Task objective'})).toHaveValue('');
  await expect(host.getByRole('textbox',{name:'Task objective'})).toBeFocused();
  await expect(host.getByRole('region',{name:'All Demands across Teams'}))
    .toContainText('Persisted build activity');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  const calls=await page.evaluate(() =>
    (window as unknown as {saAssignRouteCalls:Array<{command:string;args?:Record<string,unknown>}>})
      .saAssignRouteCalls);
  expect(calls.filter(item=>item.command==='superagent_all_demands')).toEqual([
    {command:'superagent_all_demands',args:{query:{limit:200,orchestrationId:'team-b'}}},
  ]);
  expect(calls.some(item=>/superagent_(submit|preflight|set_enabled|dispatch)/.test(item.command)))
    .toBe(false);
});


for (const route of ['details', 'attention', 'review', 'refresh'] as const) {
  test(`cross-Team ${route} navigation cannot carry an unsent Demand to another Team`, async ({page}) => {
    test.setTimeout(60_000);
    await page.goto('/?bots=sample');
    await page.evaluate(async () => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div');host.id='sa-team-draft-boundary';document.body.appendChild(host);
      const first={id:'team-a',name:'Design Team',coordinatorBotId:'router',
        workerBotId:'worker',enabled:false,policyRevision:1,needsAttentionCount:1};
      const second={...first,id:'team-b',name:'Build Team'};
      let teams=[first,second];
      const calls:string[]=[];
      const mounted=mountSuperagent(host,async command=>{
        calls.push(command);
        if(command==='bots_list')return [
          {id:'router',name:'Router',paused:false},
          {id:'worker',name:'Worker',paused:false},
        ] as never;
        if(command==='superagent_list')return teams as never;
        if(['superagent_tickets','superagent_all_demands','superagent_team_review_inbox'].includes(command))
          return [] as never;
        throw Error('Unexpected native command: '+command);
      });
      (window as unknown as {saDraftBoundary:{calls:string[];removeFirst:()=>Promise<void>}})
        .saDraftBoundary={calls,removeFirst:async()=>{teams=[second];await mounted.refresh();}};
    });
    const host=page.locator('#sa-team-draft-boundary');
    const runs=host.getByRole('button',{name:'Demands / Runs'});
    const teams=host.getByRole('button',{name:'Teams',exact:true});
    const objective=host.getByRole('textbox',{name:'Task objective'});
    const mode=host.getByRole('combobox',{name:'Dispatch'});
    await runs.click();
    await expect(host.getByRole('region',{name:'Selected orchestration'})).toContainText('Design Team');
    await objective.fill('Private draft for Design Team only');
    await mode.selectOption('direct');
    await teams.click();
    // Navigating within the same Team must preserve the local unsent draft.
    await runs.click();
    await expect(objective).toHaveValue('Private draft for Design Team only');
    await expect(mode).toHaveValue('direct');
    if(route==='refresh'){
      await page.evaluate(()=>(window as unknown as {saDraftBoundary:{removeFirst:()=>Promise<void>}})
        .saDraftBoundary.removeFirst());
    }else{
      await teams.click();
      if(route==='details') await host.locator('[data-sa-select="team-b"]').click();
      if(route==='attention') await host.getByRole('button',{name:'Show Demands needing attention for Build Team'}).click();
      if(route==='review') await host.getByRole('button',{name:'Review pending decisions for Build Team'}).click();
      await expect(host).toHaveAttribute('aria-busy','false');
      await runs.click();
    }
    await expect(host.getByRole('region',{name:'Selected orchestration'})).toContainText('Build Team');
    await expect(objective).toHaveValue('');
    await expect(mode).toHaveValue('coordinated');
    await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
    const calls=await page.evaluate(()=>(window as unknown as {saDraftBoundary:{calls:string[]}})
      .saDraftBoundary.calls);
    expect(calls.some(command=>/superagent_(submit|preflight|set_enabled|dispatch|accept)/.test(command))).toBe(false);
  });
}

test('Team detail opens scoped native Demand history without dispatch or inherited filters', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-team-open-runs';document.body.appendChild(host);
    const calls:Array<{command:string;args?:Record<string,unknown>}>=[];
    (window as unknown as {saTeamOpenRunsCalls:typeof calls}).saTeamOpenRunsCalls=calls;
    mountSuperagent(host,async(command,args)=>{
      calls.push({command,args});
      if(command==='bots_list')return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-open',name:'Reusable Team',coordinatorBotId:'router',
          workerBotId:'worker',enabled:false,policyRevision:1,projectId:'project'},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        if((args?.query as {orchestrationId?:string} | undefined)?.orchestrationId!=='team-open')
          throw Error('Native Demand query crossed the selected Team');
        return [{id:'existing-demand',orchestrationId:'team-open',
          objective:'Existing native Demand',state:'blocked',revision:2,
          updatedAt:1000,projectId:'project'}] as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-team-open-runs');
  await host.getByRole('button',{name:'Assign demand / Open runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await expect(host.getByRole('button',{name:'Demands / Runs'})).toHaveAttribute('aria-current','page');
  await expect(global.getByRole('combobox',{name:'Filter Demands by Team'})).toHaveValue('team-open');
  await expect(global).toContainText('Existing native Demand');
  await expect(global).toContainText('1 native Demands loaded.');
  await expect(host.getByRole('textbox',{name:'Task objective'})).toBeFocused();
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  const calls=await page.evaluate(()=>
    (window as unknown as {saTeamOpenRunsCalls:Array<{command:string;args?:Record<string,unknown>}>})
      .saTeamOpenRunsCalls);
  expect(calls.filter(item=>item.command==='superagent_all_demands')).toEqual([
    {command:'superagent_all_demands',args:{query:{limit:200,orchestrationId:'team-open'}}},
  ]);
  expect(calls.some(item=>/superagent_(submit|preflight|stop|accept|grant|dispatch)/.test(item.command)))
    .toBe(false);
});

test('Team attention shortcut queries only native needs-attention states and rejects a stale mixed page',async({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-team-attention-scope';document.body.appendChild(host);
    const queries:Record<string,unknown>[]=[];
    let returnForeignState=false;
    (window as unknown as {saAttentionQueries:typeof queries;saAttentionInvalid:()=>void})
      .saAttentionQueries=queries;
    (window as unknown as {saAttentionInvalid:()=>void}).saAttentionInvalid=()=>{
      returnForeignState=true;
    };
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Other Team',coordinatorBotId:'coordinator',
          workerBotId:'worker',enabled:false,policyRevision:1,needsAttentionCount:0},
        {id:'team-b',name:'Build Team',coordinatorBotId:'coordinator',
          workerBotId:'worker',enabled:false,policyRevision:1,needsAttentionCount:2},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        const query=args?.query as Record<string,unknown> | undefined;
        queries.push({...query});
        if(query?.orchestrationId!=='team-b'||query?.stateFilter!=='needs_attention')
          throw Error('Attention shortcut omitted the native Team/state filter.');
        if(returnForeignState)return [{
          id:'completed-b',orchestrationId:'team-b',objective:'Already complete',
          state:'completed',revision:1,updatedAt:1003,
        }] as never;
        return [
          {id:'blocked-b',orchestrationId:'team-b',objective:'Blocked deployment',
            state:'blocked',revision:1,updatedAt:1002},
          {id:'failed-b',orchestrationId:'team-b',objective:'Failed regression',
            state:'failed',revision:1,updatedAt:1001},
        ] as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-team-attention-scope');
  await host.getByRole('button',{name:'Show Demands needing attention for Build Team'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await expect(global.getByRole('combobox',{name:'Filter Demands by Team'})).toHaveValue('team-b');
  await expect(global).toContainText('Blocked deployment');
  await expect(global).toContainText('Failed regression');
  await expect(global).toContainText('2 native Demands loaded.');
  await page.evaluate(()=>(window as unknown as {saAttentionInvalid:()=>void}).saAttentionInvalid());
  await global.getByRole('button',{name:'Refresh selected Team'}).click();
  await expect(host.getByRole('alert')).toContainText('out-of-scope records');
  await expect(global.getByRole('button',{name:'Open demand'})).toHaveCount(0);
  const queries=await page.evaluate(()=>
    (window as unknown as {saAttentionQueries:Record<string,unknown>[]}).saAttentionQueries);
  expect(queries).toEqual([
    {limit:200,orchestrationId:'team-b',stateFilter:'needs_attention'},
    {limit:200,orchestrationId:'team-b',stateFilter:'needs_attention'},
  ]);
});

test('Team review shortcut opens an isolated native decision inbox without approving anything',async({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-team-review-route';document.body.appendChild(host);
    const calls:Array<{command:string;args?:Record<string,unknown>}>=[];
    let invalidPage=false;
    (window as unknown as {saReviewRouteCalls:typeof calls;saReviewRouteInvalid:()=>void})
      .saReviewRouteCalls=calls;
    (window as unknown as {saReviewRouteInvalid:()=>void}).saReviewRouteInvalid=()=>{
      invalidPage=true;
    };
    mountSuperagent(host,async(command,args)=>{
      calls.push({command,args});
      if(command==='bots_list')return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Unrelated Team',coordinatorBotId:'lead',workerBotId:'worker',
          enabled:false,policyRevision:1,waitingApprovalCount:1,waitingReviewCount:0},
        {id:'team-b',name:'Review Team',coordinatorBotId:'lead',workerBotId:'worker',
          enabled:false,policyRevision:1,waitingApprovalCount:1,waitingReviewCount:1},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_team_review_inbox'){
        if(args?.orchestrationId!=='team-b'||args?.limit!==200)
          throw Error('Review shortcut was not scoped to the selected Team.');
        return [{
          id:invalidPage?'foreign-review':'review-b',
          orchestrationId:invalidPage?'team-a':'team-b',
          objective:'Verify release evidence',state:'waiting_approval',
          revision:3,updatedAt:2000,
        }] as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-team-review-route');
  await host.getByRole('button',{name:'Review pending decisions for Review Team'}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await expect(host.getByRole('button',{name:'Review inbox',exact:true}))
    .toHaveAttribute('aria-current','page');
  await expect(inbox.getByRole('combobox',{name:'Filter review inbox by Team'}))
    .toHaveValue('team-b');
  await expect(inbox).toContainText('Verify release evidence');
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(1);
  await page.evaluate(()=>(window as unknown as {saReviewRouteInvalid:()=>void}).saReviewRouteInvalid());
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await expect(host.getByRole('alert')).toContainText('out-of-scope decisions');
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(0);
  const calls=await page.evaluate(()=>
    (window as unknown as {saReviewRouteCalls:Array<{command:string;args?:Record<string,unknown>}>})
      .saReviewRouteCalls);
  expect(calls.filter(entry=>entry.command==='superagent_team_review_inbox')
    .map(entry=>entry.args)).toEqual([
      {limit:200,orchestrationId:'team-b'},
      {limit:200,orchestrationId:'team-b'},
    ]);
  expect(calls.some(entry=>/superagent_(accept|reject|submit|grant|dispatch|stop|retry)/.test(entry.command)))
    .toBe(false);
});

test('Team strategy changes through native CAS and persists after refresh',async({page})=>{
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-team-strategy-test';document.body.appendChild(host);
    const team={id:'team',name:'Reusable',coordinatorBotId:'coordinator',workerBotId:'worker',
      enabled:false,policyRevision:2};
    let roster={orchestrationId:'team',policyRevision:2,coordinatorBotId:'coordinator',
      workerBotIds:['worker'],reviewerBotIds:[],maxWorkerAttempts:2,
      purpose:'',strategy:'balanced',executionReady:true};
    const calls:unknown[]=[];
    (window as unknown as {saStrategyCalls:unknown[]}).saStrategyCalls=calls;
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [{id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return [team] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_roster')return roster as never;
      if(command==='superagent_team_strategy_update'){
        calls.push(args);
        if(args?.orchestrationId!=='team' || args?.expectedRevision!==2)
          throw Error('Unscoped native strategy mutation');
        roster={...roster,policyRevision:3,purpose:String(args.purpose),strategy:String(args.strategy)};
        team.policyRevision=3;
        return roster as never;
      }
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-team-strategy-test');
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('button',{name:'Load native members'}).click();
  await host.locator('form[data-sa-form="team-strategy"] textarea[name="purpose"]')
    .fill('Automate reliable tests');
  await host.locator('form[data-sa-form="team-strategy"] select[name="strategy"]')
    .selectOption('performance');
  await host.getByRole('button',{name:'Save Team purpose and strategy'}).click();
  await expect(host.locator('form[data-sa-form="team-strategy"] textarea[name="purpose"]'))
    .toHaveValue('Automate reliable tests');
  await expect(host.locator('form[data-sa-form="team-strategy"] select[name="strategy"]'))
    .toHaveValue('performance');
  const calls=await page.evaluate(()=>(window as unknown as {saStrategyCalls:unknown[]}).saStrategyCalls);
  expect(calls).toEqual([{orchestrationId:'team',expectedRevision:2,
    purpose:'Automate reliable tests',strategy:'performance'}]);
});

test('native policy blocker prevents edits hidden by the paginated Ticket view',async({page})=>{
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-policy-blocked';document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {nativePolicyCalls:string[]}).nativePolicyCalls=calls;
    const team={id:'team',name:'Reusable',coordinatorBotId:'coordinator',workerBotId:'worker',
      enabled:false,policyRevision:4,policyEditBlocker:'Active or reviewable Demands prevent Team policy edits.'};
    const mounted=mountSuperagent(host,async command=>{
      calls.push(command);
      if(command==='bots_list')return [{id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return [team] as never;
      if(command==='superagent_tickets')return [{id:'recent',orchestrationId:'team',objective:'Closed',
        state:'completed',revision:1}] as never;
      if(command==='superagent_roster')return {orchestrationId:'team',policyRevision:4,
        coordinatorBotId:'coordinator',workerBotIds:['worker'],reviewerBotIds:[],
        maxWorkerAttempts:2,executionReady:true} as never;
      throw Error('Unexpected native command '+command);
    });
    (window as unknown as {liftBlocker:()=>Promise<void>}).liftBlocker=async()=>{
      team.policyEditBlocker='';await mounted.refresh();
    };
  });
  const host=page.locator('#sa-policy-blocked');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(host.getByRole('button',{name:'Save preset'})).toBeDisabled();
  await expect(host.getByText('Team policy edit blocked:',{exact:false})).toContainText('Active or reviewable');
  await host.locator('form[data-sa-form="edit"]').dispatchEvent('submit');
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('button',{name:'Load native members'}).click();
  await expect(host.getByRole('button',{name:'Save configured roles'})).toBeDisabled();
  await expect(host.getByRole('button',{name:'Save Worker attempt budget'})).toBeDisabled();
  await host.locator('form[data-sa-form="attempt-budget"]').dispatchEvent('submit');
  const calls=await page.evaluate(()=>(window as unknown as {nativePolicyCalls:string[]}).nativePolicyCalls);
  expect(calls).not.toContain('superagent_update');
  expect(calls).not.toContain('superagent_roster_update');
  expect(calls).not.toContain('superagent_worker_attempt_limit_update');
  await page.evaluate(async()=>await (window as unknown as {liftBlocker:()=>Promise<void>}).liftBlocker());
  await expect(host.getByRole('button',{name:'Save configured roles'})).toBeEnabled();
  await expect(host.getByRole('button',{name:'Save Worker attempt budget'})).toBeEnabled();
});

test('native Worker roster rejects foreign and stale Team policies before exposing selections', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-roster-integrity-test';
    document.body.appendChild(host);
    const state = {revision: 2, teamId: 'another-team'};
    (window as unknown as {saRosterIntegrity: typeof state}).saRosterIntegrity = state;
    mountSuperagent(host, async command => {
      if (command === 'bots_list') return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker-a',name:'Worker A',paused:false},
        {id:'worker-b',name:'Worker B',paused:false},
      ] as never;
      if (command === 'superagent_list') return [{
        id:'team',name:'Team',coordinatorBotId:'coordinator',
        workerBotId:'worker-a',workerCount:2,reviewerCount:0,
        enabled:true,policyRevision:2,
      }] as never;
      if (command === 'superagent_tickets') return [] as never;
      if (command === 'superagent_roster') return {
        orchestrationId:state.teamId,policyRevision:state.revision,
        coordinatorBotId:'coordinator',workerBotIds:['worker-a','worker-b'],
        reviewerBotIds:[],maxWorkerAttempts:2,purpose:'',strategy:'balanced',
        executionReady:false,
      } as never;
      throw Error('Unexpected command '+command);
    });
  });
  const host = page.locator('#sa-roster-integrity-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const load = host.getByRole('button',{name:'Load configured Workers'});
  await load.click();
  await expect(host.getByRole('alert')).toContainText('Native Team roster identity');
  await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toHaveCount(0);
  await page.evaluate(() => {
    const state = (window as unknown as {saRosterIntegrity: {revision:number;teamId:string}})
      .saRosterIntegrity;
    state.teamId = 'team';
    state.revision = 3;
  });
  await load.click();
  await expect(host.getByRole('alert')).toContainText('Native Team roster identity');
  await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toHaveCount(0);
  await page.evaluate(() => {
    (window as unknown as {saRosterIntegrity: {revision:number;teamId:string}})
      .saRosterIntegrity.revision = 2;
  });
  await load.click();
  await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toBeVisible();
  await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toHaveValue('');
  // A refreshed directory can remain at revision 2 while the separate roster
  // read returns revision 3. Never expose that unreviewed membership.
  await host.getByRole('combobox',{name:'Worker for this Demand'}).selectOption('worker-b');
  await page.evaluate(() => {
    (window as unknown as {saRosterIntegrity: {revision:number;teamId:string}})
      .saRosterIntegrity.revision = 3;
  });
  await host.getByRole('button',{name:'Refresh',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('Native Team roster identity');
  await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toHaveCount(0);
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await page.evaluate(() => {
    (window as unknown as {saRosterIntegrity: {revision:number;teamId:string}})
      .saRosterIntegrity.revision = 2;
  });
  await load.click();
  await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toBeVisible();
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
});

for (const failedRefresh of [false,true]) for (const rejectRetiredRoster of [false,true]) {
  test('native roster refresh retires a held ' + (rejectRetiredRoster ? 'failure' : 'success') +
    ' after a ' + (failedRefresh ? 'failed' : 'successful') + ' directory read', async ({page}) => {
    await page.goto('/?bots=sample');
    await page.evaluate(async ({failedRefresh,rejectRetiredRoster}) => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div');
      host.id='sa-retired-roster-test'; document.body.appendChild(host);
      let held=false, reads=0, refreshing=false;
      let release:()=>void=()=>{};
      const seen:string[]=[];
      const ui=mountSuperagent(host, async command=>{
        seen.push(command);
        if(command==='bots_list') return [
          {id:'coordinator',name:'Coordinator',paused:false},
          {id:'worker-a',name:'Worker A',paused:false},
          {id:'worker-b',name:'Worker B',paused:false},
        ] as never;
        if(command==='superagent_list') {
          if(refreshing && failedRefresh) throw Error('New directory read failed.');
          return [{id:'team',name:'Team',coordinatorBotId:'coordinator',
            workerBotId:'worker-a',workerCount:2,reviewerCount:0,
            enabled:true,policyRevision:2}] as never;
        }
        if(command==='superagent_tickets') return [] as never;
        if(command==='superagent_roster') {
          if(++reads===1) {
            await new Promise<void>(resolve=>{release=resolve;held=true;});
            if(rejectRetiredRoster) throw Error('Retired roster IPC failure.');
          }
          return {orchestrationId:'team',policyRevision:2,coordinatorBotId:'coordinator',
            workerBotIds:['worker-a','worker-b'],reviewerBotIds:[],maxWorkerAttempts:2,
            purpose:'',strategy:'balanced',executionReady:false} as never;
        }
        throw Error('Unexpected native command: '+command);
      });
      Object.assign(window,{saRetiredRosterHeld:()=>held,saReleaseRetiredRoster:()=>release(),
        saRefreshRetiredRoster:async()=>{refreshing=true;try{await ui.refresh();}finally{refreshing=false;}},
        saRetiredRosterCalls:()=>seen});
    },{failedRefresh,rejectRetiredRoster});
    type Controls={saRetiredRosterHeld:()=>boolean;saReleaseRetiredRoster:()=>void;
      saRefreshRetiredRoster:()=>Promise<void>;saRetiredRosterCalls:()=>string[]};
    const host=page.locator('#sa-retired-roster-test');
    await host.getByRole('button',{name:'Demands / Runs'}).click();
    const load=host.getByRole('button',{name:'Load configured Workers'});
    await load.click();
    await page.waitForFunction(()=>(window as unknown as Controls).saRetiredRosterHeld());
    await page.evaluate(()=>(window as unknown as Controls).saRefreshRetiredRoster());
    await page.evaluate(()=>(window as unknown as Controls).saReleaseRetiredRoster());
    await expect(host).toHaveAttribute('aria-busy','false');
    await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toHaveCount(0);
    await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
    await expect(host).not.toContainText('Retired roster IPC failure.');
    if(failedRefresh) await expect(host.getByRole('alert')).toContainText('New directory read failed.');
    await load.click();
    await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toBeVisible();
    await expect(host.getByRole('combobox',{name:'Worker for this Demand'})).toHaveValue('');
    await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
    const seen=await page.evaluate(()=>(window as unknown as Controls).saRetiredRosterCalls());
    expect(seen.filter(command=>command==='superagent_roster')).toHaveLength(2);
    expect(seen.every(command=>['bots_list','superagent_list','superagent_tickets',
      'superagent_roster'].includes(command))).toBe(true);
  });
}

test('native SuperAgent manual dispatch requires opt-in and supports explicit revocation',async ({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  const bar=page.locator('.sidebar-bots-bar');
  if(await bar.getAttribute('aria-pressed')!=='true')await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await expect(sidebar).toBeVisible();
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const dialog=page.getByRole('region',{name:'Orchestrations'});
  await dialog.getByRole('textbox',{name:'Name'}).fill('Issue Resolution');
  await dialog.getByRole('combobox',{name:'Coordinator'}).selectOption({label:'Scout'});
  await dialog.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'}).check();
  await dialog.getByRole('button',{name:'Create disabled preset'}).click();
  // Wait for the native create ACK and the Runs view, not the click itself.
  // The CI host can complete a native reload after the usual 5s assertion window.
  await expect(dialog.locator('.sa-list .sa-item strong')).toHaveText('Issue Resolution', {timeout:15_000});
  await expect(dialog.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await dialog.getByRole('button',{name:'Enable manual'}).click();
  await dialog.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(dialog.getByRole('button',{name:'Disable',exact:true})).toBeVisible();
  await expect(dialog.locator('#superagent-host')).toHaveAttribute('aria-busy','false');
  await dialog.getByRole('textbox',{name:'Task objective'}).fill('Inspect a disposable fixture');
  await dialog.getByRole('combobox',{name:'Dispatch'}).selectOption('direct');
  await expect(dialog.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await dialog.getByRole('button',{name:'Review native preflight'}).click();
  await expect(dialog.getByRole('region',{name:'Native demand preflight'}))
    .toContainText('Eligible for manual read-only admission now.');
  await dialog.getByRole('button',{name:'Dispatch manually'}).click();
  await expect(dialog.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('No write grant is issued.');
  await dialog.getByRole('button',{name:'Confirm',exact:true}).click();
  const row=dialog.locator('.sa-tickets li',{hasText:'Inspect a disposable fixture'});
  await expect(row).toContainText('running');
  await expect(dialog.locator('.sa-list .sa-counts')).toHaveText('1 tasks · 1 running · 0 blocked');
  // Native admission pins and expands the acknowledged Ticket automatically.
  const toggle=row.getByRole('button',{name:'View evidence'});
  await expect(toggle).toHaveAttribute('aria-expanded','true');
  const details=dialog.getByRole('region',{name:'Ticket evidence'});
  await expect(details).toContainText('Ticket ID');
  await expect(details).toContainText('local-user');
  await expect(details).toContainText('No side effects allowed');
  await expect(details).toContainText('Attempt 1');
  await expect(details).toContainText('admitted');
  await expect(details.locator('.sa-audit-list li').first()).toContainText(' · admitted · ');
  await row.getByRole('button',{name:'Stop'}).click();
  await dialog.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(row).toContainText('stopped');
  await expect(dialog.locator('.sa-list .sa-counts')).toHaveText('1 tasks · 0 running · 0 blocked');
  await expect(details).toContainText('Revoked');
  await expect(details).toContainText('stopped');
  await expect(row.getByRole('button',{name:'Accept evidence'})).toHaveCount(0);
});


test('native SuperAgent preset edit and deletion require unused disabled configuration',async ({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  const bar=page.locator('.sidebar-bots-bar');
  if(await bar.getAttribute('aria-pressed')!=='true')await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await expect(sidebar).toBeVisible();
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const dialog=page.getByRole('region',{name:'Orchestrations'});
  await dialog.getByRole('textbox',{name:'Name'}).fill('Safe default');
  await dialog.getByRole('combobox',{name:'Coordinator'}).selectOption({label:'Scout'});
  await dialog.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'}).check();
  await page.evaluate(() => {
    const host = document.querySelector('#superagent-host');
    const events: Array<{type:string; busy:string|null; name:string; coordinator:string; workers:string[]}> = [];
    Object.assign(window, {__saPresetCreateIngress: events});
    const capture = (event: Event) => {
      const form = event.type === 'submit' ? event.target :
        event.target instanceof Element ? event.target.closest('button[type="submit"]')?.closest('form') : null;
      if (!(form instanceof HTMLFormElement) || !host?.contains(form) ||
          form.dataset.saForm !== 'create' || events.length >= 12) return;
      const data = new FormData(form);
      events.push({type:event.type,busy:host.getAttribute('aria-busy'),
        name:String(data.get('name') ?? ''), coordinator:String(data.get('coordinatorBotId') ?? ''),
        workers:data.getAll('workers').map(String)});
    };
    for (const type of ['pointerdown','click','submit']) document.addEventListener(type,capture,true);
  });
  const ingress = () => page.evaluate(() =>
    (window as unknown as {__saPresetCreateIngress:Array<{type:string;busy:string|null;name:string;coordinator:string;workers:string[]}>}).__saPresetCreateIngress);
  try {
    await expect(dialog.getByRole('textbox',{name:'Name'})).toHaveValue('Safe default');
    await expect(dialog.getByRole('combobox',{name:'Coordinator'}).locator('option:checked')).toHaveText('Scout');
    await expect(dialog.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'})).toBeChecked();
    await dialog.getByRole('button',{name:'Create disabled preset'}).click();
    // Preserve the full-shell journey and existing deadline.
    await expect(dialog.locator('.sa-list .sa-item strong'))
      .toHaveText('Safe default',{timeout:15_000});
    const submitted = (await ingress()).filter(event => event.type === 'submit');
    expect(submitted).toHaveLength(1);
    expect(submitted[0]).toMatchObject({busy:'false',name:'Safe default'});
    expect(submitted[0].coordinator).not.toBe('');
    expect(submitted[0].workers).toHaveLength(1);
  } catch (failure) {
    // Read the preview adapter independently of the rendered directory. Never
    // retry creation or infer native Rust persistence from this test fixture.
    const sample = await page.evaluate(async () => {
      const host = document.querySelector('#superagent-host');
      const {invokeSuperagent} = await import('/src/preview-superagent.ts');
      const configs = await invokeSuperagent<Array<{name:string}>>('superagent_list',{},async()=>[]);
      return {busy:host?.getAttribute('aria-busy'),
        view:host?.querySelector('[aria-current="page"]')?.textContent,
        alert:host?.querySelector('[role="alert"]')?.textContent,
        directoryCount:host?.querySelectorAll('.sa-list .sa-item').length,
        adapterCount:configs.length, adapterHasTeam:configs.some(item=>item.name==='Safe default')};
    }).catch(error => ({diagnosticError:String(error)}));
    console.log('SuperAgent preset create ingress:',JSON.stringify({events:await ingress().catch(()=>[]),sample}));
    throw failure;
  }
  await expect(dialog.getByRole('button',{name:'Demands / Runs'}))
    .toHaveAttribute('aria-current','page');
  await dialog.getByRole('textbox',{name:'Preset title'}).fill('Safely renamed');
  await dialog.getByRole('button',{name:'Save preset'}).click();
  await expect(dialog.locator('.sa-list .sa-item strong')).toHaveText('Safely renamed');
  await expect(dialog.getByRole('button',{name:'Enable manual'})).toBeVisible();
  await dialog.getByRole('button',{name:'Delete unused'}).click();
  await dialog.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(dialog.getByText('No orchestrations created.')).toBeVisible();
});

test('settled Team role edit uses one native revision-bound mutation without dispatch', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-team-role-reuse';
    document.body.appendChild(host);
    const calls:Array<{command:string;args?:Record<string,unknown>}>=[];
    (window as unknown as {saRoleReuseCalls:typeof calls}).saRoleReuseCalls=calls;
    const cfg={id:'reusable',name:'Existing Team',coordinatorBotId:'coordinator',
      workerBotId:'worker',policyRevision:4,enabled:false,ticketCount:1};
    mountSuperagent(host,async(command,args)=>{
      calls.push({command,args});
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [{...cfg}] as never;
      if(command==='superagent_tickets')return [
        {id:'past',orchestrationId:'reusable',objective:'Finished Demand',state:'stopped',revision:3}
      ] as never;
      if(command==='superagent_update') {
        if(args?.orchestrationId!=='reusable'||args?.expectedRevision!==4)
          throw Error('Native policy revision was not preserved');
        const input=args?.input as {name:string;coordinatorBotId:string;workerBotId:string};
        if(input.name!=='Rotated Team'||input.coordinatorBotId!=='worker'||
            input.workerBotId!=='coordinator')throw Error('Invalid role mutation payload');
        Object.assign(cfg,input,{policyRevision:5});
        return {...cfg} as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-team-role-reuse');
  // The editable Team details are deliberately in the first-class Runs view,
  // not the Teams creation screen. Navigate as a user would.
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(host.getByText('Disabled Teams may change primary roles', {exact:false})).toBeVisible();
  await host.getByRole('textbox',{name:'Preset title'}).fill('Rotated Team');
  await host.getByRole('combobox',{name:'Edit coordinator'}).selectOption('worker');
  await host.getByRole('combobox',{name:'Edit worker'}).selectOption('coordinator');
  await host.getByRole('button',{name:'Save preset'}).click();
  await expect(host.locator('.sa-list .sa-item strong')).toHaveText('Rotated Team');
  await expect(host.getByRole('region',{name:'Selected orchestration'}))
    .toContainText('Policy revision 5');
  const calls=await page.evaluate(() =>
    (window as unknown as {saRoleReuseCalls:Array<{command:string;args?:Record<string,unknown>}>})
      .saRoleReuseCalls);
  expect(calls.filter(item=>item.command==='superagent_update')).toHaveLength(1);
  expect(calls.filter(item=>item.command==='superagent_submit'||
    item.command==='superagent_set_enabled'||item.command==='superagent_dispatch_worker'))
    .toHaveLength(0);
});

test('native Team hydration holds controls until the current projection is ready', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-delayed-native-hydration';
    document.body.appendChild(host);
    let release!:()=>void;
    const pending=new Promise<void>(resolve => { release=resolve; });
    (window as unknown as {releaseTeamHydration:()=>void}).releaseTeamHydration=release;
    mountSuperagent(host,async command => {
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') {
        await pending;
        return [{id:'team',name:'Native Team',coordinatorBotId:'coordinator',
          workerBotId:'worker',enabled:false,policyRevision:3}] as never;
      }
      if(command==='superagent_tickets')return [] as never;
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-delayed-native-hydration');
  await expect(host).toHaveAttribute('aria-busy','true');
  await expect(host.getByRole('button',{name:'Demands / Runs'})).toBeDisabled();
  await expect(host.getByRole('searchbox',{name:'Search Teams'})).toBeDisabled();
  await expect(host.getByRole('button',{name:'Create disabled preset'})).toBeDisabled();
  await expect(host.getByRole('combobox',{name:'Example preset'})).toBeEnabled();
  await expect(host.getByRole('textbox',{name:'Name',exact:true})).toBeEnabled();
  // Synthetic submit must not admit/create a Team during native hydration.
  await host.locator('form[data-sa-form="create"]').dispatchEvent('submit');
  await expect(host.getByRole('alert')).toHaveCount(0);
  await page.evaluate(() =>
    (window as unknown as {releaseTeamHydration:()=>void}).releaseTeamHydration());
  await expect(host).toHaveAttribute('aria-busy','false');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(host.getByRole('textbox',{name:'Preset title'})).toHaveValue('Native Team');
  await expect(host.getByRole('combobox',{name:'Edit coordinator'})).toHaveValue('coordinator');
});

test('native SuperAgent clears tickets when switching presets after a failed read', async ({ page }) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    // The native read fails while switching presets: an old approval must
    // not remain accessible under the newly selected configuration.
    const { mountSuperagent } = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-isolation-test';
    document.body.appendChild(host);
    const configs = [
      { id:'preset-one', name:'First preset', coordinatorBotId:'router',
        workerBotId:'worker', enabled:true, policyRevision:1 },
      { id:'preset-two', name:'Second preset', coordinatorBotId:'router',
        workerBotId:'worker', enabled:true, policyRevision:1 },
    ];
    mountSuperagent(host, async (command, args) => {
      if (command === 'bots_list') return [
        { id:'router', name:'Router', paused:false },
        { id:'worker', name:'Worker', paused:false },
      ] as never;
      if (command === 'superagent_list') return configs as never;
      if (command === 'superagent_tickets') {
        if (args?.orchestrationId === 'preset-two') throw new Error('Native ticket read failed');
        return [{
          id:'ticket-from-first-preset', objective:'First preset ticket',
          state:'waiting_approval', revision:3, evidence:'old evidence'
        }] as never;
      }
      throw new Error('Unexpected native command: ' + command);
    });
  });
  const host = page.locator('#sa-isolation-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(host.getByText('First preset ticket')).toBeVisible();
  await expect(host.locator('[data-sa-accept="ticket-from-first-preset"]')).toHaveCount(1);
  await expect(host.locator('.sa-directory .sa-item')).toHaveCount(2);
  await host.locator('.sa-directory .sa-item').filter({hasText:'Second preset'})
    .getByRole('button',{name:'Details'}).click();
  await expect(host.getByRole('alert')).toContainText('Native ticket read failed');
  await expect(host.getByRole('region',{name:'Team overview'})).toContainText('Second preset');
  await expect(host.getByText('First preset ticket')).toHaveCount(0);
  await expect(host.locator('[data-sa-accept]')).toHaveCount(0);
});

test('native finalization snapshot blocks unsafe accept controls without executing them', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-finalization-native'; document.body.appendChild(host);
    (window as unknown as {finalizationActions:string[]}).finalizationActions = [];
    mountSuperagent(host, async command => {
      if(command==='bots_list') return [{id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Test Team',coordinatorBotId:'router',
        workerBotId:'worker',enabled:true,policyRevision:2,
      }] as never;
      if(command==='superagent_tickets') return [{
        id:'ticket',orchestrationId:'team',objective:'Review real evidence',
        state:'waiting_approval',revision:3,evidence:'worker evidence',
      }] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket:{id:'ticket',orchestrationId:'team',objective:'Review real evidence',
          state:'waiting_approval',revision:3,evidence:'worker evidence'},
        mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,
          projectId:'project',expiresAt:1800000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],finalizationGate:'council_required',
        unresolvedExternalEffects:0,
      } as never;
      (window as unknown as {finalizationActions:string[]}).finalizationActions.push(command);
      throw new Error('Unapproved action: '+command);
    });
  });
  const host = page.locator('#sa-finalization-native');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  await expect(host.getByRole('region',{name:'Ticket evidence'}))
    .toContainText('Blocked: native Council task review required');
  await expect(host.getByRole('button',{name:'Accept evidence'})).toBeDisabled();
  await expect(host.getByRole('button',{name:'Accept evidence'}))
    .toHaveAttribute('aria-describedby','sa-finalization-blocked');
  const actions=await page.evaluate(() =>
    (window as unknown as {finalizationActions:string[]}).finalizationActions);
  expect(actions).not.toContain('superagent_accept');
});

test('native Council observation is advisory and never authorizes task completion', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-council-readonly-test';
    document.body.appendChild(host);
    mountSuperagent(host, async command => {
      if (command === 'bots_list') return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if (command === 'superagent_list') return [{
        id:'preset',name:'Council example',coordinatorBotId:'router',
        workerBotId:'worker',enabled:true,policyRevision:2
      }] as never;
      if (command === 'superagent_tickets') return [{
        id:'ticket-one',orchestrationId:'preset',objective:'Review artifact',state:'waiting_approval',
        revision:2,evidence:'worker evidence'
      }] as never;
      if (command === 'superagent_source_thread_links') return [] as never;
      if (command === 'superagent_snapshot') return {
        ticket:{id:'ticket-one',orchestrationId:'preset',objective:'Review artifact',
          state:'waiting_approval',revision:2,evidence:'worker evidence'},
        mandate:{actor:'local-user',authorizationId:'manual',policyRevision:2,
          projectId:'fixture',expiresAt:1800000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],
        council:{nativeStatus:'unverified',nativeRound:1,nativeStale:false,
          nativePassVerified:false,ticketArtifactBound:false}
      } as never;
      throw new Error('Unexpected readonly Council command: '+command);
    });
  });
  const host = page.locator('#sa-council-readonly-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(host.getByRole('button',{name:'View evidence'})).toBeVisible();
  await host.getByRole('button',{name:'View evidence'}).click();
  const note = host.getByRole('note',{name:'Native Council observation'});
  await expect(note).toContainText('unverified');
  await expect(note).toContainText('cannot authorize SuperAgent completion');
  await expect(host.getByRole('heading',{name:'Native Council (advisory)'})).toBeVisible();
});

for (const observation of [
  {name:'current target',frozenTicketRevision:3,reviewStartedAfterBinding:true,
    expected:'Review start after binding verified (timing only)'},
  {name:'target without fresh review',frozenTicketRevision:3,reviewStartedAfterBinding:false,
    expected:'Review start after binding is not verified'},
  {name:'mismatched revision',frozenTicketRevision:2,reviewStartedAfterBinding:true,
    expected:'Binding not verified for this ticket revision'},
]) {
  test(`native Council ${observation.name} remains advisory`, async ({page}) => {
    await page.goto('/?bots=sample');
    await page.evaluate(async ({frozenTicketRevision,reviewStartedAfterBinding}) => {
      const {mountSuperagent} = await import('/src/superagent-ui.ts');
      const host = document.createElement('div');
      host.id = 'sa-council-target-test';
      document.body.appendChild(host);
      const calls: string[] = [];
      (window as unknown as {councilTargetCalls:string[]}).councilTargetCalls = calls;
      const ticket = {id:'ticket-bound',orchestrationId:'preset',objective:'Review artifact',
        state:'waiting_review',revision:3,evidence:'worker evidence'};
      mountSuperagent(host, async command => {
        calls.push(command);
        if (command === 'bots_list') return [
          {id:'router',name:'Router',paused:false},
          {id:'worker',name:'Worker',paused:false},
        ] as never;
        if (command === 'superagent_list') return [{
          id:'preset',name:'Council example',coordinatorBotId:'router',
          workerBotId:'worker',enabled:true,policyRevision:2
        }] as never;
        if (command === 'superagent_tickets') return [ticket] as never;
        if (command === 'superagent_source_thread_links') return [] as never;
        if (command === 'superagent_snapshot') return {
          ticket,
          mandate:{actor:'local-user',authorizationId:'manual',policyRevision:2,
            projectId:'fixture',expiresAt:1800000000000,revoked:false,
            allowedTools:[],allowedSideEffects:false},
          assignments:[{id:'assignment-7',botId:'worker',sessionId:'worker-session',
            state:'finished',attempt:1}],activity:[],
          finalizationGate:'council_required',unresolvedExternalEffects:0,
          council:{nativeStatus:'passed',nativeRound:1,nativeStale:false,
            nativePassVerified:true,ticketArtifactBound:true,frozenAssignmentId:'assignment-7',
            frozenTicketRevision,reviewStartedAfterBinding}
        } as never;
        throw new Error('Unexpected readonly Council command: '+command);
      });
    }, {frozenTicketRevision:observation.frozenTicketRevision,
      reviewStartedAfterBinding:observation.reviewStartedAfterBinding});
    const host = page.locator('#sa-council-target-test');
    await host.getByRole('button',{name:'Demands / Runs'}).click();
    await host.getByRole('button',{name:'View evidence'}).click();
    const evidence = host.getByRole('region',{name:'Ticket evidence'});
    await expect(evidence).toContainText('ticket-bound');
    await expect(evidence).toContainText('waiting_review / 3');
    await expect(evidence).toContainText('Blocked: native Council task review required');
    const note = host.getByRole('note',{name:'Native Council observation'});
    await expect(note).toContainText(observation.expected);
    if (observation.frozenTicketRevision === 3) {
      await expect(note).toContainText('Frozen review target: Assignment assignment-7, Ticket revision 3');
      await expect(note).not.toContainText('Not bound to this ticket artifact');
    } else {
      await expect(note).not.toContainText('Frozen review target:');
      await expect(note).not.toContainText('Review start after binding verified');
    }
    await expect(note).toContainText('cannot authorize SuperAgent completion');
    await expect(host.getByRole('button',{name:'Accept evidence'})).toHaveCount(0);
    const calls=await page.evaluate(() =>
      (window as unknown as {councilTargetCalls:string[]}).councilTargetCalls);
    expect(calls).toContain('superagent_snapshot');
    expect(calls).not.toContain('superagent_accept');
    expect(calls).not.toContain('superagent_reject');
  });
}

test('SuperAgent examples only fill names and leave all authorization disabled', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  const bar=page.locator('.sidebar-bots-bar');
  if(await bar.getAttribute('aria-pressed')!=='true') await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const dialog=page.getByRole('region',{name:'Orchestrations'});
  const example=dialog.getByRole('combobox',{name:'Example preset'});
  const name=dialog.getByRole('textbox',{name:'Name',exact:true});
  await example.selectOption('Software Development');
  await expect(name).toHaveValue('Software Development');
  await expect(dialog.getByText('No orchestrations created.')).toBeVisible();
  await name.fill('Edited safe template');
  await expect(name).toHaveValue('Edited safe template');
  await example.selectOption('Issue Resolution');
  await expect(name).toHaveValue('Issue Resolution');
  await dialog.getByRole('combobox',{name:'Coordinator',exact:true}).selectOption({label:'Scout'});
  await dialog.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'}).check();
  await dialog.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(dialog.locator('.sa-list .sa-item strong')).toHaveText('Issue Resolution');
  await expect(dialog.getByRole('button',{name:'Enable manual'})).toBeVisible();
  await expect(dialog.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
});



for (const eventKind of ['issues.opened', 'issues.reopened', 'issues.assigned', 'pull_request.opened', 'pull_request.reopened', 'pull_request.assigned'] as const) {
test(`explicit ${eventKind} intake confirms exact native source, Worker and dispatch choice`, async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async (eventKind) => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-observed-intake'; document.body.appendChild(host);
    const requests: unknown[] = [];
    const tickets: unknown[] = [];
    let gapVerified = false;
    const prefix = eventKind.startsWith('pull_request.') ? 'pull' : 'issue';
    const team = {id:'team',name:'Issue Team',coordinatorBotId:'router',workerBotId:'worker',
      enabled:true,policyRevision:3,workerCount:1,reviewerCount:0};
    const source = {id:'source',orchestrationId:'team',repository:'owner/repo',
      actorFilter:'trusted',eventKind,mode:'observe',policyRevision:2,lastSequence:6};
    mountSuperagent(host, async (command,args) => {
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return [team] as never;
      if(command==='superagent_tickets') return tickets as never;
      if(command==='superagent_source_list') return [source] as never;
      if(command==='superagent_source_integrity') return {
        sourceId:'source',repository:'owner/repo',repositoryId:456,actorId:123,
        mode:'observe',policyRevision:2,cursorKind:'github_event_identity_high_watermark',
        lastSequence:6,maxReceiptSequence:6,receiptCount:6,permittedReceiptCount:5,
        cursorConsistent:true,receiptCapacityReached:false,historyGapCursor:6,
        historyGapReason:'window_unverified',historyGapOccurrences:1,
        historyGapVerifiedAt:gapVerified?1794444000000:null,
        historyGapVerifiedSequence:gapVerified?6:null,
        backgroundSelected:gapVerified,nextAction:gapVerified?'explicit_observe_available':'investigate_unverified_github_history',
        observationalOnly:true,
      } as never;
      if(command==='superagent_source_poll_authenticated') {
        gapVerified=true;
        return {scanned:1,recorded:0,duplicates:1,selfIgnored:0,pagesFetched:1} as never;
      }
      if(command==='superagent_source_decisions') return [
        {sourceId:'source',deliveryId:'6',eventKind,subjectKey:prefix+':47',
          decision:'observed_permitted',sequence:6,policyRevision:2,at:1794444000000},
        {sourceId:'source',deliveryId:'5',eventKind,subjectKey:prefix+':42',
          decision:'observed_permitted',sequence:5,policyRevision:2,at:1794444000000,occurredAt:1794443940000},
        {sourceId:'source',deliveryId:'4',eventKind,subjectKey:prefix+':43',
          decision:'observed_permitted',sequence:4,policyRevision:1,at:1794444000000},
        {sourceId:'source',deliveryId:'3',eventKind,subjectKey:prefix+':44',
          decision:'observed_denied',sequence:3,policyRevision:2,at:1794444000000},
        {sourceId:'source',deliveryId:'2',eventKind:eventKind==='issues.opened'?'issues.reopened':'issues.opened',
          subjectKey:prefix+':45',decision:'observed_permitted',sequence:2,policyRevision:2,at:1794444000000},
        {sourceId:'source',deliveryId:'1',eventKind,subjectKey:(prefix==='issue'?'pull':'issue')+':46',
          decision:'observed_permitted',sequence:1,policyRevision:2,at:1794444000000},
      ] as never;
      if(command==='superagent_ticket' && args?.ticketId==='native-issue-demand') return tickets[0] as never;
      if(command==='superagent_source_preflight_demand') {
        const input=args?.input as {orchestrationId:string;teamRevision:number;sourceId:string;sourceRevision:number;
          workerBotId:string;deliveryId:string;coordinated:boolean;objective:string};
        host.dataset.preflight=JSON.stringify(input);
        return {...input,teamRevision:host.dataset.stalePreflight==='true'?input.teamRevision-1:input.teamRevision,
          repository:'owner/repo',subjectKey:prefix+':42',requestedWorkerBotId:input.workerBotId,
          selectedBotId:input.coordinated?'router':'worker',initialRole:input.coordinated?'coordinator':'worker',
          objectiveBytes:new TextEncoder().encode(input.objective).length,
          observationalOnly:true,requiresLiveAdmissionRecheck:true,
          mandateIssued:false,providerDispatched:false,allowedSideEffects:false} as never;
      }
      if(command==='superagent_stage_observed_issue') {
        requests.push(args?.input);
        host.dataset.requests = JSON.stringify(requests);
        const ticket={id:'native-issue-demand',orchestrationId:'team',objective:'Inspect issue',
          state:'blocked',revision:1,evidence:null};
        tickets.push(ticket);
        return ticket as never;
      }
      throw new Error('Unexpected command: '+command);
    });
  }, eventKind);
  const host=page.locator('#sa-observed-intake');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.getByRole('button',{name:'Load sources'}).click();
  await host.getByRole('button',{name:'View decisions'}).click();
  const timeline = host.getByRole('region',{name:'Source decisions'});
  await expect(timeline.locator('li').filter({hasText:'Delivery 5'})).toContainText('Received');
  await expect(timeline.locator('li').filter({hasText:'Delivery 5'})).not.toContainText('Occurred Unavailable');
  await expect(timeline.locator('li').filter({hasText:'Delivery 4'})).toContainText('Occurred Unavailable');
  await expect(timeline.locator('li').filter({hasText:'Delivery 6'})).toContainText('Occurred Unavailable');
  const pull = eventKind.startsWith('pull_request.');
  const label = pull ? 'pull request' : 'issue';
  const titleLabel = pull ? 'Pull request' : 'Issue';
  const coordinated = eventKind.endsWith('.reopened');
  const authorizeDispatch = coordinated || eventKind.endsWith('.assigned');
  const issues=host.getByRole('combobox',{name:'Observed '+label});
  await expect(issues.locator('option')).toHaveCount(2);
  await expect(issues.locator('option[value="6"]')).toHaveCount(0);
  await host.getByRole('button',{name:'Inspect source health'}).click();
  await expect(host.getByRole('region',{name:'Source integrity'})).toContainText('New '+label+' Demand staging is blocked');
  await expect(host.getByRole('button',{name:'Review '+label+' Demand'})).toHaveCount(0);
  await expect(host).not.toHaveAttribute('data-requests',/./);
  await host.getByRole('button',{name:'Poll authenticated GitHub'}).click();
  await expect(host.getByText('Authenticated bounded poll:',{exact:false})).toBeVisible();
  await host.getByRole('button',{name:'View decisions'}).click();
  await host.getByRole('button',{name:'Inspect source health'}).click();
  await expect(host.getByRole('region',{name:'Source integrity'})).toContainText('was verified by a later bounded feed');
  await expect(issues.locator('option')).toHaveCount(2);
  await issues.selectOption('5');
  await host.getByRole('combobox',{name:titleLabel+' Worker'}).selectOption('worker');
  await host.getByRole('combobox',{name:'Initial role'}).selectOption(coordinated?'coordinator':'worker');
  await host.getByRole('textbox',{name:titleLabel+' Demand objective'}).fill('Inspect issue');
  const dispatch = host.getByRole('checkbox',{name:'Authorize initial read-only dispatch'});
  await expect(dispatch).not.toBeChecked();
  if (authorizeDispatch) await dispatch.check();
  const continuation = host.getByRole('checkbox',{name:/Authorize one read-only Worker continuation/});
  await expect(continuation).not.toBeChecked();
  if (coordinated) await continuation.check();
  if (eventKind==='issues.opened') {
    await host.evaluate(el => {el.dataset.stalePreflight='true';});
    await host.getByRole('button',{name:'Review '+label+' Demand'}).click();
    await expect(host.getByText('Native observed Demand preflight is inconsistent.',{exact:false})).toBeVisible();
    await expect(host.getByRole('button',{name:'Confirm',exact:true})).toHaveCount(0);
    await expect(host).not.toHaveAttribute('data-requests',/./);
    await host.evaluate(el => {delete el.dataset.stalePreflight;});
    await issues.selectOption('5');
    await host.getByRole('combobox',{name:titleLabel+' Worker'}).selectOption('worker');
    await host.getByRole('combobox',{name:'Initial role'}).selectOption(coordinated?'coordinator':'worker');
    await host.getByRole('textbox',{name:titleLabel+' Demand objective'}).fill('Inspect issue');
    if (authorizeDispatch) await dispatch.check();
  }
  await host.getByRole('button',{name:'Review '+label+' Demand'}).click();
  await expect(host.getByText((authorizeDispatch?'Stage and authorize dispatch for ':'Stage ')+'owner/repo '+(pull?'pull':'issue')+':42',{exact:false})).toBeVisible();
  const preview=JSON.parse((await host.getAttribute('data-preflight'))!);
  expect(preview).toMatchObject({orchestrationId:'team',workerBotId:'worker',sourceId:'source',
    deliveryId:'5',sourceRevision:2,teamRevision:3,coordinated,objective:'Inspect issue'});
  await expect(host).not.toHaveAttribute('data-requests',/./);
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByText('Native '+label+' Demand native-issue-demand recorded',{exact:false})).toBeVisible();
  const requests=JSON.parse((await host.getAttribute('data-requests'))!);
  expect(requests).toEqual([{orchestrationId:'team',workerBotId:'worker',objective:'Inspect issue',
    coordinated,authorizeDispatch,...(coordinated?{continueAfterCoordinator:true}:{}),
    sourceId:'source',deliveryId:'5',sourceRevision:2,teamRevision:3,requestKey:expect.any(String)}]);
});
}

test('Off and Observe source controls expose durable native receipts without Auto', async ({page}) => {
  // Multiple sequential native-control interactions can exceed the default 20s CI budget.
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-source-test'; document.body.appendChild(host);
    const sources: Array<Record<string, unknown>> = [];
    const presets = ['one','two'].map(id => ({
      id,name:id,coordinatorBotId:'router',workerBotId:'worker',
      enabled:true,policyRevision:1
    }));
    mountSuperagent(host, async (command,args) => {
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return presets as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_source_list') return sources.filter(
        s=>s.orchestrationId===args?.orchestrationId) as never;
      if(command==='superagent_source_create') {
        const s={id:'source',orchestrationId:args?.orchestrationId,
          repository:args?.repository,actorFilter:args?.actorFilter,
          eventKind:args?.eventKind,mode:'off',policyRevision:1,lastSequence:2};
        sources.push(s); return s as never;
      }
      if(command==='superagent_source_set_mode') {
        const s=sources.find(s=>s.id===args?.sourceId);
        if(!s || s.policyRevision!==args?.expectedRevision ||
          !['off','observe'].includes(String(args?.mode))) throw new Error('Revision mismatch');
        s.mode=args?.mode; s.policyRevision=Number(s.policyRevision)+1;
        return s as never;
      }
      if(command==='superagent_source_integrity') {
        const src = sources.find(item => item.id === args?.sourceId);
        if (!src) throw new Error('Unknown native source');
        return {
          sourceId:src.id,repository:src.repository,mode:src.mode,
          policyRevision:src.policyRevision,cursorKind:'github_event_identity_high_watermark',
          lastSequence:src.lastSequence,receiptCount:1,permittedReceiptCount:1,
          maxReceiptSequence:3,cursorConsistent:false,receiptCapacityReached:false,
          nextAction:'investigate_cursor_receipt_mismatch',observationalOnly:true,
          lastEventsFailure:{stage:'fetch_failed',policyRevision:2,cursorSequence:2,
            firstAt:1794444000000,lastAt:1794444001000,occurrences:2}
        } as never;
      }
      if(command==='superagent_source_decisions') return [{
        sourceId:args?.sourceId,deliveryId:'delivery-2',
        eventKind:'issues.opened',subjectKey:'issue:42',sequence:2,
        decision:'observed_permitted',policyRevision:2,at:1794444000000
      }] as never;
      throw new Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-source-test');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await expect(host.getByText('Authenticated GitHub Events polling is bounded',{exact:false})).toBeVisible();
  await host.getByRole('button',{name:'Load sources'}).click();
  await expect(host.getByText('No event sources configured.')).toBeVisible();
  // These actions are surfaced by the native GitHub Events adapter, not
  // inferred from issue/review text or mistaken for Council acceptance.
  const kinds = host.getByRole('combobox',{name:'Event class'});
  await expect(kinds.locator('option[value="pull_request.closed"]')).toHaveCount(1);
  await expect(kinds.locator('option[value="pull_request_review.submitted"]')).toHaveCount(1);
  await expect(kinds.locator('option[value="pull_request_review_comment.created"]')).toHaveCount(1);
  await expect(kinds.locator('option[value="pull_request_review.dismissed"]')).toHaveCount(1);
  // New source classes are native-backed and stay Off until explicitly enabled.
  for(const kind of [
    'issues.assigned','issues.unassigned','issues.labeled','issues.unlabeled',
    'pull_request.merged','pull_request.assigned','pull_request.unassigned',
    'pull_request.labeled','pull_request.unlabeled'
  ]) {
    await expect(kinds.locator('option[value="'+kind+'"]')).toHaveCount(1);
  }
  await kinds.selectOption('pull_request.merged');
  await host.getByRole('textbox',{name:'Repository (owner/name)'}).fill('test/fixture');
  await host.getByRole('textbox',{name:'Exact actor'}).fill('trusted-bot');
  await host.getByRole('button',{name:'Add source (Off)'}).click();
  await expect(host.locator('.sa-source-list')).toContainText('test/fixture');
  await expect(host.locator('.sa-source-list')).toContainText('pull_request.merged');
  await expect(host.locator('.sa-source-list')).toContainText('off');
  await host.getByRole('button',{name:'Enable Observe'}).click();
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.locator('.sa-source-list')).toContainText('observe');
  await host.getByRole('button',{name:'Inspect source health'}).click();
  const integrity = host.getByRole('region',{name:'Source integrity'});
  await expect(integrity).toContainText('GitHub Events high-watermark');
  await expect(integrity).toContainText('investigate_cursor_receipt_mismatch');
  await expect(integrity).toContainText('Cursor behind durable receipts');
  await expect(integrity).toContainText('Last recorded Events failure');
  await expect(integrity).toContainText('Authenticated fetch failed');
  await expect(integrity).toContainText('2 occurrence(s)');
  await expect(integrity).toContainText('Historical diagnostic, not current connectivity');
  await expect(integrity).toContainText('Observation only.');
  await expect(host.locator('[data-sa-next-mode="auto"]')).toHaveCount(0);
  await host.getByRole('button',{name:'View decisions'}).click();
  await expect(host.getByRole('region',{name:'Source decisions'})).toContainText('observed_permitted');
  await expect(host.getByRole('region',{name:'Source decisions'})).toContainText('issue:42');
  await expect(host.locator('[data-sa-next-mode="auto"]')).toHaveCount(0);
  // Details and Assign demand are different actions; a Team selector must
  // resolve to exactly one control even when both are available.
  await expect(host.locator('[data-sa-select="two"]')).toHaveCount(1);
  await expect(host.getByRole('button',{name:'Assign demand to two'})).toHaveCount(1);
  await host.locator('[data-sa-select="two"]').click();
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await expect(host.locator('.sa-source-list')).toHaveCount(0);
  await host.getByRole('button',{name:'Load sources'}).click();
  await expect(host.getByText('No event sources configured.')).toBeVisible();
  await expect(host.getByRole('region',{name:'Source decisions'})).toHaveCount(0);
  await expect(host.getByRole('region',{name:'Source integrity'})).toHaveCount(0);
});


test('failed native refresh retires GitHub source decisions and health until reinspection', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-source-refresh-test'; document.body.appendChild(host);
    let failure = '', deliveryId = 'delivery-old';
    const source = {id:'source-one',orchestrationId:'team-one',repository:'test/fixture',
      actorFilter:'trusted-bot',eventKind:'issues.opened',mode:'observe',policyRevision:1,lastSequence:2};
    const control = mountSuperagent(host, async command => {
      if(command===failure) throw new Error('Native source refresh unavailable: '+command);
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return [{
        id:'team-one',name:'Team one',coordinatorBotId:'router',workerBotId:'worker',
        enabled:true,policyRevision:1
      }] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_source_list') return [source] as never;
      if(command==='superagent_source_decisions') return [{
        sourceId:source.id,deliveryId,eventKind:source.eventKind,subjectKey:'issue:42',sequence:2,
        decision:'observed_permitted',policyRevision:1,at:1794444000000,linkedTicketId:'ticket-1'
      }] as never;
      if(command==='superagent_source_integrity') return {
        sourceId:source.id,repository:source.repository,mode:source.mode,policyRevision:1,
        cursorKind:'github_event_identity_high_watermark',lastSequence:2,receiptCount:1,
        permittedReceiptCount:1,maxReceiptSequence:2,cursorConsistent:true,
        receiptCapacityReached:false,nextAction:'none',observationalOnly:true
      } as never;
      throw new Error('Unexpected command: '+command);
    });
    (window as unknown as {saSourceRefresh:(command:string)=>Promise<void>}).saSourceRefresh =
      async command => {
        failure = command;
        if (!command) deliveryId = 'delivery-fresh';
        try { await control.refresh(); } finally { failure = ''; }
      };
  });
  const host = page.locator('#sa-source-refresh-test');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  const decisions = host.getByRole('region',{name:'Source decisions'});
  const health = host.getByRole('region',{name:'Source integrity'});
  const refresh = (command:string) => page.evaluate(value =>
    (window as unknown as {saSourceRefresh:(command:string)=>Promise<void>}).saSourceRefresh(value), command);
  for (const command of ['superagent_list','superagent_source_list','superagent_source_decisions']) {
    await host.getByRole('button',{name:'Load sources'}).click();
    await host.getByRole('button',{name:'View decisions'}).click();
    await host.getByRole('button',{name:'Inspect source health'}).click();
    await expect(decisions).toContainText('delivery-old');
    await expect(health).toBeVisible();
    await expect(host.getByRole('button',{name:'Open linked Demand ticket-1'})).toBeVisible();
    await refresh(command);
    await expect(host.getByRole('alert')).toContainText('Native source refresh unavailable: '+command);
    await expect(host.locator('.sa-source-list')).toHaveCount(0);
    await expect(decisions).toHaveCount(0);
    await expect(health).toHaveCount(0);
    await expect(host.getByRole('button',{name:'Open linked Demand ticket-1'})).toHaveCount(0);
    await expect(host.getByRole('button',{name:'Poll authenticated GitHub'})).toHaveCount(0);
    await expect(host.getByRole('button',{name:'Load sources'})).toBeVisible();
  }
  await host.getByRole('button',{name:'Load sources'}).click();
  await host.getByRole('button',{name:'View decisions'}).click();
  await refresh('');
  await expect(decisions).toContainText('delivery-fresh');
  await expect(decisions).not.toContainText('delivery-old');
  await expect(health).toHaveCount(0);
});

test('native source observations reject foreign identities and retire failed direct reads', async ({page}) => {
  await page.route('**/__superagent_source_scope_fixture__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_source_scope_fixture__');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-source-scope-test'; document.body.appendChild(host);
    const calls:string[]=[];
    let fault='foreign-list';
    const source={id:'source-a',orchestrationId:'team-a',repository:'local/repo',
      actorFilter:'bot',eventKind:'issues.opened',mode:'observe',policyRevision:2,lastSequence:20};
    const foreign={...source,id:'source-b',orchestrationId:'team-b',repository:'foreign/repo'};
    const receipt={sourceId:source.id,deliveryId:'historical-delivery',eventKind:source.eventKind,
      subjectKey:'issue:42',sequence:10,decision:'observed_permitted',policyRevision:1,
      at:1794444000000,linkedTicketId:'historical-ticket'};
    const integrity={sourceId:source.id,repository:source.repository,mode:source.mode,policyRevision:2,
      cursorKind:'github_event_identity_high_watermark',lastSequence:20,receiptCount:1,
      permittedReceiptCount:1,maxReceiptSequence:20,cursorConsistent:true,receiptCapacityReached:false,
      backgroundSelected:true,nextAction:'none',observationalOnly:true};
    const mounted=mountSuperagent(host,async command=>{
      calls.push(command);
      if(command==='bots_list') return [{id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{id:'team-a',name:'Local Team',
        coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:2}] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_source_list') return (fault==='foreign-list'?[source,foreign]:
        fault==='duplicate-list'?[source,source]:[source]) as never;
      if(command==='superagent_source_decisions') {
        if(fault==='decision-error') throw new Error('Native decision read unavailable');
        return (fault==='foreign-decision'?[receipt,{...receipt,sourceId:foreign.id,
          deliveryId:'foreign-delivery',subjectKey:'issue:99'}]:[receipt]) as never;
      }
      if(command==='superagent_source_integrity') {
        if(fault==='health-error') throw new Error('Native health read unavailable');
        return (fault==='foreign-health'?{...integrity,sourceId:foreign.id,
          repository:foreign.repository}:integrity) as never;
      }
      throw new Error('Unexpected native command: '+command);
    });
    (window as unknown as {saSourceScope:{fault:(value:string)=>void;refresh:()=>Promise<void>;calls:()=>string[]}})
      .saSourceScope={fault:value=>{fault=value;},refresh:()=>mounted.refresh(),calls:()=>calls};
  });
  const host=page.locator('#sa-source-scope-test');
  const decision=host.getByRole('region',{name:'Source decisions'});
  const health=host.getByRole('region',{name:'Source integrity'});
  const load=host.getByRole('button',{name:'Load sources'});
  const read=host.getByRole('button',{name:'View decisions'});
  const inspect=host.getByRole('button',{name:'Inspect source health'});
  const setFault=(value:string)=>page.evaluate(v=>
    (window as unknown as {saSourceScope:{fault:(value:string)=>void}}).saSourceScope.fault(v),value);
  const refresh=()=>page.evaluate(()=>
    (window as unknown as {saSourceScope:{refresh:()=>Promise<void>}}).saSourceScope.refresh());
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  for(const fault of ['foreign-list','duplicate-list']) {
    await setFault(fault); await load.click();
    await expect(host.getByRole('alert')).toContainText('Native source list identity');
    await expect(host.locator('.sa-source-list')).toHaveCount(0);
    await expect(host.getByRole('button',{name:'Poll authenticated GitHub'})).toHaveCount(0);
    await expect(host).not.toContainText('foreign/repo');
  }
  await setFault(''); await load.click(); await read.click();
  await expect(decision).toContainText('historical-delivery');
  await expect(host.getByRole('button',{name:'Open linked Demand historical-ticket'})).toBeVisible();
  for(const fault of ['foreign-decision','decision-error']) {
    await setFault(fault); await read.click();
    await expect(host.getByRole('alert')).toContainText(fault==='foreign-decision'?
      'Native source decision identity':'Native decision read unavailable');
    await expect(decision).toHaveCount(0);
    await expect(host.getByRole('button',{name:'Open linked Demand historical-ticket'})).toHaveCount(0);
    await expect(host).not.toContainText('foreign-delivery');
    await setFault(''); await read.click(); await expect(decision).toContainText('historical-delivery');
  }
  for(const fault of ['foreign-health','health-error']) {
    await inspect.click(); await expect(health).toBeVisible();
    await setFault(fault); await inspect.click();
    await expect(host.getByRole('alert')).toContainText(fault==='foreign-health'?
      'Native source integrity identity':'Native health read unavailable');
    await expect(health).toHaveCount(0); await expect(decision).toHaveCount(0);
    await expect(host).not.toContainText('foreign/repo');
    await setFault(''); await read.click(); await expect(decision).toContainText('historical-delivery');
  }
  await setFault('foreign-decision'); await refresh();
  await expect(host.getByRole('alert')).toContainText('Native source decision identity');
  await expect(decision).toHaveCount(0); await expect(health).toHaveCount(0);
  await expect(host.locator('.sa-source-list')).toHaveCount(0);
  await setFault(''); await load.click(); await read.click();
  await expect(decision).toContainText('historical-delivery');
  const calls=await page.evaluate(()=>
    (window as unknown as {saSourceScope:{calls:()=>string[]}}).saSourceScope.calls());
  expect(calls.some(command=>/submit|dispatch|grant|accept|reserve|source_set_mode|source_poll/.test(command))).toBe(false);
});

test('SuperAgent preset draft survives an asynchronous native list reload', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-preset-draft-test'; document.body.appendChild(host);
    let release!: () => void;
    const pending = new Promise<void>(resolve => { release = resolve; });
    window.addEventListener('sa-release-native-list', release, {once:true});
    mountSuperagent(host, async command => {
      if (command === 'bots_list') {
        await pending;
        return [{id:'router',name:'Router',paused:false},
          {id:'worker',name:'Worker',paused:false}] as never;
      }
      if (command === 'superagent_list') return [] as never;
      throw new Error('Unexpected command: ' + command);
    });
  });
  const host = page.locator('#sa-preset-draft-test');
  await expect(host).toHaveAttribute('aria-busy','true');
  await expect(host.getByRole('button',{name:'Create disabled preset'})).toBeDisabled();
  await host.getByRole('combobox',{name:'Example preset'}).selectOption('Software Development');
  const name = host.getByRole('textbox',{name:'Name',exact:true});
  await expect(name).toHaveValue('Software Development');
  await name.fill('Custom original name');
  await page.evaluate(() => window.dispatchEvent(new Event('sa-release-native-list')));
  await expect(host.getByText('No orchestrations created.')).toBeVisible();
  await expect(name).toHaveValue('Custom original name');
  await expect(host.getByRole('combobox',{name:'Example preset'})).toHaveValue('Software Development');
});


test('SuperAgent links explicit GitHub source threads to the selected Ticket without dispatch', async ({page}) => {
  // Multiple native-backed tab changes can exceed the default timeout on
  // loaded CI browsers. Preserve every assertion and side-effect denial.
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-thread-link-test';document.body.appendChild(host);
    const links:Array<{sourceId:string;ticketId:string;repository:string;subjectKey:string;createdAt:number}>=[];
    const configs=[{id:'one',name:'One',coordinatorBotId:'router',
      workerBotId:'worker',enabled:true,policyRevision:1}];
    const ticket={id:'ticket-one',orchestrationId:'one',objective:'Private fixture',state:'queued',revision:1,evidence:null};
    let dispatches=0, unlinks=0;
    mountSuperagent(host,async (command,args)=>{
      if(command==='bots_list')return [{id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return configs as never;
      if(command==='superagent_tickets')return [ticket] as never;
      if(command==='superagent_snapshot')return {ticket,
        mandate:{actor:'local-user',authorizationId:'manual',policyRevision:1,projectId:'fixture',
          expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[]} as never;
      if(command==='superagent_source_list')return [{
        id:'source-one',orchestrationId:'one',repository:'test/fixture',actorFilter:'trusted',
        eventKind:'issues.opened',mode:'off',policyRevision:1,lastSequence:0
      },{
        id:'source-renamed',orchestrationId:'one',repository:'renamed/fixture',actorFilter:'trusted',
        eventKind:'pull_request.opened',mode:'off',policyRevision:1,lastSequence:0
      }] as never;
      if(command==='superagent_source_thread_links')return links.filter(
        link=>link.ticketId===args?.ticketId) as never;
      if(command==='superagent_source_decisions')return [{
        sourceId:'source-one',deliveryId:'verified-501',eventKind:'issues.opened',
        subjectKey:'issue:42',decision:'observed_permitted',sequence:501,
        policyRevision:1,at:1794443940000,occurredAt:1794443940000,
        linkedTicketId:links.find(link=>link.sourceId==='source-one' &&
          link.subjectKey==='issue:42')?.ticketId,
      }] as never;
      if(command==='superagent_source_thread_activity')return (
        links.some(link=>link.ticketId===args?.ticketId && link.subjectKey==='issue:42')
          ? [{sourceId:'source-one',deliveryId:'verified-501',eventKind:'issues.opened',
              subjectKey:'issue:42',decision:'observed_permitted',sequence:501,
              policyRevision:1,at:Date.now(),occurredAt:1794443940000}] : []) as never;
      if(command==='superagent_source_link_thread'){
        if(args?.sourceId!=='source-one'||args.ticketId!=='ticket-one')throw Error('Wrong scope');
        if(links.some(link=>link.sourceId===args.sourceId&&link.subjectKey===args.subjectKey))
          throw Error('Duplicate reference');
        const link={sourceId:'source-one',ticketId:'ticket-one',repository:'test/fixture',
          subjectKey:String(args.subjectKey),createdAt:Date.now()};
        links.push(link);return link as never;
      }
      if(command==='superagent_source_link_issue_pull'){
        if(args?.sourceId!=='source-one'||args.ticketId!=='ticket-one'||
            args.issueKey!=='issue:42'||args.pullKey!=='pull:77'||
            !links.some(link=>link.subjectKey===args.issueKey))throw Error('Invalid pairing');
        const link={sourceId:'source-one',ticketId:'ticket-one',repository:'test/fixture',
          subjectKey:'pull:77',createdAt:Date.now()};
        links.push(link);return link as never;
      }
      if(command==='superagent_source_verify_link_issue_pull'){
        if(args?.sourceId!=='source-renamed'||args.ticketId!=='ticket-one'||
            args.issueKey!=='issue:42'||args.pullKey!=='pull:78'||
            !links.some(link=>link.sourceId==='source-one' && link.subjectKey===args.issueKey))
          throw Error('Invalid verification scope');
        const link={sourceId:'source-renamed',ticketId:'ticket-one',repository:'renamed/fixture',
          subjectKey:'pull:78',createdAt:Date.now()};
        links.push(link);return {...link,githubCrossReferenceObserved:true} as never;
      }
      if(command==='superagent_source_unlink_thread'){
        if(args?.ticketId!=='ticket-one' ||
            (args.subjectKey==='pull:78' ? args.sourceId!=='source-renamed'
              : args.sourceId!=='source-one' || !['issue:42','pull:77'].includes(String(args.subjectKey))))
          throw Error('Wrong unlink scope');
        const index=links.findIndex(link=>link.sourceId===args.sourceId &&
          link.ticketId===args.ticketId && link.subjectKey===args.subjectKey);
        if(index<0) throw Error('Missing native link');
        links.splice(index,1); unlinks++; return undefined as never;
      }
      dispatches++;
      throw Error('Unexpected side-effect command: '+command);
    });
    (window as unknown as {saDispatchCount:()=>number;saUnlinkCount:()=>number}).saDispatchCount=()=>dispatches;
    (window as unknown as {saUnlinkCount:()=>number}).saUnlinkCount=()=>unlinks;
  });
  const host=page.locator('#sa-thread-link-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  await expect(host.getByText('No threads linked.')).toBeVisible();
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.getByRole('button',{name:'Load sources'}).click();
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('textbox',{name:'Exact thread key'}).fill('issue:42');
  await host.getByRole('button',{name:'Link thread (context only)'}).click();
  await expect(host.locator('.sa-linked-threads')).toContainText('test/fixture / issue:42');
  await expect(host.locator('.sa-feedback[role="status"]')).toContainText('no task or authorization created');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.locator('.sa-source-list li').filter({hasText:'test/fixture'}).getByRole('button',{name:'View decisions'}).click();
  await host.getByRole('button',{name:'Open linked Demand ticket-one'}).click();
  await expect(host.locator('.sa-linked-threads')).toContainText('test/fixture / issue:42');
  await host.getByRole('button',{name:'Load linked source decisions'}).click();
  const activity=host.getByRole('region',{name:'Observed linked GitHub activity'});
  await expect(activity).toContainText('verified-501');
  await expect(activity).toContainText('observed_permitted');
  await expect(activity).toContainText('Received');
  await expect(activity).toContainText('Occurred');
  await expect(activity).not.toContainText('Occurred Unavailable');
  await host.getByRole('textbox',{name:'Exact PR thread key'}).fill('pull:77');
  await host.getByRole('button',{name:'Associate PR with linked issue (context only)'}).click();
  await expect(host.locator('.sa-linked-threads')).toContainText('pull:77');
  await expect(host.locator('.sa-feedback[role="status"]')).toContainText('GitHub relationship is not verified');
  await host.getByRole('checkbox',{
    name:'Verify Issue and PR objects with signed-in GitHub before associating',
  }).check();
  await host.getByRole('combobox',{name:'PR event source'}).selectOption('source-renamed');
  await host.getByRole('textbox',{name:'Exact PR thread key'}).fill('pull:78');
  await host.getByRole('button',{name:'Associate PR with linked issue (context only)'}).click();
  await expect(host.locator('.sa-linked-threads')).toContainText('renamed/fixture / pull:78');
  await expect(host.locator('.sa-feedback[role="status"]')).toContainText(
    'GitHub timeline cross-reference verified; context only, not proof of resolution. No task or grant created.');
  await expect(host.getByRole('button',{name:'Unlink test/fixture / issue:42'})).toBeVisible();
  await host.getByRole('button',{name:'Unlink test/fixture / issue:42'}).click();
  await expect(host.getByText('Unlink this exact GitHub source thread?',{exact:false})).toBeVisible();
  await host.getByRole('button',{name:'Confirm'}).click();
  await expect(host.locator('.sa-linked-threads')).toContainText('pull:77');
  await host.getByRole('button',{name:'Unlink test/fixture / pull:77'}).click();
  await host.getByRole('button',{name:'Confirm'}).click();
  await host.getByRole('button',{name:'Unlink renamed/fixture / pull:78'}).click();
  await host.getByRole('button',{name:'Confirm'}).click();
  await expect(host.locator('.sa-linked-threads')).toContainText('No threads linked.');
  await host.getByRole('button',{name:'Load linked source decisions'}).click();
  await expect(activity).toContainText('No authenticated Observe decisions match linked threads.');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.locator('.sa-source-list li').filter({hasText:'test/fixture'}).getByRole('button',{name:'View decisions'}).click();
  await expect(host.getByRole('region',{name:'Source decisions'})).toContainText('verified-501');
  await expect(host.getByRole('button',{name:'Open linked Demand ticket-one'})).toHaveCount(0);
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect.poll(()=>page.evaluate(
    ()=>(window as unknown as {saUnlinkCount:()=>number}).saUnlinkCount())).toBe(3);
  await expect(host.getByText('Private fixture')).toBeVisible();
  await expect.poll(()=>page.evaluate(
    ()=>(window as unknown as {saDispatchCount:()=>number}).saDispatchCount())).toBe(0);
});

test('SuperAgent linked history rejects unrelated and denied receipts without losing valid pagination', async ({page}) => {
  test.setTimeout(60_000);
  await page.route('**/__superagent_linked_activity_scope__',route=>route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_linked_activity_scope__');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-linked-scope';document.body.appendChild(host);
    const ticket={id:'ticket',orchestrationId:'team',objective:'Keep linked history scoped',
      state:'queued',revision:1,evidence:null};
    const calls:string[]=[];
    let stage='foreign';
    const rows=Array.from({length:52},(_,index)=>({sourceId:'source',
      deliveryId:'receipt-'+String(52-index).padStart(3,'0'),eventKind:'issues.opened',
      subjectKey:'issue:42',decision:'observed_permitted',sequence:52-index,
      policyRevision:1,at:1700000000000}));
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [{id:'a',name:'Coordinator',paused:false},
        {id:'b',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return [{id:'team',name:'Team',coordinatorBotId:'a',
        workerBotId:'b',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets')return [ticket] as never;
      if(command==='superagent_snapshot')return {ticket,
        mandate:{actor:'local-user',authorizationId:'manual',policyRevision:1,projectId:'fixture',
          expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],timeline:[]} as never;
      if(command==='superagent_source_thread_links')return [{sourceId:'source',ticketId:'ticket',
        repository:'test/fixture',subjectKey:'issue:42',createdAt:1700000000000}] as never;
      if(command==='superagent_source_thread_activity'){
        if(args?.ticketId!=='ticket'||args?.limit!==50)throw Error('Wrong Ticket scope');
        return (stage==='foreign'?[{...rows[0],deliveryId:'foreign-receipt',subjectKey:'issue:43'}]:rows.slice(0,50)) as never;
      }
      if(command==='superagent_source_thread_activity_page'){
        const before=args?.before as {at:number;sourceId:string;deliveryId:string};
        if(args?.ticketId!=='ticket'||before?.deliveryId!=='receipt-003'||
            before?.sourceId!=='source'||before?.at!==1700000000000)throw Error('Wrong native cursor');
        return {decisions:stage==='denied'?[{...rows[50],deliveryId:'denied-receipt',decision:'denied'}]:rows.slice(50),
          nextCursor:null} as never;
      }
      throw Error('Unexpected command: '+command);
    });
    (window as unknown as {saLinkedScope:unknown}).saLinkedScope={
      setStage:(value:string)=>{stage=value;},calls:()=>calls,
    };
  });
  const host=page.locator('#sa-linked-scope');
  const setStage=(value:string)=>page.evaluate(value=>
    (window as unknown as {saLinkedScope:{setStage:(value:string)=>void}}).saLinkedScope.setStage(value),value);
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const region=host.getByRole('region',{name:'Observed linked GitHub activity'});
  await region.getByRole('button',{name:'Load linked source decisions'}).click();
  await expect(host.getByRole('alert')).toContainText('Invalid native linked activity page');
  await expect(region).not.toContainText('foreign-receipt');
  await setStage('denied');
  await region.getByRole('button',{name:'Load linked source decisions'}).click();
  await expect(region).toContainText('receipt-052');
  await region.getByRole('button',{name:'Load older linked activity'}).click();
  await expect(host.getByRole('alert')).toContainText('Invalid native linked activity page');
  await expect(region).not.toContainText('denied-receipt');
  await expect(region.locator('ol li')).toHaveCount(50);
  await setStage('valid');
  await region.getByRole('button',{name:'Load older linked activity'}).click();
  await expect(region.locator('ol li')).toHaveCount(52);
  await expect(region).toContainText('receipt-001');
  await setStage('foreign');
  await region.getByRole('button',{name:'Load linked source decisions'}).click();
  await expect(host.getByRole('alert')).toContainText('Invalid native linked activity page');
  await expect(region).not.toContainText('receipt-052');
  await expect(region).not.toContainText('foreign-receipt');
  await expect(region.getByRole('button',{name:'Load older linked activity'})).toHaveCount(0);
  const calls=await page.evaluate(()=>(window as unknown as {saLinkedScope:{calls:()=>string[]}}).saLinkedScope.calls());
  expect(calls.filter(command=>command==='superagent_source_thread_activity')).toHaveLength(3);
  expect(calls.filter(command=>command==='superagent_source_thread_activity_page')).toHaveLength(2);
  expect(calls.every(command=>['bots_list','superagent_list','superagent_tickets','superagent_snapshot',
    'superagent_source_thread_links','superagent_source_thread_activity','superagent_source_thread_activity_page'].includes(command))).toBe(true);
});

test('SuperAgent inspector pages verified linked history without duplicate tasks or repeated receipts', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-paged-linked-history';document.body.appendChild(host);
    const ticket={id:'ticket',orchestrationId:'team',objective:'Keep history private',
      state:'queued',revision:1,evidence:null};
    const calls:string[]=[];
    const decisions=Array.from({length:52},(_,index)=>({
      sourceId:'source',deliveryId:'receipt-'+String(52-index).padStart(3,'0'),
      eventKind:'issues.opened',subjectKey:'issue:42',decision:'observed_permitted',
      sequence:52-index,policyRevision:1,at:1700000000000,
    }));
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [{id:'a',name:'Coordinator',paused:false},
        {id:'b',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return [{id:'team',name:'Team',coordinatorBotId:'a',
        workerBotId:'b',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets')return [ticket] as never;
      if(command==='superagent_snapshot')return {ticket,
        mandate:{actor:'local-user',authorizationId:'manual',policyRevision:1,projectId:'fixture',
          expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[]} as never;
      if(command==='superagent_source_thread_links')return [{
        sourceId:'source',ticketId:'ticket',repository:'test/fixture',
        subjectKey:'issue:42',createdAt:1700000000000}] as never;
      if(command==='superagent_source_thread_activity')return decisions.slice(0,50) as never;
      if(command==='superagent_source_thread_activity_page'){
        const before=args?.before as {at:number;sourceId:string;deliveryId:string};
        if(args?.ticketId!=='ticket'||before?.deliveryId!=='receipt-003'||
            before?.sourceId!=='source'||before?.at!==1700000000000)
          throw Error('Invalid native continuation request');
        return {decisions:decisions.slice(50),nextCursor:null} as never;
      }
      throw Error('Unexpected command: '+command);
    });
    (window as unknown as {saLinkedCalls:()=>string[]}).saLinkedCalls=()=>calls;
  });
  const host=page.locator('#sa-paged-linked-history');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  await host.getByRole('button',{name:'Load linked source decisions'}).click();
  const region=host.getByRole('region',{name:'Observed linked GitHub activity'});
  await expect(region).toContainText('receipt-052');
  await expect(region).not.toContainText('receipt-002');
  await region.getByRole('button',{name:'Load older linked activity'}).click();
  await expect(region).toContainText('receipt-001');
  await expect(region.locator('ol li')).toHaveCount(52);
  await expect(region.getByRole('button',{name:'Load older linked activity'})).toHaveCount(0);
  const calls=await page.evaluate(
    ()=>(window as unknown as {saLinkedCalls:()=>string[]}).saLinkedCalls());
  expect(calls.filter(command=>command==='superagent_source_thread_activity_page')).toHaveLength(1);
  expect(calls.filter(command=>command==='superagent_source_thread_activity')).toHaveLength(1);
  expect(calls.some(command=>command.includes('dispatch')||
    command.includes('grant')||command.includes('admit'))).toBe(false);
});

for (const [older,failedRefresh] of [[false,false],[false,true],[true,true]] as const) {
  test(`SuperAgent linked activity ${older ? 'continuation' : 'first page'} cannot overwrite a ${failedRefresh ? 'failed' : 'new'} Ticket observation`, async ({page}) => {
    test.setTimeout(60_000);
    await page.route('**/__superagent_linked_activity_race__',route=>route.fulfill({
      contentType:'text/html',body:'<!doctype html><html><body></body></html>',
    }));
    await page.goto('/__superagent_linked_activity_race__');
    await page.evaluate(async () => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div');host.id='sa-linked-race';document.body.appendChild(host);
      const calls:{command:string;args:unknown}[]=[];
      let revision=1, hold=false, failDirectory=false;
      let pending:{resolve:()=>void;reject:()=>void}|null=null;
      const ticket=()=>({id:'ticket',orchestrationId:'team',objective:'Keep linked history current',
        state:'queued',revision,evidence:null});
      const rows=Array.from({length:52},(_,index)=>({sourceId:'source',
        deliveryId:'old-receipt-'+String(52-index).padStart(3,'0'),
        eventKind:'issues.opened',subjectKey:'issue:42',decision:'observed_permitted',
        sequence:52-index,policyRevision:1,at:1700000000000}));
      const fresh={...rows[0],deliveryId:'fresh-receipt',subjectKey:'issue:43'};
      const read=<T,>(value:T):Promise<T>=>{
        if(!hold)return Promise.resolve(value);
        hold=false;
        return new Promise<T>((resolve,reject)=>{
          pending={resolve:()=>resolve(value),reject:()=>reject(Error('Obsolete linked activity error'))};
        });
      };
      const mounted=mountSuperagent(host,async(command,args)=>{
        calls.push({command,args});
        if(command==='bots_list'){
          if(failDirectory)throw Error('Native directory unavailable');
          return [{id:'a',name:'Coordinator',paused:false},{id:'b',name:'Worker',paused:false}] as never;
        }
        if(command==='superagent_list')return [{id:'team',name:'Team',coordinatorBotId:'a',
          workerBotId:'b',enabled:true,policyRevision:1}] as never;
        if(command==='superagent_tickets')return [ticket()] as never;
        if(command==='superagent_snapshot')return {ticket:ticket(),
          mandate:{actor:'local-user',authorizationId:'manual',policyRevision:1,projectId:'fixture',
            expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
          assignments:[],activity:[],timeline:[]} as never;
        if(command==='superagent_source_thread_links')return [{sourceId:'source',ticketId:'ticket',
          repository:'test/fixture',subjectKey:revision===1?'issue:42':'issue:43',createdAt:1700000000000}] as never;
        if(command==='superagent_source_thread_activity'){
          if(args?.ticketId!=='ticket'||args?.limit!==50)throw Error('Unexpected linked page request');
          return await read(revision===1?rows.slice(0,50):[fresh]) as never;
        }
        if(command==='superagent_source_thread_activity_page'){
          const before=args?.before as {at:number;sourceId:string;deliveryId:string};
          if(args?.ticketId!=='ticket'||args?.limit!==50||before?.deliveryId!=='old-receipt-003'||
              before?.sourceId!=='source'||before?.at!==1700000000000)throw Error('Unexpected linked cursor');
          return await read({decisions:rows.slice(50),nextCursor:null}) as never;
        }
        throw Error('Unexpected command: '+command);
      });
      (window as unknown as {saLinkedRace:unknown}).saLinkedRace={
        hold:()=>{hold=true;},pending:()=>Boolean(pending),calls:()=>calls,
        refresh:async(fail:boolean)=>{
          failDirectory=fail;
          if(!fail)revision++;
          try {await mounted.refresh();} finally {failDirectory=false;}
        },
        release:(reject:boolean)=>{
          if(!pending)throw Error('Missing held linked activity request');
          const request=pending;pending=null;
          if(reject)request.reject();else request.resolve();
        },
      };
    });
    const host=page.locator('#sa-linked-race');
    const region=host.getByRole('region',{name:'Observed linked GitHub activity'});
    const evidence=host.getByRole('region',{name:'Ticket evidence'});
    type Control={hold:()=>void;pending:()=>boolean;refresh:(fail:boolean)=>Promise<void>;
      release:(reject:boolean)=>void;calls:()=>{command:string;args:unknown}[]};
    await host.getByRole('button',{name:'Demands / Runs'}).click();
    await host.getByRole('button',{name:'View evidence'}).click();
    await expect(evidence.getByText('queued / 1',{exact:true})).toBeVisible();
    if(older){
      await region.getByRole('button',{name:'Load linked source decisions'}).click();
      await expect(region.locator('ol li')).toHaveCount(50);
      await expect(region).toContainText('old-receipt-052');
    }
    await page.evaluate(()=>(window as unknown as {saLinkedRace:Control}).saLinkedRace.hold());
    await region.getByRole('button',{name:older?'Load older linked activity':'Load linked source decisions'}).click();
    await expect.poll(()=>page.evaluate(()=>(window as unknown as {saLinkedRace:Control}).saLinkedRace.pending())).toBe(true);
    const refresh=(fail:boolean)=>page.evaluate(value=>
      (window as unknown as {saLinkedRace:Control}).saLinkedRace.refresh(value),fail);
    try {
      await refresh(failedRefresh);
      await expect(host).toHaveAttribute('aria-busy','true');
      if(failedRefresh){
        await expect(host.getByRole('alert')).toContainText('Native directory unavailable');
        await expect(evidence).toHaveCount(0);
      }else{
        await expect(evidence.getByText('queued / 2',{exact:true})).toBeVisible();
        await expect(region).not.toContainText('old-receipt-');
        await expect(region.getByRole('button',{name:'Load linked source decisions'})).toBeDisabled();
      }
    }finally{
      await page.evaluate(reject=>(window as unknown as {saLinkedRace:Control}).saLinkedRace.release(reject),failedRefresh);
    }
    await expect(host).toHaveAttribute('aria-busy','false');
    if(failedRefresh){
      await expect(host.getByRole('alert')).toContainText('Native directory unavailable');
      await expect(evidence).toHaveCount(0);
      await refresh(false);
    }else{
      await expect(region).not.toContainText('old-receipt-');
      await expect(region.locator('ol li')).toHaveCount(0);
      await expect(region.getByRole('button',{name:'Load older linked activity'})).toHaveCount(0);
    }
    await expect(evidence.getByText('ticket',{exact:true})).toBeVisible();
    await expect(evidence.getByText('queued / 2',{exact:true})).toBeVisible();
    await expect(host.getByRole('alert')).toHaveCount(0);
    await region.getByRole('button',{name:'Load linked source decisions'}).click();
    await expect(region).toContainText('fresh-receipt');
    await expect(region).not.toContainText('old-receipt-');
    await expect(region.locator('ol li')).toHaveCount(1);
    await expect(region.getByRole('button',{name:'Load older linked activity'})).toHaveCount(0);
    const calls=await page.evaluate(()=>(window as unknown as {saLinkedRace:Control}).saLinkedRace.calls());
    expect(calls.filter(item=>item.command==='superagent_source_thread_activity')).toHaveLength(2);
    expect(calls.filter(item=>item.command==='superagent_source_thread_activity_page')).toHaveLength(older?1:0);
    expect(calls.every(item=>['bots_list','superagent_list','superagent_tickets','superagent_snapshot',
      'superagent_source_thread_links','superagent_source_thread_activity','superagent_source_thread_activity_page'].includes(item.command))).toBe(true);
  });
}

test('Bots Orchestrations is a persistent main workspace with native-backed Teams and Runs', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  const bar=page.locator('.sidebar-bots-bar');
  if (await bar.getAttribute('aria-pressed') !== 'true') await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const workspace=page.getByRole('region',{name:'Orchestrations'});
  await expect(workspace).toBeVisible();
  await expect(page.getByRole('dialog',{name:'Orchestrations'})).toHaveCount(0);
  await expect(workspace.getByRole('navigation',{name:'Orchestration views'})).toBeVisible();
  await expect(workspace.getByRole('complementary',{name:'Teams directory'})).toContainText('No orchestrations created.');
  await workspace.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(workspace.getByText('Select a Team from the directory')).toBeVisible();
  await workspace.getByRole('button',{name:'Teams',exact:true}).click();
  await workspace.getByRole('textbox',{name:'Name',exact:true}).fill('Persistent Team');
  await workspace.getByRole('combobox',{name:'Coordinator'}).selectOption({label:'Scout'});
  await workspace.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'}).check();
  await workspace.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(workspace.locator('.sa-list')).toContainText('Persistent Team');
  await expect(workspace.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await workspace.getByRole('button',{name:'Back to Bots'}).click();
  await expect(workspace).toBeHidden();
  const orchestrationItem=sidebar.getByRole('menuitem',{name:'Orchestrations'});
  if (!await orchestrationItem.isVisible()) await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await expect(orchestrationItem).toBeVisible();
  await orchestrationItem.click();
  await expect(workspace).toBeVisible();
  await expect(workspace.locator('.sa-list')).toContainText('Persistent Team');
  await expect(workspace.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
});

test('Ticket activity offers native All, Compact and JSON views without invented evidence', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-audit-native-fixture';document.body.appendChild(host);
    const ticket={id:'audit-ticket',orchestrationId:'audit-team',objective:'Review bounded evidence',state:'waiting_approval',revision:3,evidence:'evidence'};
    mountSuperagent(host,async command => {
      if (command==='bots_list')return [{id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}] as never;
      if (command==='superagent_list')return [{id:'audit-team',name:'Audit Team',coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:1}] as never;
      if (command==='superagent_tickets')return [ticket] as never;
      if (command==='superagent_source_thread_links')return [] as never;
      if (command==='superagent_snapshot')return {
        ticket,mandate:{actor:'local-user',authorizationId:'manual',policyRevision:1,projectId:'fixture',expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[
          {id:3,at:1794444000000,kind:'turn_settled',detail:'Evidence recorded'},
          {id:2,at:1794443999000,kind:'turn_settled',detail:'Evidence recorded'},
          {id:1,at:1794443998000,kind:'admitted',detail:'Manual native grant'},
        ]
      } as never;
      throw new Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-audit-native-fixture');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const details=host.getByRole('region',{name:'Ticket evidence'});
  const modes=details.getByRole('navigation',{name:'Activity display'});
  await expect(modes.getByRole('button',{name:'All'})).toHaveAttribute('aria-pressed','true');
  await expect(details.locator('.sa-audit-list li')).toHaveCount(3);
  await modes.getByRole('button',{name:'Compact'}).click();
  await expect(details.locator('.sa-audit-list li')).toHaveCount(2);
  await expect(details.getByText('2 consecutive native events',{exact:false})).toBeVisible();
  await modes.getByRole('button',{name:'JSON'}).click();
  await expect(details.locator('.sa-audit-json')).toContainText('"id": 3');
  await expect(details.locator('.sa-audit-json')).not.toContainText('another-ticket');
  await details.getByRole('searchbox',{name:'Filter native activity'}).fill('admitted');
  await expect(details.locator('.sa-audit-json')).toContainText('"kind": "admitted"');
  await expect(details.locator('.sa-audit-json')).not.toContainText('turn_settled');
  await modes.getByRole('button',{name:'All'}).click();
  await expect(details.locator('.sa-audit-list li')).toHaveCount(1);
  await expect(details.locator('.sa-audit-list li').first()).toContainText('Manual native grant');
});

test('Off source never polls GitHub and Observe only records authenticated native decisions',async ({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-poll-source';document.body.appendChild(host);
    const src={id:'source-1',orchestrationId:'preset',repository:'owner/repo',actorFilter:'trusted-bot',
      eventKind:'issues.opened',mode:'off',policyRevision:1,lastSequence:0};
    const calls:string[]=[];
    (window as unknown as {saPollCalls:string[]}).saPollCalls=calls;
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [{id:'a',name:'A',paused:false},{id:'b',name:'B',paused:false}] as never;
      if(command==='superagent_list')return [{id:'preset',name:'Observed Team',coordinatorBotId:'a',
        workerBotId:'b',enabled:false,policyRevision:1}] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_source_list')return [src] as never;
      if(command==='superagent_source_set_mode'){
        src.mode=String(args?.mode);src.policyRevision+=1;return {...src} as never;
      }
      if(command==='superagent_source_poll_authenticated'){
        if(src.mode!=='observe')throw new Error('Poll attempted outside Observe');
        return {sourceId:src.id,repository:src.repository,scanned:3,recorded:1,duplicates:2,
          selfIgnored:0,pagesFetched:1,skippedBeforeActivation:0,lastSequence:5,boundedWindow:true} as never;
      }
      throw new Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-poll-source');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.getByRole('button',{name:'Load sources'}).click();
  await expect(host.getByRole('button',{name:'Poll authenticated GitHub'})).toHaveCount(0);
  await host.getByRole('button',{name:'Enable Observe'}).click();
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('button',{name:'Poll authenticated GitHub'})).toBeVisible();
  await host.getByRole('button',{name:'Poll authenticated GitHub'}).click();
  await expect(host.getByRole('status').filter({hasText:'3 scanned across 1 page(s), 1 recorded, 0 self-authored ignored, 2 duplicate'})).toBeVisible();
  const calls=await page.evaluate(()=>(window as unknown as {saPollCalls:string[]}).saPollCalls);
  expect(calls.filter(c=>c==='superagent_source_poll_authenticated')).toHaveLength(1);
  expect(calls.filter(c=>c==='superagent_submit'||c==='superagent_dispatch_worker')).toHaveLength(0);
});

test('Team Observe batches authenticated Events and linked PR Checks without work', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-team-observe';
    document.body.appendChild(host);
    const sources = [
      {id:'opened',orchestrationId:'team-1',repository:'owner/repo',actorFilter:'trusted-bot',
        eventKind:'issues.opened',mode:'observe',policyRevision:2,lastSequence:0},
      {id:'comment',orchestrationId:'team-1',repository:'owner/repo',actorFilter:'trusted-bot',
        eventKind:'issue_comment.created',mode:'observe',policyRevision:2,lastSequence:0},
      {id:'checks',orchestrationId:'team-1',repository:'owner/repo',actorFilter:'trusted-bot',
        eventKind:'check_run.completed',mode:'observe',policyRevision:2,lastSequence:0},
      {id:'off',orchestrationId:'team-1',repository:'owner/repo',actorFilter:'trusted-bot',
        eventKind:'issues.closed',mode:'off',policyRevision:1,lastSequence:0},
    ];
    const called:string[] = [];
    (window as unknown as {saTeamObserveCalls:string[]}).saTeamObserveCalls = called;
    mountSuperagent(host, async (command,args) => {
      if(command==='bots_list') return [
        {id:'a',name:'A',paused:false},{id:'b',name:'B',paused:false}
      ] as never;
      if(command==='superagent_list') return [{
        id:'team-1',name:'Observe Team',coordinatorBotId:'a',workerBotId:'b',
        enabled:false,policyRevision:1,
      }] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_source_list') return sources as never;
      called.push(command);
      if(command==='superagent_source_poll_team_authenticated') {
        if(args?.orchestrationId!=='team-1') throw Error('Cross-Team Observe denied');
        return {
          orchestrationId:'team-1',observationalOnly:true,skippedOff:1,skippedCheckRuns:1,
          observedChecks:[{observed:2,duplicates:1,pendingSkipped:1,historicalSkipped:0,
            observationalOnly:true,authorizationIssued:false,councilApproved:false}],
          observed:[
            {scanned:3,recorded:1,duplicates:2,selfIgnored:0,pagesFetched:1},
            {scanned:2,recorded:2,duplicates:0,selfIgnored:1,pagesFetched:1},
          ],
        } as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host = page.locator('#sa-team-observe');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.getByRole('button',{name:'Load sources'}).click();
  await host.getByRole('button',{name:'Poll all enabled GitHub sources'}).click();
  await expect(host.getByRole('status').filter({
    hasText:'2 source(s), 5 scanned across 2 page(s), 3 recorded, 2 duplicate, 1 self-authored ignored',
  })).toBeVisible();
  await expect(host.getByRole('status').filter({
    hasText:'1 Off and 1 Check Run source(s) skipped. No tasks or effects started.',
  })).toBeVisible();
  await expect(host.getByRole('status').filter({
    hasText:'1 linked PR(s): 2 checks recorded, 1 duplicate, 1 pending skipped, 0 historical skipped.',
  })).toBeVisible();
  const called = await page.evaluate(
    () => (window as unknown as {saTeamObserveCalls:string[]}).saTeamObserveCalls,
  );
  expect(called).toEqual(['superagent_source_poll_team_authenticated']);
});

test('Desktop observes only explicitly linked PR Checks through the native bounded adapter', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-linked-pr-checks'; document.body.appendChild(host);
    const ticket = {id:'ticket',orchestrationId:'team',objective:'Inspect CI context',
      state:'queued',revision:1,evidence:null};
    const sources = [
      {id:'checks',orchestrationId:'team',repository:'owner/repo',actorFilter:'trusted',
        eventKind:'check_run.completed',mode:'observe',policyRevision:1,lastSequence:0},
      {id:'off-checks',orchestrationId:'team',repository:'owner/repo',actorFilter:'other',
        eventKind:'check_run.completed',mode:'off',policyRevision:1,lastSequence:0},
      {id:'issues',orchestrationId:'team',repository:'owner/repo',actorFilter:'trusted',
        eventKind:'issues.opened',mode:'observe',policyRevision:1,lastSequence:0},
    ];
    const links = [
      {sourceId:'checks',subjectKey:'pull:42'},
      {sourceId:'off-checks',subjectKey:'pull:43'},
      {sourceId:'issues',subjectKey:'issue:44'},
    ].map(link => ({...link,ticketId:'ticket',repository:'owner/repo',createdAt:1}));
    const calls:unknown[] = [];
    (window as unknown as {linkedCheckCalls:unknown[]}).linkedCheckCalls = calls;
    mountSuperagent(host, async (command,args) => {
      if (command === 'bots_list') return [
        {id:'a',name:'A',paused:false},{id:'b',name:'B',paused:false}] as never;
      if (command === 'superagent_list') return [{id:'team',name:'Checks Team',
        coordinatorBotId:'a',workerBotId:'b',enabled:true,policyRevision:1}] as never;
      if (command === 'superagent_tickets') return [ticket] as never;
      if (command === 'superagent_snapshot') return {ticket,
        mandate:{actor:'local-user',authorizationId:'manual',policyRevision:1,projectId:'fixture',
          expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[]} as never;
      if (command === 'superagent_source_thread_links') return links as never;
      if (command === 'superagent_source_list') return sources as never;
      if (command === 'superagent_source_observe_linked_pr_checks') {
        calls.push(args);
        if (args?.sourceId !== 'checks' || args.ticketId !== 'ticket' || args.pullKey !== 'pull:42')
          throw Error('Wrong native observation scope');
        return {sourceId:'checks',ticketId:'ticket',pullKey:'pull:42',
          headSha:'0123456789012345678901234567890123456789',observed:1,duplicates:0,
          pendingSkipped:2,historicalSkipped:3,bounded:true,observationalOnly:true,
          authorizationIssued:false,councilApproved:false} as never;
      }
      if (command === 'superagent_source_thread_activity') return [{
        sourceId:'checks',deliveryId:'checkrun_77',eventKind:'check_run.completed',
        subjectKey:'pull:42',decision:'observed_permitted',sequence:1,policyRevision:1,
        at:Date.now(),checkConclusion:'failure',
        checkHeadSha:'0123456789012345678901234567890123456789',checkCompletedAt:Date.now(),
      }] as never;
      calls.push(command);
      throw Error('Unexpected command: ' + command);
    });
  });
  const host = page.locator('#sa-linked-pr-checks');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  await expect(host.locator('[data-sa-linked-check-source]')).toHaveCount(0);
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.getByRole('button',{name:'Load sources'}).click();
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await expect(host.locator('[data-sa-linked-check-source]')).toHaveCount(1);
  await host.getByRole('button',{name:'Observe linked PR Checks for owner/repo / pull:42'}).click();
  await expect(host.locator('.sa-feedback')).toContainText('1 new, 0 duplicates, 2 pending, 3 before Observe activation (not recorded)');
  await host.getByRole('button',{name:'Load linked source decisions'}).click();
  await expect(host.getByRole('region',{name:'Observed linked GitHub activity'}))
    .toContainText('Observed Check: failure');
  expect(await page.evaluate(() =>
    (window as unknown as {linkedCheckCalls:unknown[]}).linkedCheckCalls)).toEqual([
      {sourceId:'checks',ticketId:'ticket',pullKey:'pull:42'},
  ]);
});

test('Check Run observation stays Off until enabled and never launches a Demand', async ({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-check-run';document.body.appendChild(host);
    const src={id:'check-source',orchestrationId:'preset',repository:'owner/repo',
      actorFilter:'trusted-bot',eventKind:'check_run.completed',mode:'off',
      policyRevision:1,lastSequence:0};
    const calls:{command:string;runId?:number}[]=[];
    (window as unknown as {saCheckCalls:{command:string;runId?:number}[]}).saCheckCalls=calls;
    mountSuperagent(host,async(command,args)=>{
      calls.push({command,runId:Number(args?.checkRunId)});
      if(command==='bots_list')return [
        {id:'a',name:'A',paused:false},{id:'b',name:'B',paused:false}
      ] as never;
      if(command==='superagent_list')return [{
        id:'preset',name:'Checks Team',coordinatorBotId:'a',workerBotId:'b',
        enabled:false,policyRevision:1
      }] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_source_list')return [src] as never;
      if(command==='superagent_source_set_mode'){
        src.mode=String(args?.mode);src.policyRevision+=1;return {...src} as never;
      }
      if(command==='superagent_source_observe_check_run'){
        if(src.mode!=='observe'||args?.checkRunId!==240)
          throw new Error('Check Run observation attempted without exact native source/input');
        return {sourceId:src.id,deliveryId:'checkrun_240',decision:'observed_permitted',
          policyRevision:src.policyRevision,sequence:1,at:Date.now(),duplicate:false} as never;
      }
      if(command==='superagent_source_decisions')return [{
        sourceId:src.id,deliveryId:'checkrun_240',actor:'trusted-bot',
        eventKind:'check_run.completed',subjectKey:'pull:42',
        decision:'observed_permitted',sequence:1,policyRevision:src.policyRevision,
        at:Date.now(),checkConclusion:'failure',
        checkHeadSha:'0123456789012345678901234567890123456789',
        checkCompletedAt:Date.now()
      }] as never;
      throw new Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-check-run');
  await host.getByRole('button',{name:'Sources',exact:true}).click();
  await host.getByRole('button',{name:'Load sources'}).click();
  await expect(host.getByRole('button',{name:'Observe authenticated Check Run'})).toHaveCount(0);
  await host.getByRole('button',{name:'Enable Observe'}).click();
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('button',{name:'Poll authenticated GitHub'})).toHaveCount(0);
  const input=host.getByRole('textbox',{name:'Check Run ID'});
  await input.fill('0');
  await host.getByRole('button',{name:'Observe authenticated Check Run'}).click();
  await expect(host.locator('.sa-feedback')).toContainText('Enter a positive, bounded Check Run ID');
  await host.getByRole('textbox',{name:'Check Run ID'}).fill('240');
  await host.getByRole('button',{name:'Observe authenticated Check Run'}).click();
  await expect(host.locator('.sa-feedback')).toContainText('observed_permitted');
  await host.getByRole('button',{name:'View decisions'}).click();
  const timeline=host.getByRole('region',{name:'Source decisions'});
  await expect(timeline).toContainText('Observed Check: failure');
  await expect(timeline).toContainText('Head 012345678901');
  const calls=await page.evaluate(()=>(window as unknown as {
    saCheckCalls:{command:string;runId?:number}[]
  }).saCheckCalls);
  expect(calls.filter(c=>c.command==='superagent_source_observe_check_run')).toEqual([
    {command:'superagent_source_observe_check_run',runId:240}
  ]);
  expect(calls.filter(c=>c.command==='superagent_submit'||
    c.command==='superagent_dispatch_worker'||c.command==='superagent_source_poll_authenticated'
  )).toHaveLength(0);
});

test('multi-member Team Builder updates settled history safely without launching work',async({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-configured-roster';document.body.appendChild(host);
    const calls:string[]=[];(window as unknown as {saRosterCalls:string[]}).saRosterCalls=calls;
    const config={id:'team',name:'Security-critical Team',coordinatorBotId:'coordinator',
      workerBotId:'worker',policyRevision:1,enabled:false,ticketCount:1};
    let roster={orchestrationId:'team',policyRevision:1,coordinatorBotId:'coordinator',
      workerBotIds:['worker'],reviewerBotIds:[],executionReady:true};
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker A',paused:false},
        {id:'worker-b',name:'Worker B',paused:false},
        {id:'worker-c',name:'Worker C',paused:false},
        {id:'review-a',name:'Reviewer A',paused:false},
        {id:'review-b',name:'Reviewer B',paused:false},
      ] as never;
      if(command==='superagent_list')return [{...config}] as never;
      if(command==='superagent_tickets')return [{id:'settled-ticket',state:'completed',objective:'Previous completed demand',revision:1}] as never;
      if(command==='superagent_roster')return {...roster} as never;
      if(command==='superagent_roster_update') {
        if(args?.expectedRevision!==config.policyRevision)throw Error('Native policy revision mismatch');
        const input=args?.input as {workerBotIds:string[];reviewerBotIds:string[]};
        if(input.workerBotIds.join(',')!=='worker-c,worker,worker-b' ||
          input.reviewerBotIds.join(',')!=='review-a,review-b')throw Error('Role order validation failed');
        config.policyRevision++;
        config.workerBotId=input.workerBotIds[0]; // Legacy first-member projection.
        roster={...roster,workerBotIds:input.workerBotIds,reviewerBotIds:input.reviewerBotIds,
          policyRevision:config.policyRevision,executionReady:false};
        return {...roster} as never;
      }
      throw Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-configured-roster');
  await host.getByRole('button',{name:'Load native members'}).click();
  const form=host.locator('form[data-sa-form="roster"]');
  // Reviewer draft must survive selecting and reordering Workers before Save.
  await form.locator('input[name="reviewers"][value="review-a"]').check();
  await form.locator('input[name="reviewers"][value="review-b"]').check();
  await form.locator('input[name="workers"][value="worker-b"]').check();
  await form.locator('input[name="workers"][value="worker-c"]').check();
  await expect(form.locator('input[name="reviewers"]:checked')).toHaveCount(2);
  await form.getByRole('button',{name:'Move Worker C up'}).click();
  await form.getByRole('button',{name:'Move Worker C up'}).click();
  await expect(form.locator('input[name="reviewers"]:checked')).toHaveCount(2);
  await expect(form.locator('.sa-worker-order li').first()).toContainText('Worker C');
  await expect(form.locator('input[name="reviewers"][value="review-a"]')).toBeChecked();
  await expect(form.locator('input[name="reviewers"][value="review-b"]')).toBeChecked();
  await expect(form.getByRole('button',{name:'Save configured roles'})).toBeEnabled();
  await form.getByRole('button',{name:'Save configured roles'}).click();
  await expect(host.getByText('Multi-member execution is disabled',{exact:false})).toBeVisible();
  await expect(host.getByRole('region',{name:'Configured Team roles'}))
    .toContainText('Policy revision 2');
  await expect(host.locator('.sa-worker-order li').first()).toContainText('Worker C');
  const calls=await page.evaluate(()=>(window as unknown as {saRosterCalls:string[]}).saRosterCalls);
  expect(calls.filter(value=>value==='superagent_roster_update')).toHaveLength(1);
  expect(calls.filter(value=>value==='superagent_submit' || value==='superagent_set_enabled')).toHaveLength(0);
});


test('paused reviewer remains in the native Team edit payload until explicitly changed', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-paused-reviewer';
    document.body.appendChild(host);
    const calls:unknown[]=[];
    (window as unknown as {saPausedReviewerCalls:unknown[]}).saPausedReviewerCalls=calls;
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'co',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
        {id:'worker-b',name:'Additional Worker',paused:false},
        {id:'review',name:'Paused Reviewer',paused:true,avatar:'panda:2'},
      ] as never;
      if(command==='superagent_list')return [{
        id:'team',name:'Review Team',coordinatorBotId:'co',workerBotId:'worker',
        enabled:false,policyRevision:1,workerCount:1,reviewerCount:1,
      }] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_roster')return {
        orchestrationId:'team',policyRevision:1,coordinatorBotId:'co',
        workerBotIds:['worker'],reviewerBotIds:['review'],maxWorkerAttempts:2,
        executionReady:false,
      } as never;
      if(command==='superagent_roster_update'){
        calls.push(args);
        throw Error('Paused member must be reviewed before a native policy change.');
      }
      throw Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-paused-reviewer');
  await host.getByRole('button',{name:'Load native members'}).click();
  const form=host.locator('form[data-sa-form="roster"]');
  const paused=form.locator('input[name="reviewers"][value="review"]');
  await expect(paused).toBeChecked();
  await expect(paused).toBeDisabled();
  await form.locator('input[name="workers"][value="worker-b"]').check();
  await form.getByRole('button',{name:'Save configured roles'}).click();
  await expect(host.getByRole('alert')).toContainText('Paused member must be reviewed');
  const attempts=await page.evaluate(()=>
    (window as unknown as {saPausedReviewerCalls:Array<{input:{reviewerBotIds:string[];workerBotIds:string[]}}>})
      .saPausedReviewerCalls);
  expect(attempts).toHaveLength(1);
  expect(attempts[0].input.reviewerBotIds).toEqual(['review']);
  expect(attempts[0].input.workerBotIds).toEqual(['worker','worker-b']);
});

test('cross-Team Demands index is native-backed and opens only the original Team Ticket',async({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-cross-team-runs';document.body.appendChild(host);
    const calls:string[]=[];(window as unknown as {saCrossCalls:string[]}).saCrossCalls=calls;
    const configs=[
      {id:'team-a',name:'Economy',coordinatorBotId:'router',workerBotId:'worker',
        enabled:true,policyRevision:2},
      {id:'team-b',name:'Performance',coordinatorBotId:'router',workerBotId:'worker',
        enabled:true,policyRevision:3},
    ];
    const run={id:'demand-b',orchestrationId:'team-b',objective:'Inspect build logs',
      state:'waiting_approval',revision:4,updatedAt:1794470400000,evidence:'private',
      cancelledWorkItemCount:1};
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'router',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return configs as never;
      if(command==='superagent_tickets')return [] as never; // older than local Team page
      if(command==='superagent_all_demands')return [{
        id:run.id,orchestrationId:run.orchestrationId,objective:run.objective,
        state:run.state,revision:run.revision,updatedAt:run.updatedAt,
        cancelledWorkItemCount:run.cancelledWorkItemCount,
        sourceOrigin:{repository:'owner/repo',repositoryId:'456',subjectKey:'issue:42',
          eventKind:'issues.opened',deliveryId:'5000099001'},
      }] as never;
      if(command==='superagent_snapshot') {
        if(args?.ticketId!==run.id)throw Error('Cross-Team Ticket leak');
        const wrongOwner=(window as unknown as {saCrossWrongOwner?:boolean}).saCrossWrongOwner;
        return {ticket:wrongOwner?{...run,orchestrationId:'team-a'}:run,mandate:{actor:'local-user',authorizationId:'native',
          projectId:'project-b',policyRevision:3,expiresAt:1800000000000,
          revoked:false,allowedTools:[],allowedSideEffects:false},
          assignments:[],activity:[],council:null} as never;
      }
      if(command==='superagent_source_thread_links')return [] as never;
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-cross-team-runs');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await global.getByRole('button',{name:'Refresh all Teams'}).click();
  await expect(global).toContainText('Performance');
  await expect(global).toContainText('Inspect build logs');
  const board=global.getByRole('group',{name:'Demand status board'});
  await expect(board).toBeVisible();
  await expect(board.getByRole('region',{name:'Awaiting decision Demands'})).toContainText('Inspect build logs');
  await expect(board.getByRole('region',{name:'Awaiting decision Demands'}))
    .toContainText('1 planned WorkItem cancelled (not executed)');
  await expect(board.getByRole('region',{name:'Awaiting decision Demands'}))
    .toContainText('GitHub intake (historical): owner/repo issue:42');
  await expect(board.getByRole('region',{name:'Working Demands'})).toContainText('No Demands in this state.');
  await global.getByRole('button',{name:'List',exact:true}).click();
  await expect(board).toHaveCount(0);
  await expect(global.locator('.sa-global-demand-list')).toContainText('Performance');
  await expect(global.locator('.sa-global-demand-list')).toContainText('1 planned WorkItem cancelled (not executed)');
  await expect(global.locator('.sa-global-demand-list')).toContainText('GitHub intake (historical): owner/repo issue:42');
  await global.getByRole('button',{name:'Board',exact:true}).click();
  await expect(board).toBeVisible();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Unsent Economy-only objective');
  await host.getByRole('combobox',{name:'Dispatch'}).selectOption('direct');
  await global.getByRole('button',{name:'Open demand'}).click();
  await expect(host.getByRole('region',{name:'Selected orchestration'}))
    .toContainText('Performance');
  await expect(host.getByRole('textbox',{name:'Task objective'})).toHaveValue('');
  await expect(host.getByRole('combobox',{name:'Dispatch'})).toHaveValue('coordinated');
  await expect(host.getByRole('region',{name:'Ticket evidence'}))
    .toContainText('Ticket ID');
  await expect(host.getByRole('region',{name:'Ticket evidence'}))
    .toContainText('1 planned WorkItem cancelled (not executed)');
  const calls=await page.evaluate(()=>(window as unknown as {saCrossCalls:string[]}).saCrossCalls);
  expect(calls.filter(value=>value==='superagent_all_demands')).toHaveLength(1);
  expect(calls.filter(value=>value==='superagent_accept'||value==='superagent_submit')).toHaveLength(0);
  // A full native refresh must not evict an opened Run outside the Team's
  // bounded latest-50 page, or silently discard its revision-bound inspector.
  const team=host.getByRole('region',{name:'Selected orchestration'});
  await team.getByRole('button',{name:'Refresh'}).click();
  await expect(host.getByRole('region',{name:'Ticket evidence'})).toContainText('demand-b');
  await expect(team.getByRole('button',{name:'Accept evidence'})).toBeVisible();
  // A same-ID snapshot owned by another Team is never a valid substitute.
  await page.evaluate(() => {
    (window as unknown as {saCrossWrongOwner:boolean}).saCrossWrongOwner=true;
  });
  await team.getByRole('button',{name:'Refresh'}).click();
  await expect(host.getByRole('alert')).toContainText('Native demand ownership changed');
  await expect(host.getByRole('region',{name:'Ticket evidence'})).toHaveCount(0);
  await expect(team.getByRole('button',{name:'Accept evidence'})).toHaveCount(0);
  const after=await page.evaluate(()=>(window as unknown as {saCrossCalls:string[]}).saCrossCalls);
  expect(after.filter(value=>value==='superagent_accept'||value==='superagent_submit')).toHaveLength(0);
});


test('global Demand Stop checks native ownership/revision before confirmed revocation', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-global-stop-fixture';
    document.body.appendChild(host);
    type Trace = {command:string;args?:Record<string,unknown>};
    const trace:Trace[] = [];
    (window as unknown as {saGlobalStopTrace:Trace[];saGlobalStopStale:boolean}).saGlobalStopTrace=trace;
    (window as unknown as {saGlobalStopStale:boolean}).saGlobalStopStale=true;
    let demand = {id:'run-stop',orchestrationId:'team-b',objective:'Stop bounded work',
      state:'running',revision:6,updatedAt:1794470400000,projectId:'project-b',evidence:null};
    const teams=[{id:'team-a',name:'Economy',coordinatorBotId:'lead',workerBotId:'worker',
      enabled:true,policyRevision:2},{id:'team-b',name:'Performance',
      coordinatorBotId:'lead',workerBotId:'worker',enabled:true,policyRevision:3}];
    mountSuperagent(host, async (command,args) => {
      trace.push({command,args});
      if (command==='bots_list') return [
        {id:'lead',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if (command==='superagent_list') return teams as never;
      if (command==='superagent_tickets') return [] as never;
      if (command==='superagent_all_demands') return [{...demand}] as never;
      if (command==='superagent_snapshot') {
        if (args?.ticketId!==demand.id) throw Error('Wrong Ticket inspected');
        const stale=(window as unknown as {saGlobalStopStale:boolean}).saGlobalStopStale;
        return {ticket:stale?{...demand,revision:demand.revision+1}:{...demand},
          mandate:{actor:'local-user',authorizationId:'native',projectId:'project-b',
            policyRevision:3,expiresAt:1800000000000,revoked:false,
            allowedTools:[],allowedSideEffects:false},
          assignments:[],activity:[],council:null} as never;
      }
      if (command==='superagent_stop') {
        if (args?.ticketId!==demand.id || args?.expectedRevision!==demand.revision)
          throw Error('Native revision guard not supplied');
        demand={...demand,state:'stopped',revision:demand.revision+1};
        return {...demand} as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-global-stop-fixture');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await global.getByRole('button',{name:'Refresh all Teams'}).click();
  await expect(global.getByRole('button',{name:'Cancel Demand'})).toBeVisible();
  await global.getByRole('button',{name:'Cancel Demand'}).click();
  await expect(host.getByRole('alert')).toContainText('Demand changed since the native page');
  await expect(host.getByRole('alertdialog')).toHaveCount(0);
  let trace=await page.evaluate(()=>
    (window as unknown as {saGlobalStopTrace:{command:string}[]}).saGlobalStopTrace);
  expect(trace.filter(item=>item.command==='superagent_stop')).toHaveLength(0);
  await page.evaluate(() => {
    (window as unknown as {saGlobalStopStale:boolean}).saGlobalStopStale=false;
  });
  await global.getByRole('button',{name:'Cancel Demand'}).click();
  const confirm=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
  await expect(confirm).toContainText('revision 6');
  trace=await page.evaluate(()=>
    (window as unknown as {saGlobalStopTrace:{command:string}[]}).saGlobalStopTrace);
  expect(trace.filter(item=>item.command==='superagent_stop')).toHaveLength(0);
  await confirm.getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('status').filter({hasText:'run-stop stopped'})).toBeVisible();
  // The UI must replace the stale cross-Team index with a fresh native
  // result without an extra operator click; Stop must no longer be offered.
  await expect(global).toContainText('Stop bounded work');
  await expect(global).toContainText('stopped');
  await expect(global.getByRole('button',{name:'Cancel Demand'})).toHaveCount(0);
  trace=await page.evaluate(()=>
    (window as unknown as {saGlobalStopTrace:{command:string;args?:Record<string,unknown>}[]}).saGlobalStopTrace);
  expect(trace.filter(item=>item.command==='superagent_stop')).toHaveLength(1);
  expect(trace.find(item=>item.command==='superagent_stop')?.args)
    .toMatchObject({ticketId:'run-stop',expectedRevision:6});
  await global.getByRole('button',{name:'Refresh all Teams'}).click();
  await expect(global.getByRole('button',{name:'Cancel Demand'})).toHaveCount(0);
  await expect(global).toContainText('stopped');
});

for (const initialCoordinatorPending of [false,true]) {
test(`cross-Team blocked Demand retry requires current native identity, confirmation and bounded admission (${initialCoordinatorPending?'Coordinator':'Worker'})`, async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async (initialCoordinatorPending) => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div'); host.id = 'sa-global-retry-fixture';
    document.body.appendChild(host);
    type Mode = 'stale-first' | 'stale-confirm' | 'role-changed' | 'archived-confirm' | 'native-denied' | 'valid';
    type Trace = {command:string;args?:Record<string,unknown>};
    let mode:Mode = 'stale-first', reads = 0, enabled = true;
    const trace:Trace[] = [];
    (window as unknown as {saRetryTrace:Trace[]}).saRetryTrace = trace;
    (window as unknown as {
      saRetryMode:(next:Mode)=>void;saRetryEnabled:(next:boolean)=>void;
    }).saRetryMode = next => {mode = next;reads = 0;};
    (window as unknown as {saRetryEnabled:(next:boolean)=>void}).saRetryEnabled =
      next => {enabled = next;};
    let demand = {id:'retry-7',orchestrationId:'team-b',objective:'Recover scoped Worker',
      state:'blocked',revision:7,updatedAt:1794470400000,projectId:'project-b',evidence:null};
    mountSuperagent(host,async(command,args)=>{
      trace.push({command,args});
      if(command==='bots_list')return [
        {id:'lead',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Economy',coordinatorBotId:'lead',workerBotId:'worker',
          enabled:false,policyRevision:2},
        {id:'team-b',name:'Performance',coordinatorBotId:'lead',workerBotId:'worker',
          enabled,reviewerCount:0,policyRevision:3},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands')return [{...demand}] as never;
      if(command==='superagent_snapshot'){
        if(args?.ticketId!==demand.id)throw Error('Wrong native Ticket identity');
        reads++;
        const stale = mode==='stale-first' || (mode==='stale-confirm' && reads>1);
        return {ticket:{...demand,revision:demand.revision+(stale?1:0)},
          initialCoordinatorPending:mode==='role-changed' && reads>1
            ? !initialCoordinatorPending : initialCoordinatorPending,
          archived:mode==='archived-confirm' && reads>1,
          mandate:{actor:'local-user',authorizationId:'native',projectId:'project-b',
            policyRevision:3,expiresAt:1800000000000,revoked:false,
            allowedTools:[],allowedSideEffects:false},
          assignments:[],activity:[],council:null} as never;
      }
      if(command==='superagent_retry'){
        if(mode==='native-denied')throw Error('Original mandate expired; native retry denied.');
        if(args?.ticketId!==demand.id || args?.expectedRevision!==demand.revision)
          throw Error('Incorrect native retry Ticket or confirmation revision');
        demand={...demand,state:'running',revision:demand.revision+1};
        return {...demand} as never;
      }
      throw Error('Unexpected native operation: '+command);
    });
  },initialCoordinatorPending);
  const host=page.locator('#sa-global-retry-fixture');
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await global.getByRole('button',{name:'Refresh all Teams'}).click();
  const retry=global.getByRole('button',{name:'Retry demand'});
  await expect(retry).toBeVisible();
  await retry.click();
  await expect(host.getByRole('alert')).toContainText('Demand changed since the native page');
  await expect(host.getByRole('alertdialog')).toHaveCount(0);
  await page.evaluate(()=>(window as unknown as {saRetryMode:(v:string)=>void})
    .saRetryMode('stale-confirm'));
  await retry.click();
  const confirm=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
  await expect(confirm).toContainText('revision 7');
  await expect(confirm).toContainText(initialCoordinatorPending
    ? 'read-only Coordinator attempt' : 'read-only Worker attempt');
  await expect(confirm).not.toContainText(initialCoordinatorPending
    ? 'read-only Worker attempt' : 'read-only Coordinator attempt');
  await confirm.getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('alert')).toContainText('Demand changed before confirmation');
  let calls=await page.evaluate(()=>
    (window as unknown as {saRetryTrace:{command:string;args?:Record<string,unknown>}[]}).saRetryTrace);
  expect(calls.filter(call=>call.command==='superagent_retry')).toHaveLength(0);
  for (const changed of ['role-changed','archived-confirm']) {
    await page.evaluate(mode=>(window as unknown as {saRetryMode:(v:string)=>void})
      .saRetryMode(mode),changed);
    await retry.click();
    await confirm.getByRole('button',{name:'Confirm'}).click();
    await expect(host.getByRole('alert')).toContainText('Demand changed before confirmation');
  }
  calls=await page.evaluate(()=>
    (window as unknown as {saRetryTrace:{command:string;args?:Record<string,unknown>}[]}).saRetryTrace);
  expect(calls.filter(call=>call.command==='superagent_retry')).toHaveLength(0);
  await page.evaluate(()=>(window as unknown as {saRetryMode:(v:string)=>void})
    .saRetryMode('native-denied'));
  await retry.click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('alert')).toContainText('Original mandate expired');
  await expect(retry).toBeVisible();
  await page.evaluate(()=>(window as unknown as {saRetryMode:(v:string)=>void})
    .saRetryMode('valid'));
  await retry.click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(global).toContainText('running');
  await expect(global.getByRole('button',{name:'Retry demand'})).toHaveCount(0);
  await expect(host.getByRole('status').filter({hasText:'Native retry admitted'})).toBeVisible();
  calls=await page.evaluate(()=>
    (window as unknown as {saRetryTrace:{command:string;args?:Record<string,unknown>}[]})
      .saRetryTrace);
  expect(calls.filter(call=>call.command==='superagent_retry')).toHaveLength(2);
  expect(calls.find(call=>call.command==='superagent_retry')?.args)
    .toMatchObject({ticketId:'retry-7',expectedRevision:7});
  expect(calls.some(call=>/grant|accept|effect_reserve|council_pass/.test(call.command)))
    .toBe(false);
});
}

test('cross-Team native Demand pages load older Tickets without inferring new work', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-paged-demands'; document.body.appendChild(host);
    const pages: Record<string,unknown>[]=[];
    (window as unknown as {saDemandPages:Record<string,unknown>[]}).saDemandPages=pages;
    const makeDemand=(index:number)=>({
      id:'demand-'+index,orchestrationId:'team',objective:'Ticket '+index,
      state:'blocked',revision:1,updatedAt:2000-index,
    });
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [{id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return [{id:'team',name:'Delivery Team',
        coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        const query = args?.query as Record<string, unknown> | undefined;
        if (!query) throw Error('Native Demand query envelope required');
        pages.push({...query});
        if(query?.beforeId==='demand-199'&&query?.beforeUpdatedAt===1801)
          return [makeDemand(200),makeDemand(201)] as never;
        if(!query?.beforeId)return Array.from({length:200},(_,index)=>makeDemand(index)) as never;
        throw Error('Native pagination cursor mismatch');
      }
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-paged-demands');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await global.getByRole('button',{name:'Refresh all Teams'}).click();
  await expect(global).toContainText('200 native Demands loaded.');
  await global.getByRole('button',{name:'Load older Demands'}).click();
  await expect(global).toContainText('202 native Demands loaded.');
  await expect(global.getByRole('button',{name:'Load older Demands'})).toHaveCount(0);
  await global.getByRole('button',{name:'List',exact:true}).click();
  await expect(global.locator('.sa-global-demand-list li')).toHaveCount(202);
  await expect(global).toContainText('Ticket 201');
  const cursors=await page.evaluate(()=>
    (window as unknown as {saDemandPages:Record<string,unknown>[]}).saDemandPages);
  expect(cursors).toHaveLength(2);
  expect(cursors[1]).toMatchObject({limit:200,beforeUpdatedAt:1801,beforeId:'demand-199'});
});

test('cross-Team Demand pagination rejects overlapping, reordered and foreign Team receipts', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-invalid-demand-pages';
    document.body.appendChild(host);
    type Mode = 'duplicate' | 'out-of-order' | 'foreign' | 'invalid-revision' | 'invalid-objective' | 'valid';
    (window as unknown as {saDemandPageMode:Mode}).saDemandPageMode='duplicate';
    const calls:string[]=[];
    (window as unknown as {saDemandPageCalls:string[]}).saDemandPageCalls=calls;
    const demand=(index:number)=>({
      id:'demand-'+index,orchestrationId:'team',objective:'Task '+index,
      state:'blocked',revision:1,updatedAt:2000-index,projectId:'p',
    });
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [{
        id:'team',name:'Delivery Team',coordinatorBotId:'router',
        workerBotId:'worker',enabled:true,policyRevision:1,projectId:'p',
      }] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        const query=args?.query as Record<string,unknown> | undefined;
        if(query?.orchestrationId!=='team')return [] as never;
        if(!query.beforeId)return Array.from({length:200},(_,i)=>demand(i)) as never;
        if(query.beforeId!=='demand-199' || query.beforeUpdatedAt!==1801)
          throw Error('Incorrect native keyset cursor');
        const mode=(window as unknown as {saDemandPageMode:Mode}).saDemandPageMode;
        if(mode==='duplicate')return [demand(198)] as never;
        if(mode==='out-of-order')return [{...demand(200),updatedAt:1802}] as never;
        if(mode==='foreign')return [{...demand(200),orchestrationId:'other'}] as never;
        if(mode==='invalid-revision')return [{...demand(200),revision:-1}] as never;
        if(mode==='invalid-objective')return [{...demand(200),objective:null}] as never;
        return [demand(200)] as never;
      }
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-invalid-demand-pages');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await global.getByRole('combobox',{name:'Filter Demands by Team'}).selectOption('team');
  await expect(global).toContainText('200 native Demands loaded.');
  for(const mode of ['duplicate','out-of-order','foreign','invalid-revision','invalid-objective'] as const){
    await page.evaluate(value=>{
      (window as unknown as {saDemandPageMode:string}).saDemandPageMode=value;
    },mode);
    await global.getByRole('button',{name:'Load older Demands'}).click();
    await expect(host.getByRole('alert')).toContainText(mode.startsWith('invalid-')
      ? 'Native Demand continuation has malformed Ticket' : 'Native Demand page overlaps');
    await expect(global).toContainText('200 native Demands loaded.');
  }
  await page.evaluate(()=>{
    (window as unknown as {saDemandPageMode:string}).saDemandPageMode='valid';
  });
  await global.getByRole('button',{name:'Load older Demands'}).click();
  await expect(global).toContainText('201 native Demands loaded.');
  await expect(global.getByRole('button',{name:'Load older Demands'})).toHaveCount(0);
  const calls=await page.evaluate(()=>
    (window as unknown as {saDemandPageCalls:string[]}).saDemandPageCalls);
  expect(calls.filter(command=>command==='superagent_all_demands')).toHaveLength(7);
  expect(calls.filter(command=>command==='superagent_stop'||command==='superagent_submit')).toHaveLength(0);
});

test('native Demand first page denies foreign Team, state, project and duplicate receipts', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div'); host.id = 'sa-first-page-boundary';
    document.body.appendChild(host);
    type Mode = 'foreign-team' | 'wrong-state' | 'wrong-project' | 'duplicate' | 'valid';
    let mode: Mode = 'foreign-team';
    const calls: string[] = [];
    (window as unknown as {setSaFirstPageMode:(next:Mode)=>void}).setSaFirstPageMode =
      next => { mode = next; };
    (window as unknown as {saFirstPageCalls:string[]}).saFirstPageCalls = calls;
    mountSuperagent(host, async (command, args) => {
      calls.push(command);
      if (command === 'bots_list') return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if (command === 'superagent_list') return [
        {id:'team-a',name:'Economy',coordinatorBotId:'lead',
          workerBotId:'worker',enabled:false,policyRevision:2},
        {id:'team-b',name:'Performance',coordinatorBotId:'lead',
          workerBotId:'worker',enabled:false,policyRevision:2},
      ] as never;
      if (command === 'superagent_tickets') return [] as never;
      if (command === 'superagent_all_demands') {
        const query = args?.query as Record<string,unknown> | undefined;
        if (query?.orchestrationId !== 'team-a') return [] as never;
        const row = {id:'demand-a',orchestrationId:'team-a',objective:'Native scoped demand',
          state:'blocked',projectId:'project-a',revision:2,updatedAt:2000};
        if (mode === 'foreign-team') return [{...row,orchestrationId:'team-b'}] as never;
        if (mode === 'wrong-state') return [{...row,state:'completed'}] as never;
        if (mode === 'wrong-project') return [{...row,projectId:'project-b'}] as never;
        if (mode === 'duplicate') return [row,row] as never;
        return [row] as never;
      }
      throw Error('Unexpected native operation: '+command);
    });
  });
  const host = page.locator('#sa-first-page-boundary');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global = host.getByRole('region',{name:'All Demands across Teams'});
  const rejected = 'Native Demand index returned invalid, duplicate or out-of-scope records';
  await global.getByRole('combobox',{name:'Filter Demands by Team'}).selectOption('team-a');
  await expect(host.getByRole('alert')).toContainText(rejected);
  await expect(global.getByRole('button',{name:'Open demand'})).toHaveCount(0);
  await page.evaluate(() =>
    (window as unknown as {setSaFirstPageMode:(mode:'wrong-state')=>void})
      .setSaFirstPageMode('wrong-state'));
  await global.getByRole('combobox',{name:'Filter Demands by State'}).selectOption('blocked');
  await expect(host.getByRole('alert')).toContainText(rejected);
  await page.evaluate(() =>
    (window as unknown as {setSaFirstPageMode:(mode:'wrong-project')=>void})
      .setSaFirstPageMode('wrong-project'));
  await global.getByRole('textbox',{name:'Exact admitted Project ID'}).fill('project-a');
  await global.getByRole('button',{name:'Apply project filter'}).click();
  await expect(host.getByRole('alert')).toContainText(rejected);
  await page.evaluate(() =>
    (window as unknown as {setSaFirstPageMode:(mode:'duplicate')=>void})
      .setSaFirstPageMode('duplicate'));
  await global.getByRole('button',{name:'Refresh selected Team'}).click();
  await expect(host.getByRole('alert')).toContainText(rejected);
  await expect(global.getByRole('button',{name:'Cancel Demand'})).toHaveCount(0);
  await page.evaluate(() =>
    (window as unknown as {setSaFirstPageMode:(mode:'valid')=>void})
      .setSaFirstPageMode('valid'));
  await global.getByRole('button',{name:'Refresh selected Team'}).click();
  await expect(global).toContainText('1 native Demands loaded.');
  await expect(global).toContainText('Native scoped demand');
  const calls = await page.evaluate(() =>
    (window as unknown as {saFirstPageCalls:string[]}).saFirstPageCalls);
  expect(calls.filter(command => command === 'superagent_all_demands')).toHaveLength(5);
  expect(calls.some(command => /submit|dispatch|stop|grant|accept/.test(command))).toBe(false);
});


test('Demand search rejects out-of-scope native rows and unordered first pages without exposing controls', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-demand-search-identity';
    document.body.appendChild(host);
    type Mode='wrong-first'|'unordered-first'|'valid-first'|'wrong-next'|'valid-next';
    let mode:Mode='wrong-first';
    const calls:string[]=[];
    (window as unknown as {saSetSearchMode:(value:Mode)=>void}).saSetSearchMode =
      value => { mode=value; };
    (window as unknown as {saScopeCommands:string[]}).saScopeCommands=calls;
    const demand=(index:number,objective:string)=>({
      id:'demand-'+index,orchestrationId:'team',objective,state:'blocked',
      revision:1,updatedAt:2000-index,projectId:'project',
    });
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [{
        id:'team',name:'Search Team',coordinatorBotId:'lead',
        workerBotId:'worker',enabled:false,policyRevision:1,projectId:'project',
      }] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        const query=args?.query as Record<string,unknown> | undefined;
        if(query?.searchQuery!=='NEEDLE') return [] as never;
        if(!query.beforeId) {
          if(mode==='wrong-first')return [demand(0,'Unrelated task')] as never;
          if(mode==='unordered-first')return [
            demand(1,'Needle older'),demand(0,'NEEDLE newer'),
          ] as never;
          return Array.from({length:200},(_,i)=>demand(i,'Needle '+i)) as never;
        }
        if(query.beforeId!=='demand-199'||query.beforeUpdatedAt!==1801)
          throw Error('Wrong native continuation cursor');
        if(mode==='wrong-next')return [demand(200,'Unrelated next page')] as never;
        return [demand(200,'Needle page 201')] as never;
      }
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-demand-search-identity');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  const search=global.getByRole('searchbox',{name:'Search Demands by objective'});
  await search.fill('NEEDLE');
  await search.press('Enter');
  const scopeError='Native Demand index returned invalid, duplicate or out-of-scope records';
  await expect(host.getByRole('alert')).toContainText(scopeError);
  await expect(global.getByRole('button',{name:'Cancel Demand'})).toHaveCount(0);
  await page.evaluate(()=>(window as unknown as {saSetSearchMode:(value:string)=>void})
    .saSetSearchMode('unordered-first'));
  await search.press('Enter');
  await expect(host.getByRole('alert')).toContainText(scopeError);
  await expect(global.getByRole('button',{name:'Open demand'})).toHaveCount(0);
  await page.evaluate(()=>(window as unknown as {saSetSearchMode:(value:string)=>void})
    .saSetSearchMode('valid-first'));
  await search.press('Enter');
  await expect(global).toContainText('200 native Demands loaded.');
  await page.evaluate(()=>(window as unknown as {saSetSearchMode:(value:string)=>void})
    .saSetSearchMode('wrong-next'));
  await global.getByRole('button',{name:'Load older Demands'}).click();
  await expect(host.getByRole('alert')).toContainText('Native Demand page overlaps');
  await expect(global).toContainText('200 native Demands loaded.');
  await page.evaluate(()=>(window as unknown as {saSetSearchMode:(value:string)=>void})
    .saSetSearchMode('valid-next'));
  await global.getByRole('button',{name:'Load older Demands'}).click();
  await expect(global).toContainText('201 native Demands loaded.');
  const calls=await page.evaluate(()=>
    (window as unknown as {saScopeCommands:string[]}).saScopeCommands);
  expect(calls.filter(command=>command==='superagent_all_demands')).toHaveLength(5);
  expect(calls.some(command=>/submit|dispatch|stop|accept|grant|reserve/.test(command))).toBe(false);
});

test('native Team filter pages independently and resets pagination when changing Teams', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-filtered-demands';
    document.body.appendChild(host);
    const queries:Record<string,unknown>[]=[];
    (window as unknown as {saFilteredQueries:Record<string,unknown>[]}).saFilteredQueries=queries;
    const demand=(id:string,team:string,at:number)=>({
      id,orchestrationId:team,objective:'Task '+id,state:'blocked',revision:1,updatedAt:at,
    });
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Economy',coordinatorBotId:'lead',workerBotId:'worker',
          enabled:true,policyRevision:2},
        {id:'team-b',name:'Performance',coordinatorBotId:'lead',workerBotId:'worker',
          enabled:true,policyRevision:2},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        const query = args?.query as Record<string, unknown> | undefined;
        if (!query) throw Error('Native Demand query envelope required');
        queries.push({...query});
        if(query?.stateFilter==='running')return [] as never;
        if(query?.stateFilter && query.stateFilter!=='blocked')
          throw Error('Invalid native Demand state');
        if(query?.orchestrationId==='team-b'){
          if(query?.beforeId==='b-199' && query?.beforeUpdatedAt===1801)
            return [demand('b-200','team-b',1800)] as never;
          if(!query?.beforeId)return Array.from({length:200},(_,i)=>
            demand('b-'+i,'team-b',2000-i)) as never;
        }
        if(query?.orchestrationId==='team-a' && !query?.beforeId)
          return [demand('a-0','team-a',1900)] as never;
        if(!query?.orchestrationId && !query?.beforeId)
          return [demand('b-0','team-b',2000),demand('a-0','team-a',1900)] as never;
        throw Error('Invalid native Team-scoped cursor');
      }
      throw Error('Unexpected native read: '+command);
    });
  });
  const global=page.locator('#sa-filtered-demands')
    .getByRole('region',{name:'All Demands across Teams'});
  await page.locator('#sa-filtered-demands')
    .getByRole('button',{name:'Demands / Runs'}).click();
  const filter=global.getByRole('combobox',{name:'Filter Demands by Team'});
  await filter.selectOption('team-b');
  await expect(global).toContainText('200 native Demands loaded.');
  await global.getByRole('button',{name:'Load older Demands'}).click();
  await expect(global).toContainText('201 native Demands loaded.');
  await filter.selectOption('team-a');
  await expect(global).toContainText('1 native Demands loaded.');
  await expect(global).toContainText('Task a-0');
  await expect(global).not.toContainText('Task b-200');
  await filter.selectOption('');
  await expect(global).toContainText('2 native Demands loaded.');
  const state=global.getByRole('combobox',{name:'Filter Demands by State'});
  await state.selectOption('running');
  await expect(global).toContainText('0 native Demands loaded.');
  await state.selectOption('blocked');
  await expect(global).toContainText('2 native Demands loaded.');
  const queries=await page.evaluate(()=>
    (window as unknown as {saFilteredQueries:Record<string,unknown>[]}).saFilteredQueries);
  expect(queries).toMatchObject([
    {limit:200,orchestrationId:'team-b'},
    {limit:200,orchestrationId:'team-b',beforeId:'b-199',beforeUpdatedAt:1801},
    {limit:200,orchestrationId:'team-a'},
    {limit:200,orchestrationId:undefined},
    {limit:200,orchestrationId:undefined,stateFilter:'running'},
    {limit:200,orchestrationId:undefined,stateFilter:'blocked'},
  ]);
  expect(queries).toHaveLength(6);
});



test('native project filter preserves immutable Ticket scope across pages and other Teams', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-project-filter';
    document.body.appendChild(host);
    const queries:Record<string,unknown>[]=[];
    (window as unknown as {saProjectQueries:Record<string,unknown>[]}).saProjectQueries=queries;
    const item=(id:string,team:string,at:number)=>({
      id,orchestrationId:team,objective:'Scoped '+id,state:'blocked',
      projectId:team==='team-a'?'project-a':'project-b',
      revision:0,updatedAt:at,
    });
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Team A',coordinatorBotId:'lead',workerBotId:'worker',
          projectId:'project-a',enabled:false,policyRevision:1},
        {id:'team-b',name:'Team B',coordinatorBotId:'lead',workerBotId:'worker',
          projectId:'project-b',enabled:false,policyRevision:1},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands') {
        const query=args?.query as Record<string,unknown>;
        queries.push({...query});
        if(query.projectId==='project-a') {
          if(query.beforeId==='a-199' && query.beforeUpdatedAt===1801)
            return [item('a-200','team-a',1800)] as never;
          if(!query.beforeId)
            return Array.from({length:200},(_,i)=>item('a-'+i,'team-a',2000-i)) as never;
        }
        if(query.projectId==='project-b' && !query.beforeId)
          return [item('b-0','team-b',2000)] as never;
        if(!query.projectId && !query.beforeId)
          return [item('b-0','team-b',2000),item('a-0','team-a',2000)] as never;
        throw Error('Unsupported native project cursor');
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-project-filter');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  const project=global.getByRole('combobox',{name:'Filter Demands by Project'});
  await project.selectOption('project-a');
  await expect(global).toContainText('200 native Demands loaded.');
  await global.getByRole('button',{name:'Load older Demands'}).click();
  await expect(global).toContainText('201 native Demands loaded.');
  await project.selectOption('project-b');
  await expect(global).toContainText('1 native Demands loaded.');
  await expect(global).toContainText('Scoped b-0');
  await expect(global).not.toContainText('Scoped a-200');
  await project.selectOption('');
  await expect(global).toContainText('2 native Demands loaded.');
  const queries=await page.evaluate(()=>
    (window as unknown as {saProjectQueries:Record<string,unknown>[]}).saProjectQueries);
  expect(queries).toMatchObject([
    {limit:200,projectId:'project-a'},
    {limit:200,projectId:'project-a',beforeId:'a-199',beforeUpdatedAt:1801},
    {limit:200,projectId:'project-b'},
    {limit:200,projectId:undefined},
  ]);
  expect(queries).toHaveLength(4);
});

test('historical native Ticket project stays visible and filterable after Team changes', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-historical-project';
    document.body.appendChild(host);
    const queries:Record<string,unknown>[]=[];
    (window as unknown as {saHistoricalQueries:Record<string,unknown>[]}).saHistoricalQueries=queries;
    const archived={id:'old-run',orchestrationId:'team',objective:'Historical run',
      state:'blocked',revision:2,updatedAt:2000,projectId:'archived-project'};
    const recent={id:'new-run',orchestrationId:'team',objective:'Recent run',
      state:'running',revision:1,updatedAt:3000,projectId:'current-project'};
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team',name:'Updated Team',coordinatorBotId:'lead',workerBotId:'worker',
          projectId:'current-project',enabled:false,policyRevision:2},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands'){
        const query=args?.query as Record<string,unknown>;
        queries.push({...query});
        if(query.projectId==='archived-project')return [archived] as never;
        if(query.projectId==='unknown-old-project')return [] as never;
        if(!query.projectId)return [recent,archived] as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-historical-project');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  await global.getByRole('button',{name:'Refresh all Teams'}).click();
  await expect(global).toContainText('Project archived-project');
  await global.getByRole('combobox',{name:'Filter Demands by Project'})
    .selectOption('archived-project');
  await expect(global).toContainText('1 native Demands loaded.');
  await expect(global).toContainText('Historical run');
  await expect(global).not.toContainText('Recent run');
  await global.getByRole('textbox',{name:'Exact admitted Project ID'}).fill('unknown-old-project');
  await global.getByRole('button',{name:'Apply project filter'}).click();
  await expect(global).toContainText('0 native Demands loaded.');
  expect(await page.evaluate(() =>
    (window as unknown as {saHistoricalQueries:Record<string,unknown>[]}).saHistoricalQueries
  )).toMatchObject([
    {limit:200,projectId:undefined},
    {limit:200,projectId:'archived-project'},
    {limit:200,projectId:'unknown-old-project'},
  ]);
});

test('native objective search filters durable Demands before pagination without dispatch', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-native-objective-search';
    document.body.appendChild(host);
    const queries:Record<string,unknown>[]=[];
    (window as unknown as {saSearchQueries:Record<string,unknown>[]}).saSearchQueries=queries;
    const demand=(id:string,team:string,objective:string)=>({
      id,orchestrationId:team,objective,state:'blocked',revision:1,updatedAt:2000,
    });
    mountSuperagent(host,async(command,args) => {
      if(command==='bots_list')return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Economy',coordinatorBotId:'lead',
          workerBotId:'worker',enabled:false,policyRevision:1},
        {id:'team-b',name:'Security',coordinatorBotId:'lead',
          workerBotId:'worker',enabled:false,policyRevision:1},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_all_demands') {
        const query = args?.query as Record<string, unknown> | undefined;
        if (!query) throw Error('Native Demand query envelope required');
        queries.push({...query});
        if(query?.searchQuery==='NEEDLE')return [
          demand('match-b','team-b','NEEDLE in another Team'),
          demand('match-a','team-a','Needle hidden past page 200'),
        ] as never;
        if(query?.searchQuery)throw Error('Native objective filter mismatch');
        return [demand('recent','team-a','Recent unrelated work')] as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-native-objective-search');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const global=host.getByRole('region',{name:'All Demands across Teams'});
  const search=global.getByRole('searchbox',{name:'Search Demands by objective'});
  await search.fill('NEEDLE');
  await search.press('Enter');
  await expect(global).toContainText('2 native Demands loaded.');
  await expect(global).toContainText('Needle hidden past page 200');
  await expect(global).not.toContainText('Recent unrelated work');
  await expect(global).toContainText('matching objective "NEEDLE"');
  await global.getByRole('button',{name:'List',exact:true}).click();
  await expect(global.locator('.sa-global-demand-list li')).toHaveCount(2);
  await search.fill('');
  await global.getByRole('button',{name:'Search Demands'}).click();
  await expect(global).toContainText('Recent unrelated work');
  await expect(global).not.toContainText('matching objective "NEEDLE"');
  const queries=await page.evaluate(()=>
    (window as unknown as {saSearchQueries:Record<string,unknown>[]}).saSearchQueries);
  expect(queries).toMatchObject([
    {limit:200,searchQuery:'NEEDLE'},
    {limit:200,searchQuery:undefined},
  ]);
  expect(queries).toHaveLength(2);
});

test('manual demand preflight shows native read-only scope and never admits work', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-native-preflight-test'; document.body.appendChild(host);
    const calls: string[] = [];
    mountSuperagent(host, async (command, args) => {
      calls.push(command);
      if (command === 'bots_list') return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if (command === 'superagent_list') return [{id:'team',name:'Manual Team',
        coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:2}] as never;
      if (command === 'superagent_tickets') return [] as never;
      if (command === 'superagent_preflight') {
        if (args?.orchestrationId !== 'team' || args?.objective !== 'Inspect changes')
          throw Error('Wrong preflight request');
        return {orchestrationId:'team',policyRevision:2,projectId:'isolated-project',
          selectedBotId:args.coordinated ? 'router' : 'worker',
          selectedRole:args.coordinated ? 'coordinator' : 'worker',
          eligible:true,reason:null,allowedTools:[],allowedSideEffects:false,
          attemptBudgetMs:1800000} as never;
      }
      throw Error('Unexpected command '+command);
    });
    (window as unknown as {saPreflightCalls:()=>string[]}).saPreflightCalls = () => calls;
  });
  const host = page.locator('#sa-native-preflight-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Inspect changes');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await host.getByRole('button',{name:'Review native preflight'}).click();
  const panel = host.getByRole('region',{name:'Native demand preflight'});
  await expect(panel).toContainText('Eligible for manual read-only admission now.');
  await expect(panel).toContainText('Router');
  await expect(panel).toContainText('isolated-project / 2');
  await expect(panel).toContainText('none / no side effects');
  await expect(panel).toContainText('not a grant, Ticket or guaranteed reservation');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeEnabled();
  await expect(host.getByRole('textbox',{name:'Task objective'})).toHaveValue('Inspect changes');
  const calls = await page.evaluate(() =>
    (window as unknown as {saPreflightCalls:()=>string[]}).saPreflightCalls());
  expect(calls.filter(name=>name==='superagent_preflight')).toHaveLength(1);
  expect(calls.filter(name=>name.includes('submit')||name.includes('dispatch'))).toHaveLength(0);
  await host.getByRole('textbox',{name:'Task objective'}).fill('Changed objective');
  await expect(panel).toHaveCount(0);
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
});

test('manual Demand cannot dispatch a blocked or revision-stale native preflight', async ({page}) => {
  await page.route('**/__superagent_preflight_fixture__', route => route.fulfill({contentType:'text/html',body:'<!doctype html><html><body></body></html>'}));
  await page.goto('/__superagent_preflight_fixture__');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-preflight-revalidation-test'; document.body.appendChild(host);
    const calls:string[]=[];
    let inspected=0;
    mountSuperagent(host, async (command) => {
      calls.push(command);
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Revision-sensitive Team',coordinatorBotId:'router',
        workerBotId:'worker',enabled:true,policyRevision:4,
      }] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_preflight') {
        inspected++;
        return {
          orchestrationId:'team',policyRevision:inspected===3?5:4,
          projectId:'safe-project',selectedBotId:'worker',selectedRole:'worker',
          eligible:inspected!==1,reason:inspected===1?'Worker occupied':null,
          allowedTools:[],allowedSideEffects:false,attemptBudgetMs:1800000,
        } as never;
      }
      throw Error('Unexpected native operation '+command);
    });
    (window as unknown as {saNativeAdmissionCalls:()=>string[]}).saNativeAdmissionCalls=()=>calls;
  });
  const host=page.locator('#sa-preflight-revalidation-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Inspect a bounded fixture');
  await host.getByRole('combobox',{name:'Dispatch'}).selectOption('direct');
  const submit=host.getByRole('button',{name:'Dispatch manually'});
  await expect(submit).toBeDisabled();
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(host.getByRole('region',{name:'Native demand preflight'}))
    .toContainText('Not eligible for immediate admission: Worker occupied');
  await expect(submit).toBeDisabled();
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(submit).toBeEnabled();
  await submit.click();
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('No write grant is issued.');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText(
    'Native admission scope or availability changed. Review a fresh preflight.');
  await expect(submit).toBeDisabled();
  const calls=await page.evaluate(() =>
    (window as unknown as {saNativeAdmissionCalls:()=>string[]}).saNativeAdmissionCalls());
  expect(calls.filter(command=>command==='superagent_preflight')).toHaveLength(3);
  expect(calls.filter(command=>command.includes('submit'))).toHaveLength(0);
});

test('Desktop Demand attempt and duration ceilings require a fresh native preflight and exact confirmation', async ({page}) => {
  await page.route('**/__superagent_preflight_fixture__', route => route.fulfill({contentType:'text/html',body:'<!doctype html><html><body></body></html>'}));
  await page.goto('/__superagent_preflight_fixture__');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-demand-budget-test'; document.body.appendChild(host);
    const submissions:Array<{command:string;args:unknown}>=[];
    mountSuperagent(host, async (command,args) => {
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Bounded Team',coordinatorBotId:'router',
        workerBotId:'worker',enabled:true,policyRevision:3,
      }] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_preflight') return {
        orchestrationId:'team',policyRevision:3,projectId:'project',
        selectedBotId:args?.coordinated?'router':'worker',
        selectedRole:args?.coordinated?'coordinator':'worker',
        eligible:true,reason:null,allowedTools:[],allowedSideEffects:false,
        attemptBudgetMs:1800000,teamWorkerAttemptLimit:2,
      } as never;
      if(command.startsWith('superagent_submit')) {
        submissions.push({command,args});
        throw Error('Native fixture denied dispatch');
      }
      throw Error('Unexpected native command '+command);
    });
    (window as unknown as {saBudgetSubmissions:()=>unknown[]}).saBudgetSubmissions=()=>submissions;
  });
  const host=page.locator('#sa-demand-budget-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Inspect a bounded checkout');
  const ceiling=host.getByRole('combobox',{name:'Worker attempt ceiling for this Demand'});
  const dispatch=host.getByRole('button',{name:'Dispatch manually'});
  await ceiling.selectOption('3');
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(host.getByRole('alert')).toContainText('exceeds the reviewed native Team ceiling');
  await expect(dispatch).toBeDisabled();
  await ceiling.selectOption('1');
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(host.getByRole('region',{name:'Native demand preflight'})).toContainText('1 / Team ceiling 2');
  await expect(dispatch).toBeEnabled();
  await ceiling.selectOption('2');
  await expect(dispatch).toBeDisabled();
  await ceiling.selectOption('1');
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await host.getByRole('combobox',{name:'Demand authorization lifetime'}).selectOption('15');
  await expect(dispatch).toBeDisabled();
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(host.getByRole('region',{name:'Native demand preflight'})).toContainText('15 minutes');
  await dispatch.click();
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'})).toContainText('Authorization lifetime: 15 minutes');
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('Worker attempt ceiling: 1.');
  const before=await page.evaluate(()=>(window as unknown as {saBudgetSubmissions:()=>unknown[]}).saBudgetSubmissions());
  expect(before).toHaveLength(0);
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('Native fixture denied dispatch');
  const after=await page.evaluate(()=>(window as unknown as {saBudgetSubmissions:()=>unknown[]}).saBudgetSubmissions());
  expect(after).toEqual([{command:'superagent_submit_bounded',args:{input:{
    orchestrationId:'team',objective:'Inspect a bounded checkout',
    requestKey:expect.any(String),expectedTeamRevision:3,
    coordinated:true,maxWorkerAttempts:1,maxDurationMinutes:15,
  }}}]);
});

test('Demand edits during native preflight cannot restore stale dispatch authority', async ({page}) => {
  await page.route('**/__superagent_preflight_fixture__', route => route.fulfill({contentType:'text/html',body:'<!doctype html><html><body></body></html>'}));
  await page.goto('/__superagent_preflight_fixture__');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-preflight-race-test'; document.body.appendChild(host);
    const objectives: unknown[] = [];
    let release: () => void = () => {};
    const waiting = new Promise<void>(resolve => { release = resolve; });
    mountSuperagent(host, async (command,args) => {
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Race Team',coordinatorBotId:'router',workerBotId:'worker',
        enabled:true,policyRevision:3,
      }] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_preflight') {
        objectives.push(args?.objective);
        if(objectives.length===1) await waiting;
        return {
          orchestrationId:'team',policyRevision:3,projectId:'project',
          selectedBotId:args?.coordinated?'router':'worker',
          selectedRole:args?.coordinated?'coordinator':'worker',
          eligible:true,reason:null,allowedTools:[],allowedSideEffects:false,
          attemptBudgetMs:1800000,teamWorkerAttemptLimit:2,
        } as never;
      }
      throw Error('Unexpected native command '+command);
    });
    Object.assign(window,{saRaceRelease:release,saRaceObjectives:()=>objectives});
  });
  const host=page.locator('#sa-preflight-race-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const objective=host.getByRole('textbox',{name:'Task objective'});
  const review=host.getByRole('button',{name:'Review native preflight'});
  const submit=host.getByRole('button',{name:'Dispatch manually'});
  await objective.fill('Original objective');
  await review.click();
  await expect(review).toBeDisabled();
  await objective.fill('Revised objective');
  await host.getByRole('combobox',{name:'Dispatch'}).selectOption('direct');
  await expect(review).toBeDisabled();
  await page.evaluate(()=>(window as unknown as {saRaceRelease:()=>void}).saRaceRelease());
  await expect(host.getByRole('alert')).toContainText('Demand draft or Team changed during native preflight');
  await expect(objective).toHaveValue('Revised objective');
  await expect(submit).toBeDisabled();
  await review.click();
  await expect(submit).toBeEnabled();
  expect(await page.evaluate(()=>(window as unknown as {saRaceObjectives:()=>unknown[]}).saRaceObjectives()))
    .toEqual(['Original objective','Revised objective']);
});

test('manual Demand preserves native blocked-Ticket staging without granting write authority', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-stage-blocked-test'; document.body.appendChild(host);
    const calls:string[]=[];
    const tickets:Array<Record<string,unknown>>=[];
    mountSuperagent(host, async (command,args) => {
      calls.push(command);
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Queue Team',coordinatorBotId:'router',workerBotId:'worker',
        enabled:true,policyRevision:3,
      }] as never;
      if(command==='superagent_tickets') return tickets as never;
      if(command==='superagent_snapshot' || command==='superagent_source_thread_links') {
        const ticket=tickets.find(item=>item.id===args?.ticketId);
        if(!ticket || ticket.id!=='blocked-ticket' || ticket.orchestrationId!=='team')
          throw Error('Unexpected blocked Ticket identity');
        if(command==='superagent_source_thread_links') return [] as never;
        return {ticket,mandate:{actor:'operator',authorizationId:'manual',policyRevision:3,
          projectId:'project',expiresAt:1800000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},assignments:[],activity:[],timeline:[]} as never;
      }
      if(command==='superagent_preflight') return {
        orchestrationId:'team',policyRevision:3,projectId:'project',
        selectedBotId:'worker',selectedRole:'worker',
        eligible:false,canStageBlocked:true,reason:'Worker or checkout occupied',
        allowedTools:[],allowedSideEffects:false,attemptBudgetMs:1800000,
      } as never;
      if(command==='superagent_submit') {
        tickets.push({id:'blocked-ticket',orchestrationId:'team',
          objective:'Queue a second task',state:'blocked',revision:1,evidence:null});
        return tickets[0] as never;
      }
      throw Error('Unexpected native command '+command);
    });
    (window as unknown as {saBlockedCalls:()=>string[]}).saBlockedCalls=()=>calls;
  });
  const host=page.locator('#sa-stage-blocked-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Queue a second task');
  await host.getByRole('combobox',{name:'Dispatch'}).selectOption('direct');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  await host.getByRole('button',{name:'Review native preflight'}).click();
  await expect(host.getByRole('region',{name:'Native demand preflight'}))
    .toContainText('blocked Demand may be durably queued');
  await host.getByRole('button',{name:'Submit busy Demand'}).click();
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('may start immediately');
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('No write grant is issued.');
  const before=await page.evaluate(() =>
    (window as unknown as {saBlockedCalls:()=>string[]}).saBlockedCalls());
  expect(before.filter(name=>name==='superagent_submit')).toHaveLength(0);
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.locator('.sa-tickets')).toContainText('blocked');
  const evidence=host.getByRole('region',{name:'Ticket evidence'});
  await expect(evidence.getByText('blocked-ticket',{exact:true})).toBeVisible();
  await expect(evidence.getByText('blocked / 1',{exact:true})).toBeVisible();
  await expect(evidence).toContainText('No side effects allowed');
  await expect(evidence).toContainText('Tools: none');
  const calls=await page.evaluate(() =>
    (window as unknown as {saBlockedCalls:()=>string[]}).saBlockedCalls());
  expect(calls.filter(name=>name==='superagent_preflight')).toHaveLength(2);
  expect(calls.filter(name=>name==='superagent_submit')).toHaveLength(1);
  expect(calls.filter(name=>name==='superagent_snapshot')).toHaveLength(1);
  expect(calls.filter(name=>name==='superagent_source_thread_links')).toHaveLength(1);
  expect(calls.some(name=>/superagent_(queue_scoped_creation|dispatch|retry|accept|reject)/.test(name))).toBe(false);
});

test('scoped creation draft survives redraw and cannot authorize an edited confirmation', async ({page}) => {
  await page.route('**/__superagent_scoped_draft__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_scoped_draft__');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-scoped-draft';document.body.appendChild(host);
    const calls:Array<{command:string;args:unknown}>=[];
    const state={calls,hold:false,release:undefined as (()=>void)|undefined};
    (window as unknown as {saScopedDraft:typeof state}).saScopedDraft=state;
    const team={id:'team',name:'Team',coordinatorBotId:'lead',workerBotId:'worker',enabled:true,policyRevision:2};
    mountSuperagent(host,async(command,args)=>{
      calls.push({command,args});
      if(command==='bots_list') return [{id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [team,{...team,id:'other',name:'Other Team'}] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_preflight') {
        if(state.hold) await new Promise<void>(resolve=>{state.release=resolve;});
        return {orchestrationId:(args as {orchestrationId:string}).orchestrationId,
          policyRevision:2,projectId:'project',selectedRole:'coordinator',selectedBotId:'lead',
          eligible:true,canQueueDispatch:true,allowedTools:[],allowedSideEffects:false,
          attemptBudgetMs:60000,teamWorkerAttemptLimit:2} as never;
      }
      if(command==='superagent_queue_scoped_creation') throw Error('Native fixture refused creation.');
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-scoped-draft');
  const path=host.locator('input[name="scopedCreationPath"]');
  const command=host.locator('select[name="scopedTestCommand"]');
  const authorize=host.getByRole('button',{name:'Authorize new file and queue'});
  const review=host.getByRole('button',{name:'Review native preflight'});
  const setup=async()=>{
    await host.getByRole('textbox',{name:'Task objective'}).fill('Create one file');
    await host.locator('select[name="demandAttemptLimit"]').selectOption('1');
    await review.click();
    await expect(authorize).toBeEnabled();
  };
  const writes=()=>page.evaluate(()=>(window as unknown as {saScopedDraft:{calls:Array<{command:string;args:unknown}>}})
    .saScopedDraft.calls.filter(call=>call.command==='superagent_queue_scoped_creation'));
  await host.locator('[data-sa-select="team"]').click();
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await setup();
  await path.fill('src/new-&-file.txt');
  await command.selectOption('npm test');
  await authorize.click();
  const dialog=host.getByRole('alertdialog');
  await expect(dialog).toContainText('src/new-&-file.txt');
  await expect(dialog).toContainText('npm test');
  await host.getByRole('button',{name:'Cancel',exact:true}).click();
  await expect(path).toHaveValue('src/new-&-file.txt');
  await expect(command).toHaveValue('npm test');
  await authorize.click();
  await path.fill('src/changed.txt');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('Demand or Team changed before confirmation');
  expect(await writes()).toHaveLength(0);
  await expect(path).toHaveValue('src/changed.txt');
  await authorize.click();
  await page.evaluate(()=>{(window as unknown as {saScopedDraft:{hold:boolean}}).saScopedDraft.hold=true;});
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect.poll(()=>page.evaluate(()=>Boolean((window as unknown as {saScopedDraft:{release?:()=>void}}).saScopedDraft.release))).toBe(true);
  try {
    await command.selectOption('cargo test --locked --offline');
  } finally {
    await page.evaluate(()=>{
      const state=(window as unknown as {saScopedDraft:{hold:boolean;release?:()=>void}}).saScopedDraft;
      state.hold=false;state.release?.();
    });
  }
  await expect(host.getByRole('alert')).toContainText('Native admission scope or availability changed');
  expect(await writes()).toHaveLength(0);
  await review.click();
  await expect(path).toHaveValue('src/changed.txt');
  await expect(command).toHaveValue('cargo test --locked --offline');
  await authorize.click();
  await expect(dialog).toContainText('cargo test --locked --offline');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('Native fixture refused creation.');
  const submitted=await writes();
  expect(submitted).toHaveLength(1);
  expect(submitted[0].args).toMatchObject({path:'src/changed.txt',testCommand:'cargo test --locked --offline',
    input:{orchestrationId:'team',objective:'Create one file',workerBotId:'worker',maxWorkerAttempts:1,continueAfterCoordinator:true}});
  await host.locator('[data-sa-select="other"]').click();
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await setup();
  await expect(path).toHaveValue('');
  await expect(command).toHaveValue('');
  expect(await writes()).toHaveLength(1);
});

test('uncertain scoped file observation is evidence, not settlement or replay authority', async ({page}) => {
  await page.route('**/__superagent_scoped_observation__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_scoped_observation__');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-scoped-observation';document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {scopedObservationCalls:string[]}).scopedObservationCalls=calls;
    const ticket={id:'ticket',orchestrationId:'team',objective:'Inspect uncertain file',state:'stopped',revision:3,evidence:null};
    mountSuperagent(host,async command=>{
      calls.push(command);
      if(command==='bots_list') return [{id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{id:'team',name:'Recovery team',coordinatorBotId:'lead',workerBotId:'worker',enabled:false,policyRevision:2}] as never;
      if(command==='superagent_tickets') return [ticket] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {ticket,mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,projectId:'project',expiresAt:1800000000000,revoked:true,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],finalizationGate:'effects_unresolved',unresolvedExternalEffects:1,
        scopedCreation:{path:'src/new.txt',state:'uncertain',sha256:'a'.repeat(64),currentFileObservation:'matching_bytes'}} as never;
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-scoped-observation');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const region=host.getByRole('region',{name:'Scoped file creation'});
  await expect(region).toContainText('uncertain');
  await expect(region).toContainText('Matches reserved content digest.');
  await expect(region).toContainText('does not establish who created the file');
  await expect(host.locator('[data-sa-accept]')).toHaveCount(0);
  expect((await page.evaluate(()=>(window as unknown as {scopedObservationCalls:string[]}).scopedObservationCalls))
    .every(command=>['bots_list','superagent_list','superagent_tickets','superagent_source_thread_links','superagent_snapshot'].includes(command))).toBe(true);
});

test('native-backed attempt inspector shows recorded sessions and run budgets without granting effects', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-native-attempt-test'; document.body.appendChild(host);
    (window as unknown as {saChatTargets: unknown[]}).saChatTargets = [];
    mountSuperagent(host, async command => {
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Team fixture',coordinatorBotId:'router',workerBotId:'worker',
        enabled:true,policyRevision:2
      }] as never;
      if(command==='superagent_tickets') return [{
        id:'ticket',orchestrationId:'team',objective:'Inspect native attempt',
        state:'running',revision:3,evidence:null
      }] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket:{id:'ticket',orchestrationId:'team',objective:'Inspect native attempt',
          state:'running',revision:3,evidence:null},
        mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,
          projectId:'project',expiresAt:1800000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},
        assignments:[{id:'attempt-one',botId:'worker',sessionId:'session-one',
          state:'running',attempt:1,createdAt:1794400000000,updatedAt:1794400000200}],
        attemptInsights:[{assignmentId:'attempt-one',currentAssignment:true,
          hasResult:false,mandateRevoked:false,runBudgetExpired:false,
          remainingRunBudgetMs:240000}],
        nativeCommandObservations:[
          {assignmentId:'attempt-one',sessionId:'session-one',toolId:'run:one',
            status:'failed',outcome:{kind:'exitCode',code:7}},
          {assignmentId:'attempt-one',sessionId:'session-one',toolId:'run:two',
            status:'completed',outcome:{kind:'conflict'}},
          {assignmentId:'attempt-one',sessionId:'other-session',toolId:'foreign',
            status:'completed',outcome:{kind:'exitCode',code:99}}
        ],truncatedNativeCommandObservations:false,
        activity:[]
      } as never;
      throw new Error('Unexpected native command: '+command);
    }, async route => {
      (window as unknown as {saChatTargets: unknown[]}).saChatTargets.push(route);
    });
  });
  const host=page.locator('#sa-native-attempt-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  await host.getByRole('button',{name:'Inspect attempt 1'}).click();
  const inspector=host.getByRole('region',{name:'Native assignment inspector'});
  await expect(inspector).toContainText('session-one');
  await expect(inspector).toContainText('240 seconds remain');
  await expect(inspector).toContainText('Recorded (not a tool grant)');
  await expect(inspector).toContainText('Not recorded');
  const commandResults=inspector.getByRole('region',{name:'Native command observations'});
  await expect(commandResults).toContainText('Exit code 7');
  await expect(commandResults).toContainText('Conflicting terminal codes');
  await expect(commandResults).not.toContainText('Exit code 99');
  await expect(commandResults).toContainText('not proof of a test pass');
  await expect(host.locator('[data-sa-accept]')).toHaveCount(0);
  await inspector.getByRole('button',{name:'Open native chat'}).click();
  expect(await page.evaluate(() =>
    (window as unknown as {saChatTargets: unknown[]}).saChatTargets)).toEqual([
    {teamId:'team',ticketId:'ticket',assignmentId:'attempt-one',botId:'worker',sessionId:'session-one'}
  ]);
  await expect(host).toHaveAttribute('aria-busy','false');
  // Forged data attributes must not navigate to an unverified attempt.
  await page.evaluate(() => {
    const host = document.querySelector('#sa-native-attempt-test')!;
    const forged = document.createElement('button');
    forged.dataset.saOpenAssignmentChat = 'other-ticket-attempt';
    host.append(forged); forged.click(); forged.remove();
  });
  expect(await page.evaluate(() =>
    (window as unknown as {saChatTargets: unknown[]}).saChatTargets)).toHaveLength(1);
  await inspector.getByRole('button',{name:'Close attempt'}).click();
  await expect(inspector).toHaveCount(0);
});


test('native Task timeline orders durable audit and assignment records and opens the exact chat', async ({page}) => {
  // This test mounts its own native IPC fixture; avoid booting an unrelated
  // preview application and competing with its background work.
  await page.route('**/__superagent_timeline_fixture__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_timeline_fixture__');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-task-timeline-test';
    document.body.appendChild(host);
    const commands: string[] = [];
    const routes: unknown[] = [];
    let invalidReceipt = false;
    (window as unknown as {invalidateTaskTimeline:()=>void}).invalidateTaskTimeline =
      () => { invalidReceipt = true; };
    (window as unknown as {
      taskTimelineEvidence: () => {commands:string[];routes:unknown[]};
    }).taskTimelineEvidence = () => ({commands, routes});
    mountSuperagent(host, async (command, args) => {
      commands.push(command);
      if (command === 'superagent_demand_usage') {
        const scope = args as {orchestrationId:string;ticketId:string;assignmentId:string};
        if (scope.orchestrationId !== 'team' || scope.ticketId !== 'ticket') throw Error('Invalid scope');
        return {orchestrationId:'team',ticketId:'ticket',ticketRevision:4,
          assignmentId:scope.assignmentId,assignmentCount:1,
          observedAssignmentCount:scope.assignmentId==='attempt-2'?1:0,
          usage:scope.assignmentId==='attempt-2'?{input:17,output:3,cacheRead:0,cacheWrite:0}:null} as never;
      }
      if (command === 'bots_list') return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if (command === 'superagent_list') return [{
        id:'team',name:'Timeline Team',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:true,policyRevision:1,
      }] as never;
      if (command === 'superagent_tickets') return [{
        id:'ticket',orchestrationId:'team',objective:'Verify actual attempts',
        state:'running',revision:4,evidence:null,
      }] as never;
      if (command === 'superagent_source_thread_links') return [] as never;
      if (command === 'superagent_snapshot') return {
        ticket:{id:'ticket',orchestrationId:'team',objective:'Verify actual attempts',
          state:'running',revision:4,evidence:null},
        mandate:{actor:'operator',authorizationId:'user-issued',policyRevision:1,
          projectId:'project',expiresAt:1900000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},
        assignments:[
          {id:'attempt-1',botId:'worker',sessionId:'session-one',
            state:'failed',attempt:1,createdAt:1800000000100,updatedAt:1800000000400},
          {id:'attempt-2',botId:'worker',sessionId:'session-two',
            state:'running',attempt:2,createdAt:1800000000500,updatedAt:1800000000900},
        ],
        activity:[
          {id:12,kind:'admitted',detail:'Operator admitted a read-only task',at:1800000000300},
          {id:13,kind:'callback_rejected',detail:'Stale callback denied',at:1800000000750},
        ],
        timeline:[
          {at:1800000000100,key:'assignment-start:attempt-1',
            label:'Assignment 1 recorded',detail:'Bot worker · Session session-one',
            assignmentId:invalidReceipt ? 'attempt-2' : 'attempt-1'},
          {at:1800000000300,key:'audit:12',
            label:'admitted',detail:'Operator admitted a read-only task',assignmentId:null},
          {at:1800000000400,key:'assignment-update:attempt-1',
            label:'Native assignment state: failed',detail:'Attempt 1 · Bot worker',assignmentId:null},
          {at:1800000000500,key:'assignment-start:attempt-2',
            label:'Assignment 2 recorded',detail:'Bot worker · Session session-two',assignmentId:'attempt-2'},
          {at:1800000000750,key:'audit:13',
            label:'callback_rejected',detail:'Stale callback denied',assignmentId:null},
          {at:1800000000900,key:'assignment-update:attempt-2',
            label:'Native assignment state: running',detail:'Attempt 2 · Bot worker',assignmentId:null},
        ],
      } as never;
      throw Error('Unexpected command: ' + command);
    }, async route => { routes.push(route); });
  });
  const host = page.locator('#sa-task-timeline-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const timeline = host.getByRole('region',{name:'Task timeline'});
  const rows = timeline.locator('ol > li');
  await expect(rows).toHaveCount(6);
  const texts = await rows.allTextContents();
  expect(texts[0]).toContain('Assignment 1 recorded');
  expect(texts[1]).toContain('admitted');
  expect(texts[2]).toContain('Native assignment state: failed');
  expect(texts[3]).toContain('Assignment 2 recorded');
  expect(texts[4]).toContain('callback_rejected');
  expect(texts[5]).toContain('Native assignment state: running');
  await expect(timeline).toContainText('no provider text proves a file change, test pass or Council verdict');
  await timeline.getByRole('button',{name:'Inspect timeline attempt 2'}).click();
  const inspector = host.getByRole('region',{name:'Native assignment inspector'});
  await expect(inspector).toContainText('session-two');
  await inspector.getByRole('button',{name:'Load attempt usage'}).click();
  await expect(inspector).toContainText('17 input');
  await expect(inspector).toContainText('Cost unknown');
  await timeline.getByRole('button',{name:'Inspect timeline attempt 1'}).click();
  await expect(inspector).not.toContainText('17 input');
  await inspector.getByRole('button',{name:'Load attempt usage'}).click();
  await expect(inspector).toContainText('Token usage unknown');
  await timeline.getByRole('button',{name:'Inspect timeline attempt 2'}).click();
  await inspector.getByRole('button',{name:'Open native chat'}).click();
  const evidence = await page.evaluate(() =>
    (window as unknown as {
      taskTimelineEvidence: () => {commands:string[];routes:unknown[]};
    }).taskTimelineEvidence());
  expect(evidence.routes).toEqual([{
    teamId:'team',ticketId:'ticket',assignmentId:'attempt-2',
    botId:'worker',sessionId:'session-two',
  }]);
  expect(evidence.commands.some(command =>
    /submit|dispatch|approve|grant|stop|enable|reserve/.test(command))).toBe(false);
  // A second valid Assignment ID must not be accepted as the navigation
  // target of the first Assignment's timeline receipt.
  await page.evaluate(() =>
    (window as unknown as {invalidateTaskTimeline:()=>void}).invalidateTaskTimeline());
  await host.getByRole('button',{name:'View evidence'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  await expect(timeline).toContainText('Native Task timeline unavailable or inconsistent');
  await expect(timeline.getByRole('button',{name:/Inspect timeline attempt/})).toHaveCount(0);
});

test('native operator WorkItem cancellation is confirmed, revision-bound and non-dispatching', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-work-item-cancel-test';document.body.appendChild(host);
    const commands:string[]=[];
    const cancelCalls:Array<Record<string,unknown>>=[];
    let revision=3;
    let state:'planned'|'cancelled'='planned';
    let cancelledAt:number|null=null;
    (window as unknown as {workItemCancelEvidence:()=>unknown}).workItemCancelEvidence =
      ()=>({commands,cancelCalls,revision,state});
    const planned=()=>({
      id:'item-one',ticketId:'ticket',requestKey:'plan-one',parentId:null,
      summary:'Retain the immutable plan',state,createdAt:1800000000100,cancelledAt,
    });
    const ticket=()=>({
      id:'ticket',orchestrationId:'team',objective:'Inspect an operator plan',
      state:'blocked',revision,evidence:null,
    });
    mountSuperagent(host,async (command,args) => {
      commands.push(command);
      if(command==='bots_list') return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Operator Plan Team',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:true,policyRevision:1,
      }] as never;
      if(command==='superagent_tickets') return [ticket()] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket:ticket(),
        mandate:{actor:'local-user',authorizationId:'native-user-issued',
          policyRevision:1,projectId:'project',expiresAt:1900000000000,
          revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],
        workItems:[planned()],truncatedWorkItems:false,
        timeline:[
          {at:1800000000100,key:'work-item:item-one',
            label:'Operator-planned WorkItem',detail:'Retain the immutable plan',
            assignmentId:null},
          ...(cancelledAt ? [{at:cancelledAt,key:'work-item:~cancel:item-one',
            label:'Operator-cancelled WorkItem',detail:'Retain the immutable plan',
            assignmentId:null}] : []),
        ],
      } as never;
      if(command==='superagent_cancel_work_item') {
        const request=args as Record<string,unknown>;
        cancelCalls.push(request);
        if(request.ticketId!=='ticket' || request.itemId!=='item-one' ||
            request.expectedRevision!==revision || typeof request.requestKey!=='string') {
          throw Error('Invalid revision-bound native cancellation');
        }
        revision+=1;state='cancelled';cancelledAt=1800000000100;
        return planned() as never;
      }
      throw Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-work-item-cancel-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const plans=host.getByRole('region',{name:'Operator-planned WorkItems'});
  await expect(plans).toContainText('Retain the immutable plan');
  await plans.getByRole('button',{name:'Cancel planned WorkItem'}).click();
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('No Worker will be dispatched');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(plans).toContainText('cancelled');
  await expect(plans).toContainText('Cancelled');
  await expect(host.getByRole('region',{name:'Task timeline'}))
    .toContainText('Operator-cancelled WorkItem');
  await expect(plans.getByRole('button',{name:'Cancel planned WorkItem'})).toHaveCount(0);
  const result=await page.evaluate(() =>
    (window as unknown as {workItemCancelEvidence:()=> {
      commands:string[];cancelCalls:Array<Record<string,unknown>>;
      revision:number;state:string;
    }}).workItemCancelEvidence());
  expect(result.cancelCalls).toHaveLength(1);
  expect(result.cancelCalls[0].expectedRevision).toBe(3);
  expect(result.revision).toBe(4);
  expect(result.state).toBe('cancelled');
  expect(result.commands.some(command =>
    /submit|dispatch|approve|grant|stop|enable|reserve/.test(command))).toBe(false);
});

test('native operator can cancel a complete unexecuted WorkItem branch without dispatch', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-work-item-cancel-test';document.body.appendChild(host);
    const commands:string[]=[];
    const cancelCalls:Array<Record<string,unknown>>=[];
    let revision=3;
    let state:'planned'|'cancelled'='planned';
    let cancelledAt:number|null=null;
    (window as unknown as {workItemCancelEvidence:()=>unknown}).workItemCancelEvidence =
      ()=>({commands,cancelCalls,revision,state});
    const planned=()=>({
      id:'item-one',ticketId:'ticket',requestKey:'plan-one',parentId:null,
      summary:'Retain the immutable plan',state,createdAt:1800000000100,cancelledAt,
    });
    const ticket=()=>({
      id:'ticket',orchestrationId:'team',objective:'Inspect an operator plan',
      state:'blocked',revision,evidence:null,
    });
    mountSuperagent(host,async (command,args) => {
      commands.push(command);
      if(command==='bots_list') return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Operator Plan Team',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:true,policyRevision:1,
      }] as never;
      if(command==='superagent_tickets') return [ticket()] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket:ticket(),
        mandate:{actor:'local-user',authorizationId:'native-user-issued',
          policyRevision:1,projectId:'project',expiresAt:1900000000000,
          revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],
        workItems:[planned(),
          {...planned(),id:'child',requestKey:'plan-child',parentId:'item-one',summary:'Dependent child'},
          {...planned(),id:'independent',requestKey:'plan-independent',summary:'Independent plan',state:'planned',cancelledAt:null},
          {...planned(),id:'join',requestKey:'plan-join',summary:'Dependent join',dependencyIds:['child','independent']},
        ],truncatedWorkItems:false,
        timeline:[
          {at:1800000000100,key:'work-item:item-one',
            label:'Operator-planned WorkItem',detail:'Retain the immutable plan',
            assignmentId:null},
          ...(cancelledAt ? [{at:cancelledAt,key:'work-item:~cancel:item-one',
            label:'Operator-cancelled WorkItem',detail:'Retain the immutable plan',
            assignmentId:null}] : []),
        ],
      } as never;
      if(command==='superagent_cancel_work_item') {
        const request=args as Record<string,unknown>;
        cancelCalls.push(request);
        if(request.ticketId!=='ticket' || request.itemId!=='item-one' ||
            request.expectedRevision!==revision || request.includeDependents!==true || typeof request.requestKey!=='string') {
          throw Error('Invalid revision-bound native cancellation');
        }
        revision+=3;state='cancelled';cancelledAt=1800000000100;
        return planned() as never;
      }
      throw Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-work-item-cancel-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const plans=host.getByRole('region',{name:'Operator-planned WorkItems'});
  await expect(plans).toContainText('Retain the immutable plan');
  await plans.getByRole('listitem').filter({hasText:'Retain the immutable plan'}).getByRole('button',{name:'Cancel WorkItem and dependents'}).click();
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('No Worker will be dispatched');
  const confirmation=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
  await expect(confirmation).toContainText('Dependent child');
  await expect(confirmation).toContainText('Dependent join');
  await expect(confirmation).not.toContainText('Independent plan');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(plans).toContainText('cancelled');
  await expect(plans).toContainText('Cancelled');
  await expect(host.getByRole('region',{name:'Task timeline'}))
    .toContainText('Operator-cancelled WorkItem');
  await expect(plans.getByRole('listitem').filter({hasText:'Dependent child'})).toContainText('cancelled');
  await expect(plans.getByRole('listitem').filter({hasText:'Dependent join'})).toContainText('cancelled');
  await expect(plans.getByRole('listitem').filter({hasText:'Independent plan'})).toContainText('planned');
  await expect(plans.getByRole('button',{name:'Cancel planned WorkItem',exact:true})).toHaveCount(1);
  const result=await page.evaluate(() =>
    (window as unknown as {workItemCancelEvidence:()=> {
      commands:string[];cancelCalls:Array<Record<string,unknown>>;
      revision:number;state:string;
    }}).workItemCancelEvidence());
  expect(result.cancelCalls).toHaveLength(1);
  expect(result.cancelCalls[0].expectedRevision).toBe(3);
  expect(result.cancelCalls[0].includeDependents).toBe(true);
  expect(result.revision).toBe(6);
  expect(result.state).toBe('cancelled');
  expect(result.commands.some(command =>
    /submit|dispatch|approve|grant|stop|enable|reserve/.test(command))).toBe(false);
});

test('pending native Coordinator keeps WorkItem planning unavailable', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-pending-coordinator-plan-test';document.body.appendChild(host);
    const ticket={id:'ticket',orchestrationId:'team',objective:'Wait for Coordinator',
      state:'blocked',revision:3,evidence:null};
    const calls:string[]=[];
    (window as unknown as {pendingCoordinatorCalls:string[]}).pendingCoordinatorCalls=calls;
    mountSuperagent(host,async command => {
      calls.push(command);
      if(command==='bots_list') return [{id:'lead',name:'Lead',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{id:'team',name:'Plan Team',coordinatorBotId:'lead',
        workerBotId:'worker',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets') return [ticket] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {ticket,
        mandate:{actor:'local-user',authorizationId:'native-user-issued',policyRevision:1,
          projectId:'project',expiresAt:1900000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],workItems:[],truncatedWorkItems:false,
        initialCoordinatorPending:true,coordinatorPlanReviewRequired:false} as never;
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-pending-coordinator-plan-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const plans=host.getByRole('region',{name:'Operator-planned WorkItems'});
  await expect(plans).toContainText('Wait for successful native Coordinator evidence');
  await expect(plans.getByLabel('New planned work item')).toHaveCount(0);
  await expect(plans.getByLabel('Reviewed dependency plan (JSON)')).toHaveCount(0);
  await expect(plans.getByRole('button',{name:'Authorize sequential plan dispatch'})).toHaveCount(0);
  expect(await page.evaluate(()=>(window as unknown as {pendingCoordinatorCalls:string[]})
    .pendingCoordinatorCalls.filter(command=>command.includes('plan_work_item')))).toEqual([]);
});

for (const exactProposal of [false,true]) for (const continueOnFailure of [false,true]) test(`initial plan and dispatch require explicit confirmation and one native command (exact proposal: ${exactProposal}, failure continuation: ${continueOnFailure})`, async ({page}) => {
  test.setTimeout(40_000);
  await page.goto('/?bots=sample');
  const valid=JSON.stringify([{requestKey:'root',summary:'Inspect checkout',
    workerBotId:'worker',routingReason:'Backend specialist'},
    {requestKey:'child',summary:'Verify results',parentRequestKey:'root',
      workerBotId:'worker',routingReason:'Verify backend evidence'}]);
  await page.evaluate(async ({exactProposal,valid}) => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-combined-plan-test';document.body.appendChild(host);
    let revision=3;
    let items:Array<Record<string,unknown>>=[];
    let dispatch:Record<string,unknown>|null=null;
    const calls:Array<Record<string,unknown>>=[];
    const ticket=()=>({id:'ticket',orchestrationId:'team',objective:'Review dependency plan',
      state:'queued',revision,evidence:null});
    (window as unknown as {combinedPlanEvidence:()=>unknown}).combinedPlanEvidence=()=>({calls,revision,items,dispatch});
    mountSuperagent(host,async (command,args) => {
      if(command==='bots_list') return [{id:'lead',name:'Lead',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{id:'team',name:'Plan Team',coordinatorBotId:'lead',
        workerBotId:'worker',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets') return [ticket()] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {ticket:ticket(),
        mandate:{actor:'local-user',authorizationId:'native-user-issued',policyRevision:1,
          projectId:'project',expiresAt:1900000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],workItems:items,truncatedWorkItems:false,pendingDispatch:dispatch,
        coordinatorPlanReviewRequired:items.length===0,
        coordinatorPlanProposal:items.length===0 ? {
          assignmentId:'native-coordinator-attempt',ticketRevision:revision,
          planJson:exactProposal ? valid : valid.replace('Inspect checkout','Original proposal'),
          proposalSha256:'a'.repeat(64),
        } : undefined} as never;
      if(command==='superagent_plan_and_dispatch' || command==='superagent_accept_coordinator_plan') {
        const request=args as Record<string,unknown>;
        calls.push(request);
        if(request.ticketId!=='ticket' || request.expectedRevision!==revision)
          throw Error('Stale native plan revision');
        const proposal=request.proposal as Record<string,unknown> | undefined;
        if (exactProposal && (command!=='superagent_accept_coordinator_plan' ||
            proposal?.assignmentId!=='native-coordinator-attempt' ||
            proposal?.proposalSha256!=='a'.repeat(64) ||
            Object.keys(proposal ?? {}).length!==2 || 'planJson' in request ||
            'assignmentId' in request || 'proposalSha256' in request))
          throw Error('Expected exact native proposal identity, not client-supplied JSON');
        if (!exactProposal && command!=='superagent_plan_and_dispatch')
          throw Error('Edited plan requires the separate reviewed-plan operation');
        const input=JSON.parse(exactProposal ? valid : String(request.planJson)) as Array<{requestKey:string;summary:string;parentRequestKey?:string;workerBotId?:string;routingReason?:string}>;
        items=input.map(item=>({id:'item-'+item.requestKey,ticketId:'ticket',
          requestKey:item.requestKey,summary:item.summary,parentId:item.parentRequestKey?'item-'+item.parentRequestKey:null,
          dependencyIds:[],workerBotId:item.workerBotId ?? null,routingReason:item.routingReason ?? null,
          state:'planned',createdAt:1800000000100,cancelledAt:null,assignmentId:null}));
        revision+=items.length;
        dispatch={id:'request',ticketId:'ticket',requestKey:'plan-create.'+request.requestKey,
          expectedRevision:revision,state:'pending',kind:'retry'};
        return {items,dispatchRequest:dispatch,continueOnFailure:request.continueOnFailure} as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  },{exactProposal,valid});
  const host=page.locator('#sa-combined-plan-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const plans=host.getByRole('region',{name:'Operator-planned WorkItems'});
  await plans.getByLabel('Reviewed dependency plan (JSON)').fill(valid);
  await plans.getByRole('button',{name:continueOnFailure ? 'Save plan and continue independent work after failure' : 'Save and authorize read-only dispatch',exact:true}).click();
  await expect(host).toContainText('Each result still requires human acceptance');
  await expect(host).toContainText(continueOnFailure ? 'failed items are not retried' : 'Progression stops on provider failure');
  const before=await page.evaluate(()=>(window as unknown as {combinedPlanEvidence:()=> {calls:unknown[]}}).combinedPlanEvidence());
  expect(before.calls).toHaveLength(0);
  await host.locator('[data-sa-cancel]').click();
  await expect(plans.getByLabel('Reviewed dependency plan (JSON)')).toHaveValue(valid);
  await plans.getByRole('button',{name:continueOnFailure ? 'Save plan and continue independent work after failure' : 'Save and authorize read-only dispatch',exact:true}).click();
  await host.locator('[data-sa-confirm]').click();
  await expect(host).toContainText('Reviewed read-only plan saved and dispatch authorization recorded');
  await expect(plans).toContainText('Pending dispatch · Not admitted');
  await expect(plans.getByRole('button',{name:continueOnFailure ? 'Save plan and continue independent work after failure' : 'Save and authorize read-only dispatch',exact:true})).toHaveCount(0);
  const result=await page.evaluate(()=>(window as unknown as {combinedPlanEvidence:()=> {
    calls:Array<Record<string,unknown>>;revision:number;
  }}).combinedPlanEvidence());
  expect(result.calls).toHaveLength(1);
  expect(result.calls[0].expectedRevision).toBe(3);
  if(exactProposal) {
    expect(result.calls[0].proposal).toEqual({
      assignmentId:'native-coordinator-attempt',proposalSha256:'a'.repeat(64),
    });
    expect(result.calls[0]).not.toHaveProperty('assignmentId');
    expect(result.calls[0]).not.toHaveProperty('proposalSha256');
    expect(result.calls[0]).not.toHaveProperty('planJson');
  } else expect(result.calls[0].planJson).toBe(valid);
  expect(result.calls[0].continueOnFailure).toBe(continueOnFailure);
  expect(result.revision).toBe(5);
});

test('reviewed dependency plan sends one revision-bound native batch', async ({page}) => {
  // The full invalid/save/extend journey reached the 20s total test deadline
  // on CI while the extension textarea was already resolved. Preserve all
  // assertions and locator bounds; allow the same budget as adjacent journeys.
  test.setTimeout(40_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-plan-batch-test';document.body.appendChild(host);
    let revision=3;
    let items:Array<Record<string,unknown>>=[];
    const calls:Array<Record<string,unknown>>=[];
    const ticket=()=>({id:'ticket',orchestrationId:'team',objective:'Review dependency plan',
      state:'blocked',revision,evidence:null});
    (window as unknown as {batchPlanEvidence:()=>unknown}).batchPlanEvidence=()=>({calls,revision,items});
    mountSuperagent(host,async (command,args) => {
      if(command==='bots_list') return [{id:'lead',name:'Lead',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{id:'team',name:'Plan Team',coordinatorBotId:'lead',
        workerBotId:'worker',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets') return [ticket()] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {ticket:ticket(),
        mandate:{actor:'local-user',authorizationId:'native-user-issued',policyRevision:1,
          projectId:'project',expiresAt:1900000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],workItems:items,truncatedWorkItems:false,
        admittedProfile:{policyRevision:1,capturedAt:1800000000000,
          members:['lead','worker','peer'].map((botId,position)=>({
            botId,position:position===0?0:position-1,role:position===0?'coordinator':'worker',
            projectId:'project',provider:'codex',model:'default',mode:'plan',reasoningEffort:'',
            assignedSkillIds:[],
          }))},
        coordinatorPlanReviewRequired:items.length===0} as never;
      if(command==='superagent_plan_work_items') {
        const request=args as Record<string,unknown>;
        calls.push(request);
        if(request.ticketId!=='ticket' || request.expectedRevision!==revision)
          throw Error('Stale native plan revision');
        const input=JSON.parse(String(request.planJson)) as Array<{requestKey:string;summary:string;parentRequestKey?:string;dependencyRequestKeys?:string[];workerBotId?:string;routingReason?:string}>;
        if(input.some((item,index)=>[...(item.parentRequestKey?[item.parentRequestKey]:[]),...(item.dependencyRequestKeys??[])].some(key=>
          !input.slice(0,index).some(parent=>parent.requestKey===key) &&
          !items.some(parent=>parent.requestKey===key))))
          throw Error('WorkItem parent key must precede its child or identify an existing WorkItem in this Demand.');
        const added=input.map(item=>({id:'item-'+item.requestKey,ticketId:'ticket',
          requestKey:item.requestKey,summary:item.summary,parentId:item.parentRequestKey?'item-'+item.parentRequestKey:null,
          dependencyIds:(item.dependencyRequestKeys??[]).map(key=>'item-'+key),
          workerBotId:item.workerBotId ?? null,routingReason:item.routingReason ?? null,
          state:'planned',createdAt:1800000000100,cancelledAt:null,assignmentId:null}));
        items.push(...added);
        revision+=added.length;
        return added as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-plan-batch-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const plans=host.getByRole('region',{name:'Operator-planned WorkItems'});
  const input=plans.getByLabel('Reviewed dependency plan (JSON)');
  await expect(plans).toContainText('Worker dispatch requires a reviewed dependency plan.');
  await expect(host.getByRole('button',{name:'Retry manually'})).toBeDisabled();
  await expect(plans.getByLabel('New planned work item')).toHaveCount(0);
  const unrouted=JSON.stringify([{requestKey:'root',summary:'Inspect checkout',
    workerBotId:'worker',routingReason:'Backend specialist'},
    {requestKey:'child',summary:'Verify results',parentRequestKey:'root'}]);
  await input.fill(unrouted);
  await plans.getByRole('button',{name:'Save dependency plan without dispatch'}).click();
  await expect(host).toContainText('Review each Coordinator WorkItem with an explicit Worker ID');
  await expect(input).toHaveValue(unrouted);
  const invalid=JSON.stringify([{requestKey:'root',summary:'Inspect checkout',
    workerBotId:'worker',routingReason:'Backend specialist'},
    {requestKey:'child',summary:'Verify results',parentRequestKey:'foreign',
      workerBotId:'worker',routingReason:'Verify backend evidence'}]);
  await input.fill(invalid);
  await plans.getByRole('button',{name:'Save dependency plan without dispatch'}).click();
  await expect(host).toContainText('WorkItem parent key must precede its child');
  await expect(input).toHaveValue(invalid);
  const valid=JSON.stringify([{requestKey:'root',summary:'Inspect checkout',
    workerBotId:'worker',routingReason:'Backend specialist'},
    {requestKey:'child',summary:'Verify results',parentRequestKey:'root',
      workerBotId:'worker',routingReason:'Verify backend evidence'}]);
  await input.fill(valid);
  await plans.getByRole('button',{name:'Save dependency plan without dispatch'}).click();
  await expect(plans).toContainText('Inspect checkout');
  await expect(plans).toContainText('Verify results');
  await expect(plans).toContainText('Reviewed route worker: Backend specialist');
  await expect(plans.getByRole('status')).toHaveCount(0);
  await expect(host.getByRole('button',{name:'Retry manually'})).toBeEnabled();
  const result=await page.evaluate(()=>(window as unknown as {batchPlanEvidence:()=> {
    calls:Array<Record<string,unknown>>;revision:number;items:Array<Record<string,unknown>>;
  }}).batchPlanEvidence());
  expect(result.calls).toHaveLength(2);
  expect(result.calls.map(call=>call.expectedRevision)).toEqual([3,3]);
  expect(result.calls[1].planJson).toBe(valid);
  expect(result.items[1].parentId).toBe(result.items[0].id);
  expect(result.items[0].workerBotId).toBe('worker');
  expect(result.items[0].routingReason).toBe('Backend specialist');
  expect(result.items[1].workerBotId).toBe('worker');
  expect(result.items[1].routingReason).toBe('Verify backend evidence');
  expect(result.revision).toBe(5);
  await expect(plans).toContainText('Plan key child');
  await expect(plans.getByLabel('New planned work item')).toHaveCount(0);
  const implicitExtension=JSON.stringify([{requestKey:'unrouted',summary:'Inspect unrouted follow-up'}]);
  await input.fill(implicitExtension);
  await plans.getByRole('button',{name:'Save dependency plan without dispatch'}).click();
  await expect(host).toContainText('Multi-worker plans require an explicit Worker ID');
  await expect(input).toHaveValue(implicitExtension);
  const afterDenied=await page.evaluate(()=>(window as unknown as {batchPlanEvidence:()=> {
    calls:unknown[];revision:number;
  }}).batchPlanEvidence());
  expect(afterDenied.calls).toHaveLength(2);
  expect(afterDenied.revision).toBe(5);
  const extension=JSON.stringify([{requestKey:'followup',summary:'Inspect follow-up',
    parentRequestKey:'child',dependencyRequestKeys:['root'],workerBotId:'worker',routingReason:'Follow-up evidence'}]);
  await input.fill(extension);
  await plans.getByRole('button',{name:'Save dependency plan without dispatch'}).click();
  await expect(plans).toContainText('Inspect follow-up');
  await expect(plans).toContainText('Additional dependencies item-root');
  const extended=await page.evaluate(()=>(window as unknown as {batchPlanEvidence:()=> {
    calls:Array<Record<string,unknown>>;revision:number;items:Array<Record<string,unknown>>;
  }}).batchPlanEvidence());
  expect(extended.calls).toHaveLength(3);
  expect(extended.calls[2].expectedRevision).toBe(5);
  expect(extended.calls[2].planJson).toBe(extension);
  expect(extended.items[2].parentId).toBe(extended.items[1].id);
  expect(extended.items[2].dependencyIds).toEqual([extended.items[0].id]);
  expect(extended.revision).toBe(6);
});

for (const loseAcknowledgement of [false, true]) {
test(loseAcknowledgement
  ? 'native pending-effect quarantine with a lost acknowledgement requires fresh inspection'
  : 'native effect receipt inspection is lazy, task-scoped and cannot dispatch', async ({page}) => {
  // This complete inspect/cancel/confirm/reinspect journey exceeded the
  // default 20s on CI. Retain every assertion and bounded locator wait.
  test.setTimeout(40_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async (loseAcknowledgement) => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-effect-inspector-test'; document.body.appendChild(host);
    const seen:string[] = [];
    let quarantined = false;
    let repeatBoundary = !loseAcknowledgement;
    let omitInitialTerminal = !loseAcknowledgement;
    let quarantineArgs: unknown = null;
    mountSuperagent(host, async (command,args) => {
      seen.push(command);
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Recovery Team',coordinatorBotId:'router',
        workerBotId:'worker',enabled:true,policyRevision:2
      }] as never;
      if(command==='superagent_tickets') return [{
        id:'ticket',orchestrationId:'team',objective:'Inspect reconciliation',
        state:'interrupted',revision:7,evidence:null
      }] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket:{id:'ticket',orchestrationId:'team',objective:'Inspect reconciliation',
          state:'interrupted',revision:7,evidence:null},
        mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,
          projectId:'project',expiresAt:1800000000000,revoked:true,
          allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[]
      } as never;
      if(command==='superagent_effect_receipts_page') {
        const query = args as {ticketId:string; unresolvedOnly:boolean; beforeCreatedAt?:number; beforeKey?:string};
        if (query.ticketId !== 'ticket') throw Error('Wrong Ticket');
        const recent = {effectKey:'github:comment:43',payloadSha256:'a'.repeat(64),
          state:quarantined?'uncertain':'pending',createdAt:1794400000200,updatedAt:1794400000300};
        const older = {effectKey:'github:issue:42',payloadSha256:'f'.repeat(64),
          state:'uncertain',createdAt:1794400000000,updatedAt:1794400000100};
        if (query.beforeKey && (query.beforeKey !== recent.effectKey ||
            query.beforeCreatedAt !== recent.createdAt || !query.unresolvedOnly)) throw Error('Wrong native cursor');
        const repeatedBoundary = Boolean(query.beforeKey && repeatBoundary);
        if (repeatedBoundary) repeatBoundary = false;
        const omitted = Boolean(query.unresolvedOnly && !query.beforeKey && omitInitialTerminal);
        if (omitted) omitInitialTerminal = false;
        return {ticketId:'ticket',ticketRevision:7,
          receipts:omitted ? [] : query.unresolvedOnly ? (query.beforeKey ? (repeatedBoundary ? [recent] : [older]) : [recent]) : [recent,older],
          nextCursor:query.unresolvedOnly && !query.beforeKey && !omitted ?
            {createdAt:recent.createdAt,effectKey:recent.effectKey} : null,
          filter:query.unresolvedOnly?'unresolved':'all',totalUnresolved:2,
          pendingTotal:quarantined?0:1,uncertainTotal:quarantined?2:1,
          potentiallyLiveUnresolvedTickets:1,requiresLiveHostVerification:true,
          observationalOnly:true,requiresIndependentRemoteReconciliation:true,replayed:false} as never;
      }
      if(command==='superagent_quarantine_pending_effect') {
        quarantineArgs=args; quarantined=true;
        if (loseAcknowledgement) throw Error('IPC disconnected after commit');
        return {ticketId:'ticket',ticketRevision:7,effectKey:'github:comment:43',
          payloadSha256:'a'.repeat(64),state:'uncertain',changed:true,
          remoteResultVerified:false,providerDispatchedByCommand:false,
          providerStoppedByCommand:false,externalEffectReplayAllowed:false,
          requiresIndependentRemoteReconciliation:true,requiresLiveHostVerification:true} as never;
      }
      throw Error('Unexpected native command: '+command);
    });
    (window as unknown as {saEffectCalls:()=>string[]}).saEffectCalls=()=>seen;
    (window as unknown as {saQuarantineArgs:()=>unknown}).saQuarantineArgs=()=>quarantineArgs;
  }, loseAcknowledgement);
  const host=page.locator('#sa-effect-inspector-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const region=host.getByRole('region',{name:'Native effect receipts'});
  await expect(region).toContainText('Receipts not loaded.');
  await region.getByRole('button',{name:'Inspect receipts'}).click();
  await expect(region).toContainText('github:issue:42');
  await expect(region).toContainText('uncertain');
  await expect(region).toContainText('independent provider reconciliation');
  await expect(host.locator('[data-sa-accept]')).toHaveCount(0);
  const seen=await page.evaluate(() =>
    (window as unknown as {saEffectCalls:()=>string[]}).saEffectCalls());
  expect(seen.filter(value=>value==='superagent_effect_receipts_page')).toHaveLength(1);
  expect(seen.some(value=>/submit|dispatch|accept|reserve|acknowledge|quarantine/.test(value))).toBe(false);
  const quarantine=region.getByRole('button',{name:'Quarantine pending effect github:comment:43'});
  await expect(region.getByRole('button',{name:'Quarantine pending effect github:issue:42'})).toHaveCount(0);
  await quarantine.click();
  await expect(host).toContainText('does not stop a provider');
  await host.getByRole('button',{name:'Cancel',exact:true}).click();
  expect(await page.evaluate(() =>
    (window as unknown as {saQuarantineArgs:()=>unknown}).saQuarantineArgs())).toBeNull();
  await quarantine.click();
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  if (loseAcknowledgement) {
    await expect(host).toContainText('Native quarantine outcome was not acknowledged');
    await expect(region).toContainText('Receipts not loaded.');
    await expect(quarantine).toHaveCount(0);
    const callsBeforeRefresh=await page.evaluate(() =>
      (window as unknown as {saEffectCalls:()=>string[]}).saEffectCalls());
    expect(callsBeforeRefresh.filter(value=>value==='superagent_quarantine_pending_effect')).toHaveLength(1);
    await region.getByRole('button',{name:'Inspect receipts'}).click();
    await expect(region).toContainText('github:comment:43');
    await expect(region.getByRole('listitem').filter({hasText:'github:comment:43'})).toContainText('uncertain');
  } else {
    await expect(host).toContainText('Native receipt quarantined as uncertain.');
  }
  await expect(quarantine).toHaveCount(0);
  expect(await page.evaluate(() =>
    (window as unknown as {saQuarantineArgs:()=>unknown}).saQuarantineArgs())).toEqual({
      ticketId:'ticket',expectedRevision:7,effectKey:'github:comment:43',payloadSha256:'a'.repeat(64),
    });
  await region.getByRole('button',{name:'Inspect unresolved receipts'}).click();
  if (!loseAcknowledgement) {
    // The first page claims two unresolved effects but omits both and ends pagination.
    await expect(host).toContainText('Native effect receipt page coverage is inconsistent');
    await expect(region).toContainText('Receipts not loaded.');
    await expect(region).not.toContainText('github:comment:43');
    await expect(region).not.toContainText('github:issue:42');
    await expect(region.locator('[data-sa-quarantine-effect]')).toHaveCount(0);
    const afterOmission=await page.evaluate(() =>
      (window as unknown as {saEffectCalls:()=>string[]}).saEffectCalls());
    expect(afterOmission.filter(value=>value==='superagent_quarantine_pending_effect')).toHaveLength(1);
    await region.getByRole('button',{name:'Inspect unresolved receipts'}).click();
  }
  await expect(region).toContainText('2 unresolved');
  await expect(region).toContainText('github:comment:43');
  await expect(region).not.toContainText('github:issue:42');
  if (!loseAcknowledgement) {
    // A malformed terminal page repeats the cursor row but advertises no next
    // cursor. Discard the page and every receipt action; do not retry a write.
    await region.getByRole('button',{name:'Older receipts'}).click();
    await expect(host).toContainText('Native effect receipt page overlaps or is out of order');
    await expect(region).toContainText('Receipts not loaded.');
    await expect(region).not.toContainText('github:comment:43');
    await expect(region).not.toContainText('github:issue:42');
    await expect(region.locator('[data-sa-quarantine-effect]')).toHaveCount(0);
    const afterInvalid=await page.evaluate(() =>
      (window as unknown as {saEffectCalls:()=>string[]}).saEffectCalls());
    expect(afterInvalid.filter(value=>value==='superagent_quarantine_pending_effect')).toHaveLength(1);
    await region.getByRole('button',{name:'Inspect unresolved receipts'}).click();
    await expect(region).toContainText('github:comment:43');
  }
  await region.getByRole('button',{name:'Older receipts'}).click();
  await expect(region).toContainText('github:issue:42');
  await expect(region).not.toContainText('github:comment:43');
  await expect(region.getByRole('button',{name:'Older receipts'})).toHaveCount(0);
  await expect(region).toContainText('2 unresolved');
  const finalCalls=await page.evaluate(() =>
    (window as unknown as {saEffectCalls:()=>string[]}).saEffectCalls());
  expect(finalCalls.filter(value=>value==='superagent_quarantine_pending_effect')).toHaveLength(1);
  expect(finalCalls.some(value=>/submit|dispatch|accept|reserve|acknowledge/.test(value))).toBe(false);
});
}


for (const rejectRetiredPage of [false, true]) {
  test('native effect receipt refresh retires a held ' + (rejectRetiredPage ? 'failure' : 'success'), async ({page}) => {
    await page.goto('/?bots=sample');
    await page.evaluate(async (rejectRetiredPage) => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div');
      host.id='sa-retired-effect-page-test'; document.body.appendChild(host);
      let revision=7, reads=0, held=false;
      let release:()=>void=()=>{};
      const seen:string[]=[];
      const ticket=()=>({id:'ticket',orchestrationId:'team',objective:'Inspect reconciliation',
        state:'interrupted',revision,evidence:null});
      const ui=mountSuperagent(host, async (command,args)=>{
        seen.push(command);
        if(command==='bots_list') return [
          {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
        ] as never;
        if(command==='superagent_list') return [{id:'team',name:'Recovery Team',coordinatorBotId:'router',
          workerBotId:'worker',enabled:true,policyRevision:2}] as never;
        if(command==='superagent_tickets') return [ticket()] as never;
        if(command==='superagent_source_thread_links') return [] as never;
        if(command==='superagent_snapshot') return {ticket:ticket(),
          mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,projectId:'project',
            expiresAt:1800000000000,revoked:true,allowedTools:[],allowedSideEffects:false},
          assignments:[],activity:[]} as never;
        if(command==='superagent_effect_receipts_page') {
          if(args?.ticketId!=='ticket' || args.unresolvedOnly!==false) throw Error('Unexpected receipt query');
          const capturedRevision=revision;
          if(++reads===2) {
            await new Promise<void>(resolve=>{release=resolve;held=true;});
            if(rejectRetiredPage) throw Error('Retired receipt IPC failure');
          }
          return {ticketId:'ticket',ticketRevision:capturedRevision,
            receipts:[{effectKey:'github:issue:'+capturedRevision,payloadSha256:'a'.repeat(64),
              state:'pending',createdAt:1794400000200,updatedAt:1794400000300}],
            nextCursor:null,filter:'all',totalUnresolved:1,pendingTotal:1,uncertainTotal:0,
            potentiallyLiveUnresolvedTickets:1,requiresLiveHostVerification:true,
            observationalOnly:true,requiresIndependentRemoteReconciliation:true,replayed:false} as never;
        }
        throw Error('Unexpected native command: '+command);
      });
      Object.assign(window,{saRetiredEffectHeld:()=>held,saReleaseRetiredEffect:()=>release(),
        saRefreshRetiredEffect:async()=>{revision=8;await ui.refresh();},saRetiredEffectCalls:()=>seen});
    },rejectRetiredPage);
    type Controls={saRetiredEffectHeld:()=>boolean;saReleaseRetiredEffect:()=>void;
      saRefreshRetiredEffect:()=>Promise<void>;saRetiredEffectCalls:()=>string[]};
    const host=page.locator('#sa-retired-effect-page-test');
    await host.getByRole('button',{name:'Demands / Runs'}).click();
    await host.getByRole('button',{name:'View evidence'}).click();
    const region=host.getByRole('region',{name:'Native effect receipts'});
    await region.getByRole('button',{name:'Inspect receipts'}).click();
    await expect(region).toContainText('github:issue:7');
    await expect(region.getByRole('button',{name:'Quarantine pending effect github:issue:7'})).toBeEnabled();
    await region.getByRole('button',{name:'Inspect receipts'}).click();
    await page.waitForFunction(()=>(window as unknown as Controls).saRetiredEffectHeld());
    await page.evaluate(()=>(window as unknown as Controls).saRefreshRetiredEffect());
    await expect(region).toContainText('Receipts not loaded.');
    await expect(region).not.toContainText('github:issue:7');
    await expect(region.locator('[data-sa-quarantine-effect]')).toHaveCount(0);
    await page.evaluate(()=>(window as unknown as Controls).saReleaseRetiredEffect());
    await expect(host).toHaveAttribute('aria-busy','false');
    await expect(host).not.toContainText('Retired receipt IPC failure');
    await expect(region).toContainText('Receipts not loaded.');
    await region.getByRole('button',{name:'Inspect receipts'}).click();
    await expect(region).toContainText('github:issue:8');
    await expect(region).not.toContainText('github:issue:7');
    await expect(region.getByRole('button',{name:'Quarantine pending effect github:issue:8'})).toBeEnabled();
    const seen=await page.evaluate(()=>(window as unknown as Controls).saRetiredEffectCalls());
    expect(seen.filter(command=>command==='superagent_effect_receipts_page')).toHaveLength(3);
    expect(seen.every(command=>['bots_list','superagent_list','superagent_tickets',
      'superagent_source_thread_links','superagent_snapshot','superagent_effect_receipts_page'].includes(command))).toBe(true);
  });
}

test('native cross-Team review inbox exposes pending states without synthetic Council approval', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-global-review-test'; document.body.appendChild(host);
    const seen:string[]=[];
    const demands=[
      {id:'needs-human',orchestrationId:'team-a',objective:'Evidence needs human',
        state:'waiting_approval',revision:4,updatedAt:1794400000300},
      {id:'awaits-council',orchestrationId:'team-b',objective:'Real Council unavailable',
        state:'waiting_review',revision:8,updatedAt:1794400000200}
    ];
    mountSuperagent(host, async command => {
      seen.push(command);
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return [
        {id:'team-a',name:'Economy',coordinatorBotId:'router',
          workerBotId:'worker',enabled:true,policyRevision:2},
        {id:'team-b',name:'Security',coordinatorBotId:'router',
          workerBotId:'worker',enabled:true,policyRevision:2}
      ] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_review_inbox') return demands as never;
      if(command==='superagent_snapshot') return {
        ticket:{id:'awaits-council',orchestrationId:'team-b',
          objective:'Real Council unavailable',state:'waiting_review',
          revision:8,evidence:null},
        mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,
          projectId:'project',expiresAt:1800000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],council:null
      } as never;
      if(command==='superagent_source_thread_links') return [] as never;
      throw Error('Unexpected native command: '+command);
    });
    (window as unknown as {saReviewCommands:()=>string[]}).saReviewCommands=()=>seen;
  });
  const host=page.locator('#sa-global-review-test');
  await host.getByRole('button',{name:'Review inbox',exact:true}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await expect(inbox).toContainText('Human decision');
  await expect(inbox).toContainText('Awaiting native Council (not approved)');
  await expect(inbox.locator('[data-sa-accept]')).toHaveCount(0);
  await inbox.getByRole('button',{name:'Open demand'}).nth(1).click();
  await expect(host.getByRole('region',{name:'Ticket evidence'}))
    .toContainText('awaits-council');
  await expect(host.getByRole('region',{name:'Selected orchestration'}))
    .toContainText('Security');
  await expect(host.locator('[data-sa-accept]')).toHaveCount(0);
  const commands=await page.evaluate(()=>
    (window as unknown as {saReviewCommands:()=>string[]}).saReviewCommands());
  expect(commands.filter(c=>c==='superagent_review_inbox')).toHaveLength(1);
  expect(commands.some(c=>/submit|dispatch|accept|reserve/.test(c))).toBe(false);
});

test('cross-Team review inbox pages native decisions without implicit approval', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-review-pages';document.body.appendChild(host);
    const at=1794400000000;
    const rows=Array.from({length:204},(_,index)=>{
      const id='review-'+String(204-index).padStart(3,'0');
      return {id,orchestrationId:index%2?'team-a':'team-b',
        objective:'Native decision '+id,
        state:index%2?'waiting_approval':'waiting_review',
        revision:2,updatedAt:at,projectId:'project'};
    });
    const seen:Array<{command:string;beforeId?:unknown;beforeUpdatedAt?:unknown}>=[];
    (window as unknown as {saReviewPageCalls:typeof seen}).saReviewPageCalls=seen;
    mountSuperagent(host,async (command,args)=>{
      seen.push({command,beforeId:args?.beforeId,beforeUpdatedAt:args?.beforeUpdatedAt});
      if(command==='bots_list')return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Economy',coordinatorBotId:'router',
          workerBotId:'worker',enabled:true,policyRevision:1},
        {id:'team-b',name:'Security',coordinatorBotId:'router',
          workerBotId:'worker',enabled:true,policyRevision:1}
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_review_inbox'){
        if(args?.beforeId===undefined)return rows.slice(0,200) as never;
        if(args.beforeId!=='review-005'||args.beforeUpdatedAt!==at||args.limit!==200)
          throw Error('Incorrect native keyset cursor');
        return rows.slice(200) as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-review-pages');
  await host.getByRole('button',{name:'Review inbox',exact:true}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(200);
  await inbox.getByRole('button',{name:'Load older pending decisions'}).click();
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(204);
  await expect(inbox.getByRole('button',{name:'Load older pending decisions'})).toHaveCount(0);
  await expect(inbox).toContainText('204 native pending decisions loaded');
  await expect(inbox).toContainText('Awaiting native Council (not approved)');
  await expect(inbox.locator('[data-sa-accept]')).toHaveCount(0);
  const calls=await page.evaluate(()=>
    (window as unknown as {saReviewPageCalls:Array<{command:string;beforeId?:unknown;beforeUpdatedAt?:unknown}>})
      .saReviewPageCalls);
  expect(calls.filter(item=>item.command==='superagent_review_inbox')).toEqual([
    {command:'superagent_review_inbox',beforeId:undefined,beforeUpdatedAt:undefined},
    {command:'superagent_review_inbox',beforeId:'review-005',beforeUpdatedAt:1794400000000},
  ]);
  expect(calls.some(item=>/submit|dispatch|accept|reserve|grant/.test(item.command))).toBe(false);
});


test('Team review inbox uses native scoped keyset pages and rejects foreign Team receipts', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-team-review-test'; document.body.appendChild(host);
    const rows = Array.from({length:201},(_,i)=>({
      id:'review-'+String(201-i).padStart(3,'0'),orchestrationId:'team-a',
      objective:'Team A pending decision '+i,state:i%2?'waiting_review':'waiting_approval',
      revision:2,updatedAt:1794400200000-i,
    }));
    const calls: Array<{command:string;args?:Record<string,unknown>}> = [];
    let invalid = true;
    (window as unknown as {saReviewTeamTest:{
      calls:typeof calls; setInvalid:(value:boolean)=>void
    }}).saReviewTeamTest = {calls,setInvalid:value=>{invalid=value;}};
    mountSuperagent(host,async <T>(command:string,args?:Record<string,unknown>):Promise<T> => {
      calls.push({command,args});
      if(command==='bots_list')return [
        {id:'router',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as T;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Team A',coordinatorBotId:'router',
          workerBotId:'worker',enabled:false,policyRevision:1},
        {id:'team-b',name:'Team B',coordinatorBotId:'router',
          workerBotId:'worker',enabled:false,policyRevision:1},
      ] as T;
      if(command==='superagent_tickets')return [] as T;
      if(command==='superagent_team_review_inbox'){
        if(args?.orchestrationId!=='team-a'||args?.limit!==200)
          throw Error('Expected native Team review scope');
        if(!args.beforeId)return rows.slice(0,200) as T;
        if(args.beforeId!=='review-002'||args.beforeUpdatedAt!==1794400200000-199)
          throw Error('Invalid review cursor');
        return [{...rows[200],orchestrationId:invalid?'team-b':'team-a'}] as T;
      }
      if(command==='superagent_review_inbox')return [{
        id:'review-b',orchestrationId:'team-b',objective:'Team B pending',
        state:'waiting_review',revision:1,updatedAt:1794400200000,
      }] as T;
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-team-review-test');
  await host.getByRole('button',{name:'Review inbox',exact:true}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await inbox.getByRole('combobox',{name:'Filter review inbox by Team'}).selectOption('team-a');
  await expect(inbox).toContainText('200 native pending decisions loaded.');
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(200);
  await inbox.getByRole('button',{name:'Load older pending decisions'}).click();
  await expect(host.getByRole('alert')).toContainText('out-of-scope');
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(200);
  await page.evaluate(()=>{
    (window as unknown as {saReviewTeamTest:{setInvalid:(value:boolean)=>void}})
      .saReviewTeamTest.setInvalid(false);
  });
  await inbox.getByRole('button',{name:'Load older pending decisions'}).click();
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(201);
  await expect(inbox.getByRole('button',{name:'Load older pending decisions'})).toHaveCount(0);
  await inbox.getByRole('combobox',{name:'Filter review inbox by Team'}).selectOption('');
  await expect(inbox).toContainText('Team B pending');
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(1);
  const calls=await page.evaluate(()=>
    (window as unknown as {saReviewTeamTest:{
      calls:Array<{command:string;args?:Record<string,unknown>}>
    }}).saReviewTeamTest.calls);
  expect(calls.filter(c=>c.command==='superagent_team_review_inbox')).toHaveLength(3);
  expect(calls.filter(c=>c.command==='superagent_review_inbox')).toHaveLength(1);
  expect(calls.some(c=>/accept|submit|dispatch|grant|effect/.test(c.command))).toBe(false);
});


test('global native Review inbox refuses unordered first-page receipts before exposing decisions', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-review-order-test';document.body.appendChild(host);
    const calls:string[]=[];
    let unordered=true;
    (window as unknown as {saReviewOrder:{
      calls:string[];repair:()=>void;
    }}).saReviewOrder={calls,repair:()=>{unordered=false;}};
    const newest={id:'review-new',orchestrationId:'team-a',
      objective:'Newest pending Council review',state:'waiting_review',
      revision:2,updatedAt:1794400200000};
    const older={id:'review-old',orchestrationId:'team-b',
      objective:'Older human decision',state:'waiting_approval',
      revision:2,updatedAt:1794400100000};
    mountSuperagent(host,async command=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Team A',coordinatorBotId:'router',
          workerBotId:'worker',enabled:false,policyRevision:1},
        {id:'team-b',name:'Team B',coordinatorBotId:'router',
          workerBotId:'worker',enabled:false,policyRevision:1}
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_review_inbox')
        return (unordered?[older,newest]:[newest,older]) as never;
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-review-order-test');
  await host.getByRole('button',{name:'Review inbox',exact:true}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await expect(host.getByRole('alert')).toContainText('out-of-scope decisions');
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(0);
  await page.evaluate(()=>(window as unknown as {
    saReviewOrder:{repair:()=>void}
  }).saReviewOrder.repair());
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(2);
  await expect(inbox).toContainText('2 native pending decisions loaded');
  const calls=await page.evaluate(()=>(window as unknown as {
    saReviewOrder:{calls:string[]}
  }).saReviewOrder.calls);
  expect(calls.filter(command=>command==='superagent_review_inbox')).toHaveLength(2);
  expect(calls.some(command=>/submit|dispatch|accept|reject|grant|reserve/.test(command))).toBe(false);
});

test('native Run graph is lazy, revision-bound and read-only', async ({page}) => {
  test.setTimeout(40_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-run-graph-test'; document.body.appendChild(host);
    const seen:string[]=[];
    let graphFault = "";
    (window as unknown as {saGraphFault:(value:string)=>void}).saGraphFault=value=>{graphFault=value;};
    mountSuperagent(host, async command => {
      seen.push(command);
      if(command==='bots_list') return [
        {id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Graph Team',coordinatorBotId:'router',
        workerBotId:'worker',enabled:true,policyRevision:2
      }] as never;
      if(command==='superagent_tickets') return [{
        id:'ticket',orchestrationId:'team',objective:'View actual assignment',
        state:'running',revision:4,evidence:null
      }] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket:{id:'ticket',orchestrationId:'team',objective:'View actual assignment',
          state:'running',revision:4,evidence:null},
        mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,
          projectId:'project',expiresAt:1800000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},
        assignments:[{id:'asgn',botId:'worker',sessionId:'session',attempt:1,
          state:'running',workItemId:'planned-root'}],activity:[],
        workItems:[{id:'planned-root',ticketId:'ticket',requestKey:'root',parentId:null,
          summary:'Inspect component',state:'planned',createdAt:1,cancelledAt:null,assignmentId:'asgn',assignmentState:'running'}]
      } as never;
      if(command==='superagent_graph' && graphFault==='ipc') throw Error('Graph unavailable');
      if(command==='superagent_graph') return {
        ticketId:graphFault==='foreign'?'foreign':'ticket',
        ticketRevision:graphFault==='stale'?3:4,truncatedAttempts:false,
        nodes:[
          {id:'ticket:ticket',kind:'ticket',state:'running',label:'Demand / Ticket',botId:null,attempt:null,active:false},
          {id:'assignment:asgn',kind:'assignment',state:'running',label:'Attempt 1',botId:'worker',attempt:1,active:true},
          {id:'work-item:planned-root',kind:'work_item',state:'planned',label:'Inspect component',botId:null,attempt:null,active:false}
        ],
        edges:[
          {from:'ticket:ticket',to:'assignment:asgn',relation:'owns_attempt'},
          {from:'ticket:ticket',to:'work-item:planned-root',relation:'operator_planned'},
          {from:'work-item:planned-root',to:'assignment:asgn',relation:'native_work_item_attempt'}
        ]
      } as never;
      throw Error('Unexpected command: '+command);
    });
    (window as unknown as {saGraphCalls:()=>string[]}).saGraphCalls=()=>seen;
  });
  const host=page.locator('#sa-run-graph-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const plan=host.getByRole('region',{name:'Operator-planned WorkItems'});
  await expect(plan).toContainText('Inspect component · planned');
  await expect(plan).toContainText('Native attempt asgn · Attempt state: running');
  const graph=host.getByRole('region',{name:'Native run graph'});
  await expect(graph).toContainText('Graph not loaded.');
  await graph.getByRole('button',{name:'Inspect graph',exact:true}).click();
  await expect(graph).toContainText('Ticket owns attempt');
  await expect(graph).toContainText('Active native assignment');
  await expect(graph.getByRole('listitem')).toHaveCount(3);
  await expect(graph).toContainText('WorkItem planned-root');
  await graph.getByRole('button',{name:'Inspect graph attempt 1'}).click();
  const inspector=host.getByRole('region',{name:'Native assignment inspector'});
  await expect(inspector).toContainText('session');
  await expect(inspector).toContainText('Attempt 1');
  await expect(inspector).toContainText('Native WorkItem');
  await expect(inspector).toContainText('planned-root');
  await expect(inspector).toBeFocused();
  await inspector.getByRole('button',{name:'Close attempt'}).click();
  await expect(inspector).toHaveCount(0);
  await expect(host.locator('[data-sa-accept]')).toHaveCount(0);
  const calls=await page.evaluate(()=>
    (window as unknown as {saGraphCalls:()=>string[]}).saGraphCalls());
  expect(calls.filter(c=>c==='superagent_graph')).toHaveLength(1);
  expect(calls.some(c=>/submit|dispatch|accept|reserve/.test(c))).toBe(false);
  for (const fault of ['ipc','foreign','stale']) {
    await page.evaluate(value=>
      (window as unknown as {saGraphFault:(value:string)=>void}).saGraphFault(value),fault);
    await graph.getByRole('button',{name:'Inspect graph',exact:true}).click();
    await expect(graph).toContainText('Graph not loaded.');
    await expect(graph.getByRole('listitem')).toHaveCount(0);
    await expect(graph.getByRole('button',{name:'Inspect graph attempt 1'})).toHaveCount(0);
    await expect(host.locator('[data-sa-accept]')).toHaveCount(0);
    await page.evaluate(()=>(window as unknown as {saGraphFault:(value:string)=>void}).saGraphFault(''));
    await graph.getByRole('button',{name:'Inspect graph',exact:true}).click();
    await expect(graph).toContainText('Ticket owns attempt');
    await expect(graph.getByRole('listitem')).toHaveCount(3);
  }
  const finalCalls=await page.evaluate(()=>
    (window as unknown as {saGraphCalls:()=>string[]}).saGraphCalls());
  expect(finalCalls.filter(c=>c==='superagent_graph')).toHaveLength(7);
  expect(finalCalls.some(c=>/submit|dispatch|accept|reserve|grant/.test(c))).toBe(false);
});


test('Team effective policy view is native-backed and never grants or launches tasks', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-effective-test'; document.body.appendChild(host);
    const seen:string[]=[];
    (window as unknown as {effectiveCalls:()=>string[]}).effectiveCalls=()=>seen;
    const config={id:'team',name:'Effective policy',coordinatorBotId:'lead',
      workerBotId:'worker',enabled:false,policyRevision:3,ticketCount:0};
    mountSuperagent(host,async(command) => {
      seen.push(command);
      if(command==='bots_list') return [
        {id:'lead',name:'Lead',paused:false},
        {id:'worker',name:'Worker',paused:false},
        {id:'second',name:'Second',paused:false}
      ] as never;
      if(command==='superagent_list') return [config] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_roster') return {
        orchestrationId:'team',policyRevision:3,coordinatorBotId:'lead',
        workerBotIds:['worker','second'],reviewerBotIds:[],executionReady:false
      } as never;
      if(command==='superagent_effective_team') return {
        orchestrationId:'team',policyRevision:3,enabled:false,executionReady:false,
        grantsIssued:false,manualAdmissionBlockers:[
          'Team is disabled; explicitly enable it before admitting a Demand.'
        ],members:[
          {role:'coordinator',position:0,botId:'lead',name:'Lead',provider:'codex',
            model:'gpt-main',mode:'plan',reasoningEffort:'medium',projectId:'p',paused:false,skills:[],configurationIssues:[]},
          {role:'worker',position:0,botId:'worker',name:'Worker',provider:'claude',
            model:'sonnet',mode:'plan',reasoningEffort:'high',projectId:'p',paused:false,skills:[
              {id:'quality',libraryStatus:'installed',safetyStatus:'clean',
                harnessEligibility:'not_verified',invocationEvidence:'not_verified'},
              {id:'removed',libraryStatus:'missing',safetyStatus:'unknown',
                harnessEligibility:'not_verified',invocationEvidence:'not_verified'}
            ],configurationIssues:[
              'Assigned Skill removed is missing: install or unassign it in Skills Manager.'
            ]}
        ]
      } as never;
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-effective-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  const view=roles.getByRole('region',{name:'Native effective Team policy'});
  await expect(view).toContainText('Harness claude');
  await expect(view).toContainText('Model sonnet');
  await expect(view).toContainText('Reasoning effort high');
  await expect(view).toContainText('Skill quality · Library installed · Safety clean');
  await expect(view).toContainText('Skill removed · Library missing');
  await expect(view.getByText('Assigned Skill removed is missing: install or unassign it in Skills Manager.')).toBeVisible();
  await expect(view).toContainText('No local configuration issues detected. Harness/tool eligibility unverified.');
  await expect(view).toContainText('Harness eligibility not_verified');
  await expect(view).toContainText('Explicit Worker selection supported (read-only)');
  await expect(view).not.toContainText('Multi-role execution unavailable');
  await expect(view.getByRole('list',{name:'Native manual admission blockers'}))
    .not.toContainText('Multi-role Team');
  await expect(view).toContainText('Native manual admission blocked');
  await expect(view.getByRole('list',{name:'Native manual admission blockers'}))
    .toContainText('Team is disabled; explicitly enable it before admitting a Demand.');
  await expect(view).toContainText('No task grant issued');
  const calls=await page.evaluate(()=>
    (window as unknown as {effectiveCalls:()=>string[]}).effectiveCalls());
  expect(calls.filter(c=>c==='superagent_effective_team')).toHaveLength(1);
  expect(calls.some(c=>/submit|dispatch|accept|reserve|enable|activate/.test(c))).toBe(false);
});

async function mountMemberActivityFixture(page: import('@playwright/test').Page, archived = false) {
  await page.route('**/__superagent_member_activity_fixture__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_member_activity_fixture__');
  await page.evaluate(async (archived) => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-member-activity-test'; document.body.appendChild(host);
    const seen: {command:string;args?:Record<string,unknown>}[]=[];
    const routes: unknown[]=[];
    let staleChatLink = false, failNextDirectoryRead = false, holdEffectiveRead = false;
    let remapAttemptActivity = false, pagedAttemptActivity = false;
    (window as unknown as {saRemapAttemptActivity:()=>void}).saRemapAttemptActivity =
      () => { remapAttemptActivity = true; };
    (window as unknown as {saPageAttemptActivity:()=>void}).saPageAttemptActivity =
      () => { pagedAttemptActivity = true; };
    let memberAttentionResolved = false;
    (window as unknown as {saResolveMemberAttention:()=>void}).saResolveMemberAttention =
      () => { memberAttentionResolved = true; };
    let releaseEffectiveRead: (()=>void)|undefined;
    (window as unknown as {saRejectChatLink:()=>void}).saRejectChatLink = () => { staleChatLink = true; };
    (window as unknown as {saMemberActivityEvidence:()=>unknown}).saMemberActivityEvidence=
      ()=>({seen,routes});
    const mounted = mountSuperagent(host, async(command,args) => {
      seen.push({command,args});
      if (command==='bots_list') return [
        {id:'lead',name:'Lead',paused:false},
        {id:'worker',name:'Worker',paused:false}
      ] as never;
      if (command==='superagent_list') {
        if (failNextDirectoryRead) {
          failNextDirectoryRead = false;
          throw Error('Native Team directory unavailable');
        }
        return [{id:'team',name:'Scoped Team',coordinatorBotId:'lead',
          workerBotId:'worker',enabled:false,policyRevision:3,ticketCount:2}] as never;
      }
      if (command==='superagent_tickets') return [] as never;
      if (command==='superagent_roster') return {
        orchestrationId:'team',policyRevision:3,coordinatorBotId:'lead',
        workerBotIds:['worker'],reviewerBotIds:[],executionReady:true
      } as never;
      if (command==='superagent_effective_team') {
        if (holdEffectiveRead) {
          holdEffectiveRead = false;
          await new Promise<void>(resolve=>{releaseEffectiveRead=resolve;});
        }
        return {
        orchestrationId:'team',policyRevision:3,enabled:false,executionReady:true,
        grantsIssued:false,manualAdmissionBlockers:[],members:[
          {role:'coordinator',position:0,botId:'lead',name:'Lead',
            provider:'codex',model:'model',mode:'plan',reasoningEffort:'',
            projectId:'lead-project',paused:false,skills:[],configurationIssues:[]},
          {role:'worker',position:0,botId:'worker',name:'Worker',
            provider:'codex',model:'model',mode:'plan',reasoningEffort:'',
            projectId:'worker-project',paused:false,skills:[],configurationIssues:[]}
        ]
        } as never;
      }
      if (command==='superagent_member_activity_page') {
        if (args?.orchestrationId!=='team') throw Error('wrong Team requested');
        if (args?.attentionOnly===true && args?.botId==='worker') {
          const matches=!memberAttentionResolved && args?.demandId!=='ticket-old';
          return {
            orchestrationId:'team',botId:'worker',attentionOnly:true,
            items:matches && !args?.before ? [{
              assignmentId:'a-new',ticketId:'ticket-new',orchestrationId:'team',
              botId:'worker',sessionId:'missing-session',role:'worker',attempt:2,
              assignmentState:'finished',ticketState:'blocked',createdAt:500,updatedAt:501,
              hasResult:false,chatAvailable:false
            }] : [],
            assignmentCount:matches?1:0,demandCount:matches?1:0,attentionDemandCount:matches?1:0,
            hasMore:false,nextCursor:null
          } as never;
        }
        if (args?.demandId==='ticket-old' && pagedAttemptActivity && !args?.before) return {
          orchestrationId:'team',botId:'worker',items:[{
            assignmentId:'a-later',ticketId:'ticket-old',orchestrationId:'team',
            botId:'worker',sessionId:'later-session',role:'worker',attempt:2,
            assignmentState:'finished',ticketState:'waiting_approval',createdAt:500,updatedAt:500,
            hasResult:true,chatAvailable:true
          }],assignmentCount:2,demandCount:1,attentionDemandCount:0,
          hasMore:true,nextCursor:{createdAt:500,assignmentId:'a-later'}
        } as never;
        if (args?.demandId==='ticket-old') return {
          orchestrationId:'team',botId:'worker',items:[{
            assignmentId:'a-old',ticketId:'ticket-old',orchestrationId:'team',
            botId:'worker',sessionId:remapAttemptActivity?'remapped-session':'real-session',role:'worker',attempt:1,
            assignmentState:'finished',ticketState:'waiting_approval',createdAt:499,updatedAt:499,
            hasResult:true,chatAvailable:true
          }],assignmentCount:pagedAttemptActivity?2:1,demandCount:1,attentionDemandCount:0,
          hasMore:false,nextCursor:null
        } as never;
        if (args?.botId==='lead') return {
          orchestrationId:'unrelated-team',botId:'lead',items:[{
            assignmentId:'foreign',ticketId:'foreign-ticket',orchestrationId:'unrelated-team',
            botId:'lead',sessionId:'foreign-session',role:'coordinator',attempt:1,
            assignmentState:'finished',ticketState:'completed',createdAt:800,updatedAt:800,
            hasResult:true,chatAvailable:true
          }],assignmentCount:1,demandCount:1,attentionDemandCount:0,
          hasMore:false,nextCursor:null
        } as never;
        if (!args?.before) return {
          orchestrationId:'team',botId:'worker',items:[{
            assignmentId:'a-new',ticketId:'ticket-new',orchestrationId:'team',
            botId:'worker',sessionId:'missing-session',role:'worker',attempt:2,
            assignmentState:'finished',ticketState:memberAttentionResolved?'completed':'blocked',createdAt:500,updatedAt:501,
            hasResult:false,chatAvailable:false
          }],assignmentCount:2,demandCount:2,attentionDemandCount:memberAttentionResolved?0:1,
          hasMore:true,nextCursor:{createdAt:500,assignmentId:'a-new'}
        } as never;
        return {
          orchestrationId:'team',botId:'worker',items:[{
            assignmentId:'a-old',ticketId:'ticket-old',orchestrationId:'team',
            botId:'worker',sessionId:'real-session',role:'worker',attempt:1,
            assignmentState:'finished',ticketState:'waiting_approval',createdAt:499,updatedAt:499,
            hasResult:true,chatAvailable:true
          }],assignmentCount:2,demandCount:2,attentionDemandCount:memberAttentionResolved?0:1,
          hasMore:false,nextCursor:null
        } as never;
      }
      if (command==='superagent_member_assignment_chat_link') {
        if (args?.orchestrationId!=='team' || args?.ticketId!=='ticket-old' ||
            args?.assignmentId!=='a-old' || args?.botId!=='worker')
          throw Error('Chat link escaped native Team/Assignment scope');
        return {orchestrationId:'team',ticketId:'ticket-old',assignmentId:'a-old',
          botId:'worker',sessionId:staleChatLink?'remapped-session':'real-session'} as never;
      }
      if (command==='superagent_snapshot') {
        if (args?.ticketId!=='ticket-old') throw Error('wrong Ticket requested');
        return {
          ticket:{id:'ticket-old',orchestrationId:'team',objective:'Historical native demand',
            revision:2,state:archived?'stopped':'waiting_approval',evidence:'Worker evidence'},
          archived,
          mandate:{actor:'operator',authorizationId:'manual',policyRevision:3,
            projectId:'worker-project',expiresAt:1800000000000,revoked:false,
            allowedTools:[],allowedSideEffects:false},
          assignments:[...Array.from({length:archived?50:0},(_,index)=>({
            id:'later-'+index,botId:'worker',sessionId:'later-session-'+index,
            attempt:51-index,state:'finished',createdAt:600-index,updatedAt:600-index
          })),{id:'a-old',botId:'worker',sessionId:'real-session',attempt:1,
            state:'finished',createdAt:499,updatedAt:499}].slice(0,Number(args?.limit??50)),activity:[],
        } as never;
      }
      if (command==='superagent_source_thread_links') return [] as never;
      if (command==='superagent_all_demands') {
        if ((args?.query as {orchestrationId?:string} | undefined)?.orchestrationId!=='team')
          throw Error('Historical Demand query crossed Team boundary');
        if (Boolean((args?.query as {archived?:boolean} | undefined)?.archived)!==archived)
          return [] as never;
        return [{id:'ticket-old',orchestrationId:'team',objective:'Historical native demand',
          state:archived?'stopped':'waiting_approval',revision:2,projectId:'worker-project',updatedAt:499,
          archived}] as never;
      }
      throw Error('Unexpected command: '+command);
    }, async route => { routes.push(route); });
    (window as unknown as {saMemberRefreshControl:unknown}).saMemberRefreshControl = {
      fail: async()=>{failNextDirectoryRead=true;await mounted.refresh();},
      refresh: ()=>mounted.refresh(),
      hold: ()=>{holdEffectiveRead=true;},
      waiting: ()=>Boolean(releaseEffectiveRead),
      release: ()=>{if(!releaseEffectiveRead)throw Error('No pending effective policy read');
        releaseEffectiveRead();releaseEffectiveRead=undefined;},
    };
  }, archived);
}


test('final native chat navigation resolves exact historical Assignment without a paged Ticket snapshot', async ({page}) => {
  await page.goto('/?bots=sample');
  const proof=await page.evaluate(async()=>{
    const {verifyNativeAssignmentChatRoute}=await import('/src/superagent-ui.ts');
    const route={teamId:'team',ticketId:'old-demand',assignmentId:'old-attempt',
      botId:'worker',sessionId:'original-session'};
    const seen:Array<{command:string;args?:Record<string,unknown>}>=[];
    let response={orchestrationId:route.teamId,ticketId:route.ticketId,
      assignmentId:route.assignmentId,botId:route.botId,sessionId:route.sessionId};
    const call=async<T>(command:string,args?:Record<string,unknown>):Promise<T>=>{
      seen.push({command,args});
      if(command!=='superagent_member_assignment_chat_link')
        throw Error('Historical navigation cannot depend on a bounded snapshot');
      return response as unknown as T;
    };
    await verifyNativeAssignmentChatRoute(call,route);
    const valid={...response};
    const rejected:string[]=[];
    for(const key of ['orchestrationId','ticketId','assignmentId','botId','sessionId'] as const){
      response={...valid,[key]:'foreign'};
      try { await verifyNativeAssignmentChatRoute(call,route); }
      catch { rejected.push(key); }
    }
    return {seen,rejected};
  });
  expect(proof.rejected).toEqual(['orchestrationId','ticketId','assignmentId','botId','sessionId']);
  expect(proof.seen).toHaveLength(6);
  expect(proof.seen.every(item=>item.command==='superagent_member_assignment_chat_link')).toBe(true);
  expect(proof.seen[0].args).toEqual({orchestrationId:'team',ticketId:'old-demand',
    assignmentId:'old-attempt',botId:'worker'});
});

test('failed native directory refresh removes obsolete Team member activity until reinspection', async ({page}) => {
  test.setTimeout(60_000);
  await mountMemberActivityFixture(page);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await roles.getByRole('button',{name:'View activity for Worker'}).click();
  await expect(roles.getByRole('region',{name:'Team member activity'})).toContainText('ticket-new');
  await page.evaluate(()=>
    (window as unknown as {saMemberRefreshControl:{fail:()=>Promise<void>}})
      .saMemberRefreshControl.fail());
  await expect(host.getByRole('alert')).toContainText('Native Team directory unavailable');
  await expect(roles.getByRole('region',{name:'Native effective Team policy'})).toHaveCount(0);
  await expect(roles.getByRole('region',{name:'Team member activity'})).toHaveCount(0);
  await expect(roles.getByRole('button',{name:'Open demand for assignment a-new'})).toHaveCount(0);
  await expect(roles.getByRole('button',{name:'Load native members'})).toBeVisible();
  // A second failed refresh must not consume the user's read-only reload intent.
  await page.evaluate(()=>
    (window as unknown as {saMemberRefreshControl:{fail:()=>Promise<void>}})
      .saMemberRefreshControl.fail());
  await expect(host.getByRole('alert')).toContainText('Native Team directory unavailable');
  await expect(roles.getByRole('region',{name:'Team member activity'})).toHaveCount(0);
  await page.evaluate(()=>
    (window as unknown as {saMemberRefreshControl:{refresh:()=>Promise<void>}})
      .saMemberRefreshControl.refresh());
  await expect(roles.getByRole('region',{name:'Native effective Team policy'})).toHaveCount(0);
  await expect(roles.getByRole('region',{name:'Team member activity'})).toHaveCount(0);
  const refreshed=await page.evaluate(()=>
    (window as unknown as {saMemberActivityEvidence:()=>{seen:{command:string;args?:Record<string,unknown>}[]}})
      .saMemberActivityEvidence().seen);
  expect(refreshed.filter(item=>item.command==='superagent_roster').map(item=>item.args?.orchestrationId))
    .toEqual(['team','team']);
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await roles.getByRole('button',{name:'View activity for Worker'}).click();
  await expect(roles.getByRole('region',{name:'Team member activity'})).toContainText('ticket-new');
});

test('late effective Team policy response cannot restore history across native refresh', async ({page}) => {
  test.setTimeout(60_000);
  await mountMemberActivityFixture(page);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await page.evaluate(()=>
    (window as unknown as {saMemberRefreshControl:{hold:()=>void}})
      .saMemberRefreshControl.hold());
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await expect.poll(()=>page.evaluate(()=>
    (window as unknown as {saMemberRefreshControl:{waiting:()=>boolean}})
      .saMemberRefreshControl.waiting())).toBe(true);
  await page.evaluate(()=>
    (window as unknown as {saMemberRefreshControl:{refresh:()=>Promise<void>}})
      .saMemberRefreshControl.refresh());
  await page.evaluate(()=>
    (window as unknown as {saMemberRefreshControl:{release:()=>void}})
      .saMemberRefreshControl.release());
  await expect(host.getByRole('alert')).toContainText('Team policy changed during inspection');
  await expect(roles.getByRole('region',{name:'Native effective Team policy'})).toHaveCount(0);
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await expect(roles.getByRole('region',{name:'Native effective Team policy'})).toBeVisible();
});

test('Team member Activity pages are native-backed, Team-scoped and reject unverified Demand navigation', async ({page}) => {
  await mountMemberActivityFixture(page);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await roles.getByRole('button',{name:'View activity for Worker'}).click();
  const activity=roles.getByRole('region',{name:'Team member activity'});
  await expect(activity).toContainText('ticket-new');
  await expect(activity.locator('.sa-member-summary')).toContainText(
    '2 assignments · 2 demands · 1 needs attention');
  await expect(activity).toContainText('Native chat unavailable');
  await expect(activity.getByRole('button',{name:'Open chat for assignment a-new'})).toHaveCount(0);
  // A historical row cannot navigate if native ownership/assignment proof is missing.
  await activity.getByRole('button',{name:'Open demand for assignment a-new'}).click();
  await expect(host).toContainText('wrong Ticket requested');
  await expect(host.getByRole('region',{name:'Ticket evidence'})).toHaveCount(0);
  await activity.getByRole('button',{name:'Older activity'}).click();
  await expect(activity).toContainText('ticket-old');
  await activity.getByRole('button',{name:'Filter activity to Demand ticket-old'}).click();
  await expect(activity).toContainText('Showing Demand ticket-old (native filtered history).');
  await expect(activity).not.toContainText('ticket-new');
  await expect(activity.locator('.sa-member-summary')).toContainText(
    '1 assignments · 1 demands · 0 needs attention');
  const evidence=await page.evaluate(() =>
    (window as unknown as {saMemberActivityEvidence:()=>{
      seen:Array<{command:string;args?:Record<string,unknown>}>;routes:unknown[]
    }}).saMemberActivityEvidence());
  expect(evidence.routes).toHaveLength(0);
  expect(evidence.seen.filter(call=>call.command==='superagent_member_activity_page')).toHaveLength(3);
  expect(evidence.seen.some(call=>call.command==='superagent_member_activity_page' &&
    call.args?.demandId==='ticket-old')).toBe(true);
  expect(evidence.seen.some(call=>/submit|dispatch|accept|grant|enable|reserve/.test(call.command))).toBe(false);
});

test('Team member activity filters attention before paging and refreshes native state', async ({page}) => {
  await mountMemberActivityFixture(page);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await roles.getByRole('button',{name:'View activity for Worker'}).click();
  const activity=roles.getByRole('region',{name:'Team member activity'});
  await expect(activity).toContainText('ticket-new');
  await activity.getByRole('button',{name:'Older activity'}).click();
  await expect(activity).toContainText('ticket-old');
  await activity.getByRole('button',{name:'Show needs attention only'}).click();
  await expect(activity).toContainText('Showing Demands that need attention');
  await expect(activity).not.toContainText('ticket-old');
  await expect(activity.locator('.sa-member-summary')).toContainText('1 assignments · 1 demands · 1 needs attention');
  await expect(activity.getByRole('button',{name:'Older activity'})).toHaveCount(0);
  await page.evaluate(()=>(window as unknown as {saResolveMemberAttention:()=>void}).saResolveMemberAttention());
  await activity.getByRole('button',{name:'Refresh activity'}).click();
  await expect(activity).toContainText('No matching Team assignments');
  await expect(activity.locator('.sa-member-summary')).toContainText('0 assignments · 0 demands · 0 needs attention');
  await activity.getByRole('button',{name:'Show all Demand states'}).click();
  await expect(activity).toContainText('ticket-new');
  await expect(activity.locator('.sa-member-summary')).toContainText('2 assignments · 2 demands · 0 needs attention');
  const evidence=await page.evaluate(()=>
    (window as unknown as {saMemberActivityEvidence:()=>{
      seen:Array<{command:string;args?:Record<string,unknown>}>;routes:unknown[]
    }}).saMemberActivityEvidence());
  const reads=evidence.seen.filter(call=>call.command==='superagent_member_activity_page');
  expect(reads).toHaveLength(5);
  expect(reads.slice(2,4).every(call=>call.args?.attentionOnly===true &&
    !call.args?.before && call.args?.orchestrationId==='team' && call.args?.botId==='worker')).toBe(true);
  expect(reads[4].args?.attentionOnly).toBeUndefined();
  expect(evidence.routes).toHaveLength(0);
  expect(evidence.seen.some(call=>/submit|dispatch|accept|grant|enable|reserve/.test(call.command))).toBe(false);
});

test('Team member Activity opens original bot chat only after native identity recheck', async ({page}) => {
  await mountMemberActivityFixture(page);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await roles.getByRole('button',{name:'View activity for Worker'}).click();
  const activity=roles.getByRole('region',{name:'Team member activity'});
  await activity.getByRole('button',{name:'Older activity'}).click();
  await activity.getByRole('button',{name:'Filter activity to Demand ticket-old'}).click();
  await expect(activity).toContainText('Showing Demand ticket-old (native filtered history).');
  await activity.getByRole('button',{name:'Open chat for assignment a-old'}).click();
  await expect.poll(async () => page.evaluate(() => {
    const evidence=(window as unknown as {saMemberActivityEvidence:()=>{
      routes:Array<{teamId:string;ticketId:string;assignmentId:string;botId:string;sessionId:string}>
    }}).saMemberActivityEvidence();
    return evidence.routes.length;
  })).toBe(1);
  const evidence=await page.evaluate(() =>
    (window as unknown as {saMemberActivityEvidence:()=>{
      seen:Array<{command:string;args?:Record<string,unknown>}>;routes:unknown[]
    }}).saMemberActivityEvidence());
  expect(evidence.routes[0]).toEqual({
    teamId:'team',ticketId:'ticket-old',assignmentId:'a-old',
    botId:'worker',sessionId:'real-session',
  });
  await page.evaluate(() =>
    (window as unknown as {saRejectChatLink:()=>void}).saRejectChatLink());
  await activity.getByRole('button',{name:'Open chat for assignment a-old'}).click();
  await expect(host).toContainText(
    'Native assignment chat identity changed; refresh Team activity before opening chat.');
  const blocked = await page.evaluate(() =>
    (window as unknown as {saMemberActivityEvidence:()=>{
      routes: unknown[]
    }}).saMemberActivityEvidence().routes.length);
  expect(blocked).toBe(1, 'Stale native links cannot dispatch chat navigation');
  await expect(activity.getByRole('button',{name:'Open chat for assignment a-old'})).toHaveCount(0);
  await expect(activity).toContainText('Native chat unavailable');
  // page.evaluate returns a snapshot: re-read the command log after the denied
  // second click so the assertion cannot accidentally inspect stale evidence.
  const refreshedEvidence = await page.evaluate(() =>
    (window as unknown as {saMemberActivityEvidence:()=>{
      seen:Array<{command:string;args?:Record<string,unknown>}>;
    }}).saMemberActivityEvidence());
  expect(refreshedEvidence.seen.filter(call=>call.command==='superagent_member_assignment_chat_link'))
    .toHaveLength(2);
  expect(evidence.seen.filter(call=>call.command==='superagent_member_activity_page'))
    .toHaveLength(3);
  expect(evidence.seen.some(call=>call.command==='superagent_member_activity_page' &&
    call.args?.demandId==='ticket-old')).toBe(true);
  expect(evidence.seen.some(call => /submit|dispatch|accept|grant|enable|reserve/.test(call.command)))
    .toBe(false);
});

test('Team member activity rejects a foreign history page before displaying its rows', async ({page}) => {
  await mountMemberActivityFixture(page);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await roles.getByRole('button',{name:'View activity for Lead'}).click();
  await expect(host).toContainText('invalid or out-of-scope history');
  await expect(roles.getByRole('region',{name:'Team member activity'}))
    .not.toContainText('foreign-ticket');
});

for (const archived of [false,true]) test(`historical member Activity opens ${archived?'archived':'active'} Demand and exact native attempt`, async ({page}) => {
  await mountMemberActivityFixture(page, archived);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  // An older Assignment outside the Team's latest 50 Tickets resolves to
  // the original canonical Demand and selects its native attempt inspector.
  await roles.getByRole('button',{name:'View activity for Worker'}).click();
  await roles.getByRole('region',{name:'Team member activity'})
    .getByRole('button',{name:'Older activity'}).click();
  await expect(roles.locator('.sa-member-summary')).toContainText(
    '2 assignments · 2 demands · 1 needs attention');
  await roles.getByRole('region',{name:'Team member activity'})
    .getByRole('button',{name:'Open demand for assignment a-old'}).click();
  await expect(host.getByRole('button',{name:'Demands / Runs'}))
    .toHaveAttribute('aria-current','page');
  await expect(host.getByRole('combobox',{name:'Filter Demands by Team'}))
    .toHaveValue('team');
  await expect(host.getByRole('combobox',{name:'Filter Demands by Visibility'}))
    .toHaveValue(archived?'archived':'active');
  await expect(host.getByRole('region',{name:'Ticket evidence'}))
    .toContainText('ticket-old');
  if (archived) await expect(host.getByRole('button',{name:'Restore Demand',exact:true})).toBeVisible();
  await expect(host.getByRole('button',{name:'Inspect attempt 1',exact:true}))
    .toHaveAttribute('aria-expanded','true');
  const inspector=host.getByRole('region',{name:'Native assignment inspector'});
  await inspector.getByRole('button',{name:'View Team activity for this attempt'}).click();
  const activity=host.getByRole('region',{name:'Team member activity'});
  await expect(activity).toContainText('Showing Demand ticket-old');
  await expect(activity.getByRole('button',{name:'Open demand for assignment a-new'})).toHaveCount(0);
  await expect(activity.getByRole('button',{name:'Open chat for assignment a-old'})).toBeVisible();
  await expect(activity).toBeFocused();
  await activity.getByRole('button',{name:'Open chat for assignment a-old'}).click();
  await expect.poll(() => page.evaluate(() =>
    (window as unknown as {saMemberActivityEvidence:()=>{routes:unknown[]}}).saMemberActivityEvidence().routes
  )).toEqual([{teamId:'team',ticketId:'ticket-old',assignmentId:'a-old',botId:'worker',sessionId:'real-session'}]);
  await activity.getByRole('button',{name:'Open demand for assignment a-old'}).click();
  await expect(activity).toHaveCount(0);
  await expect(inspector).toContainText('real-session');
  await expect(host.getByRole('combobox',{name:'Filter Demands by Visibility'}))
    .toHaveValue(archived?'archived':'active');
  await page.evaluate(() => (window as unknown as {saRemapAttemptActivity:()=>void}).saRemapAttemptActivity());
  await inspector.getByRole('button',{name:'View Team activity for this attempt'}).click();
  await expect(host.getByText('Native attempt activity no longer matches the selected Assignment.',{exact:true})).toBeVisible();
  await expect(activity).toHaveCount(0);
  const finalEvidence=await page.evaluate(() =>
    (window as unknown as {saMemberActivityEvidence:()=>{
      seen:Array<{command:string;args?:Record<string,unknown>}>;routes:unknown[]
    }}).saMemberActivityEvidence());
  expect(finalEvidence.seen.some(call=>call.command==='superagent_member_activity_page' &&
    call.args?.orchestrationId==='team' && call.args?.botId==='worker' &&
    call.args?.demandId==='ticket-old')).toBe(true);
  expect(finalEvidence.seen.some(call=>call.command==='superagent_all_demands' &&
    (call.args?.query as {orchestrationId?:string} | undefined)?.orchestrationId==='team' &&
    Boolean((call.args?.query as {archived?:boolean} | undefined)?.archived)===archived)).toBe(true);
  expect(finalEvidence.seen.some(call=>
    /submit|dispatch|accept|grant|enable|reserve|stop/.test(call.command))).toBe(false);
});

test('attempt member activity rejects remapped identity during refresh and older-page reads', async ({page}) => {
  await mountMemberActivityFixture(page);
  const host=page.locator('#sa-member-activity-test');
  const roles=host.getByRole('region',{name:'Configured Team roles'});
  await roles.getByRole('button',{name:'Load native members'}).click();
  await roles.getByRole('button',{name:'Inspect effective policy and Skills'}).click();
  await roles.getByRole('button',{name:'View activity for Worker'}).click();
  await roles.getByRole('region',{name:'Team member activity'})
    .getByRole('button',{name:'Older activity'}).click();
  await roles.getByRole('region',{name:'Team member activity'})
    .getByRole('button',{name:'Open demand for assignment a-old'}).click();
  const inspector=host.getByRole('region',{name:'Native assignment inspector'});
  await expect(inspector).toContainText('real-session');
  const activity=host.getByRole('region',{name:'Team member activity'});
  await inspector.getByRole('button',{name:'View Team activity for this attempt'}).click();
  await expect(activity.getByRole('button',{name:'Open chat for assignment a-old'})).toBeVisible();
  await page.evaluate(() => (window as unknown as {saRemapAttemptActivity:()=>void}).saRemapAttemptActivity());
  await activity.getByRole('button',{name:'Refresh activity'}).click();
  const mismatch=host.getByText('Native attempt activity no longer matches the selected Assignment.',{exact:true});
  await expect(mismatch).toBeVisible();
  await expect(activity).toHaveCount(0);
  await expect(inspector).toContainText('real-session');
  // The anchor may legitimately be on a later page. The initial page may
  // render, but the remapped anchor must never be appended to its history.
  await page.evaluate(() => (window as unknown as {saPageAttemptActivity:()=>void}).saPageAttemptActivity());
  await inspector.getByRole('button',{name:'View Team activity for this attempt'}).click();
  await expect(activity.getByRole('button',{name:'Open demand for assignment a-later'})).toBeVisible();
  await expect(activity.getByRole('button',{name:'Open chat for assignment a-old'})).toHaveCount(0);
  await activity.getByRole('button',{name:'Older activity'}).click();
  await expect(mismatch).toBeVisible();
  await expect(activity).toHaveCount(0);
  await expect(inspector).toContainText('real-session');
  const evidence=await page.evaluate(() =>
    (window as unknown as {saMemberActivityEvidence:()=>{
      seen:Array<{command:string;args?:Record<string,unknown>}>;routes:unknown[]
    }}).saMemberActivityEvidence());
  expect(evidence.routes).toHaveLength(0);
  expect(evidence.seen.filter(call=>call.command==='superagent_member_activity_page' &&
    call.args?.orchestrationId==='team' && call.args?.botId==='worker' &&
    call.args?.demandId==='ticket-old')).toHaveLength(4);
  expect(evidence.seen.some(call=>/submit|dispatch|accept|grant|enable|reserve|stop/.test(call.command))).toBe(false);
});

test('native Team directory counts configured roles and filters without creating tasks', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-directory-filter-test'; document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {teamDirectoryCalls:()=>string[]}).teamDirectoryCalls=()=>calls;
    const teams=[
      {id:'economy',name:'Economy',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:false,policyRevision:1,workerCount:1,reviewerCount:0},
      {id:'security',name:'Security critical',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:true,policyRevision:4,workerCount:3,reviewerCount:2},
      {id:'balanced',name:'Balanced',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:false,policyRevision:2,workerCount:2,reviewerCount:1},
    ];
    mountSuperagent(host,async(command) => {
      calls.push(command);
      if(command==='bots_list') return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return teams as never;
      if(command==='superagent_tickets') return [] as never;
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-directory-filter-test');
  const directory=host.getByRole('complementary',{name:'Teams directory'});
  await expect(directory.locator('.sa-item')).toHaveCount(3);
  await expect(directory.locator('.sa-role-counts').nth(1))
    .toHaveText('1 Coordinator · 3 Workers · 2 Reviewers');
  const search=directory.getByRole('searchbox',{name:'Search Teams'});
  await search.fill('SECURITY');
  await expect(search).toBeFocused();
  await expect(directory.locator('.sa-item strong')).toHaveText('Security critical');
  await expect(directory).toContainText('1 of 3 native Teams displayed');
  await search.fill('');
  await directory.getByRole('combobox',{name:'Team status'}).selectOption('disabled');
  await expect(directory.locator('.sa-item strong')).toHaveText(['Economy','Balanced']);
  await directory.getByRole('combobox',{name:'Team status'}).selectOption('all');
  await expect(directory.locator('.sa-item')).toHaveCount(3);
  const calls=await page.evaluate(() =>
    (window as unknown as {teamDirectoryCalls:()=>string[]}).teamDirectoryCalls());
  expect(calls.every(command=>['bots_list','superagent_list','superagent_tickets'].includes(command))).toBe(true);
});

test('duplicate Team uses native atomic roster creation without copying source authority', async ({page}) => {
  test.setTimeout(90_000);
  await page.goto('/?bots=sample');
  const bar=page.locator('.sidebar-bots-bar');
  if(await bar.getAttribute('aria-pressed')!=='true')await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const workspace=page.getByRole('region',{name:'Orchestrations'});
  await workspace.getByRole('button',{name:'Teams',exact:true}).click();
  const form=workspace.locator('form[data-sa-form="create"]');
  await form.getByRole('textbox',{name:'Name',exact:true}).fill('Review Fixture');
  await form.getByRole('combobox',{name:'Coordinator',exact:true}).selectOption({label:'Scout'});
  await form.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'}).check();
  await form.locator('summary').click();
  await form.getByRole('group',{name:'Optional Reviewers'}).getByRole('checkbox',{name:/Ledger/}).check();
  await form.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(workspace.locator('.sa-list .sa-item')).toHaveCount(1);
  await workspace.getByRole('button',{name:'Teams',exact:true}).click();
  await workspace.getByRole('region',{name:'Team overview'})
    .getByRole('button',{name:'Duplicate as new Team'}).click();
  const approval=workspace.getByRole('alertdialog',{name:'Confirm orchestration action'});
  await expect(approval).toContainText('Tickets, source subscriptions, permissions and approvals are not copied');
  await approval.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(workspace.locator('.sa-list .sa-item')).toHaveCount(2);
  await expect(workspace.locator('.sa-list')).toContainText('Review Fixture copy');
  await expect(workspace.getByRole('status').filter({hasText:'Disabled Team duplicated.'})).toBeVisible();
  await workspace.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await expect(workspace.getByRole('region',{name:'Selected orchestration'}))
    .toContainText('Review Fixture copy');
  await expect(workspace.getByRole('button',{name:'Enable manual'})).toBeDisabled();
  await workspace.getByRole('button',{name:'Teams',exact:true}).click();
  await workspace.getByRole('button',{name:'Load native members'}).click();
  await expect(workspace.getByRole('region',{name:'Configured Team roles'})).toContainText('Ledger');
  await expect(workspace.locator('.sa-list .sa-item').filter({hasText:'Review Fixture copy'}))
    .toContainText('0 tasks · 0 running · 0 blocked');
});

test('Team duplication rejects a stale native revision without creating a preset', async ({page}) => {
  test.setTimeout(45_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-duplicate-stale';
    document.body.appendChild(host);
    const calls: Array<{command:string;args?:Record<string,unknown>}>=[];
    (window as unknown as {saDuplicateCalls:typeof calls}).saDuplicateCalls=calls;
    mountSuperagent(host,async (command,args) => {
      calls.push({command,args});
      if(command==='bots_list') return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list') return [{
        id:'source',name:'Existing Team',coordinatorBotId:'lead',
        workerBotId:'worker',enabled:false,policyRevision:7
      }] as never;
      if(command==='superagent_tickets') return [] as never;
      if(command==='superagent_duplicate') {
        if(args?.sourceId!=='source'||args?.expectedRevision!==7||
            args?.name!=='Existing Team copy') throw Error('Incorrect native CAS input');
        throw Error('Source Team policy revision changed; reload before duplicating.');
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-duplicate-stale');
  await host.getByRole('button',{name:'Duplicate as new Team'}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('Source Team policy revision changed');
  await expect(host.locator('.sa-list .sa-item')).toHaveCount(1);
  const calls=await page.evaluate(() =>
    (window as unknown as {saDuplicateCalls:Array<{command:string;args?:Record<string,unknown>}>})
      .saDuplicateCalls);
  expect(calls.filter(item=>item.command==='superagent_duplicate')).toHaveLength(1);
  expect(calls.every(item=>item.command!=='superagent_create'&&
    item.command!=='superagent_roster_update')).toBe(true);
});

test('native Team enable blocker is visible and cannot be bypassed by the workspace', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-manual-enable-denied';
    document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {saEnableDenialCalls:string[]}).saEnableDenialCalls=calls;
    mountSuperagent(host, async command => {
      calls.push(command);
      if (command==='bots_list') return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if (command==='superagent_list') return [{
        id:'team',name:'Paused policy Team',coordinatorBotId:'coordinator',
        workerBotId:'worker',enabled:false,policyRevision:9,
        workerCount:1,reviewerCount:0,
        manualEnableBlocker:'Bot permission mode is not supported by PandaCode.',
      }] as never;
      if (command==='superagent_tickets') return [] as never;
      throw Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-manual-enable-denied');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const enable=host.getByRole('button',{name:'Enable manual'});
  await expect(enable).toBeDisabled();
  await expect(enable).toHaveAttribute('aria-describedby','sa-native-enable-blocker');
  await expect(host.getByRole('status').filter({hasText:'Manual enable blocked:'}))
    .toContainText('Bot permission mode is not supported by PandaCode.');
  expect(await page.evaluate(() =>
    (window as unknown as {saEnableDenialCalls:string[]}).saEnableDenialCalls))
    .toEqual(['bots_list','superagent_list','superagent_tickets']);
});

test('new Team persists optional reviewers as one disabled role configuration', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  const bar=page.locator('.sidebar-bots-bar');
  await expect(bar).toBeVisible({timeout:30_000});
  if(await bar.getAttribute('aria-pressed')!=='true')await bar.click();
  const sidebar=page.getByRole('region',{name:'Bots',exact:true});
  await sidebar.getByRole('button',{name:'Bot actions'}).click();
  await sidebar.getByRole('menuitem',{name:'Orchestrations'}).click();
  const workspace=page.getByRole('region',{name:'Orchestrations'});
  // Teams is the default workspace surface; await native form rendering.
  const form=workspace.locator('form[data-sa-form="create"]');
  await expect(form).toBeVisible();
  await form.getByRole('textbox',{name:'Name',exact:true}).fill('Security Review Team');
  await form.getByRole('combobox',{name:'Coordinator',exact:true}).selectOption({label:'Scout'});
  await form.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Writer'}).check();
  await form.locator('summary').click();
  await form.getByRole('group',{name:'Optional Reviewers'}).getByRole('checkbox',{name:/Ledger/}).check();
  await form.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(workspace.locator('.sa-role-counts')).toContainText('1 Coordinator · 1 Workers · 1 Reviewers');
  await workspace.getByRole('button',{name:'Demands / Runs',exact:true}).click();
  await expect(workspace.getByRole('button',{name:'Enable manual'})).toBeDisabled();
  await workspace.getByRole('button',{name:'Teams',exact:true}).click();
  await workspace.getByRole('button',{name:'Load native members'}).click();
  await expect(workspace.getByRole('region',{name:'Configured Team roles'})).toContainText('Ledger');
});


test('desktop native Ticket activity pages are keyset-bound, filterable and never launch work', async ({page}) => {
  // Two explicit keyset fetches and full inspector rendering exceed the generic
  // 20s browser-test budget on loaded CI runners. Keep every assertion intact.
  test.setTimeout(45_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-older-audit'; document.body.appendChild(host);
    const seen:Array<{command:string;beforeId?:number}>=[];
    (window as unknown as {saOlderAuditCalls:typeof seen}).saOlderAuditCalls=seen;
    mountSuperagent(host, async (command,args) => {
      seen.push({command,beforeId:Number(args?.beforeId)});
      if(command==='bots_list')return [{id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return [{id:'team',name:'History Team',
        coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets')return [{id:'ticket',orchestrationId:'team',
        objective:'Audit history',state:'running',revision:2,evidence:null}] as never;
      if(command==='superagent_source_thread_links')return [] as never;
      if(command==='superagent_snapshot')return {
        ticket:{id:'ticket',orchestrationId:'team',objective:'Audit history',
          state:'running',revision:2,evidence:null},
        mandate:{actor:'operator',authorizationId:'manual',policyRevision:1,
          projectId:'project',expiresAt:1800000000000,revoked:false,
          allowedTools:[],allowedSideEffects:false},
        assignments:[],
        activity:Array.from({length:50},(_,i)=>({id:105-i,kind:'native',
          detail:'audit-'+(105-i),at:1800000000000-i})),
        finalizationGate:'not_pending',unresolvedExternalEffects:0
      } as never;
      if(command==='superagent_activity_page') {
        const before=Number(args?.beforeId);
        if(before===56)return {ticketId:'ticket',
          items:Array.from({length:50},(_,i)=>({id:55-i,kind:'native',
            detail:'audit-'+(55-i),at:1800000000000-50-i})),
          hasMore:true,nextCursor:6} as never;
        if(before===6)return {ticketId:'ticket',
          items:Array.from({length:5},(_,i)=>({id:5-i,kind:'native',
            detail:'audit-'+(5-i),at:1800000000000-100-i})),
          hasMore:false,nextCursor:null} as never;
        throw Error('Unexpected keyset cursor: '+before);
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-older-audit');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  await expect(host.locator('.sa-audit-list li')).toHaveCount(50);
  await host.getByRole('button',{name:'Load older native events'}).click();
  await expect(host.locator('.sa-audit-list li')).toHaveCount(100);
  await host.getByRole('button',{name:'Load older native events'}).click();
  await expect(host.locator('.sa-audit-list li')).toHaveCount(105);
  await expect(host.getByRole('button',{name:'Load older native events'})).toHaveCount(0);
  await host.getByRole('button',{name:'Json'}).click();
  await expect(host.locator('.sa-audit-json')).toContainText('audit-1');
  await host.getByRole('searchbox',{name:'Filter native activity'}).fill('audit-1');
  await expect(host.locator('.sa-activity-source')).toContainText('matching of 105 loaded native events');
  const calls=await page.evaluate(()=>
    (window as unknown as {saOlderAuditCalls:Array<{command:string;beforeId?:number}>}).saOlderAuditCalls);
  expect(calls.filter(item=>item.command==='superagent_activity_page').map(item=>item.beforeId))
    .toEqual([56,6]);
  expect(calls.some(item=>/submit|dispatch|accept|stop|grant|reserve/.test(item.command))).toBe(false);
});

for (const rejectOldPage of [false, true]) {
  test('native audit pagination reanchors when the latest Ticket activity window moves: '+(rejectOldPage?'late failure':'late success'), async ({page}) => {
    test.setTimeout(45_000);
    await page.goto('/?bots=sample');
    await page.evaluate(async () => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div'); host.id='sa-audit-window'; document.body.appendChild(host);
      let newest=55, revision=2, holdNext=false, release:((fail:boolean)=>void)|null=null;
      const calls:string[]=[];
      const cursors:number[]=[];
      const ticket=()=>({id:'ticket',orchestrationId:'team',objective:'Audit window',
        state:'running',revision,evidence:null});
      const rows=(top:number,count:number)=>Array.from({length:count},(_,i)=>({
        id:top-i,kind:'native',detail:'audit-'+(top-i),at:1800000000000+top-i,
      }));
      const mounted=mountSuperagent(host, async (command,args) => {
        calls.push(command);
        if(command==='bots_list')return [{id:'router',name:'Router',paused:false},
          {id:'worker',name:'Worker',paused:false}] as never;
        if(command==='superagent_list')return [{id:'team',name:'History Team',
          coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:1}] as never;
        if(command==='superagent_tickets')return [ticket()] as never;
        if(command==='superagent_source_thread_links')return [] as never;
        if(command==='superagent_snapshot')return {
          ticket:ticket(),mandate:{actor:'operator',authorizationId:'manual',policyRevision:1,
            projectId:'project',expiresAt:1800000000000,revoked:false,
            allowedTools:[],allowedSideEffects:false},assignments:[],activity:rows(newest,50),
          finalizationGate:'not_pending',unresolvedExternalEffects:0,
        } as never;
        if(command==='superagent_activity_page') {
          if(args?.ticketId!=='ticket'||args?.limit!==50)throw Error('Unexpected audit page identity');
          const before=Number(args?.beforeId);
          cursors.push(before);
          const items=rows(before-1,Math.min(before-1,50));
          const hasMore=before-1>50;
          if(holdNext) {
            holdNext=false;
            await new Promise<void>((resolve,reject)=>{release=fail=>{release=null; if(fail)reject(Error('Retired audit page failed'));else resolve();};});
            release=null;
          }
          return {ticketId:'ticket',items,hasMore,nextCursor:hasMore?items[items.length-1].id:null} as never;
        }
        throw Error('Unexpected native command: '+command);
      });
      (window as unknown as {saAuditWindow:unknown}).saAuditWindow={
        append:()=>{newest+=2;revision++;},
        refresh:mounted.refresh,
        hold:()=>{holdNext=true;},
        held:()=>release!==null,
        release:(fail:boolean)=>release?.(fail),
        results:()=>({calls,cursors}),
      };
    });
    type Controls={append:()=>void;refresh:()=>Promise<void>;hold:()=>void;held:()=>boolean;
      release:(fail:boolean)=>void;results:()=>{calls:string[];cursors:number[]}};
    const host=page.locator('#sa-audit-window');
    const audit=host.locator('.sa-audit-list li');
    const older=host.getByRole('button',{name:'Load older native events'});
    const refresh=host.locator('[data-sa-refresh]');
    const visibleIds=()=>audit.evaluateAll(items=>items.map(item=>Number(/audit-(\d+)/.exec(item.textContent??'')?.[1])));
    await host.getByRole('button',{name:'Demands / Runs'}).click();
    await host.getByRole('button',{name:'View evidence'}).click();
    await expect(audit).toHaveCount(50);
    await older.click();
    await expect(audit).toHaveCount(55);
    await expect(older).toHaveCount(0);
    await refresh.click();
    await expect(host).toHaveAttribute('aria-busy','false');
    await expect(audit).toHaveCount(55);
    await expect(older).toHaveCount(0);
    await page.evaluate(()=>(window as unknown as {saAuditWindow:Controls}).saAuditWindow.append());
    await refresh.click();
    await expect(audit).toHaveCount(50);
    await expect(audit.first()).toContainText('audit-57');
    await older.click();
    await expect(audit).toHaveCount(57);
    expect(await visibleIds()).toEqual(Array.from({length:57},(_,i)=>57-i));
    await expect(older).toHaveCount(0);

    // A pending historical read must not attach to a newer snapshot of the same Ticket.
    await page.evaluate(()=>(window as unknown as {saAuditWindow:Controls}).saAuditWindow.append());
    await refresh.click();
    await expect(audit).toHaveCount(50);
    await expect(audit.first()).toContainText('audit-59');
    await page.evaluate(()=>(window as unknown as {saAuditWindow:Controls}).saAuditWindow.hold());
    await older.click();
    try {
      await expect.poll(()=>page.evaluate(()=>(window as unknown as {saAuditWindow:Controls}).saAuditWindow.held())).toBe(true);
      await page.evaluate(async ()=>{
        const control=(window as unknown as {saAuditWindow:Controls}).saAuditWindow;
        control.append(); await control.refresh();
      });
      // The old page is still held: show only the refreshed observation,
      // with all native actions disabled until that read settles.
      await expect(host).toHaveAttribute('aria-busy','true');
      await expect(audit).toHaveCount(50);
      await expect(audit.first()).toContainText('audit-61');
      await expect(older).toBeDisabled();
      await expect(host.getByRole('alert')).toHaveCount(0);
    } finally {
      await page.evaluate(fail=>(window as unknown as {saAuditWindow:Controls}).saAuditWindow.release(fail),rejectOldPage);
    }
    await expect(host).toHaveAttribute('aria-busy','false');
    await expect(audit).toHaveCount(50);
    await expect(audit.first()).toContainText('audit-61');
    await expect(host.getByRole('alert')).toHaveCount(0);
    await older.click();
    await expect(audit).toHaveCount(61);
    expect(await visibleIds()).toEqual(Array.from({length:61},(_,i)=>61-i));
    await expect(older).toHaveCount(0);
    const result=await page.evaluate(()=>(window as unknown as {saAuditWindow:Controls}).saAuditWindow.results());
    expect(result.cursors).toEqual([6,8,10,12]);
    expect(result.calls.every(command=>['bots_list','superagent_list','superagent_tickets',
      'superagent_snapshot','superagent_source_thread_links','superagent_activity_page'].includes(command))).toBe(true);
  });
}


test('Demand inspector preserves native admitted Team identity across revisions without exposing paths', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-admission-history-test'; document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {admissionHistoryCalls:()=>string[]}).admissionHistoryCalls=()=>calls;
    const ticket={id:'frozen-ticket',orchestrationId:'team',objective:'Historical policy',
      state:'completed',revision:5,evidence:'recorded'};
    mountSuperagent(host,async(command) => {
      calls.push(command);
      if(command==='bots_list') return [
        {id:'lead',name:'Renamed Lead',paused:false},
        {id:'new-worker',name:'Replacement Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Updated Team',coordinatorBotId:'lead',workerBotId:'new-worker',
        enabled:false,policyRevision:5,
      }] as never;
      if(command==='superagent_tickets') return [ticket] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket,
        mandate:{actor:'operator',authorizationId:'frozen',policyRevision:2,
          projectId:'project-old',expiresAt:1800000000000,revoked:true,
          allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],
        currentTeamPolicyRevision:5,teamPolicyChangedSinceAdmission:true,
        admittedProfile:{policyRevision:2,capturedAt:1800000000000,members:[
          {role:'coordinator',position:0,botId:'lead',projectId:'project-old',
            provider:'codex',model:'original-lead-model',mode:'plan',reasoningEffort:'high',
            assignedSkillIds:[],projectPath:'/private/hidden-coordinator'},
          {role:'worker',position:0,botId:'former-worker',projectId:'project-old',
            provider:'claude',model:'original-worker-model',mode:'plan',reasoningEffort:'medium',
            assignedSkillIds:['verification'],workerSkillPrompt:{status:'unsupported'},projectPath:'/private/hidden-worker'},
        ]},
        finalizationGate:'not_pending',unresolvedExternalEffects:0,
      } as never;
      throw Error('Unexpected native call: '+command);
    });
  });
  const host=page.locator('#sa-admission-history-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const pane=host.getByRole('region',{name:'Admitted Team configuration'});
  await expect(pane).toContainText('Admitted policy revision 2');
  await expect(pane).toContainText('Current Team policy revision 5');
  await expect(pane).toContainText('Team policy changed after admission');
  await expect(pane).toContainText('Bot ID former-worker');
  await expect(pane).toContainText('Model original-worker-model');
  await expect(pane).toContainText('Assigned Skills (not invocation evidence): verification');
  await expect(pane).toContainText('Assigned Skill prompt delivery unsupported for this harness');
  await expect(pane).not.toContainText('Replacement Worker');
  await expect(host).not.toContainText('/private/hidden-worker');
  await expect(host).not.toContainText('/private/hidden-coordinator');
  const calls=await page.evaluate(() =>
    (window as unknown as {admissionHistoryCalls:()=>string[]}).admissionHistoryCalls());
  expect(calls.some(command=>/submit|dispatch|accept|effect|grant|reserve/.test(command))).toBe(false);
});


test('cross-Team native review rejection is evidence-bound, revision-guarded and never a Council pass', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-global-rejection-test';document.body.appendChild(host);
    type Mode='stale-first'|'stale-confirm'|'native-denied'|'valid';
    type Trace={command:string;args?:Record<string,unknown>};
    const trace:Trace[]=[];
    let mode:Mode='stale-first',reads=0;
    let decision={id:'human-review',orchestrationId:'team-b',objective:'Review release evidence',
      state:'waiting_approval',revision:7,updatedAt:2000,
      evidence:'Evidence <img src=x onerror=alert(1)> not executable'};
    let council={id:'council-review',orchestrationId:'team-a',objective:'Council pending',
      state:'waiting_review',revision:4,updatedAt:1000,evidence:'Council artifact A'};
    (window as unknown as {saGlobalReviewTest:{trace:Trace[];setMode:(next:Mode)=>void}})
      .saGlobalReviewTest={trace,setMode:next=>{mode=next;reads=0;}};
    mountSuperagent(host,async(command,args)=>{
      trace.push({command,args});
      if(command==='bots_list')return [
        {id:'lead',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Economy',coordinatorBotId:'lead',workerBotId:'worker',
          enabled:true,policyRevision:2},
        {id:'team-b',name:'Performance',coordinatorBotId:'lead',workerBotId:'worker',
          enabled:true,policyRevision:3},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_review_inbox')return [
        ...(decision.state==='waiting_approval'?[{...decision}]:[]),
        ...(council.state==='waiting_review'?[{...council}]:[]),
      ] as never;
      if(command==='superagent_snapshot'){
        if(args?.ticketId==='council-review')return {ticket:{...council},
          mandate:{actor:'operator',authorizationId:'manual',policyRevision:2,projectId:'project',
            expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
          finalizationGate:'council_required',assignments:[],activity:[]} as never;
        if(args?.ticketId!=='human-review')throw Error('Foreign Ticket read');
        reads++;
        const stale=mode==='stale-first'||(mode==='stale-confirm'&&reads>=2);
        return {ticket:{...decision,revision:decision.revision+(stale?1:0)},
          mandate:{actor:'operator',authorizationId:'manual',policyRevision:3,projectId:'project',
            expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
          assignments:[],activity:[]} as never;
      }
      if(command==='superagent_reject'){
        if(args?.ticketId===council.id){
          if(args?.expectedRevision!==council.revision||args?.reason!=='Correct Council artifact'||
              args?.continueIndependent!==undefined)throw Error('Unexpected Council rejection');
          council={...council,state:'blocked',revision:council.revision+1};
          return {...council} as never;
        }
        if(mode==='native-denied')throw Error('Native revision CAS denied');
        if(args?.ticketId!==decision.id||args?.expectedRevision!==decision.revision||
            args?.reason!=='Incorrect evidence')throw Error('Unexpected native rejection');
        decision={...decision,state:'blocked',revision:decision.revision+1};
        return {...decision} as never;
      }
      throw Error('Unexpected native operation: '+command);
    });
  });
  const host=page.locator('#sa-global-rejection-test');
  await host.getByRole('button',{name:'Review inbox',exact:true}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await expect(inbox.getByRole('button',{name:'Reject evidence'})).toHaveCount(1);
  await inbox.getByRole('button',{name:'Reject evidence'}).click();
  await expect(host.getByRole('alert')).toContainText('Native review decision changed');
  await expect(inbox.getByRole('form',{name:'Reject native Demand evidence'})).toHaveCount(0);
  await page.evaluate(()=>
    (window as unknown as {saGlobalReviewTest:{setMode:(next:string)=>void}})
      .saGlobalReviewTest.setMode('stale-confirm'));
  await inbox.getByRole('button',{name:'Reject evidence'}).click();
  const form=inbox.getByRole('form',{name:'Reject native Demand evidence'});
  await expect(form).toContainText('Performance');
  await expect(form).toContainText('Evidence <img src=x onerror=alert(1)> not executable');
  await expect(form.locator('img')).toHaveCount(0);
  await form.getByRole('textbox',{name:'Reason for rejecting evidence'}).fill('Incorrect evidence');
  await form.getByRole('button',{name:'Review rejection'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('alert')).toContainText('evidence changed before confirmation');
  let calls=await page.evaluate(()=>
    (window as unknown as {saGlobalReviewTest:{trace:{command:string}[]}})
      .saGlobalReviewTest.trace);
  expect(calls.some(item=>item.command==='superagent_reject')).toBe(false);
  await form.getByRole('button',{name:'Cancel rejection'}).click();
  await page.evaluate(()=>
    (window as unknown as {saGlobalReviewTest:{setMode:(next:string)=>void}})
      .saGlobalReviewTest.setMode('native-denied'));
  await inbox.getByRole('button',{name:'Reject evidence'}).click();
  await form.getByRole('textbox',{name:'Reason for rejecting evidence'}).fill('Incorrect evidence');
  await form.getByRole('button',{name:'Review rejection'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('alert')).toContainText('Native revision CAS denied');
  await expect(inbox.getByRole('button',{name:'Reject evidence'})).toHaveCount(1);
  await page.evaluate(()=>
    (window as unknown as {saGlobalReviewTest:{setMode:(next:string)=>void}})
      .saGlobalReviewTest.setMode('valid'));
  await inbox.getByRole('button',{name:'Reject evidence'}).click();
  await form.getByRole('textbox',{name:'Reason for rejecting evidence'}).fill('Incorrect evidence');
  const continueIndependent=form.getByRole('checkbox',{name:/Continue independent reviewed WorkItems/});
  await expect(continueIndependent).not.toBeChecked();
  await continueIndependent.check();
  await form.getByRole('button',{name:'Review rejection'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(inbox.getByRole('button',{name:'Reject evidence'})).toHaveCount(0);
  await expect(inbox).toContainText('Awaiting native Council (not approved)');
  await expect(host.getByRole('status').filter({hasText:'Native evidence rejection recorded'})).toBeVisible();
  calls=await page.evaluate(()=>
    (window as unknown as {saGlobalReviewTest:{trace:{command:string;args?:Record<string,unknown>}[]}})
      .saGlobalReviewTest.trace);
  expect(calls.filter(item=>item.command==='superagent_reject')).toHaveLength(2);
  expect(calls.filter(item=>item.command==='superagent_reject')[0]?.args?.continueIndependent).toBeUndefined();
  expect(calls.filter(item=>item.command==='superagent_reject')[1]?.args)
    .toMatchObject({ticketId:'human-review',expectedRevision:7,reason:'Incorrect evidence',continueIndependent:true});
  await inbox.getByRole('button',{name:'Request changes',exact:true}).click();
  await expect(form).toContainText('Council artifact A');
  await expect(form.getByRole('checkbox',{name:/Continue independent reviewed WorkItems/})).toHaveCount(0);
  await form.getByRole('textbox',{name:'Reason for rejecting evidence'}).fill('Correct Council artifact');
  await form.getByRole('button',{name:'Review rejection'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(inbox.getByRole('button',{name:'Request changes',exact:true})).toHaveCount(0);
  calls=await page.evaluate(()=>
    (window as unknown as {saGlobalReviewTest:{trace:{command:string;args?:Record<string,unknown>}[]}})
      .saGlobalReviewTest.trace);
  expect(calls.filter(item=>item.command==='superagent_reject')).toHaveLength(3);
  expect(calls.filter(item=>item.command==='superagent_reject')[2]?.args)
    .toMatchObject({ticketId:'council-review',expectedRevision:4,reason:'Correct Council artifact'});
  expect(calls.filter(item=>item.command==='superagent_reject')[2]?.args?.continueIndependent).toBeUndefined();
  expect(calls.some(item=>/superagent_accept|dispatch|effect_reserve|council_pass/.test(item.command)))
    .toBe(false);
});

test('cross-Team native human acceptance rechecks evidence and Council/effect gates', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-global-acceptance-test';
    document.body.appendChild(host);
    type Mode='stale-first'|'stale-confirm'|'council-required'|'effects-unresolved'|'native-denied'|'valid'|'partial'|
      'missing-gate-first'|'unknown-gate-first'|'missing-gate-confirm'|'unknown-gate-confirm';
    type Trace={command:string;args?:Record<string,unknown>};
    const trace:Trace[]=[];
    let mode:Mode='stale-first', reads=0;
    let decision={id:'human-review',orchestrationId:'team-b',
      objective:'Review durable evidence',state:'waiting_approval',
      revision:7,updatedAt:2000,
      evidence:'Evidence <img src=x onerror=alert(1)> is inert'};
    (window as unknown as {saGlobalAcceptTest:{trace:Trace[];setMode:(value:Mode)=>void}})
      .saGlobalAcceptTest={trace,setMode:value=>{
        mode=value;reads=0;
        if(value==='partial') decision={...decision,state:'waiting_approval',revision:decision.revision+1};
      }};
    mountSuperagent(host,async(command,args)=>{
      trace.push({command,args});
      if(command==='bots_list')return [
        {id:'lead',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-a',name:'Economy',coordinatorBotId:'lead',
          workerBotId:'worker',enabled:true,policyRevision:2},
        {id:'team-b',name:'Performance',coordinatorBotId:'lead',
          workerBotId:'worker',enabled:true,policyRevision:3},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_review_inbox')return [
        ...(decision.state==='waiting_approval'?[{...decision}]:[]),
        {id:'council-review',orchestrationId:'team-a',objective:'Council pending',
          state:'waiting_review',revision:4,updatedAt:1000},
      ] as never;
      if(command==='superagent_snapshot'){
        if(args?.ticketId!==decision.id)throw Error('Foreign Ticket read');
        reads++;
        const stale=mode==='stale-first'||(mode==='stale-confirm'&&reads>=2);
        const gateMissing=mode==='missing-gate-first'||(mode==='missing-gate-confirm'&&reads>=2);
        const gateUnknown=mode==='unknown-gate-first'||(mode==='unknown-gate-confirm'&&reads>=2);
        return {ticket:{...decision,revision:decision.revision+(stale?1:0)},
          mandate:{actor:'operator',authorizationId:'manual',policyRevision:3,
            projectId:'project',expiresAt:1800000000000,revoked:false,
            allowedTools:[],allowedSideEffects:false},
          assignments:[],activity:[],
          ...(gateMissing ? {} : {finalizationGate:gateUnknown?'future_native_gate':
            mode==='council-required'?'council_required':
            mode==='effects-unresolved'?'effects_unresolved':'native_recheck_required'}),
          ...(mode==='partial' ? {workItems:[
            {id:'root',ticketId:decision.id,requestKey:'root',parentId:null,summary:'First item',
              state:'planned',createdAt:1000,cancelledAt:null,assignmentId:'root-attempt'},
            {id:'child',ticketId:decision.id,requestKey:'child',parentId:'root',summary:'Next item',
              state:'planned',createdAt:1001,cancelledAt:null,assignmentId:null},
          ],truncatedWorkItems:false} : {}),
        } as never;
      }
      if(command==='superagent_accept'){
        if(mode==='native-denied')throw Error('Native mandate CAS denied');
        if((mode!=='valid'&&mode!=='partial')||args?.ticketId!==decision.id||
            args?.expectedRevision!==decision.revision)throw Error('Unexpected native acceptance');
        decision={...decision,state:mode==='partial'?'queued':'completed',revision:decision.revision+1};
        return {...decision} as never;
      }
      throw Error('Unexpected native operation: '+command);
    });
  });
  const host=page.locator('#sa-global-acceptance-test');
  await host.getByRole('button',{name:'Review inbox',exact:true}).click();
  const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await expect(inbox.getByRole('button',{name:'Accept evidence'})).toHaveCount(1);
  await inbox.getByRole('button',{name:'Accept evidence'}).click();
  await expect(host.getByRole('alert')).toContainText('Native review decision changed');
  await expect(inbox.getByRole('form',{name:'Accept native Demand evidence'})).toHaveCount(0);
  const setMode=async(mode:string)=>page.evaluate(value=>
    (window as unknown as {saGlobalAcceptTest:{setMode:(value:string)=>void}})
      .saGlobalAcceptTest.setMode(value),mode);
  await setMode('council-required');
  await inbox.getByRole('button',{name:'Accept evidence'}).click();
  await expect(host.getByRole('alert')).toContainText('Native finalization gate blocks');
  await setMode('effects-unresolved');
  await inbox.getByRole('button',{name:'Accept evidence'}).click();
  await expect(host.getByRole('alert')).toContainText('Native finalization gate blocks');
  const form=inbox.getByRole('form',{name:'Accept native Demand evidence'});
  for (const mode of ['missing-gate-first','unknown-gate-first']) {
    await setMode(mode);
    await inbox.getByRole('button',{name:'Accept evidence'}).click();
    await expect(host.getByRole('alert')).toContainText('Native finalization gate blocks');
    await expect(form).toHaveCount(0);
  }
  for (const mode of ['missing-gate-confirm','unknown-gate-confirm']) {
    await setMode(mode);
    await inbox.getByRole('button',{name:'Accept evidence'}).click();
    await form.getByRole('button',{name:'Review acceptance'}).click();
    await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
    await expect(host.getByRole('alert')).toContainText('Native finalization gate changed');
    await form.getByRole('button',{name:'Cancel acceptance'}).click();
  }
  await setMode('stale-confirm');
  await inbox.getByRole('button',{name:'Accept evidence'}).click();
  await expect(form).toContainText('Performance');
  await expect(form).toContainText('Evidence <img src=x onerror=alert(1)> is inert');
  await expect(form.locator('img')).toHaveCount(0);
  await form.getByRole('button',{name:'Review acceptance'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('alert')).toContainText('evidence changed before confirmation');
  let calls=await page.evaluate(()=>
    (window as unknown as {saGlobalAcceptTest:{trace:{command:string;args?:Record<string,unknown>}[]}}).saGlobalAcceptTest.trace);
  expect(calls.some(item=>item.command==='superagent_accept')).toBe(false);
  await form.getByRole('button',{name:'Cancel acceptance'}).click();
  await setMode('native-denied');
  await inbox.getByRole('button',{name:'Accept evidence'}).click();
  await form.getByRole('button',{name:'Review acceptance'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('alert')).toContainText('Native mandate CAS denied');
  await expect(inbox.getByRole('button',{name:'Accept evidence'})).toHaveCount(1);
  await setMode('valid');
  await inbox.getByRole('button',{name:'Accept evidence'}).click();
  await form.getByRole('button',{name:'Review acceptance'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(inbox.getByRole('button',{name:'Accept evidence'})).toHaveCount(0);
  await expect(inbox).toContainText('Awaiting native Council (not approved)');
  await expect(host.getByRole('status').filter({hasText:'Native human acceptance recorded'})).toBeVisible();
  calls=await page.evaluate(()=>
    (window as unknown as {saGlobalAcceptTest:{trace:{command:string;args?:Record<string,unknown>}[]}}).saGlobalAcceptTest.trace);
  expect(calls.filter(item=>item.command==='superagent_accept')).toHaveLength(2);
  expect(calls.filter(item=>item.command==='superagent_accept')[1]?.args)
    .toMatchObject({ticketId:'human-review',expectedRevision:7});
  expect(calls.some(item=>/superagent_reject|dispatch|effect_reserve|council_pass/.test(item.command)))
    .toBe(false);

  // Acceptance of one native item is not acceptance of the whole Demand.
  await setMode('partial');
  await inbox.getByRole('button',{name:'Refresh review inbox'}).click();
  await inbox.getByRole('button',{name:'Accept evidence'}).click();
  await form.getByRole('button',{name:'Review acceptance'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(inbox.getByRole('button',{name:'Accept evidence'})).toHaveCount(0);
  await expect(host.getByRole('status').filter({hasText:'WorkItems remain; dispatch the next ready item.'})).toBeVisible();
  calls=await page.evaluate(()=>
    (window as unknown as {saGlobalAcceptTest:{trace:{command:string;args?:Record<string,unknown>}[]}}).saGlobalAcceptTest.trace);
  expect(calls.filter(item=>item.command==='superagent_accept')).toHaveLength(3);
  expect(calls.some(item=>/dispatch|effect_reserve|council_pass/.test(item.command))).toBe(false);
});


test('Team directory uses durable native human and Council pending counts independently of paging', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-pending-counts';document.body.appendChild(host);
    const calls:string[]=[];(window as unknown as {saPendingCalls:string[]}).saPendingCalls=calls;
    mountSuperagent(host,async command=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'a',name:'Coordinator',paused:false},{id:'b',name:'Worker',paused:false}
      ] as never;
      if(command==='superagent_list')return [
        {id:'team-1',name:'Needs review',coordinatorBotId:'a',workerBotId:'b',enabled:false,
          policyRevision:1,ticketCount:260,runningCount:2,blockedCount:3,
          queuedCount:8,completedCount:40,needsAttentionCount:5,waitingApprovalCount:4,waitingReviewCount:2},
        {id:'team-2',name:'No reviews',coordinatorBotId:'a',workerBotId:'b',enabled:false,
          policyRevision:1,ticketCount:1,runningCount:0,blockedCount:0,
          queuedCount:0,completedCount:1,needsAttentionCount:0,waitingApprovalCount:0,waitingReviewCount:0},
      ] as never;
      if(command==='superagent_tickets')return [] as never;
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-pending-counts');
  await expect(host.locator('.sa-list .sa-review-counts')).toHaveText([
    '4 awaiting human approval · 2 awaiting Council (not approved)',
    '0 awaiting human approval · 0 awaiting Council (not approved)',
  ]);
  await expect(host.locator('.sa-list .sa-counts').first()).toContainText('260 tasks');
  await expect(host.locator('.sa-list .sa-attention-counts')).toHaveText([
    '5 needing attention','0 needing attention',
  ]);
  await expect(host.locator('.sa-list .sa-lifecycle-counts')).toHaveText([
    '8 queued · 40 completed','0 queued · 1 completed',
  ]);
  await host.getByRole('button',{name:'Review inbox',exact:true}).click();
  await expect(host.locator('.sa-list .sa-review-counts').first())
    .toContainText('2 awaiting Council (not approved)');
  const calls=await page.evaluate(()=> (window as unknown as {saPendingCalls:string[]}).saPendingCalls);
  expect(calls).toEqual(['bots_list','superagent_list','superagent_tickets']);
});


test('overlapping native Team refreshes cannot replace the newest directory with an older response',async ({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-refresh-order';document.body.appendChild(host);
    const first={id:'first',name:'First Team',coordinatorBotId:'coordinator',
      workerBotId:'worker',enabled:false,policyRevision:1};
    const second={...first,id:'second',name:'Second Team'};
    let listReads=0,releaseSlow:(()=>void)|undefined,completed=false;
    const mounted=mountSuperagent(host,async command=>{
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list'){
        listReads++;
        if(listReads===2){
          await new Promise<void>(resolve=>{releaseSlow=resolve;});
          return [first] as never;
        }
        return (listReads>=3?[first,second]:[first]) as never;
      }
      if(command==='superagent_tickets')return [] as never;
      throw Error('Unexpected native command '+command);
    });
    (window as unknown as {saRefreshControl:{
      queue:()=>void;hasSlow:()=>boolean;release:()=>void;completed:()=>boolean;
    }}).saRefreshControl={
      queue:()=>{void Promise.all([mounted.refresh(),mounted.refresh()])
        .then(()=>{completed=true;});},
      hasSlow:()=>Boolean(releaseSlow),
      release:()=>{if(!releaseSlow)throw Error('Slow native read not started');releaseSlow();},
      completed:()=>completed,
    };
  });
  const host=page.locator('#sa-refresh-order');
  await expect(host.locator('.sa-list .sa-item strong')).toHaveText('First Team');
  await page.evaluate(()=>(window as unknown as {saRefreshControl:{queue:()=>void}})
    .saRefreshControl.queue());
  await expect.poll(()=>page.evaluate(()=>
    (window as unknown as {saRefreshControl:{hasSlow:()=>boolean}})
      .saRefreshControl.hasSlow())).toBe(true);
  await page.evaluate(()=>(window as unknown as {saRefreshControl:{release:()=>void}})
    .saRefreshControl.release());
  await expect.poll(()=>page.evaluate(()=>
    (window as unknown as {saRefreshControl:{completed:()=>boolean}})
      .saRefreshControl.completed())).toBe(true);
  await expect(host.locator('.sa-list .sa-item strong')).toHaveText(['First Team','Second Team']);
});

test('native Team creation clears stale directory filters after creation is acknowledged',async ({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-create-filter';document.body.appendChild(host);
    const teams:Array<Record<string,unknown>>=[];
    const commands:string[]=[];
    (window as unknown as {saFilterCommands:string[]}).saFilterCommands=commands;
    mountSuperagent(host,async(command,args)=>{
      commands.push(command);
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [...teams] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_create'){
        const input=(args as {input:{name:string;coordinatorBotId:string;workerBotId:string}}).input;
        const created={...input,id:'new-team',enabled:false,policyRevision:1};
        teams.push(created);
        return created as never;
      }
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-create-filter');
  await expect(host.getByText('No orchestrations created.')).toBeVisible();
  await host.getByRole('searchbox',{name:'Search Teams'}).fill('not-this-team');
  await host.getByRole('combobox',{name:'Team status'}).selectOption('enabled');
  await host.getByRole('textbox',{name:'Name',exact:true}).fill('New Team');
  await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coordinator');
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'}).check();
  await host.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(host.locator('.sa-list .sa-item strong')).toHaveText('New Team');
  await expect(host.getByRole('searchbox',{name:'Search Teams'})).toHaveValue('');
  await expect(host.getByRole('combobox',{name:'Team status'})).toHaveValue('all');
  await expect(host.getByRole('button',{name:'Enable manual'})).toBeVisible();
  const calls=await page.evaluate(()=>
    (window as unknown as {saFilterCommands:string[]}).saFilterCommands);
  expect(calls.filter(command=>command==='superagent_create')).toHaveLength(1);
  expect(calls).not.toContain('superagent_submit');
});

test('creating a distinct Team after a delayed native ACK clears the previous Demand draft',async({page})=>{
  await page.route('**/__superagent_create_ack_fixture__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_create_ack_fixture__');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-create-scope';document.body.appendChild(host);
    const teams=[{id:'old-team',name:'Existing Team',enabled:false,policyRevision:1,
      coordinatorBotId:'coordinator',workerBotId:'worker'}];
    let writes=0;
    let release:()=>void=()=>{};
    const gate=new Promise<void>(resolve=>{release=resolve;});
    (window as unknown as {saCreateScope:{release:()=>void;writes:()=>number}}).saCreateScope=
      {release,writes:()=>writes};
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [...teams] as never;
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_create'){
        writes++;
        await gate;
        const input=args?.input as {name:string;coordinatorBotId:string;workerBotId:string};
        const created={...input,id:'new-team',enabled:false,policyRevision:1};
        teams.push(created);
        return created as never;
      }
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-create-scope');
  await expect(host.locator('.sa-list .sa-item strong')).toHaveText('Existing Team');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('textbox',{name:'Task objective'}).fill('Private draft for existing Team');
  await host.getByRole('combobox',{name:'Dispatch'}).selectOption('direct');
  await host.getByRole('button',{name:'Teams',exact:true}).click();
  await host.getByRole('textbox',{name:'Name',exact:true}).fill('New Team');
  await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coordinator');
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'}).check();
  await host.getByRole('button',{name:'Create disabled preset'}).click();
  await expect.poll(()=>page.evaluate(()=>
    (window as unknown as {saCreateScope:{writes:()=>number}}).saCreateScope.writes())).toBe(1);
  await expect(host).toHaveAttribute('aria-busy','true');
  // The acknowledged payload is already in flight. Editing these inputs while
  // native creation is pending would silently discard a second Team draft.
  await expect(host.getByRole('textbox',{name:'Name',exact:true})).toBeDisabled();
  await expect(host.getByRole('combobox',{name:'Coordinator'})).toBeDisabled();
  await expect(host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'})).toBeDisabled();
  await expect(host.getByRole('combobox',{name:'Example preset'})).toBeDisabled();
  await expect(host.getByRole('button',{name:'Create disabled preset'})).toBeDisabled();
  // Even a synthetic submit must remain owned by the pending workspace action.
  const propagated = await host.getByRole('button',{name:'Create disabled preset'}).evaluate(node => {
    const button = node as HTMLButtonElement;
    const form = button.form;
    if (!form || form.dataset.saForm !== 'create') throw Error('Missing native Team create form');
    // Dispatch the event itself: requestSubmit can skip the submit handler
    // when browser constraint validation changes while controls are disabled.
    return form.dispatchEvent(new SubmitEvent('submit',{
      bubbles:true,cancelable:true,submitter:button,
    }));
  });
  expect(propagated).toBe(false);
  await expect(host.getByRole('button',{name:'Create disabled preset'})).toBeDisabled();
  expect(await page.evaluate(()=>
    (window as unknown as {saCreateScope:{writes:()=>number}}).saCreateScope.writes())).toBe(1);
  await page.evaluate(()=>
    (window as unknown as {saCreateScope:{release:()=>void}}).saCreateScope.release());
  await expect(host.getByRole('region',{name:'Selected orchestration'})).toContainText('New Team');
  await expect(host.getByRole('textbox',{name:'Task objective'})).toHaveValue('');
  await expect(host.getByRole('combobox',{name:'Dispatch'})).toHaveValue('coordinated');
  await expect(host.getByRole('button',{name:'Dispatch manually'})).toBeDisabled();
  expect(await page.evaluate(()=>
    (window as unknown as {saCreateScope:{writes:()=>number}}).saCreateScope.writes())).toBe(1);
});

test('new Team ACK retries a stale directory read without duplicating creation',async({page})=>{
  // This is a mounted native-ACK contract test, not a full-shell journey.
  // Keep its original timeout and exact read/write counts independent of boot.
  await page.route('**/__superagent_team_ack__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_team_ack__');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-create-ack';document.body.appendChild(host);
    let reads=0,writes=0;
    let created:Record<string,unknown>|null=null;
    (window as unknown as {saCreateAckCounts:()=>{reads:number;writes:number}}).saCreateAckCounts=
      ()=>({reads,writes});
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list'){
        reads++;
        return (created && reads>=3 ? [created] : []) as never;
      }
      if(command==='superagent_tickets')return [] as never;
      if(command==='superagent_create'){
        writes++;
        const input=args?.input as {name:string;coordinatorBotId:string;workerBotId:string};
        created={...input,id:'verified-new-team',enabled:false,policyRevision:1};
        return created as never;
      }
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-create-ack');
  await expect(host.getByText('No orchestrations created.')).toBeVisible();
  await host.getByRole('textbox',{name:'Name',exact:true}).fill('Verified Team');
  await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coordinator');
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'}).check();
  await host.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(host.locator('.sa-list .sa-item strong')).toHaveText('Verified Team');
  await expect(host.getByRole('button',{name:'Demands / Runs'}))
    .toHaveAttribute('aria-current','page');
  const counts=await page.evaluate(()=>
    (window as unknown as {saCreateAckCounts:()=>{reads:number;writes:number}})
      .saCreateAckCounts());
  expect(counts).toEqual({reads:3,writes:1});
});

test('missing native Team after a successful ACK exposes an error without retrying the write',async({page})=>{
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-create-missing';document.body.appendChild(host);
    const commands:string[]=[];
    (window as unknown as {saMissingCommands:string[]}).saMissingCommands=commands;
    mountSuperagent(host,async(command,args)=>{
      commands.push(command);
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list'||command==='superagent_tickets')return [] as never;
      if(command==='superagent_create'){
        const input=args?.input as {name:string;coordinatorBotId:string;workerBotId:string};
        return {...input,id:'persisted-but-unlisted',enabled:false,policyRevision:1} as never;
      }
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-create-missing');
  await expect(host.getByText('No orchestrations created.')).toBeVisible();
  await host.getByRole('textbox',{name:'Name',exact:true}).fill('Unlisted Team');
  await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coordinator');
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'}).check();
  await host.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(host.getByRole('alert'))
    .toContainText('its disabled identity could not be verified');
  await expect(host.locator('.sa-list .sa-item strong')).toHaveCount(0);
  const commands=await page.evaluate(()=>
    (window as unknown as {saMissingCommands:string[]}).saMissingCommands);
  expect(commands.filter(command=>command==='superagent_create')).toHaveLength(1);
  expect(commands.filter(command=>command==='superagent_list')).toHaveLength(3);
});

for (const scenario of ['create-name', 'duplicate-id'] as const) {
  test('Team creation rejects an unrelated native ACK: ' + scenario, async ({page}) => {
    await page.route('**/__superagent_unrelated_team_ack__', route => route.fulfill({
      contentType:'text/html',body:'<!doctype html><html><body></body></html>',
    }));
    await page.goto('/__superagent_unrelated_team_ack__');
    await page.evaluate(async scenario => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div');host.id='sa-unrelated-team-ack';document.body.appendChild(host);
      const source={id:'source',name:'Existing Team',coordinatorBotId:'lead',
        workerBotId:'worker',enabled:false,policyRevision:7};
      const teams=scenario==='duplicate-id'?[source]:[];
      const calls:string[]=[];
      (window as unknown as {saUnrelatedAckCalls:string[]}).saUnrelatedAckCalls=calls;
      mountSuperagent(host,async(command,args)=>{
        calls.push(command);
        if(command==='bots_list')return [
          {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
        ] as never;
        // Native IPC returns a detached snapshot, not a live reference to the
        // backing store mutated by the following creation request.
        if(command==='superagent_list')return structuredClone(teams) as never;
        if(command==='superagent_tickets')return [] as never;
        if(command==='superagent_create'&&scenario==='create-name') {
          const input=args?.input as typeof source;
          const unrelated={...input,id:'unrelated-team',name:'Other Team',enabled:false,policyRevision:1};
          teams.push(unrelated);
          return unrelated as never;
        }
        if(command==='superagent_duplicate'&&scenario==='duplicate-id') {
          if(args?.sourceId!=='source'||args?.expectedRevision!==7||
              args?.name!=='Existing Team copy') throw Error('Incorrect native CAS input');
          return source as never;
        }
        throw Error('Unexpected native command '+command);
      });
    },scenario);
    const host=page.locator('#sa-unrelated-team-ack');
    await expect(host).toHaveAttribute('aria-busy','false');
    if(scenario==='create-name') {
      await host.getByRole('textbox',{name:'Name',exact:true}).fill('Requested Team');
      await host.getByRole('combobox',{name:'Coordinator'}).selectOption('lead');
      await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'}).check();
      await host.getByRole('button',{name:'Create disabled preset'}).click();
    }else{
      await host.getByRole('button',{name:'Duplicate as new Team'}).click();
      await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
        .getByRole('button',{name:'Confirm',exact:true}).click();
    }
    await expect(host.getByRole('alert')).toContainText('does not match the requested new disabled Team');
    await expect(host.getByRole('status').filter({hasText:'Disabled Team duplicated.'})).toHaveCount(0);
    await expect(host.locator('.sa-list .sa-item')).toHaveCount(scenario==='duplicate-id'?1:0);
    const calls=await page.evaluate(()=>(window as unknown as {saUnrelatedAckCalls:string[]}).saUnrelatedAckCalls);
    expect(calls.filter(command=>command==='superagent_create'||command==='superagent_duplicate'))
      .toEqual([scenario==='duplicate-id'?'superagent_duplicate':'superagent_create']);
    expect(calls.filter(command=>command==='superagent_list')).toHaveLength(1);
    expect(calls.every(command=>['bots_list','superagent_list','superagent_tickets',
      'superagent_create','superagent_duplicate'].includes(command))).toBe(true);
  });
}

for (const scenario of ['transient-revision', 'revision', 'name', 'project', 'missing-enabled'] as const) {
  test('native Team creation verifies the acknowledged policy: ' + scenario, async ({page}) => {
    await page.goto('/?bots=sample');
    await page.evaluate(async (scenario) => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div');
      host.id='sa-create-policy-drift'; document.body.appendChild(host);
      let reads=0,writes=0;
      let created:Record<string,unknown>|null=null;
      (window as unknown as {saCreatePolicyCounts:()=>{reads:number;writes:number}})
        .saCreatePolicyCounts=()=>({reads,writes});
      mountSuperagent(host,async(command,args)=>{
        if(command==='bots_list')return [
          {id:'coordinator',name:'Coordinator',paused:false},
          {id:'worker',name:'Worker',paused:false},
        ] as never;
        if(command==='superagent_list'){
          reads++;
          if(!created)return [] as never;
          const drift={...created};
          if(scenario==='revision'||(scenario==='transient-revision'&&reads===2))
            drift.policyRevision=2;
          if(scenario==='name')drift.name='Different Team';
          if(scenario==='project')drift.projectId='different-project';
          if(scenario==='missing-enabled')delete drift.enabled;
          return [drift] as never;
        }
        if(command==='superagent_tickets')return [] as never;
        if(command==='superagent_create'){
          writes++;
          const input=args?.input as {name:string;coordinatorBotId:string;workerBotId:string};
          created={...input,id:'created-team',enabled:false,policyRevision:1,projectId:'project'};
          return {...created} as never;
        }
        throw Error('Unexpected native command '+command);
      });
    },scenario);
    const host=page.locator('#sa-create-policy-drift');
    await expect(host).toHaveAttribute('aria-busy','false');
    await host.getByRole('textbox',{name:'Name',exact:true}).fill('Acknowledged Team');
    await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coordinator');
    await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Worker'}).check();
    await host.getByRole('button',{name:'Create disabled preset'}).click();
    if(scenario==='transient-revision'){
      await expect(host.getByRole('region',{name:'Selected orchestration'}))
        .toContainText('Policy revision 1');
      await expect(host.getByRole('region',{name:'Selected orchestration'}))
        .toContainText('Acknowledged Team');
    }else{
      await expect(host.getByRole('alert')).toContainText('its disabled identity could not be verified');
      await expect(host.getByRole('region',{name:'Selected orchestration'})).toHaveCount(0);
      await expect(host.getByRole('button',{name:'Enable manual'})).toHaveCount(0);
    }
    expect(await page.evaluate(()=>
      (window as unknown as {saCreatePolicyCounts:()=>{reads:number;writes:number}})
        .saCreatePolicyCounts())).toEqual({reads:3,writes:1});
  });
}

test('portable confirmation rejects a manifest changed after native preview',async({page})=>{
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-preview-bound';document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {saPreviewCommands:string[]}).saPreviewCommands=calls;
    mountSuperagent(host,async command=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [] as never;
      if(command==='superagent_manifest_preview')return {
        wouldCreate:['Reviewed Team'],unchanged:[],importedPresetsDisabled:true,
        reviewDigest:'a'.repeat(64),
      } as never;
      if(command==='superagent_manifest_import')throw Error('Unreviewed import reached native mutation.');
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-preview-bound');
  await host.getByRole('button',{name:'Portable configuration'}).click();
  const manifest=host.getByRole('textbox',{name:'Companion manifest JSON'});
  await manifest.fill('{"schemaVersion":1,"orchestrations":[]}');
  await host.getByRole('button',{name:'Preview import'}).click();
  await expect(host.getByRole('button',{name:'Confirm import'})).toBeVisible();
  await host.getByRole('button',{name:'Confirm import'}).click();
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toBeVisible();
  await manifest.fill('{"schemaVersion":1,"orchestrations":[{"name":"Changed"}]}');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('Manifest changed since preview');
  const calls=await page.evaluate(()=>
    (window as unknown as {saPreviewCommands:string[]}).saPreviewCommands);
  expect(calls.filter(command=>command==='superagent_manifest_preview')).toHaveLength(1);
  expect(calls).not.toContain('superagent_manifest_import');
});

test('portable preview invalidates a late response after editing the manifest', async({page})=>{
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-preview-race';
    document.body.appendChild(host);
    const commands:string[]=[];
    let completePreview:()=>void=()=>{};
    const release=new Promise<void>(resolve=>{completePreview=resolve;});
    (window as unknown as {saFinishPreview:()=>void}).saFinishPreview=completePreview;
    (window as unknown as {saPreviewRaceCommands:string[]}).saPreviewRaceCommands=commands;
    mountSuperagent(host,async command=>{
      commands.push(command);
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [] as never;
      if(command==='superagent_manifest_preview'){
        await release;
        return {wouldCreate:['Original Team'],unchanged:[],importedPresetsDisabled:true,
          reviewDigest:'a'.repeat(64)} as never;
      }
      if(command==='superagent_manifest_import')throw Error('Unreviewed manifest reached native import.');
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-preview-race');
  await host.getByRole('button',{name:'Portable configuration'}).click();
  const manifest=host.getByRole('textbox',{name:'Companion manifest JSON'});
  await manifest.fill('{"schemaVersion":1,"orchestrations":[]}');
  await host.getByRole('button',{name:'Preview import'}).click();
  await manifest.fill('{"schemaVersion":1,"orchestrations":[{"name":"Different"}]}');
  await page.evaluate(()=>(window as unknown as {saFinishPreview:()=>void}).saFinishPreview());
  await expect(host.getByRole('alert')).toContainText('Manifest changed during preview');
  await expect(host.getByRole('button',{name:'Confirm import'})).toHaveCount(0);
  const commands=await page.evaluate(()=>
    (window as unknown as {saPreviewRaceCommands:string[]}).saPreviewRaceCommands);
  expect(commands.filter(command=>command==='superagent_manifest_preview')).toHaveLength(1);
  expect(commands).not.toContain('superagent_manifest_import');
});

test('confirmed portable Team import forwards the current native-reviewed plan digest',async({page})=>{
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-reviewed-import';document.body.appendChild(host);
    const imports:Array<{document:unknown;confirmed:unknown;reviewDigest:unknown}>=[];
    (window as unknown as {saReviewedImports:typeof imports}).saReviewedImports=imports;
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [] as never;
      if(command==='superagent_manifest_preview')return {
        wouldCreate:['Reviewed Team'],unchanged:[],importedPresetsDisabled:true,
        reviewDigest:'f'.repeat(64),
      } as never;
      if(command==='superagent_manifest_import'){
        imports.push({document:args?.document,confirmed:args?.confirmed,
          reviewDigest:args?.reviewDigest});
        if(args?.reviewDigest!=='f'.repeat(64))throw Error('Native review identity missing.');
        return {created:['Reviewed Team'],unchanged:[]} as never;
      }
      throw Error('Unexpected native command '+command);
    });
  });
  const host=page.locator('#sa-reviewed-import');
  await host.getByRole('button',{name:'Portable configuration'}).click();
  const manifest=host.getByRole('textbox',{name:'Companion manifest JSON'});
  await manifest.fill('{"schemaVersion":1,"orchestrations":[]}');
  await host.getByRole('button',{name:'Preview import'}).click();
  await expect(host.getByRole('button',{name:'Confirm import'})).toBeVisible();
  await host.getByRole('button',{name:'Confirm import'}).click();
  await host.getByRole('alertdialog',{name:'Confirm orchestration action'})
    .getByRole('button',{name:'Confirm'}).click();
  await expect(host.getByRole('status').filter({hasText:'1 presets imported; 0 unchanged.'}))
    .toBeVisible();
  const received=await page.evaluate(()=>
    (window as unknown as {saReviewedImports:unknown[]}).saReviewedImports);
  expect(received).toEqual([{
    document:{schemaVersion:1,orchestrations:[]},
    confirmed:true,reviewDigest:'f'.repeat(64),
  }]);
});


test('Team attention badge opens a native pre-paginated four-state Demand scope without dispatch', async ({page}) => {
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-attention-nav';
    document.body.appendChild(host);
    const calls: Array<{command:string;args?:Record<string,unknown>}> = [];
    (window as unknown as {saAttentionCalls:typeof calls}).saAttentionCalls = calls;
    mountSuperagent(host, async (command,args) => {
      calls.push({command,args});
      if (command === 'bots_list') return [
        {id:'co',name:'Coordinator',paused:false},{id:'wo',name:'Worker',paused:false},
      ] as never;
      if (command === 'superagent_list') return [
        {id:'attention-team',name:'Repair Team',coordinatorBotId:'co',workerBotId:'wo',
          enabled:false,policyRevision:1,needsAttentionCount:4},
      ] as never;
      if (command === 'superagent_tickets') return [] as never;
      if (command === 'superagent_all_demands') {
        const query = args?.query as {orchestrationId?:string;stateFilter?:string} | undefined;
        if (query?.orchestrationId !== 'attention-team' ||
            query.stateFilter !== 'needs_attention') {
          throw Error('Unscoped native attention Demand request');
        }
        return ['blocked','failed','interrupted','inconclusive'].map((state,index) => ({
          id:'attention-'+index,orchestrationId:'attention-team',
          objective:'Repair '+state,state,revision:1,updatedAt:4000-index,
          projectId:'project',
        })) as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host = page.locator('#sa-attention-nav');
  await host.getByRole('button',{name:'Show Demands needing attention for Repair Team'}).click();
  const runs = host.getByRole('region',{name:'All Demands across Teams'});
  await expect(host.getByRole('button',{name:'Demands / Runs'})).toHaveAttribute('aria-current','page');
  await expect(runs.getByRole('combobox',{name:'Filter Demands by Team'})).toHaveValue('attention-team');
  await expect(runs.getByRole('combobox',{name:'Filter Demands by State'})).toHaveValue('needs_attention');
  await expect(runs).toContainText('4 native Demands loaded.');
  for (const state of ['blocked','failed','interrupted','inconclusive']) {
    await expect(runs).toContainText('Repair '+state);
  }
  const calls = await page.evaluate(() =>
    (window as unknown as {saAttentionCalls:Array<{command:string;args?:Record<string,unknown>}>})
      .saAttentionCalls);
  expect(calls.filter(item=>item.command==='superagent_all_demands')).toEqual([
    {command:'superagent_all_demands',
      args:{query:{limit:200,orchestrationId:'attention-team',stateFilter:'needs_attention'}}},
  ]);
  expect(calls.some(item=>/submit|dispatch|accept|grant|reserve|effect/.test(item.command)))
    .toBe(false);
});

test('Team directory activation uses native CAS without selecting or executing other Teams', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div');
    host.id = 'sa-team-directory-activation';
    document.body.appendChild(host);
    const teams = [
      {id:'team-a',name:'Routine Team',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:false,policyRevision:1,workerCount:1,reviewerCount:0},
      {id:'team-b',name:'Build Team',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:false,policyRevision:4,workerCount:1,reviewerCount:0},
      {id:'team-c',name:'Review Team',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:false,policyRevision:2,workerCount:1,reviewerCount:1,
        manualEnableBlocker:'Native Council admission not available'},
    ];
    const calls:Array<{command:string;args?:Record<string,unknown>}> = [];
    let rejectNext = false;
    (window as unknown as {
      saDirectoryActivationCalls:typeof calls;
      saDirectoryActivationReject:()=>void;
    }).saDirectoryActivationCalls = calls;
    (window as unknown as {saDirectoryActivationReject:()=>void})
      .saDirectoryActivationReject = () => { rejectNext = true; };
    mountSuperagent(host, async(command,args) => {
      calls.push({command,args});
      if(command === 'bots_list')return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command === 'superagent_list')return teams.map(team=>({...team})) as never;
      if(command === 'superagent_tickets')return [] as never;
      if(command === 'superagent_set_enabled'){
        if(rejectNext){rejectNext=false;throw Error('Native policy revision conflict');}
        const team = teams.find(item=>item.id === args?.orchestrationId);
        if(!team || args?.expectedRevision !== team.policyRevision ||
            args?.enabled === team.enabled)throw Error('Native policy revision conflict');
        team.enabled = args?.enabled === true;
        team.policyRevision++;
        return {...team} as never;
      }
      throw Error('Unexpected native command '+command);
    });
  });
  const host = page.locator('#sa-team-directory-activation');
  const enable = () => host.getByRole('button',{
    name:'Activate Build Team from Teams directory',
  });
  const disable = () => host.getByRole('button',{
    name:'Deactivate Build Team from Teams directory',
  });
  await expect(host.getByRole('button',{
    name:'Activate Review Team from Teams directory',
  })).toBeDisabled();
  await enable().click();
  await expect(host.getByRole('alertdialog')).toContainText('grants no tools or automatic tasks');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(disable()).toBeVisible();
  // The Teams workspace renders the selected Team as its overview;
  // 'Selected orchestration' is the separate Runs inspector.
  await expect(host.getByRole('region',{name:'Team overview'}))
    .toContainText('Routine Team');
  await disable().click();
  await expect(host.getByRole('alertdialog')).toContainText('Already applied external changes cannot be undone');
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(enable()).toBeVisible();
  await expect(host.getByRole('status').filter({hasText:'Native mandates were revoked'}))
    .toBeVisible();
  await enable().click();
  await page.evaluate(() => (window as unknown as {
    saDirectoryActivationReject:()=>void;
  }).saDirectoryActivationReject());
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('alert')).toContainText('Native policy revision conflict');
  await expect(enable()).toBeVisible();
  const calls=await page.evaluate(() => (window as unknown as {
    saDirectoryActivationCalls:Array<{command:string;args?:Record<string,unknown>}>;
  }).saDirectoryActivationCalls);
  expect(calls.filter(item=>item.command==='superagent_set_enabled').map(item=>item.args))
    .toEqual([
      {orchestrationId:'team-b',expectedRevision:4,enabled:true},
      {orchestrationId:'team-b',expectedRevision:5,enabled:false},
      {orchestrationId:'team-b',expectedRevision:6,enabled:true},
    ]);
  expect(calls.some(item=>/superagent_(submit|preflight|grant|dispatch|retry|stop|accept)/.test(item.command)))
    .toBe(false);
});

test('archive and restore use real native Demand commands, CAS and separate visibility views',async({page})=>{
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');host.id='sa-visibility-fixture';document.body.appendChild(host);
    const calls:string[]=[];
    (window as unknown as {saVisibilityCalls:string[]}).saVisibilityCalls=calls;
    let archived=false,revision=3;
    const team={id:'archive-team',name:'Archive Team',coordinatorBotId:'coordinator',
      workerBotId:'worker',enabled:false,policyRevision:1,workerCount:1,reviewerCount:0};
    const ticket=()=>({id:'demand-archive',orchestrationId:team.id,
      objective:'Keep durable history',state:'stopped',revision,evidence:null});
    mountSuperagent(host,async(command,args)=>{
      calls.push(command);
      if(command==='bots_list')return [
        {id:'coordinator',name:'Coordinator',paused:false},
        {id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list')return [team] as never;
      if(command==='superagent_tickets')return (archived?[]:[ticket()]) as never;
      if(command==='superagent_all_demands'){
        const query=args?.query as {archived?:boolean} | undefined;
        return (Boolean(query?.archived)===archived ? [{...ticket(),archived,
          updatedAt:1000+revision,projectId:'project-1'}] : []) as never;
      }
      if(command==='superagent_snapshot')return {
        ticket:ticket(),mandate:{actor:'local-user',authorizationId:'native-test',
          policyRevision:1,projectId:'project-1',expiresAt:9999999999999,
          revoked:true,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],
      } as never;
      if(command==='superagent_archive_demand'||command==='superagent_restore_demand'){
        if(args?.ticketId!=='demand-archive'||args?.expectedRevision!==revision)
          throw Error('Stale or cross-Demand visibility request');
        if((command==='superagent_archive_demand')===archived)
          throw Error('Unexpected visibility transition');
        archived=command==='superagent_archive_demand';revision++;
        return ticket() as never;
      }
      throw Error('Unexpected native command: '+command);
    });
  });
  const host=page.locator('#sa-visibility-fixture');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  const runs=host.getByRole('region',{name:'All Demands across Teams'});
  await runs.getByRole('button',{name:'Refresh all Teams'}).click();
  await expect(runs.getByRole('button',{name:'Delete Demand'})).toBeVisible();
  await runs.getByRole('button',{name:'Delete Demand'}).click();
  await expect(host.getByRole('alertdialog',{name:'Confirm orchestration action'}))
    .toContainText('durable Ticket, native chat, receipts and audit are retained');
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(runs.getByRole('button',{name:'Delete Demand'})).toHaveCount(0);
  await runs.getByRole('combobox',{name:'Filter Demands by Visibility'}).selectOption('archived');
  await expect(runs.getByRole('button',{name:'Restore Demand'})).toBeVisible();
  await runs.getByRole('button',{name:'Restore Demand'}).click();
  await host.getByRole('alertdialog').getByRole('button',{name:'Confirm'}).click();
  await expect(runs.getByRole('button',{name:'Restore Demand'})).toHaveCount(0);
  await runs.getByRole('combobox',{name:'Filter Demands by Visibility'}).selectOption('active');
  await expect(runs.getByRole('button',{name:'Delete Demand'})).toBeVisible();
  const calls=await page.evaluate(()=>
    (window as unknown as {saVisibilityCalls:string[]}).saVisibilityCalls);
  expect(calls.filter(name=>name==='superagent_archive_demand')).toHaveLength(1);
  expect(calls.filter(name=>name==='superagent_restore_demand')).toHaveLength(1);
  expect(calls).not.toContain('superagent_submit');
});

test('guided Team setup uses native disabled-Team creation and prevents early submission', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async () => {
    const {mountSuperagent} = await import('/src/superagent-ui.ts');
    const host = document.createElement('div'); host.id = 'sa-guided'; document.body.appendChild(host);
    const created: Array<Record<string,unknown>> = [];
    let writes = 0;
    (window as unknown as {guidedCreateCount:()=>number}).guidedCreateCount = () => writes;
    mountSuperagent(host, async (command,args) => {
      if (command === 'bots_list') return [
        {id:'coord',name:'Planner',paused:false},
        {id:'worker',name:'Developer',paused:false},
      ] as never;
      if (command === 'superagent_list') return [...created] as never;
      if (command === 'superagent_tickets') return [] as never;
      if (command === 'superagent_create') {
        writes++;
        const input = args?.input as Record<string,unknown>;
        const item = {...input,id:'guided-native-team',enabled:false,policyRevision:1,
          workerCount:1,reviewerCount:0};
        created.push(item);
        return item as never;
      }
      throw Error('Unexpected native command ' + command);
    });
  });
  const host = page.locator('#sa-guided');
  await host.getByRole('button',{name:'Guided team setup'}).click();
  await expect(host.getByRole('group',{name:'Purpose'})).toBeVisible();
  await expect(host.getByRole('group',{name:'People and bots'})).toBeHidden();
  await host.locator('form[data-sa-form="create"]').dispatchEvent('submit');
  expect(await page.evaluate(() => (window as unknown as {guidedCreateCount:()=>number})
    .guidedCreateCount())).toBe(0);
  await host.getByRole('textbox',{name:'Name',exact:true}).fill('Guided native Team');
  await host.getByRole('button',{name:'Next step'}).click();
  await expect(host.getByRole('group',{name:'People and bots'})).toBeVisible();
  await host.getByRole('combobox',{name:'Coordinator'}).selectOption('coord');
  await host.getByRole('group',{name:'Workers'}).getByRole('checkbox',{name:'Developer'}).check();
  await host.getByRole('button',{name:'Next step'}).click();
  await expect(host.getByRole('group',{name:'Skills and permissions'})).toContainText(
    'No tool, file, shell, MCP or GitHub write permission is granted here.');
  await host.getByRole('button',{name:'Next step'}).click();
  await expect(host.getByRole('group',{name:'Execution and review'})).toBeVisible();
  await host.getByRole('combobox',{name:'Maximum attempts per Demand'})
    .selectOption('3');
  await host.getByRole('combobox',{name:'Optimization strategy'}).selectOption('performance');
  await host.getByRole('button',{name:'Next step'}).click();
  await expect(host.getByRole('group',{name:'Preflight and Save'})).toContainText('Disabled / Off');
  await host.getByRole('button',{name:'Create disabled preset'}).click();
  await expect(host.locator('.sa-list .sa-item strong')).toHaveText('Guided native Team');
  expect(await page.evaluate(() => (window as unknown as {guidedCreateCount:()=>number})
    .guidedCreateCount())).toBe(1);
  await expect(host.getByRole('button',{name:'Demands / Runs'}))
    .toHaveAttribute('aria-current','page');
});


// IPC/UI contract only; native queue admission and restart are covered by
// authorized_plan_continuation_requires_human_acceptance_and_current_revision.
for (const demandState of ['queued','blocked'] as const) {
test(`Desktop ${demandState} reviewed plan dispatch requires explicit revision-bound confirmation`, async ({page}) => {
  // The full confirmation, cancellation and focus-return journey involves
  // multiple workspace renders. Use the suite's existing long-journey budget;
  // all assertions, including native request counts, remain unchanged.
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async (demandState) => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-desktop-plan-test';document.body.appendChild(host);
    const requests:Array<Record<string,unknown>>=[];
    let pendingDispatch:Record<string,unknown>|null=null;
    (window as unknown as {desktopPlanRequests:typeof requests}).desktopPlanRequests=requests;
    const ticket={id:'ticket',orchestrationId:'team',objective:'Inspect project',state:demandState,revision:3,evidence:null};
    mountSuperagent(host,async (command,args) => {
      if(command==='bots_list') return [
        {id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false},
      ] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Operator Plan Team',coordinatorBotId:'lead',workerBotId:'worker',
        enabled:true,policyRevision:1,
      }] as never;
      if(command==='superagent_tickets') return [ticket] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket,mandate:{actor:'local-user',authorizationId:'native-user-issued',
          policyRevision:1,projectId:'project',expiresAt:1900000000000,
          revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],
        workItems:[{id:'item-one',ticketId:'ticket',requestKey:'plan-one',parentId:null,
          summary:'Inspect root',state:'planned',createdAt:1800000000100,cancelledAt:null}],
        truncatedWorkItems:false,pendingDispatch,
      } as never;
      if(command==='superagent_dispatch_reviewed_plan') {
        const request=args as Record<string,unknown>;
        requests.push(request);
        pendingDispatch={id:'native-intent',...request,state:'pending',kind:demandState==='queued'?'coordinated':'retry'};
        return pendingDispatch as never;
      }
      if(command==='superagent_cancel_dispatch_request') {
        const request=args as Record<string,unknown>;
        requests.push(request);
        const cancelled={...pendingDispatch,state:'rejected',rejection:'cancelled by local operator'};
        pendingDispatch=null;
        return cancelled as never;
      }
      throw Error('Unexpected command: '+command);
    });
  }, demandState);
  const host=page.locator('#sa-desktop-plan-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const action=host.getByRole('button',{name:'Authorize sequential plan dispatch'});
  await action.click();
  const confirmation=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
  await expect(confirmation).toContainText('Each result still requires human acceptance');
  const requests=()=>page.evaluate(()=>
    (window as unknown as {desktopPlanRequests:Array<Record<string,unknown>>}).desktopPlanRequests);
  expect(await requests()).toHaveLength(0);
  await confirmation.getByRole('button',{name:'Cancel',exact:true}).click();
  expect(await requests()).toHaveLength(0);
  await expect(action).toBeFocused();
  await action.click();
  await confirmation.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host).toContainText('Reviewed read-only plan authorization recorded (pending)');
  const recorded=await requests();
  expect(recorded).toHaveLength(1);
  expect(recorded[0]).toMatchObject({ticketId:'ticket',expectedRevision:3});
  expect(typeof recorded[0].requestKey).toBe('string');
  await expect(action).toHaveCount(0);
  await expect(host.getByRole('region',{name:'Pending dispatch request'})).toContainText('Not admitted');
  const cancelDispatch=host.getByRole('button',{name:'Cancel pending dispatch'});
  await cancelDispatch.click();
  await confirmation.getByRole('button',{name:'Cancel',exact:true}).click();
  expect(await requests()).toHaveLength(1);
  await expect(cancelDispatch).toBeFocused();
  await cancelDispatch.click();
  await confirmation.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host).toContainText('Pending dispatch cancelled');
  expect(await requests()).toEqual([recorded[0],recorded[0]]);
  await expect(action).toBeVisible();
  if (demandState==='blocked') {
    const continuation=host.getByRole('button',{name:'Authorize plan with independent failure continuation'});
    await continuation.click();
    await expect(confirmation).toContainText('Failed items are never automatically retried or accepted');
    await confirmation.getByRole('button',{name:'Cancel',exact:true}).click();
    await expect(continuation).toBeFocused();
    expect(await requests()).toHaveLength(2);
    await continuation.click();
    await confirmation.getByRole('button',{name:'Confirm',exact:true}).click();
    await expect(host).toContainText('Reviewed read-only plan authorization recorded (pending)');
    const optedIn=await requests();
    expect(optedIn).toHaveLength(3);
    expect(optedIn[2]).toMatchObject({ticketId:'ticket',expectedRevision:3,continueIndependentOnFailure:true});
    expect(optedIn[2].requestKey).not.toBe(recorded[0].requestKey);
  }
});
}

test('Desktop selected WorkItem retry is exact, confirmed, and cancellable through native receipts', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/?bots=sample');
  await page.evaluate(async()=>{
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-selected-retry-test'; document.body.appendChild(host);
    const requests:Array<Record<string,unknown>>=[];
    (window as unknown as {selectedRetryRequests:typeof requests}).selectedRetryRequests=requests;
    const ticket={id:'ticket',orchestrationId:'team',objective:'Inspect project',state:'blocked',revision:5,evidence:null};
    let pendingDispatch:Record<string,unknown>|null=null;
    mountSuperagent(host,async(command,args)=>{
      if(command==='bots_list') return [{id:'lead',name:'Lead',paused:false},{id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{
        id:'team',name:'Retry Team',coordinatorBotId:'lead',workerBotId:'worker',enabled:true,policyRevision:1,
      }] as never;
      if(command==='superagent_tickets') return [ticket] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {
        ticket,mandate:{actor:'local-user',authorizationId:'native',policyRevision:1,projectId:'project',
          expiresAt:1900000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[],truncatedWorkItems:false,pendingDispatch,
        workItems:['first','second'].map((id,index)=>({
          id,ticketId:'ticket',requestKey:'plan-'+id,parentId:null,summary:'Inspect '+id,state:'planned',
          createdAt:1800000000100+index,cancelledAt:null,assignmentId:'attempt-'+id,assignmentState:'failed',
        })),
      } as never;
      if(command==='superagent_dispatch_reviewed_plan') {
        const request=args as Record<string,unknown>;
        requests.push(request);
        pendingDispatch={id:'intent',ticketId:request.ticketId,expectedRevision:request.expectedRevision,
          requestKey:'plan-retry.'+request.requestKey,state:'pending',kind:'retry'};
        return pendingDispatch as never;
      }
      if(command==='superagent_cancel_dispatch_request') {
        requests.push(args as Record<string,unknown>);
        const cancelled={...pendingDispatch,state:'rejected',rejection:'cancelled by local operator'};
        pendingDispatch=null;
        return cancelled as never;
      }
      throw Error('Unexpected command: '+command);
    });
  });
  const host=page.locator('#sa-selected-retry-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const action=host.getByRole('listitem').filter({hasText:'Inspect second'}).getByRole('button',{name:'Retry this WorkItem'});
  await action.click();
  const confirmation=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
  await expect(confirmation).toContainText('Inspect second');
  await expect(confirmation).toContainText('exact previous native attempt');
  const requests=()=>page.evaluate(()=>(window as unknown as {selectedRetryRequests:Array<Record<string,unknown>>}).selectedRetryRequests);
  expect(await requests()).toHaveLength(0);
  await confirmation.getByRole('button',{name:'Cancel',exact:true}).click();
  await expect(action).toBeFocused();
  expect(await requests()).toHaveLength(0);
  await action.click();
  await confirmation.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host.getByRole('region',{name:'Pending dispatch request'})).toContainText('Not admitted');
  const recorded=await requests();
  expect(recorded).toHaveLength(1);
  expect(recorded[0]).toMatchObject({ticketId:'ticket',expectedRevision:5,retryAssignmentId:'attempt-second'});
  await expect(action).toHaveCount(0);
  await host.getByRole('button',{name:'Cancel pending dispatch'}).click();
  await confirmation.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host).toContainText('Pending dispatch cancelled');
  expect((await requests())[1]).toEqual({ticketId:'ticket',expectedRevision:5,requestKey:'plan-retry.'+recorded[0].requestKey});
  await expect(action).toBeVisible();
});


for (const failedRefresh of [false,true]) for (const rejectRetiredRecovery of [false,true]) {
  test('native recovery refresh retires a held ' + (rejectRetiredRecovery ? 'failure' : 'success') +
    ' after a ' + (failedRefresh ? 'failed' : 'successful') + ' directory read', async ({page}) => {
    await page.route('**/__superagent_recovery_refresh_fixture__', route => route.fulfill({
      contentType:'text/html',body:'<!doctype html><html><body></body></html>',
    }));
    await page.goto('/__superagent_recovery_refresh_fixture__');
    await page.evaluate(async ({failedRefresh,rejectRetiredRecovery}) => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div');
      host.id='sa-retired-recovery-test'; document.body.appendChild(host);
      let held=false, reads=0, refreshing=false;
      let release:()=>void=()=>{};
      const seen:string[]=[];
      const row={id:'ticket',orchestrationId:'team',objective:'Recover orphan',
        state:'running',revision:7,evidence:null};
      const ui=mountSuperagent(host, async(command,args)=>{
        seen.push(command);
        if(command==='bots_list') return [{id:'router',name:'Router',paused:false},
          {id:'worker',name:'Worker',paused:false}] as never;
        if(command==='superagent_list') {
          if(refreshing && failedRefresh) throw Error('New recovery directory read failed.');
          return [{id:'team',name:'Recovery Team',coordinatorBotId:'router',
            workerBotId:'worker',enabled:true,policyRevision:2}] as never;
        }
        if(command==='superagent_tickets') return [row] as never;
        if(command==='superagent_recovery_status') {
          if(args?.ticketId!=='ticket' || args?.orchestrationId!=='team' ||
              args?.expectedRevision!==7) throw Error('Wrong recovery scope');
          const first=++reads===1;
          if(first) {
            await new Promise<void>(resolve=>{release=resolve;held=true;});
            if(rejectRetiredRecovery) throw Error('Retired recovery IPC failure.');
          }
          return {ticketId:'ticket',orchestrationId:'team',revision:7,state:'running',
            action:first?'expired':null,
            recovery:{observationalOnly:true,automaticReplayAllowed:false}} as never;
        }
        throw Error('Unexpected native command: '+command);
      });
      Object.assign(window,{saRecoveryHeld:()=>held,saReleaseRecovery:()=>release(),
        saRefreshRecovery:async(fail:boolean)=>{refreshing=fail;try{await ui.refresh();}finally{refreshing=false;}},
        saRecoveryCalls:()=>seen});
    },{failedRefresh,rejectRetiredRecovery});
    type Controls={saRecoveryHeld:()=>boolean;saReleaseRecovery:()=>void;
      saRefreshRecovery:(fail:boolean)=>Promise<void>;saRecoveryCalls:()=>string[]};
    const host=page.locator('#sa-retired-recovery-test');
    await host.getByRole('button',{name:'Demands / Runs'}).click();
    const inspect=host.getByRole('button',{name:'Inspect assignment recovery'});
    const region=host.getByRole('region',{name:'Native assignment recovery'});
    await inspect.click();
    await page.waitForFunction(()=>(window as unknown as Controls).saRecoveryHeld());
    await page.evaluate(fail=>(window as unknown as Controls).saRefreshRecovery(fail),failedRefresh);
    await page.evaluate(()=>(window as unknown as Controls).saReleaseRecovery());
    await expect(host).toHaveAttribute('aria-busy','false');
    await expect(region).toHaveCount(0);
    await expect(host.getByRole('button',{name:'Quarantine native assignment fault'})).toHaveCount(0);
    await expect(host).not.toContainText('Retired recovery IPC failure.');
    if(failedRefresh) {
      await expect(host.getByRole('alert')).toContainText('New recovery directory read failed.');
      await page.evaluate(()=>(window as unknown as Controls).saRefreshRecovery(false));
    }
    await inspect.click();
    await expect(region).toContainText('No supported native assignment quarantine');
    await expect(host.getByRole('button',{name:'Quarantine native assignment fault'})).toHaveCount(0);
    const seen=await page.evaluate(()=>(window as unknown as Controls).saRecoveryCalls());
    expect(seen.filter(command=>command==='superagent_recovery_status')).toHaveLength(2);
    expect(seen.every(command=>['bots_list','superagent_list','superagent_tickets',
      'superagent_recovery_status'].includes(command))).toBe(true);
  });
}

for (const fault of ['inactive_orphan','revoked_authority'] as const) {
test(`Desktop ${fault} recovery uses exact native revision and requires confirmation`, async ({page}) => {
  await page.route('**/__superagent_assignment_recovery_fixture__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_assignment_recovery_fixture__');
  await page.evaluate(async (fault) => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div');
    host.id='sa-assignment-recovery-test'; document.body.appendChild(host);
    let repaired=false;
    const writes:unknown[]=[];
    const row=()=>({id:'ticket',orchestrationId:'team',objective:'Recover orphan',
      state:repaired?'interrupted':fault==='inactive_orphan'?'waiting_approval':'running',revision:repaired?8:7,evidence:null});
    mountSuperagent(host, async(command,args)=>{
      if(command==='bots_list')return [{id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list')return [{id:'team',name:'Recovery Team',
        coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:2}] as never;
      if(command==='superagent_tickets')return [row()] as never;
      if(command==='superagent_recovery_status') {
        if(args?.ticketId!=='ticket' || args?.orchestrationId!=='team' ||
            args?.expectedRevision!==row().revision)throw Error('Wrong recovery scope');
        return {ticketId:'ticket',orchestrationId:'team',revision:row().revision,
          state:row().state,action:repaired?null:fault,
          recovery:{observationalOnly:true,automaticReplayAllowed:false}} as never;
      }
      if(command==='superagent_quarantine_assignment_fault') {
        writes.push(args);
        if(args?.ticketId!=='ticket' || args?.orchestrationId!=='team' ||
            args?.expectedRevision!==7 || args?.action!==fault || repaired)
          throw Error('Wrong quarantine authority');
        repaired=true;
        return {ticketId:'ticket',orchestrationId:'team',revision:8,state:'interrupted',
          action:fault,providerStoppedByCommand:false,liveProviderState:'unknown',
          externalEffectReplayAllowed:false,quarantinedAssignments:1,pendingEffectsMarkedUncertain:1} as never;
      }
      throw Error('Unexpected native command: '+command);
    });
    (window as unknown as {saRecoveryWrites:()=>unknown[]}).saRecoveryWrites=()=>writes;
  }, fault);
  const host=page.locator('#sa-assignment-recovery-test');
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'Inspect assignment recovery'}).click();
  const region=host.getByRole('region',{name:'Native assignment recovery'});
  await expect(region).toContainText(fault==='inactive_orphan' ? 'Non-running Demand retains an orphaned assignment' : 'Running Demand lost its native execution authority');
  await region.getByRole('button',{name:'Quarantine native assignment fault'}).click();
  await expect(host.getByRole('alertdialog')).toContainText('does not verify provider stop');
  await host.getByRole('button',{name:'Cancel',exact:true}).click();
  expect(await page.evaluate(()=>(window as unknown as {saRecoveryWrites:()=>unknown[]}).saRecoveryWrites())).toEqual([]);
  await region.getByRole('button',{name:'Quarantine native assignment fault'}).click();
  await host.getByRole('button',{name:'Confirm',exact:true}).click();
  await expect(host).toContainText('Native assignment fault quarantined');
  await expect(host.getByRole('button',{name:'Quarantine native assignment fault'})).toHaveCount(0);
  await host.getByRole('button',{name:'Inspect assignment recovery'}).click();
  await expect(region).toContainText('No supported native assignment quarantine');
  expect(await page.evaluate(()=>(window as unknown as {saRecoveryWrites:()=>unknown[]}).saRecoveryWrites())).toEqual([
    {ticketId:'ticket',orchestrationId:'team',expectedRevision:7,action:fault},
  ]);
});
}


test('failed native Ticket refresh retires evidence and human decisions until exact rehydration', async ({page}) => {
  test.setTimeout(60_000);
  await page.route('**/__superagent_ticket_refresh_fixture__', route => route.fulfill({
    contentType:'text/html',body:'<!doctype html><html><body></body></html>',
  }));
  await page.goto('/__superagent_ticket_refresh_fixture__');
  await page.evaluate(async () => {
    const {mountSuperagent}=await import('/src/superagent-ui.ts');
    const host=document.createElement('div'); host.id='sa-ticket-refresh-test'; document.body.appendChild(host);
    const calls:string[]=[];
    let failure='',revision=3;
    const ticket=()=>({id:'refresh-ticket',orchestrationId:'refresh-team',
      objective:'Inspect native evidence',state:'waiting_approval',revision,evidence:'Native evidence '+revision});
    const audit=()=>({id:revision,kind:'revision_observed',detail:'Native refresh evidence at revision '+revision,
      at:1800000000000+revision});
    const mounted=mountSuperagent(host,async command=>{
      calls.push(command);
      if(command===failure) throw Error('Native refresh unavailable: '+command);
      if(command==='bots_list') return [{id:'router',name:'Router',paused:false},
        {id:'worker',name:'Worker',paused:false}] as never;
      if(command==='superagent_list') return [{id:'refresh-team',name:'Refresh Team',
        coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:1}] as never;
      if(command==='superagent_tickets') return [ticket()] as never;
      if(command==='superagent_source_thread_links') return [] as never;
      if(command==='superagent_snapshot') return {ticket:ticket(),
        mandate:{actor:'operator',authorizationId:'manual',policyRevision:1,
          projectId:'fixture',expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
        assignments:[],activity:[audit()],timeline:[{at:audit().at,key:'audit:'+audit().id,
          label:audit().kind,detail:audit().detail,assignmentId:null}]} as never;
      throw Error('Unexpected command: '+command);
    });
    (window as unknown as {saTicketRefresh:{refresh:(command:string)=>Promise<void>;calls:()=>string[]}}).saTicketRefresh={
      refresh:async command=>{
        failure=command;
        if(!command) revision++;
        try { await mounted.refresh(); } finally { failure=''; }
      },
      calls:()=>calls,
    };
  });
  const host=page.locator('#sa-ticket-refresh-test');
  const accept=host.locator('[data-sa-accept="refresh-ticket"]');
  const reject=host.locator('[data-sa-reject="refresh-ticket"]');
  const evidence=host.getByRole('region',{name:'Ticket evidence'});
  const confirmation=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
  const refresh=(command:string)=>page.evaluate(value=>
    (window as unknown as {saTicketRefresh:{refresh:(command:string)=>Promise<void>}})
      .saTicketRefresh.refresh(value),command);
  await host.getByRole('button',{name:'Demands / Runs'}).click();
  await host.getByRole('button',{name:'View evidence'}).click();
  const expectRevision=async(revision:number)=>{
    await expect(evidence.getByText('refresh-ticket',{exact:true})).toBeVisible();
    await expect(evidence.getByText('waiting_approval / '+revision,{exact:true})).toBeVisible();
    await expect(evidence.getByRole('region',{name:'Task timeline'}))
      .toContainText('Native refresh evidence at revision '+revision);
  };
  await expectRevision(3);
  let revision=3;
  for(const command of ['bots_list','superagent_list','superagent_tickets','superagent_snapshot','superagent_source_thread_links']){
    await accept.click();
    await expect(confirmation).toBeVisible();
    await refresh(command);
    await expect(host.getByRole('alert')).toContainText('Native refresh unavailable: '+command);
    await expect(accept).toHaveCount(0);
    await expect(reject).toHaveCount(0);
    await expect(host.locator('[data-sa-stop="refresh-ticket"]')).toHaveCount(0);
    await expect(evidence).toHaveCount(0);
    await expect(confirmation).toHaveCount(0);
    await refresh('');
    revision++;
    await expect(accept).toBeVisible();
    await expectRevision(revision);
    await expect(confirmation).toHaveCount(0);
  }
  await reject.click();
  await expect(host.locator('form[data-sa-form="reject"]')).toBeVisible();
  await refresh('superagent_list');
  await expect(host.locator('form[data-sa-form="reject"]')).toHaveCount(0);
  await refresh('');
  await expectRevision(revision+1);
  await expect(host.locator('form[data-sa-form="reject"]')).toHaveCount(0);
  const calls=await page.evaluate(()=>
    (window as unknown as {saTicketRefresh:{calls:()=>string[]}}).saTicketRefresh.calls());
  expect(calls.some(command=>/superagent_(accept|reject|stop|dispatch|retry)/.test(command))).toBe(false);
});

for (const scenario of ['late-success', 'late-failure', 'failed-refresh'] as const) {
  test('superseded Ticket inspector cannot restore old native evidence: '+scenario, async ({page}) => {
    await page.route('**/__superagent_ticket_race_fixture__', route => route.fulfill({
      contentType:'text/html',body:'<!doctype html><html><body></body></html>',
    }));
    await page.goto('/__superagent_ticket_race_fixture__');
    await page.evaluate(async () => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div'); host.id='sa-ticket-race-test'; document.body.appendChild(host);
      const calls:string[]=[];
      let revision=3, failure='', holdNext=false;
      let release:((rejectOld:boolean)=>void)|null=null;
      const ticket=()=>({id:'race-ticket',orchestrationId:'race-team',objective:'Inspect native evidence',
        state:'waiting_approval',revision,evidence:'Native evidence '+revision});
      const mounted=mountSuperagent(host,async (command,args)=>{
        calls.push(command);
        if(command===failure) throw Error('Native refresh unavailable: '+command);
        if(command==='bots_list') return [{id:'router',name:'Router',paused:false},
          {id:'worker',name:'Worker',paused:false}] as never;
        if(command==='superagent_list') return [{id:'race-team',name:'Race Team',
          coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:1}] as never;
        if(command==='superagent_tickets') return [ticket()] as never;
        if(command==='superagent_source_thread_links') {
          if(args?.ticketId!=='race-ticket') throw Error('Wrong source thread identity');
          return [{ticketId:'race-ticket',sourceId:'source',repository:'example/repo',
            subjectKey:'issue:'+revision}] as never;
        }
        if(command==='superagent_snapshot') {
          if(args?.ticketId!=='race-ticket') throw Error('Wrong Ticket identity');
          const audit={id:revision,kind:'revision_observed',detail:'Race evidence at revision '+revision,
            at:1800000000000+revision};
          const snapshot={ticket:ticket(),mandate:{actor:'operator',authorizationId:'manual',policyRevision:1,
            projectId:'fixture',expiresAt:1800000000000,revoked:false,allowedTools:[],allowedSideEffects:false},
            assignments:[],activity:[audit],timeline:[{at:audit.at,key:'audit:'+audit.id,
              label:audit.kind,detail:audit.detail,assignmentId:null}]};
          if(holdNext) {
            holdNext=false;
            await new Promise<void>((resolve,reject)=>{
              release=rejectOld=>{release=null; if(rejectOld) reject(Error('Superseded inspector unavailable')); else resolve();};
            });
          }
          return snapshot as never;
        }
        throw Error('Unexpected command: '+command);
      });
      (window as unknown as {saTicketRace:unknown}).saTicketRace={
        hold:()=>{holdNext=true;}, held:()=>release!==null,
        release:(rejectOld:boolean)=>release?.(rejectOld),
        refresh:async (command:string)=>{
          revision++; failure=command;
          try {await mounted.refresh();} finally {failure='';}
        }, calls:()=>calls,
      };
    });
    type Controls={hold:()=>void;held:()=>boolean;release:(rejectOld:boolean)=>void;
      refresh:(command:string)=>Promise<void>;calls:()=>string[]};
    const host=page.locator('#sa-ticket-race-test');
    const evidence=host.getByRole('region',{name:'Ticket evidence'});
    const accept=host.locator('[data-sa-accept="race-ticket"]');
    const reject=host.locator('[data-sa-reject="race-ticket"]');
    const confirm=host.getByRole('alertdialog',{name:'Confirm orchestration action'});
    const refresh=(command:string)=>page.evaluate(value=>
      (window as unknown as {saTicketRace:Controls}).saTicketRace.refresh(value),command);
    await host.getByRole('button',{name:'Demands / Runs'}).click();
    await expect(host.getByRole('button',{name:'View evidence'})).toBeVisible();
    await page.evaluate(()=>(window as unknown as {saTicketRace:Controls}).saTicketRace.hold());
    await host.getByRole('button',{name:'View evidence'}).click();
    try {
      await expect.poll(()=>page.evaluate(()=>(window as unknown as {saTicketRace:Controls}).saTicketRace.held())).toBe(true);
      await refresh(scenario==='failed-refresh'?'superagent_source_thread_links':'');
      await expect(host).toHaveAttribute('aria-busy','true');
      await expect(confirm).toHaveCount(0);
      if(scenario==='failed-refresh') {
        await expect(host.getByRole('alert')).toContainText('Native refresh unavailable: superagent_source_thread_links');
        await expect(evidence).toHaveCount(0);
        await expect(accept).toHaveCount(0);
        await expect(reject).toHaveCount(0);
        await expect(host.locator('[data-sa-stop="race-ticket"]')).toHaveCount(0);
      } else {
        await expect(evidence.getByText('race-ticket',{exact:true})).toBeVisible();
        await expect(evidence.getByText('waiting_approval / 4',{exact:true})).toBeVisible();
        await expect(accept).toBeDisabled();
      }
    } finally {
      await page.evaluate(rejectOld=>(window as unknown as {saTicketRace:Controls}).saTicketRace.release(rejectOld),scenario==='late-failure');
    }
    await expect(host).toHaveAttribute('aria-busy','false');
    await expect(confirm).toHaveCount(0);
    const expectRevision=async (revision:number)=>{
      await expect(evidence.getByText('race-ticket',{exact:true})).toBeVisible();
      await expect(evidence.getByText('waiting_approval / '+revision,{exact:true})).toBeVisible();
      await expect(evidence.getByRole('region',{name:'Task timeline'})).toContainText('Race evidence at revision '+revision);
      await expect(evidence.getByRole('region',{name:'Task timeline'})).not.toContainText('Race evidence at revision 3');
      await expect(evidence).toContainText('example/repo / issue:'+revision);
      await expect(evidence).not.toContainText('example/repo / issue:3');
    };
    if(scenario==='failed-refresh') {
      await expect(host.getByRole('alert')).toContainText('Native refresh unavailable: superagent_source_thread_links');
      await expect(accept).toHaveCount(0);
      await expect(reject).toHaveCount(0);
      await expect(host.locator('[data-sa-stop="race-ticket"]')).toHaveCount(0);
      await expect(evidence).toHaveCount(0);
      await refresh('');
      await expectRevision(5);
    } else {
      await expect(host.getByRole('alert')).toHaveCount(0);
      await expectRevision(4);
    }
    await expect(accept).toBeVisible();
    await expect(confirm).toHaveCount(0);
    const calls=await page.evaluate(()=>(window as unknown as {saTicketRace:Controls}).saTicketRace.calls());
    expect(calls.every(command=>['bots_list','superagent_list','superagent_tickets',
      'superagent_snapshot','superagent_source_thread_links'].includes(command))).toBe(true);
  });
}

for (const scenario of ['late-page', 'late-error', 'failed-refresh'] as const) {
  test('superseded cross-Team review page stays retired: '+scenario, async ({page}) => {
    await page.route('**/__superagent_review_race_fixture__', route => route.fulfill({
      contentType:'text/html',body:'<!doctype html><html><body></body></html>',
    }));
    await page.goto('/__superagent_review_race_fixture__');
    await page.evaluate(async () => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div'); host.id='sa-review-race'; document.body.appendChild(host);
      let revision=3, holdNext=true, failure='';
      let release:((rejectOld:boolean)=>void)|null=null;
      const calls:string[]=[];
      const mounted=mountSuperagent(host, async command => {
        calls.push(command);
        if(command===failure) throw Error('Native review refresh unavailable: '+command);
        if(command==='bots_list') return [{id:'router',name:'Router',paused:false},
          {id:'worker',name:'Worker',paused:false}] as never;
        if(command==='superagent_list') return [{id:'race-team',name:'Race Team',
          coordinatorBotId:'router',workerBotId:'worker',enabled:true,policyRevision:1}] as never;
        if(command==='superagent_tickets') return [] as never;
        if(command==='superagent_review_inbox') {
          const rows=[{id:'review-ticket',orchestrationId:'race-team',
            objective:'Review evidence at revision '+revision,state:'waiting_approval',
            revision,updatedAt:1800000000000+revision}];
          if(holdNext) {
            holdNext=false;
            await new Promise<void>((resolve,reject)=>{
              release=rejectOld=>{release=null; if(rejectOld) reject(Error('Superseded review unavailable')); else resolve();};
            });
          }
          return rows as never;
        }
        throw Error('Unexpected command: '+command);
      });
      (window as unknown as {saReviewRace:unknown}).saReviewRace={
        held:()=>release!==null,release:(rejectOld:boolean)=>release?.(rejectOld),
        refresh:async(command:string)=>{
          revision++; failure=command;
          try {await mounted.refresh();} finally {failure='';}
        },calls:()=>calls,
      };
    });
    type Controls={held:()=>boolean;release:(rejectOld:boolean)=>void;
      refresh:(command:string)=>Promise<void>;calls:()=>string[]};
    const host=page.locator('#sa-review-race');
    const inbox=host.getByRole('region',{name:'Cross-Team native review inbox'});
    const refresh=host.getByRole('button',{name:'Refresh review inbox'});
    await host.getByRole('button',{name:'Review inbox',exact:true}).click();
    await refresh.click();
    try {
      await expect.poll(()=>page.evaluate(()=>(window as unknown as {saReviewRace:Controls}).saReviewRace.held())).toBe(true);
      await page.evaluate(command=>(window as unknown as {saReviewRace:Controls}).saReviewRace.refresh(command),
        scenario==='failed-refresh'?'bots_list':'');
      await expect(host).toHaveAttribute('aria-busy','true');
    } finally {
      await page.evaluate(rejectOld=>(window as unknown as {saReviewRace:Controls}).saReviewRace.release(rejectOld),
        scenario!=='late-page');
    }
    await expect(host).toHaveAttribute('aria-busy','false');
    await expect(inbox.getByRole('button',{name:'Open demand'})).toHaveCount(0);
    await expect(inbox.locator('[data-sa-global-accept],[data-sa-global-reject]')).toHaveCount(0);
    await expect(inbox).not.toContainText('Review evidence at revision 3');
    if(scenario==='failed-refresh') {
      await expect(host.getByRole('alert')).toContainText('Native review refresh unavailable: bots_list');
      await page.evaluate(()=>(window as unknown as {saReviewRace:Controls}).saReviewRace.refresh(''));
    } else {
      await expect(host.getByRole('alert')).toHaveCount(0);
    }
    await refresh.click();
    await expect(inbox).toContainText('Review evidence at revision '+(scenario==='failed-refresh'?5:4));
    await expect(inbox.getByRole('button',{name:'Accept evidence'})).toBeVisible();
    const calls=await page.evaluate(()=>(window as unknown as {saReviewRace:Controls}).saReviewRace.calls());
    expect(calls.every(command=>['bots_list','superagent_list','superagent_tickets','superagent_review_inbox'].includes(command))).toBe(true);
  });
}

for (const scenario of [
  {field:'Name', before:'', insert:'Issue Resolution', after:'Issue Resolution', start:0, end:0},
  {field:'Name', before:'abcdef', insert:'XY', after:'abXYef', start:2, end:4},
  {field:'Team purpose', before:'abcdef', insert:'XY', after:'abXYef', start:2, end:4},
]) {
  test('native Team hydration preserves keyboard target and selection: '+scenario.field+' '+scenario.before.length, async ({page}) => {
    await page.route('**/__superagent_draft_focus_fixture__', route => route.fulfill({
      contentType:'text/html',body:'<!doctype html><html><body></body></html>',
    }));
    await page.goto('/__superagent_draft_focus_fixture__');
    await page.evaluate(async () => {
      const {mountSuperagent}=await import('/src/superagent-ui.ts');
      const host=document.createElement('div'); host.id='sa-draft-focus'; document.body.appendChild(host);
      let release!:()=>void;
      const pending=new Promise<void>(resolve=>{release=resolve;});
      const calls:string[]=[];
      (window as unknown as {saDraftFocus:unknown}).saDraftFocus={release,calls};
      mountSuperagent(host, async command=>{
        calls.push(command);
        if(command==='bots_list') {
          await pending;
          return [{id:'router',name:'Router',paused:false},{id:'worker',name:'Worker',paused:false}] as never;
        }
        if(command==='superagent_list') return [] as never;
        throw Error('Unexpected command: '+command);
      });
    });
    const host=page.locator('#sa-draft-focus');
    const field=host.getByRole('textbox',{name:scenario.field,exact:true});
    const save=host.getByRole('button',{name:'Create disabled preset'});
    await expect(host).toHaveAttribute('aria-busy','true');
    await expect(save).toBeDisabled();
    await field.fill(scenario.before);
    await field.evaluate((element,range)=>{
      (element as HTMLInputElement | HTMLTextAreaElement).setSelectionRange(range.start,range.end);
    },{start:scenario.start,end:scenario.end});
    await expect(field).toBeFocused();
    await page.evaluate(()=>(window as unknown as {saDraftFocus:{release:()=>void}}).saDraftFocus.release());
    await expect(host).toHaveAttribute('aria-busy','false');
    // A physical keyboard event must reach the replacement local draft, not
    // merely an assertion that its previously committed value survived.
    await expect(field).toBeFocused();
    await page.keyboard.insertText(scenario.insert);
    await expect(field).toHaveValue(scenario.after);
    await host.getByRole('combobox',{name:'Coordinator'}).selectOption({label:'Router'});
    await expect(field).toHaveValue(scenario.after);
    await expect(save).toBeDisabled();
    const calls=await page.evaluate(()=>(window as unknown as {saDraftFocus:{calls:string[]}}).saDraftFocus.calls);
    expect(calls.sort()).toEqual(['bots_list','superagent_list']);
  });
}
