// The star of a field that must be filled tells the truth: every form that adds a record is saved
// with each starred field left empty, which must be refused, and then with the starred fields
// alone, which must be taken. The table below says what each form requires. Nothing here is sent
// to ANAF or to another service. The records go into a copy of the company, deleted at the end.
import assert from "node:assert/strict";

const NOTE = "* se completează obligatoriu";
const COPY = "Societate Stele SRL";

export default async ({ page, screen, title, row, click, settled, questions, problems }) => {
  const api = (method, path, body) => page.evaluate(async ([m, p, b]) => (await import("/auth.js")).api(m, p, b), [method, path, body]);
  const interval = () => page.evaluate(async () => Object.assign((await import("/ui.js")).app, { from: "2026-01-01", to: "2026-03-31" }));
  const closeAll = () => page.evaluate(async () => {
    document.querySelectorAll("dialog[open]").forEach((d) => { d.close(); d.remove(); });
    document.querySelectorAll(".form[data-dirty]").forEach((f) => delete f.dataset.dirty);
    (await import("/windows.js")).closeAll();
  });
  const fresh = async (name) => {
    await closeAll();
    // A tab or a panel that an earlier window was left on would hide the list of this one.
    await page.evaluate(async () => {
      const { app } = await import("/ui.js");
      for (const key of ["assetTab", "holderTab", "setupTab", "employeeList", "vehicleTab", "leaves", "contracts", "maintenanceTab", "efactura", "orders", "deferral", "declarationForm", "declarationTab", "numberingYear", "numberingKind"]) delete app[key];
    });
    await page.evaluate((n) => { import("/ui.js").then((m) => m.open(n)); }, name);
    await settled();
    const asked = page.locator("dialog[open] button.main");
    if (await asked.count() && !(await page.locator("#screen").count())) {
      await asked.first().click();
      await settled();
    }
    await page.locator("#screen").waitFor();
  };

  /** Puts the form under test into `window.form` and tells its fields and their stars. */
  // `saver` are the words of the save button, on a screen with more than one form.
  let saver = null;
  const look = () => page.evaluate((saver) => {
    const forms = [...document.querySelectorAll("#screen .form, dialog[open] .form")].filter((f) => f.checkVisibility()
      && (saver ? [...f.parentElement.querySelectorAll("button")].some((b) => b.textContent === saver) : f.querySelector("button.main, button.saves") || f.closest("dialog")?.querySelector("button.main")));
    // With the words of its button, the form that holds it comes before one that stands beside it.
    const holds = saver ? forms.filter((f) => [...f.querySelectorAll("button")].some((b) => b.textContent === saver)) : [];
    if (holds.length) forms.splice(0, forms.length, ...holds);
    const form = forms.find((f) => f.closest("dialog[open]")) ?? forms.find((f) => f.classList.contains("inline")) ?? forms.findLast((f) => f.closest(".afloat")) ?? forms.at(-1);
    if (!form) return null;
    window.form = form;
    const fields = [...form.querySelectorAll("input[name], select[name], textarea[name], [data-line]")]
      .filter((n) => n.checkVisibility({ visibilityProperty: true }) || n.closest(".cell.behind:not([hidden])") && n.required && !n.readOnly);
    const key = (n) => n.name || `line:${n.dataset.line}`;
    const starred = fields.filter((n) => {
      const label = n.closest("label");
      // A field of a table has its star at the title of its column.
      const cell = !label && n.closest("td");
      if (cell) return n.required && cell.closest("table").tHead.rows[0].cells[cell.cellIndex].classList.contains("must");
      if (!label) return false;
      // A column can hold two fields; its star is that of the one that must be filled.
      if (!label.classList.contains("cell")) return getComputedStyle(label, "::after").content === '"*"';
      const table = label.closest(".grid");
      return n.required && table.querySelectorAll("thead tr:last-child th")[Number(label.style.gridColumn.split(" ")[0]) - 1].classList.contains("must");
    });
    return { stars: [...new Set(starred.map(key))], note: getComputedStyle(form, "::after").content };
  }, saver);
  /** A field of the form under test; `line:name` is one of a line of its own table. */
  const at = (name) => (name.startsWith("line:") ? `[data-line="${name.slice(5)}"]` : `[name="${name}"]`);
  /** Gives fields of the form their values, as typing and leaving them does. `#2` takes the second
   * entry of a list. */
  const put = async (values) => {
    for (const [name, value] of Object.entries(values)) {
      await page.evaluate(([selector, value]) => {
        const input = window.form.querySelector(selector);
        if (!input) throw new Error(`no field ${selector}`);
        if (input.type === "checkbox") input.checked = value;
        else if (input.matches("select") && value.startsWith("#")) {
          input.selectedIndex = Number(value.slice(1)) - 1;
          if (!input.value) throw new Error(`no entry ${value} in the list ${selector}`);
        } else input.value = value;
        for (const kind of ["input", "change"]) input.dispatchEvent(new Event(kind, { bubbles: true }));
      }, [at(name), value]);
      await settled();
    }
  };
  const valueOf = (name) => page.evaluate((selector) => window.form.querySelector(selector).value, at(name));
  const needed = (name, on) => page.evaluate(([selector, on]) => { window.form.querySelector(selector).required = on; }, [at(name), on]);
  /** Presses the save button and tells what was refused. */
  const save = async () => {
    await page.evaluate(async (saver) => {
      document.getElementById("message").replaceChildren();
      for (const old of document.querySelectorAll(".fault")) old.remove();
      const main = saver ? [...window.form.parentElement.querySelectorAll("button")].find((b) => b.textContent === saver)
        : window.form.querySelector("button.main, button.saves") ?? window.form.closest("dialog, .screen").querySelector("button.main");
      const dialogs = document.querySelectorAll("dialog[open]:not(.question)").length;
      // A save that opens a window of its own, as a new key does, waits for that window.
      let done = false;
      const opened = (async () => {
        for (let turn = 0; turn < 400 && !done; turn++) {
          if (document.querySelectorAll("dialog[open]:not(.question)").length > dialogs) return;
          await new Promise((next) => setTimeout(next, 20));
        }
        if (!done) throw new Error("the save does not end");
      })();
      await Promise.race([main.run(new Event("click")), opened]);
      done = true;
    }, saver);
    await settled();
    // What is said beside a field is not said again at the bottom.
    const beside = await page.evaluate(() => [...document.querySelectorAll(".fault")].map((n) => n.textContent));
    const said = [...beside, ...await page.locator("#message .error").allTextContents()].join(" ");
    // A leave is saved also when the payroll of its month cannot be computed again.
    return said.startsWith("Concediul a fost salvat.") ? "" : said;
  };

  const faults = [];
  /**
   * `spec`: the window, the buttons that open the form, what each starred field gets (null keeps
   * what the program proposed), `also` for fields that are set and have no star, `keep` for
   * prefilled fields that are not emptied before the last save.
   */
  const check = async (spec) => {
    const { screen: name, open = ["Adaug"], required = {}, also = {}, keep = [], before, then, saves = true } = spec;
    saver = spec.button ?? null;
    const what = spec.name ?? name;
    if (process.env.STARS && !process.env.STARS.split(",").includes(what)) return;
    const started = Date.now();
    try {
      await fresh(name);
      if (before) await before();
      for (const button of open) {
        await screen.getByRole("button", { name: button, exact: true }).filter({ visible: true }).first().click();
        await settled();
      }
      const seen = await look();
      assert.ok(seen, "no form");
      await put(also);
      if (then) {
        await then();
        await settled();
        await look();
      }
      const given = Object.fromEntries(Object.entries(required).filter(([, v]) => v !== null));
      await put(given);
      const { stars, note } = await look();
      assert.deepEqual([...stars].sort(), Object.keys(required).sort(), "the fields with a star");
      assert.equal(note.includes(NOTE), stars.length > 0, `the line about the stars: ${note}`);
      for (const field of Object.keys(required)) {
        const value = await valueOf(field);
        await put({ [field]: "" });
        const said = await save();
        const found = await page.evaluate(([selector, said]) => {
          const input = window.form.querySelector(selector);
          const label = input.closest("label") ?? input.parentElement;
          const shown = label.dataset.title ?? (input.type === "checkbox" ? label.textContent.replace(input.closest(".fault")?.textContent ?? label.querySelector(".fault")?.textContent ?? "", "").trim()
            : [...label.childNodes].filter((c) => c.nodeType === 3).map((c) => c.textContent).join(" ").trim() || input.getAttribute("aria-label"));
          // A free name stands behind the list of articles of its column, which then has the cursor.
          const at = label.classList.contains("behind") ? document.activeElement.closest(".cell")?.style.gridColumn === label.style.gridColumn : label.contains(document.activeElement);
          return { cursor: at, named: said.includes(`„${shown}”`) };
        }, [at(field), said]);
        assert.deepEqual(found, { cursor: true, named: true }, `${field} empty: ${said}`);
        // Past the check of the form, the program itself refuses it: the star is not wrong.
        await needed(field, false);
        const before_ = problems.length;
        assert.notEqual(await save(), "", `${field} has a star and is taken empty`);
        // An empty choice of a list is a record that the server does not find.
        problems.push(...problems.splice(before_).filter((said) => !/status of 404/.test(said)));
        await needed(field, true);
        await put({ [field]: value });
        await put(given);
      }
      if (!saves) return;
      // Nothing without a star is needed: what the program proposed is emptied too.
      await page.evaluate((kept) => {
        for (const input of window.form.querySelectorAll("input[name]:not([type=checkbox], [type=hidden], [readonly], :disabled), textarea[name]")) {
          if (input.required || kept.includes(input.name) || !input.checkVisibility({ visibilityProperty: true })) continue;
          input.value = "";
        }
      }, [...keep, ...Object.keys(also)]);
      assert.equal(await save(), "", "with the starred fields alone");
    } catch (error) {
      if (process.env.SHOTS && process.env.STARS) await page.screenshot({ path: `${process.env.SHOTS}/stars-${what.replace(/\W+/g, "-")}.png` });
      faults.push(`${what}: ${error.message.split("\n").slice(0, 7).join(" | ")}`);
    } finally {
      if (process.env.STARS) console.log(`${what}: ${Date.now() - started} ms ${faults.at(-1)?.startsWith(`${what}:`) ? faults.at(-1) : "ok"}`);
      questions.splice(0);
    }
  };

  page.setDefaultTimeout(6000);
  // --- A copy of the company takes the records ---
  await api("POST", "/api/maintenance/0001/copy", { name: COPY });
  await closeAll();
  await page.evaluate(() => { import("/ui.js").then((m) => m.open("firms")); });
  await settled();
  await row(COPY).click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");
  await interval();

  /** Clicks buttons of the screen on the way to a form. */
  const press = async (...names) => {
    for (const name of names) await click(name);
  };

  await page.evaluate(async () => {
    const { book, refresh } = await import("/ui.js");
    await book("POST", "/accounts", { symbol: "542.9", name: "Avans stele în valută", function: "B" });
    // Production needs a product.
    const made = (await book("GET", "/item-types")).find((t) => t.produced);
    await book("POST", "/items", { code: "", name: "Produs stele", item_type: made.code, unit: "BUC", vat: "21", price: "1", price_with_vat: null, in_currency: false,
      barcode: "", plu: 0, group: null, activity: null, min_stock: "0", weight: "0", gross_weight: "0", notes: "", nc_code: "", cpv_code: "", blocked: false });
    // Price changes need a warehouse at sale price, and transfers a third warehouse.
    await book("POST", "/warehouses", { code: "", name: "Magazin stele", kind: "quantity", at_sale_price: true, keeper: "", activity: null, vat: "21" });
    await refresh();
  });

  // --- Lists ---
  await check({ screen: "suppliers", required: { name: "Partener Stele SRL", country: null } });
  await check({ screen: "customers", required: { name: "Client Stele SRL", country: null } });
  await check({ screen: "agents", required: { name: "AGENT STELE" } });
  await check({ screen: "accounts", required: { symbol: "461.77", name: "Debitor stele" } });
  await check({ screen: "warehouses", required: { name: "Depozit stele" } });
  await check({ screen: "itemTypes", required: { name: "Tip stele", account: "371" } });
  await check({ screen: "items", required: { name: "Articol stele" } });
  await check({ screen: "groups", required: { code: "ST1", name: "Grupă stele" } });
  await check({ screen: "branches", required: { tax_code: "10000008" } });
  await check({ screen: "employees", required: { name: "STELE", first_name: "ANA", contract_number: "S1", cnp: "1960101410019", hired: null }, also: { salary: "5000" } });
  await check({ screen: "employees", name: "employees: day labourer", required: { name: "STELE", first_name: "DAN", contract_number: "S2", hired: null, salary: "100", cnp: "1960101410019" }, also: { contract: "day_labourer" } });
  await check({ screen: "assets", required: { name: "Utilaj stele", class: "2.2.9.", date: null, value: "3000" } });
  await check({ screen: "assets", name: "assets: class", open: ["Clase"], required: { code: "9.9.9.", name: "Clasă stele" }, also: { years: "5" } });
  await check({ screen: "shareholders", required: { name: "ASOCIAT", tax_code: "1960101410019" } });
  await check({ screen: "shareholders", name: "shareholders: company", required: { name: "ASOCIAT SRL" }, also: { legal_person: true } });
  await check({ screen: "reminders", open: ["Adaug termen"], required: { text: "Termen stele", due: null } });
  await check({ screen: "numbering", required: { year: null, first: "1", last: "999" } });
  await check({ screen: "rates", required: { date: null, currency: null, rate: "5" } });
  await check({ screen: "vehicles", required: { registration: "CJ99STE" } });

  // --- Entries and registers ---
  await check({ screen: "entries", required: { date: null, debit: "607", credit: "371" }, also: { amount: "10" } });
  await check({ screen: "entries", name: "entries: compound", required: { date: null, debit: null, credit: null, amount: "10", "line:account": "371", "line:amount": "10" },
    also: { debit: "%", credit: "462" }, then: () => press("Linie nouă (Ctrl+Enter)") });
  for (const [name, other] of [["cash", "581"], ["bank", "581"], ["advances", "5311"], ["cashFx", "581"], ["bankFx", "581"], ["advancesFx", "5311"]]) {
    const currency = name.endsWith("Fx") ? { currency: null } : {};
    // The books of the copy have no official rate, so one is typed; a new analytic of 542 holds the currency.
    const before = name === "advancesFx" ? () => page.evaluate(async () => { (await import("/ui.js")).app.registers.advancesFx = "542.9"; await (await import("/ui.js")).open("advancesFx"); }) : undefined;
    await check({ screen: name, before, required: { date: null, debit: null, credit: other, ...currency }, also: { amount: "1", ...(name.endsWith("Fx") ? { rate: "5" } : {}) } });
  }

  // --- Documents, then a line of the one just made ---
  await check({ screen: "purchases", required: { number: "ST-1", partner: "#2", date: null } });
  await check({ screen: "purchases", name: "purchases: line", open: ["Adaug linie"], required: { name: "Serviciu stele", account: "628", quantity: null } });
  await check({ screen: "purchases", name: "purchases: article line", open: ["Adaug linie"], required: { item: "#2", quantity: null }, also: { item_type: "#2" } });
  await check({ screen: "sales", required: { partner: "#2", date: null } });
  await check({ screen: "sales", name: "sales: line", open: ["Adaug linie"], required: { name: "Serviciu stele", account: "704", quantity: null } });
  await check({ screen: "purchasesFx", required: { number: "ST-FX1", partner: "#2", date: null, currency: null }, also: { rate: "5", reception_rate: "5" } });
  await check({ screen: "purchasesFx", name: "purchasesFx: line", open: ["Adaug linie"], required: { name: "Serviciu stele", quantity: null, account: "628" } });
  await check({ screen: "salesFx", required: { partner: "#2", date: null, currency: null }, also: { rate: "5" } });
  await check({ screen: "salesFx", name: "salesFx: line", open: ["Adaug linie"], required: { name: "Serviciu stele", quantity: null, account: "704" } });

  // --- Stock ---
  for (const [name, header, line, also] of [
    ["transfers", { target: "#3" }, { item: "#2", quantity: "1" }],
    ["consumption", {}, { item: "#2", quantity: "1" }],
    ["production", { item: "#2", quantity: null }, { item: "#2", quantity: "1" }],
    ["stocktaking", {}, { item: "#2" }],
    ["objectUse", {}, null],
    ["disassembly", { item: "#2", quantity: null }, { item: "#2", quantity: "1" }],
    ["specialOperations", {}, { item: "#2", quantity: null, account: "758" }],
    ["adjustments", {}, { item: "#2" }, { value: "1" }],
  ]) {
    await check({ screen: name, required: { date: null, warehouse: null, ...header } });
    if (line) await check({ screen: name, name: `${name}: line`, open: ["Adaug linie"], required: line, also });
  }
  await check({ screen: "priceChanges", required: { date: null, item: "#2", price: "10" } });

  // --- Orders, contracts, cheques, deferrals ---
  await check({ screen: "cheques", required: { number: "CEC-ST", date: null, due: "2026-03-31", partner: "#2", amount: "1" } });
  await check({ screen: "orders", required: { date: null, partner: "#2" } });
  await check({ screen: "orders", name: "orders: line", open: ["Adaug linie"], required: { name: "Poziție stele", quantity: null } });
  await check({ screen: "contracts", name: "contracts: type", before: () => press("Tipuri de contracte"), required: { name: "Tip stele", income_account: null } });
  await check({ screen: "contracts", before: () => press("Contracte"), required: { partner: "#2", start: null, installments: null } });
  await check({ screen: "deferrals", required: { start: null, account: null, months: null, counterpart: "5121" }, also: { value: "120" } });

  // --- Pay ---
  await check({ screen: "payroll", required: { month: null } });
  await check({ screen: "payrollSetup", name: "payroll setup: minimum wage", open: [], button: "Adaug salariu minim", required: { month: "2031-01", amount: "5000", source: "HG stele" } });
  await check({ screen: "leaves", name: "leaves: sick", required: { series: "CC", number: "77", diagnosis: "100", from: "2026-03-02", to: "2026-03-03" }, keep: ["code"] });
  await check({ screen: "leaves", name: "leaves: other", before: () => press("Concedii de odihnă / Concedii fără plată / Suspendări"), required: { from: "2026-05-04", to: "2026-05-05" } });

  await check({ screen: "payrollSetup", name: "payroll setup: average wage", open: [], button: "Adaug salariu mediu", required: { month: "2031-01", amount: "9000", source: "Legea stele" } });
  for (const [name, at] of [["hours", 0], ["right", 1]]) {
    await check({ screen: "payrollSetup", name: `payroll setup: ${name}`, open: [], before: async () => {
      await screen.locator(".two-lists section").nth(at).getByRole("button", { name: "Adaug", exact: true }).click();
      await settled();
    }, required: { name: `Tip stele ${name}` } });
  }
  await check({ screen: "payrollSetup", name: "payroll setup: holiday", open: [], before: () => press("Sărbători/Concedii medicale"), button: "Salvez", required: { date: "2031-01-10" }, also: { name: "Zi stele" } });
  await check({ screen: "payrollSetup", name: "payroll setup: sick percent", open: [], before: () => press("Sărbători/Concedii medicale"), button: "Salvez procentul", required: { since: null }, also: { percent: "70" } });
  await check({ screen: "payrollSetup", name: "payroll setup: bonus", before: () => press("Sporuri permanente"), required: { name: "Spor stele" } });

  // --- Opening stock and production orders, which have their own option ---
  await check({ screen: "openingStock", required: { item: "#2", quantity: "1", warehouse: null } });
  await page.evaluate(async () => {
    const { app, book, refresh } = await import("/ui.js");
    await book("PUT", "/company-options", { ...app.options, variable_production: true });
    await refresh();
  });
  await check({ screen: "production", name: "production order", open: ["Adaug comandă"], required: { date: null, item: "#2", quantity: "1" } });

  // --- What stands in a tab or in a window of one record ---
  const events = () => press("Modernizări / Reevaluări / Suspendări / Casări / Vânzări / Plan amortizare");
  await check({ screen: "assets", name: "asset events", open: ["Adaug operație"], before: events, required: { date: "2026-04-15" }, also: { kind: "sale" } });
  // A modernization is saved only with a purchase of its own, which the copy has not.
  await check({ screen: "assets", name: "asset events: modernization", open: ["Adaug operație"], before: events, required: { date: null, document: "F-ST", amount: "100" }, also: { kind: "modernization" }, saves: false });
  await check({ screen: "items", name: "recipes", open: ["Rețetă"], before: async () => { await row("Produs stele").click(); }, button: "Salvez",
    required: { report: null, component_item: "#2", quantity: "1" }, then: () => press("Componentă nouă") });

  const chosenRow = (text) => async () => { await row(text).click(); await settled(); };
  await check({ screen: "shareholders", name: "dividends", open: [], button: "Validez", before: () => press("Dividende"), required: { number: "H-1", date: null }, also: { year: "2025", total: "1000" }, saves: false });
  await check({ screen: "vehicles", name: "vehicle papers", open: ["Adaug document"], before: chosenRow("CJ99STE"), required: { valid_from: null, valid_until: "2027-01-01" } });
  await check({ screen: "vehicles", name: "vehicle trips", open: ["Adaug foaie"], before: async () => { await row("CJ99STE").click(); await settled(); await press("Foi de parcurs"); },
    required: { date: null, route: "Cluj - Turda - 35" } });
  await check({ screen: "declarations", required: { name: "Ionescu Stele", cnp: "1960101410019" }, also: { base: "100", tax: "10" } });
  await check({ screen: "incomes", name: "incomes: statement", open: ["Adaug"], required: { month: "2031-02" } });
  await check({ screen: "efactura", name: "company places", open: ["Configurare", "Adresele societății", "Adresă nouă"], button: "Salvez adresa", required: { code: "5940000000001" }, also: { street: "Strada Stele 1" } });
  await check({ screen: "companyInfo", name: "fiscal changes", open: ["Deschid operațiunile D700, impozit și TVA", "Adaug"], button: "Înregistrez modificarea", required: { effective: "2026-01-01" } });
  await check({ screen: "zReport", open: [], button: "Înregistrare", required: { number: "77", date: null }, saves: false });
  await check({ screen: "customers", name: "customers: delivery address", required: { name: "Client cu adresă", country: null, "line:address": "Strada Stele 2" }, then: () => press("Adresă nouă") });
  await check({ screen: "maintenance", name: "copy company", open: ["Societate"], button: "Copiază societatea", required: { name: null }, saves: false });
  await check({ screen: "maintenance", name: "Client-Server", open: ["Client-Server"], then: async () => { await screen.locator(".pick", { hasText: "Și din internet" }).locator("input").check(); },
    required: { names: "conta.exemplu.ro", agreed: true }, saves: false });
  await check({ screen: "etransport", button: "Salvez", required: {} });

  // --- The small windows of an employee and of a payroll line ---
  const employee = async () => { await row("POPESCU").click(); await settled(); };
  /** The "Adaug" of a list that stands under that of the window. */
  const under = async (nth = -1) => { await screen.getByRole("button", { name: "Adaug", exact: true }).nth(nth).click(); await settled(); };
  await check({ screen: "employees", name: "employees: dependant", open: ["Adaug"], required: { name: "STELE", first_name: "ION", contract_number: "S3", cnp: "1960101410019", hired: null, "line:name": "COPIL" }, also: { salary: "5000" }, then: () => press("Persoană nouă") });
  await check({ screen: "employees", name: "work points", open: [], before: async () => { await press("Puncte de lucru"); await under(); }, required: { name: "Punct stele" } });
  await check({ screen: "employees", name: "awards", open: [], before: async () => { await row("ANA").click(); await settled(); await press("Prime"); await under(-2); }, required: { month: "2026-12", amount: "100" } });
  await check({ screen: "employees", name: "award kinds", open: [], before: async () => { await employee(); await press("Prime"); await under(); }, required: { name: "Drept stele" } });
  // The day labourer that was added above.
  await check({ screen: "employees", name: "register of a person", open: ["Adaug poziție"], before: async () => { await row("DAN").click(); await settled(); }, required: { date: null, hours: "8", gross: "300" } });
  await check({ screen: "incomes", name: "incomes: register", open: [], before: () => press("Adaug linie"), required: { date: new Date(Date.now() + 86_400_000).toLocaleDateString("sv"), hours: "8", gross: "300" } });
  const line = async (name) => {
    await row("POPESCU").click();
    await settled();
    await press(name);
  };
  await check({ screen: "payroll", name: "retentions", open: [], before: async () => { await line("Rețineri"); await under(); }, required: { name: "Reținere stele", from: null }, also: { amount: "10" }, saves: false });
  await check({ screen: "payroll", name: "tickets", open: ["Adaug tichet"], before: () => line("Tichete"), required: {}, also: { "line:count": "1", "line:unit": "30" } });
  await check({ screen: "payroll", name: "timesheet", open: ["Adaug"], before: () => press("Pontaj"), required: { name: "TEMPORAR" } });

  // --- Orders, registers and lots ---
  await check({ screen: "orders", name: "orders: consumption", open: ["Adaug consum"], required: { item: "#2", quantity: null } });
  // The register refuses a person without an address.
  await check({ screen: "reges", open: ["Operație nouă"], before: async () => {
    await page.evaluate(async () => {
      const { book } = await import("/ui.js");
      const found = (await book("GET", "/employees")).find((e) => e.name === "POPESCU");
      await book("PUT", `/employees/${found.id}`, { ...found, id: 0, code: "", county: "CJ", city: "Cluj-Napoca", street: "Strada Stele" });
    });
    await fresh("reges");
    await employee();
  }, required: { recorded: null } });

  // --- Windows of one article or document ---
  const article = async () => { await row("Produs stele").click(); await settled(); };
  await check({ screen: "items", name: "items: customer codes", open: ["Prețuri", "Cod nou"], before: article, button: "Salvez", required: { partner: "#2" }, also: { code: "C-1" } });
  const purchase = async () => { await row("ST-1").click(); await settled(); };
  await check({ screen: "purchases", name: "associated invoice", open: ["Facturi asociate (transport)", "Adaug factură"], before: purchase, required: { number: "T-1", partner: "#2", date: null, value: "10" } });
  await check({ screen: "sales", name: "article of a barcode", open: [], button: "Salvez", before: async () => {
    await screen.locator('[name="barcode"]').fill("2000000000017");
    await screen.locator('[name="barcode"]').press("Enter");
    await page.locator("dialog[open]:not(.question) form").waitFor();
  }, required: { name: "Articol scanat stele" } });
  // Lots are followed only where the option is on.
  await page.evaluate(async () => {
    const { app, book, refresh } = await import("/ui.js");
    await book("PUT", "/company-options", { ...app.options, lot_tracking: true });
    await refresh();
  });
  await check({ screen: "items", name: "lots", open: ["Loturi"], before: async () => {
    await page.evaluate(async () => {
      const { book } = await import("/ui.js");
      const found = (await book("GET", "/items")).find((i) => i.name === "Produs stele");
      await book("PUT", "/goods/item-flags", { item: found.id, lots: true, d394_code: "" });
    });
    await fresh("items");
    await article();
  }, button: "Salvez", required: { code: "LOT-1" } });

  // --- While a new day, payroll or branch is added, nothing of another one is on the screen ---
  const others = () => page.evaluate(() => {
    const root = document.getElementById("screen");
    const list = root.querySelector(".grid:not(.aside)");
    return {
      under: [...root.querySelectorAll(".grid tbody tr:not(.rest)")].filter((tr) => tr.closest(".grid") !== list && tr.checkVisibility({ visibilityProperty: true })).length,
      found: [...root.querySelectorAll(".locate .find")].map((box) => box.value).join(""),
      // The tabs of the window belong to no record: they stay in sight.
      tabs: [...root.querySelectorAll(".tabs button")].filter((b) => b.checkVisibility({ visibilityProperty: true })).length,
      live: [...root.querySelectorAll("button:enabled")].map((b) => b.textContent.trim()).filter((words) => /^(Modific|Șterg|Ște|Validez)/.test(words)),
    };
  });
  for (const [name, has] of [["cash", true], ["bank", true], ["advances", true], ["payroll", true], ["branches", false]]) {
    await fresh(name);
    const before = await others();
    assert.equal(before.under > 0, has, `${name}: what stands under the list`);
    assert.ok(before.live.length > 0, `${name}: something acts on the chosen record`);
    await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
    await settled();
    assert.deepEqual(await others(), { under: 0, found: "", tabs: before.tabs, live: [] }, `${name}: while it is added`);
    await screen.getByRole("button", { name: "Renunț", exact: true }).filter({ visible: true }).first().click();
    await settled();
    assert.deepEqual(await others(), before, `${name}: all of it comes back`);
  }

  // --- Trips and norms ---
  await check({ screen: "perDiem", required: { employee: "#2", departure: "2026-03-02T08:00", arrival: "2026-03-03T18:00" } });
  await check({ screen: "workNorms", name: "norms", open: ["Lista norme", "Normă nouă"], required: { name: "Normă stele" } });
  await check({ screen: "workNorms", required: { date: null, employee: "#2", norm_name: "Normă stele" }, also: { quantity: "1" } });

  // --- What stands outside the books of the company ---
  await check({ screen: "users", required: { name: "STELE" } });
  await check({ screen: "apiAccess", open: ["Adaug o cheie"], required: { name: "Cheie stele" } });
  await check({ screen: "apiAccess", name: "apiAccess: address", open: ["Adaug o adresă"], required: { url: "https://exemplu.ro/mesaje" }, also: { "document.validated": true } });
  await check({ screen: "assistants", open: ["Adaug un asistent"], required: { name: "Asistent stele" } });

  // --- A new company, which becomes the one that is worked on; then its analytic accounts ---
  await check({ screen: "firms", required: { name: "Societate Nouă Stele SRL", tax_code: "10000008" } });
  await check({ screen: "opening", name: "opening: analytic", open: ["Adaug analitic"], required: { symbol: "5121.9", name: "Analitic stele" } });
  // Back to the company of the other parts before those made here are deleted.
  await closeAll();
  await page.evaluate(() => { import("/ui.js").then((m) => m.open("firms")); });
  await settled();
  await row("Exemplu SRL").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");
  await closeAll();
  for (const firm of await api("GET", "/api/companies")) {
    if (firm.name.endsWith("Stele SRL")) await api("POST", `/api/maintenance/${firm.code}/delete`, {});
  }
  // The user, the keys and the address are of the program, not of a company.
  for (const user of (await api("GET", "/api/users")).users) if (user.name === "STELE") await api("DELETE", `/api/users/${user.id}`);
  for (const key of (await api("GET", "/api/automation/keys")).keys) if (key.name.endsWith(" stele")) await api("DELETE", `/api/automation/keys/${key.id}`);
  for (const hook of (await api("GET", "/api/automation/webhooks")).webhooks) if (hook.url.startsWith("https://exemplu.ro/")) await api("DELETE", `/api/automation/webhooks/${hook.id}`);
  questions.splice(0);
  page.setDefaultTimeout(30000);
  assert.deepEqual(faults, [], "forms whose stars do not tell the truth");
};
