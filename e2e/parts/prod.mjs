// A company of its own with variable production: the flat table of the opening stock, serial
// numbers with explanations, production orders with their hand-overs, production notes from
// pasted cells, the vouchers of a purchase and an inventory number that is text.
import assert from "node:assert/strict";

export default async function prod({ page, screen, go, title, row, fill, click, pick, said, cellOf, range, shot, settled, asks, asked }) {
  const orders = screen.locator(".planned .orders .grid");
  const notes = screen.locator(".planned .notes .grid");
  const consumption = screen.locator(".grid").nth(2);

  await go("Administrare", "Configurare societăți");
  await click("Adaug");
  await fill({ name: "Brutăria Test SRL", tax_code: "40021", county: "CLUJ", city: "Cluj-Napoca" });
  await click("Salvez");
  await title("Preluare date contabile");
  await screen.locator('input[name="month"]').fill("2026-01");
  await screen.locator('input[name="month"]').press("Tab");
  await screen.getByRole("button", { name: "Validare", exact: true }).click();
  await title("Articole contabile");
  await page.evaluate(async () => {
    const { app, book, refresh } = await import("/ui.js");
    const place = async (name) => (await book("POST", "/warehouses", { code: "", name, kind: "quantity" })).id;
    const depot = await place("DEPOZIT");
    await place("MAGAZIN");
    const article = (name, unit, item_type) => book("POST", "/items", { code: "", name, unit, item_type, vat: "21" });
    const flour = await article("Făină albă", "KG", "02");
    const bread = await article("Pâine de casă", "BUC", "04");
    await article("Tavă de copt", "BUC", (await book("GET", "/item-types")).find((t) => t.account === "303").code);
    await book("PUT", `/items/${bread.id}/recipe-card`, { quantity: "1.000", lines: [{ component: flour.id, quantity: "0.500", warehouse: depot }], alternatives: [] });
    await book("POST", "/suppliers", { code: "", name: "Moara Test SRL" });
    await book("PUT", "/company-options", { ...app.options, variable_production: true });
    await refresh();
    Object.assign(app, { from: "2026-01-01", to: "2026-02-28" });
  });

  // The opening stock: type, sale price and start month in one table.
  await go("Administrare", "Preluare stocuri inițiale");
  await title("Preluare stocuri inițiale");
  assert.equal(await screen.getByLabel("Luna de începere", { exact: true }).inputValue(), "01");
  await click("Adaug");
  await pick("warehouse", "0001 DEPOZIT");
  await pick("item", "00000001 Făină albă");
  await fill({ quantity: "100", price: "3" });
  assert.equal(await screen.locator('.form [name="value"]').inputValue(), "300.00", "the value follows the price");
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Tip", "Făină albă"), "Materii prime");
  await click("Adaug");
  await pick("warehouse", "0002 MAGAZIN");
  await pick("item", "00000002 Pâine de casă");
  await fill({ quantity: "2", value: "5", sale_price: "6.05" });
  assert.equal(await screen.locator('.form [name="price"]').inputValue(), "2.50", "the price follows the value");
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Preț vânzare", "Pâine de casă"), "6.0500");
  await screen.getByLabel("Filtru tip").selectOption({ label: "Produse finite" });
  await row("Făină albă").waitFor({ state: "detached" });
  await screen.getByLabel("Filtru tip").selectOption("");
  await row("Pâine de casă").click();
  await click("Serii");
  await screen.getByLabel("Lipire din foaia de calcul").fill("PC-1\tcoaptă ieri\nPC-2\t");
  await screen.locator(".form tbody tr").nth(1).waitFor();
  await click("Salvez");
  await said("Seriile au fost salvate");
  await click("Validez");
  await said("Stocurile inițiale au fost validate");
  await shot("stoc-initial-tabel");

  // An order, handed over in parts; the consumption is validated apart.
  await go("Operații", "Producție");
  await title("Producție");
  await range("2026-01-01", "2026-02-28");
  await click("Adaug comandă");
  await fill({ number: "C-7", date: "2026-01-05", quantity: "100", price: "2" });
  await pick("item", "00000002 Pâine de casă");
  await click("Salvez");
  await said("Comanda de producție C-7 a fost salvată");
  assert.equal(await cellOf("Valoare", "C-7", orders), "200.00");
  const handOver = async (date, quantity) => {
    await click("Adaug");
    assert.equal(await screen.locator('.form [name="price"]').inputValue(), "2.00", "the price is that of the order");
    await fill({ date, quantity });
    await pick("warehouse", "0002 MAGAZIN");
    await click("Salvez");
    await said("a fost salvat");
  };
  await handOver("2026-01-10", "30");
  assert.equal(await cellOf("Comandă", "10.01.2026", notes), "C-7");
  assert.equal(await cellOf("Cantitate", "Făină albă", consumption), "15.000");
  await click("Validez");
  await said("Validați mai întâi consumurile");
  await click("Validez consumurile");
  await said("Consumurile au fost validate");
  await click("Serii produs");
  await screen.getByLabel("Fișierul cu serii").setInputFiles({ name: "serii.csv", mimeType: "text/csv", buffer: Buffer.from("serie;explicatie\nPC-3;rotundă\nPC-4;\n") });
  await said("Serii citite: 2");
  await click("Salvez");
  await said("Seriile au fost salvate");
  await click("Validez");
  await said(/^Validat/);
  assert.equal(await cellOf("Valoare predată", "C-7", orders), "60.00");
  assert.equal(await cellOf("Consumuri", "C-7", orders), "45.00");
  await shot("comanda-de-productie");
  await click("Tipărire comandă");
  const sheet = page.locator("body > .sheet");
  await sheet.locator("h1", { hasText: "Comandă de producție nr. C-7" }).waitFor({ state: "attached" });
  assert.match((await sheet.textContent()).replaceAll("\u00a0", " "), /Predări.*10\.01\.2026.*60\.00.*45\.00/s);
  await page.evaluate(() => { dispatchEvent(new Event("afterprint")); document.querySelector("body > .sheet")?.remove(); });

  // Two notes from cells that were copied in a spreadsheet: they belong to no order.
  await click("Import produse");
  await screen.getByLabel("Lipire din foaia de calcul").fill("00000002\t3\t2\t20.01.2026\n00000002\t10\t1,5\t21.01.2026");
  await screen.getByLabel("Lipire din foaia de calcul").press("Tab");
  await screen.locator(".mapping select").first().waitFor();
  for (const [at, name] of ["cod", "cantitate", "pret", "data"].entries()) await screen.locator(".mapping select").nth(at).selectOption(name);
  await pick("warehouse", "0002 MAGAZIN");
  await click("Importă");
  await said("Bonuri de producție nevalidate: 2");
  assert.equal(await cellOf("Valoare", "21.01.2026", notes), "15.00");
  assert.equal(await notes.locator("tbody tr", { hasText: "BUC" }).count(), 3);
  await screen.getByLabel("Numai predările comenzii curente").check();
  await notes.locator("tbody tr", { hasText: "21.01.2026" }).waitFor({ state: "detached" });
  assert.equal(await notes.locator("tbody tr", { hasText: "BUC" }).count(), 1);
  await screen.getByLabel("Numai predările comenzii curente").uncheck();
  await notes.locator("tbody tr", { hasText: "21.01.2026" }).waitFor();

  // A closed order takes no further change.
  await asks(() => click("Închid comanda"));
  asked(/s-au predat 30\.000 din 100\.000/);
  await said("a fost închisă");
  await notes.locator("tbody tr", { hasText: "10.01.2026" }).click();
  await click("Devalidez");
  await said("este închisă");
  await click("Redeschid comanda");
  await said("este din nou deschisă");

  // The report: the products of one order, with what another warehouse gave for them.
  await go("Situații", "Situație producție");
  await title("Situație producție");
  await screen.locator('.bar [name="from"]').fill("2026-01-01");
  await settled();
  await screen.locator('.bar [name="to"]').fill("2026-01-31");
  await settled();
  await screen.locator('.bar [name="order"]').selectOption("C-7");
  await settled();
  const products = screen.locator(".grid").first();
  assert.equal(await cellOf("Preț prestabilit", "Pâine de casă", products), "2.0000");
  assert.equal(await cellOf("Consum", "Pâine de casă", products), "45.00");
  await click("Tipărire");
  await sheet.locator("h1", { hasText: "Situația producției" }).waitFor({ state: "attached" });
  assert.match((await sheet.textContent()).replaceAll("\u00a0", " "), /Comandă: C-7.*Gestiunea: MAGAZIN.*Total pe gestiune60\.00.*Total general60\.00/s);
  await page.evaluate(() => { dispatchEvent(new Event("afterprint")); document.querySelector("body > .sheet")?.remove(); });
  await click("Predări cu consumuri");
  await sheet.locator("h1", { hasText: "Situația bonurilor de predare cu consumuri" }).waitFor({ state: "attached" });
  assert.match((await sheet.textContent()).replaceAll("\u00a0", " "), /DEPOZITFăină albă.*Total general consumuri: 45\.00.*Total general produse: 60\.00/s);
  await page.evaluate(() => { dispatchEvent(new Event("afterprint")); document.querySelector("body > .sheet")?.remove(); });

  // One link of the purchase opens both vouchers, filled and not validated.
  await go("Operații", "Intrări");
  await title("Intrări");
  await click("Adaug");
  await fill({ number: "MT1", date: "2026-01-25" });
  await pick("partner", "00001 Moara Test SRL");
  await click("Salvez");
  await said("Documentul MT1 a fost salvat");
  for (const [type, item, quantity, price] of [["02 Materii prime", "00000001 Făină albă", "5", "4"], [null, "00000003 Tavă de copt", "2", "50"]]) {
    await click("Adaug linie");
    if (type) await pick("item_type", type);
    else await screen.locator('.form [name="item_type"]').selectOption({ label: (await screen.locator('.form [name="item_type"] option').allTextContents()).find((t) => /Obiecte de inventar/.test(t)) });
    await pick("warehouse", "0001 DEPOZIT");
    await pick("item", item);
    await fill({ quantity, price });
    await click("Salvez");
    await said("Linia a fost salvată");
  }
  await click("Validez");
  await said(/^Validat/);
  await click("Bon de consum");
  await said(/Bon de consum nr\. 1, Dare în folosință nr\. 1/);
  await title("Bonuri de consum");
  await row("Consum factura MT1/25.01.2026").waitFor();
  const lines = screen.locator(".grid").nth(1);
  await lines.locator("tbody tr", { hasText: "Făină albă" }).click();
  await click("Modific linia");
  await fill({ quantity: "3" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Validez");
  await said(/^Validat/);
  assert.equal(await cellOf("Cantitate", "Făină albă", lines), "3.000");
  await page.locator(".window", { hasText: "Ob. inv. aferente facturii MT1/25.01.2026" }).first().waitFor();
  await shot("bon-din-intrare");

  // The inventory number is proposed and takes any text of 16 characters.
  await go("Operații", "Imobilizări");
  await title("Imobilizări");
  const asset = async (values) => {
    await click("Adaug");
    await fill(values);
    await screen.locator('.form [name="class"]').selectOption({ index: 1 });
    await fill({ months: "24" });
    await click("Salvez");
  };
  await click("Adaug");
  assert.equal(await screen.locator('.form [name="number"]').inputValue(), "1");
  assert.equal(await screen.locator('.form [name="number"]').getAttribute("maxlength"), "16");
  await click("Renunț");
  await asset({ number: "A-12345678901234", name: "Cuptor", date: "2026-01-10", value: "9000" });
  await said("Salvat: A-12345678901234 Cuptor");
  await asset({ number: "A-12345678901234", name: "Malaxor", date: "2026-01-10", value: "9000" });
  await said(/A-12345678901234.*există/);
  await fill({ number: "1" });
  await click("Salvez");
  await said("Salvat: 1 Malaxor");
  await settled();

  { // review 36-openingStock
    // The start month stands in a frame of its own with its rule, the filter of the table is named,
    // and the computed value says so.
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row("Exemplu SRL").click();
    await click("Lucrez cu societatea selectată");
    await title("Articole contabile");
    await page.evaluate(async () => (await import("/ui.js")).open("openingStock"));
    await title("Preluare stocuri inițiale");
    await screen.locator(".start-month .note", { hasText: "se alege înainte de preluare" }).waitFor();
    await screen.locator(".type-filter span", { hasText: "Filtru tip:" }).waitFor();
    assert.equal(await screen.locator(".type-filter span").isVisible(), true);
    assert.ok((await screen.locator(".type-filter span").boundingBox()).width > 30, "the name shows");
    await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
    assert.match(await screen.locator('.form.inline [name="value"]').getAttribute("title"), /Se calculează din stoc și preț/);
    await click("Renunț");
  }
}
