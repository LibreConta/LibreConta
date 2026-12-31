// The e-invoices: files to send, the answers of SPV, received and issued invoices and the
// settings. Without the connection of the company nothing leaves this computer: files are
// made here and uploaded by hand.
import { connection } from "./anaf.js";
import { fileField } from "./file-field.js";
import { declarantForm, download } from "./files.js";
import { accessPrompt } from "./online.js";
import { agree, amount, app, ask, book, button, check, choice, date, el, field, flag, grid, guarded, iso, open, query, roDate, saveFile, say, send, short, show, text, today, typed, values, newDate } from "./ui.js";

const states = { "": "Negenerată", generated: "Fișier generat", sent: "Transmisă", accepted: "Acceptată", rejected: "Respinsă" };
const receivedStates = { new: "Nepreluată", imported: "În Intrări", cancelled: "Anulată" };
const offline = "Nu există conexiune cu SPV: facturile nu se transmit și răspunsurile nu se primesc. Fișierele se pot genera și încărca manual.";

// The requests that are not JSON are all here.
const companyUrl = (path) => `/api/companies/${app.firm.code}${path}`;

/** Sends a file as it is. A question of the server is asked and the file sent again. */
export async function postFile(path, file, agreed = []) {
  const response = await send(companyUrl(path), {
    method: "POST",
    headers: { "Content-Type": "application/octet-stream", ...(agreed.length ? { Confirmed: agreed.join() } : {}) },
    body: file,
  });
  const body = await response.text();
  let data = null;
  try { data = JSON.parse(body); } catch { data = { error: body }; }
  if (response.status === 409 && data?.question) return postFile(path, file, await agree(data, agreed));
  if (!response.ok) throw new Error(response.status === 413 ? "Fișierul este prea mare" : data?.error || `Eroare ${response.status}`);
  return data;
}

/** A button that saves a file of the server. */
export const fileLink = (path, label, name) => el("button", { type: "button", class: "file", onclick: guarded(() => saveFile(companyUrl(path), name)) }, label);

/** Saves a file that the server may also refuse, such as the PDF of ANAF. */
export const savePath = (path, name) => saveFile(companyUrl(path), name);

const roTime = (at) => `${roDate(at.slice(0, 10))} ${at.slice(11, 16)}`;
const spvTime = (at) => (at.length >= 12 ? `${at.slice(6, 8)}.${at.slice(4, 6)}.${at.slice(0, 4)} ${at.slice(8, 10)}:${at.slice(10, 12)}` : at);
const day = (seconds) => roDate(iso(new Date(seconds * 1000)));
/** The same day of the month before. */
const monthBefore = (day) => iso(new Date(Number(day.slice(0, 4)), Number(day.slice(5, 7)) - 2, Number(day.slice(8))));
const online = (status) => status.enabled && status.connected;
const title = (status) => (online(status) ? "e-Facturi" : "e-Facturi (neconectat la SPV)");
const note = (status) => el("p", { class: "note" }, online(status)
  ? `Conectat la SPV. Codul de acces este valabil până la ${day(status.access_expires)} și se reînnoiește până la ${day(status.refresh_expires)}.`
  : offline);

/** The delivery addresses of a partner, or of the company when `partner` is empty. */
export async function placesPanel(partner, name, changed) {
  const places = await book("GET", `/places${partner ? query({ partner }) : ""}`);
  const holder = el("div");
  const edit = (place) => {
    const form = el("form", { class: "form" },
      field("Cod (GLN)", "code", place.code, { required: true }), field("Denumire", "name", place.name), field("Stradă și număr", "street", place.street),
      field("Localitate", "city", place.city), field("Județ", "county", place.county), field("Cod poștal", "postal_code", place.postal_code),
      field("Telefon", "phone", place.phone ?? ""), field("Email", "email", place.email ?? ""));
    form.append(el("div", { class: "bar" }, button("Salvez adresa", async () => {
      await book("PUT", "/places", { ...values(form), id: place.id, partner: partner ?? null });
      say("Adresa a fost salvată");
      await changed();
    }, { class: "saves" }), button("Șterg adresa", async () => {
      if (!await ask("Ștergeți adresa?")) return;
      await book("DELETE", `/places/${place.id}`);
      await changed();
    }, { disabled: !place.id })));
    holder.replaceChildren(form);
  };
  return el("div", {}, el("h2", {}, `Adrese de livrare: ${name}`),
    // The columns of the reference program, with the postal code after them.
    grid([text("Cod", "code"), text("Denumire", "name"), text("Județ", "county"), text("Localitate", "city"), text("Adresa", "street"), text("Telefon", "phone"), text("Email", "email")], places, { onselect: guarded(edit) }),
    el("div", { class: "bar" }, button("Adresă nouă", () => edit({ id: 0, code: "", name: "", street: "", city: "", county: "", postal_code: "" }))),
    holder);
}

