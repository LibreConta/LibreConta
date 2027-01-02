// "Preluare din SAGA C": finds the folder of the old program, lists its companies and takes
// them over with one click; the files of the old program are only read. Under it, the link of the
// open company with the database that SAGA C works in.
import { api } from "./auth.js";
import { enter } from "./start.js";
import { closeAll } from "./windows.js";
import { panel } from "./common.js";
import { fromWeb } from "./saga-web.js";
import { allowed, app, ask, button, call, counted, el, field, grid, guarded, money, open, query, refresh, refused, roDate, saveFile, say, show, text, values, worded } from "./ui.js";

const dayTime = (text) => `${roDate(text.slice(0, 10))} ${text.slice(11)}`;
const size = (bytes) => `${(bytes / 1048576).toFixed(0)} MB`;
const list = (title, lines) => (lines.length ? [el("h3", {}, title), el("ul", { class: "checks" }, ...lines.map((line) => el("li", {}, line)))] : []);

/** What came over and what the comparison with the old books said. What differs comes first. */
export function reportOf(r) {
  const equal = `Balanța este egală cu cea din SAGA C: ${r.accounts} conturi în ${r.months} luni, rulaj total ${money(r.debit)} lei. Au fost comparate și ${r.documents} documente (neachitat) și ${r.stock} stocuri. Durata: ${r.seconds.toFixed(1)} s.`;
  return el("section", { class: "taken" },
    el("h2", {}, `${r.code} ${r.name}`),
    ...(r.differs.length ? [el("p", { class: "bad" }, r.differs.length === 1 ? "Un lucru diferă de SAGA C. Verificați-l înainte de a lucra în societate:" : `${r.differs.length} lucruri diferă de SAGA C. Verificați-le înainte de a lucra în societate:`),
      el("ul", { class: "checks" }, ...r.differs.map((line) => el("li", { class: "bad" }, line)))] : []),
    el("p", { class: "good" }, equal),
    el("p", {}, `Preluate: ${r.taken.map(([what, n]) => `${what} ${n}`).join(", ")}.`),
    ...list("De știut", r.notes),
    ...list("Nu se potrivesc nici în SAGA C", r.found),
    ...list("Nepreluate", r.left.map((l) => `${l.what || `tabela ${l.table}`}: ${l.rows}`)));
}

/** A window that goes through the folders of this computer. With `company` it goes on into the
 * folder of SAGA C, to that of one company. */
async function chooseFolder(start, company = false) {
  const place = el("p", { class: "note" });
  const slot = el("div");
  let at = null;
  const draw = async (path) => {
    at = await api("GET", `/api/saga/folders${query({ at: path })}`);
    place.textContent = at.at ?? "Calculatorul";
    const table = grid([{ title: "Dosar", show: (f) => f.name }, { title: "", show: (f) => (f.saga ? "SAGA C" : f.archives ? `${f.archives} arhive` : "") }],
      [...(at.up === null ? [] : [{ name: "..  (un nivel mai sus)", path: at.up }]), ...at.folders], { remember: (f) => { chosen = f; } });
    let chosen = null;
    const enter = guarded(async () => {
      if (!chosen) return;
      if (!company && (chosen.saga || chosen.archives)) return finish(chosen.path);
      await draw(chosen.path);
    });
    table.addEventListener("dblclick", enter);
    table.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); enter(); } });
    table.classList.add("start-list");
    slot.replaceChildren(table);
    pick.onclick = guarded(() => (chosen || at.saga || company && at.at ? finish((chosen ?? { path: at.at }).path) : say("Selectați un dosar", true)));
    table.focus();
  };
  let finish;
  const pick = el("button", { type: "button", class: "main" }, "Aleg dosarul selectat");
  const answer = new Promise((resolve) => { finish = (path) => { dialog.close(); resolve(path); }; });
  const dialog = panel(`Alegeți dosarul ${company ? "societății din SAGA C" : "programului SAGA C"}, de pe calculatorul pe care rulează programul`, place, slot,
    el("p", { class: "note" }, company ? "Dublu clic deschide un dosar. Dosarul societății este în cel al programului SAGA C, de exemplu 0001."
      : "Dublu clic deschide un dosar. Cel potrivit are lângă el „SAGA C”, sau numărul de arhive făcute de SAGA C."),
    el("div", { class: "bar" }, pick, button("_Renunț", () => finish(null))));
  await draw(start).catch(() => draw("")).catch((error) => { dialog.close(); throw error; });
  return answer;
}

