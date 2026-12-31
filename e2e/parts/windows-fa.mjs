// What a usability review asked of single windows. Nothing here is saved.
import assert from "node:assert/strict";

export default async ({ page, screen, settled }) => {
  const size = page.viewportSize();
  const closeAll = () => page.evaluate(async () => {
    document.querySelectorAll("dialog[open]").forEach((d) => { d.close(); d.remove(); });
    document.querySelectorAll(".form[data-dirty]").forEach((f) => delete f.dataset.dirty);
    (await import("/windows.js")).closeAll();
  });
  /** Opens a screen as a new window, also one that first asks what it shows. */
  const fresh = async (name) => {
    await closeAll();
    await page.evaluate((n) => { import("/ui.js").then((m) => m.open(n, { menu: true })); }, name);
    await settled();
    const asked = page.locator("dialog[open] button.main");
    if (await asked.count()) {
      await asked.first().click();
      await settled();
    }
    await screen.waitFor();
  };
  const press = async (name) => {
    await screen.getByRole("button", { name, exact: true }).first().click();
    await settled();
  };
  const faults = [];
  const check = async (what, work) => {
    try { await work(); } catch (error) { faults.push(`${what}: ${error.message.split("\n").slice(0, 3).join(" ")}`); }
  };

  // --- "Setări diverse" ---
  await check("settings: each save button names its group, which says when it was changed", async () => {
    await fresh("settings");
    assert.deepEqual(await screen.locator("h2").allTextContents(), ["Setări contabile", "Alte opțiuni"]);
    assert.equal(await screen.getByRole("button", { name: /^Salvez (setările contabile|alte opțiuni)$/ }).count(), 2);
    const mark = () => screen.locator("h2", { hasText: "Alte opțiuni" }).evaluate((n) => getComputedStyle(n, "::after").content);
    assert.doesNotMatch(await mark(), /nesalvate/);
    await screen.locator('[name="print_time"]').click();
    assert.match(await mark(), /nesalvate/);
    await screen.locator('[name="print_time"]').click();
  });
  const group = (title) => screen.locator("fieldset", { has: page.locator(`legend:text-is("${title}")`) });
  const namesIn = (title) => group(title).locator("[name]").evaluateAll((list) => list.map((n) => n.name));
  await check("settings: the fields of the branches stand together", async () => {
    assert.deepEqual(await namesIn("Filiale"), ["has_branches", "branch_index", "branch_suppliers", "branch_customers", "branch_warehouses", "branch_items"]);
  });
  await check("settings: what switches parts of the program off stands apart, at the end", async () => {
    assert.deepEqual(await namesIn("Module"), ["disable_stock", "disable_accounting"]);
    assert.equal(await screen.locator("fieldset legend").last().textContent(), "Module");
    assert.match(await group("Module").locator(".note").textContent(), /dispar din meniu/);
  });

  // --- "Preluare date contabile" ---
  await check("opening: a line says why the buttons are grey", async () => {
    await fresh("opening");
    await screen.locator("p.note", { hasText: "Soldurile inițiale sunt validate. Apăsați Devalidare" }).waitFor({ timeout: 2000 });
  });

  // --- "Articole contabile" ---
  const focused = () => page.evaluate(() => document.activeElement.name || document.activeElement.getAttribute("aria-label"));
  await check("entries: the fields of the currency stand in the row, in the order of the columns", async () => {
    await fresh("entries");
    await press("Adaug");
    for (const name of ["currency", "rate", "in_currency"]) assert.equal(await screen.locator(`.form .cell [name="${name}"]`).count(), 1, name);
    await screen.locator('.form [name="amount"]').focus();
    const order = [];
    for (let at = 0; at < 4; at += 1) {
      await page.keyboard.press("Tab");
      order.push(await focused());
    }
    assert.deepEqual(order, ["currency", "rate", "in_currency", "explanation"]);
    assert.equal(await screen.locator('.form select[name="kind"]').inputValue(), "Diverse", "a typed entry is a \"Diverse\" one, from a list");
  });

  // --- "Închidere lună" ---
  await check("closing: the two buttons that end the month say why they are off", async () => {
    await fresh("closing");
    const end = screen.locator(".steps .month-end");
    for (const [name, why] of [[/^Validare închidere lună$/, /Se activează după validarea pa[sș]/], [/^Devalidare închidere lună: /, /redeschide|Redeschide/]]) {
      const pair = end.locator("span", { has: page.getByRole("button", { name }) });
      if (await pair.getByRole("button").isDisabled()) assert.match(await pair.locator("small").textContent({ timeout: 2000 }), why);
      else assert.equal(await pair.count(), 1);
    }
    assert.match(await screen.locator("h1").textContent(), /^Închidere lună [a-z]+ \d{4}$/);
  });
  await check("closing: the steps are numbered and their state is marked at the normal size", async () => {
    await fresh("closing");
    const steps = screen.locator(".steps > div > span[data-step]");
    const numbers = await steps.evaluateAll((list) => list.map((n) => n.dataset.step));
    assert.ok(numbers.length >= 3, `${numbers.length} steps`);
    assert.deepEqual(numbers, numbers.map((_, at) => String(at + 1)));
    for (const state of await steps.evaluateAll((list) => list.map((n) => [n.dataset.state, getComputedStyle(n.querySelector("small")).fontSize, getComputedStyle(n).fontSize]))) {
      assert.match(state[0], /^(done|due|none)$/);
      assert.equal(state[1], state[2]);
    }
    for (const tab of await screen.locator(".bar.tabs > button:disabled").all()) assert.ok(await tab.getAttribute("title"), "a shut page says why");
  });

  // --- "Registru inventar" ---
  await check("inventory: the title says for which date the values stand", async () => {
    await fresh("inventory");
    assert.match(await screen.locator("h1").textContent(), /^Registru inventar la 31\.12\.\d{4}$/);
    const zero = screen.getByRole("button", { name: "Ascund soldurile zero" });
    const rows = () => screen.locator("tbody tr").count();
    const all = await rows();
    await zero.click({ timeout: 2000 });
    assert.equal(await zero.getAttribute("aria-pressed"), "true");
    assert.ok(await rows() <= all);
    await zero.click();
    assert.equal(await rows(), all);
  });

  // --- "Balanțe" ---
  const sideways = () => screen.locator(".grid").first().evaluate((n) => n.scrollWidth - n.clientWidth);
  await check("balance: all the amounts fit at 1366, and account and name stay when the table scrolls", async () => {
    await page.setViewportSize({ width: 1366, height: 768 });
    // The usual five pairs of amounts, whatever an earlier part asked for.
    await page.evaluate(() => localStorage.removeItem("libreconta.balance"));
    await fresh("balance");
    assert.ok(await sideways() <= 0, `${await sideways()} px out of sight`);
    await page.setViewportSize({ width: 800, height: 700 });
    await settled();
    assert.ok(await sideways() > 0, "narrow enough to scroll");
    const left = () => screen.locator("tbody tr").first().locator("td.pinned").evaluateAll((list) => list.map((n) => Math.round(n.getBoundingClientRect().left)));
    const before = await left();
    await screen.locator(".grid").first().evaluate((n) => { n.scrollLeft = 10000; });
    assert.equal(before.length, 2);
    assert.deepEqual(await left(), before);
    await page.emulateMedia({ media: "print" });
    const cut = await screen.locator("tbody td.named").evaluateAll((list) => list.filter((n) => n.scrollWidth > n.clientWidth).length);
    await page.emulateMedia({ media: null });
    assert.equal(cut, 0, "names cut on paper");
  });
  await page.setViewportSize(size);

  // --- "Fișe conturi" ---
  await check("sheet: the list of the counterpart account stands with the other lists", async () => {
    await fresh("sheet");
    assert.equal(await screen.locator('.card .queried [name="counterpart"]').count(), 1);
    assert.equal(await screen.locator(".card .chosen label").evaluate((n) => parseFloat(getComputedStyle(n).fontSize) > 0), true);
  });

  // --- "Gestiuni" ---
  await check("warehouses: the titles of the analytic accounts say what is typed", async () => {
    await fresh("warehouses");
    for (const account of ["371", "378", "4428", "607", "707"]) {
      assert.match((await screen.locator("th", { hasText: `Analitic ${account}` }).getAttribute("title")) ?? "", new RegExp(`Contul analitic ${account} folosit`));
    }
  });

  // --- "Articole" ---
  await check("items: the bar code is made beside its field, and Enter goes past the button", async () => {
    await fresh("items");
    await press("Adaug");
    const code = screen.locator('.form .cell [name="barcode"]');
    assert.equal(await screen.locator('.form .cell:has([name="barcode"]) button.make').count(), 1);
    await code.focus();
    await page.keyboard.press("Tab");
    assert.equal(await focused(), "Generează cod de bare");
    await code.focus();
    await page.keyboard.press("Enter");
    assert.equal(await focused(), "nc_code");
    await screen.locator('.form .cell button.make').click();
    await settled();
    assert.match(await code.inputValue(), /^\d{13}$/);
    assert.ok(await code.evaluate((n) => n.scrollWidth <= n.clientWidth), "the thirteen digits show");
    for (const name of ["nc_code", "cpv_code"]) assert.equal(await screen.locator(`.form .cell [name="${name}"]`).count(), 1, name);
  });
  await check("items: a price is written the same way in the list and in the row", async () => {
    await fresh("items");
    const at = (await screen.locator(".grid thead th").allTextContents()).indexOf("Preț vânzare");
    const listed = await screen.locator("tbody tr", { hasText: "Carte" }).first().locator("td").nth(at).textContent();
    assert.match(listed, /^\d+\.\d{2}$/);
  });

  // --- "Plan conturi" ---
  await check("accounts: a new analytic account is explained, and its type is said in words", async () => {
    await fresh("accounts");
    await press("Adaug");
    await screen.locator('.form [name="symbol"]').fill("4111.999");
    await screen.locator(".form p.note", { hasText: "Acum: analitic al contului 4111" }).waitFor({ timeout: 2000 });
    assert.deepEqual(await screen.locator('.form [name="function"] option').allTextContents(), ["A - Activ", "P - Pasiv", "B - Bifuncțional"]);
  });

  // --- "Jurnal operare" ---
  await check("log: details are said in words, and the pages stand over the filters", async () => {
    const at = "2026-03-01T10:00:00Z";
    const rows = [["setări ecran", "labels"], ["setări casă de marcat", "fiscalnet"], ["rate de facturat", "2026-03"]].map(([action, detail]) => ({ at, user: "ADMIN", action, detail }));
    const address = /\/api\/companies\/[^/]+\/log\?/;
    await page.route(address, (route) => route.fulfill({ json: rows }));
    try {
      // The page of the company, without the filters of an earlier look.
      await page.evaluate(async () => { delete (await import("/ui.js")).app.log; });
      await fresh("log");
      for (const words of ["Etichete", "FiscalNet", "martie 2026"]) await screen.locator(`tbody td:text-is("${words}")`).waitFor({ timeout: 2000 });
      const tabs = await screen.getByRole("button", { name: "Operații în societate" }).boundingBox();
      const filter = await screen.locator('[name="user"]').boundingBox();
      assert.ok(tabs.y + tabs.height <= filter.y, "the pages stand over the filters");
    } finally {
      await page.unroute(address);
    }
  });

  // --- "Registru jurnal", "Grupe" ---
  await check("journal and groups: the column of generated entries and the code of a group say what they hold", async () => {
    await fresh("journal");
    assert.match((await screen.locator('th:text-is("Automat")').getAttribute("title")) ?? "", /^Generat automat\. A: document, casă sau bancă; S: /);
    await fresh("groups");
    await press("Adaug");
    assert.equal(await screen.locator('.form [name="code"]').getAttribute("placeholder"), "ex. 01");
  });

  // --- "Registru de casă", "Jurnal de bancă" ---
  await check("registers: the titles of the two accounts say which one is typed over", async () => {
    for (const name of ["cash", "bank"]) {
      await fresh(name);
      for (const [title, start] of [["Cont debit", /^Încasare: aici rămâne \d+/], ["Cont credit", /^Încasare: scrieți aici contul creditor/]]) {
        assert.match((await screen.locator(".screen > div th, th", { hasText: title }).first().getAttribute("title")) ?? "", start, `${name} ${title}`);
      }
    }
  });
  await check("registers: a balance below zero stays red in the chosen row", async () => {
    await fresh("bank");
    const colours = await screen.locator(".grid tbody").first().evaluate((body) => [true, false].map((chosen) => {
      const row = body.insertRow();
      if (chosen) row.setAttribute("aria-selected", "true");
      const mark = row.insertCell().appendChild(Object.assign(document.createElement("span"), { className: "below", textContent: "-1.00" }));
      const colour = getComputedStyle(mark).color;
      row.remove();
      return colour;
    }));
    assert.equal(colours[0], colours[1]);
  });

  await page.setViewportSize(size);
  await closeAll();
  assert.deepEqual(faults, []);
};
