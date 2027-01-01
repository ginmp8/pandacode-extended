import { expect, test, type Page } from '@playwright/test';

/* Isolate Customize from the chat runtime while exercising the same browser preview library. */
async function openCustomize(page: Page, slow = false): Promise<void> {
  await page.route('**/customize-skills-harness.html*', route => route.fulfill({
    contentType: 'text/html',
    body: `<!doctype html><html lang="en"><head><link rel="stylesheet" href="/src/styles.css"><link rel="stylesheet" href="/src/design-system.css"></head>
      <body><div id="host"></div><script type="module">
        import { mountCustomizeSkills } from '/src/customize-skills.ts';
        import { createPreviewSkills } from '/src/preview-skills.ts';
        const skills = createPreviewSkills();
        const listeners = new Set();
        window.__skills = skills;
        window.__closeCount = 0;
        window.__calls = [];
        window.__progressEvents = [];
        window.__trySkillRequests = [];
        window.__failCommands = {};
        window.__deferCommands = {};
        window.__deferred = {};
        window.__deferCommand = command => { window.__deferCommands[command] = true; };
        window.__releaseCommand = command => {
          const release = window.__deferred[command];
          if (!release) throw new Error('No deferred command: ' + command);
          release();
        };
        window.__holdSkillsList = new URLSearchParams(location.search).has('slow');
        window.__managerOffSkills = new Set();
        const callHost = async (command, args = {}) => {
            if (window.__failCommands[command]) throw new Error(window.__failCommands[command]);
            if (command === 'skill_manager_list') {
              return {projectId:null,harnesses:[],skills:skills.call('skills_list').filter(item=>item.kind==='skill')
                .map(item=>({name:item.name,offInPandaCode:window.__managerOffSkills.has(item.name),offInProject:false}))};
            }
            if (command === 'skills_list' && window.__holdSkillsList) {
              await new Promise(resolve => {window.__releaseSkillsList = () => {window.__holdSkillsList=false;resolve();};});
            }
            if (command === 'skills_source_import_tracked' && window.__scenario === 'hold-import') {
              return await new Promise(resolve => { window.__releaseImport = () => resolve(skills.call(command, args)); });
            }
            if (command === 'skills_source_preview' && window.__scenario === 'hold-scan') {
              return await new Promise(resolve => {window.__releaseScan = () => resolve(skills.call(command,args));});
            }
            if (command === 'skills_sync_tracked' && window.__scenario === 'hold-sync') {
              return await new Promise(resolve => {window.__releaseSync = () => resolve(skills.call(command,args));});
            }
            if (command === 'skills_preview_file' && window.__scenario === 'hold-preview') {
              return await new Promise(resolve => {window.__releasePreview = () => resolve(skills.call(command,args));});
            }
            if (command === 'skills_sync_tracked' && window.__scenario === 'sync-busy') {
              return {checkedAt:Date.now(),installed:[],updated:[],skipped:['A skill synchronization is already running.'],events:[]};
            }
            if (command === 'skills_sync_tracked' && window.__scenario === 'sync-revisions') {
              const skill=skills.call('skills_list').find(item=>item.kind==='skill'&&item.source.kind==='github');
              return {checkedAt:Date.now(),installed:[],updated:[skill.id],skipped:[],events:[{id:skill.id,status:'updated',
                oldCommit:'a'.repeat(40),newCommit:'b'.repeat(40),impactedHarnesses:['codex'],detail:'Updated the central library.'}]};
            }
            if (command === 'skills_preview_file' && window.__scenario === 'malicious') {
              const text = '<img src="https://example.org/tracker.png"><scr'+'ipt>window.bad=1</scr'+'ipt>';
              return {path:args.file,text,size:text.length,binary:false};
            }
            if (command === 'skills_source_import_tracked' && window.__scenario === 'partial') {
              const request = args.request, paths=request.selectedPaths;
              const preview=skills.call('skills_source_preview',{repo:request.repo,path:request.path,gitRef:request.gitRef});
              const failedPath=paths.length===3 ? paths[1] : null;
              const successful=paths.filter(path=>path!==failedPath);
              const persisted=skills.call('skills_source_import_tracked',{request:{...request,selectedPaths:successful}});
              const results=[];
              for(let index=0;index<paths.length;index++){
                const path=paths[index];
                const found=preview.skills.find(skill=>skill.path===path);
                const common={operationId:request.operationId,path,name:found?.name??path,total:paths.length,completed:index,detail:null};
                for(const listener of listeners)listener({...common,phase:'fetching'});
                await new Promise(resolve=>setTimeout(resolve,20));
                const final={...common,completed:index+1,phase:path===failedPath?'failed':'installed',
                  detail:path===failedPath?'GitHub rate limit: retry this package.':null};
                for(const listener of listeners)listener(final);
                window.__progressEvents.push(final);
                results.push(final);
              }
              return {...persisted,results,
                skipped:failedPath?[{path:failedPath,name:preview.skills.find(skill=>skill.path===failedPath)?.name??failedPath,reason:'GitHub rate limit: retry this package.'}]:[]};
            }
            return skills.call(command, args);
        };
        mountCustomizeSkills(document.getElementById('host'), {
          call: async (command, args = {}) => {
            window.__calls.push(command);
            if (window.__deferCommands[command]) {
              return await new Promise((resolve, reject) => {
                window.__deferred[command] = () => {
                  delete window.__deferCommands[command];
                  delete window.__deferred[command];
                  Promise.resolve().then(() => callHost(command, args)).then(resolve, reject);
                };
              });
            }
            return await callHost(command, args);
          },
          subscribe: async listener => { listeners.add(listener); return () => listeners.delete(listener); },
          chooseZip: async () => '/Users/you/Downloads/skill.zip',
          trySkill: async (id, harness) => {
            window.__trySkillRequests.push({id,harness});
            if (window.__scenario === 'hold-chat') {
              await new Promise((resolve,reject) => {
                window.__rejectSkillChat = () => reject(new Error('Chat creation unavailable'));
              });
            }
          },
          close: () => window.__closeCount++,
        });
      </script></body></html>`,
  }));
  await page.goto(slow ? '/customize-skills-harness.html?slow=1' : '/customize-skills-harness.html');
  await expect(page.getByRole('heading', {name:'Customize'})).toBeVisible();
  await expect(page.getByRole('heading', {name:'Skills'})).toBeVisible();
  const category = page.getByRole('navigation', {name:'Customization categories'}).getByRole('button', {name:'Skills'});
  await expect(category).toBeVisible();
  const geometry = await category.evaluate(button => {
    const title = button.querySelector('span')!;
    return {left:button.getBoundingClientRect().left,iconLeft:button.querySelector('svg')!.getBoundingClientRect().left,textLeft:title.getBoundingClientRect().left};
  });
  expect(geometry.iconLeft).toBeLessThan(geometry.textLeft);
  expect(geometry.iconLeft-geometry.left).toBeLessThan(30);
  if(!slow) await expect(page.locator('.customize-skill-icon img').first()).toHaveAttribute('src', /^data:image\/svg\+xml,/);

}

test('Customize follows Search inside the top actions card and stays separate from Bots', async ({page}) => {
  // Full application startup on CI may exceed the default test budget; preserve every assertion.
  test.setTimeout(60_000);
  // The full application preview loads multiple independent panels. Waiting for
  // DOM readiness plus the observable navigation control avoids idle media/font
  // requests counting against this test's existing, unchanged timeout.
  await page.goto('/', {waitUntil:'domcontentloaded'});
  const customize = page.getByRole('button', {name:'Customize', exact:true});
  await expect(customize).toBeVisible();
  await page.locator('.sidebar').screenshot({path:'test-results/customize-navigation-before.png',animations:'disabled'});
  await expect(page.locator('.sidebar-actions > .sidebar-customize-action')).toHaveCount(1);
  await expect(page.locator('.sidebar-actions > button').last()).toHaveAttribute('data-action', 'toggle-customize');
  await expect(page.locator('.sidebar-actions > .search-trigger + .sidebar-customize-action')).toHaveCount(1);
  await expect(page.locator('#sidebar-bots-panel + #sidebar-bots')).toHaveCount(1);
  await customize.click();
  await expect(page.getByRole('heading', {name:'Customize',exact:true})).toBeVisible();
  await expect(customize).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('.workspace-header')).toBeHidden();
  await expect(page.locator('.conversation-pane')).toBeHidden();
  await page.screenshot({path:'test-results/customize-navigation-after.png',fullPage:true,animations:'disabled'});
  await page.getByRole('button', {name:'Back to workspace'}).click();
  await expect(page.locator('#customize-hub')).toBeHidden();
});

