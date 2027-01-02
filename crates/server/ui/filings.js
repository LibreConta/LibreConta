// "Declarații ANAF": the declarations of a company in one list, their signature and sending with the
// certificate, the receipts and the messages of SPV. A declaration that is sent is a legal act:
// nothing goes out without the dialog that lists it and a yes of the user.
import { external } from "./anaf.js";
import { api } from "./auth.js";
import { panel } from "./common.js";
import { withoutTool } from "./files.js";
import { preferences, savePreferences } from "./general.js";
import { icon } from "./icons.js";
import { keepFile } from "./saving.js";
import { inWindow } from "./shell.js";
import { allowed, app, button, call, check, choice, counted, digitsOnly, el, field, grid, guarded, monthNames, open, refused, roDate, say, show, today, values, worded, wrong } from "./ui.js";

/** The word, the picture and the colour of each state. */
const STATES = {
  xml: ["XML, neverificat", "xml", ""], errors: ["Are erori", "crossed", "red"], valid: ["Validă, nesemnată", "draft", "blue"],
  signed: ["Semnată, de depus", "lock", ""], unsure: ["Depunere nesigură", "help", "red"], waiting: ["Depusă, așteaptă starea", "log", ""],
  accepted: ["Depusă, validă", "approvals", "green"], faulty: ["Depusă, cu erori", "crossed", "red"], invalid: ["Respinsă", "crossed", "red"],
};
const ARRIVED = ["waiting", "accepted", "faulty"];
/** ANAF did not take a refused one, so it is still to be filed. */
const UNSENT = ["xml", "errors", "valid", "signed", "invalid"];
/** One with errors goes again as it is only when the fault was not in it: a right that was missing. */
const canSign = (row) => row.changed || UNSENT.includes(row.state) || row.state === "faulty";
const canSend = (row) => row.state === "unsure" || (canSign(row) && row.state !== "errors" && !row.conflict);
/** The server takes these only with `again`. `twin`: another row of the same declaration and period. */
const wasSent = (row) => row.changed || Boolean(row.twin) || ["unsure", "faulty"].includes(row.state);
const GROUPS = {
  due: (row) => UNSENT.includes(row.state),
  sent: (row) => ARRIVED.includes(row.state),
  problems: (row) => ["errors", "unsure", "faulty", "invalid"].includes(row.state),
};
const DECLARATIONS = "https://www.anaf.ro/anaf/internet/ANAF/servicii_online/declaratii_electronice";
const RECEIPTS = "https://stare.anaf.ro/StareD112/";
const PIN = "Windows sau programul tokenului vă cere PIN-ul. LibreConta nu îl vede.";
const CERTIFICATE = "libreconta.certificate";
const EMPTY = "Nu există declarații în dosarul societății. Apăsați „Generare XML” în ecranul declarației și reveniți aici.";

const keyOf = (row) => `${row.firm.code}:${row.id}`;
const pathOf = (row) => `/${row.firm.code}/filings/${row.id}`;
const periodText = (period) => (!period || period.length === 4 ? period : `${period.slice(5)}.${period.slice(0, 4)}`);
/** A year stands over its December, what has no period at the end. */
const periodKey = (period) => (period.length === 4 ? `${period}-13` : period);
const nameOf = (row) => `${row.kind} ${periodText(row.period)}`.trim();
const moment = (at) => (at ? `${roDate(at.slice(0, 10))} ${at.slice(11, 16)}` : "");

const fresh = () => ({
  tab: "list", all: false, year: null, month: "", kind: "", group: "", rows: [], flags: null, folder: "", extra: "", error: "",
  ticked: new Set(), chosen: null, notes: new Map(), messages: null, said: [], days: 60, search: "", redraw: false, loads: 0,
});
/** The page that is drawn now. An answer that comes late writes into this one. */
let view = null;
/** The work that goes through several declarations, one after the other. */
let running = null;
let pinSaid = false;

// --- What the server has ------------------------------------------------------------------

async function firms(state) {
  return state.all ? (await call("GET", "")).filter((firm) => !firm.blocked) : [app.firm];
}
/** A row that is there keeps its object, so that work that holds it goes on with what is new. */
function merged(old, row, firm) {
  return Object.assign(old.get(`${firm.code}:${row.id}`) ?? {}, row, { firm });
}
/** The rows of the company, or of all companies. `scan` looks in the folders again. */
async function load(state, scan) {
  const list = await firms(state);
  const old = new Map(state.rows.map((row) => [keyOf(row), row]));
  const rows = [];
  let flags = null;
  for (const [at, firm] of list.entries()) {
    if (list.length > 1) say(`Se caută în societatea ${at + 1} din ${list.length}: ${firm.name}…`);
    let answer;
    try {
      answer = await call(scan ? "POST" : "GET", `/${firm.code}/filings${scan ? "/scan" : ""}`, scan ? {} : undefined);
    } catch (error) {
      // One company that refuses does not take the others with it.
      if (!state.all) throw error;
      continue;
    }
    if (!flags || firm.code === app.firm.code) flags = answer;
    rows.push(...answer.rows.map((row) => merged(old, row, firm)));
  }
  state.rows = rows;
  state.flags = flags;
  state.folder = flags?.folder ?? "";
  state.extra = flags?.extra ?? "";
}
/** After a refusal the server knows more than the screen: a sending may have got through. */
async function refetch(state, firm) {
  const answer = await call("GET", `/${firm.code}/filings`);
  const old = new Map(state.rows.map((row) => [keyOf(row), row]));
  for (const row of answer.rows) merged(old, row, firm);
}
/** Asks ANAF for one receipt and says nothing when that does not work. */
async function quietly(state, row) {
  try {
    Object.assign(row, await call("POST", `${pathOf(row)}/state`, {}));
    state.notes.delete(keyOf(row));
    repaint(row);
  } catch {
    // The row keeps its text; "Actualizez starea" says what is wrong.
  }
}
async function fetchWaiting(state, win) {
  const load_ = state.loads;
  for (const row of state.rows.filter((r) => r.state === "waiting").slice(0, 20)) {
    if (load_ !== state.loads || app.filings !== state || !win.node.isConnected) return;
    await quietly(state, row);
  }
}

