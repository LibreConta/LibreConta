// The printed papers as in the reference program: the print window of an invoice with its forms, half a page,
// copies, the receipt under it, the company's bar code and a range of numbers; the warranty
// certificate of a sale; the expense report. It prints with a form of its own.
import assert from "node:assert/strict";

export default async function prints({ page, go, title, row, click, said, range, shot, settled, asks, asked }) {
  const sheet = page.locator("body > .sheet");
  const panel = page.locator("dialog.panel");
  const putAway = () => page.evaluate(() => {
    dispatchEvent(new Event("afterprint"));
    document.querySelector("body > .sheet")?.remove();
  });
  const field = (name) => panel.locator(`[name="${name}"]`);
  const tab = (name) => panel.getByRole("button", { name, exact: true }).click();
  const accept = async () => {
    await panel.getByRole("button", { name: "Accept" }).click();
    await panel.waitFor({ state: "detached" });
    await sheet.waitFor({ state: "attached" });
  };
  const invoice = async () => {
    await click("Tipărire factură");
    await field("form_name").waitFor();
  };

  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await range("2026-02-01", "2026-02-28");
  await row("Client Test").click();
  await settled();

  // The reference program's five forms; a new one is made for these checks.
  await invoice();
  const forms = await field("form_name").locator("option").allTextContents();
  assert.deepEqual(forms.slice(0, 5), ["Formular facturi 1", "Formular avize", "Formular facturi 2", "Formular facturi 3", "Formular PDF"]);
  assert.equal(await field("paper").inputValue(), "A5");
  await tab("Configurare");
  await field("new_form").fill("Tipar de verificare");
  await panel.getByRole("button", { name: "Salvez formularul" }).click();
  await said("Formularul Tipar de verificare a fost salvat");
  await panel.locator('[name="form_name"] option:checked', { hasText: "Tipar de verificare" }).waitFor({ state: "attached" });

  // Half a page, two copies, the client as typed for this print, "Emis de" and the bar code.
  await tab("Mai multe");
  await field("barcode").check();
  await field("company_code").fill("77");
  await tab("Tipărire");
  await field("copies").fill("2");
  await field("client_address").fill("Str. Tipăririi 7");
  await field("seller_contact").fill("Ana Emitent");
  await accept();
  assert.equal(await sheet.locator(".copy").count(), 2);
  assert.equal(await sheet.locator(".paper.a5").count(), 2);
  const first = await sheet.locator(".copy").first().textContent();
  assert.match(first, /Str\. Tipăririi 7/);
  assert.match(first, /Emis de: Ana Emitent/);
  // The collector's text: the code, the value in bani, the number, the date, the total in bani.
  assert.match(await sheet.locator(".code128").first().getAttribute("data-text"), /^00077\d{16}.+2026\d{12}$/);
  assert.ok(await sheet.locator(".code128 rect").count() > 60, "the bars are drawn");
  await shot("factura-a5");
  await putAway();

  // The form kept the choices. A receipt under the invoice; with no cash it is asked first.
  await invoice();
  assert.equal(await field("copies").inputValue(), "2");
  assert.equal(await field("seller_contact").inputValue(), "Ana Emitent");
  assert.equal(await field("client_address").inputValue() === "Str. Tipăririi 7", false, "the client data are of one print");
  await field("copies").fill("1");
  await field("paper").selectOption("A4");
  await field("receipt").check();
  const cash = await page.evaluate(async () => {
    const { book } = await import("/ui.js");
    const rows = await book("GET", "/documents?direction=out&from=2026-02-01&to=2026-02-28");
    const data = await book("GET", `/print/invoice/${rows.find((d) => d.partner_name.startsWith("Client Test")).id}`);
    return data.receipts.length;
  });
  if (cash) await accept();
  else {
    await asks(accept);
    asked(/nicio încasare în numerar/);
  }
  assert.equal(await sheet.locator(".paper.a5").count(), 0);
  assert.equal(await sheet.locator(".slip h1", { hasText: "Chitanța" }).count(), cash || 1);
  await putAway();

  // The values alone, on a preprinted form; then all invoices of a range of numbers at once.
  await invoice();
  await field("receipt").uncheck();
  await tab("Configurare");
  await field("whole").uncheck();
  await accept();
  assert.equal(await sheet.locator('.preprinted.whole [data-field="number"]').evaluate((node) => node.style.left), "95mm");
  await putAway();
  await invoice();
  await tab("Configurare");
  await field("whole").check();
  await tab("Mai multe");
  await field("from").fill("2026-01-01");
  await field("until").fill("2026-03-31");
  await asks(accept);
  asked(/^Tipăresc \d+ facturi\?$/);
  assert.ok(await sheet.locator(".page .invoice").count() > 1, "each invoice on a page of its own");
  await putAway();

  // The warranty certificate of the sale, numbered after the invoice.
  await row("Client Test").click();
  await click("Garanție");
  const warranty = page.locator("form.form", { hasText: "Număr certificat" });
  await warranty.waitFor();
  const number = await warranty.locator('[name="number"]').inputValue();
  await warranty.locator('[aria-label^="Ok "]').first().check();
  await warranty.getByRole("button", { name: "Tipărire" }).click();
  await sheet.locator("h1", { hasText: "Certificat de garanție" }).waitFor({ state: "attached" });
  const certificate = await sheet.textContent();
  assert.match(certificate, new RegExp(`Număr: ${number}.*Client Test.*24 luni`, "s"));
  await putAway();

  // The expense report asks the period first.
  await go("Operații", "Deconturi");
  await title("Deconturi");
  await click("Decont de cheltuieli");
  const asked_ = page.locator("form.form", { hasText: "Ordin de deplasare" });
  await asked_.locator('[name="from"]').fill("2026-03-01");
  await asked_.locator('[name="to"]').fill("2026-03-31");
  assert.equal(await asked_.locator('[name="departure"]').inputValue(), "01.03.2026", "the trip follows the period");
  await asked_.locator('[name="holder"]').fill("Popescu Ion");
  await asked_.getByRole("button", { name: "Tipărire" }).click();
  await sheet.locator("h1", { hasText: "Decont de cheltuieli" }).waitFor({ state: "attached" });
  assert.match(await sheet.textContent(), /Subsemnatul Popescu Ion.*Serviciul financiar.*Borderoul actelor justificative/s);
  await shot("decont");
  await putAway();

  // The other parts start from the usual form.
  await page.evaluate(() => localStorage.removeItem("libreconta-print"));
}
