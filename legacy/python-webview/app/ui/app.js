/* PaperOrchestra Studio — UI logic */
"use strict";

const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
let api = null;

const state = {
  settings: {},
  env: {},
  figures: [],          // {path, name, thumb, caption}
  template: "cvpr2025",
  customTemplate: "",
  poll: { offset: 0, timer: null, lines: [], filter: "all", runDir: null, lastRunning: false },
  result: null,
};

const STAGES = [
  { id: "outline", name: "Outline", icon: '<path d="M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"/>' },
  { id: "literature", name: "Literature", icon: '<circle cx="11" cy="11" r="7"/><path d="M21 21l-4.3-4.3"/>' },
  { id: "plotting", name: "Figures", icon: '<path d="M3 3v18h18"/><path d="M7 15l4-4 3 3 5-6"/>' },
  { id: "writing", name: "Writing", icon: '<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z"/>' },
  { id: "refinement", name: "Refinement", icon: '<path d="M12 3l1.9 5.8L20 10l-5 3.6L16.5 20 12 16.5 7.5 20 9 13.6 4 10l6.1-1.2z"/>' },
];
const STATE_LABEL = { pending: "Waiting", active: "Working…", done: "Complete", skipped: "Skipped", error: "Failed", cancelled: "Stopped" };

/* ---------------- utilities ---------------- */
function toast(msg, kind = "info", ms = 3800) {
  const el = document.createElement("div");
  el.className = `toast ${kind}`;
  el.textContent = msg;
  $("#toasts").appendChild(el);
  setTimeout(() => { el.classList.add("out"); setTimeout(() => el.remove(), 320); }, ms);
}
const words = (t) => (t.trim().match(/\S+/g) || []).length;
const fmtTime = (sec) => {
  sec = Math.max(0, Math.floor(sec));
  const h = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
  return (h ? h + ":" + String(m).padStart(2, "0") : String(m).padStart(2, "0")) + ":" + String(s).padStart(2, "0");
};
const fmtDate = (ts) => ts ? new Date(ts * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }) : "";
function debounce(fn, ms) { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; }

/* ---------------- navigation ---------------- */
function go(view) {
  $$(".view").forEach((v) => v.classList.toggle("active", v.id === "view-" + view));
  $$(".nav-item").forEach((n) => n.classList.toggle("active", n.dataset.view === view || (view === "result" && n.dataset.view === "library")));
  if (view === "library") loadLibrary();
  if (view === "settings") renderSettings();
}
document.addEventListener("click", (e) => {
  const nav = e.target.closest(".nav-item");
  if (nav) return go(nav.dataset.view);
  const g = e.target.closest("[data-goto]");
  if (g) { e.preventDefault(); return go(g.dataset.goto); }
  const u = e.target.closest("[data-url]");
  if (u) { e.preventDefault(); api.open_url(u.dataset.url); }
});

/* ---------------- environment / status ---------------- */
async function refreshEnv() {
  state.env = await api.get_environment();
  const set = (id, cls) => { const el = $(id); el.classList.remove("ok", "warn", "err"); el.classList.add(cls); };
  set("#stLlm", state.env.has_llm_key ? "ok" : "err");
  set("#stLatex", state.env.latex_dir ? "ok" : "warn");
  set("#stS2", state.env.has_s2_key ? "ok" : "warn");
  $("#version").textContent = "v" + state.env.version;
  renderReadiness();
}

