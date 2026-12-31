// Functions of the list that had a part missing: the printed NIR of an import, the jumps from
// the journals and the account sheet, the texts of partners and articles, the price list of a
// sale, a scanned barcode, Intrastat and the date of an imported REGES file.
import assert from "node:assert/strict";

export default async function functions({ page, screen, go, title, row, click, said, cellOf, settled, asks, asked, questions }) {
  const api = (method, path, body) => page.evaluate(async ([m, p, b]) => {
    const { book } = await import("/ui.js");
    return book(m, p, b ?? undefined);
  }, [method, path, body]);
  /** A request that may ask about VAT; the question of this part is not one of the test. */
  const quietly = async (...request) => {
    const before = questions.length;
    const made = await api(...request);
    questions.splice(before);
    return made;
  };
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
      return text.replaceAll("\u00a0", " ");
    });
  };
  const period = (from, to) => page.evaluate(async ([f, t]) => Object.assign((await import("/ui.js")).app, { from: f, to: t }), [from, to]);
  const march = () => period("2026-03-01", "2026-03-31");
  const open = async (menu, name, heading = name) => {
    await march();
    await go(menu, name);
    await title(heading);
  };
  const selected = (text) => screen.locator('tbody tr[aria-selected="true"]', { hasText: text }).first().waitFor();
  const field = (name) => screen.locator(`.form [name="${name}"]`);
  const choose = async (name, value) => {
    await settled();
    await field(name).selectOption(String(value));
  };

  // A company of its own: what is added here must not change what the other parts count.
  await page.evaluate(async () => {
    const { call } = await import("/ui.js");
    const made = await call("POST", "", { name: "Funcții Test SRL", tax_code: "1234565", county: "Cluj", city: "Cluj-Napoca", address: "Str. Memorandumului 1" });
    await call("POST", `/${made.code}/opening/validation`, { month: "2026-01" });
  });
  // The list was drawn before the company was added.
  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  await row("Funcții Test SRL").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");

  // Goods imported from outside the Union, with duty, commission and excise.
  const supplier = await api("POST", "/suppliers", { name: "Partener Nou SRL", country: "CN", notes: "Livrează numai lunea" });
  const place = await api("POST", "/warehouses", { name: "DEPOZIT IMPORT", kind: "quantity" });
  const item = await api("POST", "/items", { name: "Ceai de import", item_type: "01", unit: "BUC", vat: "21", price_with_vat: "30.00", barcode: "5949000000014", notes: "A se păstra la loc uscat" });
  const imported = await api("POST", "/fx/documents", { direction: "in", type: "", number: "IMP1", partner: supplier.id, date: "2026-03-10", currency: "EUR", rate: "5", reception_rate: "5" });
  await api("POST", `/fx/documents/${imported.id}/lines`, { item_type: "01", warehouse: place.id, item: item.id, quantity: "10", price: "2", rate: "21", duty: "20", commission: "10", excise: "5", notes: "Lot de toamnă, cutii roșii" });
  await api("POST", "/documents/validation", { ids: [imported.id] });

  // The receiving note has the cost that went into stock, and the text of the line.
  await open("Operații", "Intrări - valută");
  await row("IMP1").click();
  await settled();
  await click("Tipărire NIR");
  await settled();
  const note = await printed(() => click("Tipărire"));
  await click("Renunț");
  const stock = (await api("GET", "/stock/current")).find((s) => s.item === item.id);
  assert.equal(stock.value, "135.00", "100 lei of goods, duty 20, commission 10, excise 5");
  assert.match(note, /Ceai de import\s*Lot de toamnă, cutii roșii/, "the text of the line stands under its name");
  assert.match(note, /13\.5000\s*135\.00/, "unit price and value are those of the stock");

  // The texts of a partner in a document in currency.
  await click("Adaug");
  await choose("partner", supplier.id);
  await said("Livrează numai lunea");
  await click("Renunț");

  // "Salt" of the account sheet opens the screen of the chosen line.
  await open("Situații", "Fișe conturi");
  const account = screen.locator('input[name="account"]').first();
  await account.fill("371");
  await account.press("Tab");
  await settled();
  await screen.locator(".entries tbody tr", { hasText: "IMP1" }).first().click();
  await click("Salt");
  await title("Intrări - valută");
  await selected("IMP1");

  // The VAT journal opens the screen of a document in currency, and the registers and the
  // entries on their line.
  await quietly("POST", "/treasury/lines", { account: "5311", date: "2026-03-12", number: "CH-77", debit: "4426", credit: "5311", amount: "21.00", explanation: "Motorină", settle: [] });
  await quietly("POST", "/fx/register", { account: "5314", date: "2026-03-13", number: "CV-8", currency: "EUR", rate: "5", debit: "4426", credit: "5314", amount: "2.00", explanation: "Taxă de drum", settle: [] });
  await quietly("POST", "/entries", { date: "2026-03-14", document: "NC-9", debit: "4426", credit: "462", amount: "10.50", explanation: "Regularizare TVA", kind: "" });
  for (const [number, heading] of [["IMP1", "Intrări - valută"], ["CH-77", "Registru de casă"], ["CV-8", "Registru de casă - valută"], ["NC-9", "Articole contabile"]]) {
    await open("Situații", "Jurnale de cumpărări / vânzări");
    await click("Jurnal de cumpărări");
    await settled();
    await screen.locator(".grid tbody tr", { hasText: number }).first().click();
    await click("Deschid documentul");
    await title(heading);
    await selected(number);
  }

  // A scanner on the list of articles of a voucher, with the text of the article.
  const sugar = await api("POST", "/items", { name: "Zahăr de consum", item_type: "02", unit: "KG", vat: "21", barcode: "5949000000021", notes: "Se ține la rece" });
  await api("POST", "/stock-documents", { kind: "consumption", date: "2026-03-15", warehouse: place.id, number: "", quantity: "0", price: "0", notes: "" });
  await open("Operații", "Bonuri de consum");
  await row("15.03.2026").click();
  await settled();
  await click("Adaug linie");
  await settled();
  const scan = async (target, article) => {
    await target.focus();
    await page.keyboard.type(article.barcode);
    await page.keyboard.press("Enter");
    await said(article.notes);
    assert.equal(await field("item").inputValue(), String(article.id), "the barcode chooses the article");
  };
  await scan(field("item"), sugar);
  await click("Renunț");

  // The text of an article in a report.
  await open("Situații", "Fișe articole");
  await screen.locator('[name="item"]').selectOption(String(item.id));
  await said("A se păstra la loc uscat");
  await settled();

  // A sale offers the prices of the article, a purchase the last receipts.
  await api("PUT", `/items/${item.id}/extras`, { prices: [{ price: "26.0000" }], codes: [] });
  const customer = await api("POST", "/customers", { name: "Exemplu Client SRL" });
  for (const [direction, heading, number, partner] of [["out", "Ieșiri", "V-100", customer.id], ["in", "Intrări", "C-100", supplier.id]]) {
    await api("POST", "/documents", { direction, number, partner, date: "2026-03-16" });
    await open("Operații", heading);
    await row(number).click();
    await settled();
    await click("Adaug linie");
    await choose("item_type", "01");
    await choose("warehouse", place.id);
    await settled();
    // Where the list is typed in, the barcode goes into that field.
    await scan(screen.locator('.form .combo[data-for="item"]'), item);
    await settled();
    const offered = await field("price").evaluate((node) => [...node.list?.options ?? []].map((o) => o.value));
    assert.deepEqual(offered, direction === "out" ? ["24.7934", "26.00"] : ["13.50"], `prices offered on ${heading}`);
    await click("Renunț");
  }

  // Intrastat: the code of the article and the VAT code of the partner, on the screen and,
  // for arrivals, on paper.
  const union = await api("POST", "/suppliers", { name: "Partener Nou GmbH", country: "DE", tax_code: "DE136695976" });
  const oil = await api("POST", "/items", { name: "Ulei intracomunitar", item_type: "01", unit: "BUC", vat: "21", nc_code: "15092000" });
  const bought = await api("POST", "/documents", { direction: "in", number: "UE-1", partner: union.id, date: "2026-03-18" });
  await api("POST", `/documents/${bought.id}/lines`, { item_type: "01", warehouse: place.id, item: oil.id, quantity: "3", price: "100", rate: "21" });
  await quietly("POST", "/documents/validation", { ids: [bought.id] });
  await page.evaluate(async () => { (await import("/ui.js")).app.intrastat = { flow: "arrivals", month: "2026-03" }; });
  await open("Diverse", "Declarația Intrastat");
  const declared = screen.locator(".printout .grid");
  assert.equal(await cellOf("Cod produs", "UE-1", declared), oil.code);
  assert.equal(await cellOf("Cod TVA partener", "UE-1", declared), "DE136695976");
  const paper = await printed(() => click("Tipărire"));
  assert.match(paper, /Cod TVA partener[\s\S]*DE136695976/);

  // REGES: the date on which the imported file was generated.
  await open("Operații", "REGES");
  await click("Date de conectare");
  const file = "<Contracte><Header><Timestamp>2026-03-09T10:00:00Z</Timestamp></Header><Contract><Continut><NumarContract>999</NumarContract></Continut></Contract></Contracte>";
  await screen.getByLabel("Fișier XML contracte", { exact: true }).setInputFiles({ name: "contracte.xml", mimeType: "text/xml", buffer: Buffer.from(file) });
  await asks(() => click("Actualizare"));
  asked(/Se actualizează 0 contracte/);
  await said("Fișier generat la 09.03.2026");
  await settled();
  await click("Date de conectare");
  await screen.locator("p.note", { hasText: "Ultimul import: fișier generat la 09.03.2026." }).waitFor();

  // The parts share the page: what was chosen here must not follow into the next one.
  await page.evaluate(async () => Object.assign((await import("/ui.js")).app, { card: {}, intrastat: undefined, fx: undefined, documents: { in: {}, out: {} }, registers: {}, day: undefined }));
}
