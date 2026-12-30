"use strict";
const $ = (sel) => document.querySelector(sel);
const $$ = (sel) => Array.from(document.querySelectorAll(sel));
const today = () => new Date().toISOString().slice(0, 10);
let builder = [];
let restTimer = null;
let restRemaining = 90;
let guided = null;
let editingId = null;

const TOKEN_KEY = "fitness_token";
function getToken() { try { return localStorage.getItem(TOKEN_KEY) || ""; } catch (e) { return ""; } }
function setToken(token) { try { if (token) localStorage.setItem(TOKEN_KEY, token); else localStorage.removeItem(TOKEN_KEY); } catch (e) { /* private mode */ } }
let authUser = null;
let appInitialized = false;

async function api(path, options) {
  const opts = Object.assign({}, options || {});
  const headers = Object.assign({ "Content-Type": "application/json" }, opts.headers || {});
  const token = getToken();
  if (token) headers.Authorization = "Bearer " + token;
  opts.headers = headers;
  const res = await fetch(path, opts);
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    if (res.status === 401 && path.indexOf("/api/auth/") !== 0) {
      setToken("");
      showAuthGate("Your session has expired. Sign in again.");
    }
    throw new Error(data.error || ("Request failed: " + res.status));
  }
  return data;
}

/* ---------- auth gate ---------- */
function setAuthMessage(message) {
  const el = $("#authError");
  if (el) el.textContent = message || "";
}
function showAuthGate(message) {
  authUser = null;
  appInitialized = false;
  const gate = $("#authGate");
  if (gate) gate.classList.remove("hidden");
  ["appHeader", "appMain", "bottomTabs"].forEach((id) => {
    const el = document.getElementById(id);
    if (el) el.classList.add("hidden");
  });
  document.body.classList.add("auth-locked");
  setAuthMessage(message || "");
}
function showApp(user) {
  authUser = user || {};
  const gate = $("#authGate");
  if (gate) gate.classList.add("hidden");
  ["appHeader", "appMain", "bottomTabs"].forEach((id) => {
    const el = document.getElementById(id);
    if (el) el.classList.remove("hidden");
  });
  document.body.classList.remove("auth-locked");
  const line = $("#userLine");
  if (line) line.textContent = authUser.display_name || authUser.email || "";
  initApp();
}
function initApp() {
  if (appInitialized) return;
  appInitialized = true;
  $("#todayLine").textContent = new Date().toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" });
  api("/api/health").then((h) => { $("#healthLine").textContent = h.exercises + " exercises in library - engine v" + h.version; }).catch(() => {});
  loadRings();
  loadExercises();
  loadRoutines();
  loadProgress();
  if ("serviceWorker" in navigator) { navigator.serviceWorker.register("/sw.js").catch(() => {}); }
}
function finishAuth(data) {
  if (data && data.token) setToken(data.token);
  setAuthMessage("");
  showApp((data && data.user) || {});
}
function setAuthMode(register) {
  const loginForm = $("#loginForm");
  const registerForm = $("#registerForm");
  if (loginForm) loginForm.classList.toggle("hidden", register);
  if (registerForm) registerForm.classList.toggle("hidden", !register);
  const showLoginBtn = $("#showLoginBtn");
  const showRegisterBtn = $("#showRegisterBtn");
  if (showLoginBtn) showLoginBtn.classList.toggle("active", !register);
  if (showRegisterBtn) showRegisterBtn.classList.toggle("active", register);
  setAuthMessage("");
}
const showLoginBtn0 = $("#showLoginBtn");
if (showLoginBtn0) showLoginBtn0.addEventListener("click", () => setAuthMode(false));
const showRegisterBtn0 = $("#showRegisterBtn");
if (showRegisterBtn0) showRegisterBtn0.addEventListener("click", () => setAuthMode(true));
const loginForm0 = $("#loginForm");
if (loginForm0) loginForm0.addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const f = ev.target;
  try {
    const data = await api("/api/auth/login", { method: "POST", body: JSON.stringify({ email: f.elements.email.value, password: f.elements.password.value }) });
    finishAuth(data);
  } catch (e) { setAuthMessage(e.message); }
});
const registerForm0 = $("#registerForm");
if (registerForm0) registerForm0.addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const f = ev.target;
  try {
    const data = await api("/api/auth/register", { method: "POST", body: JSON.stringify({ email: f.elements.email.value, display_name: f.elements.display_name.value || "", password: f.elements.password.value }) });
    finishAuth(data);
  } catch (e) { setAuthMessage(e.message); }
});
const passkeyBtn0 = $("#passkeyBtn");
if (passkeyBtn0) passkeyBtn0.addEventListener("click", async () => {
  const out = $("#passkeyStatus");
  try {
    const data = await api("/api/auth/passkey/status");
    if (out) out.textContent = data.webauthn_available ? "Passkeys are available on this server." : (data.note || "Passkey sign-in is not available yet; use your password.");
  } catch (e) { if (out) out.textContent = e.message; }
});
const logoutBtn0 = $("#logoutBtn");
if (logoutBtn0) logoutBtn0.addEventListener("click", async () => {
  try { await api("/api/auth/logout", { method: "POST" }); } catch (e) { /* clear locally either way */ }
  setToken("");
  showAuthGate("");
});
function fmtTime(sec) {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return m + ":" + String(s).padStart(2, "0");
}
function equipLabel(ex) {
  if (!ex.equipment) return "";
  if (typeof ex.equipment === "string") return ex.equipment;
  return ex.equipment.value || ex.equipment.kind || "";
}
function esc(s) {
  return String(s == null ? "" : s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/* ---------- tabs ---------- */
function showTab(name) {
  $$(".tab-page").forEach((el) => el.classList.toggle("hidden", el.id !== "tab-" + name));
  $$("#topTabs button, #bottomTabs button").forEach((b) => b.classList.toggle("active", b.dataset.tab === name));
  if (name === "progress") loadProgress();
  if (name === "health") loadHealth();
  window.scrollTo({ top: 0 });
}
document.addEventListener("click", (ev) => {
  const btn = ev.target.closest("button[data-tab]");
  if (btn) showTab(btn.dataset.tab);
});

/* ---------- rings ---------- */
function setRing(id, frac) {
  const el = document.getElementById(id);
  if (!el) return;
  const r = Number(el.getAttribute("r"));
  const c = 2 * Math.PI * r;
  const f = Math.max(0, Math.min(1, frac || 0));
  el.style.strokeDasharray = String(c);
  el.style.strokeDashoffset = String(c * (1 - f));
}
async function loadRings() {
  try {
    const data = await api("/api/rings?date=" + today());
    setRing("ringMove", data.rings.move_frac);
    setRing("ringExercise", data.rings.exercise_frac);
    setRing("ringStand", data.rings.stand_frac);
    $("#legendMove").textContent = Math.round(data.day.move_kcal) + "/" + Math.round(data.goals.move_kcal) + " CAL";
    $("#legendExercise").textContent = Math.round(data.day.exercise_min) + "/" + Math.round(data.goals.exercise_min) + " MIN";
    $("#legendStand").textContent = (Math.round(data.day.stand_hours * 2) / 2) + "/" + data.goals.stand_hours + " HR";
    $("#streakLine").textContent = data.streak > 0 ? ("Close all your rings: " + data.streak + "-day streak") : "";
    const form = $("#activityForm");
    if (form && Number(form.elements.move_kcal.value || 0) === 0) {
      form.elements.move_kcal.value = data.day.move_kcal || "";
      form.elements.exercise_min.value = data.day.exercise_min || "";
      form.elements.stand_hours.value = data.day.stand_hours || "";
      form.elements.steps.value = data.day.steps || "";
    }
  } catch (e) { /* server may be starting */ }
}
$("#activityForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const f = ev.target;
  await api("/api/activity", { method: "POST", body: JSON.stringify({
    date: today(),
    move_kcal: Number(f.elements.move_kcal.value || 0),
    exercise_min: Number(f.elements.exercise_min.value || 0),
    stand_hours: Number(f.elements.stand_hours.value || 0),
    steps: Number(f.elements.steps.value || 0)
  })});
  loadRings();
});

/* ---------- tools ---------- */
$("#plateForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const f = ev.target;
  try {
    const d = await api("/api/tools/plates", { method: "POST", body: JSON.stringify({ target_kg: Number(f.elements.target_kg.value), bar_kg: Number(f.elements.bar_kg.value) }) });
    $("#plateOut").textContent = d.plates_per_side.map((p) => p[1] + " x " + p[0] + " kg").join("\n") || "bar only";
  } catch (e) { $("#plateOut").textContent = e.message; }
});
$("#oneRmForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const f = ev.target;
  const d = await api("/api/tools/one-rep-max", { method: "POST", body: JSON.stringify({ weight_kg: Number(f.elements.weight_kg.value), reps: Number(f.elements.reps.value) }) });
  $("#oneRmOut").textContent = "Epley " + d.epley_1rm_kg.toFixed(1) + " kg\nBrzycki " + d.brzycki_1rm_kg.toFixed(1) + " kg";
});
$("#warmupForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const f = ev.target;
  const d = await api("/api/tools/warmup", { method: "POST", body: JSON.stringify({ weight_kg: Number(f.elements.weight_kg.value) }) });
  $("#warmupOut").textContent = d.warmups.map((w) => w[0] + "% - " + w[1] + " kg").join("\n");
});

