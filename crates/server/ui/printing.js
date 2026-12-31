// Printing: the page setup with its headers and footers, the print dialog with its preview,
// and an e-mail: through the server of the company, else a draft with the table attached.
// common.js and this module use each other's functions, so nothing here runs on loading.
import { panel } from "./common.js";
import { preferences, savePreferences } from "./general.js";
import { copied, toPrinter } from "./panel.js";
import { download, formats } from "./export.js";
import { mailState, sendWindow } from "./mail.js";
import { $, app, book, button, check, choice, el, field, hooks, say, values } from "./ui.js";

/** A text inside a CSS string. */
const quoted = (text) => `"${text.replace(/[\\"\n\r]/g, (c) => `\\${c.charCodeAt(0).toString(16)} `)}"`;

const page = new CSSStyleSheet();
document.adoptedStyleSheets = [...document.adoptedStyleSheets, page];

/** The rules of the printed page: size, margins and what stands in them. */
export function pageRules() {
  // A preprinted form is placed from the corner of the paper.
  if (document.querySelector("body > .sheet .preprinted.whole")) return "@page { size: A4 portrait; margin: 0; }";
  // A form of an invoice can ask for half a page, and a report of many columns for a wide one.
  const half = document.querySelector("body > .sheet .paper.a5") !== null;
  const wide = document.querySelector("body > .sheet .paper.landscape") !== null;
  const s = app.print?.settings;
  if (!s || !app.firm) {
    if (half) return "@page { size: A5 landscape; margin: 8mm; }";
    return wide ? "@page { size: A4 landscape; }" : "";
  }
  const stamp = app.options?.print_time ? `Tipărit la ${new Date().toLocaleString("ro-RO")}` : "";
  const number = s.page_numbers ? '"Pagina " counter(page) " din " counter(pages)' : '""';
  const corner = stamp && s.page_numbers ? `${quoted(`${stamp} | `)} ${number}` : stamp ? quoted(stamp) : number;
  const small = "font: 8pt system-ui, sans-serif;";
  const size = half ? "A5 landscape" : `A4 ${wide || s.landscape ? "landscape" : "portrait"}`;
  return `@page { size: ${size}; margin: ${Number(s.margin)}mm;
    @top-left { content: ${quoted(s.header)}; ${small} }
    @bottom-left { content: ${quoted(s.footer)}; ${small} }
    @bottom-right { content: ${corner}; ${small} } }
  @media print { body { font-size: ${Number(s.font_size)}pt !important; } }`;
}
window.addEventListener("beforeprint", () => page.replaceSync(pageRules()));

export async function loadPrintSettings() {
  if (!app.firm || app.firm.blocked) return;
  app.print = { code: app.firm.code, settings: await book("GET", "/print-settings") };
}
/** After a screen shows: the page setup of the chosen company, read once. The message of
 * the operation that opened the screen stays. */
export function printSetup() {
  if (app.firm && app.print?.code !== app.firm.code) loadPrintSettings().catch((error) => say(error.message, true));
}

function pageSetup() {
  const s = app.print.settings;
  const accounts = el("textarea", { name: "accounts", rows: "3", "aria-label": "Alte conturi bancare" });
  accounts.value = s.accounts;
  const form = el("form", { class: "form" },
    field("Antet de pagină", "header", s.header, { maxlength: 300 }),
    field("Subsol de pagină", "footer", s.footer, { maxlength: 300 }),
    check("Pagina pe lat (landscape)", "landscape", s.landscape),
    check("Număr de pagină", "page_numbers", s.page_numbers),
    field("Mărimea literei (6-16 puncte)", "font_size", s.font_size, { inputmode: "numeric" }),
    field("Margine (5-30 mm)", "margin", s.margin, { inputmode: "numeric" }),
    field("Mențiune pe factură", "invoice_note", s.invoice_note, { maxlength: 300 }),
    choice("Vânzările cu regimul marjei (tip H) sunt de", "margin_goods", [["", "bunuri second-hand"], ["art", "opere de artă"], ["antiques", "obiecte de colecție și antichități"]], s.margin_goods),
    choice("Firma neplătitoare de TVA este", "no_vat_reason", [["", "întreprindere mică (art. 310)"], ["exempt", "cu operațiuni scutite (art. 292)"]], s.no_vat_reason),
    el("label", {}, "Alte conturi bancare pentru facturi (câte unul pe rând)", accounts));
  const dialog = panel("Setări de tipărire", form, el("div", { class: "bar" },
    button("_Salvez", async () => {
      const v = values(form);
      await book("PUT", "/print-settings", { ...v, accounts: accounts.value });
      await loadPrintSettings();
      dialog.close();
      say("Setările de tipărire au fost salvate");
    }, { class: "main" }),
    button("Închid", () => dialog.close())));
}