test('GitHub Add has only URL and optional ref, then imports only selected skills', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button', {name:'Add',exact:true}).click();
  await page.getByRole('menuitem', {name:'GitHub link'}).click();
  const form = page.locator('#customize-github-form');
  await expect(form.locator('input')).toHaveCount(2);
  await form.getByRole('textbox', {name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await form.getByRole('button', {name:'Scan repository'}).click();
  await expect(page.getByRole('region',{name:'Discovered GitHub skills'})).toContainText('Found 3 skills');
  // The global input rule assigns width:100%; checkboxes must override it
  // or they consume the row and crush skill names into vertical letters.
  const geometry = await page.locator('.customize-discovery-list > li').first().evaluate(row => {
    const checkbox = row.querySelector<HTMLInputElement>('input[type=checkbox]')!;
    const label = row.querySelector<HTMLElement>('.customize-discovery-choice > span')!;
    return {
      checkboxWidth: checkbox.getBoundingClientRect().width,
      labelWidth: label.getBoundingClientRect().width,
      rowHeight: row.getBoundingClientRect().height,
    };
  });
  expect(geometry.checkboxWidth).toBeLessThan(32);
  expect(geometry.labelWidth).toBeGreaterThan(180);
  expect(geometry.rowHeight).toBeLessThan(120);
  await page.screenshot({path:'test-results/customize-github-discovery.png',fullPage:true});
  await expect(page.getByRole('button', {name:'Import selected (0)'})).toBeDisabled();
  await page.getByRole('region', {name:'Discovered GitHub skills'}).getByRole('checkbox').nth(1).check();
  await expect(page.getByRole('button', {name:'Import selected (1)'})).toBeEnabled();
  await page.getByRole('button', {name:'Import selected (1)'}).click();
  await expect(page.getByRole('region', {name:'Skill operation status'})).toContainText('Completed successfully');
  await expect(page.getByRole('region', {name:'Skill operation status'})).toContainText('1 of 1 processed');
  await page.getByRole('button', {name:'GitHub sources'}).click();
  await expect(page.getByText('you/agent-skills',{exact:true}).first()).toBeVisible();
});

test('ZIP import reports replacement without changing harness activation', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button', {name:'Add',exact:true}).click();
  await page.getByRole('menuitem', {name:'ZIP archive'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');
  await expect(page.getByText('ZIP sample',{exact:true}).first()).toBeVisible();
  await expect(page.getByRole('region',{name:'Read-only skill preview'})).toHaveCount(0);
  await page.screenshot({path:'test-results/customize-zip-installed.png',fullPage:true});
  await page.getByRole('button', {name:'Add',exact:true}).click();
  await page.getByRole('menuitem', {name:'ZIP archive'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('ZIP replacement requires confirmation');
  await page.getByRole('button',{name:'Confirm ZIP replacement'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Replaced previous central library source');
});

test('Preview is read-only, supports raw text and local packaged files', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button', {name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  await expect(detail).toContainText('INSTALLED PACKAGE');
  await expect(detail.getByRole('button',{name:'SKILL.md'})).toBeVisible();
  await detail.getByRole('button',{name:'Raw'}).click();
  await expect(detail.locator('#customize-preview-content pre')).toBeVisible();
  await detail.getByRole('button',{name:'Rendered'}).click();
  await expect(detail.locator('#customize-preview-content')).toContainText('Release notes');
});

test('a conflicting installed skill requires explicit replacement approval', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button', {name:'Add',exact:true}).click();
  await page.getByRole('menuitem', {name:'GitHub link'}).click();
  await page.getByRole('textbox', {name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button', {name:'Scan repository'}).click();
  const found = page.getByRole('region', {name:'Discovered GitHub skills'});
  await found.getByRole('checkbox').first().check();
  await expect(found.getByRole('button', {name:'Import selected (1)'})).toBeDisabled();
  await found.getByRole('checkbox', {name:'I approve replacing conflicting installed skills'}).check();
  await expect(found.getByRole('button', {name:'Import selected (1)'})).toBeEnabled();
});

test('three selected skills show partial failure, truthful progress and selective retry', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => { (window as any).__scenario='partial'; });
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/acme/pstack');
  await page.getByRole('button',{name:'Scan repository'}).click();
  const choices=page.getByRole('region',{name:'Discovered GitHub skills'}).getByRole('checkbox');
  for(let i=0;i<3;i++)await choices.nth(i).check();
  await page.getByRole('button',{name:'Import selected (3)'}).click();
  const progress=page.getByRole('region',{name:'Skill operation status'});
  await expect(progress).toContainText('Completed with errors');
  await expect(progress).toContainText('3 of 3 processed');
  await expect(progress).toContainText('GitHub rate limit');
  await expect(page.getByRole('button',{name:'Retry failed (1)'})).toBeVisible();
  const observed=await page.evaluate(() => (window as any).__progressEvents.map((event:any)=>event.completed));
  expect(observed).toEqual([1,2,3]);
  await page.evaluate(() => { (window as any).__scenario='success'; });
  await page.getByRole('button',{name:'Retry failed (1)'}).click();
  await expect(progress).toContainText('Completed successfully');
  await expect(progress).toContainText('1 of 1 processed');
});

test('aggregate-only completion is not falsely described as streamed progress', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/acme/pstack');
  await page.getByRole('button',{name:'Scan repository'}).click();
  const choices=page.getByRole('region',{name:'Discovered GitHub skills'}).getByRole('checkbox');
  for(let i=0;i<3;i++)await choices.nth(i).check();
  await page.getByRole('button',{name:'Import selected (3)'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Native incremental progress events were not received');
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed with errors');
  await expect(page.getByRole('region',{name:'Skill operation status'})).not.toContainText('Completed successfully');
});

test('read-only preview cannot load remote resources or execute scripts', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => { (window as any).__scenario='malicious'; });
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await expect(detail.getByRole('region',{name:'Skill file content'})).toBeVisible();
  await expect(detail.locator('script,img,iframe,pandacode-ui')).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).bad)).toBeUndefined();
});

test('a busy native synchronization cannot be reported as successful', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button',{name:'Scan repository'}).click();
  await page.getByRole('region',{name:'Discovered GitHub skills'}).getByRole('checkbox').nth(1).check();
  await page.getByRole('button',{name:'Import selected (1)'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');
  await page.evaluate(() => { (window as any).__scenario='sync-busy'; });
  await page.getByRole('button',{name:'GitHub sources'}).click();
  await page.getByRole('button',{name:'Sync all GitHub skills'}).click();
  const status=page.getByRole('region',{name:'Skill operation status'});
  await expect(status).toContainText('Operation failed');
  await expect(status).toContainText('A skill synchronization is already running.');
  await expect(status).not.toContainText('Completed successfully');
});

test('manual synchronization reports old and new revisions and harness impact', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button',{name:'Scan repository'}).click();
  await page.getByRole('region',{name:'Discovered GitHub skills'}).getByRole('checkbox').nth(1).check();
  await page.getByRole('button',{name:'Import selected (1)'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');
  await page.evaluate(() => { (window as any).__scenario='sync-revisions'; });
  await page.getByRole('button',{name:'GitHub sources'}).click();
  await page.getByRole('button',{name:'Sync all GitHub skills'}).click();
  const status=page.getByRole('region',{name:'Skill operation status'});
  await expect(status).toContainText('Old revision: aaaaaaaaaaaa');
  await expect(status).toContainText('New revision: bbbbbbbbbbbb');
  await expect(status).toContainText('Harnesses to review: codex');
});

test('a source cannot be removed while its import is in flight', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button',{name:'Scan repository'}).click();
  await page.getByRole('region',{name:'Discovered GitHub skills'}).getByRole('checkbox').nth(1).check();
  await page.getByRole('button',{name:'Import selected (1)'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');
  await page.getByRole('button',{name:'GitHub sources'}).click();
  await page.getByRole('button',{name:'Edit selection'}).click();
  await expect(page.getByRole('button',{name:'Import selected (1)'})).toBeEnabled();
  await page.evaluate(() => { (window as any).__scenario='hold-import'; });
  await page.getByRole('button',{name:'Import selected (1)'}).click();
  await page.getByRole('button',{name:'GitHub sources'}).click();
  const remove=page.getByRole('button',{name:'Remove source'});
  await expect(remove).toBeDisabled();
  await page.evaluate(() => (window as any).__releaseImport());
  await expect(remove).toBeEnabled();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');
});

test('checkbox selection preserves keyboard focus after the workspace redraw', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button', {name:'Add',exact:true}).click();
  await page.getByRole('menuitem', {name:'GitHub link'}).click();
  await page.getByRole('textbox', {name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button', {name:'Scan repository'}).click();
  const checkbox = page.getByRole('region', {name:'Discovered GitHub skills'})
    .getByRole('checkbox').nth(1);
  await checkbox.focus();
  await page.keyboard.press('Space');
  await expect(checkbox).toBeChecked();
  await expect(checkbox).toBeFocused();
  await page.keyboard.press('Space');
  await expect(checkbox).not.toBeChecked();
  await expect(checkbox).toBeFocused();
});

test('initial library load shows progress and never flashes an empty library', async ({page}) => {
  await openCustomize(page,true);
  const loading=page.getByRole('status',{name:'Loading installed skills'});
  await expect(loading).toBeVisible();
  await expect(page.getByText('No skills installed')).toHaveCount(0);
  await page.evaluate(() => (window as any).__releaseSkillsList());
  await expect(loading).toBeHidden();
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
});

test('installed skill can be enabled and disabled with visible feedback', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const toggle=detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await expect(toggle).not.toBeChecked();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('enabled for Codex');
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await toggle.uncheck();
  await expect(toggle).not.toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('disabled for Codex');
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
});

test('Skills Manager switches cannot be bypassed by Customize activations or Try in chat', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const toggle=detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await page.evaluate(() => {
    (window as any).__managerOffSkills.add('Release notes');
    window.dispatchEvent(new CustomEvent('pandacode:skill-manager-changed'));
  });
  await expect(detail.getByText('Switched off in Settings → Tools → Skills for all projects.',{exact:false})).toBeVisible();
  await expect(toggle).toBeChecked();
  await expect(detail.getByText('Installed; off in Skills')).toBeVisible();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toContainText('Off in Settings → Tools → Skills');
  await toggle.uncheck();
  await expect(toggle).not.toBeChecked();
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('Still switched off in Settings → Tools → Skills.');
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  expect(await page.evaluate(() => (window as any).__trySkillRequests)).toEqual([]);
  await page.evaluate(() => {
    (window as any).__managerOffSkills.delete('Release notes');
    window.dispatchEvent(new CustomEvent('pandacode:skill-manager-changed'));
  });
  await expect(detail.getByText('Installed; off in Skills')).toHaveCount(0);
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await detail.getByRole('button',{name:'Try in chat'}).click();
  await expect.poll(() => page.evaluate(() => (window as any).__trySkillRequests))
    .toEqual([{id:'release-notes',harness:'codex'}]);
});

test('Try in chat uses the enabled harness and never submits the skill automatically', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable Release notes for Claude Code'}).check();
  await detail.getByRole('button',{name:'Try in chat'}).click();
  await expect.poll(() => page.evaluate(() => (window as any).__trySkillRequests)).toEqual([{id:'release-notes',harness:'claude'}]);
});

test('uninstall requires confirmation and refuses skills still activated', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const toggle=detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await toggle.check();
  await detail.getByRole('button',{name:'Uninstall',exact:true}).click();
  await expect(detail).toContainText('Disable all 1 activation');
  await expect(detail.getByRole('button',{name:'Confirm uninstall'})).toBeDisabled();
  await detail.getByRole('button',{name:'Cancel uninstall'}).click();
  await toggle.uncheck();
  await detail.getByRole('button',{name:'Uninstall',exact:true}).click();
  await expect(detail.getByRole('button',{name:'Confirm uninstall'})).toBeEnabled();
  await detail.getByRole('button',{name:'Confirm uninstall'}).click();
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toHaveCount(0);
  await expect(page.locator('.customize-toast')).toContainText('uninstalled from the PandaCode library');
});

test('safety findings require a separate explicit consent to activate', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => (window as any).__skills.importFolder('/tmp/setup','skill'));
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await page.getByRole('button',{name:'Inspect setup'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const toggle=detail.getByRole('checkbox',{name:'Enable setup for Codex'});
  await toggle.click(); // Safety consent intentionally rejects an immediate checked state.
  await expect(toggle).not.toBeChecked();
  await expect(detail).toContainText('safety finding');
  await detail.getByRole('button',{name:'I reviewed the findings. Enable anyway'}).click();
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('setup enabled for Codex');
});

