// "Din SAGA WEB": the open company begins with the lists, the balance and the stock that the service
// of SAGA WEB gives for a key. The reading goes on in the program, also with the window closed, and
// nothing is written before the user has seen what would come.
import { api } from "./auth.js";
import { panel } from "./common.js";
import { app, button, check, choose, counted, el, field, iso, money, refused, roDate, today, values, worded } from "./ui.js";

const EVERY = 1000;
const clock = (seconds) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
/** The day before the first day of a month. */
const dayBefore = (month) => {
  const [year, number] = month.split("-").map(Number);
  return roDate(iso(new Date(year, number - 1, 0)));
};
const list = (title, lines, kind = "") => (lines.length ? [el("h3", {}, title), el("ul", { class: "checks" }, ...lines.map((line) => el("li", { class: kind }, line)))] : []);

/** What would come over, or what came. */
function told(r, written) {
  const rows = r.lists.map((l) => el("tr", {}, el("th", { scope: "row" }, l.what), ...[l.read, l.added, l.known, l.refused].map((n) => el("td", {}, String(n)))));
  const day = roDate(r.end);
  return [
    el("table", { class: "came" }, el("thead", {}, el("tr", {}, ...["Ce vine", "Citite", written ? "Adăugate" : "De adăugat", "Sunt deja aici", "Nu pot veni"].map((title) => el("th", { scope: "col" }, title)))), el("tbody", {}, ...rows)),
    ...(r.accounts ? [el("p", { class: "good" }, `Soldurile de la ${day} sunt la fel ca în SAGA WEB: ${counted(r.accounts, "un cont", "conturi")}, total solduri debitoare ${money(r.debit)} lei.`)] : []),
    ...(r.stock && !r.stock_left && !r.stock_on_top ? [el("p", { class: "good" }, `Stocurile de la ${day} sunt la fel ca în SAGA WEB: ${counted(r.stock, "o poziție", "poziții")}, în valoare de ${money(r.stock_value)} lei.`)] : []),
    ...(r.stock_left ? [el("p", { class: "bad" }, `Din stocurile de la ${day} ${written ? "au venit" : "vin"} numai ${counted(r.stock, "o poziție", "poziții")}, în valoare de ${money(r.stock_value)} lei. ${r.stock_left === 1 ? "Una nu vine" : `${counted(r.stock_left, "o poziție", "poziții")} nu vin`}: motivele sunt mai jos.`)] : []),
    ...(r.stock_on_top ? [el("p", { class: "bad" }, `Stocurile de la ${day} (${counted(r.stock, "o poziție", "poziții")}, ${money(r.stock_value)} lei) se adaugă la mișcări care sunt deja aici, deci stocul nu va fi cel din SAGA WEB.`)] : []),
    ...list("De verificat", r.differs, "bad"),
    ...list("Nu pot veni", r.refused, "bad"),
    ...list("De știut", r.notes)];
}