function renderReadiness() {
  const idea = $("#idea").value.trim(), log = $("#log").value.trim();
  const items = [
    [!!idea, "Research idea", "bad"],
    [!!log, "Experimental log", "bad"],
    [state.env.has_llm_key, "Model API key", "bad", "settings"],
    [!!state.env.latex_dir, "LaTeX installed (needed for PDF)", "warn", "settings"],
  ];
  if (!$("#usePlotting").checked && state.figures.length === 0)
    items.push([false, "No figures — enable generation or add some", "warn"]);
  $("#readiness").innerHTML = items.map(([ok, label, sev, goto]) =>
    `<div class="ready-item ${ok ? "ok" : sev}"><i>${ok ? "✓" : sev === "bad" ? "✕" : "!"}</i>${esc(label)}${!ok && goto ? `<a href="#" data-goto="${goto}">Fix</a>` : ""}</div>`
  ).join("");
  const running = !!state.env.active_run || state.poll.lastRunning;
  $("#btnCompose").disabled = !idea || !log || running;
  $("#btnCompose span").textContent = running ? "A paper is being written…" : "Compose paper";
}

/* ---------------- compose: drafts ---------------- */
const DRAFT_KEY = "po.draft.v1";
const saveDraft = debounce(() => {
  try {
    localStorage.setItem(DRAFT_KEY, JSON.stringify({
      title: $("#paperTitle").value, idea: $("#idea").value, log: $("#log").value,
      figures: state.figures.map(({ path, name, caption }) => ({ path, name, caption })),
      template: state.template, customTemplate: state.customTemplate,
    }));
  } catch (_) {}
}, 400);

async function restoreDraft() {
  let d;
  try { d = JSON.parse(localStorage.getItem(DRAFT_KEY) || "null"); } catch (_) {}
  if (!d) return;
  $("#paperTitle").value = d.title || "";
  $("#idea").value = d.idea || "";
  $("#log").value = d.log || "";
  if (d.template) state.template = d.template;
  state.customTemplate = d.customTemplate || "";
  // thumbnails are regenerated lazily only for files that still exist
  state.figures = [];
  for (const f of d.figures || []) {
    const staged = await api.restore_figure(f.path);
    if (staged) state.figures.push({ ...staged, caption: f.caption });
  }
  updateCounts();
}

function updateCounts() {
  $("#ideaCount").textContent = words($("#idea").value).toLocaleString() + " words";
  $("#logCount").textContent = words($("#log").value).toLocaleString() + " words";
  renderReadiness();
}

/* ---------------- compose: templates ---------------- */
function renderTemplates() {
  const list = [...(state.env.templates || []), "custom"];
  if (!list.includes(state.template)) state.template = list[0];
  $("#templateSeg").innerHTML = list.map((t) =>
    `<button data-value="${esc(t)}" class="${t === state.template ? "active" : ""}">${t === "custom" ? "Custom…" : esc(t.replace(/(\d{4})$/, " $1").toUpperCase())}</button>`).join("");
  $("#customTplRow").classList.toggle("hidden", state.template !== "custom");
  $("#customTpl").value = state.customTemplate;
}
$("#templateSeg").addEventListener("click", (e) => {
  const b = e.target.closest("button"); if (!b) return;
  state.template = b.dataset.value; renderTemplates(); saveDraft();
});
$("#btnCustomTpl").onclick = async () => {
  const p = await api.browse_folder(state.customTemplate);
  if (p) { state.customTemplate = p; $("#customTpl").value = p; saveDraft(); }
};

/* ---------------- compose: figures ---------------- */
function renderFigures() {
  $("#figGrid").innerHTML = state.figures.map((f, i) => `
    <div class="fig-card">
      <div class="thumb" style="background-image:url('${f.thumb}')"></div>
      <button class="remove" data-rm="${i}" title="Remove"><svg viewBox="0 0 24 24"><path d="M18 6L6 18M6 6l12 12"/></svg></button>
      <div class="fig-body">
        <div class="fig-name" title="${esc(f.name)}">${esc(f.name)}</div>
        <textarea data-cap="${i}" placeholder="Caption — what does this figure show?">${esc(f.caption)}</textarea>
      </div>
    </div>`).join("");
  $("#dzEmpty").classList.toggle("hidden", state.figures.length > 0);
  renderReadiness();
}
$("#figGrid").addEventListener("click", (e) => {
  const rm = e.target.closest("[data-rm]");
  if (rm) { state.figures.splice(+rm.dataset.rm, 1); renderFigures(); saveDraft(); }
});
$("#figGrid").addEventListener("input", (e) => {
  if (e.target.dataset.cap !== undefined) { state.figures[+e.target.dataset.cap].caption = e.target.value; saveDraft(); }
});
const addFigs = async () => {
  const figs = await api.pick_figures();
  if (figs && figs.length) { state.figures.push(...figs); renderFigures(); saveDraft(); }
};
$("#btnAddFig").onclick = addFigs;
$("#dzBrowse").onclick = (e) => { e.preventDefault(); addFigs(); };