test('Try in chat reports a delayed failure and restores its controls after completing', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable Release notes for Codex'}).check();
  await page.evaluate(() => (window as any).__scenario='hold-chat');
  const tryChat=detail.getByRole('button',{name:'Try in chat'});
  await tryChat.click();
  const activity=page.getByRole('status',{name:'Skill action in progress'});
  await expect(activity).toContainText('Opening Release notes in chat');
  await expect(tryChat).toBeDisabled();
  await expect(page.locator('.customize-error')).toHaveCount(0);
  await page.evaluate(() => (window as any).__rejectSkillChat());
  await expect(activity).toBeHidden();
  await expect(page.locator('.customize-error')).toHaveText('Chat creation unavailable');
  await expect(tryChat).toBeEnabled();
  await expect(detail).toBeVisible();
});

test('Try in chat opens a new projectless chat with a prefilled skill command', async ({page}) => {
  test.setTimeout(60_000);
  await page.goto('/',{waitUntil:'domcontentloaded'});
  await page.getByRole('button',{name:'Customize',exact:true}).click();
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable Release notes for Codex'}).check();
  await detail.getByRole('button',{name:'Try in chat'}).click();
  const activity=page.getByRole('status',{name:'Skill action in progress'});
  // The click starts an async operation, including any remaining startup and
  // thread reads. Wait for its visible completion within the existing test
  // budget before checking the unchanged navigation/prefill/focus contract.
  await expect(activity).toBeHidden({timeout:45_000});
  await expect(page.locator('.customize-error')).toHaveCount(0);
  await expect(page.locator('#customize-hub')).toBeHidden();
  await expect(page.locator('#prompt')).toHaveValue('/release-notes ');
  await expect(page.locator('#prompt')).toBeFocused();
});

test('search typing keeps the caret at the end instead of reversing characters',async({page})=>{
  await openCustomize(page);
  const search=page.getByRole('searchbox',{name:'Search installed skills'});
  await search.pressSequentially('release');
  await expect(search).toHaveValue('release');
  expect(await search.evaluate(element=>(element as HTMLInputElement).selectionStart)).toBe('release'.length);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
});

