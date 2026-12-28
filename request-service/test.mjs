import test from 'node:test';
import assert from 'node:assert/strict';
import {DatabaseSync} from 'node:sqlite';
import {readFileSync} from 'node:fs';
import worker from './worker/index.js';

function fixture(options={}) {
  const sqlite = new DatabaseSync(':memory:');
  sqlite.exec(readFileSync(new URL('./drizzle/0000_queue.sql', import.meta.url), 'utf8'));
  sqlite.exec(readFileSync(new URL('./drizzle/0001_view_key.sql', import.meta.url), 'utf8'));
  sqlite.exec(readFileSync(new URL('./drizzle/0002_progress.sql', import.meta.url), 'utf8'));
  sqlite.exec(readFileSync(new URL('./drizzle/0003_paper_title.sql', import.meta.url), 'utf8'));
  sqlite.exec(readFileSync(new URL('./drizzle/0004_viewers.sql', import.meta.url), 'utf8'));
  const DB = {prepare(sql) { return {bind(...args) { const statement=sqlite.prepare(sql); return {first:async()=>statement.get(...args),run:async()=>statement.run(...args)}; }}; }};
  const secret='test-secret';
  const env={DB,PAPERLANE_WORKER_SECRET:secret,...options.env};
  const call = async(path, method='GET', data, auth=false, origin='https://pragyaangaur.dev', viewKey='',ip='192.0.2.1') => {
    const headers={Origin:origin,'CF-Connecting-IP':ip};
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

test('completed checks free visitor capacity and expired results cannot be recovered', async()=>{
  const {call,sqlite}=fixture();
  const result=await call('/api/check','POST',{paper:'hexagon:2612.07136v1'});
  assert.equal(result.status,202);
  const second=await call('/api/check','POST',{paper:'arxiv:2612.02508v2'});
  const third=await call('/api/check','POST',{paper:'arxiv:2612.02508v1'});
  assert.equal(second.status,202);
  assert.equal(third.status,202);
  const rejected=await call('/api/check','POST',{paper:'arxiv:2612.02509'});
  assert.equal(rejected.status,429);
  assert.match(rejected.data.message,/three checks waiting or running/);
  const claimed=(await call('/api/worker/claim','POST',undefined,true)).data.request;
  assert.equal((await call('/api/worker/finish','POST',{id:claimed.id,claim:claimed.claim,result:{state:'no-code'}},true)).status,200);
  const viewer=[result,second,third].find(ticket=>ticket.data.id===claimed.id).data.view_key;
  assert.equal((await call('/api/check/'+claimed.id,'GET',undefined,false,'https://pragyaangaur.dev',viewer)).data.state,'no-code');
  assert.equal((await call('/api/check','POST',{paper:'arxiv:2612.02509'})).status,202);
  sqlite.prepare('UPDATE requests SET expires_at=1 WHERE id=?').run(result.data.id);
  assert.equal((await call('/api/check/'+result.data.id,'GET',undefined,false,'https://pragyaangaur.dev',result.data.view_key)).status,404);
});

test('global capacity releases as checks finish and visitor limit survives midnight', async(t)=>{
  const {call}=fixture();
  const now=t.mock.method(Date,'now',()=>Date.UTC(2026,11,24,23,59));
  for(let i=1;i<=12;i++) {
    const ip='192.0.2.'+Math.ceil(i/3);
    assert.equal((await call('/api/check','POST',{paper:'arxiv:2612.'+String(10000+i)},false,'https://pragyaangaur.dev','',ip)).status,202);
    if(i===3) {
      now.mock.mockImplementation(()=>Date.UTC(2026,11,25,0,1));
      const rejected=await call('/api/check','POST',{paper:'arxiv:2612.02508'});
      assert.equal(rejected.status,429);
      assert.match(rejected.data.message,/three checks waiting or running/);
    }
  }
  const busy=await call('/api/check','POST',{paper:'arxiv:2612.02508'},false,'https://pragyaangaur.dev','','192.0.2.5');
  assert.equal(busy.status,429);
  assert.match(busy.data.message,/All check slots are busy/);
  const claimed=(await call('/api/worker/claim','POST',undefined,true)).data.request;
  assert.equal((await call('/api/worker/finish','POST',{id:claimed.id,claim:claimed.claim,result:{state:'no-code'}},true)).status,200);
  assert.equal((await call('/api/check','POST',{paper:'arxiv:2612.02508'},false,'https://pragyaangaur.dev','','192.0.2.5')).status,202);
});


test('an accepted request wakes only the configured Paperlane workflow', async()=>{
  let pending; const originalFetch=globalThis.fetch; const calls=[];
  try {
    globalThis.fetch=async (url,options)=>{calls.push({url,options}); return new Response(null,{status:204});};
    const {call}=fixture({env:{PAPERLANE_ACTIONS_TOKEN:'test-action-token'},ctx:{waitUntil(value){pending=value;}}});
    assert.equal((await call('/api/check','POST',{paper:'hexagon:2612.07136v1'})).status,202);
    await pending;
    assert.equal((await call('/api/check','POST',{paper:'hexagon:2612.07136v1'})).status,202);
    assert.equal(calls.length,1);
    assert.equal(calls[0].url,'https://api.github.com/repos/pragyaangaur/paperlane/actions/workflows/one-off-requests.yml/dispatches');
    assert.deepEqual(JSON.parse(calls[0].options.body),{ref:'main'});
    assert.equal((await call('/api/check','POST',{paper:'invalid'})).status,400);
    assert.equal(calls.length,1);
  } finally { globalThis.fetch=originalFetch; }
});

test('private live phases follow real workflow steps, cache updates, and stop after completion', async(t)=>{
  const now = t.mock.method(Date,'now',()=>Date.UTC(2026,11,24,16));
  let jobReads=0, pending, jobs=[];
  const runId='123456789', runAttempt='1';
  const jobURL=`https://api.github.com/repos/pragyaangaur/paperlane/actions/runs/${runId}/attempts/${runAttempt}/jobs?per_page=100`;
  t.mock.method(globalThis,'fetch',async(url,options)=>{
    if(options.method==='POST') return new Response(null,{status:204});
    assert.equal(url,jobURL);
    jobReads++;
    return Response.json({jobs});
  });
  const {call}=fixture({env:{PAPERLANE_ACTIONS_TOKEN:'test-action-token'},ctx:{waitUntil(value){pending=value;}}});
  const submitted=await call('/api/check','POST',{paper:'arxiv:2612.02508v2'});
  await pending;
  const {id,view_key}=submitted.data;
  const get=()=>call('/api/check/'+id,'GET',undefined,false,'https://pragyaangaur.dev',view_key);
  assert.equal((await get()).data.progress,null);
  assert.equal((await call('/api/worker/claim','POST',{run_id:'bad',run_attempt:'1'},true)).status,400);
  const claimed=(await call('/api/worker/claim','POST',{run_id:runId,run_attempt:runAttempt},true)).data.request;
  // A ticket without the browser's viewing key cannot cause GitHub API calls.
  assert.equal((await call('/api/check/'+id)).status,404);
  assert.equal(jobReads,0);
  const next=()=>now.mock.mockImplementation(()=>Date.UTC(2026,11,24,16,0,13*jobReads));
  jobs=[{name:'check / plan',status:'in_progress',steps:[{name:'Install PDF text reader',status:'in_progress'}]}];
  assert.equal((await get()).data.progress.phase,'starting');
  jobs[0].steps=[{name:'Find the paper and its public Lean projects',status:'in_progress'}];
  assert.equal((await get()).data.progress.phase,'starting');
  assert.equal(jobReads,1);
  next();
  assert.equal((await get()).data.progress.phase,'finding');
  jobs[0].status='completed'; jobs[0].conclusion='success';
  const repo={name:'check / repository (owner/repo, subproject, 0123456)',status:'in_progress',steps:[{name:'Install elan',status:'in_progress'}]};
  jobs.push(repo,{name:'check / archive',status:'completed',conclusion:'skipped'});
  next();
  const preparing=(await get()).data.progress;
  assert.equal(preparing.phase,'preparing');
  assert.deepEqual(preparing.projects,[{name:'owner/repo',phase:'preparing'}]);
  repo.steps=[{name:'Check the requested repository',status:'in_progress'}];
  next();
  assert.equal((await get()).data.progress.projects[0].phase,'building');
  repo.status='completed'; repo.conclusion='success';
  jobs.push({name:'check / publish',status:'in_progress',steps:[{name:'Produce the one-off result',status:'in_progress'}]});
  next();
  const review=(await get()).data.progress;
  assert.equal(review.phase,'reviewing');
  assert.equal(review.projects[0].phase,'finished');
  const finished=await call('/api/worker/finish','POST',{id,claim:claimed.claim,result:{state:'complete'}},true);
  assert.equal(finished.status,200);
  const before=jobReads; next();
  const result=(await get()).data;
  assert.equal(result.state,'complete');
  assert.equal(jobReads,before);
  assert.equal(result.run_id,undefined);
  assert.equal(result.claim,undefined);
});

test('paper titles arrive during discovery and interrupted runs retry only once', async(t)=>{
  let pending, dispatches=0;
  t.mock.method(globalThis,'fetch',async(url,options)=>{
    if(options.method==='POST') {
      dispatches++;
      return new Response(null,{status:204});
    }
    return Response.json({jobs:[{name:'poll',status:'completed',conclusion:'success'},{name:'check / plan',status:'completed',conclusion:'failure'}]});
  });
  const {call}=fixture({env:{PAPERLANE_ACTIONS_TOKEN:'test-action-token'},ctx:{waitUntil(value){pending=value;}}});
  const submitted=await call('/api/check','POST',{paper:'arxiv:2612.35531'});
  await pending;
  const {id,view_key}=submitted.data;
  const get=()=>call('/api/check/'+id,'GET',undefined,false,'https://pragyaangaur.dev',view_key);
  const first=(await call('/api/worker/claim','POST',{run_id:'123',run_attempt:'1'},true)).data.request;
  const title={id,claim:first.claim,title:'An example math paper'};
  assert.equal((await call('/api/worker/metadata','POST',title)).status,401);
  assert.equal((await call('/api/worker/metadata','POST',{...title,claim:'00000000-0000-0000-0000-000000000000'},true)).status,409);
  assert.equal((await call('/api/worker/metadata','POST',title,true)).status,200);
  assert.equal((await call('/api/check/'+id)).status,404);
  const retry=await get();
  assert.equal(retry.data.title,'An example math paper');
  assert.equal(retry.data.state,'queued');
  assert.equal(retry.data.progress.phase,'retrying');
  await pending;
  assert.equal(dispatches,2);
  assert.equal((await call('/api/worker/finish','POST',{id,claim:first.claim,result:{state:'complete'}},true)).status,409);
  const second=(await call('/api/worker/claim','POST',{run_id:'456',run_attempt:'1'},true)).data.request;
  assert.equal(second.attempts,2);
  const final=await get();
  assert.equal(final.data.state,'incomplete');
  assert.match(final.data.result.message,/interrupted twice/);
  assert.equal(dispatches,2);
  assert.equal((await call('/api/worker/claim','POST',undefined,true)).data.request,null);
});

test('a burst shares one job, separate keys and expiry', async()=>{

  const {call,sqlite}=fixture();
  const submit=(i,paper='arxiv:2612.10001v1')=>call('/api/check','POST',{paper},false,'https://pragyaangaur.dev','','192.0.2.'+i);
  const tickets=await Promise.all(Array.from({length:100},(_,i)=>submit(i)));
  assert.ok(tickets.every(t=>t.status===202));
  assert.equal(new Set(tickets.map(t=>t.data.id)).size,100);
  assert.deepEqual((await call('/api/capacity')).data,{active:1,limit:12});
  const job=(await call('/api/worker/claim','POST',undefined,true)).data.request;
  const root=tickets.find(t=>t.data.id===job.id).data;
  const other=tickets.find(t=>t.data.id!==job.id).data;
  const get=(t,key=t.view_key)=>call('/api/check/'+t.id,'GET',undefined,false,'https://pragyaangaur.dev',key);
  assert.equal((await get(other,root.view_key)).status,404);
  assert.equal((await get(root,other.view_key)).status,404);
  assert.equal((await get(other)).data.id,other.id);
  assert.equal((await get(other)).data.state,'checking');
  for(const ref of ['arxiv:2612.10001','arxiv:2612.10001v2','hexagon:2612.10001v1']) assert.equal((await submit(110+ref.length,ref)).status,202);
  assert.equal((await call('/api/capacity')).data.active,4);
  await call('/api/worker/finish','POST',{id:job.id,claim:job.claim,result:{state:'no-code'}},true);
  assert.equal((await get(other)).data.state,'no-code');
  assert.equal((await submit(1)).status,202);
  assert.equal((await call('/api/capacity')).data.active,4);
  sqlite.prepare('UPDATE requests SET expires_at=1 WHERE id=?').run(root.id);
  await submit(2);
  assert.equal((await get(other)).status,404);
  assert.equal(sqlite.prepare('SELECT count(*) AS n FROM request_viewers WHERE request_id=?').get(root.id).n,0);
});

test('distinct simultaneous jobs stay within capacity, including joins at capacity',async()=>{
  const {call}=fixture();
  const submit=(n,ip=n)=>call('/api/check','POST',{paper:'arxiv:2612.'+(20000+n)},false,'https://pragyaangaur.dev','','192.0.2.'+ip);
  const replies=await Promise.all(Array.from({length:100},(_,i)=>submit(i)));
  assert.equal(replies.filter(r=>r.status===202).length,12);
  assert.equal(replies.filter(r=>r.status===429).length,88);
  const index=replies.findIndex(r=>r.status===202);
  for(let i=0;i<3;i++) assert.equal((await submit(index,200)).status,202);
  assert.equal((await submit(index,200)).status,429);
});
