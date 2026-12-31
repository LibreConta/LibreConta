// What the third look of the usability critic asked for in the windows 24 to 46.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, row, click, pick, said, cellOf, settled, asked }) => {
  { // review 26-supplierStatement, 27-customerStatement
    // The window says what "Neachitat final" holds; a cash account is nobody's debt.
    for (const [item, name] of [["Situație furnizori", "Situație furnizori"], ["Situație clienți", "Situație clienți"]]) {
      await go("Situații", item);
      await title(name);
      await click("Situație generală");
      await screen.locator(".note", { hasText: "Neachitat final: soldul contului terțului la sfârșitul perioadei" }).waitFor();
      assert.match(await screen.locator("th", { hasText: "Neachitat final" }).getAttribute("title"), /cu sumele fără factură/);
    }
    assert.equal(await cellOf("Neachitat final", "Casa bonuri"), "0.00");
  }

  /** Opens a screen and the new row of its list. */
  const adding = async (name, heading) => {
    await page.evaluate(async (n) => (await import("/ui.js")).open(n), name);
    await title(heading);
    await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
    await screen.locator(".form.inline").waitFor();
    await settled();
  };
  /** The field of the row that stands under the title with these words. */
  const under = async (name, heading) => {
    const cell = await screen.locator(".form.inline > .cell", { has: page.locator(`[name="${name}"]`) }).boundingBox();
    const th = await screen.locator("th", { hasText: heading }).first().boundingBox();
    assert.ok(Math.abs(cell.x - th.x) < 4, `${name} stands under ${heading}`);
  };

  { // review 37-priceChanges
    // The note under the list stays readable, and the new price is typed under its column.
    await adding("priceChanges", "Schimbare preț de vânzare");
    assert.equal(await screen.locator(".note.waiting, [data-later]").count(), 0, "nothing is written over the note");
    await under("price", "Preț nou cu TVA");
    await under("old", "Preț vechi cu TVA");
    await screen.locator('.form.inline input.combo[placeholder="cod sau denumire"]').waitFor();
    for (const heading of ["Denumire", "Preț nou cu TVA"]) await screen.locator("th.must", { hasText: heading }).waitFor();
    await click("Renunț");
  }

  { // review 46-employees
    // The hours of a month stand under their column, and the search of the codes right under "Cod COR".
    await adding("employees", "Salariați");
    await under("monthly_hours", "Ore pe lună");
    const code = await screen.locator(".form.inline > .cell", { has: page.locator('[name="cor_code"]') }).boundingBox();
    const search = await screen.locator('.form.inline [name="cor_search"]').boundingBox();
    assert.ok(Math.abs(search.x - code.x) < 8 && search.y - code.y < 60, `the search at ${search.x},${search.y}, the code at ${code.x},${code.y}`);
    assert.equal(await screen.locator('.form.inline [name="cor_code"]').getAttribute("placeholder"), "vezi jos");
    assert.equal(await screen.locator('.form.inline [name="start_hour"]').getAttribute("placeholder"), "ex. 08:00");
    await click("Renunț");
  }

  { // review 31-stocktaking, 32-disassembly, 30-production, 33, 34
    // The commands of the lines look like buttons, the lower tables are named, and the documents
    // without an invoice say what they do.
    const look = async (name, heading) => {
      await page.evaluate(async (n) => (await import("/ui.js")).open(n), name);
      await title(heading);
    };
    // The prepared books have an inventory at the end of March.
    await page.evaluate(async () => Object.assign((await import("/ui.js")).app, { from: "2026-01-01", to: "2026-12-31" }));
    await look("stocktaking", "Inventariere");
    const bordered = (words) => screen.getByRole("button", { name: words, exact: true }).first().evaluate((n) => getComputedStyle(n).borderTopColor !== "rgba(0, 0, 0, 0)");
    for (const words of ["Modific linia", "Tipărire"]) assert.equal(await bordered(words), true, words);
    const bar = screen.locator(".bar.boxed", { has: page.locator(".print-row") });
    const [first, papers] = [await bar.getByRole("button", { name: "Ultimele intrări", exact: true }).boundingBox(), await bar.locator(".print-row").boundingBox()];
    assert.ok(papers.y >= first.y + first.height - 1, "the papers stand on a line of their own");
    const sums = await screen.locator(".differences").boundingBox();
    const lines = await screen.locator(".differences").evaluate((n) => [n.parentElement.getBoundingClientRect().right, n.parentElement.textContent]);
    assert.ok(lines[0] - sums.x - sums.width < 8 && lines[1].includes("Modific linia"), "the sums stand at the end of the first line");
    await look("production", "Producție");
    await screen.locator("h2", { hasText: "Consumuri pentru produsul ales" }).waitFor();
    await look("disassembly", "Dezmembrări");
    await screen.locator("h2", { hasText: "Încărcări (articole rezultate)" }).waitFor();
    await look("specialOperations", "Operații speciale");
    await screen.locator(".note", { hasText: "adaugă în stoc sau scoate din stoc fără factură" }).waitFor();
    await look("adjustments", "Reglări descărcare");
    await screen.locator(".note", { hasText: "scade din valoarea stocului fără să schimbe cantitatea" }).waitFor();
    assert.match(await screen.getByRole("button", { name: "Reglare automată la toate articolele" }).getAttribute("title"), /câte o reglare nevalidată/);
  }
};