test('skill details open in a solid right inspector with the Files row tree',async({page})=>{
  await openCustomize(page);
  await expect(page.locator('.customize-skill-row').getByRole('link',{name:'View source'})).toHaveCount(0);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const dialog=page.getByRole('region',{name:'Read-only skill preview'});
  await expect(dialog).toBeVisible();
  await expect(page.locator('.customize-detail-dialog')).toHaveCount(0);
  await expect(dialog.locator('#customize-preview-content')).toContainText('Release notes');
  await page.screenshot({path:'test-results/customize-installed-side-panel.png',animations:'disabled'});
  const box = await dialog.boundingBox(), main = await page.locator('.customize-page').boundingBox();
  expect(box).not.toBeNull();
  expect(main).not.toBeNull();
  expect(Math.abs(main!.x + main!.width - box!.x)).toBeLessThan(3);
  expect(await dialog.evaluate(element => getComputedStyle(element).backgroundColor)).toMatch(/^rgb\(/);
  await expect(dialog.getByRole('link',{name:'View source'})).toHaveAttribute('href',/github\.com\/anthropics\/skills\/tree\//);
  const tree=dialog.getByRole('tree',{name:'Package file tree'});
  await expect(tree).toBeVisible();
  await expect(tree.getByRole('button',{name:'SKILL.md'})).toBeVisible();
  const rootRow = tree.locator('.file-row:has(> button[data-file="SKILL.md"])');
  await expect(rootRow).toHaveAttribute('style','--depth:0');
  await expect(tree.locator('.file-row .file-twisty').first()).toBeVisible();
  await expect(tree.getByRole('button',{name:'Collapse assets folder'})).toBeVisible();
  await expect(tree.getByRole('button',{name:'icon.svg'})).toBeVisible();
  const nestedRow = tree.locator('.file-row:has(> button[data-file="assets/icon.svg"])');
  await expect(nestedRow).toHaveAttribute('style','--depth:1');
  await tree.getByRole('button',{name:'Collapse assets folder'}).click();
  await expect(tree.getByRole('button',{name:'icon.svg'})).toHaveCount(0);
  await tree.getByRole('button',{name:'Expand assets folder'}).click();
  await tree.getByRole('button',{name:'icon.svg'}).click();
  await expect(dialog.locator('#customize-preview-content')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeFocused();
});

test('unmanaged harness copies require confirmation and retain a backup on replace',async({page})=>{
  await openCustomize(page);
  await page.evaluate(()=>(window as any).__skills.plantUnmanaged('release-notes','codex','user'));
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const dialog=page.getByRole('region',{name:'Read-only skill preview'});
  const toggle=dialog.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await expect(dialog).toContainText('An unmanaged skill folder already exists');
  await dialog.getByRole('button',{name:'Back up and replace'}).click();
  await expect(toggle).toBeChecked();
  await expect(dialog.locator('.customize-dialog-toast')).toContainText('Original skill backed up at');
  await expect(page.locator('.customize-skill-activity').first()).toHaveClass(/customize-active-text/);
});

test('GitHub scanning shows a spinner and the current action before results arrive',async({page})=>{
  await openCustomize(page);
  await page.evaluate(() => { (window as any).__scenario='hold-scan'; });
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button',{name:'Scan repository'}).click();
  const activity=page.getByRole('status',{name:'Skill action in progress'});
  await expect(activity).toContainText('Scanning GitHub');
  await expect(activity.locator('.customize-spinner')).toBeVisible();
  await expect(page.getByRole('button',{name:'Scan repository'})).toBeDisabled();
  await page.evaluate(() => (window as any).__releaseScan());
  await expect(activity).toHaveCount(0);
  await expect(page.getByRole('region',{name:'Discovered GitHub skills'})).toBeVisible();
});

test('manual GitHub sync shows a loading state for the entire external operation',async({page})=>{
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button',{name:'Scan repository'}).click();
  const found=page.getByRole('region',{name:'Discovered GitHub skills'});
  await found.getByRole('checkbox').first().check();
  await found.getByRole('checkbox',{name:'I approve replacing conflicting installed skills'}).check();
  await found.getByRole('button',{name:'Import selected (1)'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed');
  await page.evaluate(() => { (window as any).__scenario='hold-sync'; });
  await page.getByRole('button',{name:'GitHub sources'}).click();
  await page.getByRole('button',{name:'Sync all GitHub skills'}).click();
  const activity=page.getByRole('status',{name:'Skill action in progress'});
  await expect(activity).toContainText('Synchronizing GitHub skills');
  await expect(page.getByRole('button',{name:'Sync all GitHub skills'})).toBeDisabled();
  await page.evaluate(() => (window as any).__releaseSync());
  await expect(activity).toHaveCount(0);
});

test('skill file preview renders an explicit loading state while the file is read',async({page})=>{
  await openCustomize(page);
  await page.evaluate(() => { (window as any).__scenario='hold-preview'; });
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await expect(detail.locator('.customize-preview-loading .customize-spinner')).toBeVisible();
  await page.evaluate(() => (window as any).__releasePreview());
  await expect(detail.locator('.customize-preview-loading')).toHaveCount(0);
  await expect(detail.locator('#customize-preview-content')).toContainText('Release notes');
});

test('the skill inspector becomes a full-width pane on narrow viewports',async({page})=>{
  await page.setViewportSize({width:900,height:750});
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await expect(detail).toBeVisible();
  await expect(page.locator('.customize-page')).toBeHidden();
  const box=await detail.boundingBox();
  expect(box!.width).toBeGreaterThan(850);
  await detail.getByRole('button',{name:'Close Release notes'}).click();
  await expect(page.locator('.customize-page')).toBeVisible();
});

test('each opened skill has a closable tab with its own selected file and preview mode', async ({page}) => {
  await page.setViewportSize({width:1450,height:850});
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'ZIP archive'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');

  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const tabs=detail.getByRole('tablist',{name:'Open skill previews'});
  await expect(tabs.getByRole('tab',{name:'Release notes'})).toHaveAttribute('aria-selected','true');
  await expect(detail.getByRole('button',{name:'Close preview'})).toHaveCount(0);
  await detail.getByRole('tree',{name:'Package file tree'}).getByRole('button',{name:'icon.svg'}).click();
  await expect(detail.locator('.customize-preview-toolbar')).toContainText('assets/icon.svg');
  await detail.getByRole('button',{name:'Raw'}).click();
  await expect(detail.getByRole('button',{name:'Raw'})).toHaveAttribute('aria-pressed','true');

  await page.getByRole('button',{name:'Inspect ZIP sample'}).click();
  await expect(tabs.getByRole('tab')).toHaveCount(2);
  await expect(tabs.getByRole('tab',{name:'ZIP sample'})).toHaveAttribute('aria-selected','true');
  await page.screenshot({path:'test-results/customize-skill-tabs.png',animations:'disabled'});
  await expect(detail.locator('.customize-preview-toolbar')).toContainText('SKILL.md');
  await expect(detail.getByRole('button',{name:'Rendered'})).toHaveAttribute('aria-pressed','true');

  await tabs.getByRole('tab',{name:'Release notes'}).click();
  await expect(detail.locator('.customize-preview-toolbar')).toContainText('assets/icon.svg');
  await expect(detail.getByRole('button',{name:'Raw'})).toHaveAttribute('aria-pressed','true');
  await expect(tabs.getByRole('tab',{name:'Release notes'})).toHaveAttribute('aria-selected','true');
  await tabs.getByRole('button',{name:'Close ZIP sample'}).click();
  await expect(tabs.getByRole('tab')).toHaveCount(1);
  await expect(tabs.getByRole('tab',{name:'Release notes'})).toHaveAttribute('aria-selected','true');
  await tabs.getByRole('button',{name:'Close Release notes'}).click();
  await expect(detail).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeFocused();
});

test('long skill names are truncated in inspector tabs but retain full accessible names', async ({page}) => {
  await openCustomize(page);
  const fullName='An extraordinarily long skill name for comprehensive interface validation';
  await page.evaluate(name => {
    const skills=(window as any).__skills;
    const original=skills.call.bind(skills);
    skills.call=(command:string,args:Record<string,unknown> = {}) => {
      const result=original(command,args);
      return command==='skills_list'
        ? result.map((item:any) => item.id==='release-notes' ? {...item,name} : item)
        : result;
    };
  },fullName);
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await page.getByRole('button',{name:`Inspect ${fullName}`}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const tab=detail.getByRole('tab',{name:fullName});
  await expect(tab).toHaveAttribute('title',fullName);
  const visibleLabel=await tab.locator('.customize-skill-tab-label').textContent();
  expect(Array.from(visibleLabel??'')).toHaveLength(23);
  expect(visibleLabel?.endsWith('…')).toBe(true);
  await expect(detail.getByRole('button',{name:`Close ${fullName}`})).toBeVisible();
});

test('clicking a skill does not depress its card or select its text', async ({page}) => {
  await openCustomize(page);
  const card=page.getByRole('button',{name:'Inspect Release notes'});
  expect(await card.evaluate(element => getComputedStyle(element).userSelect)).toBe('none');
  await card.hover();
  const box=await card.boundingBox();
  expect(box).not.toBeNull();
  await page.mouse.move(box!.x + 40,box!.y + box!.height/2);
  const before=await card.evaluate(element => getComputedStyle(element).backgroundColor);
  await page.mouse.down();
  const pressed=await card.evaluate(element => ({
    background:getComputedStyle(element).backgroundColor,
    scale:getComputedStyle(element).scale,
    transform:getComputedStyle(element).transform,
  }));
  expect(pressed.background).toBe(before);
  expect(pressed.scale).toBe('1');
  expect(pressed.transform).toBe('none');
  await page.mouse.up();
  await card.click({clickCount:3});
  expect(await page.evaluate(() => window.getSelection()?.toString() ?? '')).toBe('');
});

test('skill inspector resizes by drag and keyboard, persists its width, and resets on double-click', async ({page}) => {
  await page.setViewportSize({width:1500,height:860});
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const separator=detail.getByRole('separator',{name:'Resize skill inspector'});
  await expect(separator).toBeVisible();
  const initial=await detail.boundingBox();
  const grip=await separator.boundingBox();
  expect(initial).not.toBeNull();
  expect(grip).not.toBeNull();
  await page.mouse.move(grip!.x + grip!.width/2,grip!.y + 90);
  await page.mouse.down();
  await page.mouse.move(grip!.x + grip!.width/2 - 130,grip!.y + 90,{steps:5});
  await page.mouse.up();
  const expanded=await detail.boundingBox();
  expect(expanded!.width).toBeGreaterThan(initial!.width + 90);
  await page.screenshot({path:'test-results/customize-resized-inspector.png',animations:'disabled'});
  const saved=await page.evaluate(() => localStorage.getItem('pandacode.customizeSkillsInspectorWidth'));
  expect(Number(saved)).toBeGreaterThan(initial!.width + 90);
  await separator.focus();
  await separator.press('ArrowRight');
  const keyboard=await detail.boundingBox();
  expect(keyboard!.width).toBeLessThan(expanded!.width);
  await expect(separator).toHaveAttribute('aria-valuenow',String(Math.round(keyboard!.width)));
  await separator.dblclick();
  const reset=await detail.boundingBox();
  expect(Math.abs(reset!.width - initial!.width)).toBeLessThan(4);
  expect(await page.evaluate(() => localStorage.getItem('pandacode.customizeSkillsInspectorWidth'))).toBeNull();
});


test('detail controls preserve panel scroll across redraws, confirmations and async activation', async ({page}) => {
  await page.setViewportSize({width:1420,height:640});
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const scroller=detail.locator('.customize-side-content');
  await expect(detail.locator('#customize-preview-content')).toContainText('Release notes');
  const scroll=()=>scroller.evaluate(element=>element.scrollTop);
  const mode=detail.getByRole('button',{name:'Raw',exact:true});
  await mode.scrollIntoViewIfNeeded();
  await scroller.evaluate(element=>{element.scrollTop=140;});
  const beforeMode=await scroll();
  expect(beforeMode).toBeGreaterThan(60);
  await mode.click();
  await expect(mode).toHaveAttribute('aria-pressed','true');
  await expect(mode).toBeFocused();
  await expect.poll(scroll).toBe(beforeMode);
  await detail.getByRole('button',{name:'Rendered',exact:true}).click();
  await expect.poll(scroll).toBe(beforeMode);

  const toggle=detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await toggle.scrollIntoViewIfNeeded();
  const beforeToggle=await scroll();
  expect(beforeToggle).toBeGreaterThan(100);
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(detail.locator('.customize-dialog-toast')).toContainText('enabled for Codex');
  await expect.poll(scroll).toBe(beforeToggle);

  const uninstall=detail.getByRole('button',{name:'Uninstall',exact:true});
  await uninstall.scrollIntoViewIfNeeded();
  const beforeConfirm=await scroll();
  expect(beforeConfirm).toBeGreaterThan(100);
  await uninstall.click();
  await expect(detail.getByRole('button',{name:'Cancel uninstall'})).toBeVisible();
  await expect.poll(scroll).toBe(beforeConfirm);
  const cancel=detail.getByRole('button',{name:'Cancel uninstall'});
  // This confirmation is below the viewport: scrolling to reveal its button
  // is an intentional user action, not a redraw-induced jump.
  await cancel.scrollIntoViewIfNeeded();
  const beforeCancel=await scroll();
  await cancel.click();
  await expect(detail.locator('#customize-preview-content')).toContainText('Release notes');
  // Removing the confirmation can reduce scrollHeight. A browser must clamp
  // scrollTop to the new maximum, but must never reset it to the top.
  const expectedAfterCancel=await scroller.evaluate((element,previous)=>
    Math.min(previous,Math.max(0,element.scrollHeight-element.clientHeight)),beforeCancel);
  expect(expectedAfterCancel).toBeGreaterThan(100);
  await expect.poll(scroll).toBe(expectedAfterCancel);
});

test('switching skill tabs restores their independent scroll positions after refresh', async ({page}) => {
  await page.setViewportSize({width:1450,height:650});
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'ZIP archive'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  const scroll=()=>detail.locator('.customize-side-content').evaluate(element=>element.scrollTop);
  await detail.locator('.customize-side-content').evaluate(element=>{element.scrollTop=225;});
  const releaseScroll=await scroll();
  expect(releaseScroll).toBeGreaterThan(100);

  await page.getByRole('button',{name:'Inspect ZIP sample'}).click();
  await expect(detail.getByRole('tab',{name:'ZIP sample'})).toHaveAttribute('aria-selected','true');
  await expect(scroll()).resolves.toBe(0);
  await detail.locator('.customize-side-content').evaluate(element=>{element.scrollTop=150;});
  const zipScroll=await scroll();
  expect(zipScroll).toBeGreaterThan(50);
  await detail.getByRole('tab',{name:'Release notes'}).click();
  await expect.poll(scroll).toBe(releaseScroll);
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect.poll(scroll).toBe(releaseScroll);
  await detail.getByRole('tab',{name:'ZIP sample'}).click();
  await expect.poll(scroll).toBe(zipScroll);
  await detail.getByRole('button',{name:'Close ZIP sample'}).click();
  await page.getByRole('button',{name:'Inspect ZIP sample'}).click();
  await expect(scroll()).resolves.toBe(0);
});

const WEB_SKILL_ALLOWED = ['skills_list', 'skills_matrix', 'skill_manager_list', 'skills_activate', 'skills_deactivate', 'skills_remove'];

async function failCommand(page: Page, command: string, message: string): Promise<void> {
  await page.evaluate(({command,message}) => {
    (window as any).__failCommands[command] = message;
  }, {command,message});
}

async function clearFailure(page: Page, command: string): Promise<void> {
  await page.evaluate(command => {
    delete (window as any).__failCommands[command];
  }, command);
}

/** Deterministically change fields on listed library items without mutating the native fixture. */
async function patchListedSkill(page: Page, id: string, patch: Record<string, unknown>): Promise<void> {
  await page.evaluate(({id,patch}) => {
    const skills=(window as any).__skills;
    if(!skills.__baseCall) skills.__baseCall=skills.call.bind(skills);
    const base=skills.__baseCall;
    const patches={...(skills.__listPatches??{}),[id]:{...(skills.__listPatches?.[id]??{}),...patch}};
    skills.__listPatches=patches;
    skills.call=(command:string,args:Record<string,unknown> = {}) => {
      if ((command==='skills_activate'||command==='skills_remove') && typeof args.id==='string') {
        const patched=patches[args.id];
        if (patched?.sha256 && args.expectedSha256===patched.sha256) {
          const current=(base('skills_list',{}) as any[]).find((item:any)=>item.id===args.id);
          if (current) return base(command,{...args,expectedSha256:current.sha256,expectedAcknowledged:current.acknowledged});
        }
      }
      const result=base(command,args);
      if(command!=='skills_list') return result;
      return result.map((item:any)=>patches[item.id] ? {...item,...patches[item.id]} : item);
    };
  }, {id,patch});
}

async function resetListedSkillPatches(page: Page): Promise<void> {
  await page.evaluate(() => {
    const skills=(window as any).__skills;
    if(skills.__baseCall) skills.call=skills.__baseCall;
    delete skills.__baseCall;
    delete skills.__listPatches;
  });
}

async function openCustomizeWeb(page: Page, options: {fail?: Record<string,string>; waitForSkill?: boolean} = {}): Promise<void> {
  await page.route('**/customize-skills-web-harness.html', route => route.fulfill({
    contentType: 'text/html',
    body: `<!doctype html><html lang="en"><head><meta name="pandacode-web" content="1"><link rel="stylesheet" href="/src/styles.css"><link rel="stylesheet" href="/src/design-system.css"></head>
      <body><div id="host"></div><script type="module">
        import { mountCustomizeSkills } from '/src/customize-skills.ts';
        import { createPreviewSkills } from '/src/preview-skills.ts';
        const skills = createPreviewSkills();
        const blocked = new Set([
          'skills_catalog_add','skills_catalog_import','skills_catalog_refresh','skills_catalog_state','skills_catalogs',
          'skills_discover','skills_github_preview_file','skills_icons','skills_import_zip','skills_import_zip_tracked',
          'skills_preview_file','skills_source_import','skills_source_import_tracked','skills_source_list',
          'skills_source_preview','skills_source_remove','skills_source_set_selection','skills_sync_all',
          'skills_sync_item','skills_sync_override','skills_sync_policy','skills_sync_report','skills_sync_saved_source',
          'skills_sync_set_global','skills_sync_set_ref','skills_sync_source','skills_sync_tracked','skills_sync_trust'
        ]);
        window.__skills = skills;
        window.__calls = [];
        window.__blockedCalls = [];
        window.__trySkillRequests = [];
        window.__managerOffSkills = new Set();
        window.__failCommands = ${JSON.stringify(options.fail ?? {})};
        window.__deferCommands = {};
        window.__deferred = {};
        window.__deferCommand = command => { window.__deferCommands[command] = true; };
        window.__releaseCommand = command => {
          const release = window.__deferred[command];
          if (!release) throw new Error('No deferred command: ' + command);
          release();
        };
        const callHost = async (command, args = {}) => {
            if (window.__failCommands[command]) throw new Error(window.__failCommands[command]);
            if (blocked.has(command)) {
              window.__blockedCalls.push(command);
              throw new Error('This command is only available in the desktop app.');
            }
            if (command === 'skill_manager_list') {
              return {projectId:null,harnesses:[],skills:skills.call('skills_list').filter(item=>item.kind==='skill')
                .map(item=>({name:item.name,offInPandaCode:window.__managerOffSkills.has(item.name),offInProject:false}))};
            }
            return skills.call(command, args);
        };
        mountCustomizeSkills(document.getElementById('host'), {
          call: async (command, args = {}) => {
            window.__calls.push(command);
            if (window.__deferCommands[command]) {
              return await new Promise((resolve, reject) => {
                window.__deferred[command] = () => {
                  delete window.__deferCommands[command];
                  delete window.__deferred[command];
                  Promise.resolve().then(() => callHost(command, args)).then(resolve, reject);
                };
              });
            }
            return await callHost(command, args);
          },
          subscribe: async () => () => {},
          chooseZip: async () => { window.__chooseZipCalled = true; return '/Users/you/Downloads/skill.zip'; },
          trySkill: async (id, harness) => { window.__trySkillRequests.push({id,harness}); },
          close: () => { window.__closeCount = (window.__closeCount ?? 0) + 1; },
        });
      </script></body></html>`,
  }));
  await page.goto('/customize-skills-web-harness.html');
  await expect(page.getByRole('heading', {name:'Customize'})).toBeVisible();
  await expect(page.getByRole('heading', {name:'Skills'})).toBeVisible();
  if (options.waitForSkill !== false) await expect(page.getByRole('button', {name:'Inspect Release notes'})).toBeVisible();
}

test('web mode loads installed skills with allowed commands and explains desktop-only features', async ({page}) => {
  await openCustomizeWeb(page);
  await expect(page.locator('.customize-loading')).toHaveCount(0);
  await expect(page.locator('.customize-error')).toHaveCount(0);
  await expect(page.getByText('Unable to load the skill library.',{exact:true})).toHaveCount(0);
  await expect(page.getByText('This command is only available in the desktop app.',{exact:true})).toHaveCount(0);

  const notice = page.getByRole('note', {name:'Desktop-only skill features'});
  await expect(notice).toBeVisible();
  await expect(notice).toContainText('desktop app');
  await expect(notice).toContainText('ZIP');
  await expect(notice).toContainText('GitHub');
  await expect(notice).toContainText('previews');
  await expect(notice).toContainText('listed, searched and uninstalled');
  await expect(notice).toContainText('Enabling or disabling a skill for a harness requires host computer use to be off');
  await expect(notice).toContainText('refuses activation and deactivation from browser tabs');
  await expect(notice).toContainText('turn computer use off');
  await expect(notice).toContainText('Trying a skill in chat depends on an existing user activation, an available installed harness, and available Skills Manager state');
  await expect(notice).toContainText('computer use does not block Try in chat');
  await expect(notice).not.toContainText('or trying a skill in chat, requires host computer use to be off');

  await expect(page.locator('.customize-summary')).toHaveText('1 skill');
  await expect(page.locator('.customize-skill-list')).toContainText('Release notes');
  await expect(page.getByRole('navigation',{name:'Skills pages'}).getByRole('button',{name:/Installed/})).toContainText('1');
  await expect(page.getByRole('button',{name:'Add',exact:true})).toHaveCount(0);
  await expect(page.getByRole('button',{name:/GitHub sources/})).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Sync',exact:true})).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Sync all GitHub skills'})).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Refresh skills'})).toBeEnabled();

  const allowed = [...WEB_SKILL_ALLOWED];
  const initial = await page.evaluate(() => ({calls:(window as any).__calls,blocked:(window as any).__blockedCalls}));
  expect(initial.blocked).toEqual([]);
  expect(initial.calls.length).toBeGreaterThan(0);
  expect(initial.calls.every((command:string)=>allowed.includes(command))).toBe(true);
  expect(initial.calls).toContain('skills_list');

  const before = initial.calls.length;
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect.poll(() => page.evaluate(() => (window as any).__calls.length)).toBe(before + 3);
  const refreshed = await page.evaluate(() => ({calls:(window as any).__calls,blocked:(window as any).__blockedCalls}));
  expect(refreshed.blocked).toEqual([]);
  expect(refreshed.calls.slice(-3)).toEqual(['skills_list','skills_matrix','skill_manager_list']);
  expect(refreshed.calls.every((command:string)=>allowed.includes(command))).toBe(true);
  await expect(page.locator('.customize-error')).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
});

test('web mode keeps installed detail, search and lifecycle management without blocked previews', async ({page}) => {
  await openCustomizeWeb(page);
  const allowed = [...WEB_SKILL_ALLOWED];
  const search = page.getByRole('searchbox',{name:'Search installed skills'});
  await search.fill('release');
  await expect(page.locator('.customize-summary')).toHaveText('1 skill');
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
  await search.fill('missing');
  await expect(page.getByText('No matching skills')).toBeVisible();
  await search.fill('');

  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  await expect(detail).toContainText('INSTALLED PACKAGE');
  await expect(detail.getByRole('region',{name:'Skill file content'})).toContainText('File previews are only available in the desktop app.');
  await expect(detail.getByRole('button',{name:'SKILL.md'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Rendered'})).toHaveCount(0);
  await expect(detail.getByRole('button',{name:'Raw'})).toHaveCount(0);

  const toggle = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await expect(toggle).not.toBeChecked();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeEnabled();
  let state = await page.evaluate(() => ({calls:(window as any).__calls,blocked:(window as any).__blockedCalls}));
  expect(state.blocked).toEqual([]);
  expect(state.calls).not.toContain('skills_preview_file');
  expect(state.calls).not.toContain('skills_github_preview_file');

  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('enabled for Codex');
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await detail.getByRole('button',{name:'Try in chat'}).click();
  await expect.poll(() => page.evaluate(() => (window as any).__trySkillRequests)).toEqual([{id:'release-notes',harness:'codex'}]);
  await toggle.uncheck();
  await expect(toggle).not.toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('disabled for Codex');

  await detail.getByRole('button',{name:'Uninstall',exact:true}).click();
  await expect(detail.getByRole('button',{name:'Confirm uninstall'})).toBeEnabled();
  await detail.getByRole('button',{name:'Confirm uninstall'}).click();
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toHaveCount(0);
  await expect(page.locator('.customize-toast')).toContainText('uninstalled from the PandaCode library');

  state = await page.evaluate(() => ({calls:(window as any).__calls,blocked:(window as any).__blockedCalls}));
  expect(state.blocked).toEqual([]);
  expect(state.calls.every((command:string)=>allowed.includes(command))).toBe(true);
  expect(state.calls).toContain('skills_activate');
  expect(state.calls).toContain('skills_deactivate');
  expect(state.calls).toContain('skills_remove');
});

test('desktop harness keeps Add, sources, sync and file preview capabilities', async ({page}) => {
  await openCustomize(page);
  await expect(page.getByRole('note',{name:'Desktop-only skill features'})).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Add',exact:true})).toBeEnabled();
  await expect(page.getByRole('button',{name:/GitHub sources/})).toBeVisible();

  const before = await page.evaluate(() => (window as any).__calls.length);
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect.poll(() => page.evaluate(() => (window as any).__calls.length)).toBeGreaterThan(before);
  await expect.poll(() => page.evaluate(() => (window as any).__calls.filter((command:string)=>command==='skills_list').length)).toBeGreaterThanOrEqual(2);
  const calls = await page.evaluate(() => (window as any).__calls);
  expect(calls).toContain('skills_source_list');
  expect(calls).toContain('skills_sync_policy');
  expect(calls).toContain('skills_sync_report');
  expect(calls).toContain('skills_icons');

  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button',{name:'Scan repository'}).click();
  await expect(page.getByRole('region',{name:'Discovered GitHub skills'})).toContainText('Found 3 skills');
  await page.getByRole('button',{name:'GitHub sources'}).click();
  await expect(page.getByRole('button',{name:'Sync all GitHub skills'})).toBeVisible();
  await page.getByRole('navigation',{name:'Skills pages'}).getByRole('button',{name:/Installed/}).click();

  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  await expect(detail.getByRole('region',{name:'Skill file content'})).toContainText('Release notes');
  await expect(detail.getByRole('tree',{name:'Package file tree'}).getByRole('button',{name:'SKILL.md'})).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Raw'})).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Rendered'})).toBeEnabled();
});

test('web matrix read failure keeps the installed list truthful and disables Try until Refresh recovers', async ({page}) => {
  await openCustomizeWeb(page, {fail:{skills_matrix:'Stubbed harness status read failed.'}});
  await expect(page.locator('.customize-loading')).toHaveCount(0);
  await expect(page.locator('.customize-summary')).toHaveText('1 skill');
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
  await expect(page.locator('.customize-read-error')).toContainText('Harness activation status unavailable: Stubbed harness status read failed.');
  const unavailable = page.locator('.customize-notice.customize-unavailable');
  await expect(unavailable).toContainText('Harness activation status is unavailable');

  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  await expect(detail).not.toContainText('No supported harness is installed');
  await expect(detail).toContainText('PandaCode cannot tell which harnesses are installed');
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();

  await clearFailure(page,'skills_matrix');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(unavailable).toHaveCount(0);
  await expect(detail).not.toContainText('PandaCode cannot tell which harnesses are installed');
  const toggle = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await expect(toggle).toBeEnabled();
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
});

test('web subsequent matrix failure preserves last validated rows with disabled controls until Refresh recovers', async ({page}) => {
  await openCustomizeWeb(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const codex = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  const claude = detail.getByRole('checkbox',{name:'Enable Release notes for Claude Code'});
  await codex.check();
  await expect(codex).toBeChecked();
  await claude.check();
  await expect(claude).toBeChecked();
  await expect(page.locator('.customize-dialog-toast')).toContainText('enabled for Claude Code');

  await page.evaluate(() => (window as any).__skills.edit('release-notes','codex','user'));
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.getByRole('button',{name:'Reactivate'})).toBeVisible();

  await failCommand(page,'skills_matrix','Stubbed matrix refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Harness activation status unavailable: Stubbed matrix refresh failed.');
  await expect(page.locator('.customize-notice.customize-unavailable')).toContainText('Harness activation status is unavailable');
  await expect(codex).toBeChecked();
  await expect(codex).toBeDisabled();
  await expect(claude).toBeChecked();
  await expect(claude).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Reactivate'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();

  await clearFailure(page,'skills_matrix');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.locator('.customize-notice.customize-unavailable')).toHaveCount(0);
  await expect(codex).toBeEnabled();
  await expect(claude).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Reactivate'})).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
});

test('web manager read failure marks switch state unavailable and disables Try until Refresh recovers', async ({page}) => {
  await openCustomizeWeb(page, {fail:{skill_manager_list:'Stubbed Skills Manager read failed.'}});
  await expect(page.locator('.customize-read-error')).toContainText('Skills Manager status unavailable: Stubbed Skills Manager read failed.');
  await expect(page.locator('.customize-notice.customize-unavailable')).toContainText('Skills Manager switch status is unavailable');

  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const toggle = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(detail.getByText('Installed; Skills Manager status unavailable')).toBeVisible();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await expect(detail.getByText('Switched off in Settings → Tools → Skills for all projects.',{exact:false})).toHaveCount(0);

  await clearFailure(page,'skill_manager_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.locator('.customize-notice.customize-unavailable')).toHaveCount(0);
  await expect(detail.getByText('Installed; Skills Manager status unavailable')).toHaveCount(0);
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
});

test('web subsequent manager failure hides a stale off state and restores it after Refresh', async ({page}) => {
  await openCustomizeWeb(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable Release notes for Codex'}).check();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await page.evaluate(() => {
    (window as any).__managerOffSkills.add('Release notes');
    window.dispatchEvent(new CustomEvent('pandacode:skill-manager-changed'));
  });
  await expect(detail.getByText('Switched off in Settings → Tools → Skills for all projects.',{exact:false})).toBeVisible();
  await expect(detail.getByText('Installed; off in Skills')).toBeVisible();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();

  await failCommand(page,'skill_manager_list','Stubbed manager refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Skills Manager status unavailable: Stubbed manager refresh failed.');
  await expect(detail.getByText('Switched off in Settings → Tools → Skills for all projects.',{exact:false})).toHaveCount(0);
  await expect(detail.getByText('Installed; off in Skills')).toHaveCount(0);
  await expect(detail.getByText('Installed; Skills Manager status unavailable')).toBeVisible();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).not.toContainText('Off in Settings → Tools → Skills');

  await clearFailure(page,'skill_manager_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(detail.getByText('Switched off in Settings → Tools → Skills for all projects.',{exact:false})).toBeVisible();
  await expect(detail.getByText('Installed; off in Skills')).toBeVisible();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
});

test('web skill list failures surface truthfully, recover or preserve the list, and clear on Refresh', async ({page}) => {
  await openCustomizeWeb(page, {fail:{skills_list:'Stubbed list read failed.'}, waitForSkill:false});
  await expect(page.locator('.customize-loading')).toContainText('Unable to load the skill library.');
  await expect(page.locator('.customize-read-error')).toContainText('Skill library unavailable: Stubbed list read failed.');
  await expect(page.getByText('No skills installed')).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toHaveCount(0);
  const installedTab = page.getByRole('navigation',{name:'Skills pages'}).getByRole('button',{name:/Installed/});
  await expect(installedTab).toBeVisible();
  await expect(installedTab.locator('small')).toHaveCount(0);
  await expect(installedTab).not.toContainText('0');

  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-loading')).toHaveCount(0);
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
  await expect(page.locator('.customize-summary')).toHaveText('1 skill');
  await expect(installedTab.locator('small')).toHaveText('1');

  await failCommand(page,'skills_list','Stubbed list refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Skill library unavailable: Stubbed list refresh failed.');
  await expect(page.locator('.customize-loading')).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
  await expect(page.locator('.customize-summary')).toHaveText('1 skill');
  await expect(installedTab.locator('small')).toHaveCount(0);

  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
  await expect(installedTab.locator('small')).toHaveText('1');
});

test('web denied activation and deactivation keep prior state, show the refusal and never toast success', async ({page}) => {
  const refusal = "Computer use is on, so a browser tab can't run this: it could start a program with PandaCode's Accessibility and Screen Recording access. Use the desktop app, or turn computer use off.";
  await openCustomizeWeb(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const toggle = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});

  await failCommand(page,'skills_activate',refusal);
  await toggle.click();
  await expect(page.locator('.customize-error')).toContainText(refusal);
  await expect(detail.locator('.customize-dialog-error')).toContainText(refusal);
  await expect(toggle).not.toBeChecked();
  await expect(page.locator('.customize-toast')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-toast')).toHaveCount(0);
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  expect(await page.evaluate(() => (window as any).__trySkillRequests)).toEqual([]);

  await clearFailure(page,'skills_activate');
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('enabled for Codex');

  await failCommand(page,'skills_deactivate',refusal);
  await toggle.click();
  await expect(page.locator('.customize-error')).toContainText(refusal);
  await expect(detail.locator('.customize-dialog-error')).toContainText(refusal);
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-toast')).toHaveCount(0);

  await clearFailure(page,'skills_deactivate');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-error')).toHaveCount(0);
  await expect(toggle).toBeChecked();
  await toggle.uncheck();
  await expect(toggle).not.toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('disabled for Codex');
});

test('desktop denied lifecycle changes keep prior state and show the refusal', async ({page}) => {
  const refusal = "Computer use is on, so a browser tab can't run this: it could start a program with PandaCode's Accessibility and Screen Recording access. Use the desktop app, or turn computer use off.";
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const toggle = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});

  await failCommand(page,'skills_activate',refusal);
  await toggle.click();
  await expect(page.locator('.customize-error')).toContainText(refusal);
  await expect(toggle).not.toBeChecked();
  await expect(page.locator('.customize-toast')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-toast')).toHaveCount(0);

  await clearFailure(page,'skills_activate');
  await toggle.check();
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toContainText('enabled for Codex');

  await failCommand(page,'skills_deactivate',refusal);
  await toggle.click();
  await expect(page.locator('.customize-error')).toContainText(refusal);
  await expect(toggle).toBeChecked();
  await expect(page.locator('.customize-toast')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-toast')).toHaveCount(0);

  await clearFailure(page,'skills_deactivate');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-error')).toHaveCount(0);
  await expect(toggle).toBeChecked();
});

test('desktop matrix failure preserves last validated harnesses and disables controls until Refresh recovers', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const toggle = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await expect(toggle).toBeEnabled();

  await failCommand(page,'skills_matrix','Stubbed desktop matrix failure.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Harness activation status unavailable: Stubbed desktop matrix failure.');
  await expect(page.locator('.customize-notice.customize-unavailable')).toContainText('Harness activation status is unavailable');
  await expect(detail).not.toContainText('No supported harness is installed');
  await expect(toggle).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();

  await clearFailure(page,'skills_matrix');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.locator('.customize-notice.customize-unavailable')).toHaveCount(0);
  await expect(toggle).toBeEnabled();
});