/** The content of the screen without what only serves the typing. */
function paper(title) {
  for (const node of $("screen").querySelectorAll(".grid")) node.model?.whole();
  const copy = $("screen").cloneNode(true);
  for (const node of copy.querySelectorAll(".bar, .form, .tools, .strip, .foot, .locate, .filler, .grip, input[type=search], fieldset")) node.remove();
  // On paper the totals follow the last line.
  for (const line of copy.querySelectorAll("tfoot > .total")) line.closest("table").tBodies[0].append(line);
  const heading = copy.querySelector("h1");
  if (heading) heading.textContent = title;
  return [...copy.childNodes];
}

// The head of the reference program's paper: the company, its fiscal code and its number in the trade register.
const firmLine = () => el("p", {}, app.firm ? [app.firm.name, app.firm.tax_code && `cod fiscal ${app.firm.tax_code}`, app.firm.trade_register && `r.c. ${app.firm.trade_register}`].filter(Boolean).join(", ") : "");

/** The tables of the printed content as `{ titles, numeric, rows }`: the first one, and under it
 * those with the same columns, as a report cut in groups has them. */
function tableOf(root) {
  const [first, ...rest] = [...root.querySelectorAll("table")].map((table) => {
    const head = [...table.querySelectorAll("thead tr:last-child th")];
    return {
      titles: head.map((th) => th.textContent),
      numeric: head.map((th) => th.classList.contains("num")),
      rows: [...table.querySelectorAll("tbody tr")].map((tr) => [...tr.children].map((td) => td.textContent)),
    };
  });
  if (!first) return null;
  for (const next of rest) {
    if (next.titles.join("\n") === first.titles.join("\n")) first.rows.push(...next.rows);
  }
  return first;
}

export const base64 = async (blob) => {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let text = "";
  for (let at = 0; at < bytes.length; at += 0x8000) text += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(text).replace(/.{76}/g, "$&\r\n");
};
const word = (text) => `=?UTF-8?B?${btoa(String.fromCharCode(...new TextEncoder().encode(text)))}?=`;

/** A draft that the mail program of the user opens, with the table attached. */
export async function draft(to, subject, text, name, blob) {
  const line = (value) => value.replace(/[\r\n]+/g, " ").trim();
  const boundary = "libreconta-mesaj";
  const message = [
    `To: ${line(to).replace(/[^\x20-\x7e]/g, "")}`,
    `Subject: ${word(line(subject))}`,
    "X-Unsent: 1",
    "MIME-Version: 1.0",
    `Content-Type: multipart/mixed; boundary="${boundary}"`,
    "",
    `--${boundary}`,
    "Content-Type: text/plain; charset=utf-8",
    "Content-Transfer-Encoding: base64",
    "",
    await base64(new Blob([text])),
    `--${boundary}`,
    "Content-Type: application/octet-stream",
    "Content-Transfer-Encoding: base64",
    `Content-Disposition: attachment; filename="${name}"`,
    "",
    await base64(blob),
    `--${boundary}--`,
    "",
  ].join("\r\n");
  download(new Blob([message], { type: "message/rfc822" }), "mesaj.eml");
}

export const fileName = (title) => title.toLocaleLowerCase("ro").normalize("NFD").replace(/\p{M}/gu, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) || "situatie";

async function emailDialog(title, content) {
  const data = tableOf(content);
  // The configured server goes before the mail program of the user.
  if ((await mailState()).report) return sendWindow(title, content, data);
  if (!data) return say("Nu există un tabel de trimis", true);
  const form = el("form", { class: "form" },
    field("Către", "to", app.mailTo ?? "", { type: "email" }),
    field("Subiect", "subject", `${title} - ${app.firm?.name ?? ""}`),
    field("Mesaj", "text", "Vă trimit atașat situația."));
  const dialog = panel("Trimitere pe e-mail", el("p", { class: "note" }, "Se salvează un mesaj (.eml) cu fișierul Excel atașat. Deschideți-l cu programul de e-mail și apăsați Trimitere."), form,
    el("div", { class: "bar" }, button("Pregătesc mesajul", async () => {
      const v = values(form);
      await draft(v.to, v.subject, v.text, `${fileName(title)}.xlsx`, formats.xlsx[1](data));
      dialog.close();
    }, { class: "main" }), button("Închid", () => dialog.close())));
}

// The printer of the browser, for the screen as it stands.
const printer = window.print.bind(window);

/** The screen itself to the printer, under the title of the print window. */
function screenToPrinter(title) {
  const heading = $("screen").querySelector("h1");
  const kept = heading?.textContent;
  if (heading) {
    heading.textContent = title;
    addEventListener("afterprint", () => { heading.textContent = kept; }, { once: true });
  }
  printer();
}