const ways = [["off", "Oprit", "Programele lucrează separat."],
  ["read", "Numai citire", "LibreConta citește ce s-a schimbat în SAGA C și nu scrie nimic acolo."],
  ["write", "Citire și scriere", "Ce lucrați aici ajunge în SAGA C, iar ce lucrați acolo ajunge aici."]];
const needsTool = "Are nevoie de motorul Firebird care se instalează cu SAGA C";
const working = (text) => el("p", { class: "working", role: "status" }, `${text}… Poate dura câteva minute.`);
const folderOf = (file) => file.replace(/[\\/]cont_baza\.fdb$/i, "").replace(/[\\/][^\\/]*$/, "");

/** The records that go over to one side. */
const moved = (title, all, count) => el("div", {}, el("h3", {}, `${title}: ${count}`),
  count ? el("ul", { class: "crossing", tabindex: "0", "aria-label": title }, ...all.map((m) => el("li", {}, el("span", { class: "how" }, m.how), el("span", {}, m.what))),
    ...(count > all.length ? [el("li", { class: "note" }, `și încă ${count - all.length}`)] : [])) : el("p", { class: "note" }, "Nimic"));

/** What a synchronization did, or what it would do. */
function summary({ report: r, kind }) {
  const moves = r.to_saga_count + r.from_saga_count;
  if (kind === "off") return el("p", {}, "Legătura este oprită. Programele lucrează separat.");
  if (r.blocked.length) return el("p", {}, "Nu a trecut nimic. Rezolvați ce este scris cu roșu mai sus și reluați.");
  if (r.conflicts.length) {
    return el("p", {}, `${counted(r.conflicts.length, "O înregistrare s-a schimbat", "înregistrări s-au schimbat")} în amândouă programele, deci nu a trecut nimic. Alegeți care rămâne, apoi apăsați „Sincronizez acum”.`);
  }
  if (!r.done) return el("p", {}, moves ? "La sincronizare vor trece înregistrările de mai jos." : "Nu s-a schimbat nimic de la ultima sincronizare.");
  if (kind === "link") return el("p", { class: "good" }, `Legătura este făcută. Societatea este acum la fel ca în SAGA C (${counted(r.from_saga_count, "o înregistrare", "înregistrări")}).`);
  return el("p", { class: "good" }, moves ? `Sincronizarea s-a terminat în ${r.seconds.toFixed(1)} s.` : "Sincronizarea s-a terminat. Nu era nimic de trecut.");
}

/** The records that both sides changed, with the choice of the one that stays. */
export function conflictTable(own, changed) {
  const ticks = new Map(own.report.conflicts.map((c) => [c.key, ["here", "saga"].map((side) => el("input", {
    type: "radio", name: `keep ${c.key}`, value: side, checked: own.keep[c.key] === side, onchange: () => { own.keep[c.key] = side; changed(); },
  }))]));
  const cells = new Map(own.report.conflicts.map((c) => [c.key, el("div", { class: "keep", role: "radiogroup", "aria-label": c.what },
    ...["Rămâne cea de aici", "Rămâne cea din SAGA C"].map((label, at) => el("label", { class: "check" }, ticks.get(c.key)[at], label)))]));
  const all = (at) => () => {
    for (const [key, pair] of ticks) {
      pair[at].checked = true;
      own.keep[key] = pair[at].value;
    }
    changed();
  };
  // Under each record what differs, field by field, each side under its column.
  const record = (c) => el("tbody", {},
    el("tr", { class: "record" }, el("th", { scope: "rowgroup" }, c.key.startsWith("parte ") ? `${c.what} (toată partea se înlocuiește)` : c.what),
      el("td", {}, c.here), el("td", {}, c.there), el("td", {}, cells.get(c.key))),
    // A document that was deleted there and is paid here: the two choices do not read by themselves.
    c.here === "plătit" ? el("tr", {}, el("td", { colspan: "4", class: "note" }, "„Rămâne cea de aici”: documentul se scrie din nou în SAGA C. „Rămâne cea din SAGA C”: se șterg de aici documentul și plata lui.")) : null,
    ...c.versions.map((v) => (v.here || v.there
      ? el("tr", { class: "version" }, el("th", { scope: "row" }, v.what), el("td", {}, ...side(v.here, v.there)), el("td", {}, ...side(v.there, v.here)), el("td", {}))
      : el("tr", { class: "version" }, el("th", { scope: "row", colspan: "4" }, v.what)))));
  return [el("h3", {}, "Schimbate în amândouă programele"), el("div", { class: "bar" }, button("Toate de aici", all(0)), button("Toate din SAGA C", all(1))),
    el("div", { class: "grid conflicts", tabindex: "0" }, el("table", {},
      el("thead", {}, el("tr", {}, ...["Înregistrarea", "Aici", "În SAGA C", "Ce rămâne"].map((title) => el("th", { scope: "col" }, title)))),
      ...own.report.conflicts.map(record)))];
}