/* ---------- exercises & builder ---------- */
const MUSCLES = ["chest","back","shoulders","biceps","triceps","forearms","abs","obliques","quads","hamstrings","glutes","calves","adductors","neck","full_body","cardio"];
const muscleSel = $("#muscleFilter");
MUSCLES.forEach((m) => {
  const opt = document.createElement("option");
  opt.value = m; opt.textContent = m.replace("_", " ");
  muscleSel.appendChild(opt);
});
async function loadExercises() {
  const q = $("#exerciseSearch").value.trim();
  const muscle = muscleSel.value;
  const params = new URLSearchParams();
  if (q) params.set("q", q);
  if (muscle) params.set("muscle", muscle);
  const data = await api("/api/exercises?" + params.toString());
  const list = $("#exerciseList");
  if (!data.exercises.length) { list.innerHTML = "<p class='muted'>No exercises match.</p>"; return; }
  list.innerHTML = data.exercises.slice(0, 60).map((ex, i) => {
    const mediaUrl = (ex.media && ex.media[0] && ex.media[0].url) || ex.media_ref || "";
    const thumb = mediaUrl ? "<img class='ex-thumb' src='" + esc(mediaUrl) + "' alt='' loading='lazy'>" : "";
    return "<div class='exercise-row'><div class='ex-main'>" + thumb + "<div><div class='ex-name'>" + esc(ex.name) + "</div><div class='ex-meta'>" +
      esc(ex.primary) + " - " + esc(equipLabel(ex)) + (ex.custom ? " - custom" : "") + "</div></div></div>" +
      "<button type='button' data-add='" + i + "'>Add</button></div>";
  }).join("");
  list._items = data.exercises;
}
$("#exerciseList").addEventListener("click", (ev) => {
  const btn = ev.target.closest("button[data-add]");
  if (!btn) return;
  const ex = $("#exerciseList")._items[Number(btn.dataset.add)];
  builder.push({ exercise_id: ex.id, name: ex.name, sets: [0,0,0].map(() => ({ weight_kg: "", reps: 10 })) });
  renderBuilder();
});
let searchDebounce = null;
$("#exerciseSearch").addEventListener("input", () => { clearTimeout(searchDebounce); searchDebounce = setTimeout(loadExercises, 200); });
muscleSel.addEventListener("change", loadExercises);

function renderBuilder() {
  const wrap = $("#builderList");
  if (!builder.length) { wrap.innerHTML = "<p class='muted'>Add exercises from the library above.</p>"; return; }
  wrap.innerHTML = builder.map((entry, ei) =>
    "<div class='builder-exercise'><header><b>" + esc(entry.name) + "</b><button type='button' class='icon-btn' data-remove-ex='" + ei + "' aria-label='Remove exercise'>x</button></header>" +
    entry.sets.map((s, si) =>
      "<div class='set-row'><span>Set " + (si + 1) + "</span>" +
      "<input data-ex='" + ei + "' data-set='" + si + "' data-field='weight_kg' type='number' step='0.5' min='0' placeholder='kg' value='" + esc(s.weight_kg) + "'>" +
      "<input data-ex='" + ei + "' data-set='" + si + "' data-field='reps' type='number' step='1' min='0' placeholder='reps' value='" + esc(s.reps) + "'>" +
      "<button type='button' class='icon-btn' data-remove-set='" + ei + ":" + si + "' aria-label='Remove set'>x</button></div>"
    ).join("") +
    "<button type='button' data-add-set='" + ei + "'>+ set</button></div>"
  ).join("");
}
$("#builderList").addEventListener("input", (ev) => {
  const input = ev.target.closest("input[data-ex]");
  if (!input) return;
  builder[Number(input.dataset.ex)].sets[Number(input.dataset.set)][input.dataset.field] = input.value;
});
$("#builderList").addEventListener("click", (ev) => {
  const removeEx = ev.target.closest("button[data-remove-ex]");
  if (removeEx) { builder.splice(Number(removeEx.dataset.removeEx), 1); renderBuilder(); return; }
  const removeSet = ev.target.closest("button[data-remove-set]");
  if (removeSet) { const parts = removeSet.dataset.removeSet.split(":"); builder[Number(parts[0])].sets.splice(Number(parts[1]), 1); renderBuilder(); return; }
  const addSet = ev.target.closest("button[data-add-set]");
  if (addSet) { builder[Number(addSet.dataset.addSet)].sets.push({ weight_kg: "", reps: 10 }); renderBuilder(); }
});
$("#finishSession").addEventListener("click", async () => {
  if (!builder.length) { $("#saveResult").textContent = "Add at least one exercise first."; return; }
  const title = $("#sessionTitle").value.trim() || "Workout";
  const wasEditing = editingId;
  const session = {
    id: wasEditing || ("web-" + Date.now()),
    title: title,
    date: today(),
    blocks: [{ name: "Main", mode: { mode: "sequential" }, exercises: builder.map((e) => ({
      exercise_id: e.exercise_id, name: e.name,
      sets: e.sets.map((s) => ({ weight_kg: s.weight_kg === "" || s.weight_kg == null ? null : Number(s.weight_kg), reps: s.reps === "" || s.reps == null ? null : Number(s.reps), rir: s.rir === "" || s.rir == null ? null : Number(s.rir), kind: "working", done: true }))
    })) }],
    completed: true, notes: ""
  };
  try {
    const data = wasEditing
      ? await api("/api/sessions/" + encodeURIComponent(wasEditing), { method: "PUT", body: JSON.stringify(session) })
      : await api("/api/sessions", { method: "POST", body: JSON.stringify(session) });
    editingId = null;
    let msg = wasEditing ? "Session updated." : "Session saved.";
    if (data.prs && data.prs.length) msg += " New PRs: " + data.prs.map((p) => p.exercise_name + " (" + p.kind + " " + Number(p.best).toFixed(1) + ")").join(", ");
    $("#saveResult").textContent = msg;
    builder = []; renderBuilder(); loadProgress();
  } catch (e) { $("#saveResult").textContent = e.message; }
});


