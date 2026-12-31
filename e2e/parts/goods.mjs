// The packaging report of the first company, then stock in a company of its own: opening
// stock, production, transfers, consumption, stocktaking, the other stock operations, lots,
// prices, the reports and printed documents, offer lists, code lists, labels and scanning.
import assert from "node:assert/strict";

export default async function goods({ page, screen, go, title, row, fill, click, pick, said, cellOf, shot, settled, asks, asked }) {
  const sheet = page.locator("body > .sheet");
  /** Waits for a printed heading and gives the text of the sheet. */
  const printed = async (heading) => {
    await sheet.locator("h1", { hasText: heading }).first().waitFor({ state: "attached" });
    const content = (await sheet.textContent()).replaceAll("\u00a0", " ");
    await page.evaluate(() => {
      dispatchEvent(new Event("afterprint"));
      document.querySelector("body > .sheet")?.remove();
    });
    return content;
  };
  const other = async (item) => {
    await page.locator("nav > details > summary", { hasText: "Operații" }).click();
    await page.locator("nav details.sub > summary", { hasText: "Alte operații cu stocuri" }).click();
    await page.locator("nav button", { hasText: new RegExp(`^${item}$`) }).click();
  };
  const csv = async (text, name = "linii.csv") => {
    await screen.getByLabel("Fișierul").setInputFiles({ name, mimeType: "text/csv", buffer: Buffer.from(text) });
    await screen.locator(".mapping select").first().waitFor();
    await click("Importă");
  };
  const newDocument = async (values, choices = {}) => {
    await click("Adaug");
    await fill(values);
    for (const [name, label] of Object.entries(choices)) await pick(name, label);
    await click("Salvez");
    await said("a fost salvat");
  };
  const validate = async () => {
    await click("Validez");
    await said(/^Validat/);
  };
  const detail = () => screen.locator(".grid").nth(1);
  const tab = async (menu, name) => {
    await go(menu, name);
    await title(name);
  };

  // The packaging report of the first company, as it is and day by day.
  await page.evaluate(async () => Object.assign((await import("/ui.js")).app, { from: "2026-01-01", to: "2026-03-31" }));
  await tab("Situații", "Situație ambalaje SGR");
  await click("Situație");
  assert.match(await printed("Situația ambalajelor SGR"), /PET 0,5.*Total/s);
  await click("Situație detaliată");
  assert.match(await printed("Situația detaliată a ambalajelor SGR"), /PET 0,5.*20\.02\.2026.*Stoc final/s);
  await click("Tipărire pe zile");
  assert.match(await printed("Situația ambalajelor SGR"), /20\.02\.2026.*Valoarea mișcărilor din zi/s);

  await go("Administrare", "Configurare societăți");
  await click("Adaug");
  await fill({ name: "Marfă Test SRL", tax_code: "40005", county: "CLUJ", city: "Cluj-Napoca", address: "Strada Depozitului 1" });
  await click("Salvez");
  await title("Preluare date contabile");
  await screen.locator('input[name="month"]').fill("2026-01");
  await screen.locator('input[name="month"]').press("Tab");
  await screen.getByRole("button", { name: "Validare", exact: true }).click();
  await title("Articole contabile");
  await page.evaluate(async () => Object.assign((await import("/ui.js")).app, { from: "2026-01-01", to: "2026-01-31" }));

  // Opening stock: the template, then a file that brings in warehouse and items.
  await go("Administrare", "Preluare stocuri inițiale");
  await title("Preluare stocuri inițiale");
  const [template] = await Promise.all([page.waitForEvent("download"), click("Machetă Excel")]);
  assert.equal(template.suggestedFilename(), "macheta-stocuri.xlsx");
  await click("Preluare din Excel");
  await csv("cod;denumire;cantitate;um;pret;tip;gestiune;den_gest;pret_vanz;cod_bare\n" +
    "100;Făină;50;KG;2.50;02;01;DEPOZIT;;5941234000013\n101;Cafea boabe;10;KG;60;02;01;DEPOZIT;;\n102;Apă plată;100;BUC;1;01;01;DEPOZIT;2.42;\n", "stoc.csv");
  await said(/Linii adăugate: 3, valoare 825\.00/);
  await row("Cafea boabe").waitFor();
  await click("Validez");
  await said("Stocurile inițiale au fost validate");
  await click("Tipărire");
  assert.match(await printed("Lista stocurilor inițiale"), /Marfă Test SRL.*cod fiscal 40005.*Făină.*Gestionar/s);
  await shot("stoc-initial");

  // A service with a recipe: selling it makes its production note.
  await go("Fișiere", "Tipuri de articole / servicii");
  await title("Tipuri de articole / servicii");
  await click("Adaug");
  await fill({ name: "Preparate", account: "345", income_account: "704", expense_account: "711" });
  for (const flag of ["sellable", "produced", "unstocked"]) await screen.locator(`.form [name="${flag}"]`).check();
  await click("Salvez");
  await row("Preparate").waitFor();
  const kind = (await cellOf("Cod", "Preparate")).trim();
  await go("Fișiere", "Articole");
  await title("Articole");
  await click("Adaug");
  await fill({ name: "Espresso", unit: "buc" });
  await pick("item_type", `${kind} Preparate`);
  await click("Salvez");
  await row("Espresso").waitFor();
  await row("Espresso").click();
  await click("Rețetă");
  await click("Componentă nouă");
  await screen.locator('tr.part [name="component_item"]').selectOption({ label: "Cafea boabe" });
  await screen.locator('tr.part [name="quantity"]').fill("0.010");
  await click("Salvez");
  await said("Rețeta a fost salvată");
  await go("Fișiere", "Clienți");
  await title("Clienți");
  await click("Adaug");
  await fill({ name: "Client Marfă" });
  await click("Salvez");
  await row("Client Marfă").waitFor();
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await newDocument({ date: "2026-01-10" }, { partner: "00001 Client Marfă" });
  await click("Adaug linie");
  await pick("item_type", `${kind} Preparate`);
  await pick("item", "00000103 Espresso");
  await fill({ quantity: "20", price: "8" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await validate();
  await go("Operații", "Producție");
  await title("Producție");
  await row("Espresso").click();
  await screen.locator("p", { hasText: "Bon generat la validarea ieșirii 1" }).waitFor();
  assert.equal(await cellOf("Cantitate", "Cafea boabe", detail()), "0.200");
  await shot("productie-din-iesire");

  // A transfer to a second warehouse, with a new entry price for what arrives.
  await go("Fișiere", "Gestiuni");
  await title("Gestiuni");
  await click("Adaug");
  await fill({ name: "MAGAZIN" });
  await click("Salvez");
  await row("MAGAZIN").waitFor();
  await go("Operații", "Transferuri");
  await title("Transferuri");
  await newDocument({ date: "2026-01-20" }, { warehouse: "01 DEPOZIT", target: "0002 MAGAZIN" });
  await click("Adaug linie");
  await pick("item", "100 Făină");
  await fill({ quantity: "10" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Extindere (preț nou)");
  await screen.locator("th", { hasText: "Valoare nouă" }).waitFor();
  await settled();
  await detail().locator("tbody tr", { hasText: "Făină" }).click();
  await click("Modific linia");
  await fill({ new_price: "3" });
  assert.equal(await screen.locator('.form [name="new_value"]').inputValue(), "30.00", "the new value follows the price");
  await fill({ new_value: "40" });
  assert.equal(await screen.locator('.form [name="new_price"]').inputValue(), "4.00", "the new price follows the value");
  await fill({ new_price: "3" });
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Valoare nouă", "Făină", detail()), "30.00");
  await validate();
  await click("N.C.");
  await screen.locator("h2", { hasText: "Nota contabilă" }).waitFor();
  await screen.locator("tbody tr", { hasText: "5.00" }).first().waitFor();
  await click("Tipărire");
  assert.match(await printed("Notă de transfer"), /Gestiunea primitoare: MAGAZIN/);
  await click("Aviz de însoțire");
  assert.match(await printed("Aviz de însoțire"), /Fără factură.*Preț vânzare cu TVA.*Aviz de însoțire/s);
  await click("Notă de recepție");
  assert.match(await printed("Notă de recepție"), /Cont debitor.*Total valoare \+ TVA/s);

  // A consumption voucher with its lines from a file.
  await go("Operații", "Bonuri de consum");
  await title("Bonuri de consum");
  await newDocument({ date: "2026-01-22" }, { warehouse: "01 DEPOZIT" });
  await click("Import din Excel");
  await csv("cod;cantitate\n100;5\n");
  await said("Linii importate: 1");
  // A scanner types the code and Enter into the list of articles.
  await click("Adaug linie");
  await screen.locator('.form [name="item"]').focus();
  await page.keyboard.type("5941234000013");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="item"]').selectedOptions[0]?.textContent.includes("Făină"));
  await click("Renunț");
  await validate();
  await click("Tipărire");
  assert.match(await printed("Bon de consum"), /Șef compartiment.*Gestionar.*Primitor/s);

  // Stocktaking: the counting list out, the counted stock back, the differences.
  await other("Inventariere");
  await title("Inventariere");
  await newDocument({ date: "2026-01-31" }, { warehouse: "01 DEPOZIT" });
  const [counting] = await Promise.all([page.waitForEvent("download"), click("Export Excel")]);
  assert.equal(counting.suggestedFilename(), "inventar.xlsx");
  await click("Listă de numărare");
  await printed("Listă de numărare");
  await click("Decizia de inventariere");
  await screen.locator('[name="president"]').fill("Popa Ana");
  await click("Tipăresc decizia");
  assert.match(await printed("Decizie de inventariere"), /Popa Ana/);
  await click("Import din Excel");
  await csv("cod;cantitate\n100;34\n101;9.8\n");
  await said("Linii importate: 2");
  assert.equal(await cellOf("Diferență", "Făină", detail()), "-1.000");
  await screen.locator("p", { hasText: /Plusuri: .* Minusuri: .* Total diferențe: / }).waitFor();
  await validate();
  await click("Tipărire");
  assert.match(await printed("Listă de inventariere"), /Stoc scriptic.*Comisia de inventariere/s);
  await shot("inventar");

  // The item ledger: what the final stock is made of, and where an issue came from.
  await go("Situații", "Fișe articole");
  await title("Fișe articole");
  await screen.locator('.bar [name="item"]').selectOption({ label: "100 Făină" });
  await settled();
  await click("Componența stocului final");
  await screen.locator("h2", { hasText: "Componența stocului final" }).waitFor();
  await screen.locator("tbody tr", { hasText: "Bon de consum" }).first().click();
  await click("Descărcări");
  await screen.locator("h2", { hasText: "Intrări descărcate de ieșirea curentă" }).waitFor();
  await screen.locator("tbody tr", { hasText: "Stoc inițial" }).last().waitFor();
  await click("Tipărire toate fișele");
  assert.match(await printed("Fișa de magazie"), /100 Făină/);
  await screen.locator("tbody tr", { hasText: "Bon de consum" }).first().click();
  await click("Deschide operația");
  await title("Bonuri de consum");

  await go("Situații", "Situație consumuri");
  await title("Situație consumuri");
  await screen.locator('.bar [name="item_type"]').selectOption("Materii prime");
  await settled();
  await click("Cumulat pe articole");
  assert.match(await printed("Situația consumurilor cumulată pe articole"), /Tip articol: Materii prime.*Făină/s);
  await go("Situații", "Situație producție");
  await title("Situație producție");
  await screen.locator("tbody tr", { hasText: "Espresso" }).first().click();
  await screen.getByRole("checkbox", { name: "Afișează numai consumurile aferente produsului selectat" }).check();
  await screen.locator("h2", { hasText: "Consumurile bonului" }).waitFor();
  await click("Predări cu consumuri");
  assert.match(await printed("Situația bonurilor de predare cu consumuri"), /Espresso.*Consumuri.*Cafea boabe.*Total general consumuri: .*Total general produse: .*Primitor/s);
  await click("Cumulat cu consumuri");
  assert.match(await printed("Situația bonurilor de predare cu consumuri, cumulată"), /Espresso.*Gestiune descărcare.*Cafea boabe.*Total general produse/s);
  await go("Situații", "Raport de gestiune");
  await title("Raport de gestiune");
  await screen.locator('.bar [name="warehouse"]').selectOption("all");
  await settled();
  await click("Tipărire pe zile");
  assert.match(await printed("Raport de gestiune"), /Toate gestiunile.*Data: /s);

  // Lots: the company follows them, an article is marked, its receipt names the lot.
  await go("Administrare", "Setări diverse");
  await title("Setări diverse");
  await screen.locator('[name="lot_tracking"]').check();
  await click("Salvez alte opțiuni");
  await said("Opțiunile au fost salvate");
  await go("Fișiere", "Articole");
  await title("Articole");
  await click("Adaug");
  await fill({ name: "Iaurt", unit: "buc" });
  await screen.locator('.form [name="lots"]').check();
  await fill({ plu: "77", nc_code: "0403" });
  await screen.locator("#codes-nc option").first().waitFor({ state: "attached" });
  await fill({ nc_code: "" });
  await click("Salvez");
  await row("Iaurt").waitFor();
  assert.equal(await cellOf("Cu loturi", "Iaurt"), "da");
  assert.equal(await cellOf("Cod PLU", "Iaurt"), "77");
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await click("Adaug");
  await fill({ name: "Lactate" });
  await click("Salvez");
  await row("Lactate").waitFor();
  await go("Operații", "Intrări");
  await title("Intrări");
  await newDocument({ number: "L1", date: "2026-01-25" }, { partner: "00001 Lactate" });
  await click("Adaug linie");
  await pick("item_type", "01 Mărfuri");
  await pick("warehouse", "01 DEPOZIT");
  await pick("item", "00000104 Iaurt");
  await fill({ quantity: "6", price: "1.5" });
  await click("Salvez");
  // The new line asks for its lot; given up there, the validation asks again.
  const lotWindow = page.locator("dialog.panel");
  const inWindow = (name) => lotWindow.getByRole("button", { name, exact: true }).click();
  const giveLot = async (values) => {
    await lotWindow.locator('[name="lot"]').waitFor();
    for (const [name, value] of Object.entries(values)) await lotWindow.locator(`[name="${name}"]`).fill(value);
    await asks(() => inWindow("Salvez"));
    asked(/Lotul „.*” nu este introdus la acest articol/);
  };
  await lotWindow.locator('[name="lot"]').waitFor();
  await inWindow("Renunț");
  await click("Validez");
  await lotWindow.locator('[name="lot"]').waitFor();
  await inWindow("Renunț");
  await said(/nu a fost validat. Lipsește lotul: Iaurt/);
  await click("Validez");
  await giveLot({ lot: "A7", expiry: "2026-02-15", alert_days: "20", notes: "A se păstra la rece", made: "2026-01-10" });
  await said(/^Validat/);
  await go("Situații", "Situație stocuri");
  await title("Situație stocuri");
  await screen.locator('[name="by_lot"]').check();
  await screen.locator("th", { hasText: "Valabilitate" }).waitFor();
  assert.equal(await cellOf("Lot", "Iaurt"), "A7");
  await shot("stocuri-pe-loturi");

  // A production typed without a preset price: a question, then the price of the recipe.
  await go("Fișiere", "Articole");
  await title("Articole");
  await click("Adaug");
  await fill({ name: "Pâine", unit: "buc" });
  await pick("item_type", "04 Produse finite");
  await click("Salvez");
  await row("Pâine").waitFor();
  await row("Pâine").click();
  await click("Rețetă");
  await fill({ report: "10" });
  await click("Componentă nouă");
  await screen.locator('tr.part [name="component_item"]').selectOption({ label: "Făină" });
  await screen.locator('tr.part [name="quantity"]').fill("5");
  await click("Salvez");
  await said("Rețeta a fost salvată");
  await go("Operații", "Producție");
  await title("Producție");
  await click("Adaug");
  await fill({ date: "2026-01-28", quantity: "4" });
  await pick("warehouse", "01 DEPOZIT");
  await pick("item", "00000105 Pâine");
  await asks(() => click("Salvez"));
  asked(/Nu ați completat prețul prestabilit/);
  await detail().locator("tbody tr", { hasText: "Făină" }).waitFor();
  assert.equal(await cellOf("Cantitate", "Făină", detail()), "2.000", "the recipe is written for ten pieces");
  await click("Serii produs");
  await screen.getByLabel("Serie", { exact: true }).fill("P-1");
  await screen.getByLabel("Explicație", { exact: true }).last().fill("coaptă azi");
  await click("Adaug serie");
  await screen.getByLabel("Serie", { exact: true }).last().fill("P-2");
  await click("Salvez");
  await said("Seriile au fost salvate");
  await click("Serii produs");
  const written = () => screen.locator('.form [aria-label="Serie"], .form [aria-label="Explicație"]').evaluateAll((list) => list.map((n) => n.value));
  assert.deepEqual(await written(), ["P-1", "coaptă azi", "P-2", ""]);
  await click("Renunț");
  await asks(() => click("Validez"));
  asked(/conform consumurilor/);
  await said(/^Validat/);

  // A warehouse at sale price asks first; its purchases show the markup, and prices change
  // one article at a time.
  await go("Fișiere", "Gestiuni");
  await title("Gestiuni");
  await click("Adaug");
  await fill({ name: "RAFT" });
  await screen.locator('.form [name="at_sale_price"]').check();
  await asks(() => click("Salvez"));
  asked(/proces verbal de schimbare de preț/);
  await row("RAFT").waitFor();
  await go("Operații", "Intrări");
  await title("Intrări");
  await newDocument({ number: "R1", date: "2026-01-29" }, { partner: "00001 Lactate" });
  await click("Adaug linie");
  await pick("item_type", "01 Mărfuri");
  await pick("warehouse", "0003 RAFT");
  await pick("item", "102 Apă plată");
  await screen.locator(".form p", { hasText: "Stoc în alte gestiuni: DEPOZIT: 100" }).waitFor();
  await fill({ quantity: "10", price: "1" });
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Adaos unitar", "Apă plată", detail()), "1.00");
  assert.equal(await cellOf("Adaos %", "Apă plată", detail()), "100.00");
  await validate();
  await other("Schimbare preț de vânzare");
  await title("Schimbare preț de vânzare");
  await click("Adaug");
  await fill({ date: "2026-01-30" });
  await pick("item", "102 Apă plată");
  await fill({ price: "3.63" });
  assert.equal(await screen.locator('.form [name="difference"]').inputValue(), "1.21");
  await click("Salvez");
  await said("Schimbarea de preț a fost salvată");
  await row("Apă plată").click();
  await validate();
  assert.equal(await cellOf("Stoc", "Apă plată"), "10.000");
  assert.equal(await cellOf("Diferență valoare", "Apă plată"), "12.10");
  await click("Tipărire");
  assert.match(await printed("Proces verbal de schimbare a prețului"), /2\.42.*3\.63/s);
  await shot("schimbare-pret");

  // Offer lists and the code lists.
  await go("Fișiere", "Articole");
  await title("Articole");
  await click("Liste de oferte");
  await click("Setări");
  await screen.getByLabel("Antet (imagine)").setInputFiles({ name: "sigla.png", mimeType: "image/png", buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64") });
  await said("Imaginea a fost salvată");
  await screen.locator('.form [name="logo"]').check();
  await screen.locator('.form [name="show_price_with_vat"]').check();
  await screen.locator('.form [name="show_warranty"]').check();
  await fill({ header: "Oferta iernii", footer: "Prețuri valabile 30 de zile", page_footer: "Mulțumim" });
  await click("Articole");
  await screen.getByLabel("Garanție Apă plată").fill("24 luni");
  await click("Tipărire");
  assert.match(await printed("Ofertă de preț"), /Oferta iernii.*Apă plată.*3\.63.*24 luni.*Mulțumim.*30 de zile/s);
  await click("Coduri NC și CPV");
  await screen.locator('[name="search"]').last().fill("grau");
  await screen.locator("td", { hasText: "10019900" }).waitFor();
  await click("Coduri CPV");
  await screen.locator('[name="search"]').last().fill("03000000");
  await screen.locator("td", { hasText: "03000000-1" }).waitFor();

  // Labels: a header picture, and a box moved with the mouse.
  await go("Diverse", "Etichete");
  await title("Etichete");
  await click("Setări");
  await settled();
  const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");
  await screen.getByLabel("Imaginea de antet").setInputFiles({ name: "antet.png", mimeType: "image/png", buffer: png });
  await said("Imaginea a fost salvată");
  await screen.locator('[aria-label="Antet (imagine)"]:checked').waitFor().catch(async (error) => {
    console.log(await screen.locator('[aria-label="Antet (imagine)"], [type="file"]').evaluateAll((nodes) => nodes.map((n) => `${n.outerHTML} ${n.checked} ${n.files?.length}`)));
    throw error;
  });
  await screen.locator(".preview .label img").waitFor();
  const top = screen.locator('[aria-label="Denumire vertical"]');
  const before = Number(await top.inputValue());
  const name = screen.locator('.preview .label > div[data-key="name"]');
  const box = await name.boundingBox();
  await page.mouse.move(box.x + 10, box.y + 4);
  await page.mouse.down();
  await page.mouse.move(box.x + 10, box.y + 42, { steps: 4 });
  await page.mouse.up();
  assert.ok(Number(await top.inputValue()) > before + 0.5, "the box moved down about a centimetre");
  const wide = screen.locator('[aria-label="Denumire lățime"]');
  const width = Number(await wide.inputValue());
  const moved = await name.boundingBox();
  await page.mouse.move(moved.x + moved.width - 3, moved.y + moved.height - 3);
  await page.mouse.down();
  await page.mouse.move(moved.x + moved.width - 41, moved.y + moved.height - 3, { steps: 4 });
  await page.mouse.up();
  assert.ok(Number(await wide.inputValue()) < width - 0.5, "the box became narrower from its corner");
  await shot("etichete");

  // A special operation: a load is proposed at the last price, a discharge costs by itself.
  await other("Operații speciale");
  await title("Operații speciale");
  await newDocument({ date: "2026-01-31" }, { warehouse: "01 DEPOZIT" });
  await click("Adaug linie");
  await pick("item", "100 Făină");
  await settled();
  const price = screen.locator('.form [name="price"]');
  assert.equal(await price.inputValue(), "2.50");
  await fill({ quantity: "2" });
  assert.equal(await screen.locator('.form [name="value"]').inputValue(), "5.00");
  await fill({ value: "6" });
  assert.equal(await price.inputValue(), "3.00", "a typed value gives the price back");
  await fill({ account: "7588" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Adaug linie");
  await pick("item", "101 Cafea boabe");
  await pick("operation", "Descărcare");
  await settled();
  assert.equal(await price.isEditable(), false);
  await click("Renunț");
  await validate();
  await click("Tipărire");
  // As in the reference program the paper is named after the operation.
  assert.match(await printed("cantitate"), /Făină.*6\.00/s);

  // A disassembly: the article taken apart shows what it cost.
  await other("Dezmembrări");
  await title("Dezmembrări");
  await newDocument({ date: "2026-01-31", quantity: "1" }, { warehouse: "01 DEPOZIT", item: "101 Cafea boabe" });
  await click("Adaug linie");
  await pick("type", "01 Mărfuri");
  assert.equal(await screen.locator('.form [name="item"] option', { hasText: "Făină" }).count(), 0);
  await pick("type", "02 Materii prime");
  await pick("item", "100 Făină");
  await fill({ quantity: "10", price: "6" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await screen.locator("p", { hasText: "Preț de descărcare: 60.00 | Valoare: 60.00" }).waitFor();
  assert.equal(await cellOf("Tip", "Făină", detail()), "Materii prime");
  await validate();
  assert.equal(await cellOf("Preț", "Cafea boabe"), "60.00");
  await click("Tipărire");
  assert.match(await printed("Proces verbal de dezmembrare"), /Cafea boabe.*Făină/s);

  // Inventory objects: bought, given in use, scrapped, and listed by situation.
  await tab("Fișiere", "Articole");
  await click("Adaug");
  await fill({ name: "Scaun", unit: "buc" });
  await pick("item_type", "06 Obiecte de inventar");
  await click("Salvez");
  await row("Scaun").waitFor();
  const chair = `${(await cellOf("Cod", "Scaun")).trim()} Scaun`;
  await tab("Operații", "Intrări");
  await newDocument({ number: "O1", date: "2026-01-30" }, { partner: "00001 Lactate" });
  await click("Adaug linie");
  await pick("item_type", "06 Obiecte de inventar");
  await pick("warehouse", "01 DEPOZIT");
  await pick("item", chair);
  await fill({ quantity: "2", price: "100" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await validate();
  await other("Dare în folosință ob. inv\\.");
  await title("Dare în folosință");
  await newDocument({ date: "2026-01-30" }, { warehouse: "01 DEPOZIT" });
  await click("Adaug linie");
  // Only what can be taken is offered, with its quantity.
  await pick("item", `${chair} (2.000)`);
  await fill({ quantity: "1" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await validate();
  await click("Tipărire");
  assert.match(await printed("Proces verbal de dare în folosință"), /Scaun/);
  await click("Casare");
  await settled();
  await newDocument({ date: "2026-01-31" });
  await click("Adaug linie");
  await pick("item", `${chair} (1.000)`);
  await fill({ quantity: "1" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await validate();
  await tab("Situații", "Situație obiecte inventar");
  await screen.locator('.bar [name="situation"]').selectOption("Date în folosință");
  await settled();
  await row("Scaun").click();
  await click("Fișa articolului");
  await title("Fișe articole");

  // A warranty for a transfer, whose settings come back the next time; then e-Transport.
  await tab("Operații", "Transferuri");
  await row("20.01.2026").click();
  await settled();
  const warranty = async () => {
    await click("Garanție");
    await screen.locator("h2", { hasText: "Certificat de garanție" }).waitFor();
  };
  await warranty();
  await screen.getByLabel("Ok Făină").check();
  await fill({ months: "12", buyer: "Popescu" });
  assert.equal(await screen.getByLabel("Garanție Făină (luni)").inputValue(), "12", "the duration fills every article");
  await screen.locator("form.form").getByRole("button", { name: "Tipărire", exact: true }).click();
  assert.match(await printed("Certificat de garanție"), /Popescu.*12 luni/s);
  await warranty();
  assert.equal(await screen.locator('.form [name="months"]').inputValue(), "12");
  await click("Renunț");
  await click("e-Transport");
  await title("e-Transport");

  // Activities and projects: the article brings its activity, a line takes a project.
  await tab("Fișiere", "Grupe");
  for (const [tabName, values] of [["Activități / Centre de profit", { code: "1", name: "Atelier" }], ["Proiecte", { code: "P1", name: "Reparații" }], ["Grupe articole", { code: "G1", name: "Cereale" }]]) {
    await click(tabName);
    await click("Adaug");
    await fill(values);
    await click("Salvez");
    await row(values.name).waitFor();
  }
  await tab("Fișiere", "Articole");
  await row("Făină").click();
  await click("Modific");
  await pick("activity", "1 Atelier");
  await pick("group", "G1 Cereale");
  await click("Salvez");
  await row("Atelier").waitFor();
  await tab("Operații", "Bonuri de consum");
  await newDocument({ date: "2026-01-31" }, { warehouse: "01 DEPOZIT" });
  await click("Adaug linie");
  await pick("item", "100 Făină");
  await fill({ quantity: "1" });
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.match(await cellOf("Activitate", "Făină", detail()), /Atelier/);
  await detail().locator("tbody tr", { hasText: "Făină" }).click();
  await click("Proiect");
  await pick("project", "P1 Reparații");
  await click("Salvez");
  await detail().locator("tbody tr", { hasText: "Reparații" }).waitFor();
  assert.match(await cellOf("Proiect", "Făină", detail()), /Reparații/);
  await validate();
  await tab("Situații", "Situație consumuri");
  for (const name of ["activity", "project"]) {
    await screen.locator(`.bar [name="${name}"]`).selectOption({ index: 1 });
    await settled();
  }
  assert.equal(await screen.locator(".grid tbody tr:not(.total)").count(), 1, "only the line of the activity and the project");
  for (const name of ["activity", "project"]) {
    await screen.locator(`.bar [name="${name}"]`).selectOption("");
    await settled();
  }
  await screen.locator('.bar [name="group"]').selectOption("Cereale");
  await settled();
  assert.equal(await screen.locator(".grid tbody tr", { hasText: "Cafea" }).count(), 0, "only the items of the group");
  await row("Făină").waitFor();
  await screen.locator('.bar [name="group"]').selectOption("");
  await settled();
  await tab("Situații", "Fișe articole");
  await screen.locator('.bar [name="item"]').selectOption({ label: "100 Făină" });
  await settled();
  await screen.locator('.bar [name="activity"]').selectOption({ label: "1 Atelier" });
  await settled();
  assert.equal(await screen.locator(".grid").first().locator("tbody tr:not(.total)").count(), 1, "one operation of the activity");
  await screen.locator('.bar [name="activity"]').selectOption("");
  await settled();

  // Vouchers with one number and date are printed together.
  await tab("Operații", "Bonuri de consum");
  for (let i = 0; i < 2; i++) {
    await newDocument({ number: "77", date: "2026-01-31" }, { warehouse: "01 DEPOZIT" });
    await click("Adaug linie");
    await pick("item", "100 Făină");
    await fill({ quantity: "1" });
    await click("Salvez");
    await said("Linia a fost salvată");
    await validate();
  }
  await click("Tipărire");
  assert.equal((await printed("Bon de consum")).match(/Bon de consum nr\. 77/g).length, 2);

  // The counting of a shop shows the sale price too.
  await other("Inventariere");
  await title("Inventariere");
  await newDocument({ date: "2026-01-31" }, { warehouse: "0003 RAFT" });
  await screen.locator("th", { hasText: "Preț vânzare" }).waitFor();

  // A long production: consumption lines have their day and are validated on their own.
  const longCycle = async (on) => {
    await tab("Administrare", "Setări diverse");
    await screen.locator('[name="long_production"]').setChecked(on);
    await click("Salvez alte opțiuni");
    await said("Opțiunile au fost salvate");
  };
  await longCycle(true);
  await tab("Operații", "Producție");
  await click("Adaug");
  await fill({ date: "2026-01-31", quantity: "1", price: "1" });
  await pick("warehouse", "01 DEPOZIT");
  await pick("item", "00000105 Pâine");
  await click("Salvez");
  await screen.locator("th", { hasText: "Consum validat" }).waitFor();
  await click("Adaug linie");
  const types = await screen.locator('.form [name="type"] option').allTextContents();
  assert.ok(types.some((t) => t.startsWith("Nedefinit")) && !types.some((t) => t.includes("Produse finite")), types.join("; "));
  await click("Renunț");
  await click("Validez consumurile");
  await said("Consumurile au fost validate");
  await longCycle(false);

  // Purchases by lot, and sales by the supplier of the pieces sold.
  await tab("Situații", "Situație aprovizionări");
  await screen.locator('.bar [name="lot"]').selectOption("A7");
  await settled();
  assert.equal(await screen.locator(".grid tbody", { hasText: "Făină" }).count(), 0);
  await click("Situație detaliată");
  assert.match(await printed("Situația aprovizionărilor"), /Lot: A7.*Iaurt/s);
  await tab("Operații", "Ieșiri");
  await newDocument({ date: "2026-01-31" }, { partner: "00001 Client Marfă" });
  await click("Adaug linie");
  await pick("item_type", "01 Mărfuri");
  await pick("warehouse", "0003 RAFT");
  await pick("item", "102 Apă plată");
  await fill({ quantity: "2", price: "3" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await validate();
  await tab("Situații", "Situație vânzări");
  await screen.locator('.bar [name="supplier"]').selectOption("Lactate");
  await settled();
  await row("Apă plată").waitFor();
  await click("Clienți");
  assert.match(await printed("Situația vânzărilor cumulată pe clienți"), /Furnizor: Lactate.*Client Marfă/s);
  await shot("vanzari-pe-furnizor");

  // A second lot, then a sale that takes from both.
  await tab("Operații", "Intrări");
  await newDocument({ number: "L2", date: "2026-01-30" }, { partner: "00001 Lactate" });
  await click("Adaug linie");
  await pick("item_type", "01 Mărfuri");
  await pick("warehouse", "01 DEPOZIT");
  await pick("item", "00000104 Iaurt");
  await fill({ quantity: "5", price: "2" });
  await click("Salvez");
  await giveLot({ lot: "B8", expiry: "2026-03-15" });
  await said("Alegerea a fost salvată");
  await validate();
  await tab("Operații", "Ieșiri");
  await newDocument({ date: "2026-01-31" }, { partner: "00001 Client Marfă" });
  await click("Adaug linie");
  await pick("item_type", "01 Mărfuri");
  await pick("warehouse", "01 DEPOZIT");
  await pick("item", "00000104 Iaurt");
  await fill({ quantity: "8", price: "4" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Validez");
  const taken = (at) => lotWindow.locator("tbody tr").nth(at).locator('input[inputmode="decimal"]');
  await taken(1).waitFor();
  // The lot that expires first is proposed first.
  assert.deepEqual([await taken(0).inputValue(), await taken(1).inputValue()], ["6.000", "2.000"]);
  await taken(0).fill("4");
  await lotWindow.locator(".sums .bad", { hasText: "2" }).waitFor();
  await inWindow("Accept");
  await said(/nu este acoperită: 6.000 din 8.000/);
  await taken(1).fill("4");
  await shot("descarcare-manuala");
  await inWindow("Accept");
  await said(/^Validat/);
  assert.equal(await cellOf("Lot / intrare", "Iaurt", detail()), "A7: 4, B8: 4");
  // 4 x 1.5 + 4 x 2 = 14 of 32.
  assert.equal(await cellOf("Adaos", "Iaurt", detail()), "18.00");
  await tab("Situații", "Situație stocuri");
  await screen.locator('[name="by_lot"]').check();
  await screen.locator("th", { hasText: "Valabilitate" }).waitFor();
  await row("B8").waitFor();
  assert.deepEqual([await cellOf("Cant. ieșită", "A7"), await cellOf("Stoc final", "A7"), await cellOf("Sold final", "B8")], ["4.000", "2.000", "2.00"]);
  await screen.locator('[name="by_lot"]').uncheck();
  await settled();
  // The window with the lots of the article.
  await tab("Fișiere", "Articole");
  await row("Iaurt").click();
  await click("Loturi");
  await lotWindow.locator("tbody tr", { hasText: "A7" }).click();
  assert.equal(await lotWindow.locator('[name="notes"]').inputValue(), "A se păstra la rece");
  await lotWindow.locator('[name="alert_days"]').fill("30");
  await inWindow("Salvez");
  await said("Lotul a fost salvat");
  await shot("loturi");
  await inWindow("Ieșire");

  // A transfer to a shop proposes the sale price of the article.
  await tab("Operații", "Transferuri");
  await newDocument({ date: "2026-01-31" }, { warehouse: "01 DEPOZIT", target: "0003 RAFT" });
  await click("Adaug linie");
  await pick("item", "102 Apă plată");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="price"]').value === "3.63");
  await click("Renunț");

  // An item priced in currency: a lei invoice takes the rate, a currency one keeps the price.
  await tab("Fișiere", "Articole");
  await click("Adaug");
  await fill({ name: "Licență", unit: "buc", price: "10" });
  await screen.locator('.form [name="in_currency"]').check();
  await pick("item_type", "17 Servicii vândute");
  await click("Salvez");
  await row("Licență").waitFor();
  const licence = `${(await cellOf("Cod", "Licență")).trim()} Licență`;
  await tab("Operații", "Ieșiri");
  await newDocument({ date: "2026-01-31" }, { partner: "00001 Client Marfă" });
  await click("Adaug linie");
  await pick("item_type", "17 Servicii vândute");
  await pick("item", licence);
  await screen.locator('.form [name="fx_rate"]').waitFor();
  await settled();
  await fill({ fx_rate: "5" });
  assert.equal(await screen.locator('.form [name="price"]').inputValue(), "50.00");
  await click("Renunț");
  await tab("Operații", "Ieșiri - valută");
  await newDocument({ date: "2026-01-31", currency: "EUR", rate: "5" }, { partner: "00001 Client Marfă" });
  await click("Adaug linie");
  await pick("item_type", "17 Servicii vândute");
  await pick("item", licence);
  assert.equal(await screen.locator('.form [name="price"]').inputValue(), "10.00");
  await click("Renunț");

  // Scanning: a line at the first scan, one piece more at the next, and an unknown code can
  // become an article.
  await tab("Operații", "Ieșiri");
  await newDocument({ date: "2026-01-31" }, { partner: "00001 Client Marfă" });
  const scan = async (code) => {
    await screen.locator('[name="barcode"]').fill(code);
    await screen.locator('[name="barcode"]').press("Enter");
  };
  const scanned = screen.locator(".grid").nth(1).locator("tbody tr", { hasText: "Licență" });
  await scan(licence.split(" ")[0]);
  await scanned.locator("td", { hasText: "1.000" }).waitFor();
  await scan(licence.split(" ")[0]);
  await scanned.locator("td", { hasText: "2.000" }).waitFor();
  await asks(() => scan("5949999999999"));
  asked(/Nu există articol cu codul de bare 5949999999999/);
  const added = page.locator("dialog[open]");
  assert.equal(await added.locator('[name="barcode"]').inputValue(), "5949999999999");
  await added.getByRole("button", { name: "Renunț" }).click();
  await asks(() => click("Șterg"));
  asked(/Ștergeți documentul/);

  // The annex of a sale with the barcodes and the weights of its articles.
  await tab("Fișiere", "Articole");
  await row("Apă plată").click();
  await click("Modific");
  await fill({ weight: "0.5" });
  await click("Salvez");
  await said("Salvat");
  await tab("Operații", "Ieșiri");
  await screen.locator(".grid").first().locator("tbody tr", { hasText: "7.26" }).click();
  await settled();
  await click("Anexă coduri și greutăți");
  assert.match(await printed("Anexă cu coduri de bare și greutăți"), /Apă plată2BUC.*Total1/s);

  // The code column of the articles can be locked against a scanner.
  await tab("Fișiere", "Articole");
  await screen.locator('[name="lock_code"]').check();
  await row("Apă plată").click();
  await click("Modific");
  assert.equal(await screen.locator('.form [name="code"]').isEditable(), false);
  await click("Renunț");
  await screen.locator('[name="lock_code"]').uncheck();
  await row("Apă plată").click();
  await click("Etichete");
  await title("Etichete");

  // Without the stock module its screens, the packaging report among them, are not offered.
  const stockModule = async (disabled) => {
    await tab("Administrare", "Setări diverse");
    await screen.locator('[name="disable_stock"]').setChecked(disabled);
    await click("Salvez alte opțiuni");
    await said("Opțiunile au fost salvate");
    await page.locator("nav > details > summary", { hasText: "Situații" }).click();
    for (const name of ["Situație ambalaje SGR", "Situație stocuri", "Fișe articole"]) {
      assert.equal(await page.locator("nav button", { hasText: new RegExp(`^${name}$`) }).count(), disabled ? 0 : 1, name);
    }
    await page.keyboard.press("Escape");
  };
  await stockModule(true);
  await stockModule(false);

  { // review 35-objectUse
    // Who receives the objects is chosen in the new row, under its column.
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row("Exemplu SRL").click();
    await click("Lucrez cu societatea selectată");
    await title("Articole contabile");
    await other("Dare în folosință ob. inv.");
    await click("Dare în folosință");
    await title("Dare în folosință obiecte de inventar");
    await click("Adaug");
    const person = screen.locator('.form.inline > .cell [name="employee"]');
    await person.waitFor({ state: "attached" });
    await pick("employee", "000001 POPESCU ION");
    const cell = await screen.locator(".form.inline > .cell", { has: page.locator('[name="employee"]') }).boundingBox();
    const heading = await screen.locator("th", { hasText: "Salariat" }).boundingBox();
    assert.ok(Math.abs(cell.x - heading.x) < 4, "it stands under its column");
    await fill({ notes: "proba salariat" });
    await click("Salvez");
    await said(/a fost salvat/);
    await row("proba salariat").waitFor();
    assert.match(await cellOf("Salariat", "proba salariat"), /^POPESCU/);
    await row("proba salariat").click();
    await click("Șterg");
    asked(/Ștergeți documentul/);
    await row("proba salariat").waitFor({ state: "detached" });
  }

  { // review 37-priceChanges
    // With nothing in the list none of the four can be pressed, and the two for all stand apart.
    await page.evaluate(async () => (await import("/ui.js")).open("priceChanges"));
    await title("Schimbare preț de vânzare");
    for (const name of ["Validez", "Devalidez", "Validez toate", "Devalidez toate"]) {
      assert.equal(await screen.getByRole("button", { name, exact: true }).isDisabled(), true, name);
    }
    const [undo, all] = [await screen.getByRole("button", { name: "Devalidez", exact: true }).boundingBox(), await screen.getByRole("button", { name: "Validez toate", exact: true }).boundingBox()];
    assert.ok(all.x - undo.x - undo.width >= 20, "a gap before the two for all");
  }
}
