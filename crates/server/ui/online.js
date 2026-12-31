// The online services: the register of VAT payers of ANAF, the source of exchange rates,
// the online shops, the courier statement and the payment links. Each is off until an Admin
// turns it on; the screens say what leaves the computer.
import { restricted } from "./hover.js";
import { table } from "./panel.js";
import { app, ask, book, button, check, choice, el, field, guarded, open, query, roDate, say, values, newDate } from "./ui.js";

/* The register of VAT payers. It works while the connection with ANAF is on. */

export const onlyTheCode = "La ANAF se trimite numai codul fiscal.";

/**
 * The register about a typed Romanian fiscal code, when the company is connected. Null when
 * nothing was asked. A failure does not stop the typing.
 */
export async function fetchByCode(code, country = "RO") {
  if (restricted() || !/^(RO\s?)?\d{2,10}$/i.test(code.trim()) || !["", "RO"].includes(country.trim().toUpperCase())) return null;
  try {
    const answer = await book("POST", "/partner-lookup", { tax_code: code.trim() });
    if (answer && !answer.register) say("ANAF nu cunoaște acest cod fiscal", true);
    return answer;
  } catch (error) {
    say(error.message, true);
    return null;
  }
}

/** Fills the empty fields of a form of a new partner from the register. True when it did. */
export async function fillFromRegister(form) {
  const input = (name) => form.querySelector(`[name=${name}]`);
  const answer = await fetchByCode(input("tax_code").value, input("country")?.value ?? "");
  if (!answer?.register) return false;
  input("tax_code").value = answer.tax_code;
  for (const name of ["name", "address", "city", "county", "trade_register"]) {
    const node = input(name);
    if (node && !node.value.trim()) node.value = answer.register[name] ?? "";
  }
  say(`Date preluate de la ANAF. ${onlyTheCode}`);
  return true;
}

/** Records the check of a partner that was just added with data of the register. */
export async function recordCheck(side, partner) {
  try {
    return (await book("POST", `/partner-verification/${side}/${partner.id}`, {})).partner ?? partner;
  } catch (error) {
    say(error.message, true);
    return partner;
  }
}

/** Warns when the supplier of a purchase was never checked. */
export async function supplierWarning(partner) {
  if (!partner || restricted()) return;
  // A user without the right of the purchases gets no warning.
  const found = await book("GET", `/partner-warning${query({ partner })}`).catch(() => null);
  if (found?.warning) say(found.warning, true);
}

/** The columns of the last check, shown once a partner was checked. */
export async function checkColumns(kind) {
  if (restricted()) return [];
  const checks = await book("GET", `/partner-checks/${kind}`).catch(() => []);
  if (!checks.length) return [];
  const of = new Map(checks.map((c) => [c.partner, c]));
  const vat = (c) => (!c ? "" : !c.known ? "necunoscut la ANAF" : `${c.vat ? "plătitor" : "neplătitor"}${c.cash_vat ? ", la încasare" : ""}${c.inactive ? ", INACTIV" : ""}`);
  return [
    { title: "TVA (ANAF)", show: (p) => vat(of.get(p.id)) },
    { title: "Verificat la", show: (p) => (of.has(p.id) ? roDate(of.get(p.id).date) : ""), sort: (p) => of.get(p.id)?.date ?? "" },
  ];
}

const outcomes = { verified: "verificat", unknown: "necunoscut", skipped: "omis", failed: "eroare" };

/** "Verificare toți", the button and the place of its answer: one request of at most 100 partners at a time, with how far it got. */
export function verifyAllBar(kind, label) {
  if (restricted()) return [];
  const results = el("div", { class: "verified", "data-kind": kind });
  // The screen may be drawn again while the result waits.
  const slot = () => document.querySelector(`#screen .verified[data-kind="${kind}"]`);
  const all = button(label, async () => {
    const progress = el("p", { class: "note", role: "status" }, "Verificare în curs…");
    const rows = [];
    results.replaceChildren(progress);
    let after = 0;
    while (after !== null) {
      // The server keeps the pause that ANAF asks for between two requests.
      const step = await book("POST", `/partner-checks/${kind}`, { after });
      rows.push(...step.results);
      after = step.next;
      progress.textContent = `Verificați ${rows.length} din ${rows.length + step.left}.`;
    }
    const count = (outcome) => rows.filter((r) => r.outcome === outcome).length;
    const summary = `Verificați: ${count("verified")}, necunoscuți: ${count("unknown")}, omiși: ${count("skipped")}, erori: ${count("failed")}.`;
    const done = el("div", {}, el("h2", {}, "Rezultatul verificării"), el("p", { class: "note" }, `${summary} ${onlyTheCode}`),
      table(["Cod", "Denumire", "Cod fiscal", "Rezultat", "Detalii"], rows.map((r) => [r.code, r.name, r.tax_code, outcomes[r.outcome], r.message])),
      button("Închid rezultatul", () => slot()?.replaceChildren()));
    // The list shows the new data; the result stays with it.
    await open(app.screen);
    slot()?.replaceChildren(done);
  });
  all.title = onlyTheCode;
  return [el("div", { class: "bar" }, all), results];
}