test('desktop source and sync policy failures surface errors instead of silently keeping old state', async ({page}) => {
  await openCustomize(page);
  for (const command of ['skills_source_list','skills_sync_policy']) {
    await failCommand(page,command,`Stubbed ${command} failure.`);
    await page.getByRole('button',{name:'Refresh skills'}).click();
    await expect(page.locator('.customize-error')).toContainText(`Stubbed ${command} failure.`);
    await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
    await clearFailure(page,command);
    await page.getByRole('button',{name:'Refresh skills'}).click();
    await expect(page.locator('.customize-error')).toHaveCount(0);
    await expect(page.getByRole('button',{name:'Inspect Release notes'})).toBeVisible();
  }
});

test('web subsequent list failure keeps a stale read-only list and blocks list actions until Refresh recovers', async ({page}) => {
  await openCustomizeWeb(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const claude = detail.getByRole('checkbox',{name:'Enable Release notes for Claude Code'});
  const codex = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await claude.check();
  await expect(claude).toBeChecked();
  await codex.check();
  await expect(codex).toBeChecked();
  await page.evaluate(() => (window as any).__skills.edit('release-notes','codex','user'));
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.getByRole('button',{name:'Reactivate'})).toBeVisible();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();

  await failCommand(page,'skills_list','Stubbed list refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Skill library unavailable: Stubbed list refresh failed.');
  const stale = page.locator('.customize-notice.customize-unavailable');
  await expect(stale).toContainText('The installed skill list is stale and read-only');
  await expect(stale).toContainText('disabled until a successful Refresh');
  await expect(page.locator('.customize-skill-list')).toContainText('Release notes');
  await expect(page.locator('.customize-summary')).toHaveText('1 skill');
  await expect(detail).toContainText('The installed skill list is stale and read-only');
  await expect(claude).toBeChecked();
  await expect(claude).toBeDisabled();
  await expect(codex).toBeChecked();
  await expect(codex).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Reactivate'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeDisabled();

  const mutations = (calls: string[]) => calls.filter(command => ['skills_activate','skills_deactivate','skills_remove'].includes(command));
  const before = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  await page.evaluate(() => {
    const input=document.querySelector<HTMLInputElement>('input[data-customize-harness="codex"][data-id="release-notes"]')!;
    input.checked=false;
    input.dispatchEvent(new Event('change',{bubbles:true}));
  });
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="reactivate-skill"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="try-skill"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="uninstall-skill"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(page.locator('.customize-dialog-error')).toContainText('stale and read-only');
  const after = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  expect(mutations(after.calls)).toEqual(mutations(before.calls));
  expect(after.tries).toEqual(before.tries);

  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(stale).toHaveCount(0);
  await expect(detail).not.toContainText('The installed skill list is stale and read-only');
  await expect(page.locator('.customize-summary')).toHaveText('1 skill');
  await expect(claude).toBeEnabled();
  await expect(codex).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Reactivate'})).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeEnabled();
  await detail.getByRole('button',{name:'Try in chat'}).click();
  await expect.poll(() => page.evaluate(() => (window as any).__trySkillRequests))
    .toEqual([{id:'release-notes',harness:'claude'}]);
});