/* ---------- guided sessions ---------- */
function builderSessionObject() {
  if (!builder.length) return null;
  return {
    id: "guided-" + Date.now(),
    title: $("#sessionTitle").value.trim() || "Workout",
    date: today(),
    blocks: [{ name: "Main", mode: { mode: "sequential" }, exercises: builder.map((e) => ({
      exercise_id: e.exercise_id, name: e.name,
      sets: e.sets.map((s) => ({
        weight_kg: s.weight_kg === "" || s.weight_kg == null ? null : Number(s.weight_kg),
        reps: s.reps === "" || s.reps == null ? null : Number(s.reps),
        rir: s.rir === "" || s.rir == null ? null : Number(s.rir),
        kind: "working", done: false
      }))
    })) }],
    completed: false, notes: ""
  };
}
function renderGuided() {
  if (!guided) return;
  $("#guidedCard").classList.remove("hidden");
  const done = guided.progress ? guided.progress.done : guided.index;
  const total = guided.progress ? guided.progress.total : (guided.order || []).length;
  $("#guidedProgress").textContent = "Set " + Math.min(done + 1, total) + " of " + total + (guided.finished ? " - finished" : "");
  const completeBtn = $("#guidedComplete"), skipBtn = $("#guidedSkip"), saveBtn = $("#guidedSave");
  if (guided.finished || !guided.current) {
    $("#guidedCurrent").innerHTML = "<p class='g-name'>Done</p><p class='muted'>Every set is complete. Save it to your history.</p>";
    completeBtn.classList.add("hidden"); skipBtn.classList.add("hidden"); saveBtn.classList.remove("hidden");
    return;
  }
  completeBtn.classList.remove("hidden"); skipBtn.classList.remove("hidden"); saveBtn.classList.add("hidden");
  const c = guided.current;
  const restLine = c.rest_sec ? ("Rest after this set: " + fmtTime(c.rest_sec)) : "No rest timer set for this exercise";
  $("#guidedCurrent").innerHTML =
    "<p class='g-name'>" + esc(c.name) + "</p>" +
    "<p class='muted'>Set " + c.set_number + " - " + restLine + "</p>" +
    "<div class='guided-inputs'>" +
    "<label>kg<input id='gWeight' type='number' step='0.5' min='0' value='" + (c.weight_kg == null ? "" : c.weight_kg) + "'></label>" +
    "<label>Reps<input id='gReps' type='number' step='1' min='0' value='" + (c.reps == null ? "" : c.reps) + "'></label>" +
    "<label>RIR<input id='gRir' type='number' step='0.5' min='0' max='10' value='" + (c.rir == null ? "" : c.rir) + "'></label>" +
    "</div>";
}
function showGuided(payload) {
  guided = payload;
  renderGuided();
  const card = $("#guidedCard");
  if (card) card.scrollIntoView({ block: "start" });
}
async function guidedAdvance(skip) {
  if (!guided || guided.finished) return;
  const num = (el) => { const v = el ? el.value : ""; return v === "" || v == null ? null : Number(v); };
  const repsEl = $("#gReps");
  try {
    guided = await api("/api/guided/complete", { method: "POST", body: JSON.stringify({
      session: guided.session, index: guided.index,
      weight_kg: num($("#gWeight")), reps: repsEl && repsEl.value !== "" ? Math.round(Number(repsEl.value)) : null,
      rir: num($("#gRir")), skip: !!skip
    })});
    renderGuided();
  } catch (e) { $("#guidedResult").textContent = e.message; }
}
$("#startGuidedBuilder").addEventListener("click", async () => {
  const session = builderSessionObject();
  if (!session) { $("#saveResult").textContent = "Add at least one exercise first."; return; }
  try { showGuided(await api("/api/guided/start", { method: "POST", body: JSON.stringify(session) })); }
  catch (e) { $("#saveResult").textContent = e.message; }
});
$("#guidedComplete").addEventListener("click", () => guidedAdvance(false));
$("#guidedSkip").addEventListener("click", () => guidedAdvance(true));
$("#guidedSave").addEventListener("click", async () => {
  if (!guided) return;
  try {
    const data = await api("/api/sessions", { method: "POST", body: JSON.stringify(guided.session) });
    let msg = "Guided session saved.";
    if (data.prs && data.prs.length) msg += " New PRs: " + data.prs.map((pr) => pr.exercise_name + " (" + pr.kind + " " + Number(pr.best).toFixed(1) + ")").join(", ");
    $("#guidedResult").textContent = msg;
    guided = null; $("#guidedCard").classList.add("hidden");
    loadProgress();
  } catch (e) { $("#guidedResult").textContent = e.message; }
});

/* ---------- starter routines ---------- */
async function loadRoutines() {
  const wrap = $("#routineList");
  if (!wrap) return;
  try {
    const data = await api("/api/routines");
    wrap.innerHTML = (data.routines || []).map((r) =>
      "<div class='plan-session'><h3>" + esc(r.name) + "</h3><p class='muted'>" + esc(r.description) + " Progression: " + esc(r.progression) + ".</p>" +
      r.days.map((d, di) =>
        "<div class='routine-day-row'><span><b>" + esc(d.title) + "</b> <span class='muted'>" + d.exercises.length + " exercises</span></span>" +
        "<span><button type='button' data-routine-load='" + esc(r.id) + ":" + di + "'>Load</button> " +
        "<button type='button' data-routine-guided='" + esc(r.id) + ":" + di + "'>Guided</button></span></div>"
      ).join("") + "</div>"
    ).join("") || "<p class='muted'>No routines available.</p>";
  } catch (e) { wrap.innerHTML = "<p class='muted'>Routines unavailable.</p>"; }
}
$("#routineList").addEventListener("click", async (ev) => {
  const loadBtn = ev.target.closest("button[data-routine-load]");
  const guidedBtn = ev.target.closest("button[data-routine-guided]");
  const target = loadBtn || guidedBtn;
  if (!target) return;
  const parts = (loadBtn ? loadBtn.dataset.routineLoad : guidedBtn.dataset.routineGuided).split(":");
  const routineId = parts[0], dayIndex = Number(parts[1]);
  try {
    if (guidedBtn) {
      showTab("workout");
      showGuided(await api("/api/guided/routine", { method: "POST", body: JSON.stringify({ routine_id: routineId, day_index: dayIndex, date: today() }) }));
      return;
    }
    const routine = await api("/api/routines/" + encodeURIComponent(routineId));
    const day = routine.days[dayIndex];
    builder = (day.exercises || []).map((e) => ({
      exercise_id: e.exercise_id, name: e.name,
      sets: (e.sets || []).map((s) => ({ weight_kg: s.weight_kg == null ? "" : s.weight_kg, reps: s.reps == null ? "" : s.reps, rir: s.rir == null ? "" : s.rir }))
    }));
    $("#sessionTitle").value = day.title;
    editingId = null;
    renderBuilder();
    showTab("workout");
    $("#saveResult").textContent = "Loaded " + routine.name + " - " + day.title + " into the builder.";
  } catch (e) { /* keep current tab state */ }
});