const readAsDataURL = (file) => new Promise((res, rej) => { const r = new FileReader(); r.onload = () => res(r.result); r.onerror = rej; r.readAsDataURL(file); });
const readAsText = (file) => new Promise((res, rej) => { const r = new FileReader(); r.onload = () => res(r.result); r.onerror = rej; r.readAsText(file); });

function setupDrop(el, onFiles) {
  ["dragenter", "dragover"].forEach((ev) => el.addEventListener(ev, (e) => { e.preventDefault(); el.classList.add("drag"); }));
  ["dragleave", "drop"].forEach((ev) => el.addEventListener(ev, (e) => { e.preventDefault(); el.classList.remove("drag"); }));
  el.addEventListener("drop", (e) => { if (e.dataTransfer.files.length) onFiles([...e.dataTransfer.files]); });
}
setupDrop($("#dropzone"), async (files) => {
  let added = 0;
  for (const f of files) {
    if (!/\.(png|jpe?g|pdf)$/i.test(f.name)) continue;
    const fig = await api.add_figure_data(f.name, await readAsDataURL(f));
    if (fig) { state.figures.push(fig); added++; }
  }
  if (!added) toast("Only PNG, JPG and PDF figures are supported.", "warn");
  renderFigures(); saveDraft();
});
for (const id of ["idea", "log"]) {
  setupDrop($("#" + id), async (files) => {
    const f = files[0];
    if (!/\.(md|txt|tex|markdown)$/i.test(f.name)) return toast("Drop a .md, .txt or .tex file.", "warn");
    $("#" + id).value = await readAsText(f); updateCounts(); saveDraft();
    toast(`Imported ${f.name}`, "ok");
  });
}
$$("[data-import]").forEach((b) => b.onclick = async () => {
  const r = await api.import_text_file();
  if (r) { $("#" + b.dataset.import).value = r.text; updateCounts(); saveDraft(); toast(`Imported ${r.name}`, "ok"); }
});
["idea", "log", "paperTitle"].forEach((id) => $("#" + id).addEventListener("input", () => { updateCounts(); saveDraft(); }));
$("#usePlotting").addEventListener("change", renderReadiness);

$("#btnExample").onclick = async () => {
  const ex = await api.load_example();
  $("#idea").value = ex.idea; $("#log").value = ex.log;
  $("#paperTitle").value = "TSAM: Temporal SAM for Ref-AVS";
  state.figures = ex.figures; state.template = ex.template;
  renderTemplates(); renderFigures(); updateCounts(); saveDraft();
  toast("CVPR example loaded", "ok");
};
$("#btnClear").onclick = () => {
  if (!confirm("Clear the title, idea, log and figures?")) return;
  $("#idea").value = ""; $("#log").value = ""; $("#paperTitle").value = "";
  state.figures = []; renderFigures(); updateCounts(); saveDraft();
};

