// Saving a generated file, its check with the tool of ANAF, and the typed fields of declarations.
import { book, button, check, choice, el, field, say, values } from "./ui.js";
import { keepFile } from "./saving.js";

const keep = (name, content, type) => keepFile(new Blob([content], { type }), name);

/** Offers a generated text file for saving. */
export function download(file) {
  keep(file.name, file.xml, "application/xml");
  say(`Fișier generat: ${file.name}`);
}

/** Gives the declaration to DUKIntegrator of ANAF, on the computer of the program. */
const toTool = (path, file, pdf = false) => book("POST", `/${path}`, { name: file.name, xml: file.xml, archive: file.archive ?? "", pdf });

/** What the tool said, in a small window, and what can be done with the file next. */
function verdict(file, answer) {
  document.querySelector("dialog.verdict")?.remove();
  const leave = () => dialog.remove();
  const dialog = el("dialog", { class: "panel verdict", onclose: leave },
    el("h2", {}, `Verificare DUKIntegrator: ${file.name}`),
    el("p", { class: answer.accepted ? "" : "bad" }, answer.accepted ? (answer.remarks ? "Declarația se poate depune. Are atenționări:" : "Declarația este corectă, fără atenționări.") : "Declarația are erori și nu se poate depune:"),
    ...(answer.remarks ? [el("pre", {}, answer.remarks)] : []),
    el("div", { class: "bar" },
      ...(answer.accepted ? [...(answer.pdf ? [] : [button("Generare PDF", async () => { leave(); await makePdf(file); })]),
        button("Semnare în DUKIntegrator", async () => { await toTool("declaration-sign", file); say("Se deschide DUKIntegrator"); })] : []),
      button("Închid", leave, { class: "main" })));
  document.body.append(dialog);
  dialog.showModal();
}

async function makePdf(file) {
  say("Se generează fișierul PDF…");
  const answer = await toTool("declaration-check", file, true);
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
    const answer = await toTool("declaration-check", file);
    if (answer.tool) verdict(file, answer);
    else say(`Fișier generat: ${file.name}. Nu a fost verificat: alegeți dosarul DUKIntegrator în Întreținere BD, General`);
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