const extraFields = [
  ["buyer_reference", "Referința cumpărătorului"], ["project", "Proiect"], ["contract", "Contract"], ["order", "Comandă"],
  ["despatch_advice", "Aviz de expediție"], ["receipt_advice", "Aviz de recepție"], ["accounting_reference", "Referință contabilă"],
  ["delivery_date", "Data livrării"], ["delivery_name", "Loc de livrare"], ["delivery_address", "Adresa de livrare"],
  ["delivery_city", "Localitatea livrării"], ["delivery_county", "Județul livrării"], ["payee_name", "Beneficiar plată"],
  ["payee_id", "Identificator beneficiar"], ["payee_legal_id", "Identificator legal beneficiar"],
  ["buyer_contact", "Contact cumpărător"], ["seller_contact", "Contact vânzător"], ["payment_terms", "Termeni de plată"],
  ["original_number", "Factura inițială (stornare)"], ["original_date", "Data facturii inițiale"],
  ["unit_code", "Cod UN/ECE unitate"], ["note", "Notă"],
];
const extraChecks = [["credit_note", "Stornare ca notă de credit (381)"], ["no_due", "Fără scadență la plată"], ["enforcement", "Executare silită"]];

async function documentPanel(row, details, status) {
  const again = () => documentPanel(row, details, status);
  const sale = row.direction === "out";
  const [data, codes, attachments, history] = await Promise.all([`/efactura/documents/${row.document}`, "/fiscal-codes",
    `/efactura/documents/${row.document}/attachments`, `/efactura/history/${row.document}`].map((path) => book("GET", path)));
  const places = sale ? await book("GET", `/places${query({ partner: row.partner })}`) : [];
  const form = el("form", { class: "form" },
    ...extraFields.map(([key, label]) => field(label, key, data.extra[key] ?? "", key.endsWith("_date") ? { type: "date" } : {})),
    choice("Adresa de livrare din listă", "delivery_code", [["", ""], ...places.map((p) => [p.code, `${p.code} ${p.name || p.street}`])], data.extra.delivery_code ?? ""),
    choice("Motivul scutirii", "exemption_code", [["", ""], ...codes.exemptions.map(([code, , name]) => [code, `${code} ${name}`])], data.extra.exemption_code ?? ""),
    field("Explicația scutirii", "exemption_reason", data.extra.exemption_reason ?? ""),
    ...extraChecks.map(([key, label]) => check(label, key, data.extra[key] === "da")));
  form.append(el("div", { class: "bar" }, button("Salvez datele facturii", async () => {
    const read = values(form);
    for (const [key] of extraChecks) read[key] = read[key] ? "da" : "";
    await book("PUT", `/efactura/documents/${row.document}/extra`, read);
    await again();
    say("Salvat");
  })));
  const buyerParts = [];
  if (sale) {
    const buyer = await book("GET", `/efactura/partners/${row.partner}`);
    const identifier = el("form", { class: "bar" }, field("Identificator cumpărător (BT-46), dacă nu este codul fiscal", "identifier", buyer.identifier));
    identifier.append(button("Salvez identificatorul", async () => {
      await book("PUT", `/efactura/partners/${row.partner}`, values(identifier));
      say("Salvat");
    }));
    const holder = el("div");
    buyerParts.push(identifier, el("div", { class: "bar" }, button("Adresele de livrare ale clientului", async () => holder.replaceChildren(await placesPanel(row.partner, row.name, again)))), holder);
  }
  const file = el("input", { type: "file", accept: ".pdf,.png,.jpg,.jpeg,.csv,.xlsx,.ods" });
  const attached = el("div", {},
    el("ul", {}, ...attachments.map((a) => el("li", {}, `${a.name} (${Math.ceil(a.size / 1024)} KB) `, button(`Elimin ${a.name}`, async () => {
      await book("DELETE", `/efactura/documents/${row.document}/attachments/${a.id}`);
      await again();
    })))),
    el("div", { class: "bar" }, el("label", {}, "Fișier atașat facturii", fileField(file)), button("Atașez fișierul", async () => {
      if (!file.files[0]) return say("Alegeți fișierul", true);
      await postFile(`/efactura/documents/${row.document}/attachments${query({ name: file.files[0].name })}`, file.files[0]);
      await again();
    })));
  const broken = data.checks.filter((c) => !c.ok);
  details.replaceChildren(el("h2", {}, `Verificări pentru factura ${row.number}`),
    el("p", { class: broken.length ? "bad" : "note" }, broken.length ? `${broken.length} reguli nerespectate` : "Toate regulile verificate sunt respectate"),
    el("ul", { class: "checks" }, ...data.checks.map((c) => el("li", { class: c.ok ? "" : "bad" }, `${c.ok ? "✓" : "✗"} ${c.rule}: ${c.message}`))),
    el("h2", {}, "Elemente opționale"), form, ...buyerParts, el("h2", {}, "Atașamente"), attached,
    el("div", { class: "bar" }, button("PDF ANAF", () => savePath(`/efactura/documents/${row.document}/pdf`, `${row.number}.pdf`), { disabled: !(online(status) && row.file) }),
      button("Deschide dosarul cu fișiere", () => book("POST", `/efactura/documents/${row.document}/folder`, {}))),
    ...(history.length ? [el("h2", {}, "Istoric"), el("ul", {}, ...history.map((h) => el("li", {}, `${roTime(h.at)} ${h.text}`)))] : []));
}

