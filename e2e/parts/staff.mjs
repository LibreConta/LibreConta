// Employees, payroll, its setup, REGES and fixed assets beyond the first pass of ui.mjs.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

export default async function staff({ page, screen, go, title, row, fill, click, said, cellOf, shot, settled, asks, asked }) {
  const downloaded = async (work) => {
    const [file] = await Promise.all([page.waitForEvent("download"), work()]);
    return { name: file.suggestedFilename(), bytes: await readFile(await file.path()) };
  };
  const last = (name) => screen.getByRole("button", { name, exact: true }).last();
  const closeMessage = () => page.evaluate(() => document.querySelector("#message").replaceChildren());
  const printed = (text) => screen.locator(".printout", { hasText: text }).first().waitFor();

  // Setup: a permanent bonus with its rule, a type of hours, the journal, the calendar.
  await go("Administrare", "Configurare salarii");
  await title("Configurare salarii");
  await click("Sporuri permanente");
  await last("Adaug").click();
  await fill({ name: "Spor vechime", percent: "5" });
  await screen.locator('.form [name="kind"]').selectOption({ label: "Spor de vechime in munca" });
  await click("Salvez");
  await row("Spor vechime").waitFor();
  assert.equal(await cellOf("Tip spor", "Spor vechime"), "Spor de vechime in munca");
  await click("Conturi");
  await row("Diferență CAS").waitFor();
  await click("Procente/sume");
  const kinds = (heading) => screen.locator("section.kinds", { has: page.locator("h2", { hasText: heading }) });
  const inKinds = (heading, name) => kinds(heading).getByRole("button", { name, exact: true }).click();
  const HOURS = "Ore suplimentare sau de noapte", RIGHTS = "Prime, depășiri de plan";
  await settled();
  await inKinds(HOURS, "Adaug");
  await fill({ name: "Sărbătoare", percent: "175" }, kinds(HOURS));
  await inKinds(HOURS, "Salvez");
  await row("Sărbătoare").waitFor();
  // A right that is locked is not offered on a payroll line; one with a percentage proposes it.
  await inKinds(RIGHTS, "Adaug");
  await fill({ name: "Primă de proiect", percent: "10" }, kinds(RIGHTS));
  await inKinds(RIGHTS, "Salvez");
  await row("Primă de proiect").waitFor();
  await settled();
  await row("Alte venituri").click();
  await inKinds(RIGHTS, "Modific");
  await kinds(RIGHTS).locator('[name="blocked"]').check();
  await inKinds(RIGHTS, "Salvez");
  await said("Salvat");
  await settled();
  assert.equal(await cellOf("Blocat", "Alte venituri", kinds(RIGHTS).locator(".grid")), "da");
  await screen.locator("summary", { hasText: "Deducerile personale" }).click();
  await screen.locator("th", { hasText: "4+ persoane" }).waitFor();
  await click("Sărbători/Concedii medicale");
  await screen.locator("table.calendar").waitFor();
  await settled();
  await screen.locator('[name="month"]').fill("2026-05");
  await screen.locator('[name="month"]').press("Tab");
  await asks(() => screen.getByRole("button", { name: "Ziua 04.05.2026", exact: true }).click());
  asked(/devine zi liberă/);
  await screen.getByRole("button", { name: "Ziua 04.05.2026, liberă", exact: true }).waitFor();
  await asks(() => screen.getByRole("button", { name: "Ziua 04.05.2026, liberă", exact: true }).click());
  asked(/devine zi lucrătoare/);
  await screen.getByRole("button", { name: "Ziua 04.05.2026", exact: true }).waitFor();
  await settled();
  await screen.locator('[name="percent"]').fill("80");
  await screen.locator('[name="since"]').fill("2027-01-01");
  await click("Salvez procentul");
  await said("Salvat");
  await shot("configurare-salarii");

  // An employee with a locality of the county and a bank account.
  await go("Fișiere", "Salariați");
  await title("Salariați");
  await click("Adaug");
  await fill({ name: "MARIN", first_name: "ELENA", hired: "2026-04-01", salary: "6000", contract_number: "S-1", county: "Cluj", email: "elena@example.ro", cnp: "2900101410011" });
  await screen.locator('.form [name="county"]').press("Tab");
  await page.waitForFunction(() => document.querySelectorAll("#locality-list option").length > 100);
  assert.equal(await screen.locator('.form [name="card_iban"]').isVisible(), false, "the account shows only for a bank");
  await screen.locator('.form [name="payment_method"]').selectOption("BCR");
  await screen.locator('.form [name="card_iban"]').fill("RO49AAAA1B31007593840000");
  await screen.locator('.form [name="contract"]').selectOption("day_labourer");
  assert.equal(await screen.locator('.form [name="leave_days"]').isVisible(), false, "a day labourer has no leave days");
  await screen.locator('.form [name="contract"]').selectOption("permanent");
  await screen.locator('.form [name="main_job"]').check();
  await click("Salvez");
  await said(/^Salvat: /);

  await row("MARIN").click();
  await click("Sporuri permanente");
  await click("Adaug sporul");
  await screen.locator('.form [name="bonus"]').selectOption({ label: "Spor vechime" });
  await click("Salvez");
  await said("Sporurile au fost salvate");
  // The window stays for the next bonus, as in the reference program.
  await row("Spor vechime").waitFor();
  await click("Închid");
  await row("MARIN").click();
  await click("Detalii");
  await screen.locator("h2", { hasText: "Detalii: MARIN" }).waitFor();
  await click("Salvez");
  await said("Detaliile au fost salvate");

  // The panel of the chosen employee does not hold `Adaug` back: it closes, and asks first when
  // something in it is not saved.
  const adaug = screen.locator('.records button[data-key="a"]');
  const aside = screen.locator("aside.details");
  const opened = screen.locator("h2", { hasText: "Detalii: MARIN" });
  const startsNew = async () => {
    await screen.locator('.form.inline [name="first_name"]').waitFor();
    assert.equal(await aside.isVisible(), false);
    assert.equal(await aside.locator(".form").count(), 0);
    await click("Renunț");
    await click("Detalii");
    await opened.waitFor();
  };
  await row("MARIN").click();
  await opened.waitFor();
  assert.equal(await adaug.isEnabled(), true, "Adaug does not wait for Detalii");
  await click("Adaug");
  await startsNew();
  // A percentage without a beneficiary is typed and keeps nothing when saved.
  await aside.locator('[name="r_percent"]').fill("1");
  await asks(() => click("Adaug"));
  asked(/păstrarea modificărilor/);
  await said("Detaliile au fost salvate");
  await startsNew();
  // A removed activity is not typed, and is still something to save.
  const inBooks = (method, path, body) => page.evaluate(async (request) => (await import("/ui.js")).book(...request), [method, path, body]);
  const activity = await inBooks("POST", "/groups/activities", { code: "8", name: "Birou" });
  await row("MARIN").click();
  await click("Adaug activitate");
  await aside.locator('[data-line="percent"]').fill("100");
  await aside.getByRole("button", { name: "Salvez", exact: true }).click();
  await said("Detaliile au fost salvate");
  await row("MARIN").click();
  await aside.getByRole("button", { name: "Elimin", exact: true }).click();
  await asks(() => click("Adaug"));
  asked(/păstrarea modificărilor/);
  await said("Detaliile au fost salvate");
  await startsNew();
  await inBooks("DELETE", `/groups/activities/${activity.id}`);
  await click("Listă");
  assert.equal(await adaug.isEnabled(), true, "nor for the panel that is hidden");
  await click("Detalii");
  await opened.waitFor();
  await row("MARIN").click();
  await click("Situație");
  await screen.locator("p", { hasText: "nu apare în niciun stat" }).waitFor();
  await click("Concedii");
  await title("Concedii");
  assert.match(await screen.locator('[name="employee"] option:checked').textContent(), / MARIN/);
  await click("Concedii de odihnă / Concedii fără plată / Suspendări");
  await last("Adaug").click();
  await settled();
  await screen.locator('.form [name="from"]').fill("2026-04-06");
  await screen.locator('.form [name="to"]').fill("2026-04-07");
  await last("Salvez").click();
  await row("Concediu de odihnă").waitFor();
  await settled();
  await row("Concediu de odihnă").click();
  await click("Cerere / decizie");
  await page.waitForFunction(() => document.querySelector("#screen textarea")?.value.includes("06.04.2026 - 07.04.2026, în număr de 2 zile"));
  await click("Programare concedii odihnă");
  await printed("Programare concedii de odihnă");

  // The payroll of April: tickets, further amounts, a yellow cell and a retention.
  await page.keyboard.press("F7");
  await title("State salarii");
  await click("Adaug");
  await fill({ month: "2026-04" });
  await click("Salvez");
  await said(/a fost adăugat/);
  const lines = () => screen.locator(".grid").last();
  const line = () => lines().locator("tbody tr", { hasText: "MARIN" });
  await line().waitFor();
  await line().click();
  await click("Tichete");
  await click("Adaug tichet");
  await screen.locator('.ticket [data-line="count"]').fill("10");
  await screen.locator('.ticket [data-line="unit"]').fill("40");
  await click("Salvez");
  await said("Tichetele au fost salvate");
  await line().waitFor();
  await line().click();
  await click("Detalii");
  await screen.locator('.form [name="severance"]').waitFor();
  await fill({ severance: "100", unpaid_hours: "1" });
  const cell = (label) => screen.locator(`.form [aria-label="${label}"]`);
  assert.equal(await cell("Brut Alte venituri").count(), 0, "a locked right is not offered");
  assert.equal(await cell("Procent Primă de proiect").inputValue(), "10");
  await cell("Brut Depășiri de plan").fill("130");
  await cell("Brut Depășiri de plan").press("Tab");
  await page.waitForFunction(() => /^2\.\d+$/.test(document.querySelector('[aria-label="Procent Depășiri de plan"]').value) && document.querySelector('[aria-label="Net Depășiri de plan"]').value);
  await cell("Brut Depășiri de plan").fill("");
  await cell("Brut Depășiri de plan").press("Tab");
  await page.waitForFunction(() => !document.querySelector('[aria-label="Net Depășiri de plan"]').value);
  await screen.locator('[aria-label="Ore Sărbătoare"]').fill("2");
  await closeMessage();
  // Severance without a last working day is asked about, once.
  await asks(() => click("Salvez"));
  asked(/salarii compensatorii/);
  await said("Linia a fost salvată");
  await line().waitFor();
  await settled();
  // The second yellow cell: the norm comes first.
  await line().locator(".yellow").nth(1).dblclick();
  await lines().getByRole("textbox", { name: "Salariu de încadrare MARIN" }).fill("6500");
  await lines().getByRole("textbox", { name: "Salariu de încadrare MARIN" }).press("Enter");
  await line().locator("td", { hasText: /^6\s500\.00$/ }).first().waitFor();
  await settled();
  assert.equal(await cellOf("Ore con.", "MARIN", lines()), "16");
  await line().click();
  await click("Rețineri");
  await screen.locator("h2", { hasText: "Rețineri: MARIN" }).waitFor();
  await last("Adaug").click();
  await fill({ name: "Cotizație sindicat", amount: "50", from: "2026-04-01" });
  await last("Salvez").click();
  await settled();
  await shot("stat-aprilie");

  // The printed documents, also by work point, and the statements.
  await click("Centralizator rețineri");
  await printed("Cotizație sindicat");
  await screen.locator('[name="by"]').selectOption("work_point");
  await screen.locator(".printout h2", { hasText: "Fără punct de lucru" }).waitFor();
  await click("Înapoi");
  await title("State salarii");
  await click("Situație sporuri");
  await printed("Spor vechime");
  await click("Înapoi");
  await title("State salarii");
  await click("Stat de plată");
  await screen.locator('[name="Administrator"]').fill("Pop Ana");
  await screen.locator('[name="Administrator"]').press("Tab");
  await printed("Administrator: Pop Ana");
  await screen.locator("summary", { hasText: "Tipărire selectivă" }).click();
  await screen.getByRole("checkbox", { name: /MARIN/ }).uncheck();
  assert.equal(await screen.locator(".printout td", { hasText: "MARIN" }).count(), 0, "the employee left out");
  await click("Înapoi");
  await title("State salarii");
  await click("Validez");
  await said("Statul a fost validat");
  await click("Fluturași");
  const mail = await downloaded(() => screen.getByRole("button", { name: /Trimite pe e-mail/ }).first().click());
  assert.match(mail.name, /\.eml$/);
  assert.match(mail.bytes.toString("utf8"), /^To: elena@example\.ro\r\n/);
  await click("Înapoi");
  await title("State salarii");
  assert.equal(await screen.getByRole("button", { name: "Card", exact: true }).isDisabled(), false, "a bank account is there");

  // The other section, the summary of one person, the medical leave windows and summaries.
  await click("Zilieri / Drepturi de autor / Arendă / Sportivi");
  await title("Zilieri, drepturi de autor, arendă, sportivi");
  await go("Fișiere", "Salariați");
  await title("Salariați");
  await row("MARIN").click();
  await click("Situație");
  await printed("situația salariatului");
  await click("Concedii");
  await title("Concedii");
  await last("Adaug").click();
  await settled();
  // The first day shows the six months before it, also those without a payroll.
  await screen.locator('.form [name="from"]').fill("2026-05-04");
  await screen.locator(".sick-base td", { hasText: /^11$/ }).waitFor();
  await last("Renunț").click();
  await screen.locator('[name="employee"]').selectOption({ label: "000001 POPESCU ION" });
  await row("999").click();
  await click("Calcul bază");
  await screen.locator(".printout p", { hasText: /^Indemnizația zilnică \(bază calcul\): [\d.]+\.\d{4}$/ }).waitFor();
  await click("Înapoi");
  await page.keyboard.press("F7");
  await title("State salarii");
  await row("Martie").click();
  await screen.locator("h2", { hasText: "Martie 2026" }).waitFor();
  await settled();
  // March has only leave paid by the employer, so there is nothing to claim from the fund.
  await click("Centralizator CM");
  await said("Luna nu are concedii suportate din CCI");
  await click("Centralizator integral");
  await printed("FNUASS");
  await click("Export date");
  const panel = page.locator("dialog.panel");
  const exported = await downloaded(() => panel.getByRole("button", { name: "Export", exact: true }).click());
  assert.match(exported.name, /\.xlsx$/);
  await click("Înapoi");
  await title("State salarii");

  // REGES: the history from the employees, the connection data and the contract's course.
  await go("Operații", "REGES");
  await title("REGES");
  await row("MARIN").click();
  await click("Preluare în istoric");
  await said(/Operații adăugate/);
  await title("REGES");
  await closeMessage();
  await click("Date de conectare");
  await screen.locator('.form [name="employer_id"]').waitFor();
  await fill({ employer_id: "A-1", user: "api", password: "secret-de-test" });
  await click("Salvez");
  await said("Datele de conectare au fost salvate");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="password"]')?.value === "");
  await click("Mesaje primite");
  await screen.locator("p", { hasText: "Nu există mesaje." }).waitFor();
  await click("Evoluție contract");
  await printed("evoluția contractului S-1");
  await click("Operație nouă");
  await settled();
  await screen.locator('.form [name="state"]').selectOption("Suspendat");
  assert.equal(await screen.locator('.form [name="operation"]').inputValue(), "SuspendareContract");
  await click("Renunț");
  await click("Mesajele salariatului");
  await screen.locator("p", { hasText: "Nu există mesaje." }).waitFor();
  await click("Toate câmpurile");
  const field = (name) => screen.locator(`.form [name="${name}"]`);
  await field("distribution").waitFor();
  assert.deepEqual([await field("permit_kind").isVisible(), await field("shift").isVisible()], [false, false]);
  await field("nationality").fill("Moldova");
  await field("distribution").selectOption("Schimburi");
  await field("permit_kind").selectOption("Exceptie");
  assert.deepEqual([await field("permit_exception").isVisible(), await field("shift").isVisible()], [true, true]);
  assert.match(await field("end_exception").innerText(), /Înlocuirea unui salariat/);
  await click("Renunț");
  // The sick leave typed in March is a suspension of the history when the screen opens.
  await row("POPESCU").click();
  await screen.locator("tbody tr", { hasText: "Suspendare contract" }).first().waitFor();
  await screen.getByRole("checkbox", { name: /Selectez operația/ }).first().check();
  await screen.locator("tr.ticked", { hasText: "POPESCU" }).waitFor();
  await screen.locator("tbody tr", { hasText: "Suspendare contract" }).first().click();
  await click("Act adițional / decizie pe linie");
  await page.waitForFunction(() => document.querySelector("#screen textarea")?.value.includes("se suspendă în perioada"));
  await shot("reges-istoric");

  // An intangible asset from a spreadsheet and by hand.
  await go("Operații", "Imobilizări");
  await title("Imobilizări");
  await click("Lista imobilizărilor");
  await click("Import");
  const sheet = await screen.evaluate(async () => {
    const { formats } = await import("/export.js");
    const blob = formats.xlsx[1]({ titles: ["denumire", "cod_clasa", "data", "valoare"], numeric: [false, false, false, true], rows: [["PLOTTER", "2.2.9.", "01.04.2026", "3000"]] });
    return Array.from(new Uint8Array(await blob.arrayBuffer()));
  });
  await screen.getByLabel("Fișierul de importat").setInputFiles({ name: "imobilizari.xlsx", mimeType: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", buffer: Buffer.from(sheet) });
  await click("Importă fișierul");
  await said("Adăugate: 1, existente: 0");
  await row("PLOTTER").click();
  await click("Modific");
  await screen.locator('.form [name="intangible"]').check();
  await click("Salvez");
  await said(/Salvat: \d+ PLOTTER/);
  await row("PLOTTER").waitFor();
  assert.equal(await cellOf("Necorp.", "PLOTTER"), "da");

  // The operations: their order, the title of the value and the purchase of a modernization.
  await row("PLOTTER").click();
  await click("Modernizări / Reevaluări / Suspendări / Casări / Vânzări / Plan amortizare");
  await click("Adaug operație");
  const kind = screen.locator('.form [name="kind"]');
  await kind.waitFor();
  assert.deepEqual(await kind.locator("option").allTextContents(), ["Modernizare", "Reevaluare brută", "Reevaluare netă", "Vânzare", "Casare", "Suspendare", "Reactivare"]);
  assert.ok((await screen.locator("#purchase-list option").count()) > 0, "the purchases are offered");
  await kind.selectOption("sale");
  await screen.locator("label", { hasText: "Valoare vânzare" }).waitFor();
  await kind.selectOption("revaluation_gross");
  await screen.locator("label", { hasText: "Valoare (justă)" }).waitFor();
  await kind.selectOption("modernization");
  await closeMessage();
  await fill({ date: "2026-05-10", document: "NU-EXISTA", amount: "100" });
  await click("Salvez");
  await said("Nu există o intrare cu acest număr");
  await click("Renunț");
  await click("Adaug operație");
  await kind.selectOption("scrapping");
  assert.equal(await screen.locator('.form [name="amount"]').isVisible(), false, "a scrapping takes no value");
  await click("Renunț");

  // The register is printed by account, with the total of all.
  await click("Registrul imobilizărilor");
  await screen.locator('[name="date"]').fill("2026-12-31");
  await screen.locator('[name="date"]').press("Tab");
  await row("PLOTTER").waitFor();
  await click("Registru...");
  await page.locator("body > .sheet", { hasText: "Total general" }).waitFor({ state: "attached" });

  { // review 46-employees
    // While an employee is typed, nothing under the list can be used, and the button of the branch
    // does not look like the one that saves the record.
    // The details panel of an earlier step would keep "Adaug" waiting: start without it.
    await page.evaluate(async () => { const { app } = await import("/ui.js"); app.employeeList = null; });
    await go("Fișiere", "Salariați");
    await title("Salariați");
    await row("POPESCU").first().click();
    await screen.locator(".under strong", { hasText: "POPESCU ION" }).waitFor();
    await screen.locator(".under .note", { hasText: "se salvează imediat" }).waitFor();
    const resting = () => page.evaluate(() => [...document.querySelectorAll("#screen > .apart")].map((part) => part.inert));
    assert.equal(await screen.getByRole("button", { name: "Salvez filiala", exact: true }).evaluate((n) => n.classList.contains("main")), false);
    assert.ok((await resting()).every((inert) => !inert));
    await click("Adaug");
    await screen.locator(".form.inline").waitFor();
    await page.waitForFunction(() => [...document.querySelectorAll("#screen > .apart")].every((part) => part.inert));
    assert.equal((await resting()).length, 4, "the lower area and the three parts of the branches");
    await click("Renunț");
    await page.waitForFunction(() => [...document.querySelectorAll("#screen > .apart")].every((part) => !part.inert));
  }

  { // review 47-payroll
    // The small form of a new payroll has the cursor and keeps it; the buttons of the lines stay in
    // their places, at rest. The yellow cells are explained, and a grey button says why it is grey.
    await go("Operații", "State salarii");
    await title("State salarii");
    await row("Martie").click();
    await screen.locator(".note", { hasText: "Galben: dublu clic" }).waitFor();
    assert.equal(await screen.getByRole("button", { name: "Card", exact: true }).getAttribute("title"), "Se poate după validarea statului");
    const tickets = screen.locator("button", { hasText: "Tichete" });
    const atRest = () => tickets.evaluate((n) => Boolean(n.closest("[inert]")));
    await click("Adaug");
    const cursor = () => page.evaluate(() => document.activeElement.closest("label")?.textContent.trim() || document.activeElement.textContent.trim());
    await page.waitForFunction(() => document.activeElement.closest("label")?.textContent.startsWith("Luna"));
    for (const stop of ["Data plății", "Salvez", "Renunț", "Luna"]) {
      await page.keyboard.press("Tab");
      assert.match(await cursor(), new RegExp(`^${stop}`));
    }
    await page.keyboard.press("Shift+Tab");
    assert.equal(await cursor(), "Renunț");
    assert.equal(await tickets.isVisible(), true, "the buttons of the lines keep their place");
    assert.equal(await atRest(), true);
    await click("Renunț");
    await page.waitForFunction(() => !document.querySelector("#screen [inert]"));
    assert.equal(await tickets.isVisible(), true);
  }

  { // review 48-payrollSetup
    // A wage without its month or sum is told beside the field, which gets the cursor.
    await go("Administrare", "Configurare salarii");
    await title("Configurare salarii");
    await page.evaluate(async () => { const { app, open } = await import("/ui.js"); app.setupTab = "values"; await open("payrollSetup"); });
    await screen.getByRole("button", { name: "Salvez procentele", exact: true }).waitFor();
    const invalid = () => page.evaluate(() => document.activeElement.getAttribute("aria-invalid") && document.activeElement.closest("label").textContent);
    for (const [adds, wage] of [["Adaug salariu minim", "salariul minim"], ["Adaug salariu mediu", "salariul mediu brut"]]) {
      const form = screen.locator("form", { has: page.getByRole("button", { name: adds, exact: true }) });
      await click(adds);
      await form.locator(".fault", { hasText: `Alegeți luna de la care se aplică ${wage}` }).waitFor();
      assert.match(await invalid(), /^De la luna/);
      await form.locator("input.date.month").fill("2027-01");
      await form.locator("input.date.month").press("Tab");
      await click(adds);
      await form.locator(".fault", { hasText: `Scrieți ${wage} în lei` }).waitFor();
      assert.match(await invalid(), /brut/);
    }
    const [adds, removes] = [await screen.getByRole("button", { name: "Adaug salariu minim" }).boundingBox(), await screen.getByRole("button", { name: "Șterg salariul minim selectat" }).boundingBox()];
    assert.ok(removes.x - adds.x - adds.width >= 30, "the two stand apart");
  }

  { // review 49-leaves
    // Who the certificate is for stands by the row, the lower area is titled, and the code and
    // the calculation say what they do.
    await page.evaluate(async () => (await import("/leaves.js")).openLeaves(null, "sick"));
    await title("Concedii");
    const person = screen.locator('[name="employee"]');
    await person.locator("option", { hasText: "000001 POPESCU ION" }).waitFor({ state: "attached" });
    await person.selectOption({ label: "000001 POPESCU ION" });
    await settled();
    await screen.locator(".sick-base strong", { hasText: "Baza de calcul din state: cele 6 luni" }).waitFor();
    await screen.locator(".sick-base strong", { hasText: "Pe certificatul ales" }).waitFor();
    assert.ok((await person.boundingBox()).width >= 220);
    assert.match(await screen.getByRole("button", { name: "Calcul bază...", exact: true }).getAttribute("title"), /Nu scrie în Zile bază/);
    await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
    await screen.locator(".form.inline .whose", { hasText: "Concediu nou pentru: 000001 POPESCU ION" }).waitFor();
    assert.match(await screen.locator('.form.inline [name="code"]').getAttribute("title"), /Se completează din Tip concediu/);
    await click("Renunț");
  }

  { // review 50-assets
    // The class of a new asset shows the form of its code, and says that a list opens.
    await page.evaluate(async () => { const { app, open } = await import("/ui.js"); app.assetTab = "list"; await open("assets"); });
    await title("Imobilizări");
    await click("Adaug");
    const box = screen.locator(".form.inline label", { has: page.locator('[name="class"]') }).locator("input.combo");
    await box.waitFor();
    assert.equal(await box.getAttribute("placeholder"), "ex. 2.2.9.");
    assert.match(await box.getAttribute("title"), /alegeți din listă/);
    await box.pressSequentially("2.2.9");
    await page.locator(".combo-list li", { hasText: "2.2.9." }).first().waitFor();
    await box.press("Enter");
    await page.waitForFunction(() => Number(document.querySelector('#screen .form.inline [name="months"]').value) > 0);
    await click("Renunț");
  }
}