/* ---------- rest timer ---------- */
function paintRest() { $("#restDisplay").textContent = fmtTime(restRemaining); }
function stopRest() { if (restTimer) { clearInterval(restTimer); restTimer = null; } }
function beep() {
  if (navigator.vibrate) navigator.vibrate([200, 100, 200]);
  try {
    const ctx = new (window.AudioContext || window.webkitAudioContext)();
    const osc = ctx.createOscillator();
    osc.frequency.value = 880;
    osc.connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.25);
  } catch (e) { /* audio optional */ }
}
$("#restStart").addEventListener("click", () => {
  if (restTimer) { stopRest(); return; }
  if (restRemaining <= 0) restRemaining = Number($("#restSeconds").value);
  $("#restStart").textContent = "Pause";
  restTimer = setInterval(() => {
    restRemaining -= 1;
    if (restRemaining <= 0) { restRemaining = 0; stopRest(); $("#restStart").textContent = "Start"; beep(); }
    paintRest();
  }, 1000);
});
$("#restPlus").addEventListener("click", () => { restRemaining += 30; paintRest(); });
$("#restSkip").addEventListener("click", () => { stopRest(); restRemaining = 0; $("#restStart").textContent = "Start"; paintRest(); });
$("#restSeconds").addEventListener("change", (ev) => { if (!restTimer) { restRemaining = Number(ev.target.value); paintRest(); } });
paintRest();

/* ---------- plan ---------- */
$("#planForm").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const f = ev.target;
  const equipment = $$('input[name="equipment"]:checked').map((c) => c.value);
  const data = await api("/api/plan/generate", { method: "POST", body: JSON.stringify({
    goal: f.elements.goal.value,
    days_per_week: Number(f.elements.days_per_week.value),
    session_minutes: Number(f.elements.session_minutes.value),
    experience: f.elements.experience.value,
    equipment: equipment
  })});
  const weekly = Object.entries(data.weekly_sets_per_muscle || {}).map((kv) => kv[0].replace("_", " ") + ": " + kv[1] + " sets").join(" - ");
  $("#planOut").innerHTML =
    "<h3>" + esc(data.split_name) + "</h3><p class='muted'>Weekly volume: " + esc(weekly) + "</p>" +
    data.sessions.map((s) =>
      "<div class='plan-session'><h3>" + esc(s.title) + (s.weekday ? " <span class='muted small'>weekday " + s.weekday + "</span>" : "") + "</h3><ul>" +
      s.blocks.flatMap((b) => b.exercises).map((e) => "<li>" + esc(e.name) + " - " + e.sets.length + " sets</li>").join("") +
      "</ul></div>"
    ).join("") +
    "<p class='muted'>Deload every " + data.deload_every_weeks + " weeks. " + esc(data.progression_rule) + "</p>";
});

/* ---------- progress ---------- */
async function loadProgress() {
  try {
    const data = await api("/api/progress");
    const names = { move_kcal: "Move kcal", exercise_min: "Exercise minutes", steps: "Steps", stand_hours: "Stand hours" };
    $("#trendList").innerHTML = (data.trends || []).map((t) => {
      const pct = Math.round(t.pct_change);
      const cls = pct >= 0 ? "up" : "down";
      const arrow = pct >= 0 ? "up" : "down";
      return "<div class='trend-row'><span>" + esc(names[t.metric] || t.metric) + "</span><span class='muted'>" + Math.round(t.prior_avg) + " to " + Math.round(t.recent_avg) + "</span><span class='" + cls + "'>" + (pct >= 0 ? "+" : "") + pct + "% " + arrow + "</span></div>";
    }).join("") || "<p class='muted'>Log activity for a few days and trends will appear here.</p>";
    if (data.awards && data.awards.length) {
      $("#awardList").innerHTML = data.awards.map((a) => "<div class='award'><b>" + esc(a.title) + "</b><span>" + esc(a.detail) + "</span></div>").join("");
    }
    // year heatmap
    const heat = $("#heatmap");
    if (heat && data.heatmap) {
      heat.innerHTML = data.heatmap.map((c) =>
        "<span class='heat-cell heat-" + c.level + "' title='" + esc(c.date) + ": " + Math.round(c.move_kcal) + " kcal, " + c.workouts + " workouts'></span>"
      ).join("");
    }
    // three-mode muscle map
    const mm = $("#muscleMap");
    if (mm && data.muscle_map) {
      const mode = (label, entries) =>
        "<div class='muscle-mode'><h3>" + label + "</h3>" +
        (entries.length ? entries.map((e) => "<span class='muscle-chip' title='" + e.hard_sets_7d + " sets/7d, " + e.hard_sets_30d + " sets/30d'>" + esc(String(e.muscle).replace(/_/g, " ")) + " " + e.hard_sets_7d + "</span>").join("") : "<p class='muted small'>None</p>") +
        "</div>";
      mm.innerHTML = mode("Trained (volume)", data.muscle_map.volume || []) +
        mode("Recovering", data.muscle_map.recovering || []) +
        mode("Untrained", data.muscle_map.untrained || []);
    }
    // structural balance
    const sb = $("#structuralList");
    if (sb && data.structural_balance) {
      sb.innerHTML = data.structural_balance.map((r) =>
        "<div class='balance-row'><span><b>" + esc(r.pair) + "</b> <span class='muted'>" + esc(r.left_best_1rm_kg.toFixed(0)) + " vs " + esc(r.right_best_1rm_kg.toFixed(0)) + " kg est. 1RM</span></span>" +
        "<span class='" + (r.balanced ? "up" : "down") + "'>" + (r.balanced ? "Balanced" : "Imbalanced") + "</span></div>"
      ).join("");
    }
    try { renderBodyWeight(await api("/api/body-weight")); } catch (e) { /* optional */ }
    try {
      const curvesData = await api("/api/progress/one-rm");
      const curvesEl = $("#oneRmCurves");
      const entries = Object.entries(curvesData.curves || {});
      if (curvesEl) {
        curvesEl.innerHTML = entries.length ? entries.map(([id, pts]) =>
          "<div class='curve-row'><span><b>" + esc(id) + "</b></span><span class='muted'>" +
          pts.map((pt) => esc(pt.date) + ": " + pt.epley_kg.toFixed(1) + "kg").join(" - ") + "</span></div>"
        ).join("") : "<p class='muted'>Log weighted sets and curves will appear here.</p>";
      }
    } catch (e) { /* optional */ }
    const sdata = await api("/api/sessions?limit=10");
    $("#sessionList").innerHTML = (sdata.sessions || []).map((s) =>
      "<div class='session-row'><span><b>" + esc(s.title) + "</b> <span class='muted'>" + esc(s.date) + "</span></span>" +
      "<span class='session-actions'><input type='date' value='" + esc(s.date) + "' aria-label='Session date'>" +
      "<button type='button' data-move-session='" + esc(s.id) + "'>Move</button>" +
      "<button type='button' data-edit-session='" + esc(s.id) + "'>Edit</button>" +
      "<button type='button' data-delete-session='" + esc(s.id) + "'>Delete</button></span></div>"
    ).join("") || "<p class='muted'>No sessions yet.</p>";
  } catch (e) { /* offline */ }
}