/** One side of a version, with the words that the other does not have in the same place in bold. */
function side(text, other) {
  if (!text) return [el("span", { class: "none" }, "nimic")];
  const [words, others] = [text.split(" "), other.split(" ")];
  let from = 0, end = 0;
  while (from < words.length && words[from] === others[from]) from += 1;
  while (end < words.length - from && words.at(-1 - end) === others.at(-1 - end)) end += 1;
  const part = (a, b) => words.slice(a, b).join(" ");
  return [from ? `${part(0, from)} ` : "", el("b", {}, part(from, words.length - end)), end ? ` ${part(words.length - end)}` : ""];
}

/** The panel that makes an archive for SAGA C out of the books of the company. */
function archivePanel(firm, tool) {
  const path = `/api/saga/link/${firm.code}/export`;
  const form = el("form", { class: "bar" }, field("Dosarul societății goale", "empty", "", { size: "44" }),
    button("Aleg dosarul...", async () => {
      const chosen = await chooseFolder(folderOf(form.elements.empty.value || app.saga.place), true);
      if (chosen) form.elements.empty.value = chosen;
    }));
  form.addEventListener("submit", (e) => { e.preventDefault(); make.click(); });
  const slot = el("div", { role: "status" });
  const make = button("Fac arhiva", async () => {
    const { empty } = values(form);
    if (!empty) return slot.replaceChildren(el("p", { class: "bad" }, "Alegeți dosarul societății goale din SAGA C"));
    const fields = [make, ...form.querySelectorAll("input, button")];
    for (const node of fields) node.disabled = true;
    slot.replaceChildren(working("Se face arhiva"));
    try {
      const made = await api("POST", path, { empty });
      await saveFile(`${path}/${encodeURIComponent(made.name)}`, made.name);
      slot.replaceChildren(el("p", { class: "good" }, `Arhiva ${made.name} este gata și descărcată: ${counted(made.written, "o înregistrare", "înregistrări")}.`),
        ...list("Rămân numai aici", made.only_here), ...list("De știut", made.notes));
    } catch (error) {
      slot.replaceChildren(...(error === refused ? [] : [el("p", { class: "bad pre" }, worded(error))]));
    }
    for (const node of fields) node.disabled = false;
  }, { class: "main", disabled: !tool });
  const dialog = panel(`Arhivă pentru SAGA C: ${firm.code} ${firm.name}`,
    el("ol", {}, ...["În SAGA C faceți o societate nouă, goală.", "Închideți SAGA C și alegeți aici dosarul ei.", "Arhiva făcută se restaurează în SAGA C din „Salvare/Restaurare”."].map((step) => el("li", {}, step))),
    tool ? null : el("p", { class: "bad" }, `${needsTool}. Pe calculatorul pe care rulează programul nu este.`),
    form, slot, el("div", { class: "bar" }, make, button("Închid", () => dialog.close())));
  dialog.classList.add("for-saga");
  form.elements.empty.focus();
}

/** "Legătura cu SAGA C" of the open company. What is chosen and what the last work said stay when
 * the window is drawn again, also while the work goes on. */
