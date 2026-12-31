// The parity rows that were still open. Nothing reaches a service: what would is answered by
// the test in place of the server. What the part adds is deleted again.
import assert from "node:assert/strict";

export default async function last({ page, screen, go, title, row, fill, click, said, settled, shot, asks, asked }) {
  // Requests of the program's own, in order: `[method, path, body]`.
  const api = (...requests) => page.evaluate(async (list) => {
    const { book } = await import("/ui.js");
    const answers = [];
    for (const [method, path, body] of list) answers.push(await book(method, path, body));
    return answers;
  }, requests);
  const bar = (name) => screen.locator(`.bar [name="${name}"]`);
  const form = (name) => screen.locator(`.form [name="${name}"]`);
  const button = (name) => screen.getByRole("button", { name, exact: true });

  // The accounts of the taxes are chosen in "Conturi automate".
  await go("Administrare", "Conturi automate");
  await title("Conturi automate");
  assert.equal(await form("profit_tax_payable").inputValue(), "4411");
  assert.equal(await form("income_tax_payable").inputValue(), "4418");
  await click("Salvez");
  await said("Conturile automate au fost salvate");

  // The source of the rates stands also on the general page of the maintenance.
  await go("Administrare", "Cursuri valutare");
  await title("Cursuri valutare");
  await api(["POST", "/rates", { currency: "CHF", date: "2026-03-20", rate: "5.25" }]);
  await go("Administrare", "Întreținere BD");
  await click("General");
  await screen.locator('[name="automatic"]').check();
  await click("Salvez sursa și preluarea automată");
  await said("Sursa cursului a fost salvată");

  // A per diem takes the rate of the day; a missing one is asked for first.
  let fetched = 0;
  await page.route("**/rates/fetch", (route) => {
    fetched += 1;
    return route.fulfill({ json: 0 });
  });
  await go("Diverse", "Diurne");
  await title("Diurne");
  await click("Adaug");
  await form("currency").fill("CHF");
  await form("departure").fill("2026-03-23T08:00");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="rate"]').value.startsWith("5.25"));
  assert.equal(fetched, 0);
  await form("currency").fill("SEK");
  await form("currency").press("Tab");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="rate"]').value === "");
  assert.equal(fetched, 1);
  await click("Renunț");

  // So does the revaluation when the month has a currency without a rate.
  await page.route("**/fx/revaluation", (route) => route.fulfill({ json: { month: "2026-03", done: false, currencies: [["SEK", null]] } }));
  await go("Operații", "Închidere lună");
  await click("Calcul diferențe de curs");
  await title("Calcul diferențe de curs");
  assert.equal(fetched, 2);
  await page.unroute("**/fx/revaluation");
  await page.unroute("**/rates/fetch");

  // e-Facturi asks SPV for the answers when it is opened, not when it only draws again.
  let refreshed = 0;
  await page.route("**/spv/status", (route) => route.fulfill({ json: { enabled: true, connected: true, access_expires: 1800000000, refresh_expires: 1800000000 } }));
  await page.route("**/efactura/refresh", (route) => {
    refreshed += 1;
    return route.fulfill({ json: { answered: 0, messages: 0, received: 0, issued: 0, warnings: [] } });
  });
  await go("Operații", "e-Facturi");
  await title("e-Facturi");
  await click("Răspunsuri ANAF");
  await screen.locator("h2", { hasText: "Mesaje din SPV" }).waitFor();
  assert.equal(refreshed, 1);
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await go("Operații", "e-Facturi");
  await title("e-Facturi");
  assert.equal(refreshed, 2);
  await page.unroute("**/spv/status");
  await page.unroute("**/efactura/refresh");
  await api(["PUT", "/rates/source", { source: "bnr", automatic: false }], ["POST", "/rates/removal", { currency: "CHF", date: "2026-03-20" }]);

  // Every page of the month closing shows; 101 only in December.
  await go("Operații", "Închidere lună");
  await button("Declarația 101").waitFor();
  const december = (await screen.locator("h1").innerText()).includes("ecembrie");
  assert.equal(await button("Declarația 101").isDisabled(), !december);
  await click("Calcul diferențe de curs");
  await title("Calcul diferențe de curs");

  // A table of sales: the export of Shopify is known, other columns are matched by hand.
  await go("Diverse", "Import date");
  await title("Import date");
  await screen.locator('[name="kind"]').selectOption("invoices");
  const choose = (name, text) => screen.getByLabel("Fișier sursă").setInputFiles({ name, mimeType: "text/csv", buffer: Buffer.from(text) });
  await choose("comenzi.csv", "Name,Subtotal,Shipping,Taxes,Total,Created at,Lineitem quantity,Lineitem name,Lineitem price,Billing Name,Billing Country,Tax 1 Name\n"
    + "#77,100.00,0.00,21.00,121.00,2026-06-02 10:00:00 +0300,1,Cana,100.00,Ana Pop,RO,TVA 21%\n");
  await settled();
  await click("Vizualizare");
  await screen.locator("td", { hasText: "Partener nou: Ana Pop" }).waitFor();
  await choose("curse.csv", "Cursa,Ziua,Pasager,Pret,Ce\nR-1,02.06.2026,Dan Ion,60.50,Transport\n");
  for (const [column, field] of [["Cursa", "facturanumar"], ["Ziua", "facturadata"], ["Pasager", "clientnume"], ["Pret", "total"], ["Ce", "descriere"]]) {
    await screen.locator(`select[data-column="${column}"]`).selectOption(field);
  }
  await click("Vizualizare");
  await screen.locator("td", { hasText: "Partener nou: Dan Ion" }).waitFor();
  await shot("import-coloane");

  // The orders of the declarations print also as slips for payment in cash.
  await go("Diverse", "Declarația 205, 101, 710");
  await title("Declarații anuale și ordine de plată");
  await screen.getByRole("button", { name: "Ordine de plată", exact: true }).first().click();
  await settled();
  await screen.locator('[name="source"]').selectOption("112");
  await screen.locator('[name="month"]').fill("2026-02");
  await screen.getByRole("button", { name: "Ordine de plată", exact: true }).last().click();
  await screen.locator(".printout h2", { hasText: "Ordin de plată" }).first().waitFor();
  await click("Foi de vărsământ (numerar)");
  await screen.locator(".printout h2", { hasText: "Foaie de vărsământ" }).first().waitFor();
  await screen.locator(".printout td", { hasText: /lei$/ }).first().waitFor();

  // The addendum needs a line in the history, and a chosen line shows only its own message.
  await go("Operații", "REGES");
  await title("REGES");
  const lines = await screen.getByRole("checkbox", { name: /Selectez operația/ }).count();
  assert.equal(await button("Act adițional / decizie pe linie").isDisabled(), lines === 0);
  const [{ operations }] = await api(["GET", "/reges"]);
  const line = operations[0];
  const message = (operation, description) => ({ id: operation, operation, employee: line.employee, name: "", kind: "", received: "2026-03-01T10:00:00Z", receipt: "R", success: true, description, reference: "" });
  await page.route("**/reges/log", (route) => route.fulfill({ json: [message(line.id, "al liniei alese"), message(line.id + 1000, "al altei linii")] }));
  const [employees] = await api(["GET", "/employees"]);
  await row(employees.find((e) => e.id === line.employee).name).click();
  assert.equal(await button("Act adițional / decizie pe linie").isDisabled(), false);
  await screen.locator(".grid").nth(1).locator("tbody tr").first().click();
  await click("Mesajele salariatului");
  await screen.locator("td", { hasText: "al liniei alese" }).waitFor();
  assert.equal(await screen.locator("td", { hasText: "al altei linii" }).count(), 0);
  await page.unroute("**/reges/log");

  // The filters of "Toate facturile" that only some sales bring.
  const made = await page.evaluate(async () => {
    const { book } = await import("/ui.js");
    const client = await book("POST", "/customers", { name: "Kunde Test GmbH", country: "DE", tax_code: "DE136695976" });
    const documents = [];
    for (const [type, number, rate, extra] of [["U", "L-1", "21", {}], ["", "L-2", "0", { document_date: "2026-06-01" }]]) {
      const { id } = await book("POST", "/documents", { direction: "out", type, number, partner: client.id, date: "2026-06-10", ...extra });
      await book("POST", `/documents/${id}/lines`, { name: "Marfă", unit: "buc", rate, quantity: "1", price: "100", account: "707" });
      await book("POST", "/documents/validation", { ids: [id] });
      documents.push(id);
    }
    return { client: client.id, documents };
  });
  await go("Situații", "Jurnale de cumpărări / vânzări");
  await title("Jurnale de cumpărări / vânzări");
  await click("Jurnal de vânzări");
  await bar("to").fill("2026-06-30");
  await bar("from").fill("2026-06-01");
  await page.waitForFunction(() => [...document.querySelectorAll('#screen [name="regime"] option')].some((o) => o.value === "dated"));
  const offered = await screen.locator('[name="regime"] option').allTextContents();
  assert.ok(offered.includes("Facturi cu regim special (art. 311, 312)") && offered.includes("Facturi anterioare perioadei"), offered.join());

  // VIES is off until an Admin turns it on; the test answers for it.
  await click("D390");
  await bar("month").fill("2026-06");
  await screen.locator("td", { hasText: "Kunde Test GmbH" }).first().waitFor();
  assert.equal(await button("Verificare VIES toți").isDisabled(), true);
  await asks(() => click("Pornesc verificarea VIES"));
  asked(/Comisiei Europene/);
  await button("Opresc verificarea VIES").waitFor();
  await page.route("**/vies/check", (route) => route.fulfill({ json: { country: "DE", number: "136695976", valid: true, name: "KUNDE TEST", address: "", date: "2026-06-30", consultation: "WAPI-TEST" } }));
  await click("Verificare VIES toți");
  await screen.locator(".vies td", { hasText: "WAPI-TEST" }).waitFor();
  await shot("vies");
  await page.unroute("**/vies/check");
  await click("Opresc verificarea VIES");
  await button("Pornesc verificarea VIES").waitFor();

  // Declaration 394 checks its partners at ANAF, and "Actualizare date" drops what was picked.
  await click("D394");
  await bar("month").fill("2026-02");
  await settled();
  await page.route("**/partner-checks/suppliers", (route) => route.request().method() === "POST"
    ? route.fulfill({ json: { results: [{ id: 1, code: "00001", name: "Furnizor Test SRL", tax_code: "RO1234", outcome: "verified", message: "plătitor de TVA" }], next: null, left: 0 } })
    : route.continue());
  await click("Verificare furnizori");
  await screen.getByText("Verificați: 1, necunoscuți: 0, omiși: 0, erori: 0.").waitFor();
  await page.unroute("**/partner-checks/suppliers");
  // The partner in front has its documents beside the list, and can be checked alone.
  await screen.locator(".d394 .grid tbody tr", { hasText: "Client Test SRL" }).first().click();
  await screen.locator(".d394 h2", { hasText: "Documente: Client Test SRL" }).waitFor();
  const asked394 = [];
  await page.route("**/partner-verification/**", (route) => {
    asked394.push(new URL(route.request().url()).pathname.split("/").slice(-2)[0]);
    return route.fulfill({ json: { partner: null, register: null, checked: { id: 1, code: "00001", name: "Client Test SRL", tax_code: "RO1243", outcome: "verified", message: "plătitor de TVA" } } });
  });
  await click("Verific dacă terțul curent este înregistrat în scopuri de TVA");
  await screen.locator(".checked394 td", { hasText: "plătitor de TVA" }).waitFor();
  assert.deepEqual(asked394, ["customers"]);
  await settled();
  await click("Verific toți terții preluați cu privire la înregistrarea în scopuri de TVA");
  await screen.locator(".checked394 td", { hasText: "plătitor de TVA" }).nth(1).waitFor();
  assert.ok(asked394.includes("suppliers"), "every partner that is taken");
  await page.unroute("**/partner-verification/**");
  await settled();
  const taken = screen.locator('input[type="checkbox"][aria-label="Preluat Client Test SRL"]');
  await click("Debifez toți");
  await page.waitForFunction(() => document.querySelector('#screen [aria-label="Preluat Client Test SRL"]')?.checked === false);
  await asks(() => click("Actualizare date"));
  asked(/renunță la bifele/);
  await page.waitForFunction(() => document.querySelector('#screen [aria-label="Preluat Client Test SRL"]')?.checked === true);
  assert.equal(await taken.isChecked(), true);

  await api(...made.documents.flatMap((id) => [["POST", `/documents/${id}/devalidation`, { delete_payments: true }], ["DELETE", `/documents/${id}`]]),
    ["DELETE", `/customers/${made.client}`]);
}