/* ---------- body weight ---------- */
function renderBodyWeight(data) {
  const out = $("#bodyWeightOut");
  if (!out || !data) return;
  const entries = data.entries || [];
  if (!entries.length) { out.innerHTML = "<p class='muted'>No weigh-ins yet.</p>"; return; }
  const st = data.stats || {};
  let html = "";
  if (st.latest_kg != null) {
    html += "<p><b>" + st.latest_kg.toFixed(1) + " kg</b> <span class='muted'>on " + esc(st.latest_date || "") +
      (st.change_kg != null ? " - " + (st.change_kg > 0 ? "+" : "") + st.change_kg.toFixed(1) + " kg total" : "") +
      (st.avg_weekly_change_kg != null ? ", " + (st.avg_weekly_change_kg > 0 ? "+" : "") + st.avg_weekly_change_kg.toFixed(2) + " kg/week" : "") +
      "</span></p>";
  }
  html += (data.chart || []).map((pt) =>
    "<div class='bw-row'><span class='muted'>" + esc(pt.date) + "</span><span><b>" + pt.weight_kg.toFixed(1) + " kg</b>" +
    (pt.goal_kg != null ? " <span class='muted'>goal " + pt.goal_kg.toFixed(1) + " kg</span>" : "") + "</span></div>"
  ).join("");
  out.innerHTML = html;
}
const bwForm = $("#bodyWeightForm");
if (bwForm) {
  bwForm.elements.date.value = today();
  bwForm.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    try {
      await api("/api/body-weight", { method: "POST", body: JSON.stringify({
        date: f.elements.date.value, weight_kg: Number(f.elements.weight_kg.value), note: f.elements.note.value || ""
      })});
      const params = new URLSearchParams();
      if (f.elements.target_kg.value) {
        params.set("target_kg", f.elements.target_kg.value);
        params.set("weekly_rate_kg", f.elements.weekly_rate_kg.value || "0.5");
      }
      renderBodyWeight(await api("/api/body-weight?" + params.toString()));
    } catch (e) { $("#bodyWeightOut").innerHTML = "<p class='muted'>" + esc(e.message) + "</p>"; }
  });
}

/* ---------- session edit / move / delete ---------- */
$("#sessionList").addEventListener("click", async (ev) => {
  const moveBtn = ev.target.closest("button[data-move-session]");
  const editBtn = ev.target.closest("button[data-edit-session]");
  const delBtn = ev.target.closest("button[data-delete-session]");
  try {
    if (moveBtn) {
      const row = moveBtn.closest(".session-row");
      const dateInput = row ? row.querySelector("input[type=date]") : null;
      if (!dateInput || !dateInput.value) return;
      await api("/api/sessions/" + encodeURIComponent(moveBtn.dataset.moveSession), { method: "PATCH", body: JSON.stringify({ date: dateInput.value }) });
      loadProgress();
    } else if (editBtn) {
      const id = editBtn.dataset.editSession;
      const s = await api("/api/sessions/" + encodeURIComponent(id));
      builder = (s.blocks || []).flatMap((b) => (b.exercises || []).map((e) => ({
        exercise_id: e.exercise_id, name: e.name,
        sets: (e.sets || []).map((x) => ({ weight_kg: x.weight_kg == null ? "" : x.weight_kg, reps: x.reps == null ? "" : x.reps, rir: x.rir == null ? "" : x.rir }))
      })));
      $("#sessionTitle").value = s.title || "";
      editingId = id;
      renderBuilder();
      showTab("workout");
      $("#saveResult").textContent = "Editing saved session - Finish and save session will update it.";
    } else if (delBtn) {
      const id = delBtn.dataset.deleteSession;
      await api("/api/sessions/" + encodeURIComponent(id), { method: "DELETE" });
      if (editingId === id) editingId = null;
      loadProgress();
    }
  } catch (e) { /* keep list as-is on failure */ }
});


/* ---------- health engine (v0.4) ---------- */
function localIso(v) {
  if (!v) return "";
  const d = new Date(v);
  if (isNaN(d)) return v;
  const pad = (n) => String(n).padStart(2, "0");
  const off = -d.getTimezoneOffset();
  const sign = off >= 0 ? "+" : "-";
  const ao = Math.abs(off);
  return d.getFullYear() + "-" + pad(d.getMonth() + 1) + "-" + pad(d.getDate()) + "T" +
    pad(d.getHours()) + ":" + pad(d.getMinutes()) + ":" + pad(d.getSeconds()) +
    sign + pad(Math.floor(ao / 60)) + ":" + pad(ao % 60);
}
function nowLocalInput() {
  const d = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  return d.getFullYear() + "-" + pad(d.getMonth() + 1) + "-" + pad(d.getDate()) + "T" + pad(d.getHours()) + ":" + pad(d.getMinutes());
}
function healthFmt(v, unit, dec) {
  if (v == null) return "—";
  return Number(v).toFixed(dec == null ? 1 : dec) + (unit ? " " + unit : "");
}
async function loadHealth() {
  const todayEl = $("#healthToday");
  try {
    const s = await api("/api/health/summary?date=" + today());
    const d = s.derived || {};
    const latest = {};
    (s.latest || []).forEach((x) => { latest[x.kind] = x; });
    const lv = (k) => { const x = latest[k]; return x ? x.latest_value : null; };
    const bpX = latest["blood_pressure_mmhg"];
    const bp = bpX && bpX.latest_value != null ? Math.round(bpX.latest_value) + "/" + Math.round(bpX.latest_value2 || 0) + " mmHg" : "—";
    const sleep = s.last_sleep ? (Math.round(s.last_sleep.asleep_minutes) / 60).toFixed(1) + " h (deep " + Math.round(s.last_sleep.deep_minutes) + "m, REM " + Math.round(s.last_sleep.rem_minutes) + "m)" : "—";
    const rows = [
      ["Steps", healthFmt(d.steps, "", 0)],
      ["Distance", healthFmt(d.distance_m, "m", 0)],
      ["Active energy", healthFmt(d.active_energy_kcal, "kcal", 0)],
      ["Exercise", healthFmt(d.exercise_min, "min", 0)],
      ["Mindful", healthFmt(d.mindful_min, "min", 0)],
      ["Heart rate avg today", healthFmt(d.heart_rate_avg_bpm, "bpm", 0)],
      ["Resting heart rate", healthFmt(lv("resting_heart_rate_bpm"), "bpm", 0)],
      ["HRV SDNN", healthFmt(latest["hrv_sdnn_ms"] ? latest["hrv_sdnn_ms"].avg : null, "ms", 0)],
      ["Blood oxygen", healthFmt(lv("spo2_percent"), "%", 0)],
      ["Blood pressure", bp],
      ["Blood glucose", healthFmt(lv("blood_glucose_mmol_l"), "mmol/L", 1)],
      ["Body temperature", healthFmt(lv("body_temperature_c"), "°C", 1)],
      ["Weight", healthFmt(lv("body_mass_kg"), "kg", 1)],
      ["Last sleep", sleep]
    ];
    if (todayEl) todayEl.innerHTML = rows.map((r) => "<div class='health-row'><span>" + esc(r[0]) + "</span><b>" + esc(r[1]) + "</b></div>").join("");
    const flags = s.flags || [];
    if (flags.length && todayEl) {
      todayEl.innerHTML += "<p class='muted small' style='margin-top:10px'>" + flags.slice(-3).map((f) => esc(f.note || f.label)).join(" · ") + "</p>";
    }
    const rec = await api("/api/health/samples?limit=15");
    const recEl = $("#healthRecent");
    if (recEl) {
      const list = (rec.samples || []).slice().reverse();
      recEl.innerHTML = list.length ? list.map((x) =>
        "<div class='health-row'><span>" + esc(String(x.kind || "").replace(/_/g, " ")) + " <span class='muted'>" + esc(String(x.start_at || "").slice(0, 16).replace("T", " ")) + "</span></span><b>" +
        esc(Number(x.value).toFixed(1)) + (x.value2 != null ? "/" + esc(Number(x.value2).toFixed(1)) : "") + "</b></div>"
      ).join("") : "<p class='muted'>No readings yet. Log one above.</p>";
    }
    const sf = $("#healthSampleForm");
    if (sf && !sf.elements.when.value) sf.elements.when.value = nowLocalInput();
    try {
      const ch = (await api("/api/health/characteristics")).characteristics;
      const cf = $("#healthCharsForm");
      if (ch && cf) {
        if (ch.date_of_birth) cf.elements.date_of_birth.value = ch.date_of_birth;
        if (ch.biological_sex) cf.elements.biological_sex.value = ch.biological_sex;
        if (ch.blood_type) cf.elements.blood_type.value = ch.blood_type;
        if (ch.wheelchair_use != null) cf.elements.wheelchair_use.checked = !!ch.wheelchair_use;
      }
    } catch (e) { /* profile is optional */ }
    try { await loadHealthInsights(); } catch (e) { /* insights optional */ }
    try { await loadAssessmentList(); } catch (e) { /* optional */ }
    try { await loadMedLists(); } catch (e) { /* optional */ }
    try { await loadLabList(); } catch (e) { /* optional */ }
    try { await loadGoalList(); } catch (e) { /* optional */ }
    try { await loadXenStatus(); } catch (e) { /* optional */ }
  } catch (e) {
    if (todayEl) todayEl.innerHTML = "<p class='muted'>" + esc(e.message) + "</p>";
  }
}

