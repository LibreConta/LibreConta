// RO e-Transport: the notifications, their four steps with SPV, and the files that are
// uploaded by hand while the company is not connected.
import { connection } from "./anaf.js";
import { placesPanel } from "./efactura.js";
import { download } from "./files.js";
import { accessPrompt, fetchByCode, recordCheck } from "./online.js";
import { app, ask, book, button, check, choice, el, field, grid, guarded, open, query, say, show, starred, text, typed, values, optionData } from "./ui.js";

const stored = { draft: "Ciornă", generated: "Fișier generat", sent: "Trimisă (cu UIT)", accepted: "2/4 - Notificare acceptată în SPV",
  confirmation: "3/4 - Confirmare transmisă în SPV", confirmed: "Confirmată", rejected: "Respinsă", deleted: "Cod UIT șters" };
// A notification that went through SPV shows its step.
const stateText = (r) => {
  if (r.state === "sent" && r.upload_id) return "1/4 - Notificare trimisă în SPV";
  if (r.state === "confirmed" && r.upload_id) return "4/4 - Confirmat";
  return stored[r.state] ?? r.state;
};
const lineFields = [["item_type", "Tip"], ["article", "Articol"], ["name", "Denumire"], ["purpose", "Scop"], ["nc_code", "Cod NC"], ["unit", "UM"], ["quantity", "Cantitate"],
  ["net", "Greutate netă"], ["gross", "Greutate brută"], ["value", "Valoare"], ["notes", "Informații"]];
const numberFields = ["quantity", "net", "gross", "value"];
const addressFields = [["county", "județ"], ["city", "localitate"], ["street", "stradă"], ["number", "număr"], ["block", "bloc"], ["stair", "scara"], ["floor", "etaj"],
  ["flat", "apartament"], ["postal", "cod poștal"], ["info", "alte informații"]];
/** The goods come to the company; else they leave from it. A transfer (32) does both. */
const comesIn = (operation) => ["10", "11", "12", "13", "14", "30", "40", "41", "60"].includes(operation);
const NATIONAL = ["30", "31", "32"];

/** A decimal with two places from a quantity or a weight with three. */
const two = (value) => (Math.round(Number(value) * 100) / 100).toFixed(2);

