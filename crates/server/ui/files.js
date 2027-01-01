// Saving a generated file, its check with the tool of ANAF, and the typed fields of declarations.
import { api } from "./auth.js";
import { allowed, app, book, button, check, choice, el, field, open, say, values } from "./ui.js";
import { preferences } from "./general.js";
import { keepFile } from "./saving.js";

const keep = (name, content, type) => keepFile(new Blob([content], { type }), name);

/** Offers a generated text file for saving. */
export function download(file) {
  keep(file.name, file.xml, "application/xml");
  say(`Fișier generat: ${file.name}`);
}

/** Gives the declaration to DUKIntegrator of ANAF, on the computer of the program. */
const toTool = (path, file, pdf = false) => book("POST", `/${path}`, { name: file.name, xml: file.xml, archive: file.archive ?? "", pdf });

const sign = async (file) => { await toTool("declaration-sign", file); say("Se deschid DUKIntegrator, cu declarația aleasă, și dosarul în care apare PDF-ul semnat"); };

/** What the tool said, in a small window, and what can be done with the file next. */
function verdict(file, answer) {
  document.querySelector("dialog.verdict")?.remove();
  const leave = () => dialog.remove();
  const by = answer.validator ? `Validator ANAF ${answer.validator}${answer.looked ? `, versiune căutată la ANAF pe ${answer.looked}` : ""}.` : "";
  const dialog = el("dialog", { class: "panel verdict", onclose: leave },
    el("h2", {}, `Verificare DUKIntegrator: ${file.name}`),
    el("p", { class: answer.accepted ? "" : "bad" }, answer.accepted ? (answer.remarks ? "Declarația se poate depune. Are atenționări:" : "Declarația este corectă, fără atenționări.") : "Declarația are erori și nu se poate depune:"),
    ...(answer.remarks ? [el("pre", {}, answer.remarks)] : []),
    ...(by ? [el("p", { class: "note" }, by)] : []),
    ...(answer.newer ? [el("p", { class: "bad" }, `ANAF are un validator mai nou, ${answer.newer}, care nu a putut fi descărcat. Verificați din nou înainte de depunere.`)] : []),
    el("div", { class: "bar" },
      ...(answer.accepted ? [...(answer.pdf ? [] : [button("Generare PDF", async () => { leave(); await makePdf(file); })]),
        ...(answer.window ? [button("Semnare în DUKIntegrator", () => sign(file))] : []),
        ...(allowed("filings") ? [button("Declarații ANAF", async () => { leave(); await open("filings"); })] : [])] : []),
      button("Închid", leave, { class: "main" })));
  document.body.append(dialog);
  dialog.showModal();
}

const TOOL = "/api/maintenance/anaf-tool";
/** The kind of a declaration, by the name of its schema; that of 112 has none in it. */
const kindOf = (file) => {
  if (file.kind) return file.kind;
  const kind = /mfp:anaf:dgti:(\w+)/.exec(file.xml)?.[1] ?? "";
  return kind === "declaratie_unica" ? "D112" : kind.toUpperCase();
};
const megabytes = (bytes) => (bytes / 1e6).toLocaleString("ro-RO", { maximumFractionDigits: 1, minimumFractionDigits: 1 });

/** Asks how far the work is until it ends or `enough` says so. Null when the place was left. */
export async function followTool(bar, line, enough = () => false) {
  for (;;) {
    const state = await api("GET", TOOL);
    if (!line.isConnected) return null;
    const { running, what, done, whole } = state.progress;
    if (enough(state) || !running) return state;
    line.textContent = `Se descarcă: ${what || "…"}${whole ? `, ${megabytes(done)} din ${megabytes(whole)} MB` : ""}`;
    if (whole) [bar.max, bar.value] = [whole, done];
    else bar.removeAttribute("value");
    await new Promise((resolve) => setTimeout(resolve, 700));
  }
}