function webPanel(firm) {
  const path = `/api/saga/web/${firm.code}`;
  const started = Boolean(app.start);
  const own = (app.sagaWeb ??= {})[firm.code] ??= { key: "", start: app.start ?? iso(today).slice(0, 7), balances: true, stock: true };
  const form = el("form", { class: "form" },
    field("Cheia de acces", "key", own.key, { type: "password", autocomplete: "new-password", size: "40", spellcheck: "false" }),
    field("Luna de începere", "start", own.start, { type: "month" }),
    check("Soldurile conturilor", "balances", own.balances && !started, { title: started ? "Preluarea datelor contabile este deja validată" : null }),
    check("Stocurile", "stock", own.stock));
  const day = el("p", { class: "note" });
  const slot = el("div", { class: "web-result", tabindex: "-1" });
  const words = el("p", { class: "working", role: "status" });
  // The time that is left changes each second, which nobody wants to hear read out.
  const left = el("p", { class: "note", "aria-live": "off" });
  const keyNote = el("div", { role: "status" });
  let state = null;
  let shown = "";
  let announced = "";
  let timer = 0;

  const keep = () => {
    Object.assign(own, values(form));
    // Another key was typed: the note about the one before says nothing about it.
    if (announced && own.key !== announced) { announced = ""; keyNote.replaceChildren(); }
    day.textContent = /^\d{4}-\d{2}$/.test(own.start) ? `Soldurile și stocurile sunt cele de la ${dayBefore(own.start)}. Închideți întâi luna aceea în SAGA WEB.` : "";
  };
  form.addEventListener("input", (e) => { own.typed ||= e.target.name === "key"; keep(); });
  form.addEventListener("change", keep);
  form.addEventListener("submit", (e) => { e.preventDefault(); if (!read.disabled) read.click(); });

  /** The service can give another key with any answer, and then only that one is good. */
  const newKey = (key) => {
    // What the user has typed since is not written over.
    if (!key || key === announced || own.typed) return;
    own.key = form.elements.key.value = announced = key;
    const copy = button("Copiez cheia nouă", async () => {
      const area = el("textarea", { class: "sr" }, key);
      dialog.append(area);
      area.select();
      await (navigator.clipboard?.writeText(key) ?? Promise.reject()).catch(() => document.execCommand("copy"));
      area.remove();
      copy.textContent = "Copiată";
    });
    keyNote.replaceChildren(el("p", {}, "SAGA WEB a schimbat cheia, iar cea veche nu mai este bună. Cea nouă este acum în câmp. Dacă o folosiți și în alt program, puneți-o și acolo."), copy);
  };

  const draw = () => {
    const runs = Boolean(state?.runs);
    newKey(state?.key);
    for (const input of form.querySelectorAll("input, button")) input.disabled = runs || input.name === "balances" && started;
    read.disabled = runs;
    const waits = runs && (state.wait ?? null) !== null;
    stop.hidden = !runs || state.stops;
    look.hidden = !state?.ready;
    take.hidden = !state?.report;
    // One main button: first the reading, then the writing.
    read.classList.toggle("main", !state?.report);
    const step = !runs ? (state?.report ? "Citirea s-a terminat. Nu s-a scris încă nimic." : "")
      : state.stops ? "Se oprește, după ce răspunde SAGA WEB…"
        : waits ? `SAGA WEB cere o pauză înainte de a da ${state.step}.` : `Se citește: ${state.step || "începe"}…`;
    if (words.textContent !== step) words.textContent = step;
    left.hidden = !runs;
    left.textContent = waits ? `SAGA WEB dă balanța și stocurile o singură dată la 10 minute. Mai sunt ${clock(state.wait)}. Puteți închide fereastra între timp.`
      : "Citirea merge mai departe și dacă închideți fereastra. Ce a venit așteaptă o oră.";
    // The report stays as it is while the user reads it.
    const now = JSON.stringify([state?.report, state?.problem]);
    if (now === shown) return;
    shown = now;
    slot.replaceChildren(...(state?.problem ? [el("p", { class: "bad pre", role: "alert" }, state.problem)] : []),
      ...(state?.report ? told(state.report, false) : []));
  };

  /** Asks how far the reading is, until it ends or the window closes. */
  const follow = () => {
    clearTimeout(timer);
    if (!state?.runs || !dialog.isConnected) return;
    timer = setTimeout(async () => {
      const next = await api("GET", path).catch((error) => ({ ...state, problem: worded(error) }));
      if (!dialog.isConnected) return;
      state = next;
      draw();
      follow();
    }, EVERY);
  };
  /** Asks the program for something, and shows what it says. */
  const go = (method, more = "", body = undefined) => async () => {
    try {
      state = await api(method, path + more, body);
    } catch (error) {
      if (error !== refused) state = { ...state, runs: false, problem: worded(error) };
    }
    draw();
    follow();
  };

  const read = button("_Citesc din SAGA WEB", async () => {
    keep();
    own.typed = false;
    state = null;
    await go("POST", "", { key: own.key, start: own.start, balances: own.balances, stock: own.stock })();
  }, { class: "main" });
  const stop = button("_Opresc citirea", go("DELETE"), { hidden: true });
  const look = button("_Verific din nou", go("POST", "/look", {}), { hidden: true, title: "Verifică din nou datele citite deja, după ce ați îndreptat ceva aici. SAGA WEB nu este întrebat" });
  const take = button("Scriu în _societate", async () => {
    let report;
    try {
      report = await api("POST", `${path}/take`, {});
    } catch (error) {
      if (error !== refused) state = { ...state, problem: worded(error) };
      return draw();
    }
    state = null;
    draw();
    slot.replaceChildren(el("p", { class: "good" }, `Datele sunt în societate. Cum era înainte este în arhiva ${report.archive}.`), ...told(report, true),
      el("p", {}, "Dacă nu mai aveți nevoie de cheie, ștergeți-o sau înlocuiți-o în SAGA WEB."));
    slot.focus();
    app.changes += 1;
    await choose(app.firm);
  }, { class: "main", hidden: true });

  const dialog = panel(`Din SAGA WEB: ${firm.code} ${firm.name}`,
    el("p", { class: "note" }, `În SAGA WEB alegeți Utilizatori, „Integrare API”, „Generează cheie de acces”. Codul fiscal de acolo trebuie să fie al acestei societăți: ${firm.tax_code}. LibreConta nu scrie cheia în niciun fișier.`),
    form, day, keyNote, words, left, slot,
    el("div", { class: "bar" }, read, stop, look, take, button("Închid", () => dialog.close())));
  dialog.classList.add("for-web");
  dialog.addEventListener("close", () => clearTimeout(timer));
  keep();
  go("GET")();
  form.elements.key.focus();
}

/** The part of the takeover window that speaks of SAGA WEB. */
export function fromWeb(firm) {
  return el("section", { class: "from-web", "aria-label": "Din SAGA WEB" }, el("h2", {}, "Din SAGA WEB"),
    el("p", { class: "note" }, "Cu tot istoricul: faceți în SAGA WEB o arhivă, descărcați-o pe calculatorul pe care rulează programul și alegeți-o mai sus, ca pe orice arhivă ZIP."),
    el("p", { class: "note" }, "Fără arhivă: cu o cheie de acces vin terții, articolele, gestiunile, soldurile și stocurile de la începutul unei luni. Facturile, plățile, imobilizările și salariile nu vin pe calea aceasta."),
    el("p", { class: "note" }, "Nicio cale nu a fost încercată încă cu o societate reală din SAGA WEB. Comparați rezultatul cu cel de acolo."),
    el("div", { class: "bar" }, button("Citesc cu o cheie de acces...", () => webPanel(firm), { disabled: !firm }),
      firm ? null : el("span", { class: "note" }, "Deschideți întâi societatea în care vin datele. Dacă nu este aici, faceți-o în „Configurare societăți”, cu același cod fiscal.")));
}