test('web failed list refresh clears pending activation consent and a stale hash invalidates confirmation without host calls', async ({page}) => {
  await openCustomizeWeb(page);
  await page.evaluate(() => (window as any).__skills.importFolder('/tmp/setup','skill'));
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await page.getByRole('button',{name:'Inspect setup'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const toggle = detail.getByRole('checkbox',{name:'Enable setup for Codex'});
  await toggle.click();
  await expect(detail.locator('.customize-skill-consent')).toBeVisible();

  await failCommand(page,'skills_list','Stubbed setup list refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-notice.customize-unavailable')).toContainText('The installed skill list is stale and read-only');
  await expect(detail.locator('.customize-skill-consent')).toHaveCount(0);
  await expect(detail.getByRole('button',{name:'I reviewed the findings. Enable anyway'})).toHaveCount(0);
  await expect(toggle).toBeDisabled();
  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(toggle).toBeEnabled();
  await expect(detail.locator('.customize-skill-consent')).toHaveCount(0);

  await toggle.click();
  await expect(detail.locator('.customize-skill-consent')).toBeVisible();
  const oldSha = await detail.locator('.customize-skill-consent').getAttribute('data-sha256');
  expect(oldSha).toMatch(/^[0-9a-f]{64}$/);
  await expect(detail.getByRole('button',{name:'I reviewed the findings. Enable anyway'})).toHaveAttribute('data-sha256',oldSha!);
  await page.evaluate(() => {
    const button=document.querySelector<HTMLElement>('[data-customize="confirm-activation"]')!;
    (window as any).__staleConfirm=button.cloneNode(true);
  });
  await patchListedSkill(page,'setup',{sha256:'f'.repeat(64)});
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.locator('.customize-skill-consent')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-error')).toContainText('confirmation was cleared');
  const beforeClick = await page.evaluate(() => (window as any).__calls.length);
  await page.evaluate(() => {
    const host=document.getElementById('host')!;
    host.appendChild((window as any).__staleConfirm);
    (window as any).__staleConfirm.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(page.locator('.customize-dialog-error')).toContainText('stale');
  expect((await page.evaluate(() => (window as any).__calls)).slice(beforeClick)).toEqual([]);
  await expect(detail.locator('.customize-skill-consent')).toHaveCount(0);

  await resetListedSkillPatches(page);
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.locator('.customize-skill-consent')).toHaveCount(0);
  await toggle.click();
  await expect(detail.locator('.customize-skill-consent')).toBeVisible();
  await patchListedSkill(page,'setup',{acknowledged:oldSha!});
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.locator('.customize-skill-consent')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-error')).toContainText('confirmation was cleared');
  expect(await page.evaluate(() => (window as any).__calls.filter((command:string)=>command==='skills_activate'))).toEqual([]);
});

test('desktop failed list refresh clears pending replacement and uninstall warnings and blocks actions until Refresh recovers', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => (window as any).__skills.plantUnmanaged('release-notes','codex','user'));
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const toggle = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await toggle.click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  await expect(detail.getByRole('button',{name:'Back up and replace'})).toBeEnabled();

  await failCommand(page,'skills_list','Stubbed desktop list refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Skill library unavailable: Stubbed desktop list refresh failed.');
  await expect(page.locator('.customize-notice.customize-unavailable')).toContainText('The installed skill list is stale and read-only');
  await expect(page.locator('.customize-skill-list')).toContainText('Release notes');
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  await expect(toggle).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeDisabled();

  const mutations = (calls: string[]) => calls.filter(command => ['skills_activate','skills_deactivate','skills_remove'].includes(command));
  const before = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  await page.evaluate(() => {
    const input=document.querySelector<HTMLInputElement>('input[data-customize-harness="codex"][data-id="release-notes"]')!;
    input.checked=true;
    input.dispatchEvent(new Event('change',{bubbles:true}));
  });
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="try-skill"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="uninstall-skill"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  const after = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  expect(mutations(after.calls)).toEqual(mutations(before.calls));
  expect(after.tries).toEqual([]);
  await expect(page.locator('.customize-dialog-error')).toContainText('stale and read-only');

  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.locator('.customize-notice.customize-unavailable')).toHaveCount(0);
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  await expect(toggle).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeEnabled();

  await detail.getByRole('button',{name:'Uninstall',exact:true}).click();
  await expect(detail.locator('.customize-uninstall-confirm')).toBeVisible();
  await expect(detail.getByRole('button',{name:'Confirm uninstall'})).toBeEnabled();
  await failCommand(page,'skills_list','Stubbed second desktop list refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Skill library unavailable: Stubbed second desktop list refresh failed.');
  await expect(detail.locator('.customize-uninstall-confirm')).toHaveCount(0);
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Confirm uninstall'})).toHaveCount(0);
  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(detail.locator('.customize-uninstall-confirm')).toHaveCount(0);
  await expect(toggle).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeEnabled();
});