async function sendTab(root, tabBar, state, status) {
  const steps = "Bifați la „Preluat” facturile de trimis. Programul generează fișierele și, cu SPV conectat, le transmite.";
  const reload = () => open("efactura");
  const rows = await book("GET", `/efactura/documents${query({ from: state.from, to: state.to, all: state.all })}`);
  const ticked = new Set();
  const details = el("div", { class: "details" });
  let chosen = null;
  const tick = {
    title: "Preluat", sort: (r) => (ticked.has(r.document) ? 0 : 1),
    show: (r) => el("input", { type: "checkbox", "aria-label": `Preluat ${r.number}`, checked: ticked.has(r.document), onchange: (e) => {
      if (e.target.checked) ticked.add(r.document); else ticked.delete(r.document);
      // Nothing to send until a box is ticked.
      accept.disabled = !ticked.size;
    } }),
  };
  const table = grid([text("Tip", "kind"), text("Nr. doc.", "number"), text("Cod", "code"), text("Denumire", "name"), text("Cod fiscal", "tax_code"),
    date("Data", "date"), amount("Total", (r) => r.total), { title: "Stare", show: (r) => states[r.state] ?? r.state },
    { title: "În RO e-Factura", hint: "Clientul este în registrul RO e-Factura, la ultima verificare a partenerului; gol: neverificat", show: (r) => (r.registered === null ? "" : r.registered ? "da" : "nu") }, tick], rows,
  { onselect: guarded(async (row) => { chosen = row; await documentPanel(row, details, status); }) });
  const filters = el("div", { class: "bar" }, field("De la", "from", state.from, { type: "date" }), field("Până la", "to", state.to, { type: "date" }),
    check("Inclusiv facturi transmise anterior și facturi în curs de procesare", "all", state.all));
  filters.addEventListener("change", guarded(async () => {
    Object.assign(state, values(filters));
    await reload();
  }));
  const accept = button("Generez și trimit facturile bifate", async () => {
    if (!ticked.size) return say("Bifați cel puțin o factură", true);
    const results = await book("POST", "/efactura/send", { ids: [...ticked] });
    for (const file of results.filter((r) => r.xml)) download(file);
    await reload();
    const said = (r) => {
      if (r.error) return `${r.number}: ${r.error}`;
      if (r.upload_id) return `${r.number}: transmisă în SPV, ID încărcare ${r.upload_id}`;
      return `${r.number}: fișierul ${r.name} a fost generat. Încărcați-l în SPV.`;
    };
    document.querySelector("#screen .details").replaceChildren(el("h2", {}, "Detalii"), ...results.map((r) => el("p", { class: r.error ? "bad pre" : "pre" }, said(r))));
  }, { class: "main", "data-key": "a" });
  show(root, title(status), tabBar, note(status), filters,
    el("div", { class: "bar" }, Object.assign(accept, { title: steps, disabled: true }), button("Debifez tot", reload),
      button("Istoric transmiteri", async () => {
        if (chosen) return documentPanel(chosen, details, status);
        state.tab = "answers";
        await reload();
      }),
      button("Cod de acces SPV", async () => { state.tab = "settings"; await reload(); })),
    table, el("p", { class: "note" }, steps), details);
}