/**
 * The two checks of declaration 394: of the partner in front and of all that are taken into it.
 * `current` and `taken` give records with `direction` and `partner`; `done` draws the screen
 * again with what the register changed.
 */
export function verifyTaken(current, taken, done) {
  if (restricted()) return [];
  const check_ = async (p) => {
    try {
      return (await book("POST", `/partner-verification/${p.direction === "in" ? "suppliers" : "customers"}/${p.partner}`, {})).checked;
    } catch (error) {
      return { code: p.code, name: p.name, tax_code: p.tax_code, outcome: "failed", message: error.message };
    }
  };
  const rowOf = (r) => [r.code, r.name, r.tax_code, outcomes[r.outcome], r.message];
  const show = async (rows) => { await done(el("div", {}, el("h2", {}, "Înregistrarea în scopuri de TVA"), el("p", { class: "note" }, onlyTheCode), table(["Cod", "Denumire", "Cod fiscal", "Rezultat", "Detalii"], rows.map(rowOf)))); };
  const one = button("Verific dacă terțul curent este înregistrat în scopuri de TVA", async () => {
    const partner = current();
    if (!partner) return say("Selectați un terț", true);
    await show([await check_(partner)]);
  }, { title: onlyTheCode });
  const all = button("Verific toți terții preluați cu privire la înregistrarea în scopuri de TVA", async () => {
    const partners = taken();
    if (!partners.length) return say("Nu este preluat niciun terț", true);
    const rows = [];
    for (const partner of partners) {
      // The server keeps the pause that ANAF asks for between two requests.
      say(`Se verifică ${rows.length + 1} din ${partners.length}: ${partner.name}`);
      const answer = await check_(partner);
      rows.push(answer);
      // Without a connection every other question would fail the same way.
      if (answer.outcome === "failed" && rows.length === 1) break;
    }
    await show(rows);
  }, { title: onlyTheCode });
  return [one, all];
}

/* Connections */

/** The connections of the named services. Only an Admin changes them. */
export function connectionBox(wanted) {
  const box = el("div", { class: "connections" });
  const draw = async () => {
    const all = await book("GET", "/online/services");
    box.replaceChildren(...all.filter((s) => wanted.includes(s.service)).map(form));
  };
  const form = (s) => {
    const state = s.configured ? `Conectat${s.host ? ` (${s.host})` : ""}.` : "Neconectat: programul nu trimite nimic.";
    const node = el("fieldset", { "data-service": s.service }, el("legend", {}, s.title), el("p", { class: "note" }, state));
    if (!app.user.admin) {
      node.append(el("p", { class: "note" }, "Conexiunea o configurează un utilizator Admin."));
      return node;
    }
    const input = (key) => {
      const secret = key === "secret";
      const kept = secret && s.configured ? " (păstrată; completați doar pentru a o schimba)" : "";
      return field(`${s.fields[key]}${kept}`, key, "", secret ? { type: "password", autocomplete: "new-password" } : {});
    };
    const inputs = el("form", { class: "form" }, ...["address", "user", "secret"].filter((key) => s.fields[key]).map(input));
    inputs.append(el("div", { class: "bar" },
      button("Salvez conexiunea", async () => {
        await book("PUT", `/online/services/${s.service}`, values(inputs));
        await draw();
        say("Conexiunea a fost salvată");
      }),
      button("Șterg conexiunea", async () => {
        if (!(await ask(`Ștergeți conexiunea cu ${s.title}?`))) return;
        await book("DELETE", `/online/services/${s.service}`);
        await draw();
      }, { disabled: !s.configured })));
    node.append(inputs);
    return node;
  };
  guarded(draw)();
  return box;
}

/* Online shops */

const shops = [["woocommerce", "WooCommerce"], ["prestashop", "PrestaShop"], ["emag", "eMAG Marketplace"], ["merchantpro", "MerchantPro"]];

