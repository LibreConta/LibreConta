// Trade, treasury and stock in a company of their own: an opening balance in currency, the day
// registers and the advances in currency, a purchase into a warehouse kept at sale price, a
// transport invoice typed inside a purchase, the hover notes, the situations by agent and the
// schedule of an expense paid in advance.
import assert from "node:assert/strict";

export default async function resttrade({ page, screen, go, title, row, fill, click, said, shot, settled, asks, asked }) {
  const sheet = page.locator("body > .sheet");
  const period = (from, to) => page.evaluate(async (value) => Object.assign((await import("/ui.js")).app, value), { from, to });
  const open = async (menu, item, heading = item) => {
    await go(menu, item);
    await title(heading);
  };
  /** Picks the option of a form list whose text holds the given words. */
  const choose = async (name, words, root = screen.locator(".form").first()) => {
    await settled();
    const list = root.locator(`[name="${name}"]`);
    const value = await list.locator("option", { hasText: words }).first().getAttribute("value");
    await list.selectOption(value);
  };
  /** The grid that has all of these column headings. */
  const gridWith = (...headings) => headings.reduce((found, h) => found.filter({ has: page.locator(`th:text-is("${h}")`) }), screen.locator(".grid")).first();
  const cell = async (grid, heading, text) => {
    const headings = await grid.locator("thead th").allTextContents();
    const found = grid.locator("tbody tr", { hasText: text }).first();
    await found.waitFor();
    return found.locator("td").nth(headings.indexOf(heading));
  };
  const value = async (grid, heading, text) => (await (await cell(grid, heading, text)).textContent()).replaceAll("\u00a0", " ");
  const add = async (values, choices = {}, button = "Adaug") => {
    await click(button);
    for (const [name, words] of Object.entries(choices)) await choose(name, words);
    await fill(values);
    await click("Salvez");
    await settled();
  };

  // The part starts in the first company, which has branches: the employees show theirs.
  await open("Fișiere", "Salariați");
  const employees = screen.locator(".grid").first();
  await employees.locator("th", { hasText: "Cod fiscal filială" }).waitFor();
  await employees.locator("td", { hasText: /^1235$/ }).first().waitFor();

  await open("Administrare", "Configurare societăți");
  await add({ name: "Proba trade SRL", tax_code: "50009", county: "CLUJ", city: "Cluj-Napoca", address: "Strada 1" });
  await title("Preluare date contabile");
  await screen.locator('input[name="month"]').fill("2026-01");
  await screen.locator('input[name="month"]').press("Tab");
  await settled();

  // An analytic of the advances, the opening balance of the currency cash and its currency.
  await click("Adaug analitic");
  await fill({ symbol: "542.1", name: "Avans Popa" });
  await click("Salvez");
  await row("Avans Popa").waitFor();
  for (const [account, side] of [["5314", "d"], ["1012", "c"]]) {
    await screen.locator("tbody tr").filter({ has: page.locator(`td:text-is("${account}")`) }).click();
    await click("Modific");
    await fill({ [`${side}i`]: "500" });
    await click("Salvez");
    await screen.locator("tbody tr").filter({ has: page.locator(`td:text-is("${account}")`) }).filter({ hasText: "500.00" }).waitFor();
  }
  await screen.locator('select[name="opening_currency"]').selectOption("EUR");
  await page.locator("#screen.foreign").waitFor();
  await screen.locator("tbody tr").filter({ has: page.locator('td:text-is("5314")') }).click();
  await click("Modific");
  await fill({ di: "100" });
  await click("Salvez");
  await screen.locator("tbody tr").filter({ has: page.locator('td:text-is("5314")') }).filter({ hasText: "100.00" }).waitFor();
  await screen.locator('select[name="opening_currency"]').selectOption("RON");
  await page.locator("#screen:not(.foreign)").waitFor();
  await click("Validare");
  await title("Articole contabile");
  await period("2026-01-01", "2026-01-31");

  // Currency given as an advance from the cash, then spent: one row for each day.
  await open("Operații", "Registru de casă - valută");
  // The other side of a line is the account of the register itself.
  await add({ date: "2026-01-05", number: "D1", currency: "EUR", rate: "5", debit: "542.1", amount: "40" }, {}, "Adaug linie");
  await said("Linia a fost salvată");
  const days = () => gridWith("Sold final zi (EUR)");
  assert.equal(await value(days(), "Sold inițial zi (EUR)", "05.01.2026"), "100.00");
  assert.equal(await value(days(), "Sold final zi (EUR)", "05.01.2026"), "60.00");
  assert.equal(await value(days(), "Sold final zi", "05.01.2026"), "300.00");
  await open("Operații", "Deconturi - valută", "Jurnal de deconturi - valută");
  assert.equal(await screen.locator('select[name="account"]').inputValue(), "542.1", "the account in currency is offered first");
  await add({ date: "2026-01-09", number: "D2", currency: "EUR", rate: "5", debit: "625", amount: "15" }, {}, "Adaug linie");
  await said("Linia a fost salvată");
  assert.equal(await value(days(), "Sold inițial zi (EUR)", "09.01.2026"), "40.00");
  assert.equal(await value(days(), "Sold final zi (EUR)", "09.01.2026"), "25.00");
  assert.equal(await value(days(), "Sold final zi", "09.01.2026"), "125.00");
  await click("Tipărire");
  await screen.locator(".form button.main").click();
  await sheet.getByText(/Jurnal de deconturi - valută/).first().waitFor({ state: "attached" });
  await shot("deconturi-valuta");

  // Two warehouses (one kept at sale price), two articles, an agent and two suppliers.
  await open("Fișiere", "Gestiuni");
  await add({ name: "DEPOZIT" });
  await row("DEPOZIT").waitFor();
  await click("Adaug");
  await fill({ name: "MAGAZIN" });
  await screen.locator('.form [name="at_sale_price"]').check();
  await asks(() => click("Salvez"));
  asked(/preț de vânzare cere un proces verbal/);
  await row("MAGAZIN").waitFor();
  await open("Fișiere", "Articole");
  for (const name of ["PAINE", "LAPTE"]) {
    await add({ name, unit: "BUC" }, { item_type: "01 Mărfuri" });
    await row(name).waitFor();
  }
  await open("Fișiere", "Agenți");
  await add({ name: "DOBRE" });
  await row("DOBRE").waitFor();
  await open("Fișiere", "Furnizori");
  for (const name of ["FURNIZOR UNU", "TRANSPORT SRL"]) {
    await add({ name });
    await row(name).waitFor();
  }

  // A purchase with a transport invoice typed inside it, shared by the value of the lines.
  await open("Operații", "Intrări");
  await add({ number: "TR1", date: "2026-01-10" }, { partner: "FURNIZOR UNU", agent: "DOBRE" });
  await said("Documentul TR1 a fost salvat");
  for (const [name, quantity, price] of [["PAINE", "10", "10"], ["LAPTE", "5", "30"]]) {
    await click("Adaug linie");
    await choose("item_type", "01 Mărfuri");
    await choose("warehouse", "DEPOZIT");
    await choose("item", name);
    await fill({ quantity, price });
    await click("Salvez");
    await said("Linia a fost salvată");
    await row(name).waitFor();
  }
  await click("Facturi asociate (transport)");
  await click("Adaug factură");
  const transport = screen.locator('form:has([name="kind"])');
  await transport.waitFor();
  assert.equal(await transport.locator('[name="date"]').inputValue(), "2026-01-10", "the date of the purchase is proposed");
  await transport.locator('[name="number"]').fill("T1");
  await choose("partner", "TRANSPORT SRL", transport);
  await transport.locator('[name="value"]').fill("30");
  assert.equal(await transport.locator('[name="vat"]').inputValue(), "6.30");
  assert.equal(await transport.locator('[name="total"]').inputValue(), "36.30");
  await transport.getByRole("button", { name: "Salvez" }).click();
  await said("Salvat");
  const lines = () => gridWith("Denumire", "Cantitate");
  await settled();
  assert.equal(await value(lines(), "Repartizat", "PAINE"), "12.00");
  assert.equal(await value(lines(), "Repartizat", "LAPTE"), "18.00");
  await shot("factura-asociata");
  await click("Validez");
  await said(/^Validat/);
  await click("N.C.");
  await row("Intrare asoc. TRANSPORT SRL").waitFor();

  // The hover notes: the stock of an article, and the balance of a partner.
  await open("Operații", "Intrări");
  // The entries of the document leave the screen when it opens again.
  await row("Intrare asoc. TRANSPORT SRL").waitFor({ state: "detached" });
  await screen.locator(".grid").first().locator("tbody tr", { hasText: "TR1" }).click();
  const named = await cell(lines(), "Denumire", "PAINE");
  assert.equal(await named.getAttribute("title"), "Stoc la zi pe gestiuni\nDEPOZIT: 10.000");

  // A purchase into the warehouse kept at sale price shows the sale price and the markup.
  await add({ number: "TR2", date: "2026-01-12" }, { partner: "FURNIZOR UNU" });
  await said("Documentul TR2 a fost salvat");
  await click("Adaug linie");
  await choose("item_type", "01 Mărfuri");
  await choose("warehouse", "MAGAZIN");
  await choose("item", "PAINE");
  await fill({ quantity: "4", price: "10" });
  await fill({ sale_price: "14.52" });
  assert.equal(await screen.locator('.form [name="unit_markup"]').inputValue(), "2.00");
  assert.equal(await screen.locator('.form [name="markup"]').inputValue(), "20.00");
  await click("Salvez");
  await said("Linia a fost salvată");
  await row("PAINE").waitFor();
  assert.equal(await value(lines(), "Preț vânzare", "PAINE"), "14.52");
  assert.equal(await value(lines(), "Adaos unitar", "PAINE"), "2.00");
  assert.equal(await value(lines(), "Adaos %", "PAINE"), "20.00");
  await shot("adaos");

  // The computed share of a discount can be corrected by hand.
  await click("Discount");
  const discount = screen.locator('form:has([name="per_article"])');
  await discount.locator('[name="value"]').fill("4");
  await discount.locator('[name="value"]').press("Tab");
  const share = screen.getByLabel("Discount PAINE");
  await share.waitFor();
  assert.equal(await share.inputValue(), "4.00");
  await share.fill("5");
  await click("Reglare discount");
  await settled();
  assert.equal(await discount.locator('[name="value"]').inputValue(), "5.00");
  await discount.getByRole("button", { name: "Accept" }).click();
  await said("Discountul a fost repartizat");
  await row("DISCOUNT").waitFor();
  assert.equal(await value(lines(), "Valoare", "DISCOUNT"), "-5.00");

  // The markup of a purchase in currency counts the cost in lei.
  await open("Operații", "Intrări - valută");
  await click("Adaug");
  await fill({ number: "V1", date: "2026-01-15" });
  await choose("partner", "FURNIZOR UNU");
  await fill({ currency: "EUR", reception_rate: "5" });
  await click("Salvez");
  await said("Documentul V1 a fost salvat");
  await click("Adaug linie");
  await choose("item_type", "01 Mărfuri");
  await choose("warehouse", "MAGAZIN");
  await choose("item", "PAINE");
  await fill({ quantity: "4", price: "2", sale_price: "14.52" });
  assert.equal(await screen.locator('.form [name="unit_markup"]').inputValue(), "2.00");
  assert.equal(await screen.locator('.form [name="markup"]').inputValue(), "20.00");
  await fill({ markup: "50" });
  assert.equal(await screen.locator('.form [name="sale_price"]').inputValue(), "18.15", "a typed markup gives the sale price");
  await click("Renunț");

  // With an activity defined, the dismantling list and the charts offer it.
  await open("Fișiere", "Grupe");
  await click("Activități / Centre de profit");
  await add({ code: "A1", name: "Magazin" });
  await row("Magazin").waitFor();
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  await page.locator("nav details.sub > summary", { hasText: "Alte operații cu stocuri" }).click();
  await page.locator("nav button", { hasText: /^Dezmembrări$/ }).click();
  await title("Dezmembrări");
  await screen.locator("th", { hasText: "Activitate" }).first().waitFor();
  await open("Diverse", "Situații manageriale");
  const activity = screen.locator('select[name="activity"]');
  await activity.selectOption({ label: "A1 Magazin" });
  await settled();
  await screen.locator('select[name="activity"] option:checked', { hasText: "A1 Magazin" }).waitFor({ state: "attached" });

  await open("Fișiere", "Furnizori");
  const supplier = await cell(screen.locator(".grid").first(), "Denumire", "FURNIZOR UNU");
  // 100 and 150 with VAT of 21%; the draft purchase owes nothing yet.
  assert.equal(await supplier.getAttribute("title"), "Cod fiscal: -\nSold la zi: 302.50\nPlătitor de TVA: Nu\nTVA la încasare: Nu");

  // The supplies situation can be read by agent.
  await open("Situații", "Situație aprovizionări");
  await screen.locator('select[name="agent"]').selectOption("DOBRE");
  await settled();
  await screen.locator("tbody tr", { hasText: "LAPTE" }).waitFor();
  assert.equal(await screen.locator("tbody tr", { hasText: "TR1" }).count(), 2);

  // The columns of the Intrastat declaration stand in the order of the reference program.
  await open("Diverse", "Declarația Intrastat");
  const headings = await screen.locator(".printout thead th").allTextContents();
  assert.deepEqual(headings.slice(0, 7), ["Cod NC", "Țara de origine", "Țara de expediere", "Masa netă (kg)", "Nr. unități supl.", "UM supl.", "Valoare bunuri"]);

  // An expense paid in advance: twelve months are proposed and the end follows.
  await open("Diverse", "Cheltuieli / venituri în avans");
  await click("Adaug");
  await screen.locator('.form [name="start"]').fill("2026-03-15");
  assert.equal(await screen.locator('.form [name="months"]').inputValue(), "12");
  assert.equal(await screen.locator('.form [name="stop"]').inputValue(), "2027-02-15");
  await screen.locator('.form [name="stop"]').fill("2026-08-15");
  assert.equal(await screen.locator('.form [name="months"]').inputValue(), "6", "the end gives the months");
  await click("Renunț");

  // The automatic sending of e-invoices is off until an administrator turns it on.
  await open("Operații", "e-Facturi");
  await click("Configurare");
  const auto = screen.locator('[name="auto_send"]');
  await auto.waitFor();
  assert.equal(await auto.isChecked(), false);
  // The list of CAEN classes of the company form.
  await open("Administrare", "Configurare societăți");
  await row("Proba trade SRL").click();
  await click("Modific");
  await screen.locator('#caen-list option[value="4711"]').waitFor({ state: "attached" });
  await click("Renunț");
}
