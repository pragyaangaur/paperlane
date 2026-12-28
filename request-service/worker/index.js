const origins = new Set(["https://pragyaangaur.dev", "https://pragyaangaur.github.io"]);
const maxActive = 12;
const maxPerActor = 3;
const day = 86400;
const arxivId = /^(?:\d{4}\.\d{4,5}|[a-z][a-z-]*(?:\.[A-Z]{2})?\/\d{7})(?:v[1-9]\d*)?$/;
const hexagonId = /^\d{4}\.\d{5}(?:v[1-9]\d*)?$/;
const ticketId = /^[0-9a-f-]{36}$/;
const terminal = new Set(["complete", "lookup-error", "no-code", "incomplete"]);
const progressInterval = 12;
const actionsURL = "https://api.github.com/repos/pragyaangaur/paperlane/actions";

function paperRef(value) {
  if (typeof value !== "string" || value.length > 250) return null;
  const match = value.trim().match(/^(arxiv|hexagon):(.+)$/);
  if (!match || !(match[1] === "arxiv" ? arxivId : hexagonId).test(match[2])) return null;
  return match[1] + ":" + match[2];
}

function response(request, data, status = 200) {
  const headers = {"Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store", "Vary": "Origin"};
  const origin = request.headers.get("Origin");
  if (origins.has(origin)) {
    headers["Access-Control-Allow-Origin"] = origin;
    headers["Access-Control-Allow-Methods"] = "GET, POST, OPTIONS";
    headers["Access-Control-Allow-Headers"] = "Content-Type, X-Paperlane-View";
  }
  return new Response(status === 204 ? null : JSON.stringify(data), {status, headers});
}

async function digest(value, secret) {
  const encoder = new TextEncoder();
  const key = await crypto.subtle.importKey("raw", encoder.encode(secret), {name: "HMAC", hash: "SHA-256"}, false, ["sign"]);
  const hash = await crypto.subtle.sign("HMAC", key, encoder.encode(value));
  return [...new Uint8Array(hash)].map(byte => byte.toString(16).padStart(2, "0")).join("");
}

async function authorized(request, env) {
  if (!env.PAPERLANE_WORKER_SECRET) return false;
  const value = request.headers.get("Authorization") || "";
  if (!value.startsWith("Bearer ") || value.length > 200) return false;
  const actual = await digest(value.slice(7), env.PAPERLANE_WORKER_SECRET);
  const expected = await digest(env.PAPERLANE_WORKER_SECRET, env.PAPERLANE_WORKER_SECRET);
  let diff = 0;
  for (let i = 0; i < actual.length; i++) diff |= actual.charCodeAt(i) ^ expected.charCodeAt(i);
  return diff === 0;
}

async function body(request, limit) {
  if (Number(request.headers.get("Content-Length")) > limit) throw new Error("Request too large");
  const text = await request.text();
  if (text.length > limit) throw new Error("Request too large");
  return JSON.parse(text);
}

async function cleanup(db, now) {
  await db.prepare("DELETE FROM requests WHERE expires_at <= ?").bind(now).run();
}

// Count active links across both original and joined tickets, including
// yesterday's pseudonym. Both inserts enforce this in the write statement.
const visitorCount = `(SELECT COUNT(*) FROM (
  SELECT actor FROM requests WHERE state IN ('queued','checking')
  UNION ALL
  SELECT v.actor FROM request_viewers v JOIN requests r ON r.id=v.request_id
  WHERE r.state IN ('queued','checking')
) WHERE actor IN (?,?,?))`;