async function answersTab(root, tabBar, state, status) {
  const reload = () => open("efactura");
  const [rows, messages] = await Promise.all([book("GET", "/efactura/files"), book("GET", `/efactura/messages${query({ history: state.history })}`)]);
  const panel = el("div");
  const edit = (file) => {
    const form = el("form", { class: "form" },
      choice("Stare", "state", ["generated", "sent", "accepted", "rejected"].map((s) => [s, states[s]]), file.state),
      field("ID încărcare SPV", "upload_id", file.upload_id), field("Mesaj", "message", file.message));
    form.append(el("div", { class: "bar" },
      button("Salvez starea", async () => { await book("PUT", `/efactura/files/${file.id}`, values(form)); await reload(); say("Salvat"); }),
      button("Descarc fișierul", async () => download(await book("GET", `/efactura/files/${file.id}`)))));
    panel.replaceChildren(el("h2", {}, `Factura ${file.number}`), form);
  };
  const table = grid([text("Nr. doc.", "number"), date("Data", "date"), text("Client", "partner"), text("Fișier", "name"),
    { title: "Stare", show: (r) => states[r.state] }, text("ID încărcare", "upload_id"), text("Mesaj", "message")], rows, { onselect: guarded(edit) });
  const readBox = (m) => el("input", { type: "checkbox", checked: m.read, "aria-label": `Citit ${m.id}`, onchange: guarded(async (e) => {
    await book("PUT", `/efactura/messages/${m.id}`, { read: e.target.checked });
    await reload();
  }) });
  const answers = grid([{ title: "Data", show: (m) => spvTime(m.created) }, text("Tip", "kind"), text("Index SPV", "upload_id"),
    { title: "Nr. doc.", show: (m) => m.number ?? "" }, text("Detalii", "details"), text("Mesaj", "text"),
    { title: "Fișier", show: (m) => (m.has_file ? fileLink(`/efactura/messages/${m.id}/file`, "Descarc", `${m.id}.zip`) : "") },
    { title: "Citit", show: readBox }], messages);
  const older = check("Afișează istoric răspunsuri SPV", "history", state.history);
  older.addEventListener("change", guarded(async (e) => { state.history = e.target.checked; await reload(); }));
  show(root, title(status), tabBar, note(status),
    el("div", { class: "bar" }, button("Preiau răspunsurile din SPV", async () => {
      const done = await book("POST", "/efactura/refresh", {});
      await reload();
      say([`${done.answered} facturi cu răspuns, ${done.messages} mesaje noi, ${done.received} facturi primite`, ...done.warnings].join(". "), done.warnings.length > 0);
    }), older),
    el("h2", {}, "Facturile transmise"), table, panel, el("h2", {}, "Mesaje din SPV"), answers);
}

/** Offers to add an article that is not in Articole yet, with what the line says. */
async function addArticle(controls, line, lists) {
  const name = controls.item.value.trim();
  if (!name || lists.items.some((i) => i.name.toLowerCase() === name.toLowerCase())) return;
  if (!await ask("Acest articol nu este introdus. Îl adăugăm?")) return;
  const kind = controls.type.value || lists.settings.item_type;
  if (!kind) return say("Alegeți întâi tipul articolului pe linie", true);
  const group = line.group ?? (lists.settings.group ? Number(lists.settings.group) : null);
  const item = await book("POST", "/items", { name, unit: line.unit, item_type: kind, vat: line.rate, group });
  lists.items.push(item);
  lists.options.append(el("option", { value: item.name }));
  controls.item.value = item.name;
  controls.type.value = item.item_type;
}