/** "Export stoc" of the stock status: to a shop, or as XML to an address. */
export function stockExport(warehouses) {
  const holder = el("div", { class: "shop-export" });
  const panel = () => {
    const form = el("form", { class: "form" },
      choice("Destinația", "service", [...shops, ["stockxml", "Fișier XML la o adresă"]], "woocommerce"),
      ...warehouses.map((w) => check(`Gestiunea ${w.name}`, `w${w.id}`, true)));
    const result = el("div");
    form.append(el("div", { class: "bar" },
      button("Trimit stocul", async () => {
        const v = values(form);
        const chosen = warehouses.filter((w) => v[`w${w.id}`]).map((w) => w.id);
        if (!chosen.length) return say("Alegeți cel puțin o gestiune", true);
        const report = await book("POST", "/online/stock", { service: v.service, warehouses: chosen });
        const missing = report.missing_codes.length ? ` (${report.missing_codes.join(", ")})` : "";
        result.replaceChildren(el("p", { class: "note" }, `Actualizate: ${report.updated}. Lipsă în magazin: ${report.missing}${missing}.`),
          ...report.failed.map((f) => el("p", { class: "bad" }, f)));
      }, { class: "main" }),
      button("Închid exportul", () => holder.replaceChildren())));
    holder.replaceChildren(el("h2", {}, "Export stoc în magazin online"),
      el("p", { class: "note" }, "Se trimit codurile și cantitățile articolelor de vânzare; la XML și denumirile și prețurile. Articolul se potrivește după cod (SKU, referință, part number)."),
      form, result, connectionBox([...shops.map(([s]) => s), "stockxml"]));
  };
  return { button: button("Export în magazin online", panel), holder };
}

/** The import of the orders of a shop as drafts of sales. `reload` shows the screen again. */
export async function shopOrders(holder, reload, report = null) {
  const warehouses = await book("GET", "/warehouses");
  const monthStart = `${newDate().slice(0, 7)}-01`;
  const form = el("form", { class: "form" },
    choice("Magazin", "service", shops, app.shop ?? "woocommerce"),
    field("Comenzi de la", "from", monthStart, { type: "date" }), field("Până la", "to", newDate(), { type: "date" }),
    choice("Gestiunea articolelor", "warehouse", [["", ""], ...warehouses.filter((w) => w.kind === "quantity").map((w) => [String(w.id), w.name])], ""),
    check("Numerotare din program (nu numărul din magazin)", "own_numbers", false));
  form.append(el("div", { class: "bar" },
    button("Preiau comenzile", async () => {
      const v = values(form);
      app.shop = v.service;
      const found = await book("POST", "/online/orders", { ...v, warehouse: v.warehouse ? Number(v.warehouse) : null });
      const done = el("div", {}, el("p", { class: "note" }, `Comenzi în perioadă: ${found.found}. Documentele sunt nevalidate; importul se poate anula din Import date.`),
        table(["Comanda", "Rezultat"], found.report.rows.map((r) => [r.label, r.message])));
      // The list shows the new drafts, and the report stays with the panel.
      await reload();
      const again = document.querySelector("#screen .shop-orders");
      if (again) await shopOrders(again, reload, done);
    }, { class: "main" }),
    button("Închid importul", () => holder.replaceChildren())));
  holder.replaceChildren(...[el("h2", {}, "Import din magazine online"),
    el("p", { class: "note" }, "Comenzile devin ieșiri nevalidate, o singură dată fiecare. WooCommerce: în curs și finalizate. eMAG: finalizate. PrestaShop și MerchantPro: fără cele anulate."),
    form, report, connectionBox(shops.map(([s]) => s))].filter(Boolean));
}

/* The statement of the courier */

/** The payouts of DPD in a bank journal; `propose` gets the statement to check. */
export function courierBar(account, propose) {
  const form = el("form", { class: "form" },
    field("Plăți DPD de la", "from", `${newDate().slice(0, 7)}-01`, { type: "date" }),
    field("Până la", "to", newDate(), { type: "date" }));
  form.append(el("div", { class: "bar" }, button("Preiau extrasul DPD", async () => {
    await propose(await book("POST", "/online/statement", { account, ...values(form) }));
  })));
  return el("div", {}, el("h3", {}, "Extras online"),
    el("p", { class: "note" }, "DPD: plățile de ramburs, pe colet. La DPD se trimit datele de conectare și perioada. Libra Bank nu publică documentația API; încărcați extrasul ca fișier."),
    form, connectionBox(["dpd"]));
}

/* Payment links */

