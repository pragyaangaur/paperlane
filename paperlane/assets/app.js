// Lean catalogue search, report actions, theme and mathematical typesetting.
(function () {
  "use strict";
  var $ = function (sel, root) { return (root || document).querySelector(sel); };
  var $$ = function (sel, root) { return Array.prototype.slice.call((root || document).querySelectorAll(sel)); };
  var store = {
    get: function (k) { try { return localStorage.getItem(k); } catch (e) { return null; } },
    set: function (k, v) { try { v == null || v === "" ? localStorage.removeItem(k) : localStorage.setItem(k, v); } catch (e) {} },
  };

  function esc(s) {
    return String(s == null ? "" : s).replace(/[&<>"']/g, function (c) {
      return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c];
    });
  }

  function copy(text, button, metric) {
    var label = button.textContent;
    var done = function (ok) {
      if (ok && metric) track(metric);
      button.textContent = ok ? "copied" : "copy failed";
      setTimeout(function () { button.textContent = label; }, 1400);
    };
    function fallback() {
      var input = document.createElement("textarea");
      input.value = text; input.style.position = "fixed"; input.style.opacity = "0";
      document.body.appendChild(input); input.select();
      var ok = false;
      try { ok = document.execCommand("copy"); } catch (error) {}
      input.remove(); done(ok);
    }
    if (navigator.clipboard) navigator.clipboard.writeText(text).then(function () { done(true); }, fallback);
    else fallback();
  }

  // Visitor counting with GoatCounter, if the site was built with a GoatCounter code.
  // No cookies and no personal data; events record which features people use.
  function track(name) {
    try {
      if (!window.goatcounter || typeof window.goatcounter.count !== "function") return false;
      return window.goatcounter.count({ path: "event/" + name, title: name, event: true }) !== false;
    } catch (e) {}
  }

  // Links that leave Paperlane (arXiv, PDFs, code) open in a new tab.
  function externalize(root) {
    $$('a[href^="http"]', root || document).forEach(function (a) {
      if (a.host === location.host) return;
      a.target = "_blank";
      if (!/noopener/.test(a.rel)) a.rel = (a.rel + " noopener").trim();
    });
  }

  function renderMath(el) {
    if (!window.renderMathInElement || !el) return;
    window.renderMathInElement(el, {
      delimiters: [
        { left: "$$", right: "$$", display: true },
        { left: "\\[", right: "\\]", display: true },
        { left: "$", right: "$", display: false },
        { left: "\\(", right: "\\)", display: false },
      ],
      throwOnError: false,
    });
  }

  // An issue holds hundreds of abstracts, and typesetting them all at load is the slowest
  // thing on the page. Each card is typeset when it comes near the screen instead. Folded
  // and filtered cards are hidden, so they are never typeset until a reader shows them.
  function lazyMath(root) {
    var cards = $$("article.paper, article.catalog-row", root);
    if (cards.length < 12 || !("IntersectionObserver" in window)) { renderMath(root); return; }
    var seen = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (!e.isIntersecting) return;
        seen.unobserve(e.target);
        renderMath(e.target);
      });
    }, { rootMargin: "800px 0px" });
    cards.forEach(function (c) { seen.observe(c); });
    return seen;
  }

  // arXiv ids: new style 2610.30655, old style math/0601001, with or without a version.
  function parseId(raw) {
    var s = (raw || "").trim();
    try { s = decodeURIComponent(s); } catch (e) {}
    var m = s.match(/(?:^|[^\d.])(\d{4}\.\d{4,5})(v\d+)?(?![\d.])/) || s.match(/([a-z][a-z-]*(?:\.[A-Z]{2})?\/\d{7})(v\d+)?/i);
    return m ? { id: m[1], v: m[2] || "" } : null;
  }
  function parseHexagonId(raw) {
    var s = (raw || "").trim();
    try { s = decodeURIComponent(s); } catch (e) {}
    var m = s.match(/^(?:hexagon:|https?:\/\/(?:www\.)?hexagonmath\.org\/(?:abs\/|pdf\/)?)(\d{4}\.\d{5})(v[1-9]\d*)?(?:[/?#].*)?$/i);
    return m ? { id: m[1], v: m[2] || "" } : null;
  }
  function theme() {
    var btn = $("[data-theme-toggle]");
    if (!btn) return;
    var root = document.documentElement;
    function show() {
      var dark = root.dataset.theme === "dark";
      btn.title = dark ? "Light mode" : "Dark mode";
      btn.setAttribute("aria-label", dark ? "Switch to light mode" : "Switch to dark mode");
    }
    btn.addEventListener("click", function () {
      if (root.dataset.theme === "dark") { delete root.dataset.theme; store.set("paperlane-theme", null); }
      else { root.dataset.theme = "dark"; store.set("paperlane-theme", "dark"); }
      show();
    });
    show();
  }

  // Opens the phone's share sheet where there is one, and copies the link everywhere else.
  function share(btn) {
    var url = new URL(btn.dataset.url || location.href, location.href).href;
    var title = btn.dataset.title || document.title;
    if (navigator.share) {
      track("share-sheet-" + (btn.dataset.share || "page"));
      navigator.share({ title: title, url: url }).catch(function () {});
      return;
    }
    track("share-copy-" + (btn.dataset.share || "page"));
    copy(title + "\n" + url, btn);
  }

  function shares() {
    $$("[data-share]").forEach(function (btn) {
      btn.addEventListener("click", function () { share(btn); });
    });
  }

  // Copy buttons that copy the text of another element, such as the curious prompt on the home page.
  function copyButtons() {
    $$("[data-copy-from]").forEach(function (b) {
      b.addEventListener("click", function () {
        var src = $(b.dataset.copyFrom);
        if (!src) return;
        copy(src.textContent, b, b.dataset.track || "copy-curious-prompt");
      });
    });
  }


  function copyBadgeButtons(root) {
    $$("[data-copy-badge]", root || document).forEach(function (button) {
      button.addEventListener("click", function () {
        var image = new URL(button.dataset.copyBadge, location.href).href;
        var report = new URL(button.dataset.report, location.href).href;
        copy("[![Paperlane Lean](" + image + ")](" + report + ")", button, "copy-badge-md");
      });
    });
  }

  function recoverPaperLink() {
    if (!document.body.classList.contains("missing")) return;
    var match = location.pathname.match(/\/p\/(.+?)(?:\.html|\.md)?\/?$/);
    if (!match) return;
    var slug;
    try { slug = decodeURIComponent(match[1]); } catch (error) { return; }
    var source = slug.startsWith("hexagon-") ? "hexagon" : "arxiv";
    if (source === "hexagon") slug = slug.slice(8);
    else slug = slug.replace(/^([a-z][a-z-]*(?:\.[A-Z]{2})?)-(\d{7}(?:v[1-9]\d*)?)$/, "$1/$2");
    var ref = paperRef(source + ":" + slug);
    if (ref) location.replace(document.body.dataset.base + "/check.html?" + new URLSearchParams({paper: ref.key}));
  }

  // ---------- Headline highlights ----------
  // The highlighter box behind an emphasised headline phrase is drawn per line, from the ink of the first
  // letter to the ink of the last, so italic side bearings never leave a gap or an overhang.
  var measureCtx = null;
  function ink(text, font) {
    measureCtx = measureCtx || document.createElement("canvas").getContext("2d");
    measureCtx.font = font;
    var m = measureCtx.measureText(text);
    return { left: -m.actualBoundingBoxLeft, right: m.actualBoundingBoxRight, width: m.width };
  }
  function fitBands() {
    $$("h1 em, h2 em").forEach(function (em) {
      var head = em.closest("h1, h2");
      $$(".band", head).forEach(function (b) { b.remove(); });
      em.classList.remove("fit");
      var cs = getComputedStyle(em);
      if (cs.backgroundImage === "none") return;
      if (!em.dataset.split) {
        em.innerHTML = em.textContent.split(/(\s+)/).map(function (w) { return !w || /^\s+$/.test(w) ? w : '<span class="w">' + esc(w) + "</span>"; }).join("");
        em.dataset.split = "1";
      }
      var font = cs.fontStyle + " " + cs.fontWeight + " " + cs.fontSize + " " + cs.fontFamily;
      var size = parseFloat(cs.fontSize);
      var lines = [];
      $$(".w", em).forEach(function (w) {
        var r = w.getBoundingClientRect(), line = lines[lines.length - 1];
        if (!line || Math.abs(r.top - line.top) > size * 0.4) lines.push(line = { top: r.top, h: r.height, first: w, firstR: r });
        line.last = w; line.lastR = r;
      });
      var box = head.getBoundingClientRect();
      lines.forEach(function (line) {
        var a = line.first.textContent, z = line.last.textContent;
        var start = ink(a.charAt(0), font), end = ink(z.charAt(z.length - 1), font), word = ink(z, font);
        var left = line.firstR.left + start.left;
        var right = line.lastR.left + word.width - end.width + end.right;
        var band = document.createElement("span");
        band.className = "band";
        band.setAttribute("aria-hidden", "true");
        band.style.left = (left - box.left) + "px";
        band.style.width = Math.max(0, right - left) + "px";
        band.style.top = (line.top - box.top + (line.h - size * 0.5) * 0.88) + "px";
        band.style.height = size * 0.5 + "px";
        head.appendChild(band);
      });
      em.classList.add("fit");
    });
  }
  function bands() {
    fitBands();
    if (document.fonts && document.fonts.ready) document.fonts.ready.then(fitBands);
    var t;
    window.addEventListener("resize", function () { clearTimeout(t); t = setTimeout(fitBands, 80); });
  }

  // ---------- Sheets in the wind ----------
  // Small sheets of paper drift through the empty margins on wide screens. They move only when the page
  // scrolls: down blows them up and along, up brings them back the way they came.
  var SHEET = '<svg viewBox="0 0 30 36" aria-hidden="true"><path class="s" d="M2.5 2.5h18l7 7v24h-25z"/><path class="f" d="M20.5 2.5v7h7"/>' +
    '<path class="l" d="M7 13h12M7 18.5h15M7 24h9"/></svg>';
  function drift() {
    if (window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    var layer = document.createElement("div");
    layer.className = "drift";
    layer.setAttribute("aria-hidden", "true");
    var seed = 7;
    function rnd() { seed = (seed * 16807) % 2147483647; return (seed - 1) / 2147483646; }
    var sheets = [];
    for (var i = 0; i < 12; i++) {
      var el = document.createElement("i");
      el.innerHTML = SHEET;
      if (i % 4 === 1) el.classList.add("lit");
      layer.appendChild(el);
      sheets.push({
        el: el, side: i % 2, gx: 0.15 + rnd() * 0.7, y0: rnd(), speed: 0.18 + rnd() * 0.42,
        size: 16 + rnd() * 22, amp: 10 + rnd() * 26, phase: rnd() * 6.28, tilt: -30 + rnd() * 60,
      });
    }
    document.body.appendChild(layer);
    var content = $("main .wrap, main .hero") || $("main");
    var W = 0, H = 0, gutter = 0, left = 0, queued = false;
    function measure() {
      W = window.innerWidth; H = window.innerHeight;
      var box = content.getBoundingClientRect();
      left = box.left; gutter = Math.min(box.left, W - box.right);
      layer.hidden = gutter < 140;
      sheets.forEach(function (sh) { sh.el.style.width = sh.size + "px"; });
      draw();
    }
    function draw() {
      queued = false;
      if (layer.hidden) return;
      var y = window.scrollY;
      sheets.forEach(function (sh) {
        var t = y * sh.speed, span = H + 120;
        var top = (((sh.y0 * span - t) % span) + span) % span - 60;
        var base = sh.side ? W - gutter + sh.gx * (gutter - sh.size) : sh.gx * (gutter - sh.size);
        var x = base + Math.sin(t / 90 + sh.phase) * Math.min(sh.amp, gutter * 0.25);
        var rot = sh.tilt + Math.sin(t / 70 + sh.phase) * 35;
        var flip = 0.45 + 0.55 * Math.abs(Math.cos(t / 120 + sh.phase));
        sh.el.style.transform = "translate3d(" + x.toFixed(1) + "px," + top.toFixed(1) + "px,0) rotate(" + rot.toFixed(1) + "deg) scaleX(" + flip.toFixed(3) + ")";
      });
    }
    window.addEventListener("scroll", function () { if (!queued) { queued = true; requestAnimationFrame(draw); } }, { passive: true });
    window.addEventListener("resize", measure);
    measure();
  }

  function paperRef(raw) {
    var value = (raw || "").trim(), source = "arxiv", ident = value;
    if (/^https?:\/\//i.test(value)) {
      try {
        var url = new URL(value);
        var hosts = {"arxiv.org": "arxiv", "www.arxiv.org": "arxiv", "export.arxiv.org": "arxiv", "hexagonmath.org": "hexagon", "www.hexagonmath.org": "hexagon"};
        if (!hosts[url.host] || url.username || url.password) return null;
        source = hosts[url.host];
        var path = decodeURIComponent(url.pathname).replace(/\/$/, "");
        var match = path.match(/^\/(?:abs|pdf|src|html)\/(.+)$/);
        if (match) ident = match[1].replace(/\.pdf$/, "");
        else if (source === "hexagon") ident = path.slice(1);
        else return null;
      } catch (error) { return null; }
    } else if (value.includes(":")) {
      var parts = value.split(":");
      if (parts.length !== 2) return null;
      source = parts[0].toLowerCase(); ident = parts[1];
    }
    var valid = source === "arxiv" ? /^(?:\d{4}\.\d{4,5}|[a-z][a-z-]*(?:\.[A-Z]{2})?\/\d{7})(?:v[1-9]\d*)?$/.test(ident) :
      source === "hexagon" && /^\d{4}\.\d{5}(?:v[1-9]\d*)?$/.test(ident);
    if (!valid) return null;
    return {key: source + ":" + ident, source: source, ident: ident, id: ident.replace(/v[1-9]\d*$/, ""),
            version: (ident.match(/v([1-9]\d*)$/) || [])[1] || "",
            url: "https://" + (source === "hexagon" ? "hexagonmath.org" : "arxiv.org") + "/abs/" + ident};
  }

  function checkForms() {
    $$("[data-paper-check]").forEach(function (form) {
      var input = $("input", form), error = $(".check-form-error", form);
      form.addEventListener("submit", function (event) {
        event.preventDefault();
        var ref = paperRef(input.value);
        if (!ref) {
          error.textContent = "Enter a valid arXiv or Hexagon paper link."; error.hidden = false; input.focus();
          return;
        }
        error.hidden = true;
        track("lookup-paper-check");
        try { sessionStorage.setItem("paperlane-check-intent", ref.key); } catch (_) {}
        location.href = "check.html?" + new URLSearchParams({paper: ref.key, run: "1"}).toString();
      });
    });
    var note = $("#queue-note"), api = document.body.dataset.requestApi;
    if (note && api) {
      // Advisory only. Exact matches can still join a busy queue.
      fetch(api + "/api/capacity", {cache: "no-store"}).then(function (r) {
        if (!r.ok) throw Error();
        return r.json();
      }).then(function (q) {
        if (q.active < q.limit - 2) return;
        note.textContent = q.active >= q.limit ? "All slots are busy. Published reports are available below." :
          q.active + " of " + q.limit + " check slots are busy. New checks may take longer.";
        note.hidden = false;
      }).catch(function () {});
    }
    $$("[data-example]").forEach(function (link) {
      link.addEventListener("click", function () { track("open-example-" + link.dataset.example); });
    });
    $$("[data-run-paper-check]").forEach(function (link) {
      link.addEventListener("click", function (event) {
        if (event.button !== 0 || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey || event.defaultPrevented) return;
        var ref = paperRef(link.dataset.runPaperCheck);
        if (!ref) return;
        try { sessionStorage.setItem("paperlane-check-intent", ref.key); } catch (_) { return; }
        var destination = new URL(link.href);
        destination.searchParams.set("run", "fresh");
        event.preventDefault();
        location.href = destination.href;
      });
    });
  }

  function friendlyStatus(status) {
    return {builds: "Builds", sorry: "Builds with gaps", fails: "Does not build", timeout: "Timed out", error: "Check incomplete", queued: "Waiting to check", unmatched: "No matching check", "source-only": "Source files found", unlocated: "Code not found"}[status] || "Not checked yet";
  }

  function paperCheckPage() {
    var pane = $("#paper-check-result");
    if (!pane) return;
    var params = new URLSearchParams(location.search), ref = paperRef(params.get("paper") || params.get("q") || params.get("id"));
    if (!ref) return;
    var section = $(".check-entry");
    if (section) {
      section.classList.add("check-another");
      $(".issue-head", section).hidden = true;
      $(".check-another-label", section).hidden = false;
    }
    $("#paper-link").value = ref.url;
    pane.hidden = false;
    pane.innerHTML = '<p class="mono faint">Looking up the paper…</p>';
    var requested = params.get("requested"), recordId = params.get("request"), timer, lastHTML, lastValue, polling = false;
    var progressPollMs = 6000;
    var api = document.body.dataset.requestApi || "", ticket = params.get("ticket"), viewKey = new URLSearchParams(location.hash.slice(1)).get("view") || "", automatic = false, indexData, busy = false;
    try {
      if (sessionStorage.getItem("paperlane-check-intent") === ref.key) automatic = params.get("run");
      sessionStorage.removeItem("paperlane-check-intent");
    } catch (_) {}
    if (params.has("run")) {
      params.delete("run"); history.replaceState(null, "", location.pathname + "?" + params.toString());
    }
    if (ticket) $("#paper-link").value = "";
    function heading(title, known) {
      return '<header class="request-head"><p class="mono faint">' + (ref.source === "arxiv" ? "arXiv" : "Hexagon") + ' · ' + esc(ref.ident) + '</p><h1>' + esc(title) + '</h1><p><a href="' + esc(ref.url) + '">Read paper ↗</a>' + (known ? ' · <a href="' + esc(known.page) + '">Paper report →</a>' : '') + '</p></header>';
    }
    function lookupKnown(data) {
      var known = data && data.papers[ref.source + ":" + ref.id];
      return known && (!ref.version || Number(ref.version) === known.version) ? known : null;
    }
    function startButton(label) {
      return api ? '<button class="btn primary" type="button" id="start-one-off">' + esc(label) + '</button>' : '';
    }
    function bindStart() {
      var button = $("#start-one-off", pane);
      if (button) button.addEventListener("click", startOneOff);
    }
    function copyCheckLink() {
      return ticket && viewKey ? ' <button type="button" class="link copy-check-link">Copy check link</button>' : "";
    }
    function renderProgress(value, reconnecting) {
      var progress = value && value.progress, phase = !value || value.state === "queued" ? (progress && progress.phase === "retrying" ? "retrying" : "queued") : progress && progress.phase || "starting";
      var stages = ["Start the check", "Find Lean code", "Build and check Lean code", "Review the results"];
      var active = {queued: 0, retrying: 0, starting: 0, finding: 1, preparing: 2, building: 2, reviewing: 3}[phase];
      if (active === undefined) active = 0;
      var details = {
        queued: "Waiting for a checker to pick up your request.",
        retrying: "The previous runner stopped. Paperlane is starting another check.",
        starting: "Starting a clean runner for your check.",
        finding: "Reading the paper, searching GitHub and looking for Lean source files.",
        preparing: "Getting the project and its Lean environment ready.",
        building: "Running Lean and looking for build errors and unfinished proofs.",
        reviewing: "Reviewing the build output and preparing your report."
      };
      var projects = progress && progress.projects || [];
      if (phase === "reviewing" && !projects.length) details.reviewing = "Preparing the result of the Lean code search.";
      var finished = projects.filter(function (project) { return ["finished", "interrupted"].includes(project.phase); }).length;
      var html = '<div class="check-progress"><div class="progress-title"><h2>Live check</h2><span class="mono progress-live"><span class="live-dot"></span> Updates automatically</span></div>';
      if (value && value.attempt > 1) html += '<p class="progress-note">Trying again after an interrupted check.</p>';
      html += '<ol class="progress-steps" aria-label="Check progress">' + stages.map(function (label, i) {
        var state = phase === "reviewing" && !projects.length && i === 2 ? "skipped" : i < active ? "done" : i === active ? "current" : "waiting";
        var marker = state === "done" ? "✓" : state === "skipped" ? "–" : "";
        var stageStatus = {done: "Completed.", current: "In progress.", waiting: "Waiting.", skipped: "Skipped."}[state];
        return '<li class="' + state + '"' + (state === "current" ? ' aria-current="step"' : '') + '><span class="progress-marker" aria-hidden="true">' + marker + '</span><div><strong>' + esc(label) + '</strong><span class="sr"> ' + stageStatus + '</span>' + (state === "current" ? '<p>' + esc(details[phase] || details.starting) + '</p>' : state === "skipped" ? '<p>No build was started.</p>' : '') + '</div></li>';
      }).join("") + '</ol>';
      if (projects.length) {
        var projectLabels = {waiting: "Waiting", preparing: "Preparing", building: "Checking", collecting: "Collecting results", finished: "Check finished", interrupted: "Interrupted"};
        html += '<div class="progress-projects"><div class="progress-project-heading"><strong>Lean projects found</strong><span class="mono">' + finished + ' of ' + projects.length + ' finished</span></div><ul>' + projects.map(function (project) {
          return '<li><span>' + esc(project.name) + '</span><span class="mono">' + esc(projectLabels[project.phase] || "Waiting") + '</span></li>';
        }).join("") + '</ul></div>';
      }
      var lastUpdate = progress && progress.observed_at || value && value.created_at;
      var delayed = value && value.state === "checking" && lastUpdate && Date.now() / 1000 - lastUpdate > 45;
      if (reconnecting || delayed) html += '<p class="progress-note" role="status">Waiting for the next progress update…</p>';
      html += '</div><p class="progress-return">Builds can take a while. Save this link to return later. Your result stays here for 24 hours after it finishes.' + copyCheckLink() + '</p>';
      return html;
    }
    function showOneOff(value, error, reconnecting) {
      if (!error && value) lastValue = value;
      var known = lookupKnown(indexData), result = value && value.result;
      var title = result && result.title || value && value.title || known && known.title || (ref.source === "arxiv" ? "arXiv" : "Hexagon") + ": " + ref.ident;
      var html = heading(title, known);
      if (error) {
        html += '<p class="result-error">' + esc(error) + '</p>' + (timer ? "" : startButton("Try a new check")) +
          ' <a href="checks.html">Browse published checks →</a>';
      } else if (!value || value.state === "queued" || value.state === "checking") {
        html += renderProgress(value, reconnecting);
      } else {
        html += '<h2>' + esc(value.state === "complete" ? "Your check is ready" : value.state === "no-code" ? "No buildable Lean code found" : "Check incomplete") + '</h2><p>' + esc(result && result.message || "The check has finished.") + '</p>' + renderProjects(result && result.observations);
        if (result && result.warnings && result.warnings.length) html += '<p class="faint">' + esc(result.warnings.join(" ")) + '</p>';
        if (result && /^https:\/\/github\.com\/pragyaangaur\/paperlane\/actions\/runs\/\d+$/i.test(result.run || "")) html += '<p class="progress-return"><a href="' + esc(result.run) + '">View check log ↗</a></p>';
        html += '<p class="progress-return">This result is available at this link for 24 hours.' + copyCheckLink() + '</p>' + startButton("Run another check");
      }
      if (known && known.projects.length && (!value || value.state === "queued" || value.state === "checking")) html += '<details class="previous-check"><summary>Last published result</summary>' + renderProjects(known.projects) + '</details>';
      if (html !== lastHTML) {
        var previous = $(".previous-check", pane), expanded = previous && previous.open;
        lastHTML = html; pane.innerHTML = html;
        if (expanded && $(".previous-check", pane)) $(".previous-check", pane).open = true;
        externalize(pane); renderMath(pane); bindStart(); bindCopies();
      }
    }
    function bindCopies() {
      var checkLink = $(".copy-check-link", pane);
      if (checkLink) checkLink.addEventListener("click", function () { copy(location.href, checkLink); });
      $$(".request-copy", pane).forEach(function (button) {
        button.addEventListener("click", function () {
          var image = new URL(button.dataset.badge, location.href).href;
          var report = new URL(button.dataset.report, location.href).href;
          copy("[![Paperlane Lean](" + image + ")](" + report + ")", button, "copy-badge-md");
        });
      });
    }
    function pollOneOff() {
      if (!ticket || polling) return;
      var polledTicket = ticket;
      polling = true;
      fetch(api + "/api/check/" + encodeURIComponent(polledTicket), {cache: "no-store", headers: viewKey ? {"X-Paperlane-View": viewKey} : {}, signal: typeof AbortSignal !== "undefined" && typeof AbortSignal.timeout === "function" ? AbortSignal.timeout(12000) : undefined}).then(async function (response) {
        var value = await response.json();
        if (ticket !== polledTicket) return;
        if (!response.ok) {
          if (response.status === 404) { clearInterval(timer); timer = null; showOneOff(null, value.message); return; }
          throw Error(value.message || "Check status is temporarily unavailable.");
        }
        showOneOff(value);
        if (value.state !== "queued" && value.state !== "checking") { clearInterval(timer); timer = null; }
      }).catch(function () {
        if (ticket === polledTicket) showOneOff(lastValue || {state: "checking"}, null, true);
      }).finally(function () { polling = false; });
    }
    function startOneOff() {
      if (!api || busy) return;
      busy = true; clearInterval(timer); timer = null; ticket = null; lastValue = null; lastHTML = null;
      pane.innerHTML = heading(ref.url, lookupKnown(indexData)) + '<p>Starting your check…</p>';
      fetch(api + "/api/check", {method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify({paper: ref.key})}).then(async function (response) {
        var value = await response.json();
        if (!response.ok || !value.id) throw Error(value.message || "Could not start the check.");
        ticket = value.id; viewKey = value.view_key || "";
        history.replaceState(null, "", location.pathname + "?" + new URLSearchParams({paper: ref.key, ticket: ticket}).toString() + (viewKey ? "#" + new URLSearchParams({view: viewKey}).toString() : ""));
        if ($("#paper-link").value === ref.url) $("#paper-link").value = "";
        showOneOff(value); timer = setInterval(pollOneOff, progressPollMs); pollOneOff();
      }).catch(function (error) { showOneOff(null, error.message); }).finally(function () { busy = false; });
    }
    function renderProjects(projects) {
      if (!projects || !projects.length) return "";
      return '<ul class="request-projects">' + projects.map(function (project) {
        var status = project.label === "Custom setup required" ? project.label : friendlyStatus(project.status);
        var custom = project.custom_build, partial = custom && custom.scope === "partial" && custom.outcome === "passed";
        if (partial) status = "Partial check passed";
        var reportURL = project.report || project.code_url;
        var report = reportURL ? '<a class="request-report" href="' + esc(reportURL) + '">' + (project.badge ? 'View report →' : 'View code ↗') + '</a>' : "";
        var button = project.badge ? '<button class="link mono request-copy" data-badge="' + esc(project.badge) + '" data-report="' + esc(project.report) + '">Copy badge</button>' : "";
        var date = project.checked_at ? '<span class="mono faint">Checked ' + esc(project.checked_at.slice(0, 10)) + '</span>' : "";
        var directory = project.project_path ? '<p class="mono faint checked-directory">' + esc(project.project_path) + '</p>' : "";
        var issue = project.status === "fails" && project.label && project.label.startsWith("does not build: ") ? project.label.slice(16) : project.detail;
        if (project.status === "sorry" && project.label && project.label !== status) issue = project.label;
        var detail = issue && project.status !== "builds" ? '<p class="' + (partial ? 'progress-return' : 'result-error') + '">' + esc(issue.charAt(0).toUpperCase() + issue.slice(1)) + '</p>' : "";
        if (project.scope) detail += '<p class="result-note">' + esc(project.scope) + '</p>';
        if (custom) detail += '<p class="progress-return">' + (custom.verified_modules || []).length + ' of ' + esc(custom.expected_modules) + ' documented modules independently replayed.</p>';
        if (project.build_errors && project.build_errors.length) detail += '<details class="check-errors"><summary>Build error details</summary><ul>' + project.build_errors.map(function(error) { return '<li><code>' + esc(error) + '</code></li>'; }).join("") + '</ul></details>';
        var commit = project.commit ? '<span class="mono faint">Commit ' + esc(project.commit.slice(0,8)) + '</span>' : "";
        return '<li><div><strong>' + esc(project.name) + '</strong><span class="status-pill ' + esc(project.status) + '">' + esc(status) + '</span></div>' + directory + detail + '<div class="request-actions">' + report + button + date + commit + '</div></li>';
      }).join("") + '</ul>';
    }
    function draw(data) {
      var known = lookupKnown(data);
      var chosen = recordId || data.latest[ref.key];
      var request = chosen && data.requests[chosen];
      var current = request && (recordId || (requested && request.started_at >= requested) || (!known && !requested));
      var active = current && request.state === "checking";
      var terminal = current && !active;
      var title = current && request.title || known && known.title || (ref.source === "arxiv" ? "arXiv" : "Hexagon") + ": " + ref.ident;
      var html = '<header class="request-head"><p class="mono faint">' + (ref.source === "arxiv" ? "arXiv" : "Hexagon") + ' · ' + esc(ref.ident) + '</p><h1>' + esc(title) + '</h1><p><a href="' + esc(ref.url) + '">Read paper ↗</a>' + (known ? ' · <a href="' + esc(known.page) + '">Paper report →</a>' : '') + '</p></header>';
      if (active) {
        html += '<p class="request-message"><span class="live-dot"></span> We are checking this paper.</p><p class="faint">Builds can take a few minutes or longer. You can bookmark or share this page and return when it is ready.</p>';
      } else if (terminal) {
        html += '<h2>' + esc(request.state === "complete" ? "Check complete" : request.state === "no-code" ? "No buildable Lean code found" : "Check incomplete") + '</h2><p>' + esc(request.message || "") + '</p>' + renderProjects(request.observations);
        if (request.warnings && request.warnings.length) html += '<p class="faint">' + esc(request.warnings.join(" ")) + '</p>';
      } else if (requested) {
        html += '<p class="faint">No new check has started yet.</p>';
      }
      if (known && !terminal) {
        html += '<h2>' + (active || requested ? "Last known result" : "Published result") + '</h2>' + (known.projects.length ? renderProjects(known.projects) : '<p>We have not found a public Lean project yet.</p>');
        if (!active && !requested) {
          var statuses = known.statuses || [];
          if (statuses.includes("unlocated") || statuses.includes("unmatched")) {
            html += '<p><a href="' + esc(known.page) + '#code">Suggest a repository or project folder →</a></p>';
          } else if (statuses.includes("builds")) {
            html += '<p class="faint">A green badge means the project built successfully. Check the report for which results it covers.</p>';
          }
        }
      } else if (!current && !requested) {
        html += '<h2>No published check yet</h2><p>We have not checked this paper yet.</p>' + (!api ? '<p class="faint">One-off checks are temporarily unavailable.</p>' : "");
      }
      if (api && !active) html += startButton(known ? "Run a fresh check" : "Check this paper");
      if (html !== lastHTML) {
        lastHTML = html; pane.innerHTML = html; externalize(pane); renderMath(pane); bindCopies(); bindStart();
      }
      if ((terminal || (!active && !requested)) && timer) { clearInterval(timer); timer = null; }
    }
    function update() {
      fetch("check-index.json", {cache: "no-store"}).then(function (r) {
        if (!r.ok) throw Error("lookup failed");
        return r.json();
      }).then(function (data) {
        indexData = data;
        if (ticket && api) { pollOneOff(); return; }
        if (automatic && api) {
          var fresh = automatic === "fresh", known = lookupKnown(data);
          automatic = false;
          if (fresh || !known || !known.projects.some(function (p) { return p.checked_at; })) {
            startOneOff(); return;
          }
        }
        draw(data);
      }).catch(function () {
        if (ticket && api) { pollOneOff(); return; }
        if (automatic && api) { automatic = false; startOneOff(); return; }
        lastHTML = null;
        pane.innerHTML = '<p>We could not load the check status. <button class="link mono" id="retry-check-status">Try again</button></p>';
        $("#retry-check-status").addEventListener("click", update);
      });
    }
    timer = setInterval(ticket && api ? pollOneOff : update, ticket && api ? progressPollMs : 20000);
    update();
  }

  function reportFeedback() {
    var panel = $("[data-feedback]");
    if (!panel) return;
    var vote = $("[data-vote]", panel), reasons = $("[data-reasons]", panel);
    var notice = $("[role=status]", panel);
    function enable() {
      if (window.goatcounter && typeof window.goatcounter.count === "function") vote.hidden = false;
    }
    enable();
    var analytics = $("script[data-goatcounter]");
    if (analytics && vote.hidden) analytics.addEventListener("load", enable, {once:true});
    panel.addEventListener("click", function (event) {
      var button = event.target.closest("button[data-answer]");
      if (!button || button.parentElement.hidden) return;
      var answer = button.dataset.answer;
      var ok = track("report-" + panel.dataset.feedback + "-" + answer);
      button.parentElement.hidden = true;
      if (!ok) {
        notice.textContent = "Feedback is unavailable. You can still use GitHub below.";
      } else if (answer === "no") {
        reasons.hidden = false;
        $("button", reasons).focus();
      } else {
        notice.textContent = "Thanks for the feedback.";
      }
    });
    $("[data-feedback-link]", panel).addEventListener("click", function () { track("report-correction-open"); });
  }

  function publicEvidenceEvents() {
    $$("details[data-panel]").forEach(function (details) {
      details.addEventListener("toggle", function () {
        if (details.open) track("report-" + details.dataset.panel + "-open");
      });
    });
    $$("[data-cite-check]").forEach(function (link) {
      link.addEventListener("click", function () { track("open-check-citation"); });
    });
  }

  function cataloguePage() {
    var list = $("#catalog-list");
    if (!list) return;
    var q = $("#catalog-q"), source = $("#catalog-source"), status = $("#catalog-status"), sort = $("#catalog-sort");
    var count = $("#catalog-count"), more = $("#catalog-more"), empty = $("#catalog-empty");
    var promise, generation = 0, limit = 20, observer, searchTimer, typed = false;
    var params = new URLSearchParams(location.search);
    q.value = params.get("q") || params.get("id") || "";
    source.value = params.get("source") || "";
    var automaticStatus = !params.has("status") || (params.has("q") && params.get("status") === "");
    status.value = params.has("status") ? params.get("status") : (q.value ? "" : "checked");
    sort.value = params.get("sort") === "papers" ? "papers" : "checks";
    function update() {
      var ticket = ++generation;
      if (!promise) promise = fetch("catalogue-cards.json").then(function (response) {
        if (!response.ok) throw new Error("Catalogue fetch failed");
        return response.json();
      }).catch(function (error) { promise = null; throw error; });
      count.textContent = "Searching…";
      promise.then(function (cards) {
        if (ticket !== generation) return;
        var raw = q.value.trim(), reference = paperRef(raw);
        var qualified = /^(?:arxiv:|hexagon:|https?:\/\/)/i.test(raw);
        var repository = raw.match(/github\.com\/([\w.-]+\/[\w.-]+)/i);
        var text = reference ? reference.id : (repository ? repository[1].replace(/\.git$/, "") : raw);
        var selectedSource = reference && qualified ? reference.source : source.value;
        var checkLink = $("#check-search-link");
        if (checkLink && reference) {
          checkLink.href = "check.html?" + new URLSearchParams({paper: reference.key});
          checkLink.textContent = "Open this paper’s check →";
        } else if (checkLink) {
          checkLink.href = "index.html";
          checkLink.textContent = "Look up a paper by its link.";
        }
        var words = text.toLowerCase().split(/\s+/).filter(Boolean);
        var current = new URLSearchParams();
        if (raw) current.set("q", raw);
        if (source.value) current.set("source", source.value);
        if (status.value !== "checked" || raw) current.set("status", status.value);
        if (sort.value !== "checks") current.set("sort", sort.value);
        history.replaceState(null, "", location.pathname + (current.toString() ? "?" + current.toString() : ""));
        var matches = cards.filter(function (card) {
          return (!selectedSource || card.source === selectedSource) &&
            (!status.value || (status.value === "checked" ? card.status.some(function (s) { return ["builds", "sorry", "fails", "timeout", "error"].includes(s); }) : card.status.includes(status.value))) &&
            (reference ? card.id === reference.id && (!reference.version || card.version === Number(reference.version)) : words.every(function (word) { return card.search.includes(word); }));
        });
        if (sort.value === "papers") matches.sort(function (a, b) { return b.listed.localeCompare(a.listed); });
        if (observer) observer.disconnect();
        list.innerHTML = matches.slice(0, limit).map(function (card) { return card.html; }).join("");
        count.textContent = matches.length.toLocaleString() + (matches.length === 1 ? " paper" : " papers");
        more.hidden = matches.length <= limit;
        empty.hidden = matches.length !== 0;
        if (typed && raw) {
          searchTimer = setTimeout(function () {
            if (ticket === generation) track(matches.length ? "catalogue-found" : "catalogue-empty");
          }, 1100);
        }
        typed = false;
        externalize(list);
        observer = lazyMath(list);
      }).catch(function () {
        if (ticket === generation) count.textContent = "Could not load the full catalogue. Please try again.";
      });
    }
    function filter() { limit = 20; update(); }
    q.addEventListener("input", function () { clearTimeout(searchTimer); typed = true; if (automaticStatus) status.value = q.value.trim() ? "" : "checked"; filter(); });
    source.addEventListener("change", filter);
    status.addEventListener("change", function () { automaticStatus = false; filter(); });
    sort.addEventListener("change", filter);
    more.addEventListener("click", function () { limit += 20; update(); });
    if (q.value || source.value || status.value !== "checked" || sort.value !== "checks") update();
  }

  function authorDashboard() {
    var q = $("#author-q");
    if (!q) return;
    var list = $("#author-list"), count = $("#author-count");
    var initial = new URLSearchParams(location.search).get("name") || "";
    q.value = initial;
    function normalize(s) { return s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase().trim(); }
    fetch("lean/v1/authors.json").then(function (response) {
      if (!response.ok) throw Error("authors");
      return response.json();
    }).then(function (index) {
      var authors = Object.keys(index.authors).sort(function (a, b) { return a.localeCompare(b); });
      var names = authors.map(normalize);
      function show() {
        var name = q.value.trim(), term = normalize(name);
        var url = new URL(location.href);
        if (name) url.searchParams.set("name", name); else url.searchParams.delete("name");
        history.replaceState(null, "", url);
        if (!term) {
          count.textContent = authors.length.toLocaleString() + " published names in the catalogue";
          list.innerHTML = "";
          return;
        }
        var matches = authors.filter(function (_, i) { return names[i].includes(term); });
        var exact = matches.find(function (a) { return a === name; });
        if (!exact && matches.length === 1 && normalize(matches[0]) === term) exact = matches[0];
        if (!exact) {
          count.textContent = matches.length ? "Showing " + Math.min(25, matches.length) + " of " + matches.length + " names" : "No matches. Try a surname or a different spelling.";
          list.innerHTML = matches.slice(0, 25).map(function (a) {
            return '<a class="author-choice" href="?name=' + encodeURIComponent(a) + '">' + esc(a) + '<span class="mono">' + index.authors[a].length + ' →</span></a>';
          }).join("");
          return;
        }
        var keys = index.authors[exact], total = keys.filter(function (k) {
          return index.papers[k].projects.some(function (p) { return p.badge; });
        }).length;
        count.textContent = exact + " · " + keys.length + (keys.length === 1 ? " paper" : " papers") + " · " + total + " with checks";
        list.innerHTML = keys.map(function (k) {
          var paper = index.papers[k];
          var projects = paper.projects.map(function (p) {
            var link = p.report ? '<a href="' + esc(p.report) + '">' + esc(p.name) + '</a>' : esc(p.name);
            var evidence = p.evidence ? '<p class="author-evidence">' + esc(p.evidence) + '</p>' : "";
            var button = p.badge ? '<button class="link mono" data-copy-badge="' + esc(paper.paper_badge || p.badge) + '" data-report="' + esc(paper.paper_badge ? paper.page : p.report) + '">Copy badge</button>' : "";
            return '<div class="author-project">' + link + '<strong>' + esc(p.label) + '</strong>' + button + '</div>' + evidence;
          }).join("");
          return '<article class="author-work"><span class="mono">' + esc(k) + 'v' + paper.version + '</span><h2><a href="' + esc(paper.page) + '">' + esc(paper.title) + '</a></h2>' + (projects || '<p>Lean project not located yet.</p>') + '</article>';
        }).join("");
        copyBadgeButtons(list);
      }
      q.addEventListener("input", show);
      show();
    }).catch(function () { count.textContent = "Could not load the author index. Please reload the page."; });
  }

  function theoremBrowser() {
    var tools = $(".theorem-tools");
    if (!tools) return;
    var search = $('input[type="search"]', tools), gaps = $('input[type="checkbox"]', tools);
    var rows = $$("details", tools.parentElement).map(function (row) {
      return { row: row, text: row.textContent.toLowerCase(), gap: !!$(".proof-gap", row) };
    });
    function filter() {
      var term = search.value.trim().toLowerCase(), count = 0;
      rows.forEach(function (item) {
        item.row.hidden = (gaps.checked && !item.gap) || !item.text.includes(term);
        if (!item.row.hidden) count++;
      });
      $("output", tools).textContent = count + " of " + rows.length + " shown";
    }
    function reveal() {
      if (!location.hash.startsWith("#theorem-")) return;
      var id;
      try { id = decodeURIComponent(location.hash.slice(1)); } catch (_) { return; }
      var target = document.getElementById(id);
      if (!target || !tools.parentElement.contains(target)) return;
      if (target.hidden) { search.value = ""; gaps.checked = false; filter(); }
      for (var el = target; el; el = el.parentElement) {
        if (el.tagName === "DETAILS") el.open = true;
      }
      target.scrollIntoView({ block: "start" });
    }
    gaps.parentElement.hidden = !rows.some(function (item) { return item.gap; });
    tools.hidden = false;
    search.addEventListener("input", filter);
    gaps.addEventListener("change", filter);
    window.addEventListener("hashchange", reveal);
    filter();
    reveal();
  }

  document.addEventListener("DOMContentLoaded", function () {
    authorDashboard();
    theoremBrowser();
    theme();
    shares();
    copyButtons();
    copyBadgeButtons();
    recoverPaperLink();
    checkForms();
    paperCheckPage();
    reportFeedback();
    publicEvidenceEvents();
    $$("[data-code-suggestion]").forEach(function (link) {
      link.addEventListener("click", function () { track("paper-code-suggestion-open"); });
    });
    cataloguePage();
    externalize();
    lazyMath($("main"));
    drift();
    bands();
  });
})();