// --- The list -----------------------------------------------------------------------------

const yearsOf = (state) => [...new Set(state.rows.map((row) => row.period.slice(0, 4)).filter(Boolean))].sort().reverse();
/** Keeps the filters on something that the rows have. */
function settle(state) {
  const years = yearsOf(state);
  if (!years.includes(state.year)) {
    const now = String(today.getFullYear());
    state.year = [app.to.slice(0, 4), now].find((year) => years.includes(year)) ?? years[0] ?? now;
  }
  if (!state.rows.some((row) => row.kind === state.kind)) state.kind = "";
}
function shownRows(state) {
  const month = (period) => !state.month || (state.month === "year" ? period.length === 4 : period.slice(5) === state.month.padStart(2, "0"));
  return state.rows.filter((row) => (!row.period || row.period.startsWith(state.year)) && month(row.period)
    && (!state.kind || row.kind === state.kind) && (!state.group || GROUPS[state.group](row)))
    .sort((a, b) => periodKey(b.period).localeCompare(periodKey(a.period)) || a.kind.localeCompare(b.kind, "ro") || a.name.localeCompare(b.name, "ro"));
}

function stateCell(row) {
  const [word, picture, tone] = STATES[row.state] ?? [row.state, "xml", ""];
  return el("span", { class: `filing-state ${tone}` }, icon(picture), word);
}
const NEWER = "În dosar este și un PDF mai nou, nesemnat, cu alt conținut";
/** What "Stare document" says: why the last work failed, or what the server knows. */
const documentText = (state, row) => state.notes.get(keyOf(row)) ?? [row.changed && !row.conflict ? "Fișier schimbat după depunere" : row.document, row.newer ? NEWER : ""].filter(Boolean).join(". ");
const documentCell = (state, row) => el("span", { class: `filing-text${state.notes.has(keyOf(row)) ? " bad" : ""}` }, documentText(state, row));

function columnsOf(state) {
  const tick = {
    title: "✓", sort: (row) => (state.ticked.has(keyOf(row)) ? 0 : 1),
    show: (row) => el("input", { type: "checkbox", "data-row": keyOf(row), checked: state.ticked.has(keyOf(row)),
      "aria-label": `Bifez ${nameOf(row)}${state.all ? `, ${row.firm.name}` : ""}`,
      onchange: (event) => {
        if (event.target.checked) state.ticked.add(keyOf(row)); else state.ticked.delete(keyOf(row));
        headTick();
      } }),
  };
  return [tick,
    { title: "Stare", show: stateCell },
    { title: "Declarația", show: (r) => (r.rectifying ? `${r.kind} rectificativă` : r.kind) },
    { title: "Perioada", show: (r) => periodText(r.period), sort: (r) => periodKey(r.period) },
    ...(state.all ? [{ title: "Societatea", show: (r) => r.firm.name }] : []),
    { title: "Fișier", show: (r) => r.name },
    { title: "Data fișierului", show: (r) => moment(r.made), sort: (r) => r.made },
    { title: "ID recipisă", show: (r) => r.receipt_id },
    ...(preferences().filing_counter ? [{ title: "ID ghișeu", show: (r) => r.counter_id }] : []),
    { title: "Data depunerii", show: (r) => moment(r.sent), sort: (r) => r.sent, tip: (r) => (r.sent_by ? `Depusă de ${r.sent_by}` : "") },
    { title: "Stare document", show: (r) => documentCell(state, r), sort: (r) => documentText(state, r), tip: (r) => documentText(state, r) },
  ];
}
/** The tick of the head says whether all, some or none of what is shown are ticked. */
function headTick() {
  const rows = view.table.model.rows();
  const ticked = rows.filter((row) => app.filings.ticked.has(keyOf(row))).length;
  view.all.checked = ticked > 0 && ticked === rows.length;
  view.all.indeterminate = ticked > 0 && ticked < rows.length;
}
/** The whole reason of the chosen row, which its cell cuts short. */
function detail() {
  const row = view.table.model.selected();
  const text = row ? documentText(app.filings, row) : "";
  const long = row && (app.filings.notes.has(keyOf(row)) || text.length > 60);
  view.detail.textContent = long ? `${nameOf(row)}: ${text}` : "";
  view.detail.hidden = !long;
}
/** Writes a row again without drawing the table: the focus and the place in the list stay. */
function repaint(row) {
  if (!view?.columns) return;
  const tr = view.table.querySelector(`input[data-row="${keyOf(row)}"]`)?.closest("tr");
  if (!tr) return;
  view.columns.forEach((column, at) => {
    // The tick stays the same box, so the focus on it is not lost.
    if (!at) {
      tr.cells[0].querySelector("input").checked = app.filings.ticked.has(keyOf(row));
      return;
    }
    tr.cells[at].replaceChildren(column.show(row));
    const tip = column.tip?.(row);
    if (tip) tr.cells[at].title = tip; else tr.cells[at].removeAttribute("title");
  });
  detail();
}
function makeTable(state) {
  const rows = shownRows(state);
  const keys = new Set(rows.map(keyOf));
  // What cannot be seen cannot be sent by accident.
  for (const key of state.ticked) if (!keys.has(key)) state.ticked.delete(key);
  if (!keys.has(state.chosen)) state.chosen = rows.length ? keyOf(rows[0]) : null;
  const columns = columnsOf(state);
  const table = grid(columns, rows, { selected: (row) => keyOf(row) === state.chosen, remember: (row) => { state.chosen = keyOf(row); detail(); } });
  const all = el("input", { type: "checkbox", "aria-label": "Bifez tot ce se vede", onclick: (event) => {
    event.stopPropagation();
    for (const row of table.model.rows()) if (all.checked) state.ticked.add(keyOf(row)); else state.ticked.delete(keyOf(row));
    for (const box of table.querySelectorAll("tbody input[data-row]")) box.checked = all.checked;
  } });
  table.querySelector("thead th").replaceChildren(all, el("span", { class: "sr" }, "✓"));
  if (!rows.length && !state.error) table.append(el("p", { class: "empty note" }, state.rows.length ? "Nu există declarații pentru filtrele alese." : EMPTY));
  table.addEventListener("contextmenu", (event) => {
    if (event.target.closest("thead")) return;
    const tr = event.target.closest("tbody tr");
    const key = tr?.querySelector("input[data-row]")?.dataset.row;
    // From the keyboard the event comes from the table itself.
    const row = key ? table.model.rows().find((r) => keyOf(r) === key) : event.target === table ? table.model.selected() : null;
    if (!row) return;
    event.preventDefault();
    if (tr && key) tr.click();
    const at = (tr ?? table.querySelector('tr[aria-selected="true"]') ?? table).getBoundingClientRect();
    rowMenu(row, event.clientX || at.left + 40, event.clientY || at.bottom);
  });
  table.addEventListener("keydown", (event) => {
    if (!(event.key === "ContextMenu" || (event.shiftKey && event.key === "F10"))) return;
    const row = table.model.selected();
    if (!row) return;
    event.preventDefault();
    const at = (table.querySelector('tr[aria-selected="true"]') ?? table).getBoundingClientRect();
    rowMenu(row, at.left + 40, at.bottom);
  });
  table.addEventListener("scroll", closeMenu);
  return { table, columns, all };
}
/** Draws the table anew, after a filter or a column has changed. */
function drawTable() {
  if (!view?.columns || !view.table.isConnected) return;
  const made = makeTable(app.filings);
  view.table.replaceWith(made.table);
  Object.assign(view, made);
  headTick();
  detail();
}