async function invoicePanel(row, panel, state, lists, side) {
  const reload = () => open("efactura");
  const invoice = await book("GET", `/efactura/received/${row.id}`);
  const inbound = side === "in";
  const named = (id) => lists.items.find((i) => i.id === id)?.name ?? "";
  const select = (label, options, value) => el("select", { "aria-label": label }, el("option", { value: "" }, ""),
    ...options.map(([v, t]) => el("option", { value: v, selected: String(v) === String(value ?? "") }, t)));
  let focused = 0;
  const rows = invoice.lines.map((line, at) => {
    const controls = {
      name: el("input", { value: line.name, "aria-label": `Denumire ${line.name}`, size: 24 }),
      type: select(`Tip ${line.name}`, lists.types.map((t) => [t.code, t.name]), line.item_type),
      warehouse: select(`Gestiune ${line.name}`, lists.warehouses.map((w) => [w.id, w.name]), line.warehouse),
      item: el("input", { value: named(line.item), "aria-label": `Articol ${line.name}`, list: "efactura-items", size: 18 }),
      account: el("input", { value: line.account, list: "account-list", "aria-label": `Cont ${line.name}`, size: 10 }),
      merge: el("input", { type: "checkbox", "aria-label": `Cumulează ${line.name}` }),
    };
    controls.item.addEventListener("change", guarded(() => addArticle(controls, line, lists)));
    for (const node of Object.values(controls)) node.addEventListener("focus", () => { focused = at; });
    return { line, controls };
  });
  const partner = el("select", { name: "partner" }, el("option", { value: "" }, `${inbound ? "Furnizor" : "Client"} nou: ${invoice.supplier.name}`),
    ...lists.partners.map((s) => el("option", { value: s.id, selected: s.id === invoice.partner }, `${s.code} ${s.name}`)));
  const rate = el("input", { value: invoice.rate ?? "", "aria-label": "Curs", inputmode: "decimal", size: 12 });
  const control = (label, key) => ({ title: label, show: (r) => r.controls[key] });
  const table = grid([control("Denumire", "name"), { title: "UM", show: (r) => r.line.unit },
    { title: "Cantitate", num: true, show: (r) => short(r.line.quantity) }, { title: "Preț", num: true, show: (r) => short(r.line.price, 2) },
    amount("Valoare", (r) => r.line.value), amount("TVA", (r) => r.line.vat), { title: "Cota", num: true, show: (r) => short(r.line.rate) },
    { title: "Cod furnizor", show: (r) => r.line.code }, control("Tip", "type"), control("Gestiune", "warehouse"), control("Articol", "item"),
    control("Cont", "account"), control("Cumulează", "merge")], rows);
  const chosen = () => {
    const lines = rows.map(({ controls }) => {
      const wanted = controls.item.value.trim().toLowerCase();
      const item = lists.items.find((i) => i.name.toLowerCase() === wanted);
      if (wanted && !item) throw new Error(`Articolul „${controls.item.value}” nu există`);
      return { name: controls.name.value.trim(), account: controls.account.value.trim() || null, item_type: controls.type.value, item: item?.id ?? 0, warehouse: Number(controls.warehouse.value) || 0 };
    });
    const merged = rows.map((r, at) => (r.controls.merge.checked ? at : null)).filter((at) => at !== null);
    return { partner: partner.value ? Number(partner.value) : null, lines, merge: merged.length > 1 ? [merged] : [], rate: invoice.currency !== "RON" && rate.value ? typed(rate.value) : null };
  };
  const copy = () => {
    const account = rows[focused].controls.account.value;
    for (const { controls } of rows) if (!controls.account.value.trim()) controls.account.value = account;
  };
  const cumulate = () => {
    const wanted = rows[focused].controls.account.value.trim();
    for (const { line, controls } of rows) {
      controls.merge.checked = line.rate === rows[focused].line.rate && controls.account.value.trim() === wanted && !controls.item.value.trim();
    }
  };
  const holder = el("div");
  const message = () => {
    const form = el("form", { class: "form" }, field("Mesaj către emitentul facturii", "text", "", { maxlength: 500, size: 60 }));
    form.append(el("div", { class: "bar" }, button("Trimit mesajul", async () => {
      await book("POST", `/efactura/received/${row.id}/message`, values(form));
      holder.replaceChildren();
      say("Mesajul a fost transmis în SPV");
    })));
    holder.replaceChildren(form);
  };
  const existing = invoice.existing.map((found) => el("p", { class: "bar" },
    `Există documentul ${found.number} din ${roDate(found.date)} cu totalul ${found.total}. `,
    button(`Leg de documentul ${found.number}`, async () => {
      await book("POST", `/efactura/received/${row.id}/link`, { document: found.id });
      state.fresh.add(row.id);
      await reload();
      say("Factura a fost legată de document");
    })));
  const register = inbound ? "Intrări" : "Ieșiri";
  panel.replaceChildren(el("h2", {}, `Factura ${invoice.number} ${inbound ? "de la" : "către"} ${invoice.supplier.name} (${invoice.supplier.tax_code})`),
    ...invoice.warnings.map((w) => el("p", { class: "bad" }, w)), ...existing,
    el("div", { class: "bar" }, el("label", {}, inbound ? "Furnizor" : "Client", partner),
      ...(invoice.currency !== "RON" ? [el("label", {}, `Curs ${invoice.currency}`, rate)] : []),
      button(`Import în ${register}`, async () => {
        await book("POST", `/efactura/received/${row.id}/import`, chosen());
        state.fresh.add(row.id);
        await reload();
        say(`Documentul a fost creat în ${register}, nevalidat`);
      }, { disabled: row.state !== "new", class: "main" }),
      button("Același cont pe liniile fără cont", copy),
      button("Cumulez pozițiile", cumulate),
      button(row.state === "cancelled" ? "Restaurez" : "Anulat", async () => {
        if (row.state === "new" && !(await ask(`Nu preluați factura ${row.number}?`))) return;
        await book("PUT", `/efactura/received/${row.id}`, { cancelled: row.state !== "cancelled" });
        await reload();
      }, { disabled: row.state === "imported" })),
    el("div", { class: "bar" }, fileLink(`/efactura/received/${row.id}/original`, "Fișierul original", row.file_name),
      ...invoice.attachments.map((a, at) => fileLink(`/efactura/received/${row.id}/attachments/${at}`, a.name, a.name)),
      button("PDF ANAF", () => savePath(`/efactura/received/${row.id}/pdf`, `${invoice.number}.pdf`), { disabled: !online(lists.status) }),
      button("Deschide dosarul cu fișiere", () => book("POST", `/efactura/received/${row.id}/folder`, {})),
      ...(inbound ? [button("Mesaj către emitent", message, { disabled: !online(lists.status) })] : [])),
    holder, table);
}

