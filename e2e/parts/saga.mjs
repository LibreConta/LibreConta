// Taking a company over from SAGA C. The databases of the other program are not in this
// repository: `SAGA_PLACE` names a folder laid out as its own, else this part has nothing to do.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, row, click, settled, shot, cellOf, asks, asked }) => {
  const place = process.env.SAGA_PLACE;
  if (!place) return console.log("no SAGA_PLACE: the takeover from SAGA C was not tried");
  await go("Administrare", "Preluare din SAGA C");
  await title("Preluare din SAGA C");
  // Whose computer is meant is said, and not finding the program there is no fault.
  const unfound = screen.locator("p", { hasText: "Programul nu a găsit singur SAGA C" });
  if (await unfound.count()) assert.equal(await unfound.getAttribute("class"), "note");
  await screen.getByRole("button", { name: "Aleg dosarul...", exact: true }).first().click();
  await page.locator("dialog[open] h2", { hasText: "de pe calculatorul pe care rulează programul" }).waitFor();
  await page.locator("dialog[open]").getByRole("button", { name: "Renunț" }).click();
  await screen.locator('[name="place"]').fill("/un/loc/care/lipseste");
  await click("Caut");
  assert.equal(await screen.locator("tbody tr").count(), 0);
  await screen.locator('[name="place"]').fill(place);
  await click("Caut");
  await row("TEST REPLICA SRL").waitFor();
  await click("Preiau societățile bifate");
  await screen.locator(".taken .good", { hasText: "Balanța este egală" }).first().waitFor();
  assert.match(await cellOf("Stare", "TEST REPLICA SRL"), /^preluată: \d{4}$/);
  await shot("preluare-saga");
  // This company has a machine whose monthly amount is another here.
  await asks(() => click("Lucrez cu societatea preluată"));
  asked(/au rămas diferențe față de SAGA C[^]*MASINA/);
  await page.locator("#firm", { hasText: "TEST REPLICA SRL" }).waitFor();
  await settled();
  await go("Operații", "Intrări");
  await title("Intrări");
  assert.ok((await screen.locator("tbody tr").count()) > 3);
  await shot("intrari-preluate");
  await go("Situații", "Balanțe");
  await title("Balanța de verificare");
  assert.equal(await screen.locator("p.bad").count(), 0, "the balance is equal");

  // The backups that SAGA C made: a folder of them is a list, one of them comes over like the rest.
  if (process.env.SAGA_BACKUPS) {
    await go("Administrare", "Preluare din SAGA C");
    await title("Preluare din SAGA C");
    await screen.locator('[name="place"]').fill(process.env.SAGA_BACKUPS);
    await click("Caut");
    await screen.locator("p.note", { hasText: /sunt \d+ arhive făcute de SAGA C/ }).waitFor();
    await screen.locator("tbody tr").first().click();
    await click("Deschid arhiva selectată");
    // The company of the archive has the same fiscal code as the one that was just taken over.
    await screen.locator('select[aria-label="Ce fac cu 0001"]').selectOption("");
    await screen.locator('input[aria-label="Preiau 0001"]').check();
    await asks(() => click("Preiau societățile bifate"));
    asked(/există deja/);
    await screen.locator(".taken .good", { hasText: "Balanța este egală" }).first().waitFor();
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row("TEST REPLICA SRL").click();
    await asks(() => click("Lucrez cu societatea selectată"));
    asked(/peste 10 zile de date/);
    // One restored over the books of a company.
    await go("Administrare", "Întreținere BD");
    await title("Întreținerea bazei de date");
    await click("Restaurare");
    await screen.locator('input[type="file"]').setInputFiles(process.env.SAGA_BACKUP);
    await asks(() => click("Restaurează fișierul"));
    asked(/vor fi înlocuite/);
    await screen.locator(".taken .good", { hasText: "Balanța este egală" }).waitFor();
  }

  // What the takeover said stays with the company.
  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  await row("TEST REPLICA SRL").click();
  await click("Raportul preluării din SAGA C");
  await screen.locator(".taken li.bad", { hasText: "MASINA" }).waitFor();
  await screen.locator(".taken .good", { hasText: "Balanța este egală" }).waitFor();
};
