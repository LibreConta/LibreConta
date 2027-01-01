// The empty row of "Adaug", the menu "Diverse", the self-invoice and a generated entry changed
// by hand, the receipt handed to a folder, the printed forms, the pages of maintenance, the
// declaration of beneficial owners, and two new companies: one changes its chart of accounts,
// one takes over another. What it adds to the books of May is deleted again.
import assert from "node:assert/strict";
import { mkdtemp, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

export default async ({ page, screen, go, title, row, fill, click, said, range, settled, asks, asked, shot, questions }) => {
  const dialog = page.locator("dialog.panel");
  const sheet = page.locator("body > .sheet");
  const cell = (text) => page.locator(`td:text-is("${text}")`);
  const open = async (menu, item, heading = item) => {
    await go(menu, item);
    await title(heading);
  };
  const firm = async (name) => {
    await open("Administrare", "Configurare societăți");
    await row(name).click();
    await click("Lucrez cu societatea selectată");
  };

  // "Adaug" opens a row under the others, and the record is typed in it.
  await title("Articole contabile");
  await click("Adaug");
  await screen.locator(".grid .form.inline").waitFor();
  await click("Renunț");
  await screen.locator(".form.inline").waitFor({ state: "detached" });

  const diverse = page.locator("nav > details").filter({ has: page.locator("summary", { hasText: /^Diverse$/ }) });
  await diverse.locator("> summary").click();
  assert.deepEqual((await diverse.locator("button").allTextContents()).map((t) => t.trim()), ["Comenzi", "Situație comenzi", "Contracte", "Cheltuieli / venituri în avans", "Import date", "Normare", "Diurne",
    "Situații manageriale", "Acționari", "Mașini", "e-Transport", "Declarația Intrastat", "Declarația 205, 101, 710", "Declarații ANAF", "e-Facturi", "Zilieri, drepturi de autor, arendă", "REGES", "Operare rapidă (POS)", "Raport fiscal Z", "Etichete"]);
  await diverse.locator("> summary").click();

  // A sale to the company's own tax code, and a plain sale.
  const commands = await mkdtemp(join(tmpdir(), "libreconta-bon-"));
  const answers = await mkdtemp(join(tmpdir(), "libreconta-raspuns-"));
  const made = await page.evaluate(async () => {
    const { app, book } = await import("/ui.js");
    const before = { options: app.options, fiscal: await book("GET", "/fiscal-settings") };
    app.options = { ...app.options, cash_register: "DATECS" };
    await book("PUT", "/company-options", app.options);
    return before;
  });
  // The folders of the interface program of the cash register.
  await open("Administrare", "Setări comerciale");
  // The Windows program under Wine sees the folders of this computer on Z:.
  const seen = (folder) => (process.env.WINE ? `Z:${folder.replaceAll("/", "\\")}` : folder);
  await fill({ command_folder: seen(commands), answer_folder: seen(answers) });
  await click("Salvez");
  await said("Setările au fost salvate");
  // The exchange differences have their own accounts beside the others.
  await open("Administrare", "Conturi automate");
  assert.equal(await screen.locator('.form [name="exchange_loss"]').inputValue(), "6651");
  assert.equal(await screen.locator('.form [name="exchange_gain"]').inputValue(), "7651");
  await click("Salvez");
  await said("Conturile automate au fost salvate");
  const sale = async (name, tax_code, number, date) => {
    const ids = await page.evaluate(async ({ name, tax_code, number, date }) => {
      const { book } = await import("/ui.js");
      const partner = await book("POST", "/customers", { name, tax_code, address: "Str. Probei 1", country: "RO" });
      const { id } = await book("POST", "/documents", { direction: "out", type: "", number, partner: partner.id, date });
      await book("POST", `/documents/${id}/lines`, { name: "Serviciu", unit: "buc", rate: "21", quantity: "1", price: "100", account: "704" });
      await book("POST", "/documents/validation", { ids: [id] });
      return { partner: partner.id, id };
    }, { name, tax_code, number, date });
    return ids;
  };
  const tax_code = await page.evaluate(async () => (await import("/ui.js")).app.firm.tax_code);
  const before = questions.length;
  const own = await sale("Autofactura Proba SRL", tax_code, "9101", "2026-05-05");
  // A code with a wrong check digit is asked about.
  if (questions.length > before) asked(/Cifra de control/);
  const plain = await sale("Client Proba small SRL", "", "9102", "2026-05-06");

  // Its entry collects the VAT on the taxes, and can be changed by hand.
  await open("Operații", "Articole contabile");
  await range("2026-05-01", "2026-05-31");
  const vat = screen.locator("tbody tr").filter({ has: cell("635") });
  await vat.filter({ has: cell("4427") }).filter({ hasText: "21.00" }).click();
  await click("Modific");
  await fill({ explanation: "Autofactura verificată" });
  await asks(() => click("Salvez"));
  asked(/Articolul este generat de program/);
  await said("Articolul a fost salvat");
  await vat.filter({ hasText: "de mână" }).waitFor();
  // So can one line of a compound entry that a document made.
  const line = screen.locator("tbody tr").filter({ has: cell("9102") }).filter({ has: cell("4427") });
  await line.click();
  await click("Modific");
  await fill({ explanation: "TVA verificată" });
  await asks(() => click("Salvez"));
  asked(/Articolul este generat de program/);
  await line.filter({ hasText: "de mână" }).waitFor();
  await shot("articol-modificat");

  // The receipt goes to the folder of the interface program; its answer is read back. The
  // answer has the name of the file, which is new each time.
  let receipt = "";
  await page.route("**/receipt-answer", async (route) => {
    receipt = (await readdir(commands)).find((name) => name.startsWith(`bon-${plain.id}-1-`));
    await writeFile(join(answers, receipt), "BONOK=1\r\n0042\r\n");
    await route.continue();
  });
  await open("Operații", "Ieșiri");
  await range("2026-05-01", "2026-05-31");
  await row("9102").click();
  await click("Bon fiscal (fișier)");
  // The letters of the ways to pay work by themselves.
  await page.locator("dialog.payment-way").waitFor();
  await page.keyboard.press("t");
  await said("Bon tipărit nr. 0042");
  asked(/trimis/);
  const printed_ = await readFile(join(commands, receipt), "utf8");
  assert.match(printed_, /Serviciu/);
  assert.match(printed_, /^P\^4\^/m, "paid with meal tickets");
  await page.unroute("**/receipt-answer");

  // A stored print form is offered to the e-invoice.
  await row("9102").click();
  await click("Tipărire factură");
  await dialog.getByRole("button", { name: "Configurare" }).click();
  await dialog.locator('[name="new_form"]').fill("Proba");
  await dialog.getByRole("button", { name: "Salvez formularul" }).click();
  await said("Formularul Proba a fost salvat");
  // The window opens again with the new form chosen.
  await dialog.locator('[name="form_name"] option:checked', { hasText: "Proba" }).waitFor({ state: "attached" });
  await dialog.getByRole("button", { name: "Renunț" }).click();
  await open("Operații", "e-Facturi");
  await click("Configurare");
  await screen.locator('[name="print_form"] option', { hasText: "Proba" }).waitFor({ state: "attached" });

  // The receipt on a preprinted form holds the values only.
  await page.evaluate(async (id) => {
    const { book } = await import("/ui.js");
    await book("POST", `/documents/${id}/payment`, { date: "2026-05-06", account: "5311", amount: "121", number: "77" });
  }, plain.id);
  await page.keyboard.press("F5");
  await title("Registru de casă");
  await range("2026-05-01", "2026-05-31");
  await screen.locator(".grid").first().locator("tbody tr", { hasText: "06.05.2026" }).click();
  await row("Client Proba small SRL").click();
  await click("Chitanță tipizată");
  await screen.locator("form.form").getByRole("button", { name: "Tipărire" }).click();
  await sheet.locator(".preprinted", { hasText: "Client Proba small SRL" }).waitFor({ state: "attached" });
  assert.match(await sheet.locator('.preprinted [data-field="sum"]').textContent(), /121\.00/);
  assert.equal(await sheet.locator('.preprinted [data-field="number"]').evaluate((node) => node.style.left), "105mm", "each value has its place");

  await page.keyboard.press("F6");
  await title("Jurnal de bancă");
  await range("2026-02-01", "2026-02-28");
  await screen.locator(".grid").first().locator("tbody tr", { hasText: "10.02.2026" }).click();
  await row("Furnizor Test SRL").click();
  await click("Ordin de plată");
  await fill({ payer_bic: "AAAAROBU", evidence: "2100000001" });
  await screen.locator("form.form").getByRole("button", { name: "Tipărire" }).click();
  await sheet.getByText("AAAAROBU").waitFor({ state: "attached" });
  await sheet.getByText("2100000001").waitFor({ state: "attached" });

  // Undoing the sale warns that the change by hand is lost. Then May is as before.
  const undo = (documents, partners) => page.evaluate(async ({ documents, partners }) => {
    const { book } = await import("/ui.js");
    for (const id of documents) {
      await book("POST", `/documents/${id}/devalidation`, { delete_payments: true });
      await book("DELETE", `/documents/${id}`);
    }
    for (const id of partners) await book("DELETE", `/customers/${id}`);
  }, { documents, partners });
  await asks(() => undo([own.id], [own.partner]));
  asked(/modificate de mână/);
  await asks(() => undo([plain.id], [plain.partner]));
  const both = questions.splice(-2).join("\n");
  assert.match(both, /are plăți sau încasări/);
  assert.match(both, /modificate de mână/);
  await page.evaluate(async ({ options, fiscal }) => {
    const { app, book } = await import("/ui.js");
    app.options = options;
    await book("PUT", "/company-options", options);
    await book("PUT", "/fiscal-settings", fiscal);
  }, made);
  await rm(commands, { recursive: true });
  await rm(answers, { recursive: true });

  // The declaration of beneficial owners on both forms.
  await open("Diverse", "Acționari", "Acționari");
  const owners = await page.evaluate(async () => (await (await import("/ui.js")).book("GET", "/shareholders")).length);
  if (!owners) {
    await click("Adaug");
    await fill({ name: "POPESCU", first_name: "ION", tax_code: "1800101221144", share: "100" });
    await click("Salvez");
    await said("Asociatul a fost salvat");
    asked(/nu este în lista de furnizori/);
  }
  await click("Declarație beneficiari reali - online");
  await screen.locator("h2", { hasText: "formular nr. 3a, fost 6A" }).waitFor();
  await fill({ court: "Cluj" });
  await click("Generează declarația");
  await sheet.getByText("DECLARAȚIE PRIVIND BENEFICIARII REALI").waitFor({ state: "attached" });
  await sheet.getByText("Formular nr. 3a").waitFor({ state: "attached" });
  assert.equal(await sheet.getByText("director/înlocuitor").count(), 0, "the online form is signed electronically");
  await click("Lista");
  await click("Declarație beneficiari reali - ghișeu");
  await screen.locator("h2", { hasText: "formular nr. 3, fost 6" }).waitFor();
  await click("Generează declarația");
  await sheet.getByText("director/înlocuitor").waitFor({ state: "attached" });
  await shot("beneficiari-reali");

  // The pages of maintenance, its checks and the command that only reads.
  await open("Administrare", "Întreținere BD", "Întreținerea bazei de date");
  for (const tab of ["Restaurare", "Modificare coduri", "General", "Mail", "Client-Server", "WEB", "Societate", "Verificare date"]) await click(tab);
  const found = {};
  for (const check of ["Verificare Intrări", "Verificare Ieșiri", "Corectitudine articole contabile", "Verificare Plan de conturi", "Verificare Imobilizări", "Verificare stocuri", "Verificare ID-uri"]) {
    await click(check);
    await settled();
    const lines = await screen.locator("ul li").allTextContents();
    if (lines.length) found[check] = lines;
    else await screen.locator("p", { hasText: "Nu s-au găsit probleme." }).waitFor();
  }
  if (Object.keys(found).length) console.log("data checks:", JSON.stringify(found));
  await click("Avansat");
  await screen.getByLabel("Comandă SQL").fill("SELECT symbol FROM account WHERE symbol = '401'");
  await click("Execută");
  await screen.locator("tbody tr", { hasText: "401" }).waitFor();
  await screen.getByLabel("Comandă SQL").fill("DELETE FROM account");
  await click("Execută");
  await said("comanda începe cu SELECT sau WITH");
  await shot("intretinere-avansat");

  await click("Salvare / Indexare");
  // The command is the main button, the repair that can lose data stands apart, and the last copy is told.
  assert.equal(await screen.locator(".saving button.main", { hasText: "Pornesc salvarea și reindexarea" }).count(), 1);
  assert.equal(await screen.locator('.saving .danger [name="force"]').count(), 1);
  assert.match(await screen.locator(".last-copy").textContent(), /^(Ultima copie salvată: \d\d\.\d\d\.\d{4} \d\d:\d\d, în folderul „salv_bd\/\d+”|Nu există încă nicio copie salvată)/);
  await screen.getByRole("checkbox", { name: /Forțare reparare/ }).check();
  await asks(() => click("Pornesc salvarea și reindexarea"));
  asked(/Repararea forțată/);
  await screen.locator("p", { hasText: "Baza de date nu era stricată" }).waitFor();
  await said(/^Salvat: /);
  assert.match(await screen.locator(".last-copy").textContent(), /^Ultima copie salvată: \d\d\.\d\d\.\d{4} \d\d:\d\d, în folderul „salv_bd\/\d+” din folderul de date al programului\.$/);

  // A new company: its menu is closed, and its chart follows the accounting type.
  const create = async (name, tax_code) => {
    await open("Administrare", "Configurare societăți");
    await click("Adaug");
    await fill({ name, tax_code });
    await click("Salvez");
    await title("Preluare date contabile");
  };
  await create("Asociația Proba small", "10004");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  assert.equal(await page.locator("nav button", { hasText: /^Articole contabile$/ }).isDisabled(), true, "closed before the takeover");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  await open("Administrare", "Informații generale");
  await screen.locator('.form [name="accounting_type"]').selectOption("nonprofit");
  await asks(() => click("Salvez"));
  await screen.locator(".chart-change", { hasText: "Venituri din cotizațiile" }).waitFor();
  asked(/Planul de conturi se actualizează/);
  asked(/Actualizați acum planul de conturi/);
  await click("Actualizare");
  await said("Planul de conturi este deja cel al tipului de contabilitate");
  await shot("plan-nonprofit");

  // One company takes over the balances of another at the start of a year.
  const month = async (value) => {
    await screen.locator('input[name="month"]').fill(value);
    await screen.locator('input[name="month"]').press("Tab");
    await settled();
  };
  const account = (symbol) => screen.locator("tbody tr").filter({ has: cell(symbol) });
  await create("Sursa Proba small", "30001");
  await month("2026-01");
  for (const [symbol, side] of [["5121", "di"], ["1012", "ci"]]) {
    await account(symbol).click();
    await click("Modific");
    await fill({ [side]: "700" });
    await click("Salvez");
    await account(symbol).filter({ hasText: "700.00" }).waitFor();
  }
  await click("Validare");
  await title("Articole contabile");
  await create("Preluare Proba small", "20008");
  await month("2027-01");
  await click("Preluare automată");
  await screen.locator("tbody tr").filter({ has: cell("Sursa Proba small") }).getByRole("checkbox").check();
  await asks(() => click("Transfer firma selectată"));
  asked(/Se preiau din societatea/);
  await said("Datele au fost preluate");
  await account("5121").filter({ hasText: "700.00" }).waitFor();
  await shot("preluare-din-societate");

  await firm("Exemplu SRL");
  await title("Articole contabile");
};
