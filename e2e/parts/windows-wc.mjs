// What the second look at the windows asked for in the shared parts: a scroll bar where something
// is longer than its place, wide windows for wide tables, what is wrong beside its field, and the
// opening quotation mark against its word.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, settled, shot }) => {
  const closeAll = () => page.evaluate(async () => {
    document.querySelectorAll(".form[data-dirty]").forEach((f) => delete f.dataset.dirty);
    (await import("/windows.js")).closeAll();
  });
  const fresh = async (name) => {
    await closeAll();
    await page.evaluate((n) => { import("/ui.js").then((m) => m.open(n)); }, name);
    await page.locator("#screen").waitFor();
    await settled();
  };

  // A window with a wide table or a long row takes the width of the desktop.
  await page.evaluate(() => localStorage.removeItem("libreconta.windows"));
  for (const name of ["payroll", "assets", "shareholders", "perDiem", "workNorms", "cheques", "itemCard", "stockStatus", "salesReport", "orderStatus", "importData", "chequeReport"]) {
    await fresh(name);
    const [width, desk] = await page.locator(".window.front").evaluate((n) => [n.offsetWidth, document.getElementById("place").clientWidth]);
    assert.ok(desk - width <= 12, `${name} is ${width} wide on a desktop of ${desk}`);
  }

  const box = (locator) => locator.boundingBox();
  const inSight = async (locator, what) => {
    const [at, view] = [await box(locator), await box(screen)];
    assert.ok(at.y >= view.y && at.y + at.height <= view.y + view.height + 1, `${what} is in sight: ${at.y + at.height} of ${view.y + view.height}`);
  };
  // 54: a family of accounts has a line of its own, and the page shows its save button.
  await fresh("autoAccounts");
  const top = async (name) => (await box(screen.locator(`[name="${name}"]`))).y;
  assert.ok(await top("bank_currency") > await top("bank_1") && await top("advances_1") > await top("bank_currency_3"), "each family starts a line");
  assert.equal(await top("bank_1"), await top("bank_3"));
  assert.ok((await box(screen.locator('[name="bank_1"]'))).width < 100, "a box for an account is short");
  await inSight(screen.getByRole("button", { name: "Salvez", exact: true }), "Salvez of the automatic accounts");
  // 58: the permanent alerts are saved by a button that shows.
  await fresh("reminders");
  await inSight(screen.getByRole("button", { name: "Salvez alertele permanente" }), "the button of the permanent alerts");
  // 47: the code and the name stay while the figures are scrolled.
  await fresh("payroll");
  const figures = screen.locator(".grid.pinned");
  await figures.locator("tbody tr").first().waitFor();
  const name = figures.locator("tbody tr").first().locator("td").nth(1);
  const before = (await box(name)).x;
  await figures.evaluate((n) => { n.scrollLeft = 600; });
  assert.ok(await figures.evaluate((n) => n.scrollLeft) > 100, "the table is wider than its window");
  assert.ok(Math.abs((await box(name)).x - before) < 2, "the name stays in its place");
  // The command of a small form stays filled, with its words in sight.
  await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
  const save = screen.getByRole("button", { name: "Salvez", exact: true }).last();
  await save.waitFor();
  const [ink, paper] = await save.evaluate((n) => [getComputedStyle(n).color, getComputedStyle(n).backgroundColor]);
  assert.notEqual(ink, paper, "Salvez can be read");
  assert.equal(paper, await page.evaluate(() => { const probe = document.createElement("i"); probe.style.color = "var(--accent)"; document.body.append(probe); const colour = getComputedStyle(probe).color; probe.remove(); return colour; }));
  await screen.getByRole("button", { name: "Renunț", exact: true }).last().click();
  // 62: what kind of holder comes first, the date of the card is typed in its column, and the code
  // says what a person or a company has.
  await fresh("shareholders");
  await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
  await screen.locator(".form.inline").waitFor();
  await settled();
  assert.equal(await page.evaluate(() => document.activeElement.name), "legal_person");
  assert.equal(await screen.locator('.form.inline .cell [name="id_date"]').count(), 1, "the date of the card is in the row");
  const code = screen.locator('.form [name="tax_code"]');
  assert.equal(await code.getAttribute("placeholder"), "13 cifre");
  await screen.locator('.form [name="legal_person"]').check();
  assert.equal(await code.getAttribute("placeholder"), "ex. RO12345678");
  // 51: the type of a user stands with the rights, and the area below says what comes there.
  await fresh("users");
  await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
  await screen.locator(".form.inline").waitFor();
  await settled();
  assert.equal(await screen.locator('fieldset:has(> legend:text("Drepturi de operare")) [name="kind"]').count(), 1);
  assert.match(await screen.locator(".waiting[data-later]").getAttribute("data-later"), /după ce salvați utilizatorul nou/);
  assert.equal(await screen.locator('.form [name="code"]').getAttribute("placeholder"), "automat");

  // What is wrong with a field takes a place of its own and is not said a second time.
  await closeAll();
  await go("Administrare", "Configurare salarii");
  await title("Configurare salarii");
  await screen.getByRole("button", { name: "Procente/sume" }).click();
  await settled();
  const add = screen.getByRole("button", { name: "Adaug salariu minim" });
  await add.click();
  const fault = screen.locator(".fault");
  await fault.waitFor();
  const [words, ...buttons] = await Promise.all([fault, add, screen.getByRole("button", { name: "Șterg salariul minim selectat" })].map((node) => node.boundingBox()));
  for (const box of buttons) {
    assert.ok(words.y + words.height <= box.y || words.y >= box.y + box.height || words.x + words.width <= box.x || words.x >= box.x + box.width, `over a button: ${JSON.stringify([words, box])}`);
  }
  assert.equal(await page.locator("#message .error").count(), 0, "the bottom line does not repeat it");
  await shot("greseala-langa-camp");
  // The body of the window is longer than what shows and keeps a place for its bar.
  assert.equal(await screen.evaluate((n) => getComputedStyle(n).scrollbarGutter), "stable");

  // The opening quotation mark starts where it stands.
  const left = await page.evaluate(async () => {
    const family = getComputedStyle(document.body).fontFamily;
    await document.fonts.load(`100px ${family}`, "„");
    const pen = document.createElement("canvas").getContext("2d");
    pen.font = `100px ${family}`;
    return pen.measureText("„").actualBoundingBoxLeft;
  });
  assert.ok(left <= 2, `the mark reaches ${left} to the left of its place`);
  await closeAll();
};