/** The buttons of the invoice dialog that make the link of a payment provider. */
export async function linkBar(document_, data) {
  if (document_.direction !== "out" || restricted()) return null;
  // A user who may only print sees the printed link, not these buttons.
  const found = await book("GET", `/documents/${document_.id}/payment-link`).catch(() => null);
  if (!found) return null;
  const state = el("p", { class: "note" });
  const remove = button("Șterg linkul", async () => {
    await book("DELETE", `/documents/${document_.id}/payment-link`);
    data.payment_link = null;
    shows(null);
  });
  const shows = (link) => {
    remove.hidden = !link;
    state.textContent = !link ? "" : link.current ? `Link ${link.provider}: ${link.url}` : "Linkul vechi nu mai corespunde sumei de încasat; creați altul.";
  };
  shows(found.link);
  const make = found.services.map((s) => button(`Creez link ${s.title}`, async () => {
    const link = await book("POST", `/documents/${document_.id}/payment-link`, { service: s.service });
    data.payment_link = link.url;
    shows(link);
  }));
  const settings = app.user.admin ? el("details", {}, el("summary", {}, "Conexiuni pentru plăți"), connectionBox(["euplatesc", "netopia"])) : null;
  return el("div", { class: "payment" }, ...[el("div", { class: "bar" }, ...make, remove), state, settings].filter(Boolean));
}

/* Exchange rates */

/** Which source the rates come from, and whether a currency document asks for them. */
export async function rateSourceBar(reload) {
  const settings = await book("GET", "/rates/source");
  const form = el("form", { class: "bar" },
    choice("Sursa cursului", "source", [["bnr", "BNR"], ["ecb", "Banca Centrală Europeană"]], settings.source),
    check("Preluare automată la documentele în valută", "automatic", settings.automatic));
  if (app.user.admin) {
    // A change that is not saved yet is marked on the button and said beside it.
    const unsaved = el("span", { class: "note", role: "status" });
    const keep = button("Salvez sursa și preluarea automată", async () => {
      await book("PUT", "/rates/source", values(form));
      await reload();
      say("Sursa cursului a fost salvată");
    }, { class: "keep" });
    form.addEventListener("change", () => {
      const now = values(form);
      const changed = now.source !== settings.source || now.automatic !== settings.automatic;
      keep.classList.toggle("unsaved", changed);
      unsaved.textContent = changed ? "Modificare nesalvată" : "";
    });
    form.append(keep, unsaved);
  } else for (const input of form.querySelectorAll("select, input")) input.disabled = true;
  const fetch_ = button(`Preluare de la ${settings.source === "ecb" ? "BCE" : "BNR"}`, async () => {
    const count = await book("POST", "/rates/fetch", {});
    await reload();
    say(`Cursuri preluate: ${count}`);
  });
  const note = settings.source === "ecb"
    ? "BCE publică cursul față de euro; cursul în lei este calculat din el. Contabilitatea cere de regulă cursul BNR: verificați cu contabilul."
    : null;
  return { fetch: fetch_, nodes: el("div", {}, ...[form, note && el("p", { class: "note" }, note)].filter(Boolean)) };
}

/** With the automatic option, asks the source for its rates; true when they were stored. */
export async function fetchMissingRates() {
  if (restricted()) return false;
  const settings = await book("GET", "/rates/source").catch(() => null);
  if (!settings?.automatic) return false;
  try {
    await book("POST", "/rates/fetch", {});
  } catch (error) {
    say(error.message, true);
    return false;
  }
  return true;
}

/** The stored rate for a day; with the automatic option a missing one is asked for first. */
export async function rateOf(currency, date) {
  const find = () => book("GET", `/rates/of${query({ currency, date })}`);
  const stored = await find();
  if (stored || !/^[A-Z]{3}$/.test(currency)) return stored;
  return (await fetchMissingRates()) ? find() : null;
}

/* The access code of SPV */

/**
 * What the first opening of e-Facturi and of e-Transport asks for, while there is no access
 * code. "Renunț" keeps it away until the program is loaded again.
 */
export function accessPrompt(status, screen, connect) {
  const key = `${app.firm.code}:${screen}`;
  app.spvSkipped ??= new Set();
  if (!app.user.admin || status.connected || app.spvSkipped.has(key)) return null;
  const box = el("fieldset", { class: "access" }, el("legend", {}, "Cod de acces SPV"),
    el("p", { class: "note" }, "Societatea nu are cod de acces SPV. Cu el, programul transmite fișierele și primește răspunsurile. Fără el, fișierele se încarcă manual."));
  box.append(el("div", { class: "bar" },
    button("Generează cod acces", connect, { class: "main" }),
    button("Continui fără ANAF", () => {
      app.spvSkipped.add(key);
      box.remove();
    })));
  return box;
}