test('desktop stale skill hash invalidates pending replacement and uninstall confirmations without host calls', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => (window as any).__skills.plantUnmanaged('release-notes','codex','user'));
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable Release notes for Codex'}).click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  const oldSha = await detail.locator('.customize-replace-confirm').getAttribute('data-sha256');
  expect(oldSha).toMatch(/^[0-9a-f]{64}$/);
  await page.evaluate(() => {
    const button=document.querySelector<HTMLElement>('[data-customize="confirm-replacement"]')!;
    (window as any).__staleReplacement=button.cloneNode(true);
  });
  await patchListedSkill(page,'release-notes',{sha256:'e'.repeat(64)});
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-error')).toContainText('confirmation was cleared');
  const beforeReplacementClick = await page.evaluate(() => (window as any).__calls.length);
  await page.evaluate(() => {
    const host=document.getElementById('host')!;
    host.appendChild((window as any).__staleReplacement);
    (window as any).__staleReplacement.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(page.locator('.customize-dialog-error')).toContainText('stale');
  expect((await page.evaluate(() => (window as any).__calls)).slice(beforeReplacementClick)
    .filter((command:string)=>['skills_activate','skills_deactivate','skills_remove'].includes(command))).toEqual([]);
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);

  await resetListedSkillPatches(page);
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await detail.getByRole('button',{name:'Uninstall',exact:true}).click();
  await expect(detail.locator('.customize-uninstall-confirm')).toBeVisible();
  await expect(detail.locator('.customize-uninstall-confirm')).toHaveAttribute('data-sha256',oldSha!);
  await page.evaluate(() => {
    const button=document.querySelector<HTMLElement>('[data-customize="confirm-uninstall"]')!;
    (window as any).__staleUninstall=button.cloneNode(true);
  });
  await patchListedSkill(page,'release-notes',{sha256:'d'.repeat(64)});
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.locator('.customize-uninstall-confirm')).toHaveCount(0);
  await expect(page.locator('.customize-dialog-error')).toContainText('confirmation was cleared');
  const beforeUninstallClick = await page.evaluate(() => (window as any).__calls.length);
  await page.evaluate(() => {
    const host=document.getElementById('host')!;
    host.appendChild((window as any).__staleUninstall);
    (window as any).__staleUninstall.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(page.locator('.customize-dialog-error')).toContainText('stale');
  expect((await page.evaluate(() => (window as any).__calls)).slice(beforeUninstallClick)
    .filter((command:string)=>['skills_activate','skills_deactivate','skills_remove'].includes(command))).toEqual([]);
  await expect(detail.locator('.customize-uninstall-confirm')).toHaveCount(0);
});

test('desktop replacement confirmation is invalidated when acknowledgement state changes for the same hash', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => {
    const skills=(window as any).__skills;
    skills.importFolder('/tmp/setup','skill');
    skills.plantUnmanaged('setup','codex','user');
  });
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await page.getByRole('button',{name:'Inspect setup'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable setup for Codex'}).click();
  await expect(detail.locator('.customize-skill-consent')).toBeVisible();
  await detail.getByRole('button',{name:'I reviewed the findings. Enable anyway'}).click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  const oldSha = await detail.locator('.customize-replace-confirm').getAttribute('data-sha256');
  expect(oldSha).toMatch(/^[0-9a-f]{64}$/);
  await page.evaluate(() => {
    const button=document.querySelector<HTMLElement>('[data-customize="confirm-replacement"]')!;
    (window as any).__staleAckReplacement=button.cloneNode(true);
  });

  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  const cleared = page.locator('.customize-dialog-error');
  await expect(cleared).toContainText('confirmation was cleared');
  await expect(cleared).toContainText('content hash');
  await expect(cleared).toContainText('acknowledgement');
  const before = await page.evaluate(() => (window as any).__calls.length);
  await page.evaluate(() => {
    const host=document.getElementById('host')!;
    host.appendChild((window as any).__staleAckReplacement);
    (window as any).__staleAckReplacement.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(cleared).toContainText('stale');
  await expect(cleared).toContainText('content hash');
  await expect(cleared).toContainText('acknowledgement');
  expect((await page.evaluate(() => (window as any).__calls)).slice(before)
    .filter((command:string)=>['skills_activate','skills_deactivate','skills_remove'].includes(command))).toEqual([]);
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
});

test('a stale two-client consent cannot acknowledge or activate a newer revision without Refresh', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => (window as any).__skills.importFolder('/tmp/setup','skill'));
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await page.getByRole('button',{name:'Inspect setup'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable setup for Codex'}).click();
  await expect(detail.locator('.customize-skill-consent')).toBeVisible();
  const oldSha=await detail.locator('.customize-skill-consent').getAttribute('data-sha256');
  const newSha=await page.evaluate(() => (window as any).__skills.call('skills_import_github',
    {repo:'acme/reviewed',path:'skills/setup',gitRef:null,kind:'skill'}).sha256);
  expect(newSha).not.toBe(oldSha);
  await detail.getByRole('button',{name:'I reviewed the findings. Enable anyway'}).click();
  await expect(page.locator('.customize-dialog-error')).toContainText(/stale|changed/i);
  const current=await page.evaluate(() => (window as any).__skills.list().find((item:any)=>item.id==='setup'));
  expect(current.sha256).toBe(newSha);
  expect(current.acknowledged).toBeNull();
  expect(current.activations).toEqual([]);
});

test('a stale two-client replacement confirmation cannot touch the newer revision without Refresh', async ({page}) => {
  await openCustomize(page);
  await page.evaluate(() => (window as any).__skills.plantUnmanaged('release-notes','codex','user'));
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('checkbox',{name:'Enable Release notes for Codex'}).click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  const oldSha=await detail.locator('.customize-replace-confirm').getAttribute('data-sha256');
  const newSha=await page.evaluate(() => (window as any).__skills.call('skills_import_github',
    {repo:'acme/reviewed',path:'skills/release-notes',gitRef:null,kind:'skill'}).sha256);
  expect(newSha).not.toBe(oldSha);
  await detail.getByRole('button',{name:'Back up and replace'}).click();
  await expect(page.locator('.customize-dialog-error')).toContainText(/stale|changed/i);
  const current=await page.evaluate(() => (window as any).__skills.list().find((item:any)=>item.id==='release-notes'));
  expect(current.sha256).toBe(newSha);
  expect(current.activations).toEqual([]);
});

test('a stale two-client uninstall confirmation cannot remove the newer revision without Refresh', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail=page.getByRole('region',{name:'Read-only skill preview'});
  await detail.getByRole('button',{name:'Uninstall',exact:true}).click();
  await expect(detail.locator('.customize-uninstall-confirm')).toBeVisible();
  const oldSha=await detail.locator('.customize-uninstall-confirm').getAttribute('data-sha256');
  const newSha=await page.evaluate(() => (window as any).__skills.call('skills_import_github',
    {repo:'acme/reviewed',path:'skills/release-notes',gitRef:null,kind:'skill'}).sha256);
  expect(newSha).not.toBe(oldSha);
  await detail.getByRole('button',{name:'Confirm uninstall'}).click();
  await expect(page.locator('.customize-dialog-error')).toContainText(/stale|changed/i);
  const current=await page.evaluate(() => (window as any).__skills.list().find((item:any)=>item.id==='release-notes'));
  expect(current).toBeTruthy();
  expect(current.sha256).toBe(newSha);
});

test('desktop stale list disables failed sync Retry and blocks the handler until Refresh recovers', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Add',exact:true}).click();
  await page.getByRole('menuitem',{name:'GitHub link'}).click();
  await page.getByRole('textbox',{name:'GitHub URL'}).fill('https://github.com/you/agent-skills');
  await page.getByRole('button',{name:'Scan repository'}).click();
  await page.getByRole('region',{name:'Discovered GitHub skills'}).getByRole('checkbox').nth(1).check();
  await page.getByRole('button',{name:'Import selected (1)'}).click();
  await expect(page.getByRole('region',{name:'Skill operation status'})).toContainText('Completed successfully');
  await page.evaluate(() => { (window as any).__scenario='sync-busy'; });
  await page.getByRole('button',{name:'GitHub sources'}).click();
  await page.getByRole('button',{name:'Sync all GitHub skills'}).click();
  const status = page.getByRole('region',{name:'Skill operation status'});
  await expect(status).toContainText('Operation failed');
  const retry = status.getByRole('button',{name:/Retry failed/});
  await expect(retry).toBeEnabled();

  await failCommand(page,'skills_list','Stubbed list refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-notice.customize-unavailable')).toContainText('The installed skill list is stale and read-only');
  await expect(retry).toBeDisabled();
  const before = await page.evaluate(() => (window as any).__calls.length);
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="retry-failed"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(page.locator('.customize-error:not(.customize-read-error)')).toContainText('stale and read-only');
  const staleCalls = await page.evaluate(() => (window as any).__calls);
  expect(staleCalls.slice(before)).not.toContain('skills_sync_tracked');
  expect(staleCalls.slice(before)).toEqual([]);

  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.locator('.customize-notice.customize-unavailable')).toHaveCount(0);
  await expect(retry).toBeEnabled();
});