// --- The work on declarations -------------------------------------------------------------

/** The ticked rows, or else the chosen one. */
function targets() {
  const rows = view.table.model.rows();
  const ticked = rows.filter((row) => app.filings.ticked.has(keyOf(row)));
  if (ticked.length) return ticked;
  const one = view.table.model.selected();
  if (one) return [one];
  say(rows.length ? "Alegeți o declarație din listă." : "Nu este nicio declarație în listă.", true);
  return [];
}
function one() {
  const rows = targets();
  if (rows.length < 2) return rows[0] ?? null;
  say("Alegeți o singură declarație: debifați celelalte.", true);
  return null;
}
function free() {
  if (running) {
    say("Așteptați să se termine lucrul în curs sau apăsați „Opresc după aceasta”.", true);
    return false;
  }
  if (app.filings.flags) return true;
  say("Declarațiile nu au putut fi citite. Apăsați „Actualizare”.", true);
  return false;
}
/** Offers DUKIntegrator and goes on with `next` once it is there. */
const needTool = (row, next) => withoutTool({ name: row.name, kind: row.kind }, async () => {
  app.filings.flags.tool = true;
  await next();
}, true);

function progress() {
  if (!view?.progress) return;
  view.progress.hidden = !running;
  if (!running) return;
  view.progress.querySelector("span").textContent = running.text;
  const stop = view.progress.querySelector("button");
  stop.disabled = running.stop;
}
/** Why a row did not get where it should. */
const reasonOf = (row) => (row.state === "invalid" ? `Respinsă de ANAF: ${row.document}` : row.document || STATES[row.state]?.[0] || row.state);
/**
 * Does `work` with one row after the other. A row that fails keeps its reason and the next one
 * goes on. It stops when the user asks, when the window of the screen is closed, and after an
 * error that every other row would have too: no PIN is asked again and again.
 */
async function batch(rows, { skip, work, good, single, several, done, lost }) {
  const state = app.filings;
  const { win } = view.root;
  running = { state, text: "", stop: false };
  let worked = 0;
  let tried = 0;
  let halted = "";
  const succeeded = (row) => {
    worked += 1;
    state.notes.delete(keyOf(row));
    state.ticked.delete(keyOf(row));
    done?.(state, row);
  };
  try {
    for (const row of rows) {
      if (running.stop || !win.node.isConnected) break;
      tried += 1;
      running.text = `${tried} din ${rows.length}: ${nameOf(row)}…`;
      progress();
      const key = keyOf(row);
      const { sent } = row;
      state.notes.delete(key);
      // What an earlier check has answered.
      delete row.passed;
      delete row.remark;
      const why = skip?.(row);
      if (why) {
        state.notes.set(key, why);
        repaint(row);
        continue;
      }
      repaint(row);
      try {
        Object.assign(row, await work(row));
        if (good(row)) succeeded(row);
        else state.notes.set(key, row.remark || reasonOf(row));
      } catch (error) {
        state.notes.set(key, error === refused ? "Nu ați confirmat întrebarea programului." : worded(error));
        if (error.halts) {
          running.stop = true;
          halted = worded(error);
        }
        let known = true;
        await refetch(state, row.firm).catch(() => { known = false; });
        if (!known) lost?.(state, row, error);
        // It got through after all.
        else if (row.sent !== sent && good(row)) succeeded(row);
      }
      repaint(row);
    }
  } finally {
    running = null;
    progress();
  }
  if (view?.columns) headTick();
  if (rows.length === 1) {
    const [row] = rows;
    return say(worked ? `${nameOf(row)} ${single}` : `${nameOf(row)}: ${state.notes.get(keyOf(row))}`, !worked);
  }
  say([`${several}: ${worked} din ${rows.length}.`, worked < tried ? "Celelalte au motivul în coloana „Stare document”." : "",
    tried < rows.length ? `Am oprit${halted ? ` (${halted})` : ""}: ${counted(rows.length - tried, "o declarație nu a fost începută", "declarații nu au fost începute")}.` : ""].filter(Boolean).join(" "), worked < rows.length);
}

const TWO = "are două variante în dosar, XML-ul și un PDF semnat cu alt conținut: semnați XML-ul cu „Validez și semnez” sau, dacă PDF-ul este cel bun, ștergeți XML-ul.";
const whyNot = (row) => (row.state === "unsure" ? "are depunerea nesigură: verificați în SPV și folosiți „Depun la ANAF”."
  : "este deja depusă și fișierul nu s-a schimbat.");