/** The reference program's print window: the pages as they will be printed, with their title and the number of
 * copies, before the printer, a PDF, an Excel file or a message. A page that is not the screen
 * itself comes from `pages`; `screen` prints the screen as it stands. */
export function preview(title, pages = () => [firmLine(), ...paper(title)], screen = null, setup = {}) {
  const sheet = el("div", { class: "paper" }, ...pages());
  const headings = [...sheet.querySelectorAll("h1, input.doc-title")];
  const read = (node) => (node.matches("input") ? node.value : node.textContent);
  const written = headings[0] ? read(headings[0]) : title;
  // A report of several pages has its title on each.
  const titled = headings.filter((node) => read(node) === written);
  const options = el("div", { class: "bar" },
    ...(headings.length ? [field("Titlu", "title", written, { size: "48" })] : []),
    field("Copii", "copies", String(setup.copies ?? 1), { type: "number", min: "1", max: "99" }),
    check("Fereastra aceasta apare la tipărire", "window", preferences().print_window, {
      onchange: (event) => savePreferences({ ...preferences(), print_window: event.target.checked }),
    }));
  const chosen = () => values(options).title || written;
  options.addEventListener("input", () => {
    for (const node of titled) {
      if (node.matches("input")) node.value = chosen(); else node.textContent = chosen();
    }
  });
  let zoom = 1;
  const scale = (factor) => () => {
    zoom = Math.min(2, Math.max(0.5, zoom * factor));
    sheet.style.zoom = String(zoom);
  };
  const send = async (pdf) => {
    const name = chosen();
    const copies = Math.min(99, Math.max(1, Math.trunc(Number(values(options).copies)) || 1));
    if (pdf) {
      // The browser makes the file and takes its name from the title of the page.
      const kept = document.title;
      document.title = fileName(name);
      addEventListener("afterprint", () => { document.title = kept; }, { once: true });
      say("În fereastra de tipărire alegeți „Salvare ca PDF”");
    }
    if (screen && copies === 1) {
      dialog.close();
      return screen(name);
    }
    const content = copied([...sheet.childNodes].map((node) => node.cloneNode(true)), copies);
    // Pictures must be there before the pages go to the printer.
    await Promise.all(content.flatMap((node) => [...(node.querySelectorAll?.("img") ?? [])]).map((image) => image.decode().catch(() => {})));
    dialog.close();
    toPrinter(...content);
  };
  const dialog = el("dialog", { class: "preview", "aria-label": "Previzualizare", onclose: () => dialog.remove() },
    el("div", { class: "bar" },
      button("Micșorez", scale(1 / 1.2)), button("Măresc", scale(1.2)),
      button("Tipăresc", () => send(false), { class: "main", autofocus: true }),
      button("PDF", () => send(true)),
      button("Export Excel", () => {
        const data = tableOf(sheet);
        if (!data) return say("Nu există un tabel de exportat", true);
        download(formats.xlsx[1](data), `${fileName(chosen())}.xlsx`);
      }),
      button("E-mail", () => emailDialog(chosen(), sheet)),
      ...(app.firm ? [button("Setări de tipărire", async () => { await loadPrintSettings(); pageSetup(); })] : []),
      button("Închid", () => dialog.close())),
    options, sheet);
  document.body.append(dialog);
  dialog.showModal();
}

// The print window stands before every printout, unless the options of this browser say else.
// What `panel.js` prints comes through the hook, and the screens come through `print()`.
hooks.printWindow = (content, setup) => {
  if (!preferences().print_window) return false;
  preview("Situație", () => content, null, setup);
  return true;
};
window.print = () => {
  if (document.body.classList.contains("printing") || !preferences().print_window || !$("screen")) return printer();
  const heading = $("screen").querySelector("h1")?.textContent ?? "Situație";
  preview(heading, () => [firmLine(), ...paper(heading)], screenToPrinter);
};

export function printDialog() {
  const heading = $("screen").querySelector("h1")?.textContent ?? "Situație";
  const form = el("form", { class: "form" }, field("Titlu", "title", heading));
  const title = () => values(form).title || heading;
  form.addEventListener("submit", (e) => e.preventDefault());
  const dialog = panel("Tipărire", form, el("div", { class: "bar" },
    button("Previzualizare", () => { const chosen = title(); dialog.close(); preview(chosen); }, { class: "main" }),
    button("Tipăresc direct", () => { const chosen = title(); dialog.close(); toPrinter(firmLine(), ...paper(chosen)); }),
    button("E-mail", () => emailDialog(title(), el("div", {}, ...paper(title())))),
    ...(app.firm ? [button("Setări de tipărire", async () => { await loadPrintSettings(); dialog.close(); pageSetup(); })] : []),
    button("Renunț", () => dialog.close())));
}