function transportForm(record, data, reload, drop) {
  const { codes, partners, items, types, firm, connected } = data;
  const saved = record?.fields ?? {};
  const lines = record ? record.lines.map((l) => ({ ...l })) : [];
  const deleted = record?.state === "deleted" && !record.uit;
  const locked = record && !deleted && !["draft", "generated", "rejected"].includes(record.state);
  const busy = Boolean(record?.pending);
  const options = (list, blank = true) => [...(blank ? [["", ""]] : []), ...list.map(([code, name]) => [code, `${code} ${name}`])];
  const input = (name, label, props = {}) => field(label, name, saved[name] ?? "", props);
  const select = (name, label, list) => choice(label, name, options(list), saved[name] ?? "");
  const set = (name, value) => { const node = form.querySelector(`[name="${name}"]`); if (node) node.value = value; };
  const read = () => Object.fromEntries(Object.entries(values(form)).filter(([name, v]) => v !== "" && v !== false && !name.startsWith("_"))
    .map(([name, v]) => [name, name === "post_failure" ? "da" : v]));
  const operation = () => form.querySelector("[name=operation]").value;
  const inbound = () => comesIn(operation());
  /** Whether that end of the road is at the company. */
  const atCompany = (side) => operation() === "32" || (side === "end") === inbound();

  const place = (prefix, title) => el("fieldset", { "data-side": prefix }, el("legend", {}, title),
    el("label", { "data-kind": "address", "data-part": "list" }, "Aleg adresa din listă", el("select", { name: `_${prefix}_place` })),
    ...addressFields.map(([key, label]) => {
      const node = input(`${prefix}_${key}`, label[0].toLocaleUpperCase("ro") + label.slice(1), key === "county" ? { placeholder: "ex. CJ" } : {});
      if (["county", "city", "street"].includes(key)) starred(node);
      Object.assign(node.dataset, { kind: "address", part: key });
      return node;
    }),
    Object.assign(starred(select(`${prefix}_point`, "Punct de frontieră", codes.borderPoints)), { className: "border" }),
    Object.assign(starred(select(`${prefix}_customs`, "Birou vamal", codes.customsOffices)), { className: "customs" }));

  const names = el("datalist", { id: "transport-partners" }, ...partners.map((p) => el("option", { value: p.name })));
  const ncList = el("datalist", { id: "transport-nc" });
  // The company can carry the goods itself.
  const carriers = [{ id: 0, code: "", name: firm.name, tax_code: firm.tax_code, country: "RO" }, ...partners.filter((p) => p.side === "suppliers")];
  const form = el("form", { class: "form" },
    el("p", { class: "note wide" }, "Câmpurile cu * sunt necesare pentru fișierul XML."),
    starred(select("operation", "Tip operațiune", codes.operations)), starred(input("partner_country", "Țara partenerului", { placeholder: "ex. RO" })), starred(input("partner_code", "Cod fiscal partener (CUI / CNP)")),
    starred(input("partner_name", "Denumire partener", { list: "transport-partners" })), starred(input("date", "Data început", { type: "date" })), starred(input("vehicle", "Nr. înmatriculare", { placeholder: "ex. CJ01ABC" })),
    input("trailer_1", "Remorca 1"), input("trailer_2", "Remorca 2"),
    el("label", {}, "Aleg transportatorul din listă", el("select", { name: "_carrier" }, el("option", { value: "" }, ""), ...carriers.map((c) => el("option", { value: c.id }, c.id ? `${c.code} ${c.name}` : `${c.name} (societatea)`)))),
    starred(input("carrier_country", "Țara transportatorului", { placeholder: "ex. RO" })), input("carrier_code", "Cod fiscal transportator"), starred(input("carrier_name", "Transportator")),
    input("reference", "Referință declarant"), place("start", "Încărcare"), place("end", "Descărcare"),
    starred(select("document_type", "Tip document", codes.documentTypes)), input("document_number", "Nr. document"), starred(input("document_date", "Data documentului", { type: "date" })),
    input("document_notes", "Observații document"), select("document2_type", "Al doilea document", codes.documentTypes), input("document2_number", "Nr. al doilea document"),
    input("document2_date", "Data celui de-al doilea document", { type: "date" }),
    input("previous_uit", "UIT al notificării anterioare"), input("previous_notes", "Observații notificare anterioară"),
    check("Declarare după avaria sistemului", "post_failure", saved.post_failure === "da"), names);

  const rule = () => codes.operationRules.find((r) => r.code === form.querySelector("[name=operation]").value);
  const placesBox = el("div");
  let places = { own: [], partner: [] };
  const partnerFound = () => partners.find((p) => p.name === form.querySelector("[name=partner_name]").value.trim() && p.side === (inbound() ? "suppliers" : "customers"))
    ?? partners.find((p) => p.name === form.querySelector("[name=partner_name]").value.trim());
  const offered = (side) => {
    const headOf = (who) => ({ code: "SEDIU", county: who.county, city: who.city, street: who.address, postal_code: "" });
    if (atCompany(side)) return [headOf(firm), ...places.own];
    const found = partnerFound();
    return [...(found && found.country === "RO" ? [headOf(found)] : []), ...places.partner];
  };
  const fillPlaces = async () => {
    const found = partnerFound();
    places = { own: await book("GET", "/places"), partner: found ? await book("GET", `/places${query({ partner: found.id })}`) : [] };
    for (const side of ["start", "end"]) {
      const list = offered(side);
      form.querySelector(`[name=_${side}_place]`).replaceChildren(el("option", { value: "" }, ""),
        ...list.map((p, at) => el("option", { value: String(at) }, `${p.code} ${p.name ?? ""} ${p.city}`.replace(/\s+/g, " "))));
    }
  };
  /** Shows the fields that the operation takes. */
  const adjust = () => {
    const current = rule();
    for (const side of ["start", "end"]) {
      const kind = current?.[side] ?? "address";
      const set = form.querySelector(`[data-side=${side}]`);
      for (const node of set.querySelectorAll("[data-kind=address]")) node.hidden = kind !== "address";
      set.querySelector(".border").hidden = kind !== "border";
      set.querySelector(".customs").hidden = kind !== "customs";
    }
    for (const name of ["previous_uit", "previous_notes"]) form.querySelector(`[name=${name}]`).closest("label").hidden = current ? !current.previous : false;
    drawLines();
  };

  /** A national transport names the county of the company, so its lack is said at once. */
  const missingCounty = () => {
    if (NATIONAL.includes(operation()) && !firm.county) say("Județ necompletat în ecranul Configurare societăți", true);
  };
  /** A transfer is between places of the company, which is its own partner. */
  const ownTransfer = () => {
    if (operation() !== "32") return;
    set("partner_country", "RO");
    set("partner_code", firm.tax_code.replace(/\D/g, ""));
    set("partner_name", firm.name);
  };

  const takePartner = (p) => {
    set("partner_country", p.country === "GR" ? "EL" : p.country);
    const digits = p.tax_code.replace(/\D/g, "");
    set("partner_code", p.country !== "RO" ? p.tax_code.replace(/\s/g, "") : digits || "PF");
    set("partner_name", p.name);
  };
  /** An unknown name, or a tax code, offers to add the partner. */
  const addPartner = async () => {
    const typedName = form.querySelector("[name=partner_name]").value.trim();
    const found = partnerFound() ?? partners.find((p) => p.tax_code.replace(/\D/g, "") === typedName.replace(/^RO/i, "") && typedName);
    if (found) { takePartner(found); return fillPlaces(); }
    if (!typedName || operation() === "32") return;
    const supplier = inbound();
    const side = supplier ? "suppliers" : "customers";
    if (!await ask(`Acest ${supplier ? "furnizor" : "client"} nu este introdus. Îl adăugăm?`)) return;
    const code = /^(RO)?\d{2,13}$/i.test(typedName) ? typedName.toUpperCase() : "";
    const country = form.querySelector("[name=partner_country]").value.trim() || "RO";
    // A typed tax code fetches the data of ANAF, when the company is connected.
    const answer = code ? await fetchByCode(code, country) : null;
    const data = answer?.register;
    let partner = await book("POST", `/${side}`, {
      name: data?.name || typedName, tax_code: answer?.tax_code ?? code, country,
      ...(data && { county: data.county, city: data.city, address: data.address, trade_register: data.trade_register }),
    });
    if (data) partner = await recordCheck(side, partner);
    partners.push({ ...partner, side });
    takePartner(partner);
    await fillPlaces();
  };

  const body = el("div");
  function drawLines() {
    const purposes = rule()?.purposes ?? codes.purposes.map(([code]) => String(code));
    body.replaceChildren(el("table", { class: "lines" },
      el("thead", {}, el("tr", {}, ...lineFields.map(([, label]) => el("th", {}, label)), el("th", {}, ""))),
      el("tbody", {}, ...lines.map((line, at) => el("tr", {}, ...lineFields.map(([key, label]) => {
        const change = (e) => { line[key] = numberFields.includes(key) ? typed(e.target.value) : e.target.value; };
        let node;
        if (key === "purpose") {
          const list = codes.purposes.filter(([code]) => purposes.includes(String(code)) || String(code) === line.purpose);
          node = el("select", { onchange: change }, ...options(list).map(([v, t]) => el("option", { value: v, selected: v === line[key] }, t)));
        } else if (key === "item_type") {
          node = el("select", { onchange: change }, el("option", { value: "" }, "Nedefinit"), ...types.map((t) => el("option", { value: t.code, selected: t.code === line.item_type }, t.name)));
        } else if (key === "article") {
          node = el("select", { onchange: (e) => {
            const item = items.find((i) => i.id === Number(e.target.value));
            if (!item) return;
            // The article gives its name, unit, NC code, type and weight.
            const weight = Number(item.weight) * Number(line.quantity || 1);
            Object.assign(line, { name: item.name, unit: item.unit, nc_code: item.nc_code, item_type: item.item_type },
              weight > 0 ? { net: two(weight), gross: two(weight) } : {});
            drawLines();
          }, "data-key-name": "item" }, el("option", { value: "" }, ""), ...items.map((i) => el("option", { value: i.id, ...optionData(i) }, i.name)));
        } else if (key === "nc_code") {
          // The code comes from the article, or is looked up in the nomenclature.
          node = el("input", { value: line[key] ?? "", size: 9, list: "transport-nc", onchange: change, oninput: guarded(async (e) => {
            const text = e.target.value.trim();
            if (text.length < 2) return;
            const found = await book("GET", `/goods/codes${query({ list: "nc", query: text })}`);
            ncList.replaceChildren(...found.map((c) => el("option", { value: c.code }, `${c.code} ${c.name}`)));
          }) });
        } else {
          node = el("input", { value: line[key] ?? "", size: key === "name" ? 24 : 9, onchange: change });
        }
        node.setAttribute("aria-label", `${label} ${at + 1}`);
        return el("td", {}, node);
      }), el("td", {}, button("Șterg", () => { lines.splice(at, 1); drawLines(); })))))));
  }

  form.querySelector("[name=operation]").addEventListener("change", guarded(async () => { ownTransfer(); adjust(); await fillPlaces(); missingCounty(); }));
  form.querySelector("[name=partner_name]").addEventListener("change", guarded(addPartner));
  form.querySelector("[name=_carrier]").addEventListener("change", (e) => {
    const carrier = carriers.find((c) => c.id === Number(e.target.value));
    if (!carrier) return;
    set("carrier_country", carrier.country === "GR" ? "EL" : carrier.country);
    set("carrier_code", carrier.country === "RO" ? carrier.tax_code.replace(/\D/g, "") : carrier.tax_code.replace(/\s/g, ""));
    set("carrier_name", carrier.name);
  });
  for (const side of ["start", "end"]) {
    form.querySelector(`[name=_${side}_place]`).addEventListener("change", (e) => {
      const chosen = e.target.value === "" ? null : offered(side)[Number(e.target.value)];
      if (!chosen) return;
      for (const [key] of addressFields) set(`${side}_${key}`, "");
      set(`${side}_county`, chosen.county);
      set(`${side}_city`, chosen.city);
      set(`${side}_street`, chosen.street);
      set(`${side}_postal`, chosen.postal_code);
    });
  }
  adjust();
  guarded(fillPlaces)();
  const showPlaces = async (company) => {
    const found = partnerFound();
    if (!company && !found) return say("Alegeți întâi partenerul din listă", true);
    placesBox.replaceChildren(await placesPanel(company ? null : found.id, company ? firm.name : found.name, async () => { await fillPlaces(); placesBox.replaceChildren(); }));
  };
  // Enter in an emptied street opens the addresses of that side, to define one to choose.
  for (const side of ["start", "end"]) {
    const street = form.querySelector(`[name=${side}_street]`);
    street?.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" || street.value.trim()) return;
      event.preventDefault();
      event.stopPropagation();
      guarded(() => showPlaces(atCompany(side)))();
    });
  }

  const save = async () => {
    const result = await book(record ? "PUT" : "POST", `/transports${record ? `/${record.id}` : ""}`, { fields: read(), lines });
    app.transportId = result.id;
    await reload();
    say("Notificarea a fost salvată");
  };
  // What was typed goes: a new notification closes, a saved one shows again as it was saved.
  const actions = el("div", { class: "bar actions" },
    button("_Salvez", save, { class: "main", disabled: locked }),
    button("_Renunț", drop, { class: "keep" }),
    button("Linie nouă", () => {
      lines.push({ name: "", purpose: "", nc_code: "", unit: "KG", quantity: "1.00", net: "0.00", gross: "0.00", value: "0.00", notes: "", item_type: "" });
      drawLines();
    }, { disabled: locked }),
    button("Adrese partener", () => showPlaces(false)),
    button("Adrese societate", () => showPlaces(true)));
  if (!record) return el("div", { class: "transport" }, el("h2", {}, "Notificare nouă"), form, body, actions, placesBox, ncList);

  const step = (path, message) => async (bodyOf = {}) => {
    const result = await book("POST", `/transports/${record.id}/${path}`, bodyOf);
    await reload();
    if (result?.xml) download(result);
    else if (message) say(message);
    return result;
  };
  actions.append(
    button("Generare XML", async () => { const file = await book("POST", `/transports/${record.id}/file`, {}); await reload(); download(file); }, { disabled: locked }),
    button("Transmitere notificare", async () => {
      if (!connected) {
        // As the reference program: without the access code the file is made all the same.
        const file = await book("POST", `/transports/${record.id}/file`, {});
        await reload();
        download(file);
        return say("Nu există cod de acces SPV asociat acestei firme. Fișierul a fost generat: încărcați-l manual în SPV, apoi scrieți codul UIT primit", true);
      }
      await book("POST", `/transports/${record.id}/send`, {});
      await reload();
      return say("Notificarea a fost transmisă. Verificați starea pentru răspunsul din SPV");
    }, { disabled: locked }),
    button("Verific starea", () => step("check")(), { disabled: !busy || !connected }),
    button("Corectez", () => step("correction", "Modificați datele și transmiteți corecția")(), { disabled: !record.uit || busy || !["sent", "accepted"].includes(record.state) }),
    button("Șterg codul UIT", () => step("deletion", "Ștergerea a fost transmisă")(), { disabled: !record.uit || busy, class: "loses" }),
    button("Șterg notificarea", async () => {
      if (!await ask("Ștergeți notificarea?")) return;
      await book("DELETE", `/transports/${record.id}`);
      app.transportId = null;
      await reload();
    }, { disabled: Boolean(record.uit) || busy }));

  const after = el("div", {}, ...(record.message ? [el("p", { class: "bad" }, record.message)] : []),
    // A refused correction keeps the code: it is deleted before the data is sent again.
    ...(record.state === "rejected" && record.uit ? [el("p", { class: "note" }, "Notificarea are încă un cod UIT. Ștergeți-l cu „Șterg codul UIT” înainte de a transmite din nou.")] : []),
    ...(record.uit && record.state !== "confirmed" ? [el("p", { class: "note" }, "Codul UIT este considerat valid când starea ajunge la „4/4 - Confirmat”. El însoțește transportul și înainte de aceea.")] : []));
  const uit = el("form", { class: "form" }, field("Cod UIT primit din SPV", "uit", record.uit, { readonly: busy }),
    choice("Tip confirmare", "kind", [["10", "10 Confirmat"], ["20", "20 Confirmat parțial"], ["30", "30 Infirmat"]], "10"),
    field("Observații confirmare", "notes", ""));
  uit.append(el("div", { class: "bar" },
    button("Salvez codul UIT", async () => { await book("PUT", `/transports/${record.id}/uit`, { uit: values(uit).uit }); await reload(); say("Salvat"); }, { disabled: busy }),
    button(connected ? "Transmit confirmarea" : "Fișier de confirmare", async () => {
      const { kind, notes } = values(uit);
      await step("confirmation", "Confirmarea a fost transmisă. Verificați starea pentru răspunsul din SPV")({ kind, notes });
    }, { disabled: !record.uit || busy || (connected && record.state !== "accepted") })));
  const vehicle = el("form", { class: "form" }, field("Noul număr de înmatriculare", "vehicle", ""), field("Remorca 1 nouă", "trailer_1", ""), field("Remorca 2 nouă", "trailer_2", ""),
    field("Data modificării", "changed", "", { type: "datetime-local" }), field("Observații modificare", "notes", ""));
  vehicle.append(el("div", { class: "bar" }, button("Modific vehiculul", () => step("vehicle", "Modificarea a fost transmisă")(values(vehicle)), { disabled: !record.uit || busy })));
  after.append(uit, el("h2", {}, "Modificare vehicul"), vehicle);
  return el("div", { class: "transport" }, el("h2", {}, `Notificarea ${record.id}`), form, body, actions, placesBox, after, ncList);
}