/** "Validez și semnez" with `signed`, else "Validez fără semnătură". */
async function validate(signed) {
  if (!free()) return;
  const rows = targets();
  if (!rows.length) return;
  const wanted = rows.filter(canSign);
  if (!wanted.length) return say(`${nameOf(rows[0])} ${whyNot(rows[0])}`, true);
  if (signed && !app.filings.flags.certificates) return byHand();
  if (!app.filings.flags.tool) return needTool(wanted[0], () => validate(signed));
  let used = null;
  if (signed) {
    used = await certificate();
    if (!used || !(await pinNote())) return;
  }
  // Those that cannot be signed stay ticked and say why in their row.
  await batch(rows, {
    skip: (row) => (canSign(row) ? null : `${signed ? "Nesemnată" : "Nevalidată"}: ${whyNot(row)}`),
    work: (row) => call("POST", `${pathOf(row)}/${signed ? "sign" : "check"}`, signed ? { certificate: used.id } : {}),
    good: (row) => row.passed,
    single: signed ? "a fost semnată." : "a fost validată.",
    several: signed ? "Semnate" : "Validate",
  });
}

/** The dialog that lists what goes to ANAF. False means: nothing is sent. */
function confirmSending(rows, left, used) {
  const unsure = rows.filter((row) => row.state === "unsure");
  const twins = rows.filter((row) => row.twin);
  const line = (row) => el("li", {}, [`${row.kind}${row.rectifying ? " rectificativă" : ""}`, periodText(row.period) || "perioadă necunoscută", row.firm.name,
    `CUI ${row.firm.tax_code}`, row.signed ? `semnată de ${row.signer || "un semnatar al cărui nume nu poate fi citit"}` : "va fi semnată acum",
    ...(row.twin ? [`în listă mai este ${row.twin}, pentru aceeași perioadă`] : []),
    ...(row.changed && row.sent ? [`înlocuiește depunerea din ${roDate(row.sent.slice(0, 10))}`] : []),
    ...(row.newer ? ["în dosar este și un PDF mai nou, nesemnat, cu alt conținut"] : []),
    ...(row.state === "faulty" ? [`depusă cu erori la ${roDate(row.sent.slice(0, 10))}`] : []),
    ...(row.state === "invalid" ? [`respinsă de ANAF la ${roDate(row.sent.slice(0, 10))}: ${row.document}`] : [])].join(" · "));
  return new Promise((resolve) => {
    let agreed = false;
    const sure = check("Verificați întâi în SPV dacă a ajuns. Depuneți din nou numai dacă lipsește.", "checked");
    const beside = check("Am verificat care este declarația bună și o depun, deși mai este una pentru aceeași perioadă.", "checked_beside");
    const plain = rows.filter((row) => row.state !== "unsure" && !row.twin);
    const doubled = twins.filter((row) => row.state !== "unsure");
    const send = button(`Depun ${counted(rows.length, "o declarație", "declarații")}`, () => {
      const box = sure.querySelector("input");
      if (unsure.length && !box.checked) throw wrong(box, "Bifați după ce ați verificat în SPV");
      const other = beside.querySelector("input");
      if (twins.length && !other.checked) throw wrong(other, "Bifați după ce ați verificat în listă");
      agreed = true;
      dialog.close();
    }, { class: "main" });
    const cancel = button("Renunț", () => dialog.close());
    const dialog = panel("Depunere la ANAF",
      plain.length ? el("ul", { class: "filing-lines" }, ...plain.map(line)) : null,
      unsure.length ? el("div", { class: "filing-unsure" }, el("ul", { class: "filing-lines" }, ...unsure.map(line)), sure) : null,
      twins.length ? el("div", { class: "filing-unsure" }, doubled.length ? el("ul", { class: "filing-lines" }, ...doubled.map(line)) : null, beside) : null,
      left ? el("p", { class: "note" }, `${counted(left, "O declarație depusă deja, cu erori sau cu două variante nu este", "declarații depuse deja, cu erori sau cu două variante nu sunt")} în listă.`) : null,
      el("p", { class: "bad" }, "Depunerea este un act oficial și nu se poate lua înapoi din program."),
      el("p", { class: "note" }, `Certificat: ${used.name}. ${PIN}`),
      rows.some((row) => row.signed) ? el("p", { class: "note" }, "Numele semnatarului este citit din PDF. Semnătura o verifică ANAF.") : null,
      el("div", { class: "bar" }, send, cancel));
    dialog.classList.add("filing-send");
    dialog.addEventListener("close", () => resolve(agreed));
    // Enter alone must not send anything.
    cancel.focus();
  });
}

async function send(rows) {
  if (!free() || !rows.length) return;
  // One that ANAF has with errors goes only when it is chosen alone.
  const wanted = rows.filter((row) => canSend(row) && (rows.length === 1 || row.state !== "faulty"));
  // The yes is for what the user sees now, whatever others do meanwhile.
  const seen = new Map(wanted.map((row) => [keyOf(row), { again: wasSent(row), seen: { digest: row.digest, signed: row.signed, signer: row.signer, sent: row.sent } }]));
  if (!wanted.length) {
    return say(rows[0].conflict ? `${nameOf(rows[0])} ${TWO}` : rows[0].state === "errors" ? `${nameOf(rows[0])} are erori: corectați-o și apăsați din nou „Generare XML” în ecranul ei.`
      : `${nameOf(rows[0])} este deja depusă și fișierul nu s-a schimbat.`, true);
  }
  if (!app.filings.flags.certificates) return byHand();
  if (!app.filings.flags.tool) return needTool(wanted[0], () => send(rows));
  const used = await certificate();
  if (!used || !(await confirmSending(wanted, rows.length - wanted.length, used))) return;
  pinSaid = true;
  await batch(wanted, {
    work: (row) => call("POST", `${pathOf(row)}/send`, { certificate: used.id, agreed: true, ...seen.get(keyOf(row)) }),
    // One that stood there with errors and did not go is as it was.
    good: (row) => ARRIVED.includes(row.state) && row.sent !== seen.get(keyOf(row)).seen.sent,
    single: "a fost depusă.",
    several: "Depuse",
    done: (state, row) => setTimeout(() => quietly(state, row), 3000),
    // No answer at all, and none to the question either: it may be at ANAF.
    lost: (state, row, error) => {
      if (!(error instanceof TypeError)) return;
      row.state = "unsure";
      state.notes.set(keyOf(row), "Programul nu a răspuns în timpul depunerii. Apăsați „Actualizare” și verificați în SPV.");
    },
  });
}

