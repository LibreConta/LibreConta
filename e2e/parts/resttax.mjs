// The screens added to the tax, payroll and declaration functions: the yellow cells, the
// ticket window, the screen of declaration 112, the payroll setup, the activities in the
// reports and the pages of the closing of December.
import assert from "node:assert/strict";

const ticketKinds = ["Tichete de masă", "Tichete cadou", "Tichete de vacanță", "Tichete de creșă", "Tichete culturale", "Avantaje în natură",
  "Clauză de mobilitate", "Abonament sport", "Servicii turistice", "Hrană", "Cazare", "Alte avantaje", "Cadouri", "Ajutoare", "Educație timpurie", "Transport"];

export default async function resttax({ page, screen, go, title, row, fill, click, said, cellOf, range, settled, asks, asked, questions }) {
  const before = questions.length;
  /** What the browser would print, without the dialog of the printer. */
  const printed = async (work) => {
    await page.evaluate(() => {
      window.printedPages = [];
      window.keptPrint = window.print;
      window.print = () => {
        window.printedPages.push(document.querySelector("body > .sheet")?.textContent ?? "");
        dispatchEvent(new Event("afterprint"));
      };
    });
    await work();
    await page.waitForFunction(() => window.printedPages.length > 0);
    return page.evaluate(() => {
      const text = window.printedPages.at(-1);
      window.print = window.keptPrint;
      document.querySelector("body > .sheet")?.remove();
      return text;
    });
  };
  const heading = (text) => screen.locator("h2, h3", { hasText: text }).first().waitFor();
  const api = (method, path, body) => page.evaluate(async ([m, p, b]) => {
    const { call, app } = await import("/ui.js");
    return call(m, p.replace("{firm}", app.firm?.code ?? ""), b ?? undefined);
  }, [method, path, body]);
  const saved = async (work) => {
    const [download] = await Promise.all([page.waitForEvent("download"), work()]);
    const chunks = [];
    for await (const chunk of await download.createReadStream()) chunks.push(chunk);
    return { name: download.suggestedFilename(), text: Buffer.concat(chunks).toString("utf8") };
  };

  // State salarii has the second tab of the reference program.
  await go("Operații", "State salarii");
  await title("State salarii");
  await click("Zilieri / Drepturi de autor / Arendă / Sportivi");
  await title("Zilieri, drepturi de autor, arendă, sportivi");
  await click("Permanenți / Alte categorii asimilate salariilor");
  await title("State salarii");

  // The window of tickets of the open payroll of March.
  await row("Martie").click();
  await screen.locator("h2", { hasText: "Martie 2026" }).waitFor();
  await settled();
  const lines = () => screen.locator(".grid").last();
  const line = () => lines().locator("tbody tr", { hasText: "POPESCU" }).first();
  const tickets = screen.locator(".form", { has: page.locator(".ticket, .ticket-totals") });
  const openTickets = async () => {
    await line().click();
    await click("Tichete");
    await heading("Tichete / Avantaje: POPESCU");
    await settled();
  };
  await openTickets();
  const kept = await screen.locator(".ticket").count();
  await click("Adaug tichet");
  const added = screen.locator(".ticket").last();
  assert.deepEqual(await added.locator('[data-line="kind"] option').allTextContents(), ticketKinds, "the kinds of the reference program, in its order");
  await added.locator('[data-line="count"]').fill("20");
  await added.locator('[data-line="unit"]').fill("40");
  await screen.locator(".ticket-totals", { hasText: /Tichete de masă \/ Vacanță: 800\.00/ }).waitFor();
  await tickets.getByRole("button", { name: "Salvez", exact: true }).click();
  await said("Tichetele au fost salvate");
  await settled();
  await openTickets();
  await screen.locator(".ticket").nth(kept).getByRole("button", { name: "Elimin" }).click();
  await tickets.getByRole("button", { name: "Salvez", exact: true }).click();
  await said("Tichetele au fost salvate");
  await settled();

  // The documents of the payroll can be grouped by activity.
  await click("Stat de plată");
  await screen.locator('[name="by"]').selectOption("activity");
  await screen.locator(".printout h2", { hasText: /Fără activitate|Atelier/ }).first().waitFor();
  await click("Înapoi");
  await title("State salarii");
  await row("Martie").click();
  await screen.locator("h2", { hasText: "Martie 2026" }).waitFor();
  await settled();

  // A yellow cell holds what is typed; emptied, it is computed again.
  const extras = async (value) => {
    await line().locator(".yellow").nth(4).dblclick();
    const input = lines().getByRole("textbox", { name: "Sporuri POPESCU" });
    // Typed key by key, as a user does.
    await input.press("Control+a");
    await input.press("Backspace");
    await input.pressSequentially(value);
    await input.press("Enter");
    await settled();
  };
  const computed = await cellOf("Sporuri", "POPESCU", lines());
  await extras("150");
  await line().locator("td", { hasText: /^150\.00$/ }).first().waitFor();
  await extras("");
  for (let n = 0; n < 200 && (await cellOf("Sporuri", "POPESCU", lines())) !== computed; n++) await page.waitForTimeout(50);
  assert.equal(await cellOf("Sporuri", "POPESCU", lines()), computed, "an emptied cell is computed again");

  // The screen of declaration 112: a typed value, the other pages, a rectifying file.
  await api("PUT", "/{firm}/treasury-accounts", {
    name: "Trezoreria Cluj", single_account: "RO49AAAA1B31007593840000", cam_account: "RO49AAAA1B31007593840000", vat_account: "RO49AAAA1B31007593840000",
  });
  await row("Februarie").click();
  await screen.locator("h2", { hasText: "Februarie 2026" }).waitFor();
  await settled();
  await click("Declarația unică 112");
  await heading("Declarația unică 112, Februarie 2026");
  const due = screen.getByRole("textbox", { name: "Datorat 602" });
  await due.fill(String(Number(await due.inputValue()) + 1));
  await click("Salvez modificările");
  await said("Modificările au fost salvate");
  await heading("1 valori scrise");
  // Every page has the names of the reference program and the same buttons.
  await click("Asigurați");
  for (const [name, column] of [["Date identificare", "CNP / NIF"], ["A. Contracte standard", "Bază contr. șomaj"], ["B. Contracte cu scutiri sau CM", "Ore normă"], ["C. Contracte colaborare", "Venit brut realizat"],
    ["D. CM", "Serie CM"], ["E - Date privind impozitul", "Venit bază de calcul impozit"]]) {
    await click(name);
    await screen.locator(".d112-page th", { hasText: column }).first().waitFor();
    assert.equal(await screen.locator(".d112-foot button").count(), 6, name);
  }
  await click("Plătitor");
  await click("C.2. Indemnizații sănătate - C.5 CAM");
  await screen.locator("h3", { hasText: "C.4. Contribuția asiguratorie" }).waitFor();
  await click("A. Creanțe fiscale");
  await click("OP-FV");
  const orderWindow = page.locator("dialog.tax-order");
  await orderWindow.locator('[name="details"]').waitFor();
  await orderWindow.getByRole("button", { name: "Renunț" }).click();
  const initial = await saved(() => click("Generare XML"));
  assert.match(initial.text, /<declaratieUnica[^>]* d_rec="0"/);
  await screen.getByRole("checkbox", { name: "hotărâri judecătorești" }).check();
  await settled();
  let rectifying;
  await asks(async () => { rectifying = saved(() => click("Generare XML")); });
  asked(/aceeași zi/);
  const { text: second } = await rectifying;
  assert.match(second, /<declaratieUnica[^>]* d_rec="1"/);
  assert.match(second, /<declaratieUnica[^>]* tip_rec="2"/);
  await screen.getByRole("checkbox", { name: "hotărâri judecătorești" }).uncheck();
  await settled();
  await asks(() => screen.locator(".d112-foot").getByRole("button", { name: "Actualizare date" }).click());
  asked(/valorile scrise/);
  await settled();
  assert.equal(await screen.locator("h2", { hasText: "valori scrise" }).count(), 0);
  await screen.locator(".d112-foot").getByRole("button", { name: "Ieșire" }).click();
  await settled();

  // Payroll setup: the new accounts, the mobility clause and the base of an hour type.
  await go("Administrare", "Configurare salarii");
  await title("Configurare salarii");
  await click("Conturi");
  await screen.locator('[name="vouchers"]').waitFor();
  assert.equal(await screen.locator('[name="vouchers"]').inputValue(), "5328");
  await click("Sporuri permanente");
  await click("Adaug clauza de mobilitate");
  await said("Clauza de mobilitate este în listă");
  await click("Procente/sume");
  const hours = screen.locator("section.kinds").first();
  const press = (name) => hours.getByRole("button", { name, exact: true }).click();
  await settled();
  await press("Adaug");
  await fill({ name: "Noapte proprie", percent: "30" }, hours);
  await hours.locator('[name="on"]').selectOption("0");
  await hours.locator('[name="at_night"]').check();
  await press("Salvez");
  await row("Noapte proprie").click();
  assert.equal(await cellOf("Aplicat la", "Noapte proprie", hours.locator(".grid")), "Salariu bază");
  await asks(() => press("Șterg"));
  asked(/Ștergeți „Noapte proprie”/);
  await settled();

  // With an activity, the entries, the balance and the journal can be split by it.
  if (!(await api("GET", "/{firm}/groups/activities")).length) await api("POST", "/{firm}/groups/activities", { code: "9", name: "Atelier" });
  const period = async (from, to) => {
    await screen.locator('.bar [name="from"]').first().fill(from);
    await screen.locator('.bar [name="to"]').first().fill(to);
    await screen.locator('.bar [name="to"]').first().press("Tab");
    await page.waitForTimeout(200);
    await settled();
  };
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await period("2026-02-01", "2026-03-31");
  const choose = async (index) => {
    await screen.locator(".grid tbody tr").first().click();
    await click("Activitate");
    await screen.getByRole("combobox", { name: /Activitate \(gol/ }).selectOption({ index });
    await click("Salvez activitatea");
    await said("Activitatea a fost salvată");
    await settled();
  };
  await choose(1);
  await go("Situații", "Balanțe");
  await title("Balanța de verificare");
  await click("Opțiuni");
  await page.locator("dialog[open]").getByRole("checkbox", { name: "Defalcată pe activități" }).check();
  await page.locator("dialog[open]").getByRole("button", { name: "Accept" }).click();
  // The part of the activity stands under its account, with the same columns.
  await screen.locator("th", { hasText: "Activitate" }).waitFor();
  const parts = await screen.locator(".grid tbody tr.detail td:first-child").allTextContents();
  assert.ok(parts.length >= 2 && parts.every((account) => /^\d+ \(.+\)$/.test(account.trim())), `rows of the activity: ${parts}`);
  await settled();
  await go("Situații", "Registru jurnal");
  await title("Registru jurnal");
  await screen.getByRole("combobox", { name: "Activitate" }).selectOption({ index: 1 });
  await page.waitForTimeout(200);
  await settled();
  assert.ok((await screen.locator(".grid tbody tr").count()) >= 1, "the entry of the activity is in its journal");
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await choose(0);

  await go("Situații", "Declarația 406 \\(SAF-T\\)");
  await title("Declarația 406 (SAF-T)");
  await click("Informații generale");
  await screen.locator('[name="basis"]').selectOption("IFRS");
  await said("Tipul de contabilitate a fost salvat");
  await screen.locator('[name="basis"]').selectOption("A");
  await settled();
  await click("Coduri taxe și impozite");
  const taxCodes = page.locator("dialog.panel");
  await taxCodes.locator("tbody tr").first().waitFor();
  await taxCodes.getByRole("button", { name: "Închid", exact: true }).click();

  await go("Situații", "Jurnale de cumpărări / vânzări");
  await title("Jurnale de cumpărări / vânzări");
  await click("Decont 300");
  await screen.locator('.bar [name="month"]').fill("2026-02");
  await settled();
  await click("Alte informații");
  await screen.locator("legend", { hasText: "Informații privind TVA nedeductibilă sau neexigibilă" }).waitFor();
  assert.equal(await screen.locator(".pair-of").count(), 4, "A, A1, B and B1 with base and VAT");
  await click("Salvez");
  await said("Salvat");
  await settled();
  // "CAEN vechi": the file takes the code of Rev.2.
  await screen.getByRole("checkbox", { name: "CAEN vechi" }).check();
  await settled();
  const rev2 = screen.getByRole("textbox", { name: "Cod CAEN Rev.2" });
  await rev2.fill("6202");
  await rev2.press("Tab");
  await settled();
  assert.match((await saved(() => click("Generare XML"))).text, / caen="6202"/);
  await screen.getByRole("checkbox", { name: "CAEN vechi" }).uncheck();
  await settled();
  await click("Indicatori");

  // The payment order of the VAT: typed over, printed on the usual form and kept in the list.
  await click("Tipărire OP...");
  const ordered = (name) => orderWindow.locator(`[name="${name}"]`);
  await ordered("details").waitFor();
  assert.match(await ordered("amount").inputValue(), /^\d+\.00$/);
  await ordered("number").fill("77");
  await ordered("amount").fill("1600");
  await ordered("details").fill("TVA februarie");
  const orderAnswers = questions.length;
  await orderWindow.getByRole("button", { name: "Tipărire", exact: true }).last().click();
  const form = page.locator("dialog.preview .slip.order");
  await form.locator("h2", { hasText: "Ordin de plată" }).waitFor();
  assert.match(await form.innerText(), /TVA februarie/);
  assert.match(await form.innerText(), /o mie șase sute de lei/);
  // A missing account is asked about, and the answer is not one of those that follow.
  questions.length = orderAnswers;
  await page.locator("dialog.preview").getByRole("button", { name: "Închid" }).click();
  await orderWindow.getByRole("button", { name: "Lista OP-uri" }).click();
  await orderWindow.locator("td", { hasText: "TVA februarie" }).click();
  await orderWindow.getByRole("button", { name: "Preluare OP/FV curent" }).click();
  assert.equal(await ordered("number").inputValue(), "77");
  await orderWindow.getByRole("button", { name: "Lista OP-uri" }).click();
  await orderWindow.locator("td", { hasText: "TVA februarie" }).click();
  await asks(() => orderWindow.getByRole("button", { name: "Șterg" }).click());
  asked(/Ștergeți ordinul 77/);
  await orderWindow.locator("td", { hasText: "TVA februarie" }).waitFor({ state: "detached" });
  await orderWindow.getByRole("button", { name: "Renunț" }).click();

  // The buttons of declaration 394; what they write is taken back at the end.
  await click("D394");
  await screen.locator('.bar [name="month"]').fill("2026-02");
  await settled();
  for (const name of ["Debifez toți", "Bifez toți"]) {
    await click(name);
    await page.waitForTimeout(200);
    await settled();
  }
  await screen.locator('[name="type"]').selectOption("1");
  await screen.locator(".grid tbody tr", { hasText: "Client Test SRL" }).first().click();
  await heading("Documente: Client Test SRL");
  await click("Corectez codul");
  await said("Codul a fost corectat și în nomenclator");
  await settled();
  await click("Alte informații");
  await screen.locator('[name="rep_mail"]').fill("mandatar@exemplu.ro");
  await click("Salvez");
  await said("Salvat");
  await settled();
  assert.equal(await screen.locator('[name="rep_mail"]').inputValue(), "mandatar@exemplu.ro");
  await click("Adrese PF fără CNP");
  await click("Salvez adresele în nomenclator");
  await said("Adresele au fost salvate");
  await settled();
  await click("Operațiuni");
  await click("Renunț la modificările manuale");
  await page.waitForTimeout(200);
  await settled();
  await screen.locator('[name="type"]').selectOption("");
  await screen.locator(".grid tbody tr", { hasText: "Client Test SRL" }).first().click();
  await screen.getByRole("button", { name: "Deschid", exact: true }).first().click();
  await title("Ieșiri");

  // The sales journal: its filter, its printed form, the collected VAT and the source.
  await go("Situații", "Jurnale de cumpărări / vânzări");
  await title("Jurnale de cumpărări / vânzări");
  await click("Jurnal de vânzări");
  await period("2026-01-01", "2026-03-31");
  await screen.locator('[name="partner"]').selectOption("Client Test SRL");
  await settled();
  assert.match(await printed(() => click("Tipărire")), /Client Test SRL/);
  await click("TVA colectată");
  await screen.locator("th", { hasText: "TVA colectată" }).last().waitFor();
  await screen.locator(".grid tbody tr", { hasText: "Client Test SRL" }).first().click();
  await click("Deschid documentul");
  await title("Ieșiri");

  await go("Fișiere", "Salariați");
  await title("Salariați");
  await screen.locator("th", { hasText: "Activitate" }).waitFor();

  await go("Diverse", "Diurne");
  await title("Diurne");
  await click("Adaug");
  await screen.locator('.form [name="currency"]').waitFor();
  await click("Renunț");

  // The pages of the closing of December, in a company of their own.
  const firm = await api("POST", "", {
    name: "Anual SRL", tax_code: "98765438", county: "Cluj", city: "Cluj-Napoca", address: "Str. Memorandumului nr. 1", trade_register: "J12/100/2025", caen: "6201",
  });
  const book = (path) => `/${firm.code}${path}`;
  await api("POST", book("/opening/validation"), { month: "2025-12" });
  for (const [debit, credit, amount] of [["5121", "704", "100000.00"], ["628", "5121", "20000.00"], ["6582", "5121", "500.00"]]) {
    await api("POST", book("/entries"), { date: "2025-12-10", document: "1", debit, credit, amount, explanation: "", kind: "" });
  }
  await api("PUT", book("/tax/settings"), { regime: "profit", micro_rate: 1, since: null });
  // A purchase that cannot be deducted, for the journal and for the question of the tax page.
  const supplier = await api("POST", book("/suppliers"), { name: "Furnizor Anual" });
  const purchase = await api("POST", book("/documents"), { direction: "in", number: "FA1", partner: supplier.id, date: "2025-12-05" });
  for (const deductibility of ["I", ""]) {
    await api("POST", book(`/documents/${purchase.id}/lines`), { name: "PROTOCOL", quantity: "1", price: "100", rate: "21", account: "623", deductibility });
  }
  await api("POST", book("/documents/validation"), { ids: [purchase.id] });
  const { settings } = await api("GET", book("/payroll-settings"));
  await api("PUT", book("/payroll-settings"), { ...settings, representative: { name: "Popescu", first_name: "Ion", function: "Administrator" } });
  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  // The list was drawn before the company was added.
  await go("Administrare", "Configurare societăți");
  await row("Anual SRL").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");
  // The journal filters by non-deductibility and opens the document where it was entered.
  await go("Situații", "Jurnale de cumpărări / vânzări");
  await title("Jurnale de cumpărări / vânzări");
  await click("Jurnal de cumpărări");
  await period("2025-12-01", "2025-12-31");
  await screen.locator('[name="partner"]').selectOption("Furnizor Anual");
  await screen.locator('[name="kind"]').selectOption({ label: "Nedeductibil integral" });
  await settled();
  assert.match(await printed(() => click("Tipărire")), /Furnizor Anual/);
  await screen.locator(".grid tbody tr", { hasText: "FA1" }).first().click();
  await click("Deschid documentul");
  await title("Intrări");

  await go("Operații", "Închidere lună");
  await title("Închidere lună Decembrie 2025");
  // The tax page has the non-deductible amounts as soon as it opens, without a question.
  await click("Impozit pe profit");
  await screen.locator(".nondeductible", { hasText: "completate în tabel" }).waitFor();
  await screen.locator('output[name="due"]').waitFor();
  await settled();

  // The limits stand beside the tables, and the register prints every account.
  await screen.locator(".tax-page aside legend", { hasText: "Cheltuieli pentru protocol" }).waitFor();
  await click("Registru...");
  const register = page.locator("dialog.preview");
  await register.locator("h2", { hasText: "Registru de evidență fiscală" }).waitFor();
  assert.match(await register.locator("table.register").innerText(), /Cheltuieli[\s\S]*6582[\s\S]*Total:[\s\S]*Venituri[\s\S]*704/);
  await register.getByRole("button", { name: "Închid" }).click();

  await heading("Bonificație OUG 153/2020");
  await fill({ previous: "1000" }, screen.locator(".form", { has: page.locator('[name="base_2020"]') }));
  await click("Calculez bonificația");
  await settled();
  await click("Formula");
  await screen.locator(".printout p", { hasText: /^a\) Capital propriu/ }).waitFor();
  await click("Preiau în Valoare bonificație");
  await said("Apăsați Recalculez");

  await click("Date pentru 107");
  await heading("Declarația 107, anul 2025");
  const rows = screen.locator(".sponsorships .row");
  if (!(await rows.count())) await click("Adaug rând");
  const sponsor = rows.first();
  for (const [key, value] of [["name", "Asociația Exemplu"], ["tax_code", "98765438"], ["address", "Cluj-Napoca"], ["amount", "500"]]) {
    await sponsor.locator(`[data-line="${key}"]`).fill(value);
  }
  await click("Salvez rândurile");
  await said("Salvat");
  await settled();
  const d107 = await saved(() => click("Generare XML 107"));
  assert.match(d107.text, /<d107 /);

  await click("Date pentru 177");
  await heading("Declarația 177, anul 2025");
  await click("Adaug rând");
  const beneficiary = rows.last();
  for (const [key, value] of [["tax_code", "98765438"], ["name", "Asociația Exemplu"], ["contract", "1 / 01.12.2025"], ["iban", "RO49AAAA1B31007593840000"], ["amount", "100"]]) {
    await beneficiary.locator(`[data-line="${key}"]`).fill(value);
  }
  await click("Salvez cererea");
  await said("Salvat");
  await settled();
  const d177 = await saved(() => click("Generare XML 177"));
  assert.match(d177.text, /<D177 /);

  await click("Declarația 392/700");
  await screen.locator("legend", { hasText: "Declarația 700" }).waitFor();
  await click("Actualizare date");
  await said("Datele au fost preluate");
  await settled();
  await click("Salvez valorile");
  await said("Salvat");
  await settled();

  await click("Declarația 100");
  await click("Actualizare date");
  await settled();
  await click("OP-FV...");
  await page.locator("#message p", { hasText: /obligație cu sumă pozitivă/ }).waitFor();
  // Any obligation of ANAF can be declared, an excise also on two days of the month.
  await screen.locator('[aria-label="Datorat 211"]').fill("500");
  await screen.locator('[aria-label="Deductibil 211"]').fill("120");
  await click("Salvez");
  await said("Declarația a fost salvată");
  await row("(211)").first().locator("td").nth(1).click();
  await click("Încă o scadență");
  await screen.locator('[aria-label="Datorat 211"]').nth(1).fill("80");
  const d100 = await saved(() => click("Generare XML"));
  assert.equal(d100.text.match(/cod_oblig="211" cod_bugetar="20A140205X"/g).length, 2);
  await settled();
  await asks(() => click("Actualizare date"));
  asked(/sumele scrise de dvs/);
  await settled();
  assert.equal(await screen.locator('[aria-label="Datorat 211"]').inputValue(), "");
  // Declaration 101 loads declaration 107 too.
  await go("Diverse", "Declarația 205, 101, 710");
  await title("Declarații anuale și ordine de plată");
  await click("Declarația 101");
  await settled();
  // A row follows its formula, which can be changed and given back.
  const amountOf = (number) => screen.locator(`input[aria-label^="${number} "]`);
  const expenses = await amountOf("2").inputValue();
  await screen.locator('[aria-label="Formula 2"]').click();
  const formula = page.locator("dialog.formula");
  await formula.locator("textarea").fill("(6, d) - (66, d");
  await formula.getByRole("button", { name: "Salvez" }).click();
  await formula.locator(".bad", { hasText: "paranteza" }).waitFor();
  await formula.locator("textarea").fill("(6, d) - (66, d) - (686, d) + 10");
  await formula.getByRole("button", { name: "Salvez" }).click();
  await screen.locator("td", { hasText: "formulă schimbată" }).waitFor();
  assert.equal(Number(await amountOf("2").inputValue()), Number(expenses) + 10);
  await amountOf("8.1").fill("120");
  await click("Recalculez");
  await screen.locator("td", { hasText: "sumă scrisă" }).waitFor();
  assert.equal(await amountOf("8").inputValue(), "120");
  const d101 = await saved(() => click("Generare XML"));
  assert.match(d101.text, /cod_obligatie="103".* P081="120"/);
  await settled();
  await asks(() => click("Actualizare formule"));
  asked(/formulele schimbate/);
  await said("Formulele sunt cele standard");
  await asks(() => click("Actualizare date"));
  asked(/sumele scrise de dvs/);
  await said(/Verificați sumele/);
  assert.equal(await amountOf("2").inputValue(), expenses);
  await click("Date pentru 107");
  await heading("Declarația 107, anul 2025");
  await go("Operații", "Închidere lună");
  await title("Închidere lună Decembrie 2025");

  // A month that is over shows its steps and their entries, and nothing of it can be changed.
  const { closing } = await api("GET", book("/state"));
  for (const step of [...(closing.vat_due ? ["vat"] : []), "tax", "result", "month"]) await api("POST", book(`/closing/${step}`), {});
  await page.evaluate(async () => { const { app, choose, open } = await import("/ui.js"); await choose(app.firm); await open("closing"); });
  await title("Închidere lună Ianuarie 2026");
  await screen.locator('[name="closing_month"]').selectOption("2025-12");
  await title("Închidere lună Decembrie 2025");
  await click("Închidere lună");
  const over = screen.locator(".steps > div", { hasText: "Impozit pe profit / venit" });
  assert.equal(await over.getByRole("button", { name: "Devalidez" }).isDisabled(), true);
  await over.getByRole("button", { name: "N.C." }).click();
  await screen.locator("td", { hasText: "691" }).first().waitFor();
  await click("Impozit pe profit");
  await screen.locator('output[name="due"]').waitFor();
  assert.equal(await screen.getByRole("button", { name: "Validez", exact: true }).isDisabled(), true);
  await screen.locator('[name="closing_month"]').selectOption("2026-01");
  await title("Închidere lună Ianuarie 2026");
  // The page of the closing is remembered; the next parts expect its first one.
  await click("Închidere lună");
  await screen.locator(".steps").waitFor();

  // A shareholder becomes a supplier after a question.
  await go("Diverse", "Acționari");
  await title("Acționari / Asociați");
  await click("Adaug");
  await fill({ name: "Asociat", first_name: "Unic", tax_code: "1800101221144", share: "100" });
  await asks(() => click("Salvez"));
  asked(/nu este în lista de furnizori.*457.*Dividende/);
  await said(/este furnizorul/);

  // The tax of a person is chosen from the list of the reference program and withheld when the purchase is validated.
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await row("Asociat Unic").waitFor();
  assert.match(await cellOf("Cont analitic", "Asociat Unic"), /^457\./);
  await click("Adaug");
  const kind = screen.locator('.form [name="tax_kind"]');
  assert.equal(await kind.isVisible(), false, "a supplier without a CNP has no type of tax");
  await fill({ name: "Persoana Test", tax_code: "1960101410019" });
  assert.deepEqual((await kind.locator("option").allTextContents()).slice(0, 10), ["", "Venit deșeuri - metale", "Venit deșeuri", "Venit din arendă", "Venit din premii",
    "Dividende", "Bacșiș", "Venit din chirii", "Venit din alte surse 10%", "Venit din alte surse 16%"]);
  await kind.selectOption({ label: "Venit din alte surse 10%" });
  await click("Salvez");
  await row("Persoana Test").waitFor();
  const seller = (await api("GET", book("/suppliers"))).find((s) => s.name === "Persoana Test");
  const bought = await api("POST", book("/documents"), { direction: "in", number: "PF1", partner: seller.id, date: "2026-01-15" });
  await api("POST", book(`/documents/${bought.id}/lines`), { name: "SERVICII", quantity: "1", price: "1000", rate: "0", account: "628" });
  await page.evaluate(async () => { const { app } = await import("/ui.js"); [app.from, app.to] = ["2026-01-01", "2026-01-31"]; });
  await go("Operații", "Intrări");
  await title("Intrări");
  await range("2026-01-01", "2026-01-31");
  await row("Persoana Test").click();
  await click("Validez");
  await said(/impozitul de 10%, 100\.00 lei. Rest de plată: 900\.00 lei/);
  await click("N.C.");
  await page.locator("td", { hasText: "Impozit 10% Persoana Test" }).waitFor();

  // SAF-T: the name is known from the payroll, so one window asks only for the telephone.
  await go("Situații", "Declarația 406 \\(SAF-T\\)");
  await title("Declarația 406 (SAF-T)");
  await screen.locator('[name="month"]').fill("2026-01");
  await screen.locator('[name="month"]').press("Tab");
  await settled();
  await click("Generare XML");
  const needed = page.locator("dialog.panel");
  await needed.locator('[name="phone"]').waitFor();
  assert.equal(await needed.locator('[name="last_name"], [name="city"]').count(), 0, "what is known is not asked");
  await fill({ phone: "0264000000" }, needed);
  const saft = await saved(() => needed.getByRole("button", { name: "Salvez", exact: true }).click());
  assert.equal(saft.name, "D406_98765438_2026-01.xml");
  assert.match(saft.text, /<LastName>Popescu<\/LastName>/);
  assert.match(saft.text, /<BankAccountNumber>Fara cont bancar<\/BankAccountNumber>/);
  // The company pays the person: the tax account has letters, so the list has 446 for it.
  assert.match(saft.text, /<AccountID>446<\/AccountID>/);

  // A class 2 line of a validated purchase is offered to "Imobilizări", with its values.
  const machine = await api("POST", book("/documents"), { direction: "in", number: "UT1", partner: seller.id, date: "2026-01-16" });
  await api("POST", book(`/documents/${machine.id}/lines`), { name: "STRUNG", quantity: "1", price: "9000", rate: "0", account: "2131" });
  await go("Operații", "Intrări");
  await row("UT1").click();
  await asks(() => click("Validez"));
  asked(/înregistrarea imobilizării „STRUNG”/);
  await title("Imobilizări");
  assert.deepEqual(await Promise.all(["name", "document", "value", "account"].map((name) => screen.locator(`.form [name="${name}"]`).inputValue())), ["STRUNG", "UT1", "9000.00", "2131"]);
  await click("Renunț");
  await settled();
  await api("POST", book(`/documents/${machine.id}/devalidation`), { delete_payments: false });
  await api("DELETE", book(`/documents/${machine.id}`));

  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  await row("Exemplu SRL").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");
  // A company whose data is ahead of its last backup proposes one, which is not a matter of this part.
  await page.waitForTimeout(500);
  await settled();
  const open = questions.slice(before).filter((q) => !/ultima salvare/.test(q));
  questions.length = before;
  assert.deepEqual(open, [], "no question of the screens is left");
}
