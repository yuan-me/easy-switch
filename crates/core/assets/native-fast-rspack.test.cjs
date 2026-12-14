const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

module.exports = async function () {
  const window = {};
  vm.runInNewContext(fs.readFileSync(require.resolve('./native-fast-unlock.js'), 'utf8'), {window, URL});
  const api = window.__codexPlusNativeFastUnlock;
  api.runtime.update({enhancementsEnabled:true,codexAppNativeFastUnlock:true,nativeFastLocalApiConfigured:true});
  const ui = 'export const __webpack_modules__={menu(e,t,n){var a=n("auth");n.d(t,{},{U:function(e){let p=e?.hostId??fallback,m=(0,a.auth)(p),h=m?.authMethod==="chatgpt"||m?.authMethod==="personalAccessToken"||m?.authMethod==="amazonBedrock",g=m?.authMethod??null;let q={authMethod:g,hostId:p};return {serviceTierAccess:h}}})}};';
  const request = 'export const request=async function(e,h){let a=await (0,x.auth)(e,h);if("chatgpt"!==a&&"personalAccessToken"!==a&&"amazonBedrock"!==a)return null;let r=await (0,x.requirements)(e,h,{priority:"critical"});return e.query.setData(x.key,{authMethod:a,hostId:h},r)};';
  const queue = 'export function defaults(e,r){return{async readServiceTier(){return read(async()=>{if("local"===e.getHostId()&&await r.isUsingCopilotInference())return!1;let a=await e.getAccount({priority:"critical"});return a.account?.type==="chatgpt"||a.account?.type==="amazonBedrock"})},async writeServiceTier(){}}};export const queued={prepare:function(e,{settings:s,storage:g,filesystem:f,runtime:r},a,b,c){return async(x,m)=>{let o=m.submissionOptions,h=o?.executionHostId??e.getHostId();return(async()=>{if(null==o)return a();if(null==o.serviceTier)return null;let{account:t}=await e.getAccount({priority:"critical"});return t?.type==="chatgpt"||t?.type==="amazonBedrock"?o.serviceTier:null})()}}};';
  const runtime = 'o=z=>{var k,d=z.__rspack_esm_ids,f=z.__webpack_modules__,b=z.__rspack_esm_runtime;for(k in f)u.o(f,k)&&(u.m[k]=f[k]);b&&b(u)};import*as O from"./10.aaa.js";u.C(O);export{p as __webpack_require__};';
  const chunk = 'export const __rspack_esm_ids=[10];export const __webpack_modules__={};';
  const urls = [10,11,12,13,14].map(n=>`app://-/assets/${n}.aaa.js`);
  const entries = [...urls, 'https://example.com/assets/15.bbb.js'];
  const run = async (table, sources = [chunk,chunk,chunk,chunk,runtime]) => {
    const fetched=[];
    const result=await api.prepareDocumentModules({
      location:new URL('app://-/index.html'),document:{scripts:entries.map(src=>({src}))},
      fetchText:async url=>{fetched.push(url);return sources[urls.indexOf(url)]},
      loadRuntime:async url=>{assert.equal(url,urls[4]);return {__webpack_require__:{m:table}}},
    });
    return {result,fetched};
  };
  const factories = (q=queue) => vm.runInNewContext(`({
    ${ui.slice(ui.indexOf('menu('),-2)},
    req:(function(e,t,n){var x=n("deps");n.d(t,{},{q:${request.slice(request.indexOf('async function'),-1)}})}),
    queue(e,t,n){${q.replaceAll('export ','')}return {defaults,queued}}
  })`);
  const table=factories();
  const {result,fetched}=await run(table);
  assert.equal(result.ok,true,JSON.stringify(result.diagnostics));
  assert.equal(result.diagnostics.format,'rspack');
  assert.equal(result.diagnostics.factories,3);
  assert.equal(result.modules.length,1);
  assert.equal(result.modules[0].url,urls[0]);
  assert.ok(fetched.every(url=>urls.includes(url)), '只接触当前客户端的入口和注册依赖');
  assert.equal((await run({})).result.diagnostics.reason,'incomplete-gates');
  for(const args of [
    [{...table,req:null}],
    [{...table,second:table.menu}],
    [factories(queue.replace('isUsingCopilotInference','other'))],
    [table,[chunk,chunk,chunk,runtime,runtime]],
    [table,[chunk,chunk,chunk,chunk,runtime.replace('u.C(O)','x.C(O)')]],
    [table,[chunk+'export const __rspack_esm_runtime = ()=>{};',chunk,chunk,chunk,runtime]],
  ]){
    const {result}=await run(...args);
    assert.equal(result.ok,false);
    assert.equal(result.modules.length,0,'结构不明确时不能部分应用');
  }
  const latestQueue=queue.replace('})},async writeServiceTier','},e.getThreadModelProvider(x))},async writeServiceTier')
    .replace('let o=m.submissionOptions','if(isPaused(m.context))return{status:"paused",reason:"interactive-preparation-required"};let o=m.submissionOptions');
  assert((await run(factories(latestQueue))).result.ok);
  assert(!(await run(factories(latestQueue.replace('getThreadModelProvider','unknownProvider')))).result.ok);

  // 入口已注册模块、后续懒加载和重复注册都经实际生成的回调。无关模块保留原函数。
  const context=vm.createContext({window,read:fn=>fn(),fallback:'local'});
  const hook=vm.runInContext(result.modules[0].patchedSource.replaceAll('export ','')+'\n__rspack_esm_runtime',context);
  const loader={m:{menu:table.menu}};
  hook(loader);
  assert.equal(window.__codexPlusNativeFastPatchState,'patched');
  assert.notEqual(loader.m.menu,table.menu);
  const changed=loader.m.menu;
  const other=()=>1;
  Object.assign(loader.m,table,{other});
  assert.equal(loader.m.other,other);
  assert.equal(loader.m.menu,changed);
  assert.notEqual(loader.m.req,table.req);
  assert.notEqual(loader.m.queue,table.queue);
  const {defaults,queued}=loader.m.queue();
  for(const [host,copilot,expected] of [['local',false,'priority'],['remote',false,null],['local',true,null]]){
    const manager={getHostId:()=>host,getAccount:async()=>({account:{type:'apiKey'}})};
    const runtime={isUsingCopilotInference:async()=>copilot};
    assert.equal(await defaults(manager,runtime).readServiceTier(),expected!==null);
    const submit=queued.prepare(manager,{settings:{},storage:{},filesystem:{},runtime},()=>null,()=>{},()=>{});
    assert.equal(await submit('test',{submissionOptions:{executionHostId:host,serviceTier:'priority'}}),expected);
    assert.equal(await submit('test',{submissionOptions:{executionHostId:host,serviceTier:null}}),null);
  }
  api.runtime.update({enhancementsEnabled:true,codexAppNativeFastUnlock:false});
  assert.equal((await run(table)).result.ok,false);
};
