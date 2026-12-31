// What a usability review asked for: on a small screen every window stands whole, and a new record
// starts on a date of the interval of work.
import assert from "node:assert/strict";

export default async ({ page, screen, settled, shot }) => {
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
    await page.evaluate((n) => { import("/ui.js").then((m) => m.open(n)); }, name);
    await settled();
    const asked = page.locator("dialog[open] button.main");
    if (await asked.count() && !(await page.locator("#screen").count())) {
      await asked.first().click();
      await settled();
    }
    await page.locator("#screen").waitFor();
    // A panel of details that an earlier part left open goes back to the list.
    const list = screen.getByRole("button", { name: "Listă", exact: true });
    if (await list.count()) {
      await list.click();
      await settled();
    }
  };
  /** What of the window in front is outside the desktop, and its bottom buttons outside of it. */
  const outside = () => page.evaluate(() => {
    const place = document.getElementById("place").getBoundingClientRect();
    const node = document.querySelector(".window.front");
    const box = node.getBoundingClientRect();
    const faults = [];
    if (box.left < place.left - 1 || box.right > place.right + 1) faults.push(`sides ${box.left}..${box.right}`);
    if (box.top < place.top - 1 || box.bottom > place.bottom + 1) faults.push(`top and bottom ${box.top}..${box.bottom}`);
    for (const exit of node.querySelectorAll(".screen .exit")) {
      const at = exit.getBoundingClientRect();
      if (at.bottom > box.bottom + 1 || at.right > box.right + 1) faults.push(`Ieșire at ${at.right}, ${at.bottom}`);
    }
    return faults;
  });

  // --- Every window of the menu at 1024 x 700 ---
  await page.setViewportSize({ width: 1024, height: 700 });
  const names = await page.evaluate(async () => { const m = await import("/ui.js"); return Object.keys(m.screens).filter(m.allowed); });
  assert.ok(names.length > 60, `${names.length} windows`);
  const cut = [];
  for (const name of names) {
    await fresh(name);
    const faults = await outside();
    if (faults.length) cut.push(`${name}: ${faults.join(", ")}`);
  }
  assert.deepEqual(cut, [], "windows that are not whole on a small screen");
  // A remembered place is brought in, and so is a window when the desktop gets smaller.
  await closeAll();
  await page.evaluate(() => localStorage.setItem("libreconta.windows", JSON.stringify({ suppliers: { left: 700, top: 420, width: 900, height: 600 } })));
  await fresh("suppliers");
  assert.deepEqual(await outside(), [], "a remembered place is brought in");
  await page.setViewportSize({ width: 800, height: 560 });
  await page.waitForTimeout(100);
  assert.deepEqual(await outside(), [], "a smaller desktop keeps the window whole");
  // While it is dragged it may be pushed partly out, as before.
  const window_ = page.locator(".window.front");
  const box = await window_.boundingBox();
  await page.mouse.move(box.x + 200, box.y + 12);
  await page.mouse.down();
  await page.mouse.move(box.x + 500, box.y + 12, { steps: 4 });
  await page.mouse.up();
  assert.ok((await window_.boundingBox()).x >= box.x + 299, "the window goes where it is dragged");
  await page.evaluate(() => localStorage.removeItem("libreconta.windows"));
  await page.setViewportSize(size);
  await shot("folosire-ferestre");

  // --- The date of a new record ---
  const two = (n) => String(n).padStart(2, "0");
  const now = new Date();
  const today = `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
  const proposed = () => page.evaluate(async () => (await import("/ui.js")).newDate());
  for (const [span, wanted] of [[{ from: "2000-01-01", to: "9999-12-31" }, today], [{ from: "2001-01-01", to: "2001-03-31" }, "2001-03-31"],
    [{ from: "2999-02-01", to: "9999-12-31" }, "2999-02-01"]]) {
    await setInterval_(span);
    assert.equal(await proposed(), wanted, `interval ${span.from} - ${span.to}`);
  }
  // Today is outside: the end of the month of work, when the interval has it.
  const worked = await page.evaluate(async () => (await import("/ui.js")).app.closing.month);
  const [year, month] = worked.split("-").map(Number);
  await setInterval_({ from: `${year}-01-01`, to: `${year}-12-30` });
  if (today > `${year}-12-30`) assert.equal(await proposed(), `${worked}-${two(new Date(year, month, 0).getDate())}`, "the end of the month of work");
  // An entry and a report take it.
  await setInterval_({ from: "2001-01-01", to: "2001-03-31" });
  await fresh("entries");
  await screen.getByRole("button", { name: "Adaug", exact: true }).click();
  await screen.locator(".form.inline").waitFor();
  assert.equal(await screen.locator('.form [name="date"]').inputValue(), "2001-03-31");
  const kept = await page.evaluate(() => localStorage.getItem("libreconta.general"));
  await page.evaluate(async () => { const { savePreferences, preferences } = await import("/general.js"); savePreferences({ ...preferences(), interval: false }); });
  await fresh("journal");
  assert.deepEqual([await screen.locator('.when [name="from"]').inputValue(), await screen.locator('.when [name="to"]').inputValue()], ["2001-03-01", "2001-03-31"]);

  // --- Tab stays in the record that is typed ---
  await setInterval_({ from: "2026-01-01", to: "2026-03-31" });
  /** The control that has the cursor: the name of a field, the words of a button. */
  const here = () => page.evaluate(() => {
    const at = document.activeElement;
    if (at.matches(".standin")) return at.textContent.trim();
    const field = at.matches("input.date, input.combo") ? (at.classList.contains("date") ? at.previousElementSibling ?? at.nextElementSibling : at.nextElementSibling) : at;
    return at.closest("#screen .form.inline") ? field?.getAttribute("name") || at.textContent.trim() : `outside: ${at.tagName} ${at.textContent.trim().slice(0, 30)}`;
  });
  /** Every field of the record that can be typed, by where it stands. */
  const visible = () => screen.locator(".form.inline").evaluate((form) => [...form.querySelectorAll("input, select, textarea")]
    .filter((n) => !n.classList.contains("under") && !n.disabled && !n.readOnly && n.tabIndex >= 0 && n.checkVisibility({ visibilityProperty: true })).length);
  /** Goes round with Tab from where the cursor is until it is there again. */
  const round = async () => {
    const seen = [];
    await page.evaluate(() => { window.stops = new Set(); });
    while (seen.length < 90) {
      const again = await page.evaluate(() => { const had = window.stops.has(document.activeElement); window.stops.add(document.activeElement); return had; });
      if (again) return seen;
      const now = await here();
      assert.ok(!now.startsWith("outside"), `${seen.join(" ")} then ${now}`);
      seen.push(now);
      await page.keyboard.press("Tab");
    }
    assert.fail(`Tab does not come round: ${seen.join(" ")}`);
  };
  for (const [name, adds, first] of [["suppliers", "Adaug", null], ["customers", "Adaug", null], ["items", "Adaug", null], ["employees", "Adaug", null],
    ["entries", "Adaug", "date"], ["purchases", "Adaug", "number"], ["sales", "Adaug", "number"], ["purchasesFx", "Adaug", "number"], ["cash", "Adaug", "date"],
    ["bank", "Adaug", "date"], ["advances", "Adaug", "date"], ["cashFx", "Adaug", "date"], ["bankFx", "Adaug", "date"], ["advancesFx", "Adaug", "date"],
    ["transfers", "Adaug", null], ["consumption", "Adaug", null], ["orders", "Adaug", null], ["contracts", "Adaug", null], ["deferrals", "Adaug", null]]) {
    await fresh(name);
    await screen.getByRole("button", { name: adds, exact: true }).first().click();
    await screen.locator(".form.inline").waitFor();
    await settled();
    const start = await here();
    if (first) assert.equal(start, first, `${name}: the cursor starts at ${first}`);
    // Every field that can be typed, each once, then "Salvez" and "Renunț" (a button of the
    // record may stand among the fields), and then round again.
    const seen = await round();
    const save = seen.indexOf("Salvez");
    assert.ok(save >= 0 && seen[(save + 1) % seen.length] === "Renunț", `${name}: ${seen.join(" ")}`);
    assert.ok(seen.length - 2 >= await visible(), `${name}: ${seen.length - 2} stops for ${await visible()} fields: ${seen.join(" ")}`);
    assert.equal(await here(), start, `${name}: the round ends where it began`);
    if (name === "cash") {
      assert.equal(await screen.locator(".form.inline .lead [name=date]").count(), 1, "the date of a register stands before the row");
      const [date, number] = [await screen.locator(".form.inline .lead input.date").boundingBox(), await screen.locator('.form.inline .cell [name="number"]').boundingBox()];
      assert.ok(date.y + date.height <= number.y + 1, "above it");
      await shot("folosire-casa");
    }
    await page.keyboard.press("Shift+Tab");
    assert.equal(await here(), seen.at(-1), `${name}: Shift+Tab goes the other way`);
  }

  // --- Nothing is typed blind ---
  /** Goes with Tab through the row and tells what is too narrow, or not whole in sight when it has the cursor. */
  const blind = () => page.evaluate(() => {
    const form = document.querySelector("#screen .form.inline");
    const table = form.closest(".grid");
    const titles = [...table.querySelectorAll("thead tr:last-child th")];
    const faults = [];
    const least = { email: 155, address: 195, iban: 195, phone: 85, country: 34, barcode: 105, cnp: 105, job: 135, warehouse: 125, rate: 60 };
    for (const input of form.querySelectorAll(".cell input:not(.under, [type=checkbox]), .cell select:not(.under)")) {
      if (input.disabled || input.readOnly || !input.checkVisibility({ visibilityProperty: true })) continue;
      const cell = input.closest(".cell");
      const name = cell.querySelector("[name]").name;
      input.focus();
      const [at, box] = [cell.getBoundingClientRect(), table.getBoundingClientRect()];
      const title = titles[Number(cell.style.gridColumn.split(" ")[0]) - 1].getBoundingClientRect();
      if (at.width < Math.max(34, least[name] ?? 0)) faults.push(`${name} is ${Math.round(at.width)} wide`);
      // A field as wide as the window cannot show whole.
      for (const [what, rect] of [["field", at], ["title", title]]) {
        if (rect.left < box.left - 1 || rect.right > box.right + 1) faults.push(`${what} of ${name} is out of sight: ${Math.round(rect.left)}..${Math.round(rect.right)}`);
      }
    }
    return faults;
  });
  await page.setViewportSize({ width: 1024, height: 700 });
  for (const name of ["suppliers", "customers", "agents", "items", "warehouses", "itemTypes", "employees", "leaves", "deferrals", "salesFx"]) {
    await fresh(name);
    const width = await page.locator(".window.front").evaluate((n) => [n.offsetWidth, document.getElementById("place").clientWidth]);
    if (name !== "salesFx") assert.ok(width[1] - width[0] <= 12, `${name} opens as wide as the desktop: ${width}`);
    await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
    await screen.locator(".form.inline").waitFor();
    await settled();
    assert.deepEqual(await blind(), [], name);
  }
  await page.setViewportSize(size);

  // --- The titles stay in sight, and the row with its further fields ---
  // The last round opens on a large screen, which becomes small while the record is typed.
  for (const [width, height, later] of [[1366, 768], [1024, 700], [1366, 768, { width: 1024, height: 700 }]]) {
    await page.setViewportSize({ width, height });
    for (const name of ["employees", "purchases", "sales", "entries", "suppliers"]) {
      await fresh(name);
      await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
      await screen.locator(".form.inline").waitFor();
      await settled();
      if (later) {
        await page.setViewportSize(later);
        await page.waitForTimeout(100);
        await settled();
      }
      const faults = await page.evaluate(() => {
        const root = document.getElementById("screen");
        const form = root.querySelector(".form.inline");
        const table = form.closest(".grid");
        const [view, list, head, panel] = [root, table, table.querySelector("thead tr:last-child th"), form].map((n) => n.getBoundingClientRect());
        const bottom = view.bottom - (root.querySelector(":scope > .foot")?.offsetHeight ?? 0);
        const row = form.querySelector(":scope > .cell").getBoundingClientRect();
        const faults = [];
        // Nothing lies over the titles that show.
        for (const th of table.querySelectorAll("thead tr:last-child th")) {
          const at = th.getBoundingClientRect();
          const x = at.left + Math.min(at.width / 2, 20);
          if (at.width && x > list.left && x < list.right && !th.contains(document.elementFromPoint(x, at.top + at.height / 2))) faults.push(`title ${th.textContent} is covered`);
        }
        if (head.top < view.top - 1) faults.push("the titles are above the window");
        if (row.top < head.bottom - 1 || row.bottom > bottom + 1) faults.push(`the row is out of sight: ${row.top}..${row.bottom}, titles to ${head.bottom}, window to ${bottom}`);
        if (panel.height + head.height <= bottom - view.top - 10 && panel.bottom > Math.min(bottom, list.bottom) + 1) faults.push(`the panel is cut at ${Math.min(bottom, list.bottom)}, it ends at ${panel.bottom}`);
        return faults;
      });
      assert.deepEqual(faults, [], `${name} at ${width}${later ? `, then ${later.width}` : ""}`);
      if (later) await page.setViewportSize({ width, height });
    }
  }
  await shot("folosire-rand");
  await page.setViewportSize(size);

  // --- A month, an hour and a date with its hour are typed as a date is ---
  await fresh("payrollSetup");
  await screen.getByRole("button", { name: "Procente/sume" }).click();
  await settled();
  const native = () => page.evaluate(() => [...document.querySelectorAll("#screen input[type=month], #screen input[type=time], #screen input[type=datetime-local]")].filter((n) => !n.classList.contains("under")).length);
  assert.equal(await native(), 0, "no field of the browser is left");
  const read = await page.evaluate(async () => {
    const { monthOf, hourOf, momentOf } = await import("/dates.js");
    return [monthOf("022026"), monthOf("2.2026"), monthOf("2026-01"), monthOf("13.2026"), hourOf("8"), hourOf("830"), hourOf("23:59"), hourOf("24:00"), momentOf("050120260800"), momentOf("5.1.2026 8:00"), momentOf("2026-01-05T08:00"), momentOf("05.01.2026")];
  });
  assert.deepEqual(read, ["2026-02", "2026-02", "2026-01", null, "08:00", "08:30", "23:59", null, "2026-01-05T08:00", "2026-01-05T08:00", "2026-01-05T08:00", null]);
  /** Types into the box over a field and gives what the box shows and the field keeps. */
  const typed_ = async (name, keys) => {
    const value = screen.locator(`input.under[name="${name}"]`).first();
    const box = value.locator("xpath=preceding-sibling::input[1]");
    await box.fill("");
    await box.pressSequentially(keys);
    await box.press("Tab");
    return [await box.inputValue(), await value.inputValue()];
  };
  assert.deepEqual(await typed_("start_hour", "0830"), ["08:30", "08:30"]);
  assert.deepEqual(await typed_("start_hour", "930"), ["09:30", "09:30"]);
  assert.deepEqual(await typed_("month", "32026"), ["03.2026", "2026-03"]);
  await fresh("perDiem");
  await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
  await screen.locator('input.under[name="departure"]').waitFor({ state: "attached" });
  assert.deepEqual(await typed_("departure", "050120260800"), ["05.01.2026 08:00", "2026-01-05T08:00"]);
  assert.equal(await native(), 0, "no field of the browser is left");
  // The form of the server is taken as well.
  await screen.locator('input.under[name="arrival"]').fill("2026-01-06T17:30");
  assert.equal(await screen.locator('input.under[name="arrival"]').locator("xpath=preceding-sibling::input[1]").inputValue(), "06.01.2026 17:30");

  // --- While a record is added, nothing belongs to another one ---
  await setInterval_({ from: "2026-01-01", to: "2026-03-31" });
  for (const name of ["sales", "purchases", "suppliers"]) {
    await fresh(name);
    await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
    await screen.locator(".form.inline").waitFor();
    await settled();
    const left = await page.evaluate(() => {
      const root = document.getElementById("screen");
      const table = root.querySelector(".form.inline").closest(".grid");
      const rows = [...root.querySelectorAll(".grid tbody tr:not(.rest)")].filter((tr) => !table.contains(tr) && tr.checkVisibility({ visibilityProperty: true }));
      return { rows: rows.length, found: [...root.querySelectorAll(".locate .find")].map((box) => box.value).join(""),
        live: [...root.querySelectorAll(":scope > .foot .operations button:enabled")].map((b) => b.textContent.trim()) };
    });
    assert.deepEqual(left, { rows: 0, found: "", live: [] }, name);
    if (name === "sales") {
      assert.equal(await screen.locator(".waiting[data-later]").getAttribute("data-later"), "Liniile se adaugă după ce salvați documentul.");
      await shot("folosire-adaugare");
      await screen.getByRole("button", { name: "Renunț", exact: true }).first().click();
      await settled();
      assert.ok(await screen.locator(".grid tbody tr:visible").count() > 1, "the lines are back");
      assert.equal(await screen.locator(".waiting").count(), 0);
    }
  }
  // What works on the record that is typed stays on.
  await fresh("entries");
  await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
  await screen.locator(".form.inline").waitFor();
  assert.equal(await screen.getByRole("button", { name: "Egalizare" }).isDisabled(), false, "Egalizare sums the lines of the new entry");
  // An empty list has no record to change.
  await setInterval_({ from: "2999-01-01", to: "9999-12-31" });
  await fresh("sales");
  for (const name of ["Modific", "Șterg", "Validez"]) assert.equal(await screen.getByRole("button", { name, exact: true }).first().isDisabled(), true, `${name} on an empty list`);
  await setInterval_({ from: "2026-01-01", to: "2026-03-31" });

  // --- What must be filled, examples, tick boxes and names ---
  await fresh("suppliers");
  await screen.getByRole("button", { name: "Adaug", exact: true }).click();
  await screen.locator(".form.inline").waitFor();
  await settled();
  assert.deepEqual(await screen.locator("th.must").evaluateAll((all) => all.map((th) => [th.textContent, getComputedStyle(th, "::after").content])), [["Denumire", '" *"'], ["Țara", '" *"']]);
  assert.equal(await screen.locator('.form [name="iban"]').getAttribute("placeholder"), "ex. RO49AAAA1B31007593840000");
  assert.deepEqual(await screen.locator(".locate .finder > span").allTextContents(), ["Caut după cod", "Caut după denumire", "Caut după CUI / CNP"]);
  await fresh("sales");
  assert.deepEqual((await screen.getByRole("button", { name: /(linie|linia)$/ }).allTextContents()).slice(0, 3), ["Adaug linie", "Modific linia", "Șterg linia"]);
  await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
  await screen.locator(".form.inline").waitFor();
  assert.equal(await screen.locator('.form.inline .cell [name="cash_vat"]').evaluate((n) => getComputedStyle(n).borderTopWidth), "1px", "the tick box of the row is drawn");
  assert.equal(await screen.locator("button.expand").textContent(), "Filtre <<");
  await fresh("salesReport");
  assert.ok(await screen.locator(".lists .bare > .sr").first().evaluate((n) => n.offsetWidth > 10), "the name of a filter list shows");
  const arrows = await screen.locator(".when .arrow").evaluateAll((all) => all.map((a) => a.getBoundingClientRect()).map((r) => [r.width >= 20, r.top]));
  assert.ok(arrows.every(([wide]) => wide) && arrows[0][1] === arrows[1][1], "the arrows of the month stand side by side");

  await closeAll();
  await setInterval_(interval);
  await page.evaluate((text) => (text === null ? localStorage.removeItem("libreconta.general") : localStorage.setItem("libreconta.general", text)), kept);
};