async function receivedTab(root, tabBar, state, status, side = "in") {
  const reload = () => open("efactura");
  const inbound = side === "in";
  const base = inbound ? "/efactura/received" : "/efactura/issued";
  const [rows, partners, types, warehouses, items, settings] = await Promise.all([base, inbound ? "/suppliers" : "/customers",
    "/item-types", "/warehouses", "/items", "/efactura/settings"].map((path) => book("GET", path)));
  const options = el("datalist", { id: "efactura-items" }, ...items.map((i) => el("option", { value: i.name })));
  const lists = { partners, types: types.filter((t) => (inbound ? t.purchasable : t.sellable)), warehouses, items, settings, options, status };
  const panel = el("div");
  const view = state[side] ??= { history: false, partner: "", selected: null };
  // Those imported since the screen was opened stay in view with their new state.
  const shown = rows.filter((r) => (view.history || r.state === "new" || state.fresh.has(r.id)) && (!view.partner || r.tax_code === view.partner));
  const ticked = new Set();
  const cancelled = new Set();
  const box = (set, label) => (r) => el("input", { type: "checkbox", disabled: r.state !== "new", "aria-label": `${label} ${r.number}`, onchange: (e) => (e.target.checked ? set.add(r.id) : set.delete(r.id)) });
  const table = grid([text("Nr.", "number"), date("Data", "date"), text(inbound ? "Furnizor" : "Client", "supplier"), text("Cod fiscal", "tax_code"),
    amount("Total", (r) => r.total), text("Moneda", "currency"), text("ID încărcare", "upload_id"),
    { title: "Stare", show: (r) => (r.state === "imported" && !inbound ? "În Ieșiri" : receivedStates[r.state]) },
    flag("Înregistrată deja", "existing"), { title: "Preluat", show: box(ticked, "Preluat") }, { title: "Anulat", show: box(cancelled, "Anulat") }], shown,
  { selected: (r) => r.id === view.selected, onselect: guarded(async (r) => { view.selected = r.id; await invoicePanel(r, panel, state, lists, side); }) });
  const form = el("form", { class: "bar" }, el("label", {}, "Fișier XML sau ZIP din SPV", fileField(el("input", { type: "file", name: "file", accept: ".xml,.zip" }))),
    field("ID încărcare (dacă nu este în nume)", "upload_id", "", { inputmode: "numeric" }));
  form.append(button("Preiau fișierul", async () => {
    const file = form.querySelector("[name=file]").files[0];
    if (!file) return say("Alegeți fișierul", true);
    const uploadId = form.querySelector("[name=upload_id]").value.trim();
    const saved = await postFile(`${base}${query({ name: file.name, upload_id: uploadId })}`, file);
    view.selected = saved.id;
    await reload();
    say(`Factura ${saved.number} a fost preluată`);
  }));
  const accept = button("_Accept", async () => {
    if (!ticked.size && !cancelled.size) return say("Bifați cel puțin o factură", true);
    for (const id of cancelled) await book("PUT", `/efactura/received/${id}`, { cancelled: true });
    const ids = [...ticked].filter((id) => !cancelled.has(id));
    const results = ids.length ? await book("POST", `${base}/accept`, { ids }) : [];
    for (const r of results) if (r.document) state.fresh.add(r.id);
    await reload();
    document.querySelector("#screen .outcomes").replaceChildren(...results.map((r) => el("p", { class: r.document ? "pre" : "bad pre" }, `${r.number}: ${r.message}`)));
  });
  const filter = el("div", { class: "bar" },
    choice(inbound ? "Filtrare după furnizor" : "Filtrare după client", "partner", [["", "toți"], ...new Map(rows.map((r) => [r.tax_code, r.supplier]))], view.partner),
    check("Istoric (și cele importate sau anulate)", "history", view.history));
  filter.addEventListener("change", guarded(async () => { Object.assign(view, values(filter)); await reload(); }));
  const spv = online(status)
    ? button("Preiau facturile din SPV", async () => {
      const done = await book("POST", "/efactura/refresh", {});
      await reload();
      say([`${inbound ? done.received : done.issued} facturi noi`, ...done.warnings].join(". "), done.warnings.length > 0);
    })
    : button("Cu import facturi din SPV", async () => { state.tab = "settings"; await reload(); });
  show(root, title(status), tabBar, note(status), form, el("div", { class: "bar" }, accept, spv), filter, table, el("div", { class: "outcomes" }), options, panel);
  const current = shown.find((r) => r.id === view.selected);
  if (current) await invoicePanel(current, panel, state, lists, side);
}

