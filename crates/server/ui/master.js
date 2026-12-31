// The master lists.
import { taxKinds } from "./people.js";
import { editExtras, vatChange } from "./company.js";
import { codeInput, codeLists, flagFields, offers } from "./goods.js";
import { lotsWindow } from "./lots.js";
import { partnerNotes } from "./hover.js";
import { importInto } from "./importing.js";
import { printSheet, table } from "./panel.js";
import { barcodeBars } from "./retail.js";
import { checkColumns, onlyTheCode, verifyAllBar } from "./online.js";
import { editRecipe } from "./recipes.js";
import { app, ask, book, button, check, choice, decimal, detailsButton, digitsOnly, el, field, flag, grid, guarded, idOrNull, ifAny, inputs, lookup, nameColumn, nextCode, open, orNull, percent, query, quickSearch, refresh, say, short, show, sided, text, typed, values, withList } from "./ui.js";

/** A master list with its edit form. `form` fills the form and returns the reader of its values. */
async function registry(root, { title, path, columns, blank, form, key = (r) => r.id, rowClass, tabs = [], actions = [], details = null }) {
  const rows = await book("GET", path);
  let selected = null;
  const state = ((app.registries ??= {})[path] ??= { details: false });
  const panel = el("aside", { class: "details" });
  const shown = () => { if (details) panel.replaceChildren(...details(selected).map(([label, value]) => el("label", {}, label, el("output", {}, value ?? "")))); };
  const holder = el("div", { class: "registry-holder" });
  const one = (record) => `${path}/${encodeURIComponent(key(record))}`;
  const edit = async (record, isNew) => {
    const node = el("form", { class: "form" });
    const read = await form(node, record, isNew);
    node.append(el("div", { class: "bar" },
      button("_Salvez", async () => {
        const saved = await book(isNew ? "POST" : "PUT", isNew ? path : one(record), read());
        await read.after?.(saved, record);
        await refresh();
        await open(app.screen);
        say(`Salvat: ${saved.code} ${saved.name}`);
      }, { class: "main" }),
      button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(node);
    node.querySelector("input:not([readonly])").focus();
  };
  const onSelected = (work) => () => (selected ? work(selected) : say("Selectați o linie", true));
  const table = grid(columns, rows, { remember: (r) => { selected = r; shown(); }, rowClass });
  shown();
  show(root, title, ...tabs,
    el("div", { class: "bar" },
      button("_Adaug", async () => edit(await blank(), true)),
      button("_Modific", onSelected((r) => edit(r, false))),
      button("_Șterg", onSelected(async (r) => {
        if (!(await ask(`Ștergeți ${r.code} ${r.name}?`))) return;
        await book("DELETE", one(r));
        await refresh();
        await open(app.screen);
      })),
      ...actions.map(([label, work]) => button(label, onSelected((r) => work(r, holder)))),
      ...(details ? [detailsButton(panel, state)] : []),
      quickSearch(() => table)),
    holder, details ? sided(table, panel, state) : table);
}

// Every country that the browser knows by name, Romania first; Northern Ireland has a code of its
// own for VAT.
const regions = new Intl.DisplayNames(["ro"], { type: "region", fallback: "none" });
const letters = [..."ABCDEFGHIJKLMNOPQRSTUVWXYZ"];
const outdated = new Set(["AC", "BU", "CP", "CS", "CQ", "DD", "DG", "DY", "EA", "EU", "EZ", "FX", "HV", "IC", "NH", "QO", "RH", "SU", "TA", "TP", "UK", "UN", "VD", "XA", "XB", "YD", "YU", "ZR", "ZZ"]);
const countries = [["RO", "România"], ...letters.flatMap((a) => letters.map((b) => `${a}${b}`)).filter((code) => code !== "RO" && !outdated.has(code) && regions.of(code))
  .map((code) => [code, regions.of(code)]), ["XI", "Irlanda de Nord"]].sort(([x, a], [y, b]) => (y === "RO") - (x === "RO") || a.localeCompare(b, "ro"));
const counties = [["AB", "Alba"], ["AR", "Arad"], ["AG", "Argeș"], ["BC", "Bacău"], ["BH", "Bihor"], ["BN", "Bistrița-Năsăud"], ["BT", "Botoșani"], ["BV", "Brașov"], ["BR", "Brăila"], ["BZ", "Buzău"], ["CS", "Caraș-Severin"], ["CL", "Călărași"], ["CJ", "Cluj"], ["CT", "Constanța"], ["CV", "Covasna"], ["DB", "Dâmbovița"], ["DJ", "Dolj"], ["GL", "Galați"], ["GR", "Giurgiu"], ["GJ", "Gorj"], ["HR", "Harghita"], ["HD", "Hunedoara"], ["IL", "Ialomița"], ["IS", "Iași"], ["IF", "Ilfov"], ["MM", "Maramureș"], ["MH", "Mehedinți"], ["B", "București"], ["MS", "Mureș"], ["NT", "Neamț"], ["OT", "Olt"], ["PH", "Prahova"], ["SM", "Satu Mare"], ["SB", "Sibiu"], ["SV", "Suceava"], ["SJ", "Sălaj"], ["TR", "Teleorman"], ["TM", "Timiș"], ["TL", "Tulcea"], ["VS", "Vaslui"], ["VN", "Vrancea"], ["VL", "Vâlcea"]];
const codeList = (id, list) => el("datalist", { id }, ...list.map(([code, name]) => el("option", { value: code }, name)));
const statuses = [["active", "Activ"], ["blocked", "Blocat"], ["warning", "Cu avertizare la operare"], ["affiliate", "Entitate afiliată"]];
const isCnp = (text) => /^\d{13}$/.test(text.trim());

/** Suppliers and customers: one screen with a few fields of their own. */
async function partners(root, kind) {
  const customer = kind === "customers";
  // Before a company is chosen there are no settings, and no partners either.
  const synthetic = app.auto?.[kind] ?? (customer ? "4111" : "401");
  const usualAccount = (code) => (code ? `${synthetic}.${code}` : "");
  const [agents, groups, note] = await Promise.all([book("GET", "/agents"), book("GET", `/groups/${kind}`), app.firm ? partnerNotes(kind) : () => ""]);
  const contact = [["country", "Țara"], ["county", "Județ"], ["city", "Localitate"], ["address", "Adresa"], ["iban", "Cont bancar"], ["bank", "Banca"], ["phone", "Telefon"], ["email", "Email"], ["trade_register", "Nr. Reg. Com."]];
  const delegate = customer ? [["delegate", "Delegat"], ["id_series", "Seria C.I."], ["id_number", "Nr. C.I."], ["id_issuer", "Eliberat de"], ["vehicle", "Mijloc transport"]] : [];
  const checked = app.firm ? await checkColumns(kind) : [];
  await registry(root, {
    title: customer ? "Clienți" : "Furnizori",
    path: `/${kind}`,
    tabs: verifyAllBar(kind, `Verificare toți ${customer ? "clienții" : "furnizorii"}`),
    // The register of ANAF, only for a company whose connection is on. A partner of another
    // state is asked about in VIES, once an Admin turned that on.
    actions: [["Verificare", async (r) => {
      const abroad = r.country && r.country !== "RO";
      if (abroad && (await book("GET", "/vies")).enabled) {
        if (!r.tax_code.trim()) return say("Completați codul fiscal al partenerului", true);
        const found = await book("POST", "/vies/check", { country: r.country, code: r.tax_code });
        const proof = found.consultation ? `, consultarea ${found.consultation}` : "";
        return say(`${r.name}: codul de TVA este ${found.valid ? "valid" : "nevalid"} în VIES${proof}`, !found.valid);
      }
      const { checked: found, register } = await book("POST", `/partner-verification/${kind}/${r.id}`, {});
      await open(app.screen);
      say(`${found.name}: ${found.message}. ${onlyTheCode}`, Boolean(register?.inactive) || !register);
    }]],
    columns: [
      ...[["code", "Cod"], ["name", "Denumire"], ["tax_code", "Cod fiscal / CNP"], ["account", "Cont analitic"], ...contact].map(([key, title]) =>
        // Code and name stay in sight while the row, wider than the window, is typed.
        (key === "name" ? { ...text(title, key), class: "pinned named", tip: (r) => note(r.id) } : key === "code" ? { ...text(title, key), class: "pinned" } : text(title, key))),
      nameColumn("Agent", "agent", agents),
      ...ifAny(groups, () => nameColumn("Grupa", "group", groups)),
      ...delegate.map(([key, title]) => text(title, key)),
      ...(customer ? [percent("Disc. (%)", "discount")] : []),
      ...checked,
    ],
    blank: async () => ({ code: await nextCode(kind), country: "RO", status: "active", due_days: 0, discount: "0.00", balance_limit: "0.00", addresses: [] }),
    form: (node, p, isNew) => {
      let usual = usualAccount(p.code);
      const account = field("Cont analitic", "account", p.account ?? usual, { list: "account-list" });
      const code = field("Cod", "code", p.code, { readonly: !isNew, oninput: (e) => {
        const input = account.querySelector("input");
        const next = usualAccount(e.target.value.trim());
        if (input.value === usual) input.value = next;
        usual = next;
      } });
      const taxKind = customer ? null : choice("Tip impozit", "tax_kind", taxKinds(p.tax_kind ?? ""), p.tax_kind ?? "");
      if (taxKind) taxKind.hidden = !isCnp(p.tax_code ?? "");
      const addresses = el("fieldset", {}, el("legend", {}, "Adrese de livrare"));
      const adder = el("div", { class: "bar" }, button("Adresă _nouă", () => addAddress().querySelector("input").focus()));
      const addAddress = (a = {}) => {
        const line = el("div", { class: "bar address" },
          el("label", {}, "Cod adresă", el("input", { "data-line": "code", value: a.code, title: "Un GLN de 13 cifre ajunge în factura electronică" })),
          el("label", {}, "Adresa de livrare", el("input", { "data-line": "address", value: a.address, required: true })),
          el("label", {}, "Localitate livrare", el("input", { "data-line": "city", value: a.city })),
          el("label", {}, "Județ livrare", el("input", { "data-line": "county", value: a.county, size: 4 })),
          el("label", {}, "Cod poștal livrare", el("input", { "data-line": "postal_code", value: a.postal_code, size: 7 })),
          el("label", {}, "Loc de livrare", el("input", { "data-line": "name", value: a.name })),
          el("label", {}, "Telefon livrare", el("input", { "data-line": "phone", value: a.phone, size: 12 })),
          el("label", {}, "Email livrare", el("input", { "data-line": "email", value: a.email })),
          button("Elimin adresa", () => line.remove()));
        addresses.insertBefore(line, adder);
        return line;
      };
      addresses.append(adder);
      p.addresses?.forEach(addAddress);
      node.append(code,
        field("Denumire", "name", p.name ?? "", { title: note(p.id) }),
        field("Cod fiscal / CNP", "tax_code", p.tax_code ?? "", { oninput: (e) => { if (taxKind) taxKind.hidden = !isCnp(e.target.value); } }),
        account,
        ...inputs(contact.map(([key, label]) => (key === "country" ? [key, label, { list: "country-list", maxlength: 2, required: true }] : key === "county" ? [key, label, { list: "county-list" }] : [key, label])), p),
        codeList("country-list", countries), codeList("county-list", counties),
        lookup("Agent", "agent", agents, p.agent),
        ...ifAny(groups, () => lookup("Grupa", "group", groups, p.group)),
        ...inputs(delegate, p),
        ...(customer ? [field("Disc. (%)", "discount", short(p.discount), { inputmode: "decimal" })] : []),
        el("fieldset", {}, el("legend", {}, "Detalii"),
          field("Zile scadență", "due_days", p.due_days, { inputmode: "numeric", maxlength: 4, oninput: digitsOnly }),
          choice("Stare", "status", statuses, p.status),
          customer ? field("Limită de sold", "balance_limit", p.balance_limit, { inputmode: "decimal" }) : taxKind,
          field("Informații suplimentare", "notes", p.notes ?? "")),
        ...(customer ? [addresses] : []));
      const read = () => {
        const v = values(node);
        // As the reference program, a partner has a country of the list.
        const country = v.country.trim().toUpperCase();
        if (!countries.some(([code]) => code === country)) throw new Error(country ? `Țara „${country}” nu este în listă` : "Completați țara");
        return {
          ...v,
          account: v.account || null,
          agent: idOrNull(v.agent),
          group: idOrNull(v.group),
          due_days: Number(v.due_days),
          discount: v.discount || "0",
          balance_limit: typed(v.balance_limit ?? ""),
          addresses: [...addresses.querySelectorAll(".address")].map((line) => Object.fromEntries([...line.querySelectorAll("[data-line]")].map((i) => [i.dataset.line, i.value.trim()]))),
        };
      };
      // The account keeps its name until the user says that it follows the partner.
      read.after = async (saved, before) => {
        const known = app.accounts.find((a) => a.symbol === saved.account);
        if (isNew || !known || before.name === saved.name || known.name === saved.name) return;
        if (await ask(`Contul ${saved.account} se numește „${known.name}”. Îi dau denumirea „${saved.name}”?`, true)) {
          await book("PUT", "/accounts", { ...known, name: saved.name });
          known.name = saved.name;
        }
      };
      return read;
    },
    details: (p) => [["Zile scadență", p?.due_days], ["Stare", statuses.find(([k]) => k === p?.status)?.[1]],
      customer ? ["Limită de sold", p?.balance_limit] : ["Tip impozit", taxKinds(p?.tax_kind ?? "").find(([k]) => k === (p?.tax_kind ?? ""))[1]], ["Informații suplimentare", p?.notes]],
  });
}

const agentFields = [["code", "Cod"], ["name", "Denumire"], ["phone", "Telefon"], ["id_series", "Seria C.I."], ["id_number", "Nr. C.I."], ["id_issuer", "Eliberat de"], ["vehicle", "Mijloc transport"]];
const warehouseKinds = [["value", "Global-valorică"], ["quantity", "Cantitativ-valorică"]];
const analytics = ["371", "378", "4428", "607", "707"].map((s) => [`analytic_${s}`, `Analitic ${s}`]);
const analyticOf = (name) => `Contul analitic ${name.slice("analytic_".length)} folosit pentru această gestiune`;
const typeAccounts = [["account", "Cont articol"], ["difference_account", "Diferențe"], ["vat_account", "TVA neexigibilă"], ["expense_account", "Cheltuieli"], ["income_account", "Venituri"]];
const typeFlags = [["purchasable", "Aprovizionabil"], ["consumable", "Consumabil"], ["sellable", "Vandabil"], ["produced", "Produs"], ["unstocked", "Nestocat"]];
const groupTabs = [["activities", "Activități / Centre de profit"], ["projects", "Proiecte"], ["suppliers", "Grupe furnizori"], ["customers", "Grupe clienți"], ["items", "Grupe articole"]];


export const master = {
  suppliers: (root) => partners(root, "suppliers"),
  customers: (root) => partners(root, "customers"),

  agents: (root) => registry(root, {
    title: "Agenți",
    path: "/agents",
    columns: agentFields.map(([key, title]) => text(title, key)),
    blank: async () => ({ code: await nextCode("agents") }),
    form: (node, agent, isNew) => {
      node.append(...inputs(agentFields, agent, isNew));
      return () => values(node);
    },
  }),

  async warehouses(root) {
    const activities = await book("GET", "/groups/activities");
    await registry(root, {
      title: "Gestiuni",
      path: "/warehouses",
      columns: [text("Cod", "code"), text("Denumire", "name"),
        { title: "Tip gestiune", show: (w) => warehouseKinds.find(([kind]) => kind === w.kind)[1] },
        text("Gestionar", "keeper"), flag("La preț de vânzare", "at_sale_price"),
        ...analytics.map(([key, title]) => ({ ...text(title, key), hint: analyticOf(key) })), percent("TVA %", "vat"),
        ...ifAny(activities, () => nameColumn("Activitate", "activity", activities))],
      blank: async () => ({ code: await nextCode("warehouses"), kind: "quantity", vat: null }),
      form: (node, w, isNew) => {
        node.append(
          ...inputs([["code", "Cod"], ["name", "Denumire"]], w, isNew),
          choice("Tip gestiune", "kind", warehouseKinds, w.kind),
          ...inputs([["keeper", "Gestionar"], ...analytics.map(([key, label]) => [key, label, { list: "account-list", title: analyticOf(key) }])], w),
          field("TVA %", "vat", w.vat === null ? "" : short(w.vat), { inputmode: "decimal" }),
          ...ifAny(activities, () => lookup("Activitate", "activity", activities, w.activity)),
          check("La preț de vânzare", "at_sale_price", w.at_sale_price));
        // A global-value warehouse keeps its stock on analytics of its own, as the reference program has it:
        // their starts and the usual rate are proposed.
        const kind = node.querySelector('[name="kind"]');
        kind.addEventListener("change", () => {
          for (const [name] of analytics) {
            const input = node.querySelector(`[name="${name}"]`);
            const start = `${name.slice("analytic_".length)}.`;
            if (kind.value === "value" && !input.value) input.value = start;
            else if (kind.value !== "value" && input.value === start) input.value = "";
          }
          const vat = node.querySelector('[name="vat"]');
          if (kind.value === "value" && !vat.value) vat.value = "21";
        });
        return () => {
          const v = values(node);
          if (v.kind === "value") {
            const open_ = analytics.find(([name]) => !v[name] || v[name].endsWith("."));
            if (open_) throw new Error(`Analitic invalid la ${open_[0].slice("analytic_".length)}. Completați sufixul.`);
          }
          return { ...v, ...orNull(v, analytics), vat: v.vat || null, activity: idOrNull(v.activity) };
        };
      },
    });
  },

  itemTypes: (root) => registry(root, {
    title: "Tipuri de articole / servicii",
    path: "/item-types",
    key: (t) => t.code,
    columns: [text("Cod", "code"), text("Denumire", "name"),
      ...typeAccounts.map(([key, title]) => text(title, key)), ...typeFlags.map(([key, title]) => flag(title, key))],
    blank: async () => ({ code: await nextCode("item-types") }),
    form: (node, type) => {
      node.append(
        ...inputs([["code", "Cod"], ["name", "Denumire"], ...withList(typeAccounts)], type, false),
        ...typeFlags.map(([key, title]) => check(title, key, type[key])));
      return () => {
        const v = values(node);
        return { ...v, ...orNull(v, typeAccounts) };
      };
    },
  }),

  async items(root) {
    const [types, groups, activities] = await Promise.all(["/item-types", "/groups/items", "/groups/activities"].map((path) => book("GET", path)));
    const [all, warehouses, levels] = app.start
      ? await Promise.all(["/items", "/warehouses", "/stock/current"].map((path) => book("GET", path)))
      : [await book("GET", "/items"), [], []];
    const flags = app.options.lot_tracking ? await book("GET", "/goods/item-flags") : [];
    const followed = new Set(flags.filter((f) => f.lots).map((f) => f.item));
    const held = (item) => levels.filter((l) => l.item === item.id);
    const current = (item) => held(item).reduce((sum, l) => sum + Number(l.quantity), 0);
    const holderOf = () => document.querySelector("#screen > .registry-holder");
    await registry(root, {
      title: "Articole",
      path: "/items",
      actions: [["Re_țetă", (product, holder) => editRecipe(product, holder, types, all)], ["Prețuri", editExtras],
        ...(app.options.lot_tracking ? [["Loturi", (chosen) => (followed.has(chosen.id) ? lotsWindow(chosen) : say(`Articolul ${chosen.name} nu este urmărit pe loturi`, true))]] : []),
        ["Etichete", async (chosen) => {
          app.labels = { tab: "items", all: true, group: "", copies: {}, ticked: new Set([chosen.id]) };
          await open("labels");
        }]],
      tabs: [el("div", { class: "bar" },
        button("Cotă TVA", () => vatChange(types, groups, holderOf())),
        button("Import din fișier", () => importInto("items")),
        button("Liste de oferte", () => offers(holderOf(), all, levels)),
        button("Tipărire cu cod de bare", () => printSheet(el("h1", {}, "Articole cu coduri de bare"), el("p", {}, app.firm.name),
          table(["Cod", "Denumire", "UM", "Preț cu TVA", "Cod de bare"], all.filter((i) => i.barcode).map((i) => [i.code, i.name, i.unit, short(i.price_with_vat, 2),
            el("div", { class: "printed-barcode" }, ...(barcodeBars(i.barcode) ? [barcodeBars(i.barcode)] : []), el("span", {}, i.barcode))])))),
        button("Coduri NC și CPV", () => codeLists(holderOf())),
        check("Blochează codul (pentru scanare)", "lock_code", app.lockCode, { onchange: (e) => { app.lockCode = e.target.checked; } }))],
      columns: [text("Cod", "code"), text("Denumire", "name"), text("UM", "unit"), percent("TVA", "vat"),
        { title: "Tip", show: (i) => types.find((t) => t.code === i.item_type)?.name },
        { title: "Stoc curent", num: true, show: (i) => current(i).toFixed(3), sort: current,
          tip: (i) => held(i).map((l) => `${warehouses.find((w) => w.id === l.warehouse)?.name}: ${short(l.quantity)}`).join("\n") || "Fără stoc" },
        decimal("Preț vânzare", "price", 2), decimal("Preț vânz. + TVA", "price_with_vat", 2),
        flag("Preț în valută", "in_currency"), text("Cod bare", "barcode"), text("Cod NC", "nc_code"), text("Cod CPV", "cpv_code"),
        { title: "Cod PLU", num: true, show: (i) => i.plu, sort: (i) => i.plu },
        ...(app.options.lot_tracking ? [{ title: "Cu loturi", show: (i) => (followed.has(i.id) ? "da" : "") }] : []),
        ...ifAny(groups, () => nameColumn("Grupa", "group", groups)),
        ...ifAny(activities, () => nameColumn("Activitate", "activity", activities))],
      blank: async () => ({ code: await nextCode("items"), vat: app.settings.vat === "none" ? "0.00" : "21.00", item_type: types[0]?.code, price: "0.0000", price_with_vat: "0.0000", min_stock: "0.000", weight: "0.000", gross_weight: "0.000" }),
      form: async (node, item, isNew) => {
        const [flagNodes, saveFlags, flagsShown] = await flagFields(item);
        // The price typed last is the one that counts; the program computes the other.
        let source = null;
        const convert = guarded(async () => {
          const v = values(node);
          const from = source ?? "price";
          const prices = await book("GET", `/item-price${query({ vat: v.vat || "21", [from]: v[from] || "0" })}`);
          const other = from === "price" ? "price_with_vat" : "price";
          node.querySelector(`[name="${other}"]`).value = short(prices[other], 2);
        });
        // The button that fills the bar code stands in its cell, right beside it.
        const barcode = field("Cod bare", "barcode", item.barcode ?? "", { "aria-label": "Cod bare" });
        barcode.append(button("_Generează", async () => {
          if (values(node).barcode && !(await ask("Înlocuiesc codul de bare existent?"))) return;
          node.querySelector('[name="barcode"]').value = await book("GET", `/barcode${query({ code: values(node).code })}`);
        }, { class: "make", title: "Generează cod de bare din codul articolului", "aria-label": "Generează cod de bare" }));
        const sale = (label, name) => field(label, name, short(item[name], 2), { inputmode: "decimal", oninput: () => { source = name; }, onchange: convert });
        node.append(
          ...inputs([["code", "Cod", { readonly: !isNew || app.lockCode }], ["name", "Denumire"], ["unit", "UM", { list: "unit-list" }]], item, isNew),
          field("TVA %", "vat", short(item.vat), { inputmode: "decimal", oninput: () => { source ??= "price"; }, onchange: convert }),
          choice("Tip", "item_type", types.map((t) => [t.code, `${t.code} ${t.name}`]), item.item_type),
          sale("Preț vânzare", "price"), sale("Preț vânz. + TVA", "price_with_vat"),
          check("Preț în valută", "in_currency", item.in_currency),
          barcode,
          ...inputs([["plu", "Cod PLU", { type: "number", min: "0", step: "1" }]], item),
          codeInput("Cod NC", "nc_code", "nc", item.nc_code ?? ""),
          codeInput("Cod CPV", "cpv_code", "cpv", item.cpv_code ?? ""),
          ...ifAny(groups, () => lookup("Grupa", "group", groups, item.group)),
          ...ifAny(activities, () => lookup("Activitate", "activity", activities, item.activity)),
          el("fieldset", {}, el("legend", {}, "Detalii"),
            field("Stoc minim", "min_stock", short(item.min_stock), { inputmode: "decimal" }),
            field("Greutate netă (kg)", "weight", short(item.weight), { inputmode: "decimal" }),
            field("Greutate brută (kg)", "gross_weight", short(item.gross_weight), { inputmode: "decimal" }),
            ...inputs([["notes", "Informații suplimentare"]], item),
            ...flagNodes,
            check("Blocat", "blocked", item.blocked)));
        const type = node.querySelector('[name="item_type"]');
        type.addEventListener("change", () => flagsShown(type.value));
        flagsShown(type.value);
        // With stock movements the type stays what it is, so it cannot be chosen.
        if (!isNew && (await book("GET", `/items/${item.id}/extras`)).moved) type.disabled = true;
        const read = () => {
          const v = values(node);
          const sent = (name) => (source && source !== name ? null : v[name] || "0");
          return {
            ...v,
            vat: v.vat || null,
            price: sent("price"),
            price_with_vat: sent("price_with_vat"),
            group: idOrNull(v.group),
            activity: idOrNull(v.activity),
            min_stock: v.min_stock || "0",
            weight: v.weight || "0",
            gross_weight: v.gross_weight || "0",
            plu: Math.trunc(Number(v.plu)) || 0,
          };
        };
        read.after = (saved) => saveFlags(saved, values(node));
        return read;
      },
    });
  },

  groups(root) {
    const tab = app.groupTab;
    const fields = [["code", "Cod"], ["name", "Denumire"], ...(tab === "activities" ? [["caen", "Cod CAEN"]] : [])];
    return registry(root, {
      title: "Grupe",
      path: `/groups/${tab}`,
      tabs: [el("div", { class: "bar" }, ...groupTabs.map(([key, label]) => button(label, async () => {
        app.groupTab = key;
        await open("groups");
      }, { "aria-pressed": String(key === tab) })))],
      columns: fields.map(([key, title]) => text(title, key)),
      rowClass: (g) => (g.code.includes(".") ? "detail" : ""),
      blank: async () => ({ code: "" }),
      form: (node, group, isNew) => {
        // No code is proposed for a group: its dots say under which one it stands.
        const rule = { placeholder: "ex. 01", maxlength: "18", title: "Cel mult 18 litere și cifre. 01.02 este o subgrupă a grupei 01." };
        node.append(...inputs(fields.map(([key, label]) => [key, label, key === "code" ? rule : {}]), group, isNew));
        if (tab === "activities") {
          // The activities that declaration 394 shows apart, as the manual lists them.
          const codes = ["1071", "4520", "4730", "47761", "47762", "4932", "55101", "55102", "55103", "56103", "5630", "812", "9313", "9602", "9603"];
          node.append(el("datalist", { id: "d394-caen" }, ...codes.map((c) => el("option", { value: c }))));
          node.querySelector("[name=caen]").setAttribute("list", "d394-caen");
        }
        return () => values(node);
      },
    });
  },
};