test('web pending refresh suspends freshness and blocks old confirmations, toggles and Try until the deferred list resolves', async ({page}) => {
  await openCustomizeWeb(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const claude = detail.getByRole('checkbox',{name:'Enable Release notes for Claude Code'});
  const codex = detail.getByRole('checkbox',{name:'Enable Release notes for Codex'});
  await claude.check();
  await expect(claude).toBeChecked();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await page.evaluate(() => (window as any).__skills.plantUnmanaged('release-notes','codex','user'));
  await codex.click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  const oldSha = await detail.locator('.customize-replace-confirm').getAttribute('data-sha256');
  expect(oldSha).toMatch(/^[0-9a-f]{64}$/);
  await page.evaluate(() => {
    const button=document.querySelector<HTMLElement>('[data-customize="confirm-replacement"]')!;
    (window as any).__stalePendingConfirm=button.cloneNode(true);
  });
  const newSha='e'.repeat(64);
  const activations = await page.evaluate(sha => (window as any).__skills.list()
    .find((item:any)=>item.id==='release-notes').activations.map((a:any)=>({...a,sha256:sha})), newSha);
  await patchListedSkill(page,'release-notes',{sha256:newSha,activations});
  await page.evaluate(() => (window as any).__deferCommand('skills_list'));
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect.poll(() => page.evaluate(() => !!(window as any).__deferred?.skills_list)).toBe(true);
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  const refreshingNotice = page.locator('.customize-notice.customize-unavailable');
  await expect(refreshingNotice).toContainText('Refreshing the installed skill list');
  await expect(refreshingNotice).toContainText('temporarily read-only');
  await expect(refreshingNotice).not.toContainText('latest refresh failed');
  await expect(page.locator('.customize-skill-list')).toContainText('Release notes');
  await expect(claude).toBeDisabled();
  await expect(codex).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeDisabled();
  const mutations = (calls: string[]) => calls.filter(command=>['skills_activate','skills_deactivate','skills_remove'].includes(command));
  const before = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  await page.evaluate(() => {
    const host=document.getElementById('host')!;
    host.appendChild((window as any).__stalePendingConfirm);
    (window as any).__stalePendingConfirm.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(page.locator('.customize-dialog-error')).toContainText('stale and read-only');
  await page.evaluate(() => {
    const input=document.querySelector<HTMLInputElement>('input[data-customize-harness="codex"][data-id="release-notes"]')!;
    input.checked=true;
    input.dispatchEvent(new Event('change',{bubbles:true}));
  });
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="try-skill"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  const during = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  expect(mutations(during.calls)).toEqual(mutations(before.calls));
  expect(during.tries).toEqual(before.tries);
  await page.evaluate(() => (window as any).__releaseCommand('skills_list'));
  await expect(page.locator('.customize-notice.customize-unavailable')).toHaveCount(0);
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  await expect(claude).toBeEnabled();
  await expect(codex).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await detail.getByRole('button',{name:'Try in chat'}).click();
  await expect.poll(() => page.evaluate(() => (window as any).__trySkillRequests))
    .toEqual([{id:'release-notes',harness:'claude'}]);
  await codex.click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  await expect(detail.locator('.customize-replace-confirm')).toHaveAttribute('data-sha256',newSha);
  expect(oldSha).not.toBe(newSha);
});

test('desktop required-read failure suspends the old list and clears confirmations until retry loads the new hash', async ({page}) => {
  await openCustomize(page);
  await page.getByRole('button',{name:'Inspect Release notes'}).click();
  const detail = page.getByRole('region',{name:'Read-only skill preview'});
  const claude = detail.getByRole('checkbox',{name:'Enable Release notes for Claude Code'});
  await claude.check();
  await expect(claude).toBeChecked();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await page.evaluate(() => (window as any).__skills.plantUnmanaged('release-notes','codex','user'));
  await detail.getByRole('checkbox',{name:'Enable Release notes for Codex'}).click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  await page.evaluate(() => {
    const button=document.querySelector<HTMLElement>('[data-customize="confirm-replacement"]')!;
    (window as any).__staleRequiredConfirm=button.cloneNode(true);
  });
  const newSha='f'.repeat(64);
  const activations = await page.evaluate(sha => (window as any).__skills.list()
    .find((item:any)=>item.id==='release-notes').activations.map((a:any)=>({...a,sha256:sha})), newSha);
  await patchListedSkill(page,'release-notes',{sha256:newSha,activations});
  await failCommand(page,'skills_source_list','Stubbed source refresh failed.');
  await page.evaluate(() => (window as any).__deferCommand('skills_source_list'));
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect.poll(() => page.evaluate(() => !!(window as any).__deferred?.skills_source_list)).toBe(true);
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  await expect(detail.getByRole('checkbox',{name:'Enable Release notes for Claude Code'})).toBeDisabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeDisabled();
  await page.evaluate(() => (window as any).__releaseCommand('skills_source_list'));
  const requiredError = page.locator('.customize-error:not(.customize-read-error)');
  await expect(requiredError).toContainText('Stubbed source refresh failed.');
  const staleNotice = page.locator('.customize-notice.customize-unavailable');
  await expect(staleNotice).toContainText('The installed skill list is stale and read-only');
  await expect(staleNotice).toContainText('latest refresh failed');
  await expect(page.locator('.customize-skill-list')).toContainText('Release notes');
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  const mutations = (calls: string[]) => calls.filter(command=>['skills_activate','skills_deactivate','skills_remove'].includes(command));
  const before = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  await page.evaluate(() => {
    const host=document.getElementById('host')!;
    host.appendChild((window as any).__staleRequiredConfirm);
    (window as any).__staleRequiredConfirm.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  await expect(page.locator('.customize-dialog-error')).toContainText('stale and read-only');
  await page.evaluate(() => {
    const input=document.querySelector<HTMLInputElement>('input[data-customize-harness="codex"][data-id="release-notes"]')!;
    input.checked=true;
    input.dispatchEvent(new Event('change',{bubbles:true}));
  });
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-customize="try-skill"]')!.dispatchEvent(new MouseEvent('click',{bubbles:true}));
  });
  const during = await page.evaluate(() => ({calls:(window as any).__calls,tries:(window as any).__trySkillRequests}));
  expect(mutations(during.calls)).toEqual(mutations(before.calls));
  expect(during.tries).toEqual(before.tries);

  await clearFailure(page,'skills_source_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toHaveCount(0);
  await expect(page.locator('.customize-error')).toHaveCount(0);
  await expect(staleNotice).toHaveCount(0);
  await expect(detail.getByRole('checkbox',{name:'Enable Release notes for Claude Code'})).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Try in chat'})).toBeEnabled();
  await expect(detail.getByRole('button',{name:'Uninstall',exact:true})).toBeEnabled();
  await expect(detail.locator('.customize-replace-confirm')).toHaveCount(0);
  await detail.getByRole('checkbox',{name:'Enable Release notes for Codex'}).click();
  await expect(detail.locator('.customize-replace-confirm')).toBeVisible();
  await expect(detail.locator('.customize-replace-confirm')).toHaveAttribute('data-sha256',newSha);
  await detail.getByRole('button',{name:'Back up and replace'}).click();
  await expect(page.locator('.customize-toast')).toContainText('enabled for Codex');
});

test('web stale empty list is not claimed as current and fresh empty restores zero count', async ({page}) => {
  await openCustomizeWeb(page);
  await page.evaluate(() => {
    const skills=(window as any).__skills;
    for (const id of ['release-notes','no-force-push']) {
      const item=skills.list().find((entry:any)=>entry.id===id);
      skills.call('skills_remove',{id,expectedSha256:item.sha256,expectedAcknowledged:item.acknowledged});
    }
  });
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-summary')).toHaveText('0 skills');
  await expect(page.locator('.customize-empty')).toContainText('No skills installed');
  const installedTab = page.getByRole('navigation',{name:'Skills pages'}).getByRole('button',{name:/Installed/});
  await expect(installedTab.locator('small')).toHaveText('0');

  await failCommand(page,'skills_list','Stubbed empty list refresh failed.');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-read-error')).toContainText('Skill library unavailable: Stubbed empty list refresh failed.');
  const empty = page.locator('.customize-empty');
  await expect(empty).toContainText('Skill list stale');
  await expect(empty).toContainText('previous validated list was empty but is no longer current');
  await expect(empty).not.toContainText('No skills installed');
  await expect(page.locator('.customize-summary')).toHaveText('Stale');
  await expect(installedTab.locator('small')).toHaveCount(0);
  const stale = page.locator('.customize-notice.customize-unavailable');
  await expect(stale).toContainText('The installed skill list is stale and read-only');

  await clearFailure(page,'skills_list');
  await page.getByRole('button',{name:'Refresh skills'}).click();
  await expect(page.locator('.customize-empty')).toContainText('No skills installed');
  await expect(page.locator('.customize-summary')).toHaveText('0 skills');
  await expect(installedTab.locator('small')).toHaveText('0');
});

