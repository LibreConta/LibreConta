// What the third look of the usability review asked of single windows. Nothing here is saved.
import assert from "node:assert/strict";

export default async ({ page, screen, settled }) => {
  const size = page.viewportSize();
  const interval = await page.evaluate(async () => { const { app } = await import("/ui.js"); return { from: app.from, to: app.to }; });
  const setInterval_ = (span) => page.evaluate(async (s) => Object.assign((await import("/ui.js")).app, s), span);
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
    try { await work(); } catch (error) { faults.push(`${what}: ${error.message.split("\n").slice(0, 8).join(" ")}`); }
  };

  // --- The date of a new record ---
  const worked = await page.evaluate(async () => (await import("/ui.js")).app.closing.month);
  const [year, month] = worked.split("-").map(Number);
  const end = `${worked}-${new Date(year, month, 0).getDate()}`;
  await check("date: outside the interval of today, the end of the month of work, and another month says so", async () => {
    // An interval that has the month of work and not today.
    await setInterval_({ from: `${year}-01-01`, to: end });
    await fresh("entries");
    await press("Adaug");
    const date = screen.locator('.form [name="date"]');
    assert.equal(await date.inputValue(), end);
    const note = screen.locator(".form .other-month");
    assert.equal(await note.count(), 0, "no note in the month of work");
    await screen.locator(".form input.date").first().fill(`05.${String((month % 12) + 1).padStart(2, "0")}.${year}`);
    await screen.locator(".form input.date").first().press("Tab");
    await note.waitFor({ timeout: 2000 });
    assert.match(await note.textContent(), /^altă lună decât cea de lucru \([A-Z][a-zăîâșț]+ \d{4}\)$/);
    const [at, field] = [await note.boundingBox(), await screen.locator(".form input.date").first().boundingBox()];
    assert.ok(at.y > field.y && at.y - field.y < 60 && at.x < field.x + 60, "the note stands under the date");
    await screen.locator(".form input.date").first().fill(`05.${worked.slice(5)}.${year}`);
    await screen.locator(".form input.date").first().press("Tab");
    await note.waitFor({ state: "detached", timeout: 2000 });
  });
  await check("date: the date before the row of a register carries the note too", async () => {
    await setInterval_({ from: `${year}-01-01`, to: "9999-12-31" });
    await fresh("cash");
    await press("Adaug linie");
    const day = screen.locator(".form .lead input.date");
    await day.fill(`05.${String((month % 12) + 1).padStart(2, "0")}.${year}`);
    await day.press("Tab");
    await screen.locator(".form .lead .other-month").waitFor({ timeout: 2000 });
  });
  await check("date: prices, exchange rates, e-Facturi and Intrastat take it too", async () => {
    await setInterval_({ from: `${year}-01-01`, to: end });
    await page.evaluate(async () => { const { app } = await import("/ui.js"); delete app.efactura; delete app.intrastat; });
    for (const name of ["priceChanges", "rates"]) {
      await fresh(name);
      await press("Adaug");
      assert.equal(await screen.locator('.form [name="date"]').inputValue(), end, name);
    }
    await fresh("efactura");
    assert.equal(await screen.locator('[name="to"]').first().inputValue(), end, "e-Facturi");
    await fresh("intrastat");
    const before = new Date(Date.UTC(year, month - 2, 1)).toISOString().slice(0, 7);
    assert.equal(await screen.locator('[name="month"]').first().inputValue(), before, "Intrastat: the month before");
    await page.evaluate(async () => { const { app } = await import("/ui.js"); delete app.efactura; delete app.intrastat; });
  });
  await check("date: the offer list, the orders of a shop, the courier and the paper of a vehicle take it too", async () => {
    await setInterval_({ from: `${year}-01-01`, to: end });
    const value = (name) => screen.locator(`[name="${name}"]`).last().inputValue();
    await fresh("items");
    await press("Liste de oferte");
    assert.equal(await value("date"), end, "offer list");
    await fresh("sales");
    await press("Import din magazine online");
    assert.deepEqual([await value("from"), await value("to")], [`${worked}-01`, end], "shop orders");
    await fresh("bank");
    await press("Import extras");
    assert.deepEqual([await value("from"), await value("to")], [`${worked}-01`, end], "DPD");
    await fresh("vehicles");
    await screen.locator("tbody tr").first().click();
    await settled();
    await screen.locator("button", { hasText: /^Adaug/ }).last().click();
    await settled();
    assert.deepEqual([await value("document_date"), await value("valid_from")], [end, end], "vehicle paper");
  });
  await check("date: the dashboard of an interval that has not begun takes its year", async () => {
    const next = new Date().getFullYear() + 1;
    await setInterval_({ from: `${next}-01-01`, to: `${next}-12-31` });
    await page.evaluate(async () => { delete (await import("/ui.js")).app.dash; });
    await fresh("dashboards");
    assert.equal(await page.evaluate(async () => (await import("/ui.js")).app.dash.from), `${next}-01-01`);
    await page.evaluate(async () => { delete (await import("/ui.js")).app.dash; });
  });
  await setInterval_(interval);

  // --- Examples in empty boxes ---
  /** How far the words of the example and of what is typed stand from the box, as a ratio. */
  const contrasts = (input) => input.evaluate((node) => {
    const light = (colour) => {
      const [r, g, b] = colour.match(/[\d.]+/g).map((v) => Number(v) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const root = getComputedStyle(document.documentElement);
    const probe = document.body.appendChild(document.createElement("span"));
    const of = (name) => { probe.style.color = root.getPropertyValue(name); return light(getComputedStyle(probe).color); };
    const [field, example, ink] = [of("--field"), of("--example"), of("--ink")];
    probe.remove();
    const ratio = (a, b) => (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    return { example: ratio(example, field), ink: ratio(ink, field), used: getComputedStyle(node, "::placeholder").color };
  });
  await check("examples: each begins with \"ex. \" and is clearly paler than typed text, in both themes", async () => {
    await fresh("warehouses");
    await press("Adaug");
    const box = screen.locator('.form [name="analytic_371"]');
    assert.equal(await box.getAttribute("placeholder"), "ex. 371.01");
    await fresh("suppliers");
    await press("Adaug");
    for (const [name, example] of [["tax_code", "ex. RO12345678"], ["county", "ex. CJ"]]) assert.equal(await screen.locator(`.form [name="${name}"]`).getAttribute("placeholder"), example);
    const theme = await page.evaluate(() => document.documentElement.dataset.theme ?? "");
    for (const wanted of ["light", "dark"]) {
      await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, wanted);
      const seen = await contrasts(screen.locator('.form [name="tax_code"]'));
      assert.ok(seen.example > 2.7 && seen.example < 3.6, `${wanted}: example ${seen.example.toFixed(2)}`);
      assert.ok(seen.ink > 7, `${wanted}: text ${seen.ink.toFixed(2)}`);
      const paler = await page.evaluate(() => { const p = document.body.appendChild(document.createElement("span")); p.style.color = "var(--example)"; const c = getComputedStyle(p).color; p.remove(); return c; });
      assert.equal(seen.used, paler, `${wanted}: the box uses that colour`);
    }
    await page.evaluate((t) => { if (t) document.documentElement.dataset.theme = t; else delete document.documentElement.dataset.theme; }, theme);
  });
  // The words of an example must be whole in their box.
  const cut = () => screen.locator(".form input[placeholder^='ex. ']").evaluateAll((list) => list.filter((n) => n.checkVisibility()).flatMap((n) => {
    const pen = document.createElement("canvas").getContext("2d");
    const style = getComputedStyle(n);
    pen.font = `${style.fontSize} ${style.fontFamily}`;
    // A box with a list keeps a place at its end for the arrow of it.
    const free = n.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) - (n.list ? 18 : 0);
    return pen.measureText(n.placeholder).width > free ? [`${n.name} ${free}`] : [];
  }));
  await check("examples: each is whole in its box", async () => {
    for (const name of ["suppliers", "customers", "firms", "warehouses"]) {
      await fresh(name);
      await press("Adaug");
      assert.deepEqual(await cut(), [], name);
    }
  });

  // --- "Plan conturi": the start of an analytic account ---
  await check("accounts: the cursor stands after the dot of the proposed start", async () => {
    await fresh("accounts");
    await screen.locator("tbody tr", { has: page.locator('td:text-is("101")') }).click();
    await press("Adaug");
    await page.keyboard.type("07");
    assert.equal(await screen.locator('.form [name="symbol"]').inputValue(), "101.07");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    await screen.locator('.form [name="symbol"]').fill("101.");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.type("9");
    assert.equal(await screen.locator('.form [name="symbol"]').inputValue(), "101.9", "also when Tab comes back to it");
  });

  // --- Lists typed in a row, read aloud ---
  await check("row lists: the box is named by the words of its field", async () => {
    await fresh("entries");
    await press("Adaug");
    const box = screen.locator('.form .combo[data-for="kind"]');
    assert.equal(await box.getAttribute("aria-label"), "Tip");
  });

  // --- "Fișe conturi" ---
  await check("sheet: what is asked has no border of a request that waits", async () => {
    await fresh("sheet");
    assert.equal(await screen.locator(".card > .queried").evaluate((n) => getComputedStyle(n).borderLeftWidth), "0px");
  });

  // --- "Setări diverse" ---
  await check("settings: the boxes of the first row are level, and what switches parts off says so first", async () => {
    await page.setViewportSize({ width: 1366, height: 768 });
    await fresh("settings");
    const boxes = await screen.locator(".form").first().locator(':is([name="result_closing"], [name="result_account"], [name="treasury"], output[data-setting="vat"])')
      .evaluateAll((list) => list.map((n) => n.getBoundingClientRect().bottom));
    assert.equal(boxes.length, 4);
    assert.ok(Math.max(...boxes) - Math.min(...boxes) < 4, `lower edges ${boxes.map(Math.round)}`);
    const module = screen.locator("fieldset", { has: page.locator('legend:text-is("Module")') });
    const [note, tick] = [await module.locator(".note").boundingBox(), await module.locator('[name="disable_stock"]').boundingBox()];
    assert.ok(note.y + note.height <= tick.y, "the note stands over the ticks");
    const production = await screen.locator("fieldset", { has: page.locator('legend:text-is("Producție")') }).boundingBox();
    assert.ok(Math.abs(production.y - (await module.boundingBox()).y) < 2, "Producție and Module side by side");
  });

  await check("accounts: the tick of a blocked account stays in sight while a new one is typed", async () => {
    await page.setViewportSize({ width: 1024, height: 700 });
    await fresh("accounts");
    await press("Adaug");
    const [tick, list] = [await screen.locator('.form [name="blocked"]').boundingBox(), await screen.locator(".grid").first().boundingBox()];
    assert.ok(tick.x + tick.width <= list.x + list.width, `the tick ends at ${tick.x + tick.width}, the list at ${list.x + list.width}`);
    assert.deepEqual(await screen.locator(".locate .finder > span").allTextContents(), ["Caut după cont", "Caut după denumire"]);
    assert.equal(await screen.locator(".locate .finder input[placeholder]").count(), 0);
  });

  // --- "Intrări" and "Ieșiri": the head of a new document ---
  await check("documents: the type names an invoice, the search of the partner is whole, the second date is explained", async () => {
    await page.setViewportSize({ width: 1024, height: 700 });
    for (const name of ["purchases", "sales"]) {
      await fresh(name);
      await press("Adaug");
      const type = screen.locator('.form .combo[data-for="type"]');
      if (name === "purchases") assert.equal(await type.inputValue(), "Factură");
      assert.ok((await type.boundingBox()).width >= 140, "the box of the type");
      assert.equal(await screen.locator('th:text-is("Tip")').first().getAttribute("title"), "gol = factură, A = aviz, B = bon de casă");
      assert.match(await type.evaluate((n) => getComputedStyle(n).backgroundImage), /linear-gradient/);
      const search = screen.locator(".form input.partner-find");
      assert.ok((await search.boundingBox()).width >= 188);
      assert.ok(await search.evaluate((n) => n.scrollWidth <= n.clientWidth), "its grey words are whole");
      // As in the reference program, the code of the partner comes right after the number.
      await screen.locator('.form [name="number"]').focus();
      await page.keyboard.press("Tab");
      assert.equal(await page.evaluate(() => document.activeElement.name), "code", name);
      // The type stands first in the row and is chosen seldom: Tab comes to it before "Salvez".
      const stops = [];
      for (let i = 0; i < 25 && stops.at(-1) !== "Salvez"; i += 1) {
        await page.keyboard.press("Tab");
        stops.push(await page.evaluate(() => document.activeElement.dataset.for ?? document.activeElement.textContent.trim()));
      }
      assert.ok(stops.indexOf("type") >= 0 && stops.indexOf("type") < stops.indexOf("Salvez"), `${name}: ${stops.join(", ")}`);
      assert.equal(await screen.locator(".form .dated .note").textContent(), "numai dacă diferă de data înregistrării");
      assert.match(await screen.locator('.form .dated input.date').getAttribute("title"), /^Data = data înregistrării/);
    }
  });

  // --- "Furnizori" and "Clienți": a row wider than the window ---
  await check("partners: code and name stay at the left while the row scrolls, and the country shows whole", async () => {
    await page.setViewportSize({ width: 1024, height: 700 });
    for (const name of ["suppliers", "customers"]) {
      await fresh(name);
      await press("Adaug");
      const at = (field) => screen.locator(`.form .cell [name="${field}"]`).boundingBox();
      const before = [await at("code"), await at("name")];
      assert.ok(await screen.locator('.form [name="country"]').evaluate((n) => n.scrollWidth <= n.clientWidth), "the country");
      await screen.locator('.form [name="email"]').focus();
      await settled();
      assert.ok(await screen.locator(".grid").first().evaluate((n) => n.scrollLeft) > 0, `${name}: the row scrolled`);
      const after = [await at("code"), await at("name")];
      assert.deepEqual(after.map((b) => Math.round(b.x)), before.map((b) => Math.round(b.x)), name);
      assert.ok((await at("email")).x >= after[1].x + after[1].width - 1, `${name}: the field with the cursor stands clear of them`);
      const titles = await screen.locator(".grid thead th.pinned").evaluateAll((list) => list.map((n) => Math.round(n.getBoundingClientRect().x)));
      assert.ok(Math.abs(titles[0] - after[0].x) < 8 && Math.abs(titles[1] - after[1].x) < 8, `${name}: under their titles`);
      const seen = await screen.locator(".grid thead th.pinned").evaluateAll((list) => list.map((n) => { const r = n.getBoundingClientRect(); return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === n; }));
      assert.deepEqual(seen, [true, true], `${name}: the two titles lie over the others`);
    }
  });

  // --- The registers while a line is typed ---
  await check("registers: what works with the day waits for the line, the star is at the word, the save buttons are bold", async () => {
    await page.setViewportSize({ width: 1366, height: 768 });
    await fresh("bank");
    const day = screen.locator(".strip .records button", { hasText: /^(Modific|Șterg)$/ });
    const printing = screen.locator(".foot .operations button");
    await press("Adaug linie");
    await settled();
    assert.deepEqual(await day.evaluateAll((list) => list.map((n) => n.disabled)), [true, true]);
    assert.ok((await printing.evaluateAll((list) => list.map((n) => n.disabled))).every(Boolean), "the print buttons wait");
    assert.equal(await screen.locator(".bar > button.standin").first().evaluate((n) => getComputedStyle(n).fontWeight), "600");
    const label = screen.locator(".form .lead label:has(> .date, > input)").first();
    const star = await label.evaluate((n) => [getComputedStyle(n, "::after").content, getComputedStyle(n, "::after").left]);
    assert.deepEqual(star, ['"*"', "-7px"], "the star stands before the word");
    await screen.locator(".bar > button.standin", { hasText: "Renunț" }).click();
    await settled();
    assert.deepEqual(await day.evaluateAll((list) => list.map((n) => n.disabled)), [false, false]);
  });
  await check("registers: a day that starts below zero shows it in red", async () => {
    await setInterval_({ from: `${year}-01-01`, to: `${year}-12-31` });
    await fresh("bank");
    const below = await screen.locator(".grid").first().evaluate((grid) => {
      const titles = [...grid.querySelectorAll("thead tr:last-child th")].map((th) => th.textContent);
      const at = titles.indexOf("Sold inițial zi");
      return [...grid.querySelectorAll("tbody tr")].map((tr) => tr.cells[at]).filter((td) => td?.textContent.startsWith("-")).map((td) => Boolean(td.querySelector(".below")));
    });
    assert.ok(below.length > 0 && below.every(Boolean), `${below}`);
  });
  await setInterval_(interval);

  // --- "Configurare societăți" while a company is added ---
  await check("firms: the alerts name no company, and the whole address is named so", async () => {
    await fresh("firms");
    const heading = screen.locator("h2", { hasText: "Alerte" }).first();
    const named = await heading.count();
    await press("Adaug");
    await settled();
    if (named) assert.equal(await heading.evaluate((n) => n.innerText), "Alerte");
    assert.equal(await screen.locator('.form label:has([name="address"])', { hasText: "Adresa întreagă" }).count(), 1);
  });

  // --- The row that is typed comes in sight on a whole line ---
  await check("rows: the list is scrolled by whole lines when a record is added", async () => {
    for (const [name, width, height] of [["entries", 1024, 700], ["firms", 1024, 700], ["firms", 1366, 768], ["accounts", 1024, 700], ["purchases", 1366, 768]]) {
      await page.setViewportSize({ width, height });
      await fresh(name);
      await press("Adaug");
      await settled();
      const cut = await screen.locator(".grid.typing").evaluate((grid) => {
        const under = grid.querySelector("thead").getBoundingClientRect().bottom;
        const row = [...grid.querySelectorAll("tbody tr:not(.rest)")].map((tr) => tr.getBoundingClientRect()).find((r) => r.bottom > under + 1);
        return row ? under - row.top : 0;
      });
      assert.ok(Math.abs(cut) < 2, `${name}: ${cut.toFixed(1)} px of the top line under the titles`);
    }
  });

  await page.setViewportSize(size);
  await closeAll();
  assert.deepEqual(faults, []);
};
