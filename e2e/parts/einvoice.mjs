// e-Factura and e-Transport past the first files: the connection to ANAF and its warning,
// the settings, attached files, the import of received and issued invoices, and the further
// steps of a notification. Nothing here reaches ANAF: there is never an access code.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

export default async ({ page, screen, go, title, row, click, pick, said, cellOf, range, shot, settled, asks, asked }) => {
  const saved = async (work) => {
    const [file] = await Promise.all([page.waitForEvent("download"), work()]);
    return [file.suggestedFilename(), await readFile(await file.path(), "utf8")];
  };
  const named = (name) => screen.locator(`[name="${name}"]`);
  const failed = (text) => page.locator("#message .error", { hasText: text }).waitFor();
  // The helpers below must not act on the tab that is being left.
  const tab = async (name) => {
    await click(name);
    await screen.locator('button[aria-pressed="true"]', { hasText: name }).waitFor();
    await settled();
  };

  await go("Operații", "e-Facturi");
  await title("e-Facturi");
  await tab("Configurare");
  await screen.locator("p.note", { hasText: "Conexiunea este oprită" }).waitFor();
  await asks(() => click("Pornesc conexiunea cu ANAF"));
  asked(/către ANAF/);
  await screen.locator("p.bad", { hasText: "Conexiunea este pornită" }).waitFor();
  // With the connection on but no access code, still nothing can be sent.
  await tab("Răspunsuri ANAF");
  await click("Preiau răspunsurile din SPV");
  await failed(/cod de acces/);
  await tab("Configurare");

  await settled();
  await named("seller_contact").fill("Maria Emitent");
  await named("import_issued").check();
  await click("Salvez setările e-Factura");
  await said("Salvat");
  await click("Adresele societății");
  await click("Adresă nouă");
  await settled();
  await named("code").fill("DEPOZIT");
  await named("street").fill("Str. Depozitului 3");
  await named("city").fill("Turda");
  await named("county").fill("Cluj");
  await click("Salvez adresa");
  await said("Adresa a fost salvată");
  await shot("efactura-configurare");

  await tab("Generare și transmitere");
  await screen.locator('.bar [name="from"]').fill("2026-02-01");
  await settled();
  await screen.locator('.bar [name="to"]').fill("2026-02-28");
  await settled();
  await row("14.52").click();
  await screen.locator("h2", { hasText: "Verificări pentru factura 2" }).waitFor();
  await settled();
  await screen.locator('input[type="file"]').setInputFiles({ name: "anexa.pdf", mimeType: "application/pdf", buffer: Buffer.from("%PDF-1.4 anexa") });
  await click("Atașez fișierul");
  await screen.locator("li", { hasText: "anexa.pdf" }).waitFor();
  await screen.getByRole("checkbox", { name: "Preluat 2" }).check();
  const [, invoice] = await saved(() => click("Generez și trimit facturile bifate"));
  assert.match(invoice, /filename="anexa\.pdf"/);
  assert.match(invoice, /<cbc:Name>Maria Emitent<\/cbc:Name>/);
  await shot("efactura-atasament");
  // The connection was on and without a code all along: the button gave the file to upload.
  await tab("Configurare");
  await click("Opresc conexiunea");
  await screen.locator("p.note", { hasText: "Conexiunea este oprită" }).waitFor();

  // The same file with the parties exchanged is an invoice received from the client.
  const party = (kind) => invoice.match(new RegExp(`<cac:Accounting${kind}Party>([\\s\\S]*?)</cac:Accounting${kind}Party>`))[1];
  const received = (number) => invoice.replace(party("Supplier"), "@S@").replace(party("Customer"), party("Supplier")).replace("@S@", party("Customer"))
    .replace("<cbc:ID>2</cbc:ID>", `<cbc:ID>${number}</cbc:ID>`);
  const upload = async (file, content, number) => {
    await settled();
    await screen.locator('form input[type="file"]').first().setInputFiles({ name: file, mimeType: "application/xml", buffer: Buffer.from(content) });
    await click("Preiau fișierul");
    await said(`Factura ${number} a fost preluată`);
    await settled();
  };
  await tab("Import primite");
  // Without the connection the button leads to the access code.
  await click("Cu import facturi din SPV");
  await screen.locator('button[aria-pressed="true"]', { hasText: "Configurare" }).waitFor();
  await tab("Import primite");
  await upload("4000901.xml", received("EF-900"), "EF-900");
  await screen.locator("h2", { hasText: "Factura EF-900 de la Client Test SRL" }).waitFor();
  await screen.getByRole("button", { name: "anexa.pdf" }).waitFor();
  await screen.getByRole("combobox", { name: /^Tip / }).first().selectOption({ label: "Mărfuri" });
  const article = screen.getByRole("combobox", { name: /^Articol / }).first();
  await article.fill("Articol din e-Factură");
  await asks(() => article.press("Tab"));
  asked(/Acest articol nu este introdus/);
  await settled();
  await click("Import în Intrări");
  await said("Documentul a fost creat în Intrări");
  await screen.locator("tbody tr", { hasText: "EF-900" }).filter({ hasText: "În Intrări" }).waitFor();
  await shot("efactura-import");

  // Twice the same line: the account goes to the line without one, then the two merge.
  const whole = received("EF-901");
  const lines = whole.indexOf("<cac:InvoiceLine>");
  const totals = whole.slice(0, lines).replace(/(currencyID="RON">)(-?[\d.]+)</g, (_, start, value) => `${start}${(2 * value).toFixed(2)}<`);
  const doubled = totals + whole.slice(lines).replace(/<cac:InvoiceLine>[\s\S]*<\/cac:InvoiceLine>/, (line) => line + line);
  await upload("4000903.xml", doubled, "EF-901");
  await screen.locator("h2", { hasText: "Factura EF-901" }).waitFor();
  const accounts = screen.getByRole("combobox", { name: /^Cont / });
  for (const article of await screen.getByRole("combobox", { name: /^Articol / }).all()) await article.fill("");
  await accounts.nth(1).fill("");
  await accounts.first().fill("371");
  await click("Același cont pe liniile fără cont");
  assert.equal(await accounts.nth(1).inputValue(), "371");
  await click("Cumulez pozițiile");
  assert.equal(await screen.getByRole("checkbox", { name: /^Cumulează / }).nth(1).isChecked(), true);
  await screen.getByRole("checkbox", { name: "Anulat EF-901" }).check();
  await click("Accept");
  await screen.locator("tbody tr", { hasText: "EF-901" }).waitFor({ state: "detached" });
  await screen.locator('.bar [name="history"]').check();
  await settled();
  await screen.locator("tbody tr", { hasText: "EF-901" }).filter({ hasText: "Anulată" }).waitFor();
  // A cancelled invoice comes back from the history, and the main list offers it again.
  await screen.locator("tbody tr", { hasText: "EF-901" }).locator("td").first().click();
  await screen.locator("h2", { hasText: "Factura EF-901" }).waitFor();
  await click("Restaurez");
  await screen.locator("tbody tr", { hasText: "EF-901" }).filter({ hasText: "Nepreluată" }).waitFor();
  await screen.locator('.bar [name="history"]').uncheck();
  await settled();
  await screen.locator("tbody tr", { hasText: "EF-901" }).filter({ hasText: "Nepreluată" }).waitFor();

  await tab("Import emise");
  await upload("4000902.xml", invoice.replace("<cbc:ID>2</cbc:ID>", "<cbc:ID>EXT-7</cbc:ID>"), "EXT-7");
  await screen.getByRole("checkbox", { name: "Preluat EXT-7" }).check();
  await click("Accept");
  await screen.locator(".outcomes p", { hasText: "EXT-7: Importată" }).waitFor();
  const other = invoice.replace(party("Customer"), party("Customer").replaceAll("Client Test SRL", "Alt Client SRL").replaceAll("1243", "1235"))
    .replace("<cbc:ID>2</cbc:ID>", "<cbc:ID>EXT-8</cbc:ID>");
  await upload("4000904.xml", other, "EXT-8");
  await screen.locator("h2", { hasText: "Factura EXT-8 către Alt Client SRL" }).waitFor();
  await screen.getByRole("combobox", { name: /^Filtrare după client/ }).selectOption({ label: "Client Test SRL" });
  await settled();
  await screen.locator("tbody tr", { hasText: "EXT-8" }).waitFor({ state: "detached" });
  await tab("Configurare");
  await screen.locator("td", { hasText: "Articol din e-Factură" }).waitFor();

  await go("Diverse", "e-Transport");
  await title("e-Transport");
  await click("Adaug");
  await settled();
  // The cursor starts the notification, and its buttons are on the screen although the form is longer.
  assert.equal(await page.evaluate(() => document.activeElement.name), "operation");
  const inSight = () => screen.evaluate((root) => {
    const low = root.querySelector(":scope > .foot").getBoundingClientRect().top;
    return [...root.querySelectorAll(".actions button")].filter((b) => /^(Salvez|Renunț)/.test(b.textContent)).map((b) => {
      const at = b.getBoundingClientRect();
      return at.bottom <= low + 1 && document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2)?.closest("button") === b;
    });
  });
  assert.deepEqual(await inSight(), [true, true]);
  await click("Renunț");
  assert.equal(await screen.locator("h2", { hasText: "Notificare nouă" }).count(), 0);
  await click("Adaug");
  await settled();
  // The fiscal codes are not the program's own partner codes.
  assert.equal(await screen.getByRole("textbox", { name: "Cod fiscal partener (CUI / CNP)" }).getAttribute("name"), "partner_code");
  assert.equal(await screen.getByRole("textbox", { name: "Cod fiscal transportator" }).getAttribute("name"), "carrier_code");
  await named("operation").selectOption("10");
  assert.equal(await named("start_county").isHidden(), true, "an acquisition starts at a border point");
  assert.equal(await named("start_point").isVisible(), true);
  await named("operation").selectOption("31");
  assert.equal(await named("start_county").isVisible(), true);
  await named("partner_name").fill("Client Test SRL");
  await named("partner_name").press("Tab");
  await settled();
  assert.equal(await named("partner_code").inputValue(), "1243");
  await named("_start_place").selectOption({ index: 1 });
  assert.equal(await named("start_city").inputValue(), "Cluj-Napoca", "the head office is offered first");
  await shot("etransport-campuri");

  await named("_carrier").selectOption({ index: 1 });
  assert.notEqual(await named("carrier_name").inputValue(), "");
  await named("partner_name").fill("Partener Nou SRL");
  await asks(() => named("partner_name").press("Tab"));
  await settled();
  asked(/Acest client nu este introdus/);
  await settled();
  assert.equal(await named("partner_code").inputValue(), "PF");
  await click("Adrese partener");
  await screen.locator("h2", { hasText: "Adrese de livrare: Partener Nou SRL" }).waitFor();

  // Choosing another notification drops the new one, which was not saved.
  await row("Client Test SRL").click();
  await screen.locator("h2", { hasText: "Notificarea 1" }).waitFor();
  await settled();
  await named("uit").fill("3V0P0L0P0T3JUW46");
  await click("Salvez codul UIT");
  await said("Salvat");
  assert.equal(await cellOf("Stare", "Client Test"), "Trimisă (cu UIT)");
  const change = screen.locator("form", { has: page.locator('[name="changed"]') });
  await change.locator('[name="vehicle"]').fill("B99XYZ");
  await change.locator('[name="changed"]').fill("2026-02-13T14:30");
  const [, vehicle] = await saved(() => click("Modific vehiculul"));
  assert.match(vehicle, /<modifVehicul uit="3V0P0L0P0T3JUW46" nrVehicul="B99XYZ" dataModificare="2026-02-13T14:30:00"/);
  await settled();
  const [, deletion] = await saved(() => asks(() => click("Șterg codul UIT")));
  asked(/Ștergeți codul UIT/);
  assert.match(deletion, /<stergere uit="3V0P0L0P0T3JUW46"\/>/);
  await settled();
  assert.equal(await cellOf("Stare", "Client Test"), "Cod UIT șters");
  await shot("etransport-pasi");

  await go("Operații", "Intrări - valută");
  await title("Intrări - valută");
  await range("2026-03-01", "2026-03-31");
  await row("EU1").click();
  await click("e-Transport");
  await title("e-Transport");
  await screen.locator("h2", { hasText: /Notificarea \d/ }).waitFor();

  // The button for the receipt shows once the company has a cash register.
  await page.evaluate(async () => {
    const { app, book } = await import("/ui.js");
    app.options = { ...app.options, cash_register: "DATECS" };
    await book("PUT", "/company-options", app.options);
  });
  // A fiscal receipt printed by the program makes the e-invoice of its sale informative.
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await range("2026-02-01", "2026-02-28");
  await screen.locator("tbody tr", { hasText: "14.52" }).filter({ hasNotText: "EXT-7" }).first().click();
  await saved(async () => {
    await click("Bon fiscal (fișier)");
    await page.locator("dialog.payment-way").getByRole("button", { name: "Card" }).click();
  });
  await go("Operații", "e-Facturi");
  await title("e-Facturi");
  await tab("Generare și transmitere");
  await screen.getByRole("checkbox", { name: "Preluat 2" }).check();
  const [, informative] = await saved(() => click("Generez și trimit facturile bifate"));
  assert.match(informative, /<cbc:InvoiceTypeCode>751</);
};
