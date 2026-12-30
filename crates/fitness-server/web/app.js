"use strict";
const $ = (sel) => document.querySelector(sel);
const $$ = (sel) => Array.from(document.querySelectorAll(sel));
const today = () => new Date().toISOString().slice(0, 10);
let builder = [];
let restTimer = null;
let restRemaining = 90;

async function api(path, options) {
  const res = await fetch(path, Object.assign({ headers: { "Content-Type": "application/json" } }, options || {}));
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || ("Request failed: " + res.status));
  return data;
}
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
  list.innerHTML = data.exercises.slice(0, 60).map((ex, i) =>
    "<div class='exercise-row'><div><div class='ex-name'>" + esc(ex.name) + "</div><div class='ex-meta'>" +
    esc(ex.primary) + " - " + esc(equipLabel(ex)) + (ex.custom ? " - custom" : "") + "</div></div>" +
    "<button type='button' data-add='" + i + "'>Add</button></div>"
  ).join("");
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
  const session = {
    id: "web-" + Date.now(),
    title: title,
    date: today(),
    blocks: [{ name: "Main", mode: { mode: "sequential" }, exercises: builder.map((e) => ({
      exercise_id: e.exercise_id, name: e.name,
      sets: e.sets.map((s) => ({ weight_kg: s.weight_kg === "" ? null : Number(s.weight_kg), reps: s.reps === "" ? null : Number(s.reps), kind: "working", done: true }))
    })) }],
    completed: true, notes: ""
  };
  try {
    const data = await api("/api/sessions", { method: "POST", body: JSON.stringify(session) });
    let msg = "Session saved.";
    if (data.prs && data.prs.length) msg += " New PRs: " + data.prs.map((p) => p.exercise_name + " (" + p.kind + " " + Number(p.best).toFixed(1) + ")").join(", ");
    $("#saveResult").textContent = msg;
    builder = []; renderBuilder(); loadProgress();
  } catch (e) { $("#saveResult").textContent = e.message; }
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
    const sdata = await api("/api/sessions?limit=10");
    $("#sessionList").innerHTML = (sdata.sessions || []).map((s) =>
      "<div class='session-row'><span><b>" + esc(s.title) + "</b></span><span class='muted'>" + esc(s.date) + "</span></div>"
    ).join("") || "<p class='muted'>No sessions yet.</p>";
  } catch (e) { /* offline */ }
}

/* ---------- init ---------- */
$("#todayLine").textContent = new Date().toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" });
api("/api/health").then((h) => { $("#healthLine").textContent = h.exercises + " exercises in library - " + h.sessions + " sessions saved - engine v" + h.version; }).catch(() => {});
loadRings();
loadExercises();
loadProgress();
if ("serviceWorker" in navigator) { navigator.serviceWorker.register("/sw.js").catch(() => {}); }