/* ---------------- compose: settings-backed defaults ---------------- */
function applyDefaults() {
  const s = state.settings;
  $("#writerModel").value = s.writer_model;
  $("#reflectionModel").value = s.reflection_model;
  $("#plottingModel").value = s.plotting_model;
  $("#imageModel").value = s.image_model;
  $("#criticRounds").value = s.critic_rounds;
  $("#usePlotting").checked = !!s.use_plotting;
  const now = new Date();
  $("#cutoff").value = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}`;
}
const persistModelPrefs = debounce(() => {
  api.save_settings({
    writer_model: $("#writerModel").value.trim(), reflection_model: $("#reflectionModel").value.trim(),
    plotting_model: $("#plottingModel").value.trim(), image_model: $("#imageModel").value.trim(),
    critic_rounds: +$("#criticRounds").value || 3, use_plotting: $("#usePlotting").checked,
  });
}, 600);
["writerModel", "reflectionModel", "plottingModel", "imageModel", "criticRounds", "usePlotting"].forEach((id) =>
  $("#" + id).addEventListener("change", persistModelPrefs));

/* ---------------- compose: start ---------------- */
$("#btnCompose").onclick = async () => {
  if (state.template === "custom" && !state.customTemplate) return toast("Choose a custom template folder.", "warn");
  if (!state.env.latex_dir && !confirm("No LaTeX engine (pdflatex) was found, so the PDF cannot be compiled and the run will likely fail at the end.\n\nStart anyway?")) return;
  const btn = $("#btnCompose"); btn.disabled = true;
  const cfg = {
    title: $("#paperTitle").value.trim() || "Untitled paper",
    idea: $("#idea").value, log: $("#log").value,
    figures: state.figures.map(({ path, name, caption }) => ({ path, name, caption })),
    template: state.template === "custom" ? "" : state.template,
    custom_template_dir: state.template === "custom" ? state.customTemplate : "",
    writer_model: $("#writerModel").value.trim(),
    reflection_model: $("#reflectionModel").value.trim(),
    plotting_model: $("#plottingModel").value.trim(),
    image_model: $("#imageModel").value.trim(),
    critic_rounds: +$("#criticRounds").value || 3,
    research_cutoff: $("#cutoff").value || "",
    use_plotting: $("#usePlotting").checked,
  };
  const r = await api.start_run(cfg);
  if (!r.ok) { btn.disabled = false; toast(r.error, "err", 6000); if (r.goto) go(r.goto); return; }
  toast("Orchestra is warming up — this can take a while.", "ok");
  resetRunView(cfg.title);
  state.env.active_run = r.run_dir;
  go("run");
  startPolling();
};

/* ---------------- live run ---------------- */
function resetRunView(title) {
  state.poll.offset = 0; state.poll.lines = [];
  $("#console").innerHTML = "";
  $("#runTitle").textContent = title || "Untitled paper";
  $("#doneBanner").classList.add("hidden"); $("#failBanner").classList.add("hidden");
  $("#runEmpty").classList.add("hidden"); $("#runPanel").classList.remove("hidden");
}

function renderStepper(stages) {
  $("#stepper").innerHTML = STAGES.map((s) => {
    const st = stages[s.id] || "pending";
    const icon = st === "done" ? '<path d="M20 6L9 17l-5-5"/>' : st === "error" || st === "cancelled" ? '<path d="M18 6L6 18M6 6l12 12"/>' : s.icon;
    return `<div class="step ${st}"><div class="step-node"><svg viewBox="0 0 24 24">${icon}</svg></div>
      <div class="step-name">${s.name}</div><div class="step-state">${STATE_LABEL[st] || st}</div></div>`;
  }).join("");
  const counted = STAGES.filter((s) => stages[s.id] !== "skipped");
  const score = counted.reduce((a, s) => a + (stages[s.id] === "done" ? 1 : stages[s.id] === "active" ? 0.45 : 0), 0);
  $("#progressBar").style.width = Math.round((score / counted.length) * 100) + "%";
}

function lineClass(t) {
  if (/Traceback|EXCEPTION|Error|❌|failed/i.test(t)) return "err";
  if (/warn|⚠/i.test(t)) return "warn";
  if (/✅|success|saved to|complete/i.test(t)) return "ok";
  if (/^\s*(=+|🚀|>>|> )/.test(t)) return "head";
  if (/^\s*\[DEBUG\]/.test(t)) return "dim";
  return "";
}
const lineHtml = ([tag, t]) => `<span class="ln ${lineClass(t)}">${esc(t) || " "}</span>`;

function appendLines(lines) {
  const con = $("#console");
  const f = state.poll.filter;
  const shown = f === "all" ? lines : lines.filter((l) => l[0] === f);
  if (shown.length) con.insertAdjacentHTML("beforeend", shown.map(lineHtml).join(""));
  while (con.childElementCount > 6000) con.firstElementChild.remove();
  if ($("#autoScroll").checked) con.scrollTop = con.scrollHeight;
}
function rerenderConsole() {
  const con = $("#console");
  const f = state.poll.filter;
  const shown = (f === "all" ? state.poll.lines : state.poll.lines.filter((l) => l[0] === f)).slice(-6000);
  con.innerHTML = shown.length ? shown.map(lineHtml).join("") : `<span class="placeholder">No output for this stage yet.</span>`;
  con.scrollTop = con.scrollHeight;
}
$("#logTabs").addEventListener("click", (e) => {
  const b = e.target.closest(".tab"); if (!b) return;
  $$("#logTabs .tab").forEach((t) => t.classList.toggle("active", t === b));
  state.poll.filter = b.dataset.filter; rerenderConsole();
});
$("#btnCopyLog").onclick = () => {
  navigator.clipboard.writeText(state.poll.lines.map((l) => l[1]).join("\n")).then(() => toast("Log copied", "ok"));
};

function startPolling() {
  clearInterval(state.poll.timer);
  state.poll.timer = setInterval(pollOnce, 900);
  pollOnce();
}
async function pollOnce() {
  const p = await api.poll(state.poll.offset);
  if (!p.active) { clearInterval(state.poll.timer); return; }
  if (state.poll.runDir !== p.run_dir) {
    state.poll.runDir = p.run_dir;
    if (state.poll.offset === 0) resetRunView(p.title);
  }
  if (p.lines.length) {
    state.poll.lines.push(...p.lines);
    if (state.poll.lines.length > 20000) state.poll.lines.splice(0, state.poll.lines.length - 20000);
    $("#console .placeholder")?.remove();
    appendLines(p.lines);
  }
  state.poll.offset = p.offset;
  renderStepper(p.stages);
  $("#runTimer").textContent = fmtTime(p.elapsed);
  $("#progressBar").classList.toggle("running", p.running);
  $("#liveDot").classList.toggle("hidden", !p.running);
  $("#btnCancel").classList.toggle("hidden", !p.running);
  const pill = $("#runStatus");
  if (p.running) {
    pill.className = "pill"; pill.textContent = p.retries ? `Running · retry ${p.retries}` : "Running";
    $("#runEyebrow").textContent = "Writing in progress";
  } else {
    clearInterval(state.poll.timer);
    if (p.success) {
      pill.className = "pill ok"; pill.textContent = "Complete";
      $("#runEyebrow").textContent = "Finished in " + fmtTime(p.elapsed);
      $("#doneBanner").classList.remove("hidden");
    } else {
      pill.className = p.cancelled ? "pill muted" : "pill err";
      pill.textContent = p.cancelled ? "Stopped" : "Failed";
      $("#runEyebrow").textContent = p.cancelled ? "Run stopped" : "Run failed";
      $("#failTitle").textContent = p.cancelled ? "You stopped this run." : "The run did not finish.";
      $("#failText").textContent = p.cancelled ? "Partial outputs are kept in the run folder." :
        (p.hint || (!state.env.latex_dir ? "No LaTeX engine was found — install MiKTeX and try again." : "Check the log below for the error."));
      $("#failBanner").classList.remove("hidden");
    }
    if (state.poll.lastRunning) {
      toast(p.success ? "Your paper is ready!" : p.cancelled ? "Run stopped." : "Run failed — see log.", p.success ? "ok" : "err", 6000);
    }
    state.env.active_run = null;
  }
  state.poll.lastRunning = p.running;
  renderReadiness();
}
$("#btnCancel").onclick = async () => {
  if (!confirm("Stop writing this paper? Partial outputs are kept.")) return;
  await api.cancel_run();
  toast("Stopping…", "warn");
};
$("#btnViewResult").onclick = () => openResult(state.poll.runDir);
$("#btnOpenRunFolder").onclick = () => api.open_folder(state.poll.runDir);

/* ---------------- library ---------------- */
const STATUS_PILL = { done: ["ok", "Complete"], running: ["", "Running"], failed: ["err", "Failed"], cancelled: ["muted", "Stopped"], interrupted: ["muted", "Interrupted"] };
let libRuns = [];
async function loadLibrary() {
  libRuns = await api.list_runs();
  renderLibrary();
}
function renderLibrary() {
  const q = $("#libSearch").value.trim().toLowerCase();
  const runs = libRuns.filter((r) => !q || (r.title + " " + r.name + " " + r.model + " " + r.template).toLowerCase().includes(q));
  $("#libEmpty").classList.toggle("hidden", libRuns.length > 0);
  $("#libGrid").innerHTML = runs.map((r) => {
    const [cls, label] = STATUS_PILL[r.status] || ["muted", r.status];
    return `<div class="card run-card" data-dir="${esc(r.dir)}" data-status="${esc(r.status)}">
      <div class="rc-top"><div class="rc-icon"></div><h4>${esc(r.title)}</h4><span class="pill ${cls}">${label}</span></div>
      <div class="rc-meta">${r.template ? `<span class="tag">${esc(r.template.toUpperCase())}</span>` : ""}${r.model ? `<span class="tag">${esc(r.model)}</span>` : ""}${r.plotting ? `<span class="tag">Figures</span>` : ""}</div>
      <div class="rc-date">${fmtDate(r.started)}${r.ended && r.started ? " · " + fmtTime(r.ended - r.started) : ""}</div>
    </div>`;
  }).join("");
}
$("#libSearch").addEventListener("input", renderLibrary);
$("#libGrid").addEventListener("click", (e) => {
  const c = e.target.closest(".run-card"); if (!c) return;
  if (c.dataset.status === "running") { go("run"); startPolling(); } else openResult(c.dataset.dir);
});
$("#btnOpenRoot").onclick = () => api.open_folder(state.settings.output_root);

/* ---------------- result ---------------- */
async function openResult(dir) {
  go("result");
  $("#resTitle").textContent = "Loading…";
  $("#pagesGrid").innerHTML = `<div class="empty-note"><div class="spinner" style="margin:auto"></div></div>`;
  const d = await api.get_run_details(dir);
  state.result = d;
  const meta = d.meta || {}, cfg = meta.config || {};
  $("#resTitle").textContent = meta.title || dir.split(/[\\/]/).pop();
  $("#resMeta").innerHTML = [
    fmtDate(meta.started),
    meta.ended && meta.started ? "⏱ " + fmtTime(meta.ended - meta.started) : "",
    cfg.template_dir ? cfg.template_dir.split(/[\\/]/).pop().toUpperCase() : "",
    cfg.writer_model || "",
    d.n_pages ? d.n_pages + " pages" : "",
  ].filter(Boolean).map((x) => `<span>${esc(x)}</span>`).join("");
  $("#btnOpenPdf").disabled = !d.has_pdf;
  $("#btnExport").disabled = !d.has_tex;

  $("#pagesGrid").innerHTML = d.pages.length
    ? d.pages.map((src, i) => `<div class="page-thumb" data-src="${i}"><img src="${src}" alt="Page ${i + 1}"><span>${i + 1}</span></div>`).join("") +
      (d.n_pages > d.pages.length ? `<div class="more-pages" id="morePages"><div><b>+${d.n_pages - d.pages.length} more pages</b><br><small>Open the full PDF</small></div></div>` : "")
    : `<div class="empty-note">No compiled PDF in this run${meta.status === "failed" ? " — it failed before compiling. See the Log tab." : "."}</div>`;

  $("#figsGrid").innerHTML = d.figures.length
    ? d.figures.map((f, i) => `<div class="card fig-result"><div class="img" data-fig="${i}"><img src="${f.thumb}" alt=""></div><div class="cap"><b>${esc(f.title)}</b><p>${esc(f.caption)}</p></div></div>`).join("")
    : `<div class="empty-note">No figures for this run.</div>`;

  $("#refCount").textContent = d.citations.length || "";
  renderRefs();
  $("#outlineTree").innerHTML = d.outline ? renderTree(d.outline, "outline", true) : `<div class="empty-note">No outline was generated.</div>`;
  $("#resLog").innerHTML = d.log_tail.length ? d.log_tail.map((t) => lineHtml(["", t])).join("") : `<span class="placeholder">No log available.</span>`;
  $("#resLog").scrollTop = $("#resLog").scrollHeight;
  selectPane("pages");
}
function renderRefs() {
  const q = $("#refSearch").value.trim().toLowerCase();
  const list = (state.result?.citations || []).filter((c) => !q || (c.title + c.authors + c.key + c.year).toLowerCase().includes(q));
  $("#refList").innerHTML = list.length ? list.map((c, i) => `<div class="ref"><div class="n">[${i + 1}]</div>
    <div><div class="t">${esc(c.title)}</div><div class="a">${esc(c.authors)}${c.year ? " · " + esc(c.year) : ""}${c.venue ? " · " + esc(c.venue) : ""}</div></div>
    <span class="k">${esc(c.key)}</span></div>`).join("") : `<div class="empty-note">No references${q ? " match your filter" : " were collected"}.</div>`;
}
$("#refSearch").addEventListener("input", renderRefs);

function renderTree(v, key, open) {
  if (v === null || typeof v !== "object") return `<div class="kv"><b>${esc(key)}</b><span class="str">${esc(v)}</span></div>`;
  const isArr = Array.isArray(v);
  const entries = isArr ? v.map((x, i) => [i, x]) : Object.entries(v);
  const label = (x, k) => (x && typeof x === "object" && !Array.isArray(x) && (x.section_title || x.title || x.name || x.figure_id)) || (isArr ? `#${+k + 1}` : k);
  return `<details ${open ? "open" : ""}><summary>${esc(key)}<span class="ty">${isArr ? entries.length + " items" : ""}</span></summary>${
    entries.map(([k, x]) => (x !== null && typeof x === "object") ? renderTree(x, label(x, k), false) : `<div class="kv"><b>${esc(isArr ? "•" : k)}</b><span class="str">${esc(x)}</span></div>`).join("")
  }</details>`;
}