function fmtOpt(v, dec) { return v == null ? "not enough data" : Number(v).toFixed(dec == null ? 0 : dec); }
async function loadHealthInsights() {
  const el = $("#healthInsights");
  if (!el) return;
  const r = await api("/api/health/insights?date=" + today());
  const rows = [];
  if (r.sleep_score_latest) rows.push(["Sleep score (last night)", fmtOpt(r.sleep_score_latest.score) + "/100 · " + r.sleep_score_latest.label]);
  if (r.sleep_consistency) rows.push(["Sleep debt (7 logged nights)", fmtOpt(r.sleep_consistency.sleep_debt_7d_min) + " min vs 8h target"]);
  if (r.readiness) rows.push(["Readiness", r.readiness.score == null ? "not enough data" : fmtOpt(r.readiness.score) + "/100 · " + r.readiness.label + (r.readiness.biggest_drag ? " (biggest drag: " + r.readiness.biggest_drag + ")" : "")]);
  if (r.training_load) rows.push(["Training load", r.training_load.status + (r.training_load.ratio != null ? " · ratio " + Number(r.training_load.ratio).toFixed(2) : "")]);
  if (r.bp_protocol) rows.push(["Blood pressure 7-day protocol", r.bp_protocol.protocol_7d_avg_systolic != null ? Math.round(r.bp_protocol.protocol_7d_avg_systolic) + "/" + Math.round(r.bp_protocol.protocol_7d_avg_diastolic) + " mmHg (" + r.bp_protocol.days_with_readings + " days logged)" : r.bp_protocol.days_with_readings + " days logged"]);
  if (r.glucose) rows.push(["Glucose time-in-range", r.glucose.in_range_percent == null ? "not enough readings" : fmtOpt(r.glucose.in_range_percent) + "% in 3.9-10.0 (" + r.glucose.readings + " readings)"]);
  if (r.coverage) rows.push(["Data coverage (30d)", fmtOpt(r.coverage.overall_percent) + "% · sleep " + fmtOpt(r.coverage.sleep_percent) + "% · HRV " + fmtOpt(r.coverage.hrv_percent) + "%"]);
  let html = rows.map((x) => "<div class='health-row'><span>" + esc(x[0]) + "</span><b>" + esc(x[1]) + "</b></div>").join("");
  const bullets = r.insights || [];
  if (bullets.length) {
    html += "<p class='muted small' style='margin-top:10px'>Insights</p>" + bullets.map((b) => "<div class='health-row'><span>" + esc(b.severity) + "</span><b style='font-weight:400;text-align:right;max-width:70%'>" + esc(b.text) + "</b></div>").join("");
  }
  const cats = (r.longevity && r.longevity.categories) || [];
  if (cats.length) {
    html += "<p class='muted small' style='margin-top:10px'>Longevity categories (own transparent roll-up)</p>" + cats.map((c) => "<div class='health-row'><span>" + esc(c.name) + "</span><b>" + esc(c.score == null ? "not enough data" : fmtOpt(c.score) + "/100 · " + c.status) + "</b></div>").join("");
    if (r.longevity.health_age_gap != null) html += "<p class='muted small'>Health-age gap experiment: " + esc(String(r.longevity.health_age_gap)) + " y (" + esc(r.longevity.gap_label) + ")</p>";
  }
  el.innerHTML = html || "<p class='muted'>Log some readings and insights will appear here.</p>";
}
async function loadXenStatus() {
  const el = $("#xenStatus"); if (!el) return;
  const r = await api("/api/xen/capabilities");
  const caps = r.capabilities || [];
  const live = caps.filter((c) => c.available).map((c) => c.name);
  let html = "<div class='health-row'><span>Platform</span><b>" + esc(r.platform || "?") + " · " + esc(r.device_model || "unknown") + "</b></div>";
  html += "<div class='health-row'><span>Live sensor capture (HAL)</span><b>" + (r.live_capture_available ? esc(live.join(", ") || "on") : "unavailable on this device") + "</b></div>";
  html += "<p class='muted small' style='margin-top:8px'>" + esc(r.note || "") + "</p>";
  html += "<p class='muted small'>Agent MCP: POST /mcp — tools/list shows " + caps.length + " sensor capabilities plus the full read/write tool catalogue for catalogue, sessions, health, insights, export/import.</p>";
  el.innerHTML = html;
}
async function loadAssessmentList() {
  const el = $("#assessmentList"); if (!el) return;
  const r = await api("/api/health/assessments");
  const items = r.assessments || [];
  el.innerHTML = items.length ? items.slice().reverse().slice(0, 5).map((a) => "<div class='health-row'><span>" + esc(a.kind.toUpperCase()) + " <span class='muted'>" + esc(String(a.taken_at || "").slice(0, 10)) + "</span></span><b>" + esc(a.total) + " · " + esc(a.band) + "</b></div>").join("") : "<p class='muted'>No screenings yet.</p>";
}
async function loadMedLists() {
  const listEl = $("#medList");
  const r = await api("/api/health/medications");
  const meds = r.medications || [];
  if (listEl) listEl.innerHTML = meds.length ? meds.map((m) => "<div class='health-row'><span>" + esc(m.name) + (m.dose_text ? " <span class='muted'>" + esc(m.dose_text) + "</span>" : "") + "</span><b>" + esc((m.schedule || []).join(", ")) + "</b></div>").join("") : "<p class='muted'>No medications yet.</p>";
  const sel = $("#doseMedication");
  if (sel) sel.innerHTML = meds.map((m) => "<option value='" + esc(m.id) + "'>" + esc(m.name) + "</option>").join("");
  const adEl = $("#adherenceList");
  if (adEl) {
    try {
      const a = await api("/api/health/medications/adherence?days=30");
      const items = a.adherence || [];
      adEl.innerHTML = items.length ? "<p class='muted small' style='margin-top:10px'>Adherence (30d)</p>" + items.map((x) => "<div class='health-row'><span>" + esc(x.medication) + "</span><b>" + esc(x.taken_doses) + "/" + esc(x.expected_doses) + (x.percent == null ? "" : " · " + fmtOpt(x.percent) + "%") + "</b></div>").join("") : "";
    } catch (e) { adEl.innerHTML = ""; }
  }
}
async function loadLabList() {
  const el = $("#labList"); if (!el) return;
  const r = await api("/api/health/labs");
  const items = r.labs || [];
  el.innerHTML = items.length ? items.slice().reverse().slice(0, 8).map((l) => "<div class='health-row'><span>" + esc(l.name) + " <span class='muted'>" + esc(String(l.taken_at || "").slice(0, 10)) + "</span></span><b>" + esc(l.value) + " " + esc(l.unit || "") + "</b></div>").join("") + (items.some((l) => l.note) ? "<p class='muted small'>" + items.filter((l) => l.note).map((l) => esc(l.note)).join(" · ") + "</p>" : "") : "<p class='muted'>No labs yet.</p>";
}
async function loadGoalList() {
  const el = $("#goalList"); if (!el) return;
  const r = await api("/api/health/goals");
  const items = r.goals || [];
  el.innerHTML = items.length ? items.map((g) => "<div class='health-row'><span>" + esc(String(g.kind).replace(/_/g, " ")) + "</span><b>" + esc(g.direction.replace(/_/g, " ")) + " " + esc(g.target) + "</b></div>").join("") : "<p class='muted'>No goals yet.</p>";
}
const healthSampleForm0 = $("#healthSampleForm");
if (healthSampleForm0) {
  healthSampleForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthSampleResult");
    try {
      const sample = {
        kind: f.elements.kind.value,
        start_at: localIso(f.elements.when.value),
        value: Number(f.elements.value.value),
        unit: "",
        source: f.elements.source.value,
        note: ""
      };
      if (f.elements.value2.value !== "") sample.value2 = Number(f.elements.value2.value);
      const res = await api("/api/health/samples", { method: "POST", body: JSON.stringify({ samples: [sample] }) });
      if (res.rejected && res.rejected.length) {
        if (out) out.textContent = "Not saved: " + res.rejected[0].error;
      } else {
        if (out) out.textContent = "Saved.";
        loadHealth();
      }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthSleepForm0 = $("#healthSleepForm");
if (healthSleepForm0) {
  healthSleepForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthSleepResult");
    try {
      const startAt = localIso(f.elements.start_at.value);
      const endAt = localIso(f.elements.end_at.value);
      const deep = f.elements.deep_min.value === "" ? 0 : Number(f.elements.deep_min.value);
      const rem = f.elements.rem_min.value === "" ? 0 : Number(f.elements.rem_min.value);
      const startMs = new Date(f.elements.start_at.value).getTime();
      const endMs = new Date(f.elements.end_at.value).getTime();
      const totalMin = Math.round((endMs - startMs) / 60000);
      if (!totalMin || totalMin <= 0) throw new Error("Wake must be after asleep-from.");
      if (deep + rem > totalMin) throw new Error("Deep + REM minutes exceed the time asleep.");
      const at = (minFromStart) => { const d = new Date(startMs + minFromStart * 60000); const pad = (n) => String(n).padStart(2, "0"); const off = -d.getTimezoneOffset(); const sign = off >= 0 ? "+" : "-"; const ao = Math.abs(off); return d.getFullYear() + "-" + pad(d.getMonth() + 1) + "-" + pad(d.getDate()) + "T" + pad(d.getHours()) + ":" + pad(d.getMinutes()) + ":" + pad(d.getSeconds()) + sign + pad(Math.floor(ao / 60)) + ":" + pad(ao % 60); };
      const stages = [];
      const coreMin = totalMin - deep - rem;
      if (coreMin > 0) stages.push({ stage: "core", start_at: at(0), end_at: at(coreMin) });
      if (deep > 0) stages.push({ stage: "deep", start_at: at(coreMin), end_at: at(coreMin + deep) });
      if (rem > 0) stages.push({ stage: "rem", start_at: at(coreMin + deep), end_at: at(totalMin) });
      if (!stages.length) stages.push({ stage: "unspecified", start_at: startAt, end_at: endAt });
      const res = await api("/api/health/sleep", { method: "POST", body: JSON.stringify({ sessions: [{ start_at: startAt, end_at: endAt, stages: stages, source: "manual", is_nap: !!f.elements.is_nap.checked }] }) });
      if (res.rejected && res.rejected.length) {
        if (out) out.textContent = "Not saved: " + res.rejected[0].error;
      } else {
        if (out) out.textContent = "Saved.";
        loadHealth();
      }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthWorkoutForm0 = $("#healthWorkoutForm");
if (healthWorkoutForm0) {
  healthWorkoutForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthWorkoutResult");
    try {
      const w = {
        activity_type: f.elements.activity_type.value,
        start_at: localIso(f.elements.start_at.value),
        end_at: localIso(f.elements.end_at.value),
        source: "manual"
      };
      if (f.elements.energy_kcal.value !== "") w.energy_kcal = Number(f.elements.energy_kcal.value);
      if (f.elements.distance_m.value !== "") w.distance_m = Number(f.elements.distance_m.value);
      if (f.elements.avg_heart_rate_bpm.value !== "") w.avg_heart_rate_bpm = Number(f.elements.avg_heart_rate_bpm.value);
      const res = await api("/api/health/workouts", { method: "POST", body: JSON.stringify({ workouts: [w] }) });
      if (res.rejected && res.rejected.length) {
        if (out) out.textContent = "Not saved: " + res.rejected[0].error;
      } else {
        if (out) out.textContent = "Saved.";
        loadHealth();
      }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthCharsForm0 = $("#healthCharsForm");
if (healthCharsForm0) {
  healthCharsForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthCharsResult");
    try {
      const c = { wheelchair_use: !!f.elements.wheelchair_use.checked };
      if (f.elements.date_of_birth.value) c.date_of_birth = f.elements.date_of_birth.value;
      if (f.elements.biological_sex.value) c.biological_sex = f.elements.biological_sex.value;
      if (f.elements.blood_type.value) c.blood_type = f.elements.blood_type.value;
      await api("/api/health/characteristics", { method: "PUT", body: JSON.stringify(c) });
      if (out) out.textContent = "Saved.";
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const appleXmlImport0 = $("#appleXmlImport");
if (appleXmlImport0) {
  appleXmlImport0.addEventListener("click", async () => {
    const out = $("#appleXmlResult");
    try {
      let xml = "";
      const fileEl = $("#appleXmlFile");
      if (fileEl && fileEl.files && fileEl.files.length) {
        xml = await fileEl.files[0].text();
      } else {
        const ta = $("#appleXmlText");
        xml = ta ? ta.value : "";
      }
      if (!xml.trim()) throw new Error("Choose export.xml or paste XML first.");
      if (out) out.textContent = "Importing...";
      const res = await api("/api/health/import/apple-xml", { method: "POST", body: JSON.stringify({ xml: xml }) });
      if (out) out.textContent = "Imported " + res.samples_inserted + " samples, " + res.sleep_sessions_inserted + " sleep sessions, " + res.workouts_inserted + " workouts (" + res.samples_skipped_duplicates + " duplicates skipped).";
      loadHealth();
      loadRings();
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthExportBtn0 = $("#healthExportBtn");
if (healthExportBtn0) {
  healthExportBtn0.addEventListener("click", async () => {
    try {
      const res = await fetch("/api/health/export", { headers: { Authorization: "Bearer " + getToken() } });
      const data = await res.json();
      if (!res.ok) throw new Error(data.error || "Export failed");
      const blob = new Blob([JSON.stringify(data, null, 2)], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "fitness-health.json";
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
    } catch (e) { /* surfaced via summary errors elsewhere */ }
  });
}

/* ---------- health v0.8 forms ---------- */
function renderAssessmentAnswers() {
  const box = $("#assessmentAnswers");
  const kindEl = $("#assessmentKind");
  if (!box || !kindEl) return;
  const n = kindEl.value === "phq9" ? 9 : 7;
  let html = "";
  for (let i = 0; i < n; i++) {
    html += "<label>Item " + (i + 1) + "<input name='a" + i + "' type='number' min='0' max='3' step='1' required></label>";
  }
  box.innerHTML = html;
}
const assessmentKindEl0 = $("#assessmentKind");
if (assessmentKindEl0) assessmentKindEl0.addEventListener("change", renderAssessmentAnswers);
renderAssessmentAnswers();
const healthAssessmentForm0 = $("#healthAssessmentForm");
if (healthAssessmentForm0) {
  healthAssessmentForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthAssessmentResult");
    try {
      const need = f.elements.kind.value === "phq9" ? 9 : 7;
      const answers = [];
      for (let i = 0; i < need; i++) answers.push(Number(f.elements["a" + i].value));
      const res = await api("/api/health/assessments", { method: "POST", body: JSON.stringify({ assessments: [{ kind: f.elements.kind.value, taken_at: localIso(f.elements.taken_at.value), answers: answers, source: "manual" }] }) });
      if (res.rejected && res.rejected.length) { if (out) out.textContent = "Not saved: " + res.rejected[0].error; }
      else { if (out) out.textContent = "Saved — screening score only, not a diagnosis."; loadAssessmentList(); loadHealthInsights(); }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthMedicationForm0 = $("#healthMedicationForm");
if (healthMedicationForm0) {
  healthMedicationForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthMedicationResult");
    try {
      const schedule = f.elements.schedule.value.split(",").map((x) => x.trim()).filter(Boolean);
      const res = await api("/api/health/medications", { method: "POST", body: JSON.stringify({ medications: [{ name: f.elements.name.value, dose_text: f.elements.dose_text.value, schedule: schedule, source: "manual" }] }) });
      if (res.rejected && res.rejected.length) { if (out) out.textContent = "Not saved: " + res.rejected[0].error; }
      else { if (out) out.textContent = "Saved."; loadMedLists(); }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthDoseForm0 = $("#healthDoseForm");
if (healthDoseForm0) {
  healthDoseForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthDoseResult");
    try {
      const medId = f.elements.medication_id.value;
      const res = await api("/api/health/medication-doses", { method: "POST", body: JSON.stringify({ medication_doses: [{ medication_id: medId, taken_at: localIso(f.elements.taken_at.value), taken: !!f.elements.taken.checked, source: "manual" }] }) });
      if (res.rejected && res.rejected.length) { if (out) out.textContent = "Not saved: " + res.rejected[0].error; }
      else { if (out) out.textContent = "Saved."; loadMedLists(); }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthLabForm0 = $("#healthLabForm");
if (healthLabForm0) {
  healthLabForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthLabResult");
    try {
      const lab = { name: f.elements.name.value, value: Number(f.elements.value.value), unit: f.elements.unit.value, taken_at: localIso(f.elements.taken_at.value), source: "manual" };
      if (f.elements.reference_min.value !== "") lab.reference_min = Number(f.elements.reference_min.value);
      if (f.elements.reference_max.value !== "") lab.reference_max = Number(f.elements.reference_max.value);
      const res = await api("/api/health/labs", { method: "POST", body: JSON.stringify({ labs: [lab] }) });
      if (res.rejected && res.rejected.length) { if (out) out.textContent = "Not saved: " + res.rejected[0].error; }
      else { if (out) out.textContent = "Saved."; loadLabList(); }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const healthGoalForm0 = $("#healthGoalForm");
if (healthGoalForm0) {
  healthGoalForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#healthGoalResult");
    try {
      const goal = { kind: f.elements.kind.value, target: Number(f.elements.target.value), direction: f.elements.direction.value };
      if (f.elements.alert_low.value !== "") goal.alert_low = Number(f.elements.alert_low.value);
      if (f.elements.alert_high.value !== "") goal.alert_high = Number(f.elements.alert_high.value);
      const res = await api("/api/health/goals", { method: "POST", body: JSON.stringify({ goals: [goal] }) });
      if (res.rejected && res.rejected.length) { if (out) out.textContent = "Not saved: " + res.rejected[0].error; }
      else { if (out) out.textContent = "Saved."; loadGoalList(); }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const sensorRecordForm0 = $("#sensorRecordForm");
if (sensorRecordForm0) {
  sensorRecordForm0.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const f = ev.target;
    const out = $("#sensorRecordResult");
    try {
      let payload;
      try { payload = JSON.parse(f.elements.payload.value); } catch (e) { throw new Error("Payload must be valid JSON."); }
      const rec = {
        record_kind: f.elements.record_kind.value,
        provenance: f.elements.provenance.value,
        start_at: localIso(f.elements.start_at.value),
        end_at: localIso(f.elements.end_at.value),
        source: "pwa_import",
        payload: payload
      };
      const res = await api("/api/health/sensor-records", { method: "POST", body: JSON.stringify({ records: [rec] }) });
      if (res.rejected && res.rejected.length) { if (out) out.textContent = "Not saved: " + res.rejected[0].error; }
      else { if (out) out.textContent = "Saved with provenance '" + rec.provenance + "'."; }
    } catch (e) { if (out) out.textContent = e.message; }
  });
}
const clinicianReportBtn0 = $("#clinicianReportBtn");
if (clinicianReportBtn0) {
  clinicianReportBtn0.addEventListener("click", async () => {
    try {
      const res = await fetch("/api/health/clinician-report?days=30", { headers: { Authorization: "Bearer " + getToken() } });
      if (!res.ok) throw new Error("Report failed");
      const text = await res.text();
      const blob = new Blob([text], { type: "text/markdown" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "clinician-report.md";
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
    } catch (e) { /* surfaced elsewhere */ }
  });
}


/* ---------- init ---------- */
async function boot() {
  if (!getToken()) { showAuthGate(""); return; }
  try {
    const me = await api("/api/auth/me");
    showApp(me.user || {});
  } catch (e) {
    setToken("");
    showAuthGate("Sign in to continue.");
  }
}
boot();