async function submit(request, env, now, ctx) {
  if (!origins.has(request.headers.get("Origin"))) return response(request, {message: "Open Paperlane to request a check."}, 403);
  let ref;
  try { ref = paperRef((await body(request, 512)).paper); } catch { return response(request, {message: "Enter a valid paper link."}, 400); }
  if (!ref) return response(request, {message: "Enter a valid arXiv or Hexagon paper link."}, 400);
  const ip = request.headers.get("CF-Connecting-IP");
  // A pending ticket can live for two days. Match the current and previous
  // daily pseudonyms so midnight does not reset a visitor's active limit.
  const bucket = Math.floor(now / day);
  const actors = ip ? await Promise.all([bucket, bucket - 1, bucket - 2].map(date =>
    digest(ip + ":" + date, env.PAPERLANE_WORKER_SECRET))) : [null, null, null];
  const actor = actors[0];
  const id = crypto.randomUUID();
  const viewKey = crypto.randomUUID() + crypto.randomUUID();
  const viewHash = await digest(viewKey, env.PAPERLANE_WORKER_SECRET);
  await cleanup(env.DB, now);
  const accepted = await env.DB.prepare(`INSERT INTO requests (id,paper_ref,actor,created_at,updated_at,expires_at,viewer_hash)
    SELECT ?,?,?,?,?,?,? WHERE (SELECT COUNT(*) FROM requests WHERE state IN ('queued','checking')) < ?
    AND NOT EXISTS (SELECT 1 FROM requests WHERE paper_ref=? AND state IN ('queued','checking'))
    AND (? IS NULL OR ${visitorCount} < ?) RETURNING id`)
    .bind(id,ref,actor,now,now,now + 2*day,viewHash,maxActive,ref,actor,...actors,maxPerActor).first();
  if (accepted) {
    if (env.PAPERLANE_ACTIONS_TOKEN) ctx.waitUntil(wakeWorker(env));
  } else {
    // Only share work still in flight for the exact source, ID and version.
    const joined = await env.DB.prepare(`INSERT INTO request_viewers (id,request_id,viewer_hash,actor,created_at)
      SELECT ?,r.id,?,?,? FROM requests r WHERE r.paper_ref=? AND r.state IN ('queued','checking')
      AND (SELECT COUNT(*) FROM request_viewers WHERE request_id=r.id) < 127
      AND (? IS NULL OR ${visitorCount} < ?) ORDER BY r.created_at DESC LIMIT 1 RETURNING id`)
      .bind(id,viewHash,actor,now,ref,actor,...actors,maxPerActor).first();
    if (joined) return response(request, {id, view_key: viewKey, state: "queued", paper_ref: ref}, 202);
    const counts = await env.DB.prepare(`SELECT COUNT(*) AS total, ${visitorCount} AS visitor
      FROM requests WHERE state IN ('queued','checking')`).bind(...actors).first();
    const message = counts.total >= maxActive
      ? "All check slots are busy right now. Please try again in a few minutes."
      : counts.visitor >= maxPerActor
        ? "You have three checks waiting or running. Try again when one finishes."
        : "Please try this paper again in a few minutes.";
    return response(request, {message}, 429);
  }
  return response(request, {id, view_key: viewKey, state: "queued", paper_ref: ref}, 202);
}

async function wakeWorker(env) {
  if (!env.PAPERLANE_ACTIONS_TOKEN) return;
  try {
    const response = await fetch(actionsURL + "/workflows/one-off-requests.yml/dispatches", {
      method: "POST", headers: {"Accept": "application/vnd.github+json", "Authorization": "Bearer " + env.PAPERLANE_ACTIONS_TOKEN,
                                "Content-Type": "application/json", "User-Agent": "Paperlane-Request-Service", "X-GitHub-Api-Version": "2026-03-10"},
      body: JSON.stringify({ref: "main"})
    });
    if (!response.ok) console.warn("Paperlane immediate start unavailable:", response.status);
  } catch (error) {
    console.warn("Paperlane immediate start unavailable:", error?.message || "request failed");
  }
}