async function etransport(root) {
  const reload = () => open("etransport");
  const [rows, codes, customers, suppliers, items, types, status] = await Promise.all(
    ["/transports", "/fiscal-codes", "/customers", "/suppliers", "/items", "/item-types", "/spv/status"].map((path) => book("GET", path)));
  const partners = [...customers.map((p) => ({ ...p, side: "customers" })), ...suppliers.map((p) => ({ ...p, side: "suppliers" }))];
  const connected = status.enabled && status.connected;
  const data = { codes, partners, items, types, firm: app.firm, connected };
  const current = rows.find((r) => r.id === app.transportId);
  const holder = el("div");
  const edit = (record) => holder.replaceChildren(transportForm(record, data, reload, () => {
    const kept = record ?? rows.find((r) => r.id === app.transportId);
    if (kept) edit(kept); else holder.replaceChildren();
  }));
  const add = () => {
    edit(null);
    holder.querySelector("[name=operation]").focus();
  };
  const operation = (code) => `${code} ${codes.operations.find(([value]) => String(value) === code)?.[1] ?? ""}`.trim();
  const table = grid([{ title: "Nr.", num: true, show: (r) => r.id }, { title: "Operațiune", show: (r) => operation(r.fields.operation ?? "") },
    { title: "Partener", show: (r) => r.fields.partner_name ?? "" }, { title: "Document", show: (r) => r.fields.document_number ?? "" },
    { title: "Stare", show: stateText }, text("Cod UIT", "uit")], rows,
  { selected: (r) => r.id === app.transportId, onselect: guarded((r) => { app.transportId = r.id; edit(r); }) });
  const messages = el("div");
  const list = button("Mesaje e-Transport din SPV", async () => {
    const found = await book("GET", `/transports/messages${query({ days: 60 })}`);
    messages.replaceChildren(el("h2", {}, "Mesaje din SPV"), grid([text("UIT", "uit"), text("ID încărcare", "upload_id"), { title: "Data", show: (m) => m.created },
      text("Partener", "partner"), text("Vehicul", "vehicle"), text("Erori", "notes")], found));
  }, { disabled: !connected });
  // Only an Admin sees or renews the access code.
  const access = el("div");
  const showAccess = async () => access.replaceChildren(connection(await book("GET", "/spv/status"), reload));
  show(root, "e-Transport", el("p", { class: "note" }, connected
    ? "Conectat la SPV: notificările se transmit din program."
    : "Programul nu este conectat la SPV: generați fișierul și încărcați-l manual, apoi scrieți codul UIT."),
    accessPrompt(status, "etransport", showAccess),
    el("div", { class: "bar" }, button("_Adaug", add), list, app.user.admin ? button("Cod de acces SPV", showAccess) : null),
    access, table, holder, messages);
  if (current) edit(current);
}

export const etransportScreens = { etransport };