let refused = false;
/** Offers to get the tool, and goes on with `next` when it can check this declaration. */
function offerTool(file, next) {
  const kind = kindOf(file);
  const leave = () => { refused = true; dialog.remove(); };
  const bar = el("progress", { hidden: true });
  const line = el("p", { class: "note", role: "status" }, "Durează câteva minute, o singură dată. Declarația nu pleacă de pe calculator.");
  const start = button("Pregătesc DUKIntegrator", async () => {
    start.disabled = true;
    bar.hidden = false;
    later.textContent = "Continui fără să aștept";
    line.classList.remove("bad");
    const has = (state) => state.own && kind in state.validators;
    let ready = false;
    try {
      await api("POST", `${TOOL}/prepare`, { kind });
      const state = await followTool(bar, line, (now) => has(now) || now.progress.late.includes(kind));
      if (!state) return;
      ready = has(state);
      line.textContent = state.progress.error || `Declarația ${kind} nu a venit de la ANAF. Reluați.`;
    } catch (error) {
      line.textContent = error.message;
    }
    if (ready) {
      dialog.remove();
      return next();
    }
    line.classList.add("bad");
    bar.hidden = true;
    later.textContent = "Nu acum";
    start.disabled = false;
  }, { class: "main" });
  const later = button("Nu acum", leave);
  const dialog = el("dialog", { class: "panel offer", onclose: leave },
    el("h2", {}, "Declarația nu a fost verificată"),
    el("p", {}, "DUKIntegrator este programul gratuit al ANAF care verifică declarațiile, face PDF-ul oficial și le semnează. LibreConta îl aduce de la ANAF, împreună cu un Java numai pentru el, cam 80 MB. Nu aveți nimic de instalat."),
    bar, line,
    el("div", { class: "bar" }, start,
      button("Am deja DUKIntegrator", async () => { dialog.remove(); await open("maintenance"); }),
      later));
  document.body.append(dialog);
  dialog.showModal();
}

/** Without the tool an Admin can get it here; the others are told whom to ask. */
export function withoutTool(file, next, wanted) {
  if (app.user.admin && (wanted || !refused)) return offerTool(file, next);
  say(`${wanted ? "PDF-ul oficial cere DUKIntegrator" : `Fișier generat: ${file.name}. Nu a fost verificat`}: un Admin îl pregătește în Administrare, Întreținere BD, General`, wanted);
}

async function checkXml(file) {
  say("Se verifică declarația…");
  const answer = await toTool("declaration-check", file);
  if (!answer.tool) return withoutTool(file, () => checkXml(file), false);
  verdict(file, answer);
  // A clean one goes on to its signature by itself.
  if (answer.accepted && !answer.remarks && answer.window && preferences().sign_after) await sign(file);
}

async function makePdf(file) {
  say("Se generează fișierul PDF…");
  const answer = await toTool("declaration-check", file, true);
  if (!answer.tool) return withoutTool(file, () => makePdf(file), true);
  if (answer.pdf) {
    keep(file.name.replace(/\.xml$/, ".pdf"), Uint8Array.from(atob(answer.pdf), (c) => c.charCodeAt(0)), "application/pdf");
    say(`Fișier generat: ${file.name.replace(/\.xml$/, ".pdf")}`);
  }
  verdict(file, answer);
}

/** The two buttons of a declaration: the XML, checked when the tool is there, and the PDF. */
export const declarationButtons = (make, { label = "Generare XML", pdf = "Generare PDF", ...options } = {}) => [
  button(label, async () => {
    const file = await make();
    if (!file) return;
    download(file);
    await checkXml(file);
  }, options),
  button(pdf, async () => { const file = await make(); if (file) await makePdf(file); }),
];

/**
 * A form of typed fields, saved under a declaration and a period (`-` for all periods).
 * Each entry is `[name, label, options]`; `options` makes a list, `"check"` a tick.
 */
export function fieldsForm(title, form, period, list, saved, reload) {
  const node = el("form", { class: "form" });
  node.append(...list.map(([name, label, options]) => {
    if (options === "check") return check(label, name, saved[name] === "1");
    if (options) return choice(label, name, options, saved[name] ?? "");
    return field(label, name, saved[name] ?? "");
  }));
  node.append(el("div", { class: "bar" }, button(`Salvez ${title}`, async () => {
    const read = values(node);
    const body = Object.fromEntries(list.map(([name, , options]) =>
      [name, options === "check" ? (read[name] ? "1" : "0") : read[name]]));
    await book("PUT", `/declarations/${form}/${period}`, body);
    await reload();
    say("Salvat");
  })));
  return node;
}

export const declarantForm = (saved, reload) => {
  const node = el("form", { class: "form" },
    ...[["last_name", "Nume declarant"], ["first_name", "Prenume declarant"], ["function", "Funcția"], ["phone", "Telefon"], ["email", "E-mail"]]
      .map(([key, label]) => field(label, key, saved[key] ?? "")));
  node.append(el("div", { class: "bar" }, button("Salvez declarantul", async () => {
    await book("PUT", "/declarant", values(node));
    await reload();
    say("Salvat");
  })));
  return node;
};
