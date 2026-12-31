// What the third look at the windows asked of "Cheltuieli în avans" and of the windows after it.
// What is started is given up, so the books stay as they were.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, click, fill, settled }) => {
  const open = async (menu, item, heading = item) => {
    await go(menu, item);
    await title(heading);
  };
  const named = (name) => screen.locator(`[name="${name}"]`);

  // Deferrals: what is left is counted from the month of work, not from today.
  await open("Diverse", "Cheltuieli / venituri în avans");
  const work = await page.evaluate(async () => (await import("/ui.js")).app.closing.month);
  /** The last day of the month that is `count` months after the month of work. */
  const monthFromWork = (count) => new Date(Date.UTC(Number(work.slice(0, 4)), Number(work.slice(5, 7)) + count, 0)).toISOString().slice(0, 10);
  const proposed = async () => [await named("months_left").inputValue(), await named("value_left").inputValue()];
  const result = screen.locator("[data-left]");
  await click("Adaug");
  await settled();
  await fill({ start: monthFromWork(0), value: "1200" });
  assert.deepEqual(await proposed(), ["12", "1200.00"], "a schedule of the month of work is whole");
  assert.equal(await result.textContent(), "Rămân 12 din 12 luni, câte 100.00 lei pe lună.");
  await fill({ start: monthFromWork(3) });
  assert.deepEqual(await proposed(), ["12", "1200.00"], "so is one of a later month");
  await fill({ start: monthFromWork(-2) });
  assert.deepEqual(await proposed(), ["10", "1000.00"], "one that started before has its past months gone");
  await fill({ start: monthFromWork(-20) });
  assert.deepEqual(await proposed(), ["0", "0.00"]);
  assert.match(await result.textContent(), /nu mai are nimic de trecut/);
  // The months that are left are typed in their own cell, under their title.
  assert.equal(await screen.locator(".form.inline > .cell [name=months_left]").count(), 1);
  assert.match(await screen.locator("[data-rule]").textContent(), /pe cheltuieli\. Se propun/);
  await screen.locator('.form [name="kind"]').selectOption("income");
  assert.match(await screen.locator("[data-rule]").textContent(), /pe venituri\. Se propun/);
  await click("Renunț");

  // Access from outside: nothing ticked never means everything.
  const company = (await page.locator("#firm").innerText()).slice(0, 4);
  for (const [menu, add] of [["Acces API", "Adaug o cheie"], ["Asistenți AI", "Adaug un asistent"]]) {
    await open("Administrare", menu);
    // Without a key in the table there is nothing to work with; with one, the first is chosen.
    const empty = !await screen.locator(".grid th", { hasText: "Cheia" }).count();
    for (const name of ["Modific", "Șterg"]) assert.equal(await screen.getByRole("button", { name, exact: true }).first().isDisabled(), empty, name);
    await click(add);
    const ticked = await screen.locator("[data-company]:checked").evaluateAll((all) => all.map((box) => box.dataset.company));
    assert.deepEqual(ticked, [company], "the open company is ticked");
    assert.equal(await screen.getByRole("radio", { name: "Numai societățile bifate" }).isChecked(), true);
    await screen.locator(".form .note", { hasText: "numai citește" }).waitFor();
    assert.equal(await named("name").getAttribute("required"), "");
    assert.equal(await screen.locator("label:has([name=name])").first().evaluate((label) => getComputedStyle(label, "::after").content), '"*"');
    await fill({ name: "Numai de probă" });
    await screen.locator(`[data-company="${company}"]`).uncheck();
    await click("Salvez");
    await screen.getByRole("alert").filter({ hasText: "Bifați cel puțin o societate" }).waitFor();
    await screen.getByRole("radio", { name: "Toate societățile, și cele viitoare" }).check();
    assert.equal(await screen.locator(`[data-company="${company}"]`).isDisabled(), true);
    await click("Renunț");
  }
  // The warnings of the assistants take the width of the form, and the first one is read at the top.
  await click("Adaug un asistent");
  const form = await screen.locator("form.form").boundingBox();
  for (const words of ["Fără această bifă", "Documentele adăugate de asistent"]) {
    assert.ok((await screen.locator(".form .note", { hasText: words }).boundingBox()).width > form.width * 0.9, words);
  }
  await screen.locator("p.note", { hasText: "Un asistent ca Claude" }).filter({ hasText: "ajunge la firma care îl face" }).waitFor();
  await click("Renunț");
  await open("Administrare", "Acces API");
  for (const name of ["Modific adresa", "Mesaje trimise", "Șterg adresa"]) assert.equal(await screen.getByRole("button", { name, exact: true }).isDisabled(), true);

  // De aprobat: what a payment moves, from where and when is in sight, in the words of the screens.
  await open("Operații", "Articole contabile");
  const origin = new URL(page.url()).origin;
  const firm = (await page.locator("#firm").innerText()).split(" | ")[0];
  const made = await page.evaluate(async (code) => {
    const { api } = await import("/auth.js");
    const { app, book } = await import("/ui.js");
    const { secret } = await api("POST", "/api/automation/keys", { name: "Asistent de probă wd", kind: "assistant", user: app.user.id, companies: [code], rights: { add: true, validate: true, pay: true }, personal: false, per_minute: 120, until: null });
    return { secret, supplier: (await book("GET", "/suppliers"))[0].id };
  }, firm.slice(0, 4));
  const tool = async (name, args) => {
    const response = await fetch(`${origin}/mcp`, { method: "POST", headers: { Authorization: `Bearer ${made.secret}`, "Content-Type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }) });
    return JSON.parse((await response.json()).result.content.at(-1).text);
  };
  const code = firm.slice(0, 4);
  const day = `${work}-03`;
  const shownDay = day.split("-").reverse().join(".");
  const draft = (await tool("add_document", { company: code, direction: "in", partner: made.supplier, number: "DEA 1", date: day, lines: [{ name: "Curent electric", account: "6051", quantity: 1, price: "1500", rate: "21" }] })).draft.document.id;
  await tool("ask_validation", { company: code, ids: [draft], reason: "Factura de curent" });
  await tool("call_function", { company: code, function: "post_documents_id_payment", path: { id: draft }, body: { account: "5121", date: day, number: "OP 7", amount: "1234.50" }, reason: "Plată cerută de furnizor" });
  await open("Administrare", "De aprobat");
  const payment = screen.locator(".asked", { hasText: "Plată cerută de furnizor" });
  await payment.waitFor();
  const facts = async (card) => card.locator("dl.facts > *").allTextContents();
  assert.deepEqual((await facts(payment)).map((t) => t.replaceAll("\u00a0", " ")), ["Suma de plătit", "1 234.50", "Din contul", "5121", "Data plății", shownDay, "Număr document", "OP 7"]);
  assert.equal(await payment.locator("details").getAttribute("open"), null);
  assert.ok((await payment.locator("header").textContent()).includes(`societatea ${firm}`), "the company has its name");
  const validation = screen.locator(".asked", { hasText: "Factura de curent" });
  assert.equal(await validation.locator("dl.facts").count(), 0, "the documents are named, nothing else is sent");
  assert.equal(await validation.locator("details").getAttribute("open"), null);
  await validation.getByRole("button", { name: "Refuz" }).click();
  await validation.waitFor({ state: "detached" });
  await payment.getByRole("button", { name: "Refuz" }).click();
  await screen.locator("p.empty", { hasText: "Nu așteaptă nimic" }).waitFor();
  await page.evaluate(async (id) => {
    const { api } = await import("/auth.js");
    const { book } = await import("/ui.js");
    await book("DELETE", `/documents/${id}`);
    const { keys } = await api("GET", "/api/automation/keys");
    await api("DELETE", `/api/automation/keys/${keys.find((k) => k.name === "Asistent de probă wd").id}`);
  }, draft);
  // e-Transport: what the file needs has a star, and the plain forms have their examples.
  await open("Diverse", "e-Transport");
  await click("Adaug");
  await settled();
  for (const name of ["operation", "partner_country", "vehicle", "date", "document_type", "start_county", "end_street"]) {
    assert.equal(await screen.locator(`label:has(> [name="${name}"]) .bad`).count(), 1, `${name} has a star`);
  }
  assert.equal(await screen.locator('label:has(> [name="trailer_1"]) .bad').count(), 0);
  assert.equal(await named("vehicle").getAttribute("placeholder"), "ex. CJ01ABC");
  await click("Renunț");

  // Purchases in a currency: the rate of the reception is typed in its cell, and an empty rate
  // names the source that it takes.
  await open("Operații", "Intrări - valută");
  await click("Adaug");
  await settled();
  assert.equal(await screen.locator(".form.inline > .cell [name=reception_rate]").count(), 1);
  assert.equal(await named("reception_rate").getAttribute("placeholder"), "BNR");
  await screen.locator(".form .dated", { hasText: "numai dacă diferă de data înregistrării" }).waitFor();
  await click("Renunț");

  // The four accounts of an import stand on one line, and the lines of a document are named.
  await click("Adaug");
  await settled();
  const tops = [];
  for (const name of ["duty_account", "commission_account", "excise_account", "vat_account"]) tops.push((await named(name).boundingBox()).y);
  assert.equal(new Set(tops).size, 1, "the accounts share a line");
  assert.ok((await named("document_date").boundingBox()).y < tops[0], "the date of the paper stands before them");
  await click("Renunț");
  await screen.getByRole("heading", { name: "Liniile documentului" }).waitFor();

  // Other contracts: the buttons of the register say that they work on its rows.
  await open("Operații", "Zilieri, drepturi de autor, arendă", "Zilieri, drepturi de autor, arendă, sportivi");
  for (const name of ["Adaug linie", "Modific linia", "Șterg linia"]) await screen.getByRole("button", { name, exact: true }).waitFor();

  // Registers in a currency: the account and its four titles say the currency, and another one is warned of.
  // A sum in the currency of the account names it; it is taken out again at the end.
  const sum = (amount) => page.evaluate(async (amount) => (await import("/ui.js")).book("PUT", "/fx/opening", { account: "5124", currency: "EUR", amount }), amount);
  const had = await page.evaluate(async () => (await (await import("/ui.js")).book("GET", "/fx/opening")).some((r) => r.account === "5124"));
  if (!had) await sum("1");
  await open("Operații", "Jurnal de bancă - valută");
  for (const words of ["Sold inițial zi (EUR)", "Încasări (EUR)", "Plăți (EUR)", "Sold final zi (EUR)"]) await screen.locator("th", { hasText: words }).waitFor();
  await screen.locator(".account strong", { hasText: "(EUR)" }).waitFor();
  await click("Adaug linie");
  await settled();
  await fill({ currency: "USD" });
  await screen.getByRole("status").filter({ hasText: "ține EUR. O sumă în USD" }).waitFor();
  await click("Renunț");
  if (!had) await sum("0");

  // Intrastat: with the threshold of the year the window says whether the declaration is owed.
  await open("Diverse", "Declarația Intrastat");
  await click("Configurare");
  await fill({ threshold_arrivals: "1000000", threshold_dispatches: "100" });
  await click("Salvez configurarea");
  await settled();
  await click("Declarație de introducere");
  await screen.locator("p", { hasText: "Sub pragul de 1000000 lei: declarația nu este obligatorie." }).waitFor();
  await click("Configurare");
  await fill({ threshold_arrivals: "1" });
  await click("Salvez configurarea");
  await settled();
  await click("Declarație de introducere");
  await screen.locator("p", { hasText: /Pragul de 1 lei a fost depășit în \d{4}: declarația este obligatorie/ }).waitFor();
  await click("Configurare");
  await fill({ threshold_arrivals: "", threshold_dispatches: "" });
  await click("Salvez configurarea");
  await settled();
  await click("Declarație de introducere");
  await screen.locator("p", { hasText: "Scrieți pragul anului în „Configurare”" }).waitFor();

  // Packaging: the last column stays in the window, and the movements have their title.
  await open("Situații", "Situație ambalaje SGR");
  await screen.locator("h2", { hasText: "Mișcările ambalaj" }).waitFor();
  assert.ok((await screen.getByRole("combobox", { name: "Material" }).boundingBox()).width >= 150, "Toate materialele is read whole");
  const last = screen.locator(".grid").first().locator("thead th").last();
  assert.ok((await last.boundingBox()).x + (await last.boundingBox()).width <= (await screen.locator(".grid").first().boundingBox()).x + (await screen.locator(".grid").first().boundingBox()).width + 1, "Sold final is whole");

  // e-Invoices: nothing is sent until a box is ticked.
  await open("Operații", "e-Facturi");
  await click("Generare și transmitere");
  await settled();
  assert.equal(await screen.getByRole("button", { name: "Generez și trimit facturile bifate" }).isDisabled(), true);

  // Cash register: the grey words of the two folders are read whole.
  await open("Administrare", "Setări comerciale");
  for (const name of ["command_folder", "answer_folder"]) {
    assert.ok((await named(name).boundingBox()).width >= 280, `${name} takes its hint`);
  }
};
