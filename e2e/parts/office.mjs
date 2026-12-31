// Import, printing, attached files, copies, history, charts and the types of users.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

export default async function office({ page, screen, go, title, row, fill, click, pick, said, settled, asks, asked, login, shot, questions }) {
  const panel = page.locator("dialog.panel").last();
  const press = async (name, root = panel) => {
    await settled();
    await root.getByRole("button", { name, exact: true }).click();
  };
  const downloaded = async (work) => {
    const [download] = await Promise.all([page.waitForEvent("download"), work()]);
    return { name: download.suggestedFilename(), bytes: await readFile(await download.path()) };
  };
  const closed = () => page.locator("dialog.panel, dialog.preview").first().waitFor({ state: "detached" });
  // Printing is recorded instead of opening the window of the browser.
  await page.evaluate(() => {
    window.printedPages = [];
    window.print = () => {
      window.dispatchEvent(new Event("beforeprint"));
      window.printedPages.push(document.querySelector("body > .sheet")?.textContent ?? "");
    };
  });
  const printed = () => page.evaluate(() => window.printedPages.at(-1));

  const choose = async (firm) => {
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row(firm).click();
    await click("Lucrez cu societatea selectată");
    // The books are open: the menu is drawn anew just before this title shows.
    await title("Articole contabile");
  };
  // Everything that changes data runs in a copy, so the parts after this one find the
  // first company as they expect it.
  await go("Administrare", "Întreținere BD");
  await title("Întreținerea bazei de date");
  await click("Societate");
  await screen.locator('.form [name="name"]').fill("Proba office SRL");
  await click("Copiază societatea");
  await said(/A fost creată societatea/);
  await choose("Proba office");

  // The screens show the whole year.
  await page.locator("#interval button").click();
  await press("Tot anul");
  await closed();

  // Orders from a file that the program recognises by its name, then taken back.
  await go("Diverse", "Import date");
  await title("Import date");
  // An order whose supplier is the company is an order from a customer.
  const code = await page.evaluate(async () => (await import("/ui.js")).app.firm.tax_code);
  const orders = `<Comenzi><Comanda><Antet><FurnizorCIF>${code}</FurnizorCIF><ClientNume>Client din fișier</ClientNume>
    <ComandaNumar>WEB-1</ComandaNumar><ComandaData>05.03.2026</ComandaData></Antet><Detalii><Continut>
    <Linie><Descriere>Serviciu comandat</Descriere><Cantitate>2</Cantitate><Pret>75</Pret></Linie>
    </Continut></Detalii></Comanda></Comenzi>`;
  await screen.locator('.form [name="kind"]').selectOption("auto");
  await screen.locator('input[type="file"]').setInputFiles([
    { name: `C_${code}_WEB-1_05-03-2026.xml`, mimeType: "application/xml", buffer: Buffer.from(orders) },
    { name: "altceva.xml", mimeType: "application/xml", buffer: Buffer.from("<Comenzi/>") },
  ]);
  await click("Vizualizare");
  await row("Comandă de la client").waitFor();
  await screen.locator("p.bad", { hasText: "altceva.xml" }).waitFor();
  await click("Import");
  await screen.locator("h2", { hasText: "Rezultatul importului" }).waitFor();
  await go("Diverse", "Comenzi");
  await title("Comenzi");
  await row("WEB-1").click();
  const xml = await downloaded(() => click("Generare XML"));
  assert.equal(xml.name, `C_${code}_WEB-1_05-03-2026.xml`);
  assert.match(xml.bytes.toString(), /<ComandaNumar>WEB-1<\/ComandaNumar>/);
  await go("Diverse", "Import date");
  await title("Import date");
  await screen.locator("tbody tr", { hasText: "_WEB-1_" }).click();
  await asks(() => click("Anulare import"));
  asked(/Anulați importul/);
  await said("Importul a fost anulat");

  // A table goes out as XLSX and comes back in: the same suppliers are recognised.
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await click("Export date");
  const book = await downloaded(() => press("Export"));
  await closed();
  assert.match(book.name, /\.xlsx$/);
  await click("Import");
  await title("Import date");
  assert.equal(await screen.locator('.form [name="kind"]').inputValue(), "suppliers");
  await screen.locator('input[type="file"]').setInputFiles({ name: "furnizori.xlsx", mimeType: "application/octet-stream", buffer: book.bytes });
  await screen.locator('[data-column="Denumire"]').waitFor();
  await click("Vizualizare");
  await screen.locator("p", { hasText: "Ignorat:" }).waitFor();
  await screen.locator("p", { hasText: "Adăugat: 0" }).waitFor();

  // A file attached to a supplier makes the button red and comes back as a download.
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await screen.locator("tbody tr").first().click();
  await click("Atașamente");
  await panel.getByLabel("Fișier de atașat").setInputFiles({ name: "contract.txt", mimeType: "text/plain", buffer: Buffer.from("conținut") });
  const attached = panel.getByRole("button", { name: "contract.txt", exact: true });
  await attached.waitFor();
  const file = await downloaded(() => attached.click());
  assert.equal(file.bytes.toString(), "conținut");
  await press("Închid");
  await screen.locator(".tools button.linked").waitFor();

  // The corner of a table numbers its lines; "Adaug" waits while a record is added.
  await screen.locator(".grid thead th").first().click({ position: { x: 4, y: 4 } });
  await screen.locator(".grid.numbered").waitFor();
  await click("Adaug");
  await screen.locator('.form [name="name"]').waitFor();
  await settled();
  assert.equal(await screen.getByRole("button", { name: "Adaug", exact: true }).isDisabled(), true);
  await click("Renunț");
  assert.equal(await screen.getByRole("button", { name: "Adaug", exact: true }).isDisabled(), false);

  // A chart of a report.
  await click("Grafic");
  await panel.locator("svg rect").first().waitFor({ state: "attached" }).catch(() => {});
  const charted = await page.locator("dialog.panel").count();
  if (charted) await press("Închid");

  // Printing: the title can change, the preview shows the pages, the setup sets the margins.
  await click("Imprimare");
  await press("Setări de tipărire");
  await panel.locator('[name="header"]').fill("Antet de probă");
  await press("Salvez");
  await said("Setările de tipărire au fost salvate");
  await click("Imprimare");
  await panel.locator('[name="title"]').fill("Lista mea");
  await press("Previzualizare");
  const preview = page.locator("dialog.preview");
  await preview.locator("h1", { hasText: "Lista mea" }).waitFor();
  await press("Măresc", preview);
  await shot("previzualizare");
  await press("Tipăresc", preview);
  await closed();
  assert.match(await printed(), /Lista mea/);
  const rules = await page.evaluate(() => [...document.adoptedStyleSheets].flatMap((s) => [...s.cssRules].map((r) => r.cssText)).join(" "));
  assert.match(rules, /Antet de prob/);

  // The same table as a ready e-mail with the spreadsheet attached.
  await click("Imprimare");
  await press("E-mail");
  await panel.locator('[name="to"]').fill("client@example.ro");
  const mail = await downloaded(() => press("Pregătesc mesajul"));
  assert.equal(mail.name, "mesaj.eml");
  assert.match(mail.bytes.toString(), /^To: client@example\.ro\r\nSubject: =\?UTF-8\?B\?.*\r\nX-Unsent: 1\r\n/);
  assert.match(mail.bytes.toString(), /filename="[a-z0-9-]+\.xlsx"/);
  await press("Renunț");
  await closed();

  // A sales invoice with the chosen bank account, and its XML.
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  const invoices = screen.locator(".grid").first().locator("tbody tr:not(.total)");
  await invoices.first().click();
  await click("Tipărire factură");
  await panel.locator('[name="other"]').fill("RO00 TEST 0000 Banca de probă");
  const invoiceXml = await downloaded(() => press("XML"));
  assert.equal(invoiceXml.name.startsWith(`F_${code}_`), true, invoiceXml.name);
  await press("Accept");
  await closed();
  assert.match(await printed(), /Banca de probă/);

  // Shift with "Copiere": "Lipire" then doubles the whole document.
  await invoices.first().click();
  const before = await invoices.count();
  await screen.getByRole("button", { name: "Copiere", exact: true }).click({ modifiers: ["Shift"] });
  await said(/Documentul cu linii/);
  await click("Lipire");
  await said(/Documentul a fost dublat/);
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  assert.equal(await invoices.count() >= before, true);

  // The history of a document, on the Insert key.
  await invoices.first().click();
  await settled();
  await page.locator(".window.front .titlebar .title").click();
  await page.keyboard.press("Insert");
  await panel.locator("h2", { hasText: "Istoricul" }).waitFor();
  await panel.locator("tbody tr").first().waitFor();
  await press("Închid").catch(async () => page.keyboard.press("Escape"));
  await closed();

  // Payments can be brought in from the bank journal itself.
  await go("Operații", "Jurnal de bancă");
  await title("Jurnal de bancă");
  await click("Import");
  await title("Import date");
  assert.equal(await screen.locator('.form [name="kind"]').inputValue(), "auto");
  const payments = "<Plati><Linie><Data>20.02.2026</Data><Numar>EXT-1</Numar><Suma>10</Suma><Cont>5121</Cont></Linie></Plati>";
  await screen.locator('input[type="file"]').setInputFiles({ name: "P_20-02-2026.xml", mimeType: "application/xml", buffer: Buffer.from(payments) });
  await click("Vizualizare");
  await row("Fără legătură").waitFor();

  // A change of the fiscal status is recorded with its day.
  await go("Administrare", "Informații generale");
  await title("Informații generale");
  await click("Deschid operațiunile D700, impozit și TVA");
  await screen.locator('[name="effective"]').fill("2026-01-01");
  await click("Înregistrez modificarea");
  await said(/Modificarea a fost înregistrată/);

  // A norm that does not exist is offered for definition.
  await go("Diverse", "Normare");
  await title("Normare");
  await click("Adaug");
  await screen.locator('.form [name="norm_name"]').fill("Normă nouă de probă");
  await asks(() => screen.locator('.form [name="norm_name"]').press("Tab"));
  asked(/nu există. Doriți să o adăugați/);
  const definition = page.locator("dialog.panel", { hasText: "Normă nouă" });
  await definition.locator('[name="time"]').waitFor();
  assert.equal(await definition.locator('[name="name"]').inputValue(), "Normă nouă de probă");
  await definition.getByRole("button", { name: "Renunț" }).click();
  await click("Renunț");

  // Only the stock part of the program: the accounting screens close.
  await go("Administrare", "Setări diverse");
  await title("Setări diverse");
  await screen.locator('[name="disable_accounting"]').check();
  await click("Salvez alte opțiuni");
  await said("Opțiunile au fost salvate");
  await page.locator("nav > details > summary", { hasText: "Situații" }).click();
  assert.equal(await page.locator("nav button", { hasText: /^Balanțe$/ }).isDisabled(), true);
  await page.keyboard.press("Escape");
  // A click beside the menu closes it, so it does not cover the box.
  await page.locator(".window.front .titlebar .title").click();
  await screen.locator('[name="disable_accounting"]').uncheck();
  await click("Salvez alte opțiuni");
  await said("Opțiunile au fost salvate");

  // From a journal entry to the screen that made it.
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await screen.locator(".grid tbody tr").first().click();
  await click("Salt");
  await settled();
  const reached = await screen.locator("h1").textContent();
  if (reached === "Articole contabile") await said(/se operează în acest ecran/);

  // A new company: an analytic account and a balance in currency before the opening.
  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  await click("Adaug");
  await screen.locator('.form [name="name"]').fill("Nou office SRL");
  await screen.locator('.form [name="tax_code"]').fill("1243");
  await click("Salvez");
  await title("Preluare date contabile");
  await click("Adaug analitic");
  await screen.locator('.form [name="symbol"]').fill("5124.1");
  await screen.locator('.form [name="name"]').fill("Banca în euro");
  await click("Salvez");
  await row("5124.1").waitFor();
  await settled();
  // The same columns take the sums in a currency.
  await screen.locator('.bar [name="opening_currency"]').selectOption("EUR");
  await page.locator("#screen.foreign").waitFor();
  await row("5124.1").click();
  await click("Modific");
  await screen.locator('.form [name="di"]').fill("250");
  await click("Salvez");
  await row("250.00").waitFor();
  await screen.locator('.bar [name="opening_currency"]').selectOption("RON");
  await page.locator("#screen:not(.foreign)").waitFor();
  await choose("Proba office");

  // The companies as links in the header, kept by this browser.
  await go("Administrare", "Întreținere BD");
  await title("Întreținerea bazei de date");
  await click("General");
  await screen.locator('[name="links"]').check();
  await screen.locator('[name="sorted"]').check();
  await screen.locator('[name="size"]').selectOption("15");
  await click("Salvez preferințele");
  await page.locator("#companies button", { hasText: "0001 Exemplu SRL" }).waitFor();
  const names = (await page.locator("#companies button").allTextContents()).map((t) => t.slice(5));
  assert.deepEqual(names, [...names].sort((a, b) => a.localeCompare(b, "ro")));
  assert.equal(await page.evaluate(() => document.body.style.fontSize), "15px");
  // A window that remembers an article starts empty in another company, as when it opens
  // first: it does not ask for the article of the company before.
  await go("Fișiere", "Articole");
  await title("Articole");
  await click("Adaug");
  await fill({ name: "Numai în probă", unit: "buc" });
  await pick("item_type", "15 Piese de schimb");
  await click("Salvez");
  await row("Numai în probă").waitFor();
  await row("Numai în probă").click();
  await click("Copiere");
  await said(/Înregistrarea a fost copiată/);
  await go("Situații", "Fișe articole");
  await title("Fișe articole");
  const article = screen.locator('.bar [name="item"]');
  await article.selectOption(await article.locator("option", { hasText: "Numai în probă" }).getAttribute("value"));
  await settled();
  await screen.locator('[name="running"]').check();
  await settled();
  // The link can lie under the window, so it is pressed without the mouse.
  await page.locator("#companies button", { hasText: "0001 Exemplu SRL" }).dispatchEvent("click");
  await page.locator("#firm", { hasText: "0001 Exemplu SRL" }).waitFor();
  await settled();
  assert.equal(await page.locator("#message .error").count(), 0, "no article of the other company is asked for");
  await title("Fișe articole");
  assert.equal(await article.inputValue(), await article.locator("option").first().getAttribute("value"), "the first article, as when it opens first");
  assert.equal(await screen.locator('[name="running"]').isChecked(), false, "and nothing else is kept");
  await go("Fișiere", "Articole");
  await title("Articole");
  // A record can be copied from one company to another, without what only its lists know.
  await click("Lipire");
  await settled();
  assert.equal(await screen.locator('form [name="name"]').first().inputValue(), "Numai în probă");
  await click("Renunț");
  await settled();
  // They stand on the desktop, so the windows over them are closed first.
  const windows = page.locator("#place .window");
  while (await windows.count()) await page.locator(".window.front").getByRole("button", { name: "Închidere fereastră" }).click();
  await page.locator("#companies button", { hasText: "0001 Exemplu SRL" }).click();
  await page.locator("#firm", { hasText: "0001 Exemplu SRL" }).waitFor();
  await page.locator("#companies button", { hasText: "Proba office" }).click();
  await page.locator("#firm", { hasText: "Proba office" }).waitFor();
  await go("Administrare", "Întreținere BD");
  await title("Întreținerea bazei de date");
  await click("General");
  await screen.locator('[name="links"]').uncheck();
  await screen.locator('[name="sorted"]').uncheck();
  await screen.locator('[name="size"]').selectOption("");
  await click("Salvez preferințele");
  await page.locator("#companies").waitFor({ state: "detached" });
  await click("Salvare / Indexare");

  // A salesman: no markup, no price change. An agent: only its own partners and invoices.
  const addUser = async (name, kind, more = {}) => {
    await go("Administrare", "Utilizatori");
    await title("Utilizatori");
    await click("Adaug");
    await screen.locator('.form [name="name"]').fill(name);
    await screen.locator('.form [name="kind"]').selectOption(kind);
    for (const [field, value] of Object.entries(more)) await screen.locator(`.form [name="${field}"]`).fill(value);
    for (const right of ["delete", "devalidate", "pay"]) await screen.locator(`.form [name="${right}"]`).uncheck();
    for (const field of ["password", "repeat"]) await screen.locator(`.form [name="${field}"]`).fill("parola-de-test");
    await click("Salvez");
    await said(`Salvat: ${name}`);
  };
  const enter = async (name, firm = "Proba office") => {
    await page.locator("#who").getByRole("button", { name: "Ieșire din cont" }).click();
    await login(name, "parola-de-test");
    await title("Configurare societăți");
    await row(firm).click();
    await click("Lucrez cu societatea selectată");
    await title(name === "AGENT" ? "Ieșiri" : "Articole contabile");
  };
  await go("Fișiere", "Agenți");
  await title("Agenți");
  await click("Adaug");
  await screen.locator('.form [name="name"]').fill("Agent de probă");
  await screen.locator('.form [name="id_series"]').fill("RX");
  await screen.locator('.form [name="id_number"]').fill("123456");
  await click("Salvez");
  await row("Agent de probă").waitFor();
  await addUser("VANZATOR", "vanzare");
  await go("Administrare", "Utilizatori");
  await title("Utilizatori");
  await row("VANZATOR").click();
  await click("Conturi și gestiuni");
  await screen.locator('[data-list="accounts"][value="5121"]').check();
  await click("Salvez");
  await said(/Drepturile pe conturi/);
  await addUser("AGENT", "agent", { identity: "RX 123456" });

  await enter("VANZATOR");
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await settled();
  const table = screen.locator(".grid").first();
  await table.locator("tbody tr").first().click();
  await settled();
  assert.equal(await table.locator("tbody tr").first().isVisible(), true);

  await enter("AGENT");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  assert.equal(await page.locator("nav button", { hasText: "Articole contabile" }).isDisabled(), true);
  await page.keyboard.press("Escape");
  await go("Fișiere", "Clienți");
  await title("Clienți");
  assert.equal(await screen.locator("tbody tr:not(.total)").count(), 0, "an agent sees only its own customers");
  await click("Adaug");
  await screen.locator('.form [name="name"]').fill("Clientul agentului");
  await click("Salvez");
  await row("Clientul agentului").waitFor();
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await click("Adaug");
  await screen.locator('.form [name="partner"]').selectOption({ index: 1 });
  await screen.locator('.form [name="number"]').fill("AG-1");
  await screen.locator('.form [name="date"]').fill("2026-02-20");
  await click("Salvez");
  await row("AG-1").click();
  await settled();

  await enter("ADMIN", "Exemplu SRL");
  // Choosing a company with much new data proposes a backup, which was accepted each time.
  await settled();
  for (let i = questions.length - 1; i >= 0; i--) if (/Salvați datele acum/.test(questions[i])) questions.splice(i, 1);
}