const showPdf = (file) => keepFile(new Blob([Uint8Array.from(atob(file.pdf), (c) => c.charCodeAt(0))], { type: "application/pdf" }), file.name);

/** Runs `work` for each row and says in the end what did not work. */
async function each(rows, work) {
  const problems = [];
  let worked = 0;
  for (const row of rows) {
    try {
      const problem = await work(row);
      if (problem) problems.push(`${nameOf(row)}: ${problem}`); else worked += 1;
    } catch (error) {
      if (error !== refused) problems.push(`${nameOf(row)}: ${worded(error)}`);
    }
  }
  return { worked, problems };
}
const askState = async (row) => {
  Object.assign(row, await call("POST", `${pathOf(row)}/state`, {}));
  app.filings.notes.delete(keyOf(row));
  repaint(row);
};
const sentOrNumbered = (row) => ARRIVED.includes(row.state) || row.state === "unsure" || row.receipt_id || row.counter_id;

async function update(rows) {
  const said = [];
  const { problems } = await each(rows, async (row) => {
    if (!sentOrNumbered(row)) return "nu este depusă.";
    await askState(row);
    said.push(`${nameOf(row)}: ${row.document}`);
  });
  if (rows.length) say([...said, ...problems].join("\n"), problems.length > 0);
}

async function receipts(rows) {
  if (!rows.length) return;
  const { problems } = await each(rows, async (row) => {
    if (!row.receipt) {
      if (!sentOrNumbered(row)) return "nu este depusă, deci nu are recipisă.";
      await askState(row);
      if (!row.receipt) return `ANAF nu a dat încă recipisa. ${row.document}`;
    }
    const file = await call("GET", `${pathOf(row)}/receipt`);
    await showPdf(file);
  });
  if (problems.length) return say(problems.join("\n"), true);
  // The window of the program says where the file is and offers to open it.
  if (!inWindow) say(rows.length === 1 ? "Recipisa este în Descărcări. O deschideți și o tipăriți din programul de PDF." : "Recipisele sunt în Descărcări. Le deschideți și le tipăriți din programul de PDF.");
}

async function openFiles(rows) {
  if (!rows.length) return;
  const { problems } = await each(rows, async (row) => {
    if (!row.pdf && !row.xml) return "fișierul nu mai este în dosar. Apăsați „Actualizare”.";
    const file = await call("GET", `${pathOf(row)}/file/${row.pdf ? "pdf" : "xml"}`);
    await (row.pdf ? showPdf(file) : keepFile(new Blob([file.xml], { type: "application/xml" }), file.name));
  });
  if (problems.length) say(problems.join("\n"), true);
}

async function showFolder(row) {
  if (!row) return;
  if (!app.filings.flags?.near) return say("Dosarul se deschide numai pe calculatorul programului. Folosiți „Deschid fișierul”.", true);
  await call("POST", `${pathOf(row)}/show`, {});
}

async function toolWindow() {
  if (!free()) return;
  const row = one();
  if (!row) return;
  if (!app.filings.flags.window) return say("Fereastra DUKIntegrator se deschide numai pe calculatorul programului.", true);
  if (!app.filings.flags.tool) return needTool(row, toolWindow);
  const { folder } = await call("POST", `${pathOf(row)}/window`, {});
  say(`S-a deschis DUKIntegrator. PDF-ul semnat apare în ${folder}. După semnare apăsați „Actualizare”.`);
}

/** The clipboard of a page without HTTPS takes only what is selected. */
async function copy(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const area = el("textarea", { class: "sr" });
    area.value = text;
    document.body.append(area);
    area.select();
    const done = document.execCommand("copy");
    area.remove();
    return done;
  }
}
async function receiptPage(row) {
  if (!row) return;
  if (!row.receipt_id) return say("Declarația nu are ID de recipisă. Scrieți-l cu „Scriu ID-ul recipisei”.", true);
  const copied = await copy(row.receipt_id);
  const link = external("Pagina ANAF", RECEIPTS);
  document.body.append(link);
  link.click();
  link.remove();
  say(copied ? `ID-ul recipisei a fost copiat; lipiți-l în pagina ANAF, cu codul fiscal ${row.firm.tax_code}.`
    : `Scrieți în pagina ANAF ID-ul recipisei ${row.receipt_id} și codul fiscal ${row.firm.tax_code}.`);
}

function writeNumbers(row) {
  if (!row) return;
  const form = el("form", { class: "form", onsubmit: (event) => event.preventDefault() },
    field("ID recipisă (indexul de încărcare)", "receipt_id", row.receipt_id, { inputmode: "numeric", oninput: digitsOnly }),
    field("ID ghișeu (numărul de înregistrare)", "counter_id", row.counter_id));
  const save = button("Salvez", async () => {
    Object.assign(row, await call("PUT", pathOf(row), values(form)));
    app.filings.notes.delete(keyOf(row));
    dialog.close();
    repaint(row);
    say("Salvat");
  }, { class: "main" });
  form.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); save.click(); } });
  const dialog = panel(`Recipisa: ${nameOf(row)}`, form, el("div", { class: "bar" }, save, button("Renunț", () => dialog.close())));
}