async function bridge(firm, origin) {
  const root = el("section", { class: "bridge", "aria-label": "Legătura cu SAGA C" });
  if (!firm) {
    root.append(el("h2", {}, "Legătura cu SAGA C"), el("p", { class: "note" }, "Deschideți o societate, ca să o legați de SAGA C."));
    return root;
  }
  const path = `/api/saga/link/${firm.code}`;
  const own = (app.saga.links ??= {})[firm.code] ??= { report: null, kind: "", keep: {}, problem: "", works: false };
  own.known = await api("GET", path);

  /** `ask` gives what the server said and what was asked of it. */
  const run = async (ask) => {
    Object.assign(own, { works: true, problem: "" });
    own.draw();
    try {
      [own.report, own.kind] = await ask();
      if (own.report.done) {
        Object.assign(own, { keep: {}, mode: undefined, file: undefined });
        app.changes += 1;
      }
    } catch (error) {
      if (error !== refused) {
        own.problem = worded(error);
        // It can have stopped after the books here had taken over the changes.
        app.changes += 1;
        // What was said before would read as the answer to this. The choices stay.
        if (!own.report?.conflicts.length) own.report = null;
      }
    }
    own.works = false;
    own.known = await api("GET", path).catch(() => own.known);
    if ((own.report?.done || own.problem) && app.firm?.code === firm.code) await refresh();
    own.draw(true);
  };

  own.draw = (told = false) => {
    // What the work says stands over the bottom bar of the window, not under it.
    const inSight = (node) => node.scrollIntoView({ block: "nearest" });
    const { link, tool, tool_place: place } = own.known;
    const linked = Boolean(link) && link.mode !== "off";
    const mode = own.mode ?? link?.mode ?? "off";
    const picks = ways.map(([value, title, about]) => {
      const missing = value === "write" && !tool;
      return el("label", { class: "pick", title: value === "write" ? place : null }, el("input", { type: "radio", name: "link_mode", value, checked: value === mode, disabled: own.works || missing, onchange: () => { own.mode = value; } }),
        el("span", {}, el("strong", {}, title), el("span", { class: "note" }, about), missing ? el("span", { class: "reason" }, needsTool) : null));
    });
    const file = field("Dosarul societății din SAGA C sau baza ei de date (cont_baza.fdb)", "link_file", own.file ?? (link?.file || (/\.zip$/i.test(origin) ? "" : origin)),
      { size: "48", disabled: own.works, oninput: (e) => { own.file = e.target.value; } });
    const input = file.querySelector("input");
    const save = button("Salvez legătura", () => {
      const chosen = root.querySelector("[name=link_mode]:checked")?.value ?? "off";
      return run(async () => {
        const report = await api("POST", path, { mode: chosen, file: input.value.trim() });
        // The same database with another way: the server only says what has changed since.
        return [report, chosen === "off" ? "off" : report.done ? "link" : "sync"];
      });
    }, { disabled: own.works });
    const ready = () => !own.report?.conflicts.length || own.report.conflicts.every((c) => own.keep[c.key]);
    const sync = button("Sincronizez acum", () => run(async () => [await api("POST", `${path}/sync`, { look: false, keep: own.keep }), "sync"]), { disabled: own.works || !linked || !ready() });
    const look = button("Verific ce s-a schimbat", () => run(async () => {
      own.keep = {};
      return [await api("POST", `${path}/sync`, { look: true }), "sync"];
    }), { disabled: own.works || !linked });
    const r = own.works ? null : own.report;
    const result = el("div", { class: "result", tabindex: "-1" }, ...(own.works ? [working("Se sincronizează")] : []), ...(r ? [summary(own),
      ...(r.conflicts.length ? conflictTable(own, () => { sync.disabled = !ready(); }) : []),
      // Until each has its answer, the server counts them among those of SAGA C.
      ...(own.kind === "sync" && !r.conflicts.length ? [el("div", { class: "both-ways" }, moved("Din LibreConta în SAGA C", r.to_saga, r.to_saga_count), moved("Din SAGA C în LibreConta", r.from_saga, r.from_saga_count))] : []),
      ...list("Rămân numai aici", r.only_here), ...list("De știut", r.notes)] : []));
    const form = el("form", { class: "link" }, el("div", { class: "picks", role: "radiogroup", "aria-label": "Legătura" }, ...picks),
      el("div", { class: "bar" }, file, button("Aleg dosarul...", async () => {
        const chosen = await chooseFolder(folderOf(input.value || app.saga.place), true);
        if (chosen) own.file = input.value = chosen;
      }, { "aria-label": "Aleg dosarul... societății", disabled: own.works }), save));
    form.addEventListener("submit", (e) => { e.preventDefault(); save.click(); });
    root.replaceChildren(el("h2", {}, `Legătura cu SAGA C: ${firm.code} ${firm.name}`),
      ...(r?.blocked.length ? [el("ul", { class: "checks", role: "alert" }, ...r.blocked.map((line) => el("li", { class: "bad" }, line)))] : []),
      ...(own.problem ? [el("p", { class: "bad pre", role: "alert" }, own.problem)] : []),
      form,
      el("p", {}, `Ultima sincronizare: ${link?.last || "nu s-a făcut încă"}`),
      el("p", { class: "note" }, "Închideți SAGA C înainte de a sincroniza."),
      el("div", { class: "bar" }, look, sync, button("Fac o arhivă pentru SAGA C...", () => archivePanel(firm, tool), { disabled: own.works })),
      result);
    if (own.works && root.isConnected) inSight(result);
    // The button that was pressed is gone, so the keyboard goes on from what it has brought.
    if (told && root.isConnected && (document.activeElement === document.body || root.closest(".screen").contains(document.activeElement))) {
      result.focus({ preventScroll: true });
      inSight(r?.blocked.length || own.problem ? root : result);
    }
  };
  own.draw();
  return root;
}

