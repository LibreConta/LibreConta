// What the answers to the accounting questions changed on the screens: goods without an article
// in Intrastat, the penalty of a contract, a beneficial owner by another way of control. It runs
// last, because its documents stay.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, row, click, said, settled }) => {
  await page.evaluate(async () => {
    const { app, book, refresh } = await import("/ui.js");
    app.from = "2026-05-01";
    app.to = "2026-05-31";
    const german = await book("POST", "/suppliers", { name: "Maschinen GmbH", country: "DE", tax_code: "DE136695976" });
    const bought = await book("POST", "/documents", { direction: "in", type: "T", number: "M-1", partner: german.id, date: "2026-05-05" });
    await book("POST", `/documents/${bought.id}/lines`, { name: "Freză", quantity: "1", price: "1000", account: "2131", vat: "21" });
    await book("POST", "/documents/validation", { ids: [bought.id] });

    const [client] = await book("GET", "/customers");
    const type = await book("POST", "/contract-types", { name: "Chirie cu penalități", recurrence: "monthly", penalty: "0.1", due_days: 5, income_account: "706",
      penalty_account: "7581", rate_text: "chirie", unit: "LUNA", price: "0", vat: "21" });
    await book("POST", "/contracts", { contract_type: type.id ?? type, number: "PEN-1", partner: client.id, advance: "0", value: "0", installments: 1, amount: "1000", start: "2026-05-05", closed: false, notes: "", lines: [] });
    await refresh();
  });

  await go("Situații - Listări", "Declarația Intrastat");
  await title("Declarația Intrastat");
  await page.evaluate(async () => { const { app, open } = await import("/ui.js"); app.intrastat = { flow: "arrivals", month: "2026-05" }; await open("intrastat"); });
  const code = screen.getByRole("textbox", { name: "Cod NC M-1 Freză" });
  await code.waitFor();
  assert.equal(await code.inputValue(), "");
  await screen.locator(".note", { hasText: "bunuri fără articol" }).waitFor();
  await code.fill("84571090");
  await code.press("Tab");
  await settled();
  assert.equal(await screen.getByRole("textbox", { name: "Cod NC M-1 Freză" }).inputValue(), "84571090");

  // The rent of May is due on the 10th; on the 20th it is ten days late.
  await go("Diverse", "Contracte");
  await title("Contracte");
  await click("Contracte");
  await click("Generare facturi");
  await screen.locator('[name="month"]').fill("2026-05");
  await click("Actualizare");
  await screen.getByRole("checkbox", { name: "Preluat PEN-1 1" }).check();
  await screen.getByRole("button", { name: "Generare facturi", exact: true }).last().click();
  // Those of another contract that are due come ticked too.
  await said(/Facturi generate: \d/);
  await click("Contracte");
  await row("PEN-1").click();
  await settled();
  await screen.locator("tbody tr", { hasText: "Rată" }).first().click();
  await screen.locator('[name="penalty_day"]').fill("2026-05-20");
  await click("Înregistrez penalitatea");
  await said("S-a înregistrat 461 = 7581, 12.10 lei");
  await screen.locator("tbody tr", { hasText: "Rată" }).first().click();
  await screen.locator('[name="penalty_day"]').fill("2026-05-20");
  await click("Înregistrez penalitatea");
  await said("penalități neînregistrate");

  // Below a share of more than 25% an owner is one who is marked, and has a part in the form.
  await page.evaluate(async () => {
    const { book } = await import("/ui.js");
    for (const s of await book("GET", "/shareholders")) await book("PUT", `/shareholders/${s.id}`, { ...s, share: "0", shares: 0, administrator: false });
    await book("POST", "/shareholders", { name: "MINORITAR", first_name: "ANA", tax_code: "2900101410011", share: "10", administrator: false });
  });
  await go("Diverse", "Acționari");
  await title("Acționari");
  await click("Declarație beneficiari reali - online");
  await screen.locator("li", { hasText: "peste 25%" }).waitFor();
  assert.equal(await screen.locator("fieldset[data-owner]").count(), 0);
  await screen.getByRole("checkbox", { name: /MINORITAR ANA/ }).check();
  await click("Salvez");
  await screen.locator("fieldset[data-owner] legend", { hasText: "MINORITAR ANA" }).waitFor();
};