const options = [
  ["online_validation", "Validare e-Factura online (ANAF, înainte de transmitere)"],
  ["currency_without_vat", "Preluare ieșiri în valută fără TVA"],
  ["buyer_contact", "Contactul cumpărătorului din delegatul clientului („Primitor”)"],
  ["item_code", "Cod articol/serviciu inclus (BT-155, BT-156)"],
  ["line_info", "Informații suplimentare ale liniei incluse (BT-154)"],
  ["item_info", "Informații suplimentare ale articolului incluse (BT-127)"],
  ["serials", "Serie produs inclusă (BT-158, BT-160, BT-161)"],
  ["header_info", "Informațiile din antetul facturii în note (BT-22)"],
  ["reference_rate", "Tipărește cursul de referință (BT-22)"],
  ["client_info", "Informațiile clientului în note"],
  ["client_balance", "Soldul clientului în note"],
  ["collections", "Încasările în note"],
  ["cnp", "Afișează CNP client pentru persoane fizice"],
  ["account_from_history", "Contul după documentele anterioare ale terțului"],
  ["item_type_from_history", "Tipul de articol după documentele anterioare"],
  ["warehouse_from_history", "Gestiunea după documentele anterioare"],
  ["group_from_history", "Grupa după documentele anterioare"],
  ["import_issued", "Import e-Facturi emise"],
  ["auto_send", "Transmitere automată, zilnic, a facturilor din ultimele 10 zile (doar Admin)"],
  ["auto_imported", "Transmite automat și facturile importate din alte programe (doar Admin)"],
];
const texts = [["days", "Zile de preluare din SPV (1-60)"], ["seller_identifier", "Identificatorul vânzătorului BT-29"], ["seller_contact", "Emis de (BT-41)"],
  ["serial_label", "Explicația seriei (BT-160)"], ["extra_info_1", "Informații suplimentare 1"], ["extra_info_2", "Informații suplimentare 2"], ["extra_info_3", "Informații suplimentare 3"],
  ["iban_3", "Al treilea cont IBAN"], ["bank_3", "Banca"], ["iban_4", "Al patrulea cont IBAN"], ["bank_4", "Banca"]];