/** Where this computer cannot sign: the same work by hand. */
function byHand() {
  const then = (work) => async () => {
    dialog.close();
    await work();
  };
  const dialog = panel("Semnare și depunere de mână",
    el("p", {}, "Semnarea și depunerea din program merg numai pe Windows, la calculatorul programului, când LibreConta este pornit ca program, nu ca serviciu."),
    el("ol", { class: "filing-steps" },
      el("li", {}, "Apăsați „Validez fără semnătură” și semnați PDF-ul în DUKIntegrator. Dacă tokenul este la alt calculator, duceți acolo PDF-ul luat cu „Deschid fișierul”.",
        el("div", { class: "bar" }, button("Validez fără semnătură", then(() => validate(false))),
          app.filings.flags.window ? button("Semnare în fereastra DUKIntegrator", then(toolWindow)) : null,
          button("Deschid fișierul", then(() => openFiles(targets()))))),
      el("li", {}, "Depuneți PDF-ul semnat la ANAF.", el("div", { class: "bar" }, external("Depunere declarații la ANAF", DECLARATIONS))),
      el("li", {}, "Scrieți aici numărul primit de la ANAF.", el("div", { class: "bar" }, button("Scriu ID-ul recipisei", then(() => writeNumbers(one())))))),
    el("div", { class: "bar" }, button("Închid", () => dialog.close(), { class: "main" })));
}

// --- The certificate ----------------------------------------------------------------------

function chosenCertificate() {
  try {
    return JSON.parse(localStorage.getItem(CERTIFICATE) ?? "null");
  } catch {
    return null;
  }
}
/** The certificate that was chosen in this browser, or the one that the user chooses now. */
const certificate = async () => chosenCertificate() ?? pickCertificate();
function certificateName() {
  if (!view?.certificate) return;
  view.certificate.textContent = view.certificate.title = chosenCertificate()?.name ?? "";
}

function pickCertificate() {
  return new Promise((resolve) => {
    let picked = null;
    let found = [];
    const list = el("div", { class: "filing-certificates" });
    const accept = button("Aleg", () => {
      const box = list.querySelector("input:checked");
      if (!box) return say("Alegeți un certificat din listă.", true);
      const { id, name } = found[Number(box.value)];
      picked = { id, name };
      localStorage.setItem(CERTIFICATE, JSON.stringify(picked));
      certificateName();
      dialog.close();
    }, { class: "main" });
    const read = async () => {
      accept.disabled = true;
      list.replaceChildren(el("p", { class: "note", role: "status" }, "Se citesc certificatele…"));
      try {
        found = await call("GET", `/${app.firm.code}/filings/certificates`);
      } catch (error) {
        list.replaceChildren(el("p", { class: "bad", role: "alert" }, worded(error)));
        return;
      }
      const kept = chosenCertificate()?.id;
      const first = found.find((c) => c.valid && c.id === kept) ?? found.find((c) => c.valid);
      list.replaceChildren(...(found.length ? [el("fieldset", {}, el("legend", { class: "sr" }, "Certificate"), ...found.map((c, at) =>
        el("label", { class: "check" }, el("input", { type: "radio", name: "certificate", value: String(at), disabled: !c.valid, checked: c === first }),
          el("span", {}, el("strong", {}, c.name), el("span", { class: "note" }, `emis de ${c.issuer}`),
            el("span", { class: c.valid ? "note" : "bad" }, c.valid ? `valabil până la ${roDate(c.until)}` : `nu mai este valabil (până la ${roDate(c.until)})`)))))]
        : [el("p", {}, "Nu apare niciun certificat. Introduceți tokenul, verificați că driverul lui este instalat, apoi apăsați Actualizez lista.")]));
      accept.disabled = !first;
      list.querySelector("input:checked")?.focus();
    };
    const dialog = panel("Alegeți certificatul", el("p", { class: "note" }, PIN), list,
      el("div", { class: "bar" }, accept, button("Actualizez lista", read), button("Renunț", () => dialog.close())));
    dialog.addEventListener("close", () => resolve(picked));
    list.addEventListener("keydown", (event) => { if (event.key === "Enter") { event.preventDefault(); accept.click(); } });
    pinSaid = true;
    read();
  });
}

/** Said once, before the first thing that asks the token for its PIN. */
function pinNote() {
  if (pinSaid) return true;
  return new Promise((resolve) => {
    let go = false;
    const proceed = button("Continui", () => {
      go = pinSaid = true;
      dialog.close();
    }, { class: "main" });
    const dialog = panel("Certificatul", el("p", {}, PIN), el("div", { class: "bar" }, proceed, button("Renunț", () => dialog.close())));
    dialog.addEventListener("close", () => resolve(go));
    proceed.focus();
  });
}

/** "Alege certificatul"; where nothing can be signed, `without` says what to do. */
const chooserButton = (without) => button("Alege certificatul", async () => {
  if (!free()) return;
  if (!app.filings.flags.certificates) return without();
  await pickCertificate();
});

// --- The menu of a row --------------------------------------------------------------------

let menu = null;
function closeMenu() {
  menu?.remove();
  menu = null;
}
document.addEventListener("pointerdown", (event) => { if (menu && !menu.contains(event.target)) closeMenu(); }, true);
addEventListener("resize", closeMenu);

