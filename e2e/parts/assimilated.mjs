// A collaborator, typed in Salariați: the question of the contract type, no CAM, and the entries on
// 621 and 401 beside those of the employee. As a director the same person owes CAM.
import assert from "node:assert/strict";

export default async function assimilated({ page, screen, go, title, row, fill, click, said, cellOf, shot, settled, asks, asked }) {
  const api = (method, path, body) => page.evaluate(async ([m, p, b]) => {
    const { call } = await import("/ui.js");
    return call(m, p, b ?? undefined);
  }, [method, path, body]);
  const firm = await api("POST", "", {
    name: "Proba asimilati", tax_code: "98765438", county: "Cluj", city: "Cluj-Napoca", address: "Str. Memorandumului nr. 1", trade_register: "J12/100/2025", caen: "6201",
  });
  const book = (path) => `/${firm.code}${path}`;
  await api("POST", book("/opening/validation"), { month: "2026-01" });
  await api("POST", book("/employees"), { name: "POPESCU", first_name: "ION", cnp: "1960101410019", salary: "5000.00", contract_number: "1", hired: "2026-02-01", health_house: "CJ" });
  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  await row("Proba asimilati").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");
  await page.evaluate(async () => Object.assign((await import("/ui.js")).app, { from: "2026-02-01", to: "2026-02-28" }));

  await go("Fișiere", "Salariați");
  await title("Salariați");
  await click("Adaug");
  const form = screen.locator(".form").first();
  await form.locator('[name="contract"]').selectOption("collaborator");
  assert.equal(await form.locator('[name="leave_days"]').inputValue(), "0");
  assert.equal(await form.locator('[name="main_job"]').isChecked(), false);
  await fill({ name: "CENZOR", first_name: "VASILE", hired: "2026-02-01", cnp: "1850315123455", salary: "5000", contract_number: "2", health_house: "CJ" }, form);
  await asks(() => click("Salvez"));
  asked(/Colaboratori/);
  await said("Salvat");

  const validated = async () => {
    await go("Operații", "State salarii");
    await title("State salarii");
    await click("Actualizare date");
    await settled();
    await click("Validez");
    await settled();
    await row("Februarie").click();
    await settled();
    await click("N.C.");
    await settled();
  };
  await api("POST", book("/payrolls"), { month: "2026-02" });
  await validated();
  const note = (text) => screen.locator("tbody tr", { hasText: text }).first();
  await note("Ch. - alte categorii asimilate salariilor").waitFor();
  assert.match(await note("Ch. - alte categorii asimilate salariilor").innerText(), /621\s+401/);
  await note("Impozit - alte categorii asim. salariilor").waitFor();
  assert.equal(await screen.locator("tbody tr", { hasText: "CAM - alte categorii" }).count(), 0, "no CAM for a collaborator");
  await shot("stat-asimilati");

  const payroll = (await api("GET", book("/payrolls")))[0];
  await api("POST", book(`/payrolls/${payroll.id}/devalidation`), {});
  const people = await api("GET", book("/employees"));
  const person = people.find((e) => e.name === "CENZOR");
  await api("PUT", book(`/employees/${person.id}`), { ...person, contract: "assimilated" });
  await validated();
  await note("CAM - alte categorii").waitFor();
  assert.equal(await cellOf("CAM alte categorii", "Februarie"), "113.00");
  // 2.25% of 10 000 lei is 225: declaration 112 rounds the contribution once, on the whole base.
  assert.equal(await cellOf("CAM", "Februarie"), "112.00");
}