function projectProgress(job) {
  const repository = job.name.match(/^check \/ repository \(([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)(?:,|\))/);
  const archive = job.name.startsWith("check / archive (");
  if ((!repository && !archive) || job.conclusion === "skipped") return null;
  let phase = "waiting";
  if (job.status === "completed") phase = job.conclusion === "success" ? "finished" : "interrupted";
  else if (job.status === "in_progress") {
    const check = (job.steps || []).find(step => step.name === "Check the requested repository" || step.name === "Check the requested source archive");
    phase = check?.status === "completed" ? "collecting" : check?.status === "in_progress" ? "building" : "preparing";
  }
  return {name: repository ? repository[1] : "Paper source files", phase};
}

function describeProgress(jobs) {
  const plan = jobs.find(job => job.name === "check / plan");
  const publish = jobs.find(job => job.name === "check / publish" && job.conclusion !== "skipped");
  const projects = jobs.map(projectProgress).filter(Boolean);
  let phase = "starting";
  if (publish && !projects.some(project => !["finished", "interrupted"].includes(project.phase))) phase = "reviewing";
  else if (projects.length) phase = projects.some(project => ["building", "collecting", "finished", "interrupted"].includes(project.phase)) ? "building" : "preparing";
  else if (plan?.status === "in_progress" && (plan.steps || []).some(step => step.name === "Find the paper and its public Lean projects" && ["in_progress", "completed"].includes(step.status))) phase = "finding";
  else if (plan?.status === "completed" && plan.conclusion === "success") phase = "finding";
  return {phase, projects};
}

async function workflowData(env, path) {
  const reply = await fetch(actionsURL + path, {
    headers: {"Accept": "application/vnd.github+json", "Authorization": "Bearer " + env.PAPERLANE_ACTIONS_TOKEN,
              "User-Agent": "Paperlane-Request-Service", "X-GitHub-Api-Version": "2026-03-10"},
    signal: AbortSignal.timeout(5000)
  });
  return reply.ok ? reply.json() : null;
}

async function recoverInterrupted(env, ctx, row, now) {
  if (row.attempts < 2) {
    const retry = await env.DB.prepare(`UPDATE requests SET state='queued',claim=NULL,lease_until=NULL,run_id=NULL,run_attempt=NULL,
      progress=?,progress_checked_at=NULL,updated_at=? WHERE id=? AND claim=? AND state='checking' RETURNING id`)
      .bind(JSON.stringify({phase: "retrying", projects: [], observed_at: now}),now,row.id,row.claim).first();
    if (retry) ctx.waitUntil(wakeWorker(env));
  } else {
    const result = JSON.stringify({state: "incomplete", message: "The check was interrupted twice before a result could be returned. Please try again.", observations: []});
    await env.DB.prepare(`UPDATE requests SET state='incomplete',result=?,updated_at=?,expires_at=?,claim=NULL,lease_until=NULL
      WHERE id=? AND claim=? AND state='checking'`).bind(result,now,now+day,row.id,row.claim).run();
  }
}

async function refreshProgress(env, ctx, row, now) {
  if (row.state !== "checking" || !row.run_id || !row.run_attempt || !env.PAPERLANE_ACTIONS_TOKEN) return false;
  // Reserve a refresh atomically so multiple tabs cannot multiply GitHub API traffic.
  const reserved = await env.DB.prepare(`UPDATE requests SET progress_checked_at=?
    WHERE id=? AND state='checking' AND claim=? AND (progress_checked_at IS NULL OR progress_checked_at<=?) RETURNING id`)
    .bind(now,row.id,row.claim,now-progressInterval).first();
  if (!reserved) return false;
  try {
    const path = `/runs/${row.run_id}/attempts/${row.run_attempt}`;
    const {jobs} = await workflowData(env,path + "/jobs?per_page=100") || {};
    if (!Array.isArray(jobs)) return false;
    const plan = jobs.find(job => job.name === "check / plan");
    const publish = jobs.find(job => job.name === "check / publish");
    // A completed publish should have returned a result. A failed plan cannot
    // produce one. A completed run with neither job also needs recovery.
    let ended = publish?.status === "completed" || (plan?.status === "completed" && plan.conclusion !== "success");
    if (!ended && jobs.length && jobs.every(job => job.status === "completed")) {
      ended = (await workflowData(env,path))?.status === "completed";
    }
    if (ended) {
      await recoverInterrupted(env,ctx,row,now);
      return true;
    }
    const progress = {...describeProgress(jobs), observed_at: now};
    await env.DB.prepare("UPDATE requests SET progress=? WHERE id=? AND claim=? AND state='checking'")
      .bind(JSON.stringify(progress),row.id,row.claim).run();
    return true;
  } catch (error) {
    console.warn("Paperlane progress temporarily unavailable", error?.name || "request failed");
    return false;
  }
}

async function status(request, env, ctx, id, now) {
  if (!ticketId.test(id)) return response(request, {message: "Check request not found."}, 404);
  const read = () => env.DB.prepare(`SELECT r.id,r.paper_ref,r.paper_title,r.state,r.result,
    COALESCE(v.created_at,r.created_at) AS created_at, COALESCE(v.viewer_hash,r.viewer_hash) AS viewer_hash,
    r.run_id,r.run_attempt,r.claim,r.attempts,r.progress FROM requests r
    LEFT JOIN request_viewers v ON v.id=? AND v.request_id=r.id
    WHERE r.id=COALESCE((SELECT request_id FROM request_viewers WHERE id=?),?) AND r.expires_at>?`)
    .bind(id,id,id,now).first();
  let row = await read();
  if (!row) return response(request, {message: "This check has expired or could not be found."}, 404);
  if (row.viewer_hash) {
    const key = request.headers.get("X-Paperlane-View") || "";
    if (key.length !== 72 || await digest(key, env.PAPERLANE_WORKER_SECRET) !== row.viewer_hash) return response(request, {message: "This check has expired or could not be found."}, 404);
  }
  if (await refreshProgress(env,ctx,row,now)) row = await read() || row;
  const progress = row.progress ? JSON.parse(row.progress) : null;
  return response(request, {id, paper_ref: row.paper_ref, title: row.paper_title, state: row.state, created_at: row.created_at,
    attempt: row.attempts, progress, result: row.result ? JSON.parse(row.result) : null});
}

async function claim(request, env, now) {
  let runId = null, runAttempt = null;
  if (request.body !== null) {
    try {
      const payload = await body(request,256);
      if (!/^\d{1,20}$/.test(payload.run_id) || !/^[1-9]\d{0,5}$/.test(payload.run_attempt)) throw new Error("Invalid workflow run");
      runId = String(payload.run_id); runAttempt = String(payload.run_attempt);
    } catch { return response(request,{message:"Invalid workflow run."},400); }
  }
  await cleanup(env.DB, now);
  const failed = JSON.stringify({state: "incomplete", message: "The check could not finish. Please try again.", observations: []});
  await env.DB.prepare("UPDATE requests SET state='incomplete',result=?,updated_at=?,expires_at=? WHERE state='checking' AND lease_until<=? AND attempts>=2")
    .bind(failed,now,now+day,now).run();
  const lease = crypto.randomUUID();
  const row = await env.DB.prepare(`UPDATE requests SET state='checking', attempts=attempts+1, claim=?, lease_until=?, updated_at=?,
    run_id=?,run_attempt=?,progress=NULL,progress_checked_at=NULL
    WHERE id=(SELECT id FROM requests WHERE expires_at>? AND (state='queued' OR (state='checking' AND lease_until<=? AND attempts<2)) ORDER BY created_at,id LIMIT 1)
    RETURNING id,paper_ref,claim,attempts`).bind(lease,now+4*3600,now,runId,runAttempt,now,now).first();
  return response(request, {request: row || null});
}

async function finish(request, env, now) {
  let payload;
  try { payload = await body(request, 60000); } catch { return response(request,{message:"Invalid result."},400); }
  if (!payload || !ticketId.test(payload.id || "") || !ticketId.test(payload.claim || "") || !payload.result || !terminal.has(payload.result.state)) return response(request,{message:"Invalid result."},400);
  const row = await env.DB.prepare(`UPDATE requests SET state=?,result=?,updated_at=?,expires_at=?,claim=NULL,lease_until=NULL
    WHERE id=? AND claim=? AND state='checking' RETURNING id`).bind(payload.result.state,JSON.stringify(payload.result),now,now+day,payload.id,payload.claim).first();
  return row ? response(request,{ok:true}) : response(request,{message:"Request not found or lease expired."},409);
}

async function metadata(request, env, now) {
  let payload;
  try { payload = await body(request,6000); } catch { return response(request,{message:"Invalid paper metadata."},400); }
  if (!payload || !ticketId.test(payload.id || "") || !ticketId.test(payload.claim || "") || typeof payload.title !== "string" || !payload.title.trim() || payload.title.length > 1200) return response(request,{message:"Invalid paper metadata."},400);
  const title = payload.title.replace(/[\u0000-\u001f\u007f]/g," ").replace(/\s+/g," ").trim();
  if (!title) return response(request,{message:"Invalid paper metadata."},400);
  const row = await env.DB.prepare("UPDATE requests SET paper_title=?,updated_at=? WHERE id=? AND claim=? AND state='checking' RETURNING id")
    .bind(title,now,payload.id,payload.claim).first();
  return row ? response(request,{ok:true}) : response(request,{message:"Request not found or lease expired."},409);
}

export default {
  async fetch(request, env, ctx) {
    const path = new URL(request.url).pathname;
    if (request.method === "OPTIONS") return response(request, null, 204);
    if (path === "/" && request.method === "GET") return new Response("Paperlane check service. Visit https://pragyaangaur.dev/paperlane/ to check papers.", {headers:{"Content-Type":"text/plain; charset=utf-8"}});
    if (!env.DB || !env.PAPERLANE_WORKER_SECRET) return response(request,{message:"The request service is temporarily unavailable."},503);
    const now = Math.floor(Date.now()/1000);
    try {
      if (path === "/api/check" && request.method === "POST") {
        return await submit(request,env,now,ctx);
      }
      if (path === "/api/capacity" && request.method === "GET") {
        const {active} = await env.DB.prepare("SELECT COUNT(*) AS active FROM requests WHERE state IN ('queued','checking') AND expires_at>?").bind(now).first();
        return response(request,{active,limit:maxActive});
      }
      if (path.startsWith("/api/check/") && request.method === "GET") return await status(request,env,ctx,path.slice(11),now);
      if (path.startsWith("/api/worker/") && request.method === "POST") {
        if (!await authorized(request,env)) return response(request,{message:"Unauthorized."},401);
        if (path === "/api/worker/claim") return await claim(request,env,now);
        if (path === "/api/worker/metadata") return await metadata(request,env,now);
        if (path === "/api/worker/finish") return await finish(request,env,now);
      }
      return response(request,{message:"Not found."},404);
    } catch (error) {
      console.error("Paperlane request service:", error?.message || "unknown error");
      return response(request,{message:"The request service is temporarily unavailable. Please try again."},503);
    }
  }
};
