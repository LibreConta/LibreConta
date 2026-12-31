// Printed documents, statement import, quick search, line import, statements, orders and the
// cash register file. Leaves the books as it found them.
import assert from "node:assert/strict";

export default async function sales({ page, screen, go, title, row, fill, click, said, shot, settled, asks, asked }) {
  const sheet = page.locator("body > .sheet");
  const panel = page.locator("dialog.panel");
  /** The printed sheet, checked and put away. */
  const printed = async (...texts) => {
    for (const text of texts) await sheet.getByText(text).first().waitFor({ state: "attached" });
  };
  const range = async (from, to) => {
    await settled();
    await screen.locator('.bar [name="to"]').fill(to);
    await screen.locator('.bar [name="from"]').fill(from);
    await settled();
    await page.waitForTimeout(150);
    await settled();
  };
  const file = (label, name, content, mimeType = "text/plain") =>
    screen.getByLabel(label).setInputFiles({ name, mimeType, buffer: Buffer.from(content) });

  // The invoice of a sale.
  await page.keyboard.press("F4");
  await title("Ieșiri");
  await range("2026-02-01", "2026-02-28");
  await row("Client Test").click();
  await click("Tipărire factură");
  await panel.getByRole("button", { name: "Accept" }).click();
  await printed(/Factură nr\. 1/, "Furnizor", "Client", /Total de plată/);
  await shot("factura");
  await screen.locator("th", { hasText: "Data document" }).waitFor();
  await settled();

  // A partner is found by its fiscal code; an unknown one is added without leaving.
  await click("Adaug");
  const search = screen.getByLabel("Caută client");
  await search.fill("1243");
  await search.press("Enter");
  await screen.locator('.form [name="partner"] option:checked', { hasText: "Client Test SRL" }).waitFor({ state: "attached" });
  await search.fill("Client Nou de Probă");
  await asks(() => search.press("Enter"));
  asked(/nu este introdus/);
  await panel.getByRole("button", { name: "Salvez" }).click();
  await panel.waitFor({ state: "detached" });
  await screen.locator('.form [name="partner"] option:checked', { hasText: "Client Nou de Probă" }).waitFor({ state: "attached" });

  // Lines from a table file.
  await fill({ date: "2026-02-27" });
  await click("Salvez");
  await said("a fost salvat");
  await click("Import linii");
  await file("Fișier cu linii", "linii.csv", "Denumire;Cantitate;Pret unitar;Cont\nMARFĂ DIN FIȘIER;2;10,50;707\n");
  await screen.getByText(/Linii: 1, articole recunoscute: 0/).waitFor();
  await screen.locator("button.main", { hasText: "Import" }).click();
  await said("Linii importate: 1");
  await row("MARFĂ DIN FIȘIER").waitFor();
  await asks(() => click("Șterg"));
  asked(/Ștergeți documentul/);
  await settled();
  await page.keyboard.press("F12");
  await title("Clienți");
  await row("Client Nou de Probă").click();
  await asks(() => click("Șterg"));
  asked(/Client Nou de Probă/);
  await settled();

  // The cash register: a receipt, the register page and a cash count.
  await page.keyboard.press("F5");
  await title("Registru de casă");
  await range("2026-02-01", "2026-02-28");
  await screen.locator(".grid").first().locator("tbody tr").last().click();
  await click("Tipărire");
  await screen.locator(".form button.main").click();
  await printed(/Registrul de casă din/, "Sold ziua precedentă", "Casier");
  await click("Monetar");
  // The counts are proposed from the balance of the day.
  await panel.getByText(/Diferență: 0\.00 lei/).waitFor();
  for (const count of await panel.locator('input[type="number"]').all()) await count.fill("");
  await panel.getByLabel("Bucăți 100.00").fill("3");
  await panel.getByText(/Numerar numărat: 300\.00 lei/).waitFor();
  await panel.getByRole("button", { name: "Tipărire" }).click();
  await printed(/Monetar din/);

  // A bank statement is matched and recorded, then taken back.
  await page.keyboard.press("F6");
  await title("Jurnal de bancă");
  await range("2026-03-01", "2026-03-31");
  await click("Import extras");
  const statement = [":20:PROBA", ":25:RO49AAAA1B31007593840000", ":60F:C260301RON0,00",
    ":61:260325D7,50NCHGNONREF//BANCA-1", ":86:Comision administrare cont", ":62F:D260325RON7,50"].join("\r\n");
  await file("Extras de cont", "extras.sta", statement);
  await screen.locator('[aria-label="Cont BANCA-1"]').waitFor();
  assert.equal(await screen.locator('[aria-label="Cont BANCA-1"]').inputValue(), "627", "a bank fee is proposed on 627");
  await click("Înregistrez operațiunile bifate");
  await said("Linii înregistrate: 1");
  await screen.locator(".grid").first().locator("tbody tr", { hasText: "25.03.2026" }).click();
  await row("Comision administrare cont").click();
  await asks(() => click("Șterg linia"));
  asked(/Ștergeți linia BANCA-1/);
  await settled();

  // The statement of the customers, its reports and the confirmation of balance.
  await go("Situații", "Situație clienți");
  await title("Situație clienți");
  await range("2026-01-01", "2026-03-31");
  await click("Facturi + încasări");
  await printed("Facturi și încasările / plățile lor", /Client Test SRL/);
  // On paper only the report shows, not the window that made it.
  await page.emulateMedia({ media: "print" });
  await page.evaluate(() => document.body.classList.add("printing"));
  assert.equal(await page.locator("#place").isVisible(), false, "the screen does not print above the report");
  await page.evaluate(() => document.body.classList.remove("printing"));
  await page.emulateMedia({ media: null });
  await click("Încasări + facturi");
  await printed("Încasări / plăți și facturile stinse");

  // The partner page of the statement: a mail draft, the correction form and the jump.
  await go("Situații", "Situație clienți");
  await title("Situație clienți");
  const mail = async (email) => page.evaluate(async (value) => {
    const { send } = await import("/ui.js");
    const [firm] = await (await send("/api/companies")).json();
    const all = await (await send(`/api/companies/${firm.code}/customers`)).json();
    const client = all.find((c) => c.name === "Client Test SRL");
    const saved = await send(`/api/companies/${firm.code}/customers/${client.id}`, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ...client, email: value }) });
    // The body is read, so that the request ends.
    await saved.text();
  }, email);
  await mail("client@exemplu.ro");
  await screen.locator("tbody tr", { hasText: "Client Test SRL" }).first().click();
  await click("Facturi - Client Test SRL");
  await screen.locator("h2", { hasText: "Facturi" }).first().waitFor();
  const [drafts] = await Promise.all([page.waitForEvent("download"), click("E-mail (ciorne)")]);
  assert.equal(drafts.suggestedFilename(), "mesaje.zip");
  await mail("");
  await screen.locator(".grid").first().locator("tbody tr").first().click();
  await click("Corectare neachitat");
  await screen.getByText("Se folosește doar când legăturile sunt greșite").waitFor();
  await click("Renunț");
  await click("Salt la factură");
  await title("Ieșiri");

  // A storno is linked before validation, and an account in currency asks for its rate.
  await row("Client Test").click();
  await click("Stornez");
  await said("nevalidat");
  await range("2026-01-01", "2026-12-31");
  const storno = screen.locator(".grid").first().locator("tbody tr", { hasText: "-" }).last();
  await storno.click();
  await click("Reglare stornare");
  await screen.getByText("Sumele se sting la validare").waitFor();
  await click("Renunț");
  await asks(() => click("Șterg"));
  asked(/Ștergeți documentul/);
  await settled();
  const owed = screen.locator(".grid").first().locator("tbody tr", { hasText: /●[\s\S]*14\.52/ }).first();
  await owed.click();
  await click("Încasare");
  await screen.locator('.form [name="account"]').fill("5124");
  await screen.getByText("Suma stinsă (lei)").waitFor();
  await click("Renunț");

  // The screens in currency open their forms with the new fields.
  for (const [item, heading, partner] of [["Ieșiri - valută", "Ieșiri - valută", "Caută client"], ["Intrări - valută", "Intrări - valută", "Caută furnizor"]]) {
    await go("Operații", item);
    await title(heading);
    await click("Adaug");
    await screen.getByLabel(partner).waitFor();
    await click("Renunț");
  }

  // Purchases: every receiving note of the list; the partner form has its code lists.
  await page.keyboard.press("F3");
  await title("Intrări");
  await range("2026-02-01", "2026-02-28");
  await screen.locator(".grid").first().locator("tbody tr").first().click();
  await click("Tipărire NIR");
  await screen.locator('.form [name="what"]').selectOption("all");
  await screen.locator(".form button.main").click();
  await printed(/Notă de recepție/);
  await page.keyboard.press("F12");
  await title("Clienți");
  await click("Adaug");
  await screen.locator('#county-list option[value="CJ"]').waitFor({ state: "attached" });
  await click("Renunț");

  // Orders: the detailed status and the estimate.
  await go("Diverse", "Comenzi");
  await title("Comenzi");
  await range("2026-03-01", "2026-03-31");
  // The main path has invoiced the order, so it stands with the closed ones.
  await screen.locator('select[name="open"]').selectOption("false");
  await settled();
  await row("Client Test").click();
  await row("MONTAJ").waitFor();
  await click("Situație detaliată");
  await printed("Situația detaliată a comenzilor", /MONTAJ/);
  await click("Deviz");
  await printed(/Antecalculație \/ deviz/);
  const [order] = await Promise.all([page.waitForEvent("download"), click("Fișier XML")]);
  assert.match(order.suggestedFilename(), /^comanda-\d+\.xml$/);

  // The daily file of a cash register fills the Z report.
  await go("Diverse", "Raport fiscal Z");
  await title("Raport fiscal Z");
  const report = '<?xml version="1.0" encoding="UTF-8"?><msj xmlns="mfp:anaf:dgti:a4203:declaratie:v1" idM="800000000120260326200000">'
    + '<rB idR="8000000001202603262000000009" nrB="4" totB="121.00"><pl tipP="3" valPl="121.00" monPl="RON"/><coteZ cota="21" valOp="121.00" tva="21.00"/></rB></msj>';
  await file("Fișier de la casa de marcat", "raport.xml", report, "text/xml");
  await said(/Raport Z 9: 4 bonuri/);
  assert.equal(await screen.locator('.form [name="date"]').inputValue(), "2026-03-26");
  assert.equal(await screen.locator('[aria-label="Suma cu TVA"]').first().inputValue(), "121.00");
  await shot("raport-z-din-fisier");

  { // review 27-customerStatement
    // What a customer is invoiced is an issue, not a receipt of goods.
    await go("Situații", "Situație clienți");
    await title("Situație clienți");
    await click("Situație generală");
    await screen.locator("th", { hasText: "Total ieșiri" }).waitFor();
    assert.equal(await screen.locator("th", { hasText: "Total intrări" }).count(), 0);
    await go("Situații", "Situație furnizori");
    await title("Situație furnizori");
    await click("Situație generală");
    await screen.locator("th", { hasText: "Total intrări" }).waitFor();
  }
}