async function settingsTab(root, tabBar, state, status) {
  const reload = () => open("efactura");
  const [declarant, settings, types, warehouses, groups, links, runs, printForms] = await Promise.all(["/declarant", "/efactura/settings", "/item-types", "/warehouses", "/groups/items", "/efactura/links", "/efactura/auto-reports", "/print-forms"].map((path) => book("GET", path)));
  const form = el("form", { class: "form" },
    // What the chosen print form shows replaces the options below.
    choice("Formularul de tipărire pt. preluarea datelor de facturare", "print_form", [["", "Opțiunile de mai jos"], ...printForms.map((f) => [f.name, f.name])], settings.print_form),
    ...texts.map(([key, label]) => field(label, key, settings[key])),
    ...options.map(([key, label]) => check(label, key, settings[key])),
    field("Cont implicit al liniilor primite", "account", settings.account, { list: "account-list" }),
    field("Cont implicit al liniilor emise", "sale_account", settings.sale_account, { list: "account-list" }),
    choice("Tip de articol implicit", "item_type", [["", ""], ...types.map((t) => [t.code, t.name])], settings.item_type),
    choice("Gestiune implicită", "warehouse", [["", ""], ...warehouses.map((w) => [String(w.id), w.name])], settings.warehouse),
    choice("Grupa articolelor noi", "group", [["", ""], ...groups.map((g) => [String(g.id), g.name])], settings.group));
  form.append(el("div", { class: "bar" }, button("Salvez setările e-Factura", async () => {
    await book("PUT", "/efactura/settings", values(form));
    await reload();
    say("Salvat");
  }, { class: "main" })));
  const memory = grid([text("Terț", "partner_name"), text("Articol din factură", "label"), { title: "Articol", show: (l) => l.item_name ?? "" }, text("Cont", "account"),
    { title: "", show: (l) => button(`Șterg asocierea ${l.label}`, async () => {
      await book("DELETE", `/efactura/links${query({ partner: l.partner, key: l.key })}`);
      await reload();
    }) }], links);
  for (const name of ["auto_send", "auto_imported"]) form.querySelector(`[name=${name}]`).disabled = !app.user.admin;
  // The report of each day; with a mail server it also goes to the company's address.
  const reports = grid([date("Ziua", "day"), { title: "Transmise", show: (r) => r.sent.map(([number, upload]) => `${number} (${upload})`).join(", ") },
    { title: "Netransmise", show: (r) => r.failed.map(([number, why]) => (number ? `${number}: ${why}` : why)).join("; ") }], runs);
  const holder = el("div");
  show(root, title(status), tabBar, connection(status, reload),
    el("h2", {}, "Configurare"), form,
    ...(runs.length ? [el("h2", {}, "Rapoartele transmiterii automate"), reports] : []),
    el("div", { class: "bar" }, button("Adresele societății", async () => holder.replaceChildren(await placesPanel(null, app.firm.name, reload)))), holder,
    el("h2", {}, "Persoana de contact"),
    el("p", { class: "note" }, "Numele, telefonul și e-mailul apar în factură când „Emis de” este gol. Restul datelor vânzătorului vin din Configurare societăți."),
    declarantForm(declarant, reload),
    el("h2", {}, "Asocierile de articole memorate"), memory);
}

async function efactura(root) {
  app.efactura ??= { tab: "send", from: monthBefore(newDate()), to: newDate(), all: false, history: false };
  const state = app.efactura;
  // Answers and invoices come when the screen is opened, not right after a sending: a
  // screen that only shows itself again asks for nothing. `root` is new at every drawing,
  // so the one still on the page tells which case this is.
  const opened = state.firm !== app.firm.code || !document.querySelector("#screen .efactura-tabs");
  if (state.firm !== app.firm.code) Object.assign(state, { firm: app.firm.code, fresh: new Set(), in: null, out: null });
  const [status, settings] = await Promise.all([book("GET", "/spv/status"), book("GET", "/efactura/settings")]);
  if (state.tab === "issued" && !settings.import_issued) state.tab = "send";
  const tabs = [["send", "Generare și transmitere"], ["answers", "Răspunsuri ANAF"], ["issued", "Import emise"], ["received", "Import primite"], ["settings", "Configurare"]];
  const tabBar = el("div", { class: "bar efactura-tabs" }, ...tabs.map(([key, label]) => button(label, async () => {
    state.tab = key;
    await open("efactura");
  }, { "aria-pressed": String(key === state.tab), disabled: key === "issued" && !settings.import_issued,
    title: key === "issued" && !settings.import_issued ? "Se pornește în Configurare: „Import e-Facturi emise”" : undefined })));
  if (opened && online(status)) await guarded(() => book("POST", "/efactura/refresh", {}))();
  const views = {
    send: sendTab, answers: answersTab, received: receivedTab,
    issued: (...args) => receivedTab(...args, "out"), settings: settingsTab,
  };
  await views[state.tab](root, tabBar, state, status);
  // The settings have the whole connection already.
  if (state.tab !== "settings") {
    const prompt = accessPrompt(status, "efactura", async () => {
      state.tab = "settings";
      await open("efactura");
    });
    if (prompt) root.querySelector("h1").after(prompt);
  }
}

export const efacturaScreens = { efactura };
