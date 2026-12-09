import test from 'node:test';
import assert from 'node:assert/strict';
import * as saver from '../src/token-saver.ts';
const storage = new Map();
globalThis.localStorage = {getItem: key => storage.get(key) ?? null, setItem: (key,value) => storage.set(key,String(value))};
const direct = {provider:'claude',model:'fable'};
const other = {provider:'claude',model:'opus'};
const ctx = {level:'full',tools:{tools:[{id:'pxpipe',installed:true}]},model:other,workerModels:[direct],prefs:{}};
test('eligible worker enables a tool without promoting the unsupported lead', () => {
  assert.equal(saver.packAvailable('pxpipe',ctx),true);
  assert.match(saver.guidance(['pxpipe'],ctx),/Only workers with supported models/);
  assert.equal(saver.packAvailable('pxpipe',{...ctx,prefs:{pxpipe:false}}),false);
  assert.equal(saver.packAvailable('pxpipe',{...ctx,tools:{tools:[]}}),false);
  assert.equal(saver.packAvailable('pxpipe',{...ctx,workerModels:[other]}),false);
});
test('delegated and direct guidance have different measured configuration identities',()=>{
  storage.clear(); saver.updateThread('t',{packs:['pxpipe']});
  assert.match(saver.contextFor('t',ctx),/Only workers with supported models/);
  assert.equal(saver.threadSaver('t').sentKey,'pxpipe:full:workers');
  assert.equal(saver.contextFor('t',ctx),'');
  assert.match(saver.contextFor('t',{...ctx,model:direct}),/Before reading a large file.*run/);
  assert.equal(saver.threadSaver('t').sentKey,'pxpipe:full');
  assert.match(saver.contextFor('t',ctx),/Only workers with supported models/);
  assert.match(saver.contextFor('t',{...ctx,workerModels:[]}),/: off\./);
});
test('measurement and outgoing guidance use the same configuration identity',()=>{
  storage.clear(); saver.updateThread('measurement',{packs:['pxpipe'],level:'ultra'});
  assert.equal(typeof saver.configurationKey,'function');
  saver.contextFor('measurement',ctx);
  assert.equal(saver.configurationKey(['pxpipe'],{...ctx,level:'ultra'}),saver.threadSaver('measurement').sentKey);
  assert.equal(saver.configurationKey(['pxpipe'],{...ctx,level:'ultra',model:direct}),'pxpipe:ultra');
  assert.equal(saver.configurationKey(['pxpipe'],{...ctx,workerModels:[]}), '');
});