function rowMenu(row, x, y) {
  closeMenu();
  const { table } = view;
  const back = () => {
    closeMenu();
    table.focus({ preventScroll: true });
  };
  const item = (text, work) => button(text, async () => {
    back();
    await work();
  }, { role: "menuitem", tabindex: "-1" });
  menu = el("div", { class: "context-menu", role: "menu", popover: "manual", "aria-label": `Acțiuni pentru ${nameOf(row)}` },
    item("Actualizez starea", () => update([row])), item("Deschid fișierul", () => openFiles([row])), item("Deschid dosarul", () => showFolder(row)),
    item("Recipisa", () => receipts([row])), item("Pagina ANAF a recipisei", () => receiptPage(row)),
    ...(canSend(row) ? [item("Depun la ANAF", () => send([row]))] : []));
  const items = () => [...menu.children];
  menu.addEventListener("keydown", (event) => {
    const at = items().indexOf(document.activeElement);
    const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: -1 }[event.key];
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      // Escape of the screen would close its window.
      event.stopPropagation();
      back();
    } else if (to !== undefined) {
      event.preventDefault();
      items().at(to % items().length).focus();
    } else if (/^F\d/.test(event.key)) closeMenu();
  });
  menu.addEventListener("contextmenu", (event) => event.preventDefault());
  view.root.append(menu);
  menu.showPopover();
  const size = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(0, Math.min(x, innerWidth - size.width - 4))}px`;
  menu.style.top = `${Math.max(0, y + size.height < innerHeight ? y : y - size.height)}px`;
  items()[0].focus();
}

// --- Settings -----------------------------------------------------------------------------

async function settings() {
  const state = app.filings;
  const { admin } = app.user;
  const extra = admin ? (await api("GET", "/api/maintenance/filings-folder")).folder : state.extra;
  const folder = field("Dosarul societății", "folder", state.folder, { readonly: true });
  const other = field("Alt dosar urmărit", "extra", extra, admin ? {} : { readonly: true });
  const tick = (label, key) => {
    const node = check(label, key, preferences()[key]);
    node.querySelector("input").addEventListener("change", (event) => {
      savePreferences({ ...preferences(), [key]: event.target.checked });
      drawTable();
    });
    return node;
  };
  const dialog = panel("Setări",
    el("div", { class: "filing-setting" }, folder, button("Deschid dosarul", () => {
      const row = state.rows.find((r) => r.firm.code === app.firm.code && r.xml);
      if (!row) return say("Dosarul nu are încă declarații. Calea lui este scrisă alături.", true);
      return showFolder(row);
    })),
    el("div", { class: "filing-setting" }, other, admin ? button("Salvez dosarul", async () => {
      await api("PUT", "/api/maintenance/filings-folder", { folder: values(other).extra });
      dialog.close();
      await open("filings");
      say(values(other).extra ? "Dosarul urmărit a fost salvat" : "Nu se mai urmărește alt dosar");
    }) : null),
    el("p", { class: "note" }, "De exemplu dosarul în care un alt program scrie declarațiile; sunt luate cele cu codul fiscal al societăților de aici.",
      admin ? "" : " Numai un Admin îl poate schimba."),
    tick("Arăt coloana ID ghișeu", "filing_counter"),
    tick("Descarc singur recipisele în așteptare", "filing_receipts"),
    el("div", { class: "bar" }, button("DUKIntegrator…", async () => {
      if (!allowed("maintenance")) return say("Numai un Admin poate pregăti DUKIntegrator.", true);
      dialog.close();
      app.maintenanceTab = "general";
      await open("maintenance");
    }), button("Închid", () => dialog.close(), { class: "main" })));
  dialog.classList.add("filing-settings");
}

// --- The messages of SPV ------------------------------------------------------------------

/** ANAF writes a moment as digits, `202604101230`. */
const messageTime = (at) => (/^\d{12}/.test(at) ? `${at.slice(6, 8)}.${at.slice(4, 6)}.${at.slice(0, 4)} ${at.slice(8, 10)}:${at.slice(10, 12)}` : moment(at));

function messagesByHand() {
  const dialog = panel("Mesajele din SPV",
    el("p", {}, "Mesajele se citesc din program numai pe Windows, la calculatorul programului, cu tokenul introdus, când LibreConta este pornit ca program, nu ca serviciu."),
    el("p", {}, "De pe alt calculator deschideți SPV în browser, cu certificatul."),
    el("div", { class: "bar" }, button("Închid", () => dialog.close(), { class: "main" })));
}

async function fetchMessages(input) {
  const state = app.filings;
  if (!free()) return;
  if (!state.flags.certificates) return messagesByHand();
  const days = Number(input.value);
  if (!Number.isInteger(days) || days < 1) throw wrong(input, "Scrieți numărul de zile, cel puțin 1");
  const used = await certificate();
  if (!used || !(await pinNote())) return;
  const { win } = view.root;
  const list = await firms(state);
  const found = [];
  const said = [];
  for (const [at, firm] of list.entries()) {
    say(list.length > 1 ? `Se citesc mesajele: societatea ${at + 1} din ${list.length}, ${firm.name}…` : "Se citesc mesajele din SPV…");
    try {
      const answer = await call("POST", `/${firm.code}/filings/messages`, { certificate: used.id, days });
      found.push(...answer.messages.map((message) => ({ ...message, firm })));
      if (answer.note) said.push(state.all ? `${firm.name}: ${answer.note}` : answer.note);
    } catch (error) {
      if (!state.all) throw error;
      said.push(`${firm.name}: ${worded(error)}`);
    }
  }
  Object.assign(state, { messages: found.sort((a, b) => b.created.localeCompare(a.created)), said, days });
  say(found.length ? `${counted(found.length, "Un mesaj", "mesaje")} din SPV` : "Nu sunt mesaje");
  // A window that was closed meanwhile does not come back.
  if (!win.node.isConnected) return;
  state.redraw = true;
  await open("filings");
}

async function openMessage(message) {
  const used = await certificate();
  if (!used || !(await pinNote())) return;
  await showPdf(await call("POST", `/${message.firm.code}/filings/messages/${encodeURIComponent(message.id)}`, { certificate: used.id }));
}

function messagesPage(state) {
  const filters = el("div", { class: "bar" }, societyChoice(state),
    field("Zile", "days", String(state.days), { type: "number", min: "1", size: "4" }),
    el("label", {}, "Căutare", el("input", { type: "search", name: "search", value: state.search })));
  const table = grid([
    { title: "Data", show: (m) => messageTime(m.created), sort: (m) => m.created },
    { title: "Tip", show: (m) => m.kind },
    { title: "Detalii", show: (m) => m.details },
    ...(state.all ? [{ title: "Societatea", show: (m) => m.firm.name }] : []),
    { title: "Fișier", show: (m) => el("button", { type: "button", class: "file", "aria-label": `Deschid ${m.kind} din ${messageTime(m.created)}`,
      onclick: guarded(() => openMessage(m)) }, "Deschid") },
  ], state.messages ?? []);
  if (!state.messages?.length) {
    table.append(el("p", { class: "empty note" }, state.messages ? `Nu sunt mesaje în ultimele ${counted(state.days, "zi", "zile")}.`
      : "Apăsați „Actualizez mesajele”. Programul cere certificatul."));
  }
  const find = () => {
    const wanted = state.search.toLocaleLowerCase("ro");
    table.model.filter(wanted ? (row) => table.model.contains(row, wanted) : null);
  };
  filters.querySelector('[name="search"]').addEventListener("input", (event) => {
    state.search = event.target.value;
    find();
  });
  if (state.search) find();
  filters.addEventListener("change", guarded(async (event) => {
    if (event.target.name === "society") await changeSociety(event.target.value);
    else if (event.target.name === "days") state.days = Number(event.target.value) || 60;
  }));
  const days = filters.querySelector('[name="days"]');
  const chooser = chooserButton(messagesByHand);
  return {
    table, chooser,
    content: [filters, ...state.said.map((text) => el("p", { class: "note filing-said" }, text)), table],
    buttons: [button("Actualizez mesajele", () => fetchMessages(days)), chooser, button("Setări", settings)],
  };
}

// --- The screen ---------------------------------------------------------------------------

const societyChoice = (state) => choice("Societatea", "society", [["", `${app.firm.code} ${app.firm.name}`], ["all", "Toate societățile"]], state.all ? "all" : "");
async function changeSociety(value) {
  const state = app.filings;
  if (running) {
    view.root.querySelector('[name="society"]').value = state.all ? "all" : "";
    return say("Așteptați să se termine lucrul în curs.", true);
  }
  Object.assign(state, { all: value === "all", messages: null, said: [], error: "" });
  // Should the company not answer, no row of another one stays without its name.
  if (!state.all) state.rows = state.rows.filter((row) => row.firm.code === app.firm.code);
  state.ticked.clear();
  state.loads += 1;
  await load(state, true);
  state.redraw = true;
  await open("filings");
  view.root.querySelector('[name="society"]').focus();
}

function listPage(state) {
  const filters = el("div", { class: "bar" });
  const fill = () => {
    settle(state);
    const kinds = [...new Set(state.rows.map((row) => row.kind))].sort();
    const years = yearsOf(state);
    filters.replaceChildren(societyChoice(state),
      choice("An", "year", (years.length ? years : [state.year]).map((year) => [year, year]), state.year),
      choice("Luna", "month", [["", "toate"], ...monthNames.map((name, at) => [String(at + 1), name]), ["year", "anuale"]], state.month),
      choice("Declarația", "kind", [["", "toate"], ...kinds.map((kind) => [kind, kind])], state.kind),
      choice("Stare", "group", [["", "toate"], ["due", "de depus"], ["sent", "depuse"], ["problems", "cu probleme"]], state.group));
  };
  fill();
  filters.addEventListener("change", guarded(async (event) => {
    if (event.target.name === "society") return changeSociety(event.target.value);
    state[event.target.name] = event.target.value;
    drawTable();
  }));
  const made = makeTable(state);
  const stop = button("Opresc după aceasta", () => {
    if (running) running.stop = true;
    progress();
  });
  const line = el("div", { class: "filing-progress", hidden: true }, el("span", { role: "status" }), stop);
  const reason = el("p", { class: "filing-detail", hidden: true });
  const chooser = chooserButton(byHand);
  // A file that cannot be read has no row, so it is named here.
  const unread = (state.flags?.unread ?? []).map(({ file, why }) => `${file}: ${why}.`);
  return {
    ...made, progress: line, detail: reason, chooser,
    content: [filters, state.error ? el("p", { class: "bad", role: "alert" }, state.error) : null,
      unread.length ? el("p", { class: "filing-detail bad", role: "alert" }, unread.join("\n")) : null, line, made.table, reason],
    buttons: [
      button("Actualizare", async () => {
        if (running) return free();
        state.notes.clear();
        say("Se caută declarațiile în dosare…");
        await open("filings");
      }),
      button("Validez și semnez", () => validate(true)),
      button("Depun la ANAF", () => send(targets())),
      button("Recipisa", () => receipts(targets())),
      chooser,
      button("Setări", settings),
      button("Validez fără semnătură", () => validate(false)),
      button("Semnare în fereastra DUKIntegrator", toolWindow),
      button("Scriu ID-ul recipisei", () => writeNumbers(one())),
      button("Pagina ANAF a recipisei", () => receiptPage(one())),
      button("Deschid fișierul", () => openFiles(targets())),
      button("Deschid dosarul", () => showFolder(one())),
    ],
  };
}

function draw(root, state) {
  closeMenu();
  const tabs = el("div", { class: "bar" }, ...[["list", "Declarații"], ["spv", "SPV"]].map(([key, label]) => button(label, async () => {
    if (state.tab === key) return;
    state.tab = key;
    // What was done elsewhere is shown, without looking in the folders again.
    if (key === "list" && !running) await load(state, false);
    state.redraw = true;
    await open("filings");
  }, { "aria-pressed": String(key === state.tab) })));
  const spv = state.tab === "spv";
  const page = spv ? messagesPage(state) : listPage(state);
  const named = el("span", { class: "note filing-certificate" });
  view = { root, table: page.table, columns: page.columns, all: page.all, progress: page.progress, detail: page.detail, certificate: named };
  root.layout = spv ? "filingsSpv" : "filings";
  for (const node of page.buttons) node.dataset.own = "";
  show(root, "Declarații ANAF", tabs, el("div", { class: "bar" }, ...page.buttons), ...page.content);
  // "Mai multe" has the actions on declarations, not the tools of other tables.
  for (const tool of root.querySelectorAll(":scope > .strip .list > button:not([data-own])")) tool.remove();
  for (const list of root.querySelectorAll(":scope > .strip .list:empty")) list.parentElement.remove();
  const renew = [...root.querySelectorAll(":scope > .strip button.tool")].find((node) => node.textContent === "Actualizare");
  if (renew) renew.title = "Caută din nou declarațiile în dosare";
  page.chooser.before(named);
  certificateName();
  if (!spv) {
    headTick();
    detail();
    progress();
  }
}

async function filings(root) {
  const state = (app.filings ??= fresh());
  const again = state.redraw || running?.state === state;
  state.redraw = false;
  if (!again) {
    state.loads += 1;
    state.error = "";
    try {
      await load(state, true);
    } catch (error) {
      state.error = worded(error);
    }
  }
  draw(root, state);
  if (!again && preferences().filing_receipts) fetchWaiting(state, root.win);
}

export const filingsScreens = { filings };