function selectPane(p) {
  $$("#resTabs .tab").forEach((t) => t.classList.toggle("active", t.dataset.pane === p));
  $$(".pane").forEach((x) => x.classList.toggle("active", x.id === "pane-" + p));
}
$("#resTabs").addEventListener("click", (e) => { const t = e.target.closest(".tab"); if (t) selectPane(t.dataset.pane); });
$("#pagesGrid").addEventListener("click", (e) => {
  if (e.target.closest("#morePages")) return api.open_pdf(state.result.run_dir);
  const p = e.target.closest(".page-thumb"); if (p) lightbox(state.result.pages[+p.dataset.src]);
});
$("#figsGrid").addEventListener("click", (e) => { const f = e.target.closest("[data-fig]"); if (f) lightbox(state.result.figures[+f.dataset.fig].thumb); });
function lightbox(src) { $("#lightboxImg").src = src; $("#lightbox").classList.remove("hidden"); }
$("#lightbox").onclick = () => $("#lightbox").classList.add("hidden");
document.addEventListener("keydown", (e) => { if (e.key === "Escape") $("#lightbox").classList.add("hidden"); });

$("#btnOpenPdf").onclick = () => api.open_pdf(state.result.run_dir);
$("#btnResFolder").onclick = () => api.open_folder(state.result.run_dir);
$("#btnExport").onclick = async () => {
  const r = await api.export_latex(state.result.run_dir);
  if (r.ok) toast("LaTeX project exported to " + r.path, "ok", 5000);
};
$("#btnDelete").onclick = async () => {
  if (!confirm("Delete this run and all its files from disk? This cannot be undone.")) return;
  const r = await api.delete_run(state.result.run_dir);
  if (r.ok) { toast("Run deleted", "ok"); go("library"); } else toast(r.error, "err");
};