async function saga(root) {
  const state = app.saga ??= { place: "", reports: [] };
  const places = await api("GET", "/api/saga/places");
  state.place ||= places[0] ?? "";
  let found = [];
  let archives = [];
  let problem = "";
  if (state.place) {
    try {
      const answer = await api("GET", `/api/saga${query({ place: state.place })}`);
      if (Array.isArray(answer)) found = answer; else ({ archives } = answer);
    } catch (error) { problem = error.message; }
  }
  const own = await call("GET", "");
  // A company that came from this file is brought up to date; one with only the same fiscal
  // code can also be another one.
  const ways = new Map(found.filter((f) => f.here && !f.problem).map((f) => {
    const firm = own.find((c) => c.code === f.here);
    return [f.code, el("select", { "aria-label": `Ce fac cu ${f.code}` }, el("option", { value: f.here }, `înlocuiesc societatea ${f.here} ${firm?.name ?? ""}`), el("option", { value: "" }, "fac încă o societate"))];
  }));
  const ticks = new Map(found.map((f) => [f.code, el("input", { type: "checkbox", "aria-label": `Preiau ${f.code}`, checked: !f.problem && !f.here, disabled: Boolean(f.problem) })]));
  const states = new Map(found.map((f) => [f.code, el("span", {}, f.problem ?? (f.taken ? `preluată la ${dayTime(f.taken)}` : f.here ? `același cod fiscal are ${f.here}` : ""))]));
  const form = el("form", { class: "bar" },
    field("Dosarul programului SAGA C, un fișier cont_baza.fdb sau o arhivă ZIP", "place", state.place, { list: "saga-places", size: "48" }),
    el("datalist", { id: "saga-places" }, ...places.map((p) => el("option", { value: p }))),
    button("Aleg dosarul...", async () => {
      const chosen = await chooseFolder(values(form).place);
      if (chosen) { state.place = chosen; await open("saga"); }
    }),
    button("Caut", async () => { state.place = values(form).place; await open("saga"); }));
  form.addEventListener("submit", (e) => e.preventDefault());
  const reports = el("div", { class: "reports" }, ...state.reports.map(reportOf));
  // Without the list of the companies nobody knows how one is called.
  const names = new Map(found.filter((f) => f.nameless && !f.problem).map((f) => [f.code, el("input", { "aria-label": `Denumirea societății ${f.code}`, placeholder: "Scrieți denumirea", size: "32" })]));
  const link = await bridge(app.firm, own.find((c) => c.code === app.firm?.code)?.origin ?? "");
  let selected = null;
  // A folder of backups: one is opened, and then taken over like any company.
  if (archives.length) {
    let archive = null;
    const openIt = async () => {
      if (!archive) return say("Selectați o arhivă", true);
      state.place = archive.file;
      await open("saga");
    };
    const all = grid([{ title: "Data arhivei", show: (a) => dayTime(a.made), sort: (a) => a.made }, { title: "Societatea (dosar)", show: (a) => a.company },
      { title: "Mărime", num: true, show: (a) => size(a.size), sort: (a) => a.size }, { title: "Fișier", show: (a) => a.name }], archives, { remember: (a) => { archive = a; } });
    all.addEventListener("dblclick", guarded(openIt));
    return show(root, "Preluare din SAGA C",
      el("p", { class: "note" }, `În dosar sunt ${archives.length} arhive făcute de SAGA C, cea mai nouă prima. Alegeți una; arhivele sunt numai citite.`),
      form, all, el("div", { class: "bar" }, button("_Deschid arhiva selectată", openIt, { class: "main" })), reports, fromWeb(app.firm), link);
  }
  const table = grid([{ title: "✓", show: (f) => ticks.get(f.code) }, text("Cod", "code"), { title: "Denumirea societății", show: (f) => names.get(f.code) ?? f.name }, text("Cod fiscal", "tax_code"),
    { title: "Mărime", num: true, show: (f) => size(f.size), sort: (f) => f.size }, { title: "Stare", show: (f) => states.get(f.code) },
    ...(ways.size ? [{ title: "Ce fac", show: (f) => ways.get(f.code) ?? "" }] : [])], found, { remember: (f) => { selected = f; } });
  const take = button("_Preiau societățile bifate", async () => {
    const chosen = found.filter((f) => ticks.get(f.code).checked);
    if (!chosen.length) return say("Bifați cel puțin o societate", true);
    const taken = [];
    for (const f of chosen) {
      states.get(f.code).textContent = "se preia...";
      try {
        const report = await api("POST", "/api/saga", { place: state.place, code: f.code, instead: ways.get(f.code)?.value || null, name: names.get(f.code)?.value ?? "" });
        report.from = f.code;
        taken.push(report);
        state.reports.unshift(report);
        states.get(f.code).textContent = `preluată: ${report.code}`;
        ticks.get(f.code).checked = false;
        reports.prepend(reportOf(report));
      } catch (error) {
        states.get(f.code).textContent = error.message || "ați renunțat";
      }
    }
    app.changes += 1;
    if (!taken.length) return say("Nu a fost preluată nicio societate. Motivul este în coloana Stare", true);
    say(taken.length === 1 ? "Societatea a fost preluată" : `Au fost preluate ${taken.length} societăți`);
  }, { class: "main" });
  const work = button("_Lucrez cu societatea preluată", async () => {
    const last = state.reports.find((r) => r.from === selected?.code) ?? state.reports[0];
    if (!last) return say("Preluați întâi o societate", true);
    if (last.differs.length && !(await ask(`La ${last.code} ${last.name} au rămas diferențe față de SAGA C:\n${last.differs.join("\n")}\nLe-ați verificat și lucrați în societate?`))) return;
    const firm = (await call("GET", "")).find((f) => f.code === last.code);
    closeAll();
    await enter(firm, undefined, true);
  });
  show(root, "Preluare din SAGA C",
    el("p", { class: "note" }, "Închideți întâi programul SAGA C. La preluare fișierele lui sunt numai citite, nu se schimbă nimic în ele. Parolele utilizatorilor nu se preiau, iar dintre declarațiile salvate vin numai cele 300."),
    form,
    problem ? el("p", { class: "bad pre" }, problem) : null,
    names.size ? el("p", { class: "bad" }, /\.zip$/i.test(state.place) ? "O arhivă nu conține denumirea societății. Scrieți-o în tabel, în coloana „Denumirea societății”."
      : "Lista societăților din SAGA C (config.fdb) lipsește sau este deteriorată, așa că denumirile nu se știu. Scrieți-le în tabel.") : null,
    // Not a fault: most computers have no SAGA C.
    !state.place ? el("p", { class: "note" }, "Programul nu a găsit singur SAGA C pe calculatorul pe care rulează. Dacă îl aveți, apăsați „Aleg dosarul...” și arătați unde este, de exemplu C:\\SAGA C.3.0.") : null,
    table, el("div", { class: "bar" }, take, work), reports, fromWeb(app.firm), link);
}

/** On the first start the companies of SAGA are one click away, wherever the program is. */
export async function offerSaga() {
  if (!allowed("saga")) return;
  const places = await api("GET", "/api/saga/places").catch(() => []);
  if (!places.length && !(await ask("Bine ați venit în LibreConta.\nAți lucrat până acum în SAGA C? Societățile de acolo se preiau cu tot istoricul lor, iar SAGA C rămâne neschimbat.\n„Nu” începe cu o societate nouă.", true))) return;
  await open("saga");
}

export const sagaScreens = { saga };
