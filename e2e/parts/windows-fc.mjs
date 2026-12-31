// What a usability review asked of single windows: what a field does is said beside it, what
// does not apply is grey, and the buttons say what they do.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, click, settled, shot }) => {
  const open = async (menu, item, heading = item) => {
    await go(menu, item);
    await title(heading);
  };
  // The windows keep their page and filters while the program runs: start each as it opens first.
  await page.evaluate(async () => {
    const { app } = await import("/ui.js");
    for (const key of ["holderTab", "dash", "orderStatus", "vehicleTab", "vehicleId", "instrumentAccount", "chequeFilter", "numberingKind"]) app[key] = undefined;
  });
  const field = (name) => screen.locator(`.form [name="${name}"]`).first();
  const field_ = (name) => screen.locator(`[name="${name}"]`).first();
  // Each window is checked by itself, so that one fault does not hide the next.
  const failed = [];
  const window_ = async (name, work) => {
    try {
      await work();
    } catch (error) {
      failed.push(`${name}: ${error.message.split("\n").slice(0, 6).join(" ")}`);
      await shot(`esec-${name}`);
      await page.evaluate(async () => {
        document.querySelectorAll("dialog[open]").forEach((d) => { d.close(); d.remove(); });
        document.querySelectorAll(".form[data-dirty]").forEach((f) => delete f.dataset.dirty);
        (await import("/windows.js")).closeAll();
      });
    }
  };

  // --- Shareholders: what kind of holder it is stands first ---
  await window_("shareholders", async () => {
    await open("Diverse", "Acționari", "Acționari");
    await click("Adaug");
    await screen.locator(".form.inline").waitFor();
    await settled();
    assert.equal(await screen.locator(".form.inline .lead [name=legal_person]").count(), 1, "before the row of fields");
    assert.equal(await page.evaluate(() => document.activeElement.name), "legal_person", "the cursor starts in what stands first");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    assert.equal(await page.evaluate(() => document.activeElement.name), "name", "the name comes after the code");
    const identity = ["first_name", "id_series", "id_issuer", "id_date"];
    const off = () => Promise.all(identity.map((name) => field(name).isDisabled()));
    assert.deepEqual(await off(), [false, false, false, false]);
    await field("legal_person").check();
    assert.deepEqual(await off(), [true, true, true, true], "a company has no first name and no identity card");
    await field("legal_person").uncheck();
    assert.deepEqual(await off(), [false, false, false, false]);
    await click("Renunț");
  });

  // --- Per diem: Tab stays in sight, and "Calculez" says what it is for ---
  await window_("perDiem", async () => {
    await open("Diverse", "Diurne");
    await click("Adaug");
    await screen.locator(".form.inline").waitFor();
    await settled();
    const order = [];
    for (let i = 0; i < 16 && order.at(-1) !== "Salvez"; i += 1) {
      order.push(await page.evaluate(() => {
        const at = document.activeElement;
        if (at.matches("button")) return at.textContent.trim();
        // The box that is typed in stands over the field that has the name.
        return at.matches("input.date") ? at.parentElement.querySelector("input.under").name : at.getAttribute("name") ?? at.dataset.for ?? at.getAttribute("aria-label");
      }));
      await page.keyboard.press("Tab");
    }
    assert.deepEqual(order, ["employee", "country", "currency", "departure", "arrival", "rate", "granted", "purpose", "destination", "account", "paid_on", "Calculez", "Salvez"]);
    await screen.locator(".form.inline .note", { hasText: "înainte de salvare" }).waitFor();
    await click("Renunț");
  });

  // --- Cheques: issued or received is said in words, under one name in both windows ---
  await window_("cheques", async () => {
    await open("Operații", "Cecuri, BO emise/primite", "Cecuri și bilete la ordin");
    const accounts = await screen.locator('.account-line [name="account"] option').allTextContents();
    assert.ok(accounts.some((t) => /^403 \S.* \(emise\)$/.test(t)) && accounts.some((t) => /^413 \S.* \(primite\)$/.test(t)), accounts.join("; "));
    await click("Adaug");
    await screen.locator(".form.inline").waitFor();
    const opens = screen.getByRole("button", { name: "Facturile de plătit" });
    assert.match(await opens.getAttribute("title"), /facturile neachitate ale furnizorului/);
    await click("Renunț");
    await open("Situații - Listări", "Situație cecuri / bilete la ordin", "Situație cecuri și bilete la ordin");
    assert.equal(await screen.locator('[name="settled"] option').first().textContent(), "Decontate și nedecontate");
    // The filters stand side by side, on one line of their own.
    const lines = await screen.locator(".lists > label").evaluateAll((all) => new Set(all.map((n) => Math.round(n.getBoundingClientRect().bottom / 8))).size);
    assert.equal(lines, 1, "the filters stand on one line");
  });

  // --- SAF-T: the tab without a button says when it saves ---
  await window_("saft", async () => {
    await open("Situații - Listări", "Declarația 406 \\(SAF-T\\)", "Declarația 406");
    await click("Informații generale");
    await screen.locator("p.kept", { hasText: "se salvează imediat ce le schimbați" }).waitFor();
  });

  // --- Work norms: an empty window gives the first step ---
  await window_("workNorms", async () => {
    // The books may have norms already: the server is made to answer that there is none.
    await page.route("**/norms", (route) => route.fulfill({ json: [] }));
    try {
      await open("Diverse", "Normare");
      await screen.locator("p.note", { hasText: "definiți-le întâi cu butonul „Lista norme”" }).waitFor();
      await click("Adaug");
      await screen.locator(".form.inline").waitFor();
      assert.equal(await field("norm_name").getAttribute("placeholder"), "alegeți sau scrieți numele");
      await click("Renunț");
    } finally {
      await page.unroute("**/norms");
    }
  });

  // --- Vehicles: the grey dates say where they come from, the lower views are tabs ---
  await window_("vehicles", async () => {
    await open("Diverse", "Mașini");
    assert.equal(await screen.locator('.bar.tabs button[aria-pressed="true"]').count(), 1);
    await click("Adaug");
    await screen.locator(".form.inline .extras .note", { hasText: "Termenele din tabel vin din documentele mașinii" }).waitFor();
    await click("Renunț");
  });

  // --- Memento: the buttons name the terms, the month is grey where it does not count ---
  await window_("reminders", async () => {
    await open("Ajutor", "Memento");
    for (const name of ["Adaug termen", "Modific termenul", "Șterg termenul"]) assert.equal(await screen.getByRole("button", { name, exact: true }).count(), 1, name);
    const month = screen.getByLabel("Termen în luna statements");
    assert.equal(await month.isDisabled(), false);
    assert.equal(await screen.getByLabel("Termen în luna d112").isDisabled(), true);
    assert.equal(await screen.locator("th", { hasText: "Termen în luna" }).getAttribute("title"), "Luna din an, numai la termenul anual");
    // An alert that no button works on does not show as chosen.
    const alerts = screen.locator(".grid").first();
    if (await alerts.locator("tbody tr[aria-selected]:not(.direct)").count()) {
      assert.equal(await alerts.locator("tbody tr[aria-selected] td").first().evaluate((n) => getComputedStyle(n).backgroundColor), "rgba(0, 0, 0, 0)");
    }
    await click("Adaug termen");
    await screen.locator(".form.inline").waitFor();
    assert.equal(await screen.locator('.form.inline > .cell [name="warn_days"]').count(), 1, "the days stand under their column");
    assert.equal(await screen.getByRole("button", { name: "Salvez", exact: true }).count(), 1);
    await click("Renunț");
  });

  // --- Number ranges: the tick has a name, the way of numbering is chosen already ---
  await window_("numbering", async () => {
    // The main path leaves the window on the kind it made a range of: a new range starts on that one.
    await page.evaluate(async () => { delete (await import("/ui.js")).app.numberingKind; });
    await open("Administrare", "Numere și serii");
    assert.equal(await screen.locator("th", { hasText: "În decizie" }).getAttribute("title"), "Bifa pune plajele documentului în decizia de numerotare");
    await click("Adaug");
    await screen.locator(".form.inline").waitFor();
    assert.equal(await field("mode").inputValue(), "Cel mai mare număr + 1");
    await field("kind").selectOption("sale");
    assert.equal(await field("mode").inputValue(), "Ultimul număr introdus + 1", "the usual way of a sale");
    await field("mode").selectOption("Cel mai mare număr + 1");
    await field("kind").selectOption("receipt");
    assert.equal(await field("mode").inputValue(), "Cel mai mare număr + 1", "what was chosen by hand stays");
    await click("Renunț");
  });

  // --- Import: the kinds of files are said, and nothing works on an empty table ---
  await window_("importData", async () => {
    await page.route("**/imports", (route) => route.fulfill({ json: [] }));
    try {
      await open("Diverse", "Import date");
      await screen.locator("p.accepted", { hasText: "XML, XLSX, XLS, DBF, CSV și TXT" }).waitFor();
      assert.match(await screen.locator('.form [name="kind"]').getAttribute("title"), /FUR \(furnizori\)/);
      assert.equal(await screen.getByRole("button", { name: "Folder...", exact: true }).count(), 1);
      const work = ["Vizualizare", "Import", "Validare import", "Anulare import"].map((name) => screen.locator(".foot").getByRole("button", { name, exact: true }));
      for (const node of work) assert.equal(await node.isDisabled(), true, "nothing to work on");
      assert.match(await screen.getByRole("button", { name: "Export XML..." }).getAttribute("title"), /în XML/);
      await screen.locator('input[type="file"]').setInputFiles({ name: "CLI.csv", mimeType: "text/csv", buffer: Buffer.from("denumire\nPartener Nou SRL\n") });
      await screen.locator("tbody tr", { hasText: "CLI.csv" }).waitFor();
      for (const node of work) assert.equal(await node.isDisabled(), false);
    } finally {
      await page.unroute("**/imports");
    }
  });

  // --- Orders: the lists say what they narrow ---
  await window_("orderStatus", async () => {
    await open("Diverse", "Situație comenzi");
    assert.deepEqual(await screen.locator('[name="direction"] option').allTextContents(), ["Comenzi de la clienți", "Comenzi la furnizori"]);
    assert.equal(await screen.locator('label:has([name="direction"]) > span').textContent(), "Comenzi");
    assert.equal(await screen.locator('label:has([name="issued"]) > span').textContent(), "Facturare");
    assert.equal(await screen.locator('[name="issued"] option').first().textContent(), "Facturate și nefacturate");
    for (const name of ["direction", "issued"]) assert.ok((await field_(name).boundingBox()).width >= 160, `${name} shows its value whole`);
  });

  // --- General information: short names under the group, one place for each setting ---
  await window_("companyInfo", async () => {
    await open("Administrare", "Informații generale");
    const fiscal = await screen.locator("fieldset", { hasText: "Domiciliu fiscal" }).locator("label").allTextContents();
    assert.ok(fiscal.includes("Nr.") && fiscal.includes("Telefon") && fiscal.every((t) => !/fiscal/i.test(t)), fiscal.join("; "));
    assert.equal(await screen.locator('label:has([name="vat_mode"])', { hasText: "Perioada fiscală TVA" }).count(), 1);
    assert.equal(await screen.getByRole("button", { name: "Deschid operațiunile D700, impozit și TVA" }).count(), 1);
    await open("Administrare", "Setări diverse");
    assert.equal(await screen.locator('[name="vat"], [name="stock_method"]').count(), 0, "not changed here");
    for (const key of ["vat", "stock_method"]) {
      const shown = screen.locator(`output[data-setting="${key}"]`);
      assert.match(await shown.textContent(), /^\S/);
      assert.equal(await screen.locator(`label:has(output[data-setting="${key}"]) .note`).textContent(), "se schimbă în „Informații generale”");
    }
    // Saving the other settings keeps those two.
    const kept = () => page.evaluate(async () => { const { app } = await import("/ui.js"); return [app.settings.vat, app.settings.stock_method]; });
    const before = await kept();
    await click("Salvez setările contabile");
    await settled();
    assert.deepEqual(await kept(), before);
  });

  // --- Automatic accounts: the warning is seen, the taxes to pay have their group ---
  await window_("autoAccounts", async () => {
    await open("Administrare", "Conturi automate");
    await screen.locator("p.note strong.bad", { hasText: "Nu modificați conturile" }).waitFor();
    await screen.locator("p.note", { hasText: "programul nu le folosește singur" }).waitFor();
    assert.equal(await screen.locator("fieldset", { has: page.locator("legend", { hasText: "Impozite de plată" }) }).locator("input").count(), 2);
  });

  // --- Charts: a loss is red in the table too, and a year stands whole ---
  await window_("dashboards", async () => {
    await open("Diverse", "Situații manageriale");
    const table = screen.locator(".grid.whole");
    await table.waitFor();
    assert.equal(await table.locator("tbody tr").count(), 12);
    const size = page.viewportSize();
    for (const [width, height] of [[1366, 768], [1024, 700]]) {
      await page.setViewportSize({ width, height });
      await settled();
      assert.equal(await table.evaluate((n) => n.scrollHeight - n.clientHeight <= 1), true, `no month is hidden at ${width}`);
    }
    await page.setViewportSize(size);
    const losses = await table.locator("tbody td.num").evaluateAll((cells) => cells.filter((c) => c.textContent.startsWith("-")).map((c) => Boolean(c.querySelector(".negative"))));
    assert.ok(losses.length > 0 && losses.every(Boolean), `losses in red: ${losses}`);
  });

  assert.deepEqual(failed, []);
};