/* ---------------- settings ---------------- */
const SETTING_FIELDS = ["GEMINI_API_KEY", "OPENAI_API_KEY", "SEMANTIC_SCHOLAR_API_KEY", "VERTEX_AI_PROJECT", "VERTEX_AI_LOCATION", "latex_bin_dir", "output_root"];
function renderSettings() {
  for (const k of SETTING_FIELDS) $("#s_" + k).value = state.settings[k] || "";
  $$("#themeSeg button").forEach((b) => b.classList.toggle("active", b.dataset.value === (state.settings.theme || "dark")));
  const ok = !!state.env.latex_dir;
  const ls = $("#latexStatus");
  ls.className = "latex-status " + (ok ? "ok" : "bad");
  ls.innerHTML = ok
    ? `<div class="ic"><svg viewBox="0 0 24 24"><path d="M20 6L9 17l-5-5"/></svg></div><div><b>pdflatex & bibtex found</b><span>${esc(state.env.latex_dir)}</span></div>`
    : `<div class="ic"><svg viewBox="0 0 24 24"><path d="M12 9v4M12 17h.01"/><path d="M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/></svg></div>
       <div><b>No LaTeX engine found</b><span>PaperOrchestra compiles your paper with pdflatex. Install MiKTeX (recommended — set “install missing packages” to <i>Yes</i>) or TeX Live, then restart the app.</span>
       <button class="btn tiny primary" data-url="https://miktex.org/download">Download MiKTeX</button></div>`;
}
$$(".eye").forEach((b) => b.onclick = () => {
  const i = b.previousElementSibling; const show = i.type === "password";
  i.type = show ? "text" : "password"; b.textContent = show ? "Hide" : "Show";
});
$$("[data-browse]").forEach((b) => b.onclick = async () => {
  const id = b.dataset.browse; const p = await api.browse_folder($("#" + id).value);
  if (p) $("#" + id).value = p;
});
$("#themeSeg").addEventListener("click", (e) => {
  const b = e.target.closest("button"); if (!b) return;
  state.settings.theme = b.dataset.value; applyTheme();
  $$("#themeSeg button").forEach((x) => x.classList.toggle("active", x === b));
  api.save_settings({ theme: b.dataset.value });
});
function applyTheme() { document.documentElement.dataset.theme = state.settings.theme || "dark"; }
$("#btnSaveSettings").onclick = async () => {
  const upd = {};
  for (const k of SETTING_FIELDS) upd[k] = $("#s_" + k).value.trim();
  await api.save_settings(upd);
  state.settings = await api.get_settings();
  await refreshEnv(); renderSettings();
  toast("Settings saved", "ok");
};

/* ---------------- boot ---------------- */
async function boot() {
  api = window.pywebview.api;
  state.settings = await api.get_settings();
  applyTheme();
  await refreshEnv();
  applyDefaults();
  renderTemplates();
  await restoreDraft();
  renderTemplates(); renderFigures(); updateCounts();
  if (state.env.active_run) startPolling();
  if (!state.env.has_llm_key) setTimeout(() => toast("Welcome! Add your Gemini API key in Settings to get started.", "info", 7000), 600);
  $("#boot").classList.add("gone");
}
if (window.pywebview && window.pywebview.api) boot();
else window.addEventListener("pywebviewready", boot);
