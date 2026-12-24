import test from 'node:test';
import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import {readFileSync} from 'node:fs';
import worker from './worker/index.js';

function fixture(options={}) {
  const sqlite = new DatabaseSync(':memory:');
  sqlite.exec(readFileSync(new URL('./drizzle/0000_queue.sql', import.meta.url), 'utf8'));
  sqlite.exec(readFileSync(new URL('./drizzle/0001_view_key.sql', import.meta.url), 'utf8'));
  const DB = {prepare(sql) { return {bind(...args) { const statement=sqlite.prepare(sql); return {first:async()=>statement.get(...args),run:async()=>statement.run(...args)}; }}; }};
  const secret='test-secret';
  const env={DB,PAPERLANE_WORKER_SECRET:secret,...options.env};
  const call = async(path, method='GET', data, auth=false, origin='https://pragyaangaur.dev', viewKey='') => {
    const headers={Origin:origin,'CF-Connecting-IP':'192.0.2.1'};
    if(auth) headers.Authorization='Bearer '+secret;
    if(viewKey) headers['X-Paperlane-View']=viewKey;
    const response=await worker.fetch(new Request('https://api.example'+path,{method,headers,body:data===undefined?undefined:JSON.stringify(data)}),env,options.ctx);
    return {status:response.status,data:await response.json()};
  };
  return {call,sqlite};
}

test('anonymous submissions return private tickets and only the worker can claim and finish', async()=>{
  const {call}=fixture();
  assert.equal((await call('/api/check','POST',{paper:'https://example.org/abs/2612.02508'})).status,400);
  assert.equal((await call('/api/check','POST',{paper:'arxiv:2612.02508v2'},false,'https://other.example')).status,403);
  const submitted=await call('/api/check','POST',{paper:'arxiv:2612.02508v2'});
  assert.equal(submitted.status,202);
  const id=submitted.data.id, view=submitted.data.view_key;
  assert.equal((await call('/api/check/'+id)).status,404);
  const get=()=>call('/api/check/'+id,'GET',undefined,false,'https://pragyaangaur.dev',view);
  assert.equal((await get()).data.state,'queued');
  assert.equal((await call('/api/worker/claim','POST')).status,401);
  const claimed=(await call('/api/worker/claim','POST',undefined,true)).data.request;
  assert.equal(claimed.id,id);
  assert.equal((await get()).data.state,'checking');
  const result={state:'complete',title:'A maths paper',observations:[{name:'owner/repo',status:'builds'}]};
  assert.equal((await call('/api/worker/finish','POST',{id,claim:claimed.claim,result},true)).status,200);
  const current=await get();
  assert.equal(current.data.state,'complete');
  assert.deepEqual(current.data.result,result);
  assert.equal((await call('/api/worker/finish','POST',{id,claim:claimed.claim,result},true)).status,409);
});

test('checks have daily visitor limits and expired results cannot be recovered', async()=>{
  const {call,sqlite}=fixture();
  const result=await call('/api/check','POST',{paper:'hexagon:2612.07136v1'});
  assert.equal(result.status,202);
  assert.equal((await call('/api/check','POST',{paper:'arxiv:2612.02508v2'})).status,202);
  assert.equal((await call('/api/check','POST',{paper:'arxiv:2612.02508v1'})).status,202);
  assert.equal((await call('/api/check','POST',{paper:'arxiv:2612.02509'})).status,429);
  sqlite.prepare('UPDATE requests SET expires_at=1 WHERE id=?').run(result.data.id);
  assert.equal((await call('/api/check/'+result.data.id)).status,404);
});


test('an accepted request wakes only the configured Paperlane workflow', async()=>{
  let pending; const originalFetch=globalThis.fetch; const calls=[];
  try {
    globalThis.fetch=async (url,options)=>{calls.push({url,options}); return new Response(null,{status:204});};
    const {call}=fixture({env:{PAPERLANE_ACTIONS_TOKEN:'test-action-token'},ctx:{waitUntil(value){pending=value;}}});
    assert.equal((await call('/api/check','POST',{paper:'hexagon:2612.07136v1'})).status,202);
    await pending;
    assert.equal(calls.length,1);
    assert.equal(calls[0].url,'https://api.github.com/repos/pragyaangaur/paperlane/actions/workflows/one-off-requests.yml/dispatches');
    assert.deepEqual(JSON.parse(calls[0].options.body),{ref:'main'});
    assert.equal((await call('/api/check','POST',{paper:'invalid'})).status,400);
    assert.equal(calls.length,1);
  } finally { globalThis.fetch=originalFetch; }
});
