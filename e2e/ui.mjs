// Runs the accountant's path in a real browser:
//   LIBRECONTA_URL=http://127.0.0.1:7340 PLAYWRIGHT=/path/to/playwright-core node e2e/ui.mjs
// The program must be started on an empty data folder, with LIBRECONTA_SETUP_CODE=cod-pentru-test.
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT ?? "playwright-core");
const shots = process.env.SHOTS;
const browser = await chromium.launch();
const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: "ro-RO" })).newPage();
// The offer to get DUKIntegrator from ANAF has a part of its own; elsewhere it is declined.
await page.addLocatorHandler(page.locator("dialog.offer"), (offer) => offer.getByRole("button", { name: "Nu acum" }).click());
const problems = [];
page.on("pageerror", (e) => problems.push(`${e.message} ${e.stack?.split("\n").slice(1, 3).join(" ").trim()}`));
// A row can be deleted while its attached files are asked for.
page.on("console", (m) => { if (m.type() === "error" && !/\b(409|422)\b/.test(m.text()) && !/\/attachments\//.test(m.location().url)) problems.push(`${m.text()} ${m.location().url ?? ""}`); });
let pending = 0;
page.on("request", () => { pending += 1; });
for (const end of ["requestfinished", "requestfailed"]) page.on(end, () => { pending -= 1; });
const questions = [];
let answer = true;
page.on("dialog", async (d) => { questions.push(d.message()); await (answer ? d.accept() : d.dismiss()); });
const asked = (pattern) => assert.match(questions.pop() ?? "no question", pattern);
// The program's own question dialog is answered the same way as the browser's.
const byHand = /Ștergeți și plățile|diferă de prețul din Articole/;
// Partners are typed here with a name alone. That question is noted only when it gets a no.
const routine = /394 și 406/;
await page.exposeFunction("answerQuestion", (message) => {
  if (byHand.test(message)) return null;
  if (answer && routine.test(message)) return true;
  questions.push(message);
  return answer;
});
await page.addInitScript(() => new MutationObserver(() => {
  for (const dialog of document.querySelectorAll("dialog.question:not([data-seen], .payment-way)")) {
    dialog.dataset.seen = "1";
    window.answerQuestion(dialog.querySelector("p").textContent).then((yes) => yes !== null && dialog.querySelector(`[data-answer="${yes ? "yes" : "no"}"]`).click());
  }
}).observe(document, { childList: true, subtree: true }));
const asks = async (work) => {
  const before = questions.length;
  await work();
  for (const end = Date.now() + 15000; questions.length === before; ) {
    if (Date.now() > end) throw new Error("no question was asked");
    await page.waitForTimeout(20);
  }
  await page.locator("dialog.question").waitFor({ state: "detached" });
};
/** The first start sets the ADMIN password; later the same form logs a user in. */
const login = async (name, password) => {
  const gate = page.locator("dialog.gate");
  await gate.waitFor();
  if (name) await gate.locator('[name="name"]').fill(name);
  const code = gate.locator('[name="code"]');
  if (await code.count()) await code.fill(process.env.LIBRECONTA_SETUP_CODE ?? "cod-pentru-test");
  await gate.locator('[name="password"]').fill(password);
  if (await gate.locator('[name="repeat"]').count()) await gate.locator('[name="repeat"]').fill(password);
  await gate.locator('button[type="submit"]').click();
  await gate.waitFor({ state: "detached" });
  // With companies there, the first window lists them; from it the list of settings opens.
  const first = page.locator("dialog.choose");
  await first.or(page.locator("#screen")).first().waitFor();
  if (await first.count()) await first.getByRole("button", { name: "Configurare societăți" }).click();
};

// The filters over the lists stay open, as after a click on ">>".
await page.addInitScript(() => localStorage.setItem("libreconta.filters", JSON.stringify({ "*": true })));
// Every button stands in sight and the reports start on the interval, as with these
// preferences. `places.mjs` goes through what a new user meets.
await page.addInitScript(() => localStorage.setItem("libreconta.general", JSON.stringify({ buttons: true, interval: true, print_window: false, ...JSON.parse(localStorage.getItem("libreconta.general") ?? "{}") })));

/** The window in front. */
const screen = page.locator("#screen");
/** Opens a screen from the menu, also when it stands in a menu inside the named one. */
const go = async (menu, item) => {
  await settled();
  const entry = page.locator("#menu button", { hasText: new RegExp(`^${item}$`) });
  await entry.evaluate((node) => { for (let d = node.closest("details"); d; d = d.parentElement.closest("details")) d.open = true; });
  await entry.click();
  // The balance first asks what it shows.
  if (item === "Balanțe") await page.locator("dialog[open]").getByRole("button", { name: "Accept" }).click();
};
/** Waits until the screen has everything it asked the server for. */
// No request is open, none follows the last one, and the page has drawn the answer. One quiet
// moment is not enough: between two requests of a screen there is one too.
const drawn = () => new Promise((done) => requestAnimationFrame(() => setTimeout(done)));
const settled = async () => {
  for (let quiet = 0; quiet < 3; quiet = pending > 0 ? 0 : quiet + 1) {
    await page.waitForTimeout(20);
    await page.evaluate(drawn);
  }
};
/** The parts work in the month that the books have reached; the program itself starts wider. */
const inMonth = () => page.evaluate(async () => {
  const { app, hooks, iso } = await import("/ui.js");
  if (!app.closing) return;
  const [y, m] = app.closing.month.split("-").map(Number);
  app.from = `${app.closing.month}-01`;
  app.to = iso(new Date(y, m, 0));
  hooks.entered?.();
});
const fill = async (values, root = screen.locator(".form").first()) => {
  await settled();
  for (const [name, value] of Object.entries(values)) {
    // A free name is typed over the list of articles that shares its column.
    const behind = root.locator(`.cell.behind [name="${name}"]`);
    if (await behind.count()) {
      const list = root.locator('.combo[data-for="item"]');
      await list.fill(value);
      await list.press("Tab");
    } else await root.locator(`[name="${name}"]`).fill(value);
  }
};
const title = async (text) => {
  await screen.locator("h1", { hasText: text }).waitFor();
  await settled();
};
const row = (text) => screen.locator("tbody tr", { hasText: text }).first();
const shot = async (name) => { if (shots) await page.screenshot({ path: `${shots}/${name}.png` }); };

try {
  await page.goto(process.env.LIBRECONTA_URL ?? "http://127.0.0.1:7340");
  // The first start asks about SAGA C; this test begins with a new company.
  answer = false;
  await asks(() => login(null, "parola-de-test"));
  asked(/Ați lucrat până acum în SAGA C/);
  answer = true;
  await title("Configurare societăți");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  assert.equal(await page.locator("nav button", { hasText: "Articole contabile" }).isDisabled(), true, "menu is locked before the opening is validated");
  await page.keyboard.press("Escape");

  await page.keyboard.press("Alt+a");
  await fill({ name: "Exemplu SRL", tax_code: "RO1234" });
  assert.equal(await screen.locator('[name="tax_code"]').inputValue(), "1234", "the tax code keeps only digits");
  answer = false;
  await asks(() => page.keyboard.press("Alt+s"));
  asked(/Cifra de control/);
  assert.equal(await screen.locator('[name="name"]').inputValue(), "Exemplu SRL", "a refused question keeps the form");
  answer = true;
  await page.keyboard.press("Alt+s");
  await title("Preluare date contabile");
  asked(/Cifra de control/);
  await screen.locator('input[name="month"]').fill("2026-01");
  await screen.locator('input[name="month"]').press("Tab");
  await settled();

  for (const [account, side, value] of [["5121", "d", "1.500,50"], ["1012", "c", "1500,50"]]) {
    await screen.locator("tbody tr").filter({ has: page.locator(`td:text-is("${account}")`) }).click();
    await screen.getByRole("button", { name: "Modific" }).click();
    assert.equal(await screen.locator('[name="dp"]').getAttribute("readonly"), "", "a January start has no separate prior sums");
    await fill({ [`${side}i`]: value });
    await screen.getByRole("button", { name: "Salvez" }).click();
    const saved = screen.locator("tbody tr").filter({ has: page.locator(`td:text-is("${account}")`) }).filter({ hasText: "1 500.50" });
    await saved.waitFor();
    const cells = await saved.locator("td").allTextContents();
    assert.equal(cells.filter((c) => c === "1\u00a0500.50").length, 3, "initial, prior and balance columns");
    await settled();
  }
  await screen.getByRole("button", { name: "Validare", exact: true }).click();
  await title("Articole contabile");
  assert.match(await page.locator("#interval").textContent(), /31\.12\.9999\)$/, "the interval has no end, as in the reference program");
  await inMonth();
  await go("Operații", "Articole contabile");

  const add = async (values) => {
    // A click on a screen that is still being drawn again is lost with it.
    await settled();
    await screen.getByRole("button", { name: "Adaug" }).click();
    await fill(values);
  };
  await add({ date: "2026-01-05", document: "F 1", debit: "%", credit: "401" });
  await screen.locator('[name="credit"]').press("Tab");
  assert.equal(await screen.locator('[name="explanation"]').inputValue(), "Furnizori", "the explanation is the account name");
  await screen.locator('[name="amount"]').press("Control+Enter");
  await screen.locator('[data-line="account"]').nth(0).fill("371");
  await screen.locator('[data-line="amount"]').nth(0).fill("1.000");
  await screen.locator('[data-line="amount"]').nth(0).press("Control+Enter");
  await screen.locator('[data-line="account"]').nth(1).fill("4426");
  await screen.locator('[data-line="amount"]').nth(1).fill("210");
  await page.keyboard.press("Alt+e");
  assert.equal(await screen.locator('[name="amount"]').inputValue(), "1210.00", "Egalizare sums the lines");
  await shot("articol-compus");
  await page.keyboard.press("Alt+s");
  await row("1 210.00").waitFor();
  asked(/4426 este cont de TVA/);
  // Debit, credit, sum and, after the three columns of the currency, the explanation.
  const compound = await screen.locator("tbody tr").evaluateAll((rows) => rows.map((tr) => [2, 3, 4, 8].map((at) => tr.cells[at].textContent.replace("\u00a0", " "))));
  assert.deepEqual(compound, [["%", "401", "1 210.00", "Furnizori"], ["371", "", "1 000.00", "Mărfuri"], ["4426", "", "210.00", "TVA deductibilă"]]);

  for (const [document, debit, credit, amount] of [["F 2", "4111", "707", "1500"], ["F 2", "4111", "4427", "315"], ["D 1", "607", "371", "1000"]]) {
    await add({ date: "2026-01-20", document, debit, credit, amount });
    await page.keyboard.press("Alt+s");
    await screen.locator("tbody tr").filter({ hasText: debit }).filter({ hasText: credit }).first().waitFor();
  }
  await add({ date: "2026-01-21", document: "X", debit: "628", credit: "401", amount: "1234.567" });
  await page.keyboard.press("Alt+s");
  await page.locator("#message .error", { hasText: /^Suma „1234.567” nu este validă$/ }).waitFor();
  await screen.getByRole("button", { name: "Renunț" }).click();
  await shot("articole");

  await go("Situații", "Balanțe");
  await title("Balanța de verificare de la 01.01.2026 până la 31.01.2026");
  const pairs = await screen.locator("tr.groups th").allTextContents();
  assert.deepEqual(pairs, ["", "Solduri inițiale an", "Sume precedente", "Rulaje perioadă", "Sume totale", "Solduri finale"]);
  const fits = await screen.locator(".grid").evaluate((g) => g.scrollWidth <= g.clientWidth);
  assert.equal(fits, true, "all balance columns fit on a 1280 pixel screen");
  assert.equal(await page.locator("#message .error").count(), 0, "old errors are cleared");
  await shot("balanta");
  await screen.getByRole("button", { name: "Opțiuni" }).click();
  const options = page.locator("dialog[open]");
  await options.locator('[name="opening"]').check();
  await options.locator('[name="year"]').check();
  await options.getByRole("button", { name: "Accept" }).click();
  await screen.locator("tr.groups th", { hasText: "Total rulaje" }).waitFor();
  assert.equal(await screen.locator("tr.groups th").count(), 8);

  await go("Situații", "Fișe conturi");
  await screen.locator('[name="account"]').fill("4111");
  await screen.locator('[name="account"]').press("Tab");
  await screen.locator(".card .named", { hasText: "Clienți" }).waitFor();
  await screen.locator(".narrow output", { hasText: /^1\s815\.00 D$/ }).waitFor();
  await shot("fisa-contului");

  await go("Operații", "Închidere lună");
  await title("Închidere lună Ianuarie 2026");
  const lock = screen.getByRole("button", { name: "Validare închidere lună", exact: true });
  assert.equal(await lock.isDisabled(), true, "the month closes only after both steps");
  // VAT, depreciation (nothing to book yet) and income and expenses.
  for (const n of [0, 1, 2]) {
    await screen.getByRole("button", { name: "Validez", exact: true }).nth(n).click();
    await screen.locator("small", { hasText: /^Validat$/ }).nth(n).waitFor();
  }
  await screen.getByRole("button", { name: "N.C." }).nth(2).click();
  await screen.locator("h2", { hasText: "Nota contabilă" }).waitFor();
  assert.equal(await screen.locator("tbody tr").count(), 4, "two compound entries with one line each");
  await row("Închidere luna Ianuarie 2026").waitFor();
  await shot("inchidere");

  await go("Operații", "Articole contabile");
  await add({ date: "2026-01-31", document: "T 1", debit: "628", credit: "401", amount: "50" });
  await page.keyboard.press("Alt+s");
  await row("T 1").waitFor();
  await go("Operații", "Închidere lună");
  await lock.click();
  await title("Închidere lună Februarie 2026");
  asked(/solduri pe conturile 628/);

  await screen.getByRole("button", { name: "Devalidare închidere lună: ianuarie 2026" }).click();
  await title("Închidere lună Ianuarie 2026");
  await screen.getByRole("button", { name: "Devalidez" }).nth(0).click();
  await screen.locator("small", { hasText: "De validat" }).first().waitFor();
  assert.equal(await screen.locator("small", { hasText: /^Validat$/ }).count(), 2, "VAT can be undone before the result");

  await go("Situații", "Balanțe");
  const profit = screen.locator("tbody tr").filter({ has: page.locator('td:text-is("121")') });
  await profit.waitFor();
  const cells = await profit.locator("td").allTextContents();
  assert.equal(cells.at(-1), "500.00", "account 121 holds the profit");
  for (const [item, heading] of [["Carte mare", "Cartea Mare"], ["Registru jurnal", "Registru jurnal"], ["Registru inventar", "Registru inventar"]]) {
    await go("Situații", item);
    await title(heading);
    // Cartea Mare opens on one account; the table of all accounts is its second view.
    if (item === "Carte mare") {
      await screen.getByRole("button", { name: "Toate conturile, pe luni" }).click();
      await screen.locator('th:text-is("Conturi corespondente")').waitFor();
    }
    assert.ok((await screen.locator("tbody tr").count()) > 2, `${item} has rows`);
  }
  await go("Fișiere", "Plan conturi");
  await title("Plan conturi");
  await screen.locator('input[type="search"]').fill("Mărfuri aflate");
  await screen.locator('tr[aria-selected="true"]', { hasText: "357" }).waitFor();
  await go("Administrare", "Setări diverse");
  await title("Setări diverse");
  await go("Administrare", "Jurnal operare");
  await row("ADMIN").waitFor();

  await page.keyboard.press("F11");
  await title("Furnizori");
  await screen.getByRole("button", { name: "Adaug" }).click();
  await screen.locator('[name="name"]').waitFor();
  assert.equal(await screen.locator('[name="account"]').inputValue(), "401.00001", "the analytic follows the code");
  await fill({ name: "Furnizor Test SRL", tax_code: "RO1234" });
  answer = false;
  await asks(() => page.keyboard.press("Alt+s"));
  asked(/394 și 406/);
  await fill({ address: "Str. Probei 1" });
  await asks(() => page.keyboard.press("Alt+s"));
  asked(/Cifra de control a codului fiscal RO1234/);
  assert.equal(await screen.locator("tbody tr").count(), 0, "a refused question saves nothing");
  answer = true;
  await fill({ tax_code: "RO1235" });
  await page.keyboard.press("Alt+s");
  await row("401.00001").waitFor();
  await shot("furnizori");
  await go("Fișiere", "Plan conturi");
  await title("Plan conturi");
  await screen.locator('input[type="search"]').fill("401.00001");
  await screen.locator('tr[aria-selected="true"]', { hasText: "Furnizor Test SRL" }).waitFor();

  // February: a purchase, a sale, their money and the return.
  const said = (text) => page.locator("#message p", { hasText: text }).waitFor();
  const click = async (name) => {
    await settled();
    // The dots of a button that opens a window are not part of its name.
    const exact = new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(\\.\\.\\.)?$`);
    await screen.getByRole("button", { name: exact }).click();
    // A company that is chosen shows an empty desktop. The parts go on from the entries.
    if (name === "Lucrez cu societatea selectată") {
      await page.locator(".window").first().waitFor({ state: "detached" });
      await settled();
      await inMonth();
      if (await page.locator("#menu button", { hasText: /^Articole contabile$/ }).isEnabled()) await go("Operații", "Articole contabile");
    }
    await settled();
  };
  const pick = async (name, label) => {
    await settled();
    await screen.locator(`.form [name="${name}"]`).selectOption({ label });
  };
  const cellOf = async (heading, text, table = screen.locator(".grid").first()) => {
    const headings = await table.locator("thead th").allTextContents();
    const cells = await table.locator("tbody tr", { hasText: text }).first().locator("td").allTextContents();
    return cells[headings.indexOf(heading)].replaceAll("\u00a0", " ");
  };
  const february = async () => {
    await screen.locator('.bar [name="to"]').fill("2026-02-28");
    await screen.locator('.bar [name="from"]').fill("2026-02-01");
    await screen.locator('.bar [name="from"][value="2026-02-01"]').waitFor();
    // Each of the two changes reloads the screen. Wait for both before using it.
    await settled();
  };
  const amounts = (total) => page.waitForFunction((t) => document.querySelector('#screen .form [name="total"]').value === t, total);

  await page.keyboard.press("F12");
  await title("Clienți");
  await click("Adaug");
  await fill({ name: "Client Test SRL", tax_code: "RO1243" });
  await page.keyboard.press("Alt+s");
  await row("4111.00001").waitFor();
  // Without an address the partner is asked about.

  await page.keyboard.press("F3");
  await title("Intrări");
  await february();
  await click("Adaug");
  await fill({ number: "FF 10" });
  await pick("partner", "00001 Furnizor Test SRL");
  await fill({ date: "2026-02-05" });
  await click("Salvez");
  await said("Documentul FF 10 a fost salvat");
  await click("Adaug linie");
  await fill({ name: "MOTORINA", unit: "LITRI", quantity: "1", account: "6022" });
  await fill({ price: "200" });
  await screen.locator('.form [name="price"]').press("Tab");
  await screen.locator('.form [name="deductibility"]').selectOption("N50");
  await amounts("242.00");
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Total", "FF 10"), "242.00");
  assert.equal(await cellOf("Neachitat", "FF 10"), "", "nothing is owed before validation");
  await click("Validez");
  await said(/^Validat$/);
  assert.equal(await cellOf("Neachitat", "FF 10"), "242.00");
  assert.equal(await screen.getByRole("button", { name: "Modific", exact: true }).isDisabled(), true, "a validated purchase is locked");

  await click("Plată");
  assert.equal(await screen.locator('.form [name="amount"]').inputValue(), "242.00");
  await fill({ account: "5121", amount: "100", number: "OP1", date: "2026-02-10" });
  await click("Salvez");
  await said("Înregistrat");
  assert.equal(await cellOf("Neachitat", "FF 10"), "142.00");
  await shot("intrari");

  await click("Devalidez");
  const dialog = page.locator("dialog.question", { hasText: byHand });
  await dialog.waitFor();
  asked(/OP1, 100\.00, contul 5121/);
  assert.match(await dialog.innerText(), /Ștergeți și plățile/);
  assert.equal(await dialog.getByRole("button", { name: "Nu" }).evaluate((b) => b === document.activeElement), true, "No is preselected");
  await page.keyboard.press("Enter");
  await screen.getByRole("button", { name: "Adaug linie" }).and(screen.locator(":enabled")).waitFor();
  assert.equal(await cellOf("Validat", "FF 10"), "");
  // The payments of a document stand beside the list, behind "Detalii".
  await click("Detalii");
  await screen.locator(".details h2", { hasText: "Plăți FF 10" }).waitFor();
  assert.equal(await screen.locator(".details .sum").textContent(), "100.00");
  await click("Listă");
  await click("Validez");
  await said(/^Validat$/);
  assert.equal(await cellOf("Neachitat", "FF 10"), "142.00", "the payment stayed linked");
  await click("N.C.");
  await row("TVA nedeductibil 50% Furnizor Test SRL").waitFor();

  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await february();
  await row("OP1").click();
  await click("Șterg");
  await said(/aparține documentului FF 10/);
  asked(/Ștergeți articolul/);

  await page.keyboard.press("F4");
  await title("Ieșiri");
  await click("Adaug");
  await pick("partner", "00001 Client Test SRL");
  await fill({ date: "2026-02-12" });
  await click("Salvez");
  await said("Documentul 1 a fost salvat");
  await click("Adaug linie");
  await fill({ name: "MARFA X", quantity: "10", account: "707" });
  await fill({ price: "25.55" });
  await screen.locator('.form [name="price"]').press("Tab");
  await amounts("309.16");
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Validez");
  await said(/^Validat$/);
  await click("Încasare");
  const receipt = await screen.locator(".form").first().evaluate((f) => ["account", "amount", "number", "date"].map((n) => f.querySelector(`[name="${n}"]`).value));
  assert.deepEqual(receipt, ["5311", "309.16", "1", "2026-02-12"]);
  await click("Salvez");
  await said("Înregistrat");
  assert.equal(await cellOf("Neachitat", "Client Test"), "", "nothing left to collect");
  await click("Modific");
  assert.equal(await screen.locator('.form [name="due"]').isEnabled(), true, "the due date of a validated sale can change");
  assert.equal(await screen.locator('.form [name="number"]').isDisabled(), true);
  await fill({ due: "2026-03-01" });
  await click("Salvez");
  await said("Documentul 1 a fost salvat");
  assert.equal(await cellOf("Scadent", "Client Test"), "01.03.2026");

  await page.keyboard.press("F5");
  await title("Registru de casă");
  await row("12.02.2026").waitFor();
  assert.equal(await cellOf("Încasări", "12.02.2026"), "309.16");
  await row("Încas. Client Test SRL nr.: 1").waitFor();
  await page.keyboard.press("F6");
  await title("Jurnal de bancă");
  await click("Adaug linie");
  await fill({ date: "2026-02-20", number: "OP2" });
  await screen.locator('.form [name="debit"]').fill("401");
  await screen.locator('.form [name="debit"]').press("Tab");
  assert.equal(await screen.locator('.form [name="credit"]').inputValue(), "5121", "the register account is filled in");
  await pick("partner", "00001 Furnizor Test SRL");
  await fill({ amount: "42" });
  await screen.getByRole("checkbox", { name: "Integral FF 10" }).check();
  await screen.locator("p", { hasText: /Suma stinsă: 42\.00 \| Suma rămasă: 0\.00/ }).waitFor();
  await shot("banca");
  await click("Salvez");
  await said("Linia a fost salvată");
  await row("Achit. Furnizor Test SRL nr.: FF 10").waitFor();
  await go("Operații", "Deconturi");
  await title("Deconturi");

  await go("Situații", "Situație furnizori");
  await title("Situație furnizori");
  assert.equal(await cellOf("Neachitat la zi", "Furnizor Test SRL"), "100.00");
  await go("Situații", "Situație clienți");
  await title("Situație clienți");

  await go("Situații", "Jurnale de cumpărări / vânzări");
  await title("Jurnale de cumpărări / vânzări");
  await row("2-3").waitFor();
  await click("Jurnal de vânzări");
  await row("309.16").waitFor();
  await click("Decont 300");
  await click("Actualizare date");
  await screen.locator("p.bad", { hasText: "TVA-ul lunii nu este închis" }).waitFor();
  // Every row of the form stands; the account and the name come before its number.
  const return300 = await screen.locator(".grid").first().locator("tbody tr")
    .evaluateAll((rows) => rows.map((tr) => [...tr.cells].slice(2).map((td) => td.textContent)).filter(([, base, vat]) => base || vat));
  assert.deepEqual(return300, [["9", "256", "54"], ["19", "256", "54"], ["24", "200", "42"], ["30", "200", "42"],
    ["31", "", "21"], ["35", "", "21"], ["37", "", "33"], ["40", "", "33"], ["44", "", "33"]]);
  await shot("decont");

  // A sale of an item: the typed price is asked about, and a stocked item needs a warehouse.
  await page.keyboard.press("F9");
  await title("Articole");
  await click("Adaug");
  await fill({ name: "Carte", unit: "buc" });
  await fill({ price: "10" });
  await click("Salvez");
  await row("Carte").waitFor();
  await page.keyboard.press("F4");
  await title("Ieșiri");
  await click("Adaug");
  await pick("partner", "00001 Client Test SRL");
  await fill({ date: "2026-02-13" });
  await click("Salvez");
  await said("Documentul 2 a fost salvat");
  await click("Adaug linie");
  await pick("item_type", "01 Mărfuri");
  await pick("item", "00000001 Carte");
  assert.equal(await screen.locator('.form [name="price"]').inputValue(), "10.00", "the price of the item");
  assert.equal(await screen.locator('.form [name="account"]').inputValue(), "707");
  await fill({ price: "12" });
  await screen.locator('.form [name="price"]').press("Tab");
  await amounts("14.52");
  await click("Salvez");
  await dialog.waitFor();
  assert.match(await dialog.innerText(), /diferă de prețul din Articole/);
  await page.keyboard.press("Enter");
  await said("Linia a fost salvată");
  await screen.locator("tbody tr", { hasText: "Carte" }).filter({ hasText: "14.52" }).waitFor();
  await click("Validez");
  await said(/Carte: alegeți gestiunea\s+Validarea nu s-a efectuat/);
  await shot("iesiri");

  // Stock: a receipt, the same sale from a warehouse with its markup, the stock step and the report.
  await go("Fișiere", "Gestiuni");
  await title("Gestiuni");
  await click("Adaug");
  await fill({ name: "DEPOZIT" });
  await click("Salvez");
  await row("DEPOZIT").waitFor();
  await page.keyboard.press("F3");
  await title("Intrări");
  await february();
  await click("Adaug");
  await fill({ number: "FF 20" });
  await pick("partner", "00001 Furnizor Test SRL");
  await fill({ date: "2026-02-12" });
  await click("Salvez");
  await said("Documentul FF 20 a fost salvat");
  await click("Adaug linie");
  await pick("item_type", "01 Mărfuri");
  await pick("warehouse", "0001 DEPOZIT");
  await pick("item", "00000001 Carte");
  await fill({ quantity: "10" });
  await fill({ price: "8" });
  await screen.locator('.form [name="price"]').press("Tab");
  await amounts("96.80");
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Validez");
  await said(/^Validat$/);

  await page.keyboard.press("F4");
  await title("Ieșiri");
  await row("13.02.2026").click();
  await screen.locator("tbody tr", { hasText: "Carte" }).filter({ hasText: "14.52" }).click();
  await click("Modific linia");
  await pick("warehouse", "0001 DEPOZIT");
  await click("Salvez");
  await dialog.waitFor();
  await page.keyboard.press("Enter");
  await said("Linia a fost salvată");
  await click("Validez");
  await said(/^Validat$/);
  assert.equal(await cellOf("Adaos", "13.02.2026"), "4.00", "markup on the header");
  assert.equal(await cellOf("Adaos", "Carte", screen.locator(".grid").last()), "4.00", "markup on the line");
  await shot("adaos");

  await page.keyboard.press("F9");
  await title("Articole");
  assert.equal(await cellOf("Stoc curent", "Carte"), "9.000");
  assert.equal(await row("Carte").locator('td[title]').getAttribute("title"), "DEPOZIT: 9");

  await go("Operații", "Închidere lună");
  await title("Închidere lună Ianuarie 2026");
  const stockStep = screen.locator(".steps > div", { hasText: "aferente stocurilor" });
  const validateStep = async (step) => {
    await step.getByRole("button", { name: "Validez", exact: true }).click();
    await step.locator("small", { hasText: /^Validat$/ }).waitFor();
  };
  // The costs come before the result, so the result is undone first and closed again after.
  const resultStep = screen.locator(".steps > div", { hasText: "Închidere conturi de cheltuieli" });
  await stockStep.getByRole("button", { name: "Validez", exact: true }).click();
  await said("Devalidați mai întâi operația");
  await resultStep.getByRole("button", { name: "Devalidez" }).click();
  await resultStep.locator("small", { hasText: /^De validat$/ }).waitFor();
  await validateStep(stockStep);
  await validateStep(screen.locator(".steps > div", { hasText: "Închidere TVA" }));
  await validateStep(resultStep);
  await lock.click();
  await title("Închidere lună Februarie 2026");
  await validateStep(stockStep);
  await stockStep.getByRole("button", { name: "N.C." }).click();
  await row("Ieșire - Client Test SRL").waitFor();
  const booked = await row("Ieșire - Client Test SRL").locator("td").allTextContents();
  assert.deepEqual(booked.slice(2, 5), ["607", "371", "8.00"]);
  await shot("inchidere-stocuri");

  await go("Situații", "Situație stocuri");
  await title("Situație stocuri");
  assert.equal(await cellOf("Stoc final", "Carte"), "9.000");
  assert.equal(await cellOf("Sold final", "Carte"), "72.00");
  await shot("situatie-stocuri");

  // Every other stock screen opens without an error.
  for (const item of ["Transferuri", "Bonuri de consum", "Producție"]) {
    await go("Operații", item);
    await title(item);
  }
  for (const [item, heading] of [["Inventariere", "Inventariere"], ["Dare în folosință ob. inv.", "Dare în folosință"], ["Dezmembrări", "Dezmembrări"],
    ["Operații speciale", "Operații speciale"], ["Reglări descărcare", "Reglări descărcare"]]) {
    await page.locator("nav > details > summary", { hasText: "Operații" }).click();
    await page.locator("nav details.sub > summary", { hasText: "Alte operații cu stocuri" }).click();
    await page.locator("nav button", { hasText: new RegExp(`^${item.replaceAll(".", "\\.")}$`) }).click();
    await title(heading);
  }
  // The last of them: one button makes the adjustments of every warehouse.
  await click("Reglare automată la toate articolele");
  await click("Salvez");
  await said("Nu este nimic de reglat");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  await page.locator("nav details.sub > summary", { hasText: "Alte operații cu stocuri" }).click();
  assert.equal(await page.locator("nav button", { hasText: /^Schimbare preț de vânzare$/ }).count(), 0, "no warehouse is kept at sale price");
  await page.keyboard.press("Escape");
  await go("Administrare", "Preluare stocuri inițiale");
  await title("Preluare stocuri inițiale");
  for (const item of ["Fișe articole", "Situație aprovizionări", "Situație vânzări", "Situație consumuri", "Situație obiecte inventar", "Situație producție", "Raport de gestiune"]) {
    await go("Situații", item);
    await title(item);
  }
  assert.equal(await page.locator("#message .error").count(), 0, "the stock screens show no error");
  await go("Situații", "Fișe articole");
  await screen.locator('[name="running"]').check();
  await screen.locator("th", { hasText: "Sold" }).waitFor();
  assert.equal(await cellOf("Stoc", "Ieșire - Client Test SRL"), "9.000");

  // A consumption voucher, typed on its screen.
  await go("Fișiere", "Articole");
  await title("Articole");
  await click("Adaug");
  await fill({ name: "Surub", unit: "buc" });
  await pick("item_type", "15 Piese de schimb");
  await click("Salvez");
  await row("Surub").waitFor();
  await go("Operații", "Bonuri de consum");
  await title("Bonuri de consum");
  await click("Adaug");
  await fill({ date: "2026-02-14" });
  await click("Salvez");
  await said("Documentul 1 a fost salvat");
  await click("Adaug linie");
  await pick("item", "00000002 Surub");
  await fill({ quantity: "2" });
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Validez");
  await said(/sunt validate pentru luna Februarie 2026/);
  await go("Operații", "Închidere lună");
  await stockStep.getByRole("button", { name: "Devalidez" }).click();
  await stockStep.locator("small", { hasText: "De validat" }).waitFor();
  await go("Operații", "Bonuri de consum");
  await row("14.02.2026").click();
  await click("Validez");
  await said(/Surub: stoc insuficient/);
  asked(/Stocul devine negativ/);
  await click("N.C.");
  await screen.locator("h2", { hasText: "Nota contabilă" }).waitFor();
  await shot("bon-consum");

  // Payroll: the company needs a county, one employee, the payroll of February with its
  // entries, the payment of the net pay and the amounts of declaration 112.
  await go("Fișiere", "Salariați");
  await title("Salariați");
  await click("Adaug");
  await fill({ name: "POPESCU", first_name: "ION", hired: "2026-02-01", salary: "5000", contract_number: "1", cnp: "1850315120011" });
  await click("Salvez");
  await said(/Completați județul/);
  // Leaving the unsaved employee asks first; "No" throws the form away.
  answer = false;
  await asks(() => page.keyboard.press("Escape"));
  asked(/păstrarea modificărilor/);
  answer = true;
  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  await row("Exemplu SRL").click();
  await click("Modific");
  await fill({ county: "CLUJ" });
  await asks(() => click("Salvez"));
  await said(/a fost salvată/);
  asked(/Cifra de control/);
  await go("Fișiere", "Salariați");
  // The company list has its own "Adaug", so wait for the employees.
  await title("Salariați");
  await click("Adaug");
  await fill({ name: "POPESCU", first_name: "ION", hired: "2026-02-01", salary: "5000", contract_number: "1", cnp: "1850315120011" });
  await click("Salvez");
  await said("Salvat: 000001 POPESCU ION");
  assert.equal(await cellOf("Casa de sănătate", "POPESCU"), "CLUJ");
  await shot("salariati");

  await page.keyboard.press("F7");
  await title("State salarii");
  await click("Adaug");
  await fill({ month: "2026-02" });
  await click("Salvez");
  await said("Statul nr. 1 a fost adăugat");
  const lines = screen.locator(".grid").last();
  assert.equal(await cellOf("Ore lucr.", "Februarie"), "160");
  assert.equal(await cellOf("Deduceri", "POPESCU", lines), "425.00");
  assert.equal(await cellOf("Rest plată", "POPESCU", lines), "2 967.00");
  await shot("stat-salarii");
  await click("Validez");
  await said("Statul a fost validat");
  await click("N.C.");
  await row("CAM").waitFor();
  const note = await screen.locator(".grid").nth(1).locator("tbody tr").evaluateAll((rows) => rows.map((tr) => [...tr.cells].slice(2, 6).map((td) => td.textContent.replace("\u00a0", " "))));
  assert.deepEqual(note, [["641", "421", "5 000.00", "Cheltuieli cu salariile"], ["421", "%", "2 033.00", "Rețineri - salariați"],
    ["", "444", "283.00", "Impozit - salarii"], ["", "4315", "1 250.00", "CAS individuală - salariați"], ["", "4316", "500.00", "CASS individuală - salariați"],
    ["6461", "436", "113.00", "CAM"]]);
  await click("Plată");
  await screen.getByRole("checkbox", { name: "Integral 421" }).check();
  await screen.locator("h2", { hasText: "Plată stat" }).waitFor();
  await click("Salvez");
  await said("Plata a fost înregistrată");
  assert.equal(await cellOf("Achitat", "PS1 2/2026", screen.locator(".grid").nth(1)), "2 967.00");
  await shot("plata-salarii");
  await click("Declarația unică 112");
  await row("Contribuția asiguratorie pentru muncă").waitFor();
  const declared = await screen.locator(".d112-page .grid tbody tr.filled").evaluateAll((rows) => rows.map((tr) => [tr.cells[0].textContent, tr.cells[1].textContent.slice(0, 3), tr.cells[2].querySelector("input").value]));
  assert.deepEqual(declared, [["1", "602", "283"], ["2", "412", "1250"], ["7", "432", "500"], ["46", "480", "113"]]);
  await go("Administrare", "Configurare salarii");
  await title("Configurare salarii");
  await row("Iulie 2026").waitFor();
  for (const tab of ["Conturi", "Sărbători/Concedii medicale", "Sporuri permanente", "Procente/sume"]) await click(tab);

  // A fixed asset of January and its first depreciation in February.
  await go("Operații", "Imobilizări");
  await title("Imobilizări");
  await click("Adaug");
  await fill({ name: "LAPTOP", account: "214", depreciation_account: "2814", date: "2026-01-10", value: "6000" });
  await screen.locator('.form [name="class"]').selectOption("2.2.9.");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="months"]').value === "24");
  const filled = await screen.locator(".form").first().evaluate((f) => ["account", "depreciation_account", "expense_account"].map((n) => f.querySelector(`[name="${n}"]`).value));
  assert.deepEqual(filled, ["2132", "2813", "6811"], "the class sets the accounts of its group");
  await click("Salvez");
  await said("Salvat: 1 LAPTOP");
  await go("Operații", "Închidere lună");
  await title("Închidere lună Februarie 2026");
  const depreciation = screen.locator(".steps > div", { hasText: "amortizare imobilizări" });
  await validateStep(depreciation);
  await depreciation.getByRole("button", { name: "N.C." }).click();
  await row("Amort. LAPTOP").waitFor();
  const booked250 = await row("Amort. LAPTOP").locator("td").allTextContents();
  assert.deepEqual(booked250.slice(0, 5), ["28.02.2026", "", "6811", "2813", "250.00"]);
  await shot("inchidere-amortizare");
  await go("Operații", "Imobilizări");
  await title("Imobilizări");
  for (const [column, value] of [["Val. rămasă", "5 750.00"], ["Durată rămasă", "23"], ["Amort. lunară", "250.00"], ["Amort. înreg.", "250.00"]]) {
    assert.equal(await cellOf(column, "LAPTOP"), value, column);
  }
  await shot("imobilizari");
  await click("Modernizări / Reevaluări / Suspendări / Casări / Vânzări / Plan amortizare");
  await click("Plan amortizare");
  await row("Martie 2026").waitFor();
  assert.equal(await screen.locator(".grid").last().locator("tbody tr:not(.total)").count(), 23);
  await click("Registrul imobilizărilor");
  await screen.locator('[name="date"]').fill("2026-02-28");
  await screen.locator('[name="date"]').press("Tab");
  await screen.locator("p", { hasText: /la 28\.02\.2026, 1 poziții, 5\s750\.00 lei/ }).waitFor();

  // Outside VAT the VAT step shows as done, with nothing to press.
  await go("Administrare", "Informații generale");
  await pick("vat_mode", "Neplătitor");
  await click("Salvez");
  await said("Informațiile au fost salvate");
  await go("Operații", "Închidere lună");
  const vatStep = screen.locator(".steps > div", { hasText: "Închidere TVA" });
  await vatStep.locator("small", { hasText: /^Validat$/ }).waitFor();
  assert.equal(await vatStep.locator("button:enabled").count(), 0);

  {
    // Tax files: e-Factura, the returns, e-Transport, Intrastat, SGR and the D112 refusal.
    const saved = async (name) => {
      const [file] = await Promise.all([page.waitForEvent("download"), click(name)]);
      return [file.suggestedFilename(), await readFile(await file.path(), "utf8")];
    };
    const refused = (text) => page.locator("#message .error", { hasText: text }).waitFor();
    await go("Administrare", "Informații generale");
    await pick("vat_mode", "Lunar");
    await click("Salvez");
    await said("Informațiile au fost salvate");
    await go("Operații", "e-Facturi");
    await title("e-Facturi");
    await screen.locator('.bar [name="from"]').fill("2026-02-01");
    await settled();
    await screen.locator('.bar [name="to"]').fill("2026-02-28");
    await settled();
    await row("14.52").click();
    await screen.locator("li.bad", { hasText: "BR-RO" }).first().waitFor();
    await screen.getByRole("checkbox", { name: "Preluat 2" }).check();
    await click("Generez și trimit facturile bifate");
    await screen.locator(".details p.bad", { hasText: "Fișierul nu s-a generat" }).waitFor();
    await shot("efactura-reguli");

    await go("Administrare", "Configurare societăți");
    await row("Exemplu SRL").click();
    await click("Modific");
    await fill({ tax_code: "RO98765438", city: "Cluj-Napoca", address: "Str. Memorandumului 1", caen: "4719", iban_1: "RO49AAAA1B31007593840000", bank_1: "Banca Test" });
    await click("Salvez");
    await said(/a fost salvată/);
    await page.keyboard.press("F12");
    await title("Clienți");
    await row("Client Test").click();
    await click("Modific");
    await fill({ county: "CLUJ", city: "Cluj-Napoca", address: "Str. A 2" });
    await click("Salvez");
    await settled();
    await go("Operații", "e-Facturi");
    await title("e-Facturi");
    await row("14.52").click();
    await screen.locator("p.note", { hasText: "Toate regulile verificate sunt respectate" }).waitFor();
    await screen.getByRole("checkbox", { name: "Preluat 2" }).check();
    const [, invoice] = await saved("Generez și trimit facturile bifate");
    assert.match(invoice, /<cbc:CustomizationID>urn:cen\.eu:en16931:2017#compliant#urn:efactura\.mfinante\.ro:CIUS-RO:1\.0\.1</);
    assert.match(invoice, /<cbc:PayableAmount currencyID="RON">14\.52</);
    await screen.locator(".details p", { hasText: "a fost generat" }).waitFor();
    await click("Istoric transmiteri");
    await screen.locator("th", { hasText: "ID încărcare" }).waitFor();
    assert.equal(await cellOf("Stare", "Client Test SRL"), "Fișier generat");
    await click("Preiau răspunsurile din SPV");
    await refused(/SPV/);

    // The same file with the two parties exchanged is an invoice received from the client.
    const party = (kind) => invoice.match(new RegExp(`<cac:Accounting${kind}Party>([\\s\\S]*?)</cac:Accounting${kind}Party>`))[1];
    const received = invoice.replace(party("Supplier"), "@S@").replace(party("Customer"), party("Supplier")).replace("@S@", party("Customer"));
    await click("Import primite");
    await screen.locator('input[type="file"]').setInputFiles({ name: "4000123.xml", mimeType: "application/xml", buffer: Buffer.from(received) });
    await click("Preiau fișierul");
    await said("Factura 2 a fost preluată");
    await screen.locator("h2", { hasText: "de la Client Test SRL" }).waitFor();
    await screen.getByRole("textbox", { name: "Cont Carte" }).or(screen.getByRole("combobox", { name: "Cont Carte" })).fill("371");
    await click("Import în Intrări");
    await said("Documentul a fost creat în Intrări");
    assert.equal(await cellOf("Stare", "4000123"), "În Intrări");
    await shot("efactura-primite");

    await go("Situații", "Jurnale de cumpărări / vânzări");
    await click("Decont 300");
    await screen.locator('.bar [name="month"]').fill("2026-02");
    await settled();
    await click("Alte informații");
    await fill({ own_last_name: "Popescu", own_first_name: "Ion", own_function: "Administrator", own_phone: "0264000000" }, screen);
    await click("Salvez");
    await said("Salvat");
    await settled();
    await click("Indicatori");
    await shot("decont-300");
    const [name300, xml300] = await saved("Generare XML");
    assert.match(name300, /D300.*\.xml$/i);
    assert.match(xml300, /luna="2" an="2026"|an="2026" luna="2"|luna="2"/);
    await click("D394");
    await row("Client Test SRL").click();
    await screen.locator("h2", { hasText: "Documente: Client Test SRL" }).waitFor();
    const [, xml394] = await saved("Generare XML");
    assert.match(xml394, /<declaratie394/);
    await click("D390");
    await screen.locator("button", { hasText: "Generare XML" }).waitFor();
    await click("Decont 301");
    await screen.getByText("Decontul special 301 este pentru societățile neplătitoare de TVA").waitFor();

    await page.keyboard.press("F4");
    await title("Ieșiri");
    await row("13.02.2026").click();
    await click("e-Transport");
    await title("e-Transport");
    await screen.locator("h2", { hasText: "Notificarea 1" }).waitFor();
    const notice = screen.locator("form.form").first();
    await click("Generare XML");
    await refused(/Fișierul nu s-a generat/);
    await notice.locator('[name="operation"]').selectOption("31");
    // The draft starts on the day of its document, which is over: the file is refused.
    assert.equal(await notice.locator('[name="date"]').inputValue(), "2026-02-13");
    const now = new Date();
    await fill({ date: `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`, vehicle: "CJ01ABC", carrier_country: "RO", carrier_code: "1235", carrier_name: "Furnizor Test SRL",
      start_county: "CLUJ", start_city: "Cluj-Napoca", start_street: "Str. A 1", end_county: "CLUJ", end_city: "Turda", end_street: "Str. B 2" }, notice);
    await screen.getByRole("combobox", { name: "Scop 1" }).selectOption("101");
    await screen.getByRole("combobox", { name: "Cod NC 1" }).fill("49019900");
    await screen.getByRole("textbox", { name: "Greutate netă 1" }).fill("1");
    await screen.getByRole("textbox", { name: "Greutate brută 1" }).fill("1,2");
    await click("Salvez");
    await said("Notificarea a fost salvată");
    await screen.locator("h2", { hasText: "Notificarea 1" }).waitFor();
    // Without the access code of SPV the file is made all the same, after a question on a small load.
    const [, notification] = await saved("Transmitere notificare");
    asked(/500 kg/);
    assert.match(notification, /codTipOperatiune="30"/);
    await said(/încărcați-l manual în SPV/);
    assert.equal(await cellOf("Stare", "livrare (TTN)"), "Fișier generat");
    await shot("etransport");

    await go("Diverse", "Declarația Intrastat");
    await title("Declarația Intrastat");
    // A month without operations is a nil declaration by itself, as in the reference program.
    assert.equal(await screen.locator('[name="kind"]').inputValue(), "nil");
    await click("Generare XML");
    await refused(/./);
    await click("Configurare");
    await screen.locator("summary", { hasText: "Versiunile nomenclatoarelor" }).click();
    await screen.locator('[name="arrivals_terms"]').selectOption("DAP");
    await screen.locator('[name="dtp_county"]').selectOption({ label: "Cluj" });
    await screen.locator('[name="dtp_locality"] option', { hasText: "CLUJ-NAPOCA" }).first().waitFor({ state: "attached" });
    const versions = ["country", "eu_country", "cn", "mode", "terms", "nature_a", "nature_b", "county", "locality", "unit"].map((name) => [`${name}_version`, "2026"]);
    await fill({ contact_last: "Popescu", contact_first: "Ion", contact_phone: "0264000000", contact_email: "a@example.ro", contact_position: "Contabil",
      ...Object.fromEntries(versions) });
    await click("Salvez configurarea");
    await said("Salvat");
    await click("Declarație de expediere");
    const [, statistics] = await saved("Generare XML");
    assert.match(statistics, /<InsNillDispatch/);
    await shot("intrastat");

    await go("Fișiere", "Articole");
    await title("Articole");
    await click("Adaug");
    await fill({ name: "PET 0,5", unit: "buc" });
    await screen.locator('.form [name="item_type"]').selectOption({ value: "GR" });
    await click("Salvez");
    await row("PET 0,5").waitFor();
    await go("Situații", "Situație ambalaje SGR");
    await title("Situație ambalaje SGR");
    await click("Ambalaje și asocieri");
    const bottle = screen.locator("form", { has: page.locator('[name="volume"]') });
    await bottle.locator('[name="bottle"]').selectOption({ index: 1 });
    await fill({ volume: "500" }, bottle);
    await bottle.locator('[name="material"]').selectOption("plastic");
    await click("Salvez ambalajul");
    await said("Salvat");
    await settled();
    const link = screen.locator("form", { has: page.locator('[name="packaging"]') });
    await link.locator('[name="item"]').selectOption({ label: "00000001 Carte" });
    await link.locator('[name="packaging"]').selectOption({ label: "00000003 PET 0,5" });
    await click("Salvez asocierea");
    await said("Salvat");
    await page.keyboard.press("F3");
    await title("Intrări");
    await february();
    await click("Adaug");
    await fill({ number: "FF 30" });
    await pick("partner", "00001 Furnizor Test SRL");
    await fill({ date: "2026-02-20" });
    await click("Salvez");
    await said("Documentul FF 30 a fost salvat");
    await click("Adaug linie");
    await pick("item_type", "01 Mărfuri");
    await pick("warehouse", "0001 DEPOZIT");
    await pick("item", "00000001 Carte");
    await fill({ quantity: "2" });
    await fill({ price: "8" });
    await screen.locator('.form [name="price"]').press("Tab");
    await amounts("19.36");
    await click("Salvez");
    await said("Linia a fost salvată");
    await screen.locator("tbody tr", { hasText: "PET 0,5" }).waitFor();
    await click("Validez");
    await said(/^Validat$/);
    assert.equal(await cellOf("Total", "FF 30"), "20.36", "one deposit of 0.50 for each piece");
    await go("Situații", "Situație ambalaje SGR");
    await title("Situație ambalaje SGR");
    await row("PET 0,5").waitFor();
    assert.equal(await cellOf("Volum (ml)", "PET 0,5"), "500");
    assert.equal(await cellOf("Cant. intrată", "PET 0,5"), "2");
    await shot("sgr");

    await page.keyboard.press("F7");
    await title("State salarii");
    await click("Declarația unică 112");
    const [made] = await Promise.all([page.waitForEvent("download"), click("Generare XML")]);
    assert.match(made.suggestedFilename(), /^D112_/);
  }

  // Vehicles: a document that expires in three days marks the car.
  const earlier = questions.splice(0);
  const soon = new Date(Date.now() + 3 * 86400000).toISOString().slice(0, 10);
  await go("Diverse", "Mașini");
  await title("Mașini");
  await click("Adaug");
  await fill({ registration: "cj 01 abc", model: "Dacia", consumption: "7,5" });
  await click("Salvez");
  await said("Mașina a fost salvată");
  await row("CJ 01 ABC").click();
  await click("Adaug document");
  await fill({ valid_from: "2026-01-01", valid_until: soon, cost: "500" });
  await click("Salvez");
  await said("Documentul a fost salvat");
  await screen.locator("p.bad", { hasText: "CJ 01 ABC Asigurare obligatorie expiră" }).waitFor();
  await shot("masini");

  // Work norms: a norm of 30 minutes, then two and a half pieces.
  await go("Diverse", "Normare");
  await title("Normare");
  await click("Lista norme");
  await click("Normă nouă");
  await fill({ name: "PIESA X", unit: "BUC", time: "00:30", price: "50" });
  await click("Salvez");
  await title("Normare");
  await click("Adaug");
  await fill({ date: "2026-02-03", quantity: "2,5" });
  await pick("employee", "000001 POPESCU ION");
  await fill({ norm_name: "PIESA X" });
  await screen.locator(".form [name=date]").fill("2026-02-03");
  await page.evaluate(async () => (await import("/ui.js")).app.from = "2026-02-01");
  await click("Salvez");
  await title("Normare");

  // Per diem: five days at home, 60 lei a day against a free 57.50.
  await go("Diverse", "Diurne");
  await title("Diurne");
  await click("Adaug");
  await pick("employee", "000001 POPESCU ION");
  await fill({ departure: "2026-02-02T08:00", arrival: "2026-02-07T08:00", granted: "60" });
  await click("Calculez");
  await screen.locator("p.note", { hasText: /neimpozabil 287\.50 lei, impozabil 12\.50 lei/ }).waitFor();
  await click("Salvez");
  await said("Diurna a fost salvată");

  // Shareholders and a dividend at the 16% of 2026.
  await go("Diverse", "Acționari");
  await title("Acționari");
  await click("Adaug");
  await fill({ name: "POPESCU", first_name: "ION", tax_code: "1800101221144", share: "100" });
  await click("Salvez");
  await said("Asociatul a fost salvat");
  asked(/nu este în lista de furnizori/);
  await click("Dividende");
  await fill({ number: "1", date: "2026-02-20", year: "2025", total: "1000" });
  await click("Calculez");
  await row("160.00").waitFor();
  await click("Validez");
  await said("Dividendele au fost repartizate");
  await shot("dividende");

  // The statements: informative data, correlations, a typed cell and a saved version.
  await go("Situații", "Bilanț");
  await title("Bilanț");
  await screen.locator('[name="end"]').first().fill("2026-01-31");
  await screen.locator('[name="end"]').first().press("Tab");
  await screen.locator("p", { hasText: "Situații financiare interimare, 01.01 - 31.01.2026" }).waitFor();
  await shot("bilant-informatii");
  await click("10. Bilanț");
  const cell = screen.locator('input[data-row="008.1"]');
  await cell.waitFor();
  const computed = await cell.inputValue();
  await cell.fill("1");
  await cell.press("Tab");
  await screen.locator('input.typed[data-row="008.1"]').waitFor();
  await shot("bilant-f10");
  await screen.locator('input[data-row="008.1"]').fill("");
  await screen.locator('input[data-row="008.1"]').press("Tab");
  await page.waitForFunction((v) => !document.querySelector('input.typed') && document.querySelector('input[data-row="008.1"]').value === v, computed);
  for (const tab of ["20. Cont de profit / pierdere", "30. Date informative", "40. Situația activelor imobilizate"]) {
    await click(tab);
    await screen.locator("table.statement tbody tr").first().waitFor();
  }
  await click("Versiuni");
  await click("Salvează versiunea");
  await said("Versiunea a fost salvată");

  // SAF-T: the problems come first, then the file downloads.
  await go("Situații", "Declarația 406 \\(SAF-T\\)");
  await title("Declarația 406 (SAF-T)");
  await screen.locator('[name="month"]').fill("2026-01");
  await screen.locator('[name="month"]').press("Tab");
  await click("Actualizare date");
  await screen.getByRole("button", { name: /^Probleme/ }).click();
  await screen.locator("li.bad", { hasText: "nu are un cod de taxă cunoscut" }).first().waitFor();
  await shot("saft-probleme");
  await click("Generare XML");
  await said("înainte de generare");
  await page.evaluate(async () => {
    const { call, app } = await import("/ui.js");
    const firm = app.firm.code;
    await call("PUT", "", { ...app.firm, city: "Cluj-Napoca", county: "CJ", iban_1: "RO49AAAA1B31007593840000" }, ["1"]);
    for (const kind of ["suppliers", "customers"]) {
      for (const p of await call("GET", `/${firm}/${kind}`)) await call("PUT", `/${firm}/${kind}/${p.id}`, { ...p, city: "Cluj" }, ["1"]);
    }
  });
  await click("Actualizare date");
  await click("Registru jurnal");
  await screen.locator("tbody tr").first().waitFor();
  await shot("saft-jurnal");
  await click("Documente contabile");
  await click("Nomenclatoare");
  await screen.locator('[aria-label="Cod taxă prestabilit 101"]').waitFor();
  await screen.getByRole("button", { name: /^Probleme/ }).click();
  for (;;) {
    const open = screen.locator("li.bad input");
    if ((await open.count()) === 0) break;
    const left = await open.count();
    await open.first().fill("301104");
    await screen.locator("li.bad button").first().click();
    await said("Codul a fost salvat");
    await page.waitForFunction((n) => document.querySelectorAll("#screen li.bad input").length < n, left);
  }
  assert.deepEqual(await screen.locator("li.bad").allTextContents(), [], "nothing blocks the file");
  const [download] = await Promise.all([page.waitForEvent("download"), click("Generare XML")]);
  assert.match(download.suggestedFilename(), /^D406_98765438_2026-01\.xml$/);
  const chunks = [];
  for await (const chunk of await download.createReadStream()) chunks.push(chunk);
  const xml = Buffer.concat(chunks).toString("utf8");
  assert.ok(xml.startsWith('<?xml version="1.0" encoding="UTF-8"?>') && xml.trimEnd().endsWith("</AuditFile>"), "the whole file arrived");

  // The charts: January made a profit.
  await go("Diverse", "Situații manageriale");
  await title("Situații manageriale");
  await screen.locator('[name="from"]').fill("2026-01-01");
  await screen.locator('[name="from"]').press("Tab");
  await screen.locator('[name="to"]').fill("2026-02-28");
  await screen.locator('[name="to"]').press("Tab");
  await settled();
  await screen.locator(".chart rect").first().waitFor();
  assert.equal(await screen.locator(".chart rect").count(), 2);
  await shot("situatii-manageriale");
  const [picture] = await Promise.all([page.waitForEvent("download"), click("Salvare grafic")]);
  assert.equal(picture.suggestedFilename(), "grafic.svg");
  await click("Tipărire");
  await page.locator("body > .sheet", { hasText: "Situația profitului" }).waitFor({ state: "attached" });
  await click("Profit pe activități");
  await screen.locator("p", { hasText: "Total venituri" }).waitFor();
  questions.splice(0, questions.length, ...earlier);

  // Medical leave of March, its payroll and the printed documents.
  await go("Fișiere", "Salariați");
  await row("POPESCU").click();
  await click("Concedii");
  await title("Concedii");
  await click("Adaug");
  await fill({ series: "AB", number: "1", granted: "2026-03-09", from: "2026-03-09", to: "2026-03-13", diagnosis: "999", base_days: "121", base_income: "24300" });
  await click("Salvez");
  await row("999").waitFor();
  await page.keyboard.press("F7");
  await title("State salarii");
  await click("Adaug");
  await fill({ month: "2026-03" });
  await click("Salvez");
  await said("Statul nr. 2 a fost adăugat");
  await screen.locator("th", { hasText: "Ore CM" }).waitFor();
  assert.equal(await cellOf("CM - FS impozitat", "POPESCU", screen.locator(".grid").last()), "442.00");
  await click("Lista CM");
  await screen.locator(".printout td", { hasText: "AB 1" }).waitFor();
  await click("Înapoi");
  await click("Fluturași");
  await screen.locator(".slip h2", { hasText: "Martie 2026" }).waitFor();
  await click("Înapoi");
  await click("Pontaj");
  await title("Foaie colectivă de prezență");
  await screen.locator("td.day", { hasText: /^BO$/ }).first().waitFor();
  assert.equal(await screen.locator("td.day", { hasText: /^BO$/ }).count(), 5);
  await shot("pontaj");
  await click("Înapoi");

  // The journal summaries, the sheets of all accounts and the card of a fixed asset.
  await go("Situații", "Registru jurnal");
  await title("Registru jurnal");
  await screen.locator('[name="by_document"]').check();
  await click("Tipărire cumulată pe sintetice");
  await screen.locator("h2", { hasText: "Centralizator pe conturi sintetice" }).waitFor();
  await click("Totaluri pe luni și zile");
  await screen.locator("td", { hasText: "Total Februarie 2026" }).waitFor();
  await go("Situații", "Fișe conturi");
  await title("Fișe conturi");
  await asks(() => click("Tipărire toate"));
  asked(/fișele tuturor conturilor/);
  await screen.locator("h2", { hasText: /^5121 / }).waitFor();
  await go("Operații", "Imobilizări");
  await title("Imobilizări");
  await click("Lista imobilizărilor");
  await row("LAPTOP").click();
  await click("Fișa");
  await screen.locator(".printout h2", { hasText: "Fișa mijlocului fix" }).waitFor();

  // Users: one that may only add, without the payroll, and what the program then refuses.
  const box = (list, value) => screen.locator(`[data-list="${list}"][value="${value}"]`);
  await go("Administrare", "Utilizatori");
  await title("Utilizatori");
  await click("Adaug");
  await fill({ name: "util", last_name: "Ionescu" });
  // A new user starts with every right of the reference program; this one may only add.
  assert.equal(await screen.locator('.form [name="delete"]').isChecked(), true);
  for (const right of ["modify", "delete", "validate", "devalidate", "pay"]) await screen.locator(`.form [name="${right}"]`).uncheck();
  await asks(() => click("Salvez"));
  asked(/Fără parolă, UTIL nu se poate autentifica. Salvați totuși/);
  await said(/Fără parolă nu se poate autentifica/);
  // The menu options and the companies stand under the list; a tick is saved at once.
  await row("UTIL").click();
  await box("screens", "payroll").check();
  await said("Drepturile au fost salvate pentru UTIL");
  await click("Schimb parola utilizatorului");
  await fill({ password: "parola-util-1", repeat: "parola-util-1" });
  await click("Salvez");
  await said(/a fost setată/);
  await shot("utilizatori");
  // The data are well ahead of the last backup, and there is none yet: leaving proposes one.
  await asks(() => page.getByRole("button", { name: "Ieșire din cont" }).click());
  asked(/Salvați datele acum/);
  await login("util", "parola-util-1");
  await page.locator("#who", { hasText: "UTIL" }).waitFor();
  await row("Exemplu SRL").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  assert.equal(await page.locator("nav button", { hasText: "State salarii" }).isDisabled(), true, "a closed menu option");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await row("Furnizor Test SRL").click();
  await click("Șterg");
  await said("Nu aveți dreptul de ștergere");
  asked(/Ștergeți 00001/);
  problems.splice(0, problems.length, ...problems.filter((p) => !p.includes("403")));
  await page.getByRole("button", { name: "Ieșire din cont" }).click();
  await login("ADMIN", "parola-de-test");
  await row("Exemplu SRL").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");
  await go("Administrare", "Jurnal operare");
  await click("Autentificări și administrare");
  await row("autentificare").waitFor();

  // The common buttons over a table: search, filter, export, copy and paste.
  const panel = page.locator("dialog.panel");
  const closePanel = async () => { await page.keyboard.press("Escape"); await panel.waitFor({ state: "detached" }); };
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await click("Filtrare");
  await panel.locator('[name="1"]').fill("nimic-de-gasit");
  await panel.getByRole("button", { name: "Aplic" }).click();
  assert.equal(await screen.locator("tbody tr").count(), 0, "the filter hides the rows");
  await click("Filtrare");
  await panel.getByRole("button", { name: "Anulez filtrul" }).click();
  await row("Furnizor Test SRL").click();
  await click("Căutare");
  await panel.locator('[name="text"]').fill("Test");
  await panel.getByRole("button", { name: "Caut următorul" }).click();
  await closePanel();
  for (const format of ["xlsx", "csv", "txt", "xml"]) {
    await click("Export date");
    await panel.locator('[name="format"]').selectOption(format);
    const file = page.waitForEvent("download");
    await panel.getByRole("button", { name: "Export", exact: true }).click();
    const { readFile } = await import("node:fs/promises");
    const bytes = await readFile(await (await file).path());
    if (format === "xlsx") assert.equal(bytes.subarray(0, 2).toString(), "PK", "a spreadsheet is a ZIP file");
    else assert.match(bytes.toString("utf8"), /Furnizor Test SRL/, `the ${format} export has the rows`);
  }
  await row("Furnizor Test SRL").click();
  await click("Copiere");
  await click("Lipire");
  await screen.locator('.form [name="name"]').waitFor();
  await page.waitForFunction(() => document.querySelector('#screen .form [name="name"]').value === "Furnizor Test SRL");
  answer = false;
  await asks(() => page.keyboard.press("Escape"));
  asked(/păstrarea modificărilor/);
  answer = true;
  await go("Fișiere", "Clienți");
  await title("Clienți");

  // The calculator, the help of a screen and the interval shared by all screens.
  await page.keyboard.press("F8");
  await panel.locator('[name="expression"]').fill("(2+3)*1,5");
  await panel.locator('[name="expression"]').press("Enter");
  assert.equal(await panel.locator('[name="result"]').inputValue(), "7.5");
  await closePanel();
  await page.keyboard.press("F1");
  await title("Manual de utilizare");
  await screen.locator("h2", { hasText: "Cum lucrați" }).waitFor();
  await page.locator("#interval button").click();
  await panel.locator('[name="month"]').fill("2026-03");
  await panel.locator('[name="month"]').press("Tab");
  await panel.getByRole("button", { name: "Aplic" }).click();
  await page.locator("#interval", { hasText: "01.03.2026 - 31.03.2026" }).waitFor();

  // Company settings.
  await go("Administrare", "Informații generale");
  await title("Informații generale");
  await fill({ sector: "1", email: "contact@exemplu.ro" });
  await click("Salvez");
  await said("Informațiile au fost salvate");
  await go("Administrare", "Conturi automate");
  await title("Conturi automate");
  await fill({ bank_2: "5125" });
  await click("Salvez");
  await said("Conturile automate au fost salvate");
  await go("Administrare", "Setări diverse");
  await title("Setări diverse");
  await screen.locator('[name="has_branches"]').check();
  await click("Salvez alte opțiuni");
  await said("Opțiunile au fost salvate");
  await go("Fișiere", "Filiale");
  await title("Filiale");
  await click("Adaug");
  await fill({ tax_code: "1235", address: "Punct de lucru" });
  await click("Salvez");
  await row("Punct de lucru").waitFor();
  await go("Fișiere", "Salariați");
  await screen.locator("h2", { hasText: "Filiala salariaților" }).waitFor();
  await screen.locator('.form [name="branch"]').selectOption({ label: "1235" });
  await click("Salvez filiala");
  await said("Filiala a fost salvată");

  // A number range gives the next document its number.
  await go("Administrare", "Numere și serii");
  await title("Numere și serii");
  await row("Factură de ieșire").click();
  await click("Adaug");
  await fill({ year: "2026", first: "AB0001", last: "AB0099" });
  await click("Salvez");
  await row("AB0099").waitFor();
  await click("Decizia de numerotare");
  await title("Decizia de numerotare");
  await screen.locator("article.decision td", { hasText: "AB0001" }).waitFor();
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await click("Adaug");
  await pick("partner", "00001 Client Test SRL");
  await fill({ date: "2026-03-10" });
  await click("Salvez");
  await said("Documentul AB0001 a fost salvat");

  // A reminder and the permanent alerts.
  await go("Ajutor", "Memento");
  await title("Memento");
  await click("Adaug termen");
  await fill({ text: "Depun bilanțul", warn_days: "3650" });
  await click("Salvez");
  await row("Depun bilanțul").waitFor();
  await screen.locator('[name="d112"]').check();
  await click("Salvez alertele permanente");
  await said("Alertele au fost salvate");

  // Import of customers from a CSV file, with a preview, and its undo.
  await go("Diverse", "Import date");
  await title("Import date");
  await screen.locator('.form [name="kind"]').selectOption("customers");
  await screen.locator('input[type="file"]').setInputFiles({ name: "cli.csv", mimeType: "text/csv", buffer: Buffer.from("denumire;cod_fiscal\nImportat SRL;1235\n;1\n") });
  await screen.locator('[data-column="denumire"]').waitFor();
  await click("Vizualizare");
  await row("Importat SRL").waitFor();
  await screen.locator("p", { hasText: "Adăugat: 1" }).waitFor();
  await click("Import");
  await screen.locator("h2", { hasText: "Rezultatul importului" }).waitFor();
  await screen.locator("tbody tr", { hasText: "cli.csv" }).click();
  await asks(() => click("Anulare import"));
  asked(/Anulați importul/);
  await said("Importul a fost anulat");

  // Maintenance: check, backup, restore and copy.
  await go("Administrare", "Întreținere BD");
  await title("Întreținerea bazei de date");
  await click("Verificare date");
  await click("Verifică datele");
  await screen.locator("p, li").first().waitFor();
  await click("Salvare / Indexare");
  // One "Start" does what is ticked.
  await click("Pornesc salvarea și reindexarea");
  await said(/^Salvat: 0001 /);
  await screen.getByRole("checkbox", { name: "Salvare baza de date" }).uncheck();
  await click("Pornesc salvarea și reindexarea");
  // No "Salvat" line this time; the books of this test have problems that the check names.
  await said(/^Baza de date a fost compactată și reindexată/);
  await click("Restaurare");
  await screen.locator("tbody tr").first().click();
  await asks(() => click("Restaurează arhiva"));
  asked(/vor fi înlocuite/);
  await said(/Datele au fost restaurate/);
  await click("Societate");
  await click("Copiază societatea");
  await said(/A fost creată societatea 0002/);
  await click("Modificare coduri");
  await click("Caută coduri dublate");
  await said(/Nu există terți cu același cod fiscal/);
  await go("Administrare", "Preluare date contabile");
  await title("Preluare date contabile");
  await screen.getByRole("button", { name: "Preluare automată" }).waitFor();
  await go("Administrare", "Configurare societăți");
  await screen.locator("h2", { hasText: "Alerte: Exemplu SRL" }).waitFor();
  await go("Ajutor", "Despre...");
  await panel.locator("p", { hasText: "AGPL" }).waitFor();
  await closePanel();
  await shot("administrare");

  // Trade extensions, in March: a delivery note invoiced, a discount, a foreign purchase with
  // its payment, a note to order, statements, orders, the point of sale and labels.
  await go("Administrare", "Informații generale");
  await pick("vat_mode", "Lunar");
  await click("Salvez");
  await said("Informațiile au fost salvate");
  const range = async (from, to) => {
    await screen.locator('.bar [name="to"]').fill(to);
    await screen.locator('.bar [name="from"]').fill(from);
    await settled();
  };
  const march = () => range("2026-03-01", "2026-03-31");
  const header = async (number, partner, date, type = "") => {
    await click("Adaug");
    await fill({ number });
    await screen.locator('.form [name="partner"]').selectOption({ label: partner });
    if (type) await screen.locator('.form [name="type"]').selectOption(type);
    await fill({ date });
    await click("Salvez");
    await said(`Documentul ${number} a fost salvat`);
  };
  await page.keyboard.press("F3");
  await title("Intrări");
  await march();
  await header("AV 1", "00001 Furnizor Test SRL", "2026-03-05", "A");
  await click("Adaug linie");
  await fill({ name: "MARFA DIN AVIZ", quantity: "2+3*1", account: "371" });
  await fill({ price: "20" });
  await screen.locator('.form [name="price"]').press("Tab");
  await amounts("121.00");
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Cantitate", "MARFA DIN AVIZ", screen.locator(".grid").nth(1)), "5.000", "plus and star in the quantity");
  await click("Validez");
  await said(/^Validat$/);
  await header("FA 1", "00001 Furnizor Test SRL", "2026-03-10");
  await click("Asociere aviz");
  await screen.locator("h2", { hasText: "Asociere articole din avize" }).waitFor();
  await screen.getByRole("checkbox", { name: /Integral AV 1/ }).check();
  await click("Accept");
  await said("Liniile au fost preluate");
  await click("Validez");
  await said(/^Validat$/);
  await click("N.C.");
  await row("Aviz Furnizor Test SRL").waitFor();
  await row("TVA aviz 21 Furnizor Test SRL").waitFor();
  assert.equal(await cellOf("Neachitat", "FA 1", screen.locator(".grid").nth(1)), "121.00");
  await shot("asociere-aviz");

  await header("DS 1", "00001 Furnizor Test SRL", "2026-03-11");
  await click("Adaug linie");
  await fill({ name: "SERVICII", quantity: "1", account: "628" });
  await fill({ price: "100" });
  await screen.locator('.form [name="price"]').press("Tab");
  await amounts("121.00");
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Discount");
  await fill({ percent: "10" });
  await screen.locator('.form [name="percent"]').press("Tab");
  await screen.locator(".form tbody tr", { hasText: "90.00" }).first().waitFor();
  await click("Accept");
  await said("Discountul a fost repartizat");
  await row("DISCOUNT 10.00%").waitFor();
  assert.equal(await cellOf("Total", "DS 1"), "108.90");

  await go("Administrare", "Cursuri valutare");
  await title("Cursuri valutare");
  for (const [date, rate] of [["2026-03-09", "5"], ["2026-03-31", "5,05"]]) {
    await click("Adaug");
    await fill({ date, currency: "EUR", rate });
    await click("Salvez");
    await said("Cursul a fost salvat");
  }
  await page.keyboard.press("F11");
  await title("Furnizori");
  await click("Adaug");
  await fill({ name: "Lieferant GmbH", country: "DE" });
  await page.keyboard.press("Alt+s");
  await row("Lieferant GmbH").waitFor();
  await go("Operații", "Intrări - valută");
  await title("Intrări - valută");
  await march();
  await click("Adaug");
  await fill({ number: "EU1" });
  await screen.locator('.form [name="partner"]').selectOption({ label: "00004 Lieferant GmbH" });
  await fill({ date: "2026-03-10" });
  await screen.locator('.form [name="date"]').press("Tab");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="reception_rate"]').value === "5.0000");
  await click("Salvez");
  await said("Documentul EU1 a fost salvat");
  await click("Adaug linie");
  await fill({ name: "MARFA UE", quantity: "10", price: "10", account: "371" });
  await click("Salvez");
  await said("Linia a fost salvată");
  const goods = screen.locator(".grid").nth(1);
  assert.equal(await cellOf("Valoare (lei)", "MARFA UE", goods), "500.00");
  assert.equal(await cellOf("TVA", "MARFA UE", goods), "105.00");
  await click("Validez");
  await said(/^Validat$/);
  assert.equal(await cellOf("Neachitat (valută)", "EU1"), "100.00");
  await click("Plată");
  assert.equal(await screen.locator('.form [name="account"]').inputValue(), "5314");
  await fill({ account: "5124", amount: "60", rate: "5.1", number: "OPV1", date: "2026-03-16" });
  await screen.locator(".form p.note", { hasText: "6.00 (cheltuială)" }).waitFor();
  await click("Salvez");
  await said("Înregistrat");
  assert.equal(await cellOf("Neachitat (valută)", "EU1"), "40.00");
  await click("N.C.");
  await row("Intrare Lieferant GmbH").waitFor();
  await shot("intrari-valuta");
  await go("Operații", "Jurnal de bancă - valută");
  await title("Jurnal de bancă - valută");
  await march();
  await row("Dif. curs Lieferant GmbH").waitFor();
  await go("Operații", "Cecuri, BO emise/primite");
  await title("Cecuri și bilete la ordin");
  await march();
  await click("Adaug");
  await screen.locator('.form [name="partner"]').selectOption({ label: "00001 Furnizor Test SRL" });
  await fill({ number: "BO 1", date: "2026-03-20", due: "2026-04-20", amount: "121" });
  await screen.locator('.form [name="amount"]').press("Tab");
  await screen.getByRole("textbox", { name: "Achitat FA 1" }).fill("121");
  await click("Salvez");
  await said("Salvat");
  await row("BO 1").waitFor();
  await click("Decontare");
  await screen.getByRole("checkbox", { name: "Integral BO 1" }).check();
  await fill({ date: "2026-03-25", number: "OP9" });
  await click("Salvez");
  await said("Decontat");
  await row("OP9").waitFor();
  await shot("cecuri");

  await go("Situații", "Situație furnizori");
  await title("Situație furnizori");
  await march();
  await row("Furnizor Test SRL").click();
  for (const tab of ["Facturi - Furnizor Test SRL", "Scadențar", "Avize de expediție", "Avansuri", "Situație generală"]) {
    await click(tab);
    await screen.locator(".grid").first().waitFor();
    do await page.waitForTimeout(100); while (pending > 0);
  }
  assert.equal(await page.locator("#message .error").count(), 0);
  await go("Situații", "Situație cecuri / bilete la ordin");
  await title("Situație cecuri și bilete la ordin");

  await go("Diverse", "Comenzi");
  await title("Comenzi");
  await march();
  await click("Adaug");
  await screen.locator('.form [name="partner"]').selectOption({ label: "00001 Client Test SRL" });
  await fill({ date: "2026-03-12" });
  await click("Salvez");
  await said("Comanda a fost salvată");
  await click("Adaug linie");
  await fill({ name: "MONTAJ", quantity: "2", price: "50" });
  await click("Salvez");
  await row("MONTAJ").waitFor();
  await click("Generare factură");
  await fill({ date: "2026-03-13" });
  await click("Salvez");
  await said("S-a creat factura");

  await go("Diverse", "Contracte");
  await title("Contracte");
  await click("Tipuri de contracte");
  await click("Adaug");
  await fill({ name: "Chirie" });
  await click("Salvez");
  await row("Chirie").waitFor();
  await click("Contracte");
  await click("Adaug");
  await screen.locator('.form [name="partner"]').selectOption({ label: "00001 Client Test SRL" });
  await fill({ number: "C1", amount: "100", value: "1200", start: "2026-03-01" });
  await click("Salvez");
  await said("Contractul a fost salvat");
  await click("Generare facturi");
  await screen.locator('[name="month"]').fill("2026-03");
  await click("Actualizare");
  await screen.getByRole("checkbox", { name: "Preluat C1 1" }).check();
  await screen.getByRole("button", { name: "Generare facturi", exact: true }).last().click();
  await said("Facturi generate: 1");

  await go("Diverse", "Cheltuieli / venituri în avans");
  await title("Cheltuieli / venituri în avans");
  await click("Adaug");
  await fill({ number: "AS 1", start: "2026-03-01", months: "4", counterpart: "613", value: "400" });
  await click("Salvez");
  await said("Salvat");
  await row("AS 1").waitFor();

  await page.keyboard.press("F9");
  await title("Articole");
  await click("Adaug");
  await fill({ name: "PAINE RAFT", price_with_vat: "5" });
  await page.keyboard.press("Alt+s");
  await row("PAINE RAFT").waitFor();
  await go("Diverse", "Operare rapidă \\(POS\\)");
  await title("Operare rapidă");
  await screen.locator('[name="partner"]').selectOption({ label: "00001 Client Test SRL" });
  await screen.locator('[name="search"]').fill("paine raft");
  await screen.locator('[name="search"]').press("Enter");
  await screen.locator("h2", { hasText: "Total: 5.00 lei" }).waitFor();
  await click("Înregistrez vânzarea");
  await said("a fost creată, nevalidată");
  // Receipts that wait: the way of payment is kept, and the sale counts them.
  await screen.locator('[name="accumulate"]').check();
  for (let n = 0; n < 2; n++) {
    await screen.locator('[name="search"]').fill("paine raft");
    await screen.locator('[name="search"]').press("Enter");
    await screen.locator("h2", { hasText: "Total: 5.00 lei" }).waitFor();
    await click("Înregistrez vânzarea");
    await said("Bonul a fost pus în așteptare");
  }
  await screen.locator('[aria-label="Card bon 1"]').fill("3");
  await screen.locator('[aria-label="Card bon 1"]').blur();
  await screen.locator(".receipts td", { hasText: /^2\.00$/ }).waitFor();
  await shot("pos");
  await click("Înregistrare bonuri casă selectate în ieșiri");
  await said("a fost creată din 2 bonuri, nevalidată");
  await screen.locator('[name="accumulate"]').uncheck();

  // The same from the sales, on the chosen one: a second Enter adds to the line.
  await page.keyboard.press("F4");
  await title("Ieșiri");
  await click("Operare rapidă");
  const quick = page.locator("dialog.panel", { hasText: "Operare rapidă" });
  await quick.getByRole("button", { name: "Ieșire nouă" }).click();
  await quick.locator("p", { hasText: "Total: 0.00 lei" }).waitFor();
  for (const total of ["5.00", "10.00"]) {
    await quick.locator('[name="search"]').fill("paine raft");
    await quick.locator('[name="search"]').press("Enter");
    await quick.locator("p", { hasText: `Total: ${total} lei` }).waitFor();
  }
  assert.equal(await quick.locator("tbody tr").count(), 1);
  await quick.getByRole("button", { name: "Închid" }).click();
  await screen.locator("td", { hasText: "PAINE RAFT" }).first().waitFor();

  await page.keyboard.press("F12");
  await title("Clienți");
  await click("Adaug");
  await fill({ name: "Casa bonuri", account: "5311" });
  await page.keyboard.press("Alt+s");
  await row("Casa bonuri").waitFor();
  // Without an address the partner is asked about.
  await go("Diverse", "Raport fiscal Z");
  await title("Raport fiscal Z");
  await fill({ number: "Z1", date: "2026-03-14" });
  const zRow = screen.locator("tbody tr").first();
  await zRow.locator("select").selectOption({ label: "Casa bonuri (5311)" });
  await zRow.locator('[aria-label="Suma cu TVA"]').fill("121");
  await click("Înregistrare");
  await said("Ieșiri create și validate: 1");

  await go("Diverse", "Etichete");
  await title("Etichete");
  await screen.getByRole("checkbox", { name: "Tipăresc PAINE RAFT" }).check();
  await click("Setări");
  // As in the reference program, a label shows no price until a price box is ticked.
  await screen.locator('.preview .label > div[data-key="name"]').waitFor();
  await screen.locator('[name="gross"]').check();
  await screen.locator(".preview .label", { hasText: "lei" }).waitFor();
  const placed = await screen.locator(".preview .label > div").first().evaluate((d) => getComputedStyle(d).position);
  assert.equal(placed, "absolute", "label elements are placed despite the content policy");
  await click("Salvez");
  await said("Setările etichetelor au fost salvate");
  await click("Tipărire");
  assert.ok((await page.locator("body > .sheet .label").count()) > 0);
  await shot("etichete");

  await go("Administrare", "Setări comerciale");
  await title("Setări comerciale");
  await click("Salvez");
  await said("Setările au fost salvate");
  await go("Operații", "Închidere lună");
  await click("Calcul diferențe de curs");
  await title("Calcul diferențe de curs");

  // The tools of the stock screens and the print choices of the stock report.
  await go("Situații", "Situație stocuri");
  await title("Situație stocuri");
  await range("2026-03-01", "2026-03-31");
  await click("Totaluri pe cont");
  await page.locator("body > .sheet h1", { hasText: "Cont" }).waitFor({ state: "attached" });
  await click("Grupat după tip");
  await page.locator("nav > details > summary", { hasText: "Operații" }).click();
  await page.locator("nav details.sub > summary", { hasText: "Alte operații cu stocuri" }).click();
  await page.locator("nav button", { hasText: /^Inventariere$/ }).click();
  await title("Inventariere");
  await march();
  await click("Adaug");
  await fill({ date: "2026-03-31" });
  await click("Salvez");
  await said("a fost salvat");
  await screen.locator(".grid").nth(1).locator("tbody tr").first().click();
  await click("Ultimele intrări");
  await screen.locator("h2", { hasText: "Ultimele intrări" }).waitFor();
  await click("Listă de numărare");
  await page.locator("body > .sheet h1", { hasText: "Listă de numărare" }).waitFor({ state: "attached" });

  // The profit tax of a quarter and declaration 100, in a second company.
  await go("Administrare", "Configurare societăți");
  await click("Adaug");
  await fill({ name: "Impozit SRL", tax_code: "1235", county: "CLUJ", city: "Cluj-Napoca", address: "Strada 1" });
  await click("Salvez");
  await title("Preluare date contabile");
  await screen.locator('input[name="month"]').fill("2026-03");
  await screen.locator('input[name="month"]').press("Tab");
  await screen.getByRole("button", { name: "Validare", exact: true }).click();
  await title("Articole contabile");
  await click("Adaug");
  await fill({ date: "2026-03-05", debit: "4111", credit: "707", amount: "1000" });
  await click("Salvez");
  await said("Articolul a fost salvat");
  await go("Administrare", "Configurare salarii");
  await go("Operații", "Închidere lună");
  await click("Impozit pe profit");
  await screen.locator('output[name="due"]').waitFor();
  await click("Validez");
  await said("691 = 4411");
  await click("N.C.");
  await row("Impozit pe profit").waitFor();
  await shot("impozit-profit");
  await click("Declarația 100");
  await click("Actualizare date");
  assert.equal(await screen.locator('[aria-label="Datorat 103"]').inputValue(), "160");
  await click("Generare XML");
  await said(/Numele declarantului/);
  await click("Închidere lună");
  await screen.locator(".steps").waitFor();

  // Other contracts, REGES, certificates, the yearly declarations and the payment orders.
  const fileOf = async (work) => {
    const [download] = await Promise.all([page.waitForEvent("download"), work()]);
    return download.suggestedFilename();
  };
  const person = async (first, values, contract) => {
    await click("Adaug");
    await fill({ first_name: first, hired: "2026-03-01", cnp: "1960101410019", ...values });
    if (contract) await pick("contract", contract);
    await click("Salvez");
    await said(/^Salvat: /);
  };
  await go("Fișiere", "Salariați");
  await title("Salariați");
  // A salary is mandatory for a day labourer; the days of the register are what is paid.
  await person("DAN", { name: "STAN", salary: "100", contract_number: "Z1" }, "Zilier");
  await person("ANA", { name: "POPA", salary: "5000", contract_number: "1", street: "Strada 2", cor_code: "251204", contract_date: "2026-02-27" });
  asked(/același CNP/);
  await row("POPA").click();
  await click("Adeverințe");
  await page.waitForFunction(() => document.querySelector("#screen textarea")?.value.includes("ADEVERINȚĂ"));
  assert.match(await screen.locator("textarea").inputValue(), /POPA ANA, CNP 1960101410019/);
  await click("Istoric salariu");
  await screen.locator("h2", { hasText: "Istoric salariu" }).waitFor();

  await go("Operații", "Zilieri, drepturi de autor, arendă");
  await title("Zilieri, drepturi de autor, arendă, sportivi");
  await screen.getByRole("button", { name: "Adaug linie", exact: true }).click();
  await fill({ date: "2026-03-02", hours: "8", gross: "200" });
  await click("Salvez");
  await said("Salvat");
  await screen.getByRole("button", { name: "Adaug", exact: true }).first().click();
  await fill({ month: "2026-03" });
  await click("Salvez");
  await screen.locator("h2", { hasText: "Borderoul din Martie 2026" }).waitFor();
  assert.equal(await cellOf("Impozit", "STAN", screen.locator(".printout .grid")), "15.00");
  await click("Validez");
  await said("Borderoul a fost validat");
  await click("N.C.");
  await row("CAS - dr. de autor/colaboratori").waitFor();
  await shot("zilieri");

  await go("Operații", "REGES");
  await title("REGES");
  await row("POPA").click();
  await click("Operație nouă");
  await click("Salvez");
  await said("Operația a fost adăugată în istoric");
  assert.equal(await screen.locator("tr.reges-pending").count() > 0, true, "a line to send is marked");
  await screen.getByRole("checkbox", { name: /Selectez operația/ }).check();
  await click("Transmit liniile bifate");
  await said(/nu este conectată/);
  assert.equal(await fileOf(() => click("Fișier de mesaje pentru portal")), "REGES_mesaje.xml");
  await shot("reges");

  await go("Diverse", "Declarația 205, 101, 710");
  await title("Declarații anuale și ordine de plată");
  await click("Adaug");
  await fill({ name: "Ionescu Ion", cnp: "1960101410019", base: "1000", tax: "100" });
  await click("Salvez");
  await row("Ionescu Ion").waitFor();
  await click("Generare XML");
  await said(/Numele declarantului/);
  await click("Declarația 101");
  await screen.locator("p", { hasText: "în luna decembrie" }).waitFor();
  await click("Declarația 710");
  await screen.locator('[aria-label="due 103"]').waitFor();
  await click("Ordine de plată");
  await screen.locator('[name="month"]').fill("2026-03");
  await screen.getByRole("button", { name: "Ordine de plată", exact: true }).last().click();
  await screen.locator(".printout td", { hasText: "602" }).first().waitFor();
  await shot("ordine-de-plata");

  await go("Operații", "Imobilizări");
  await title("Imobilizări");
  await click("Lista imobilizărilor");
  await click("Import");
  const csv = "denumire;cod_clasa;data;valoare\nSERVER;2.2.9.;01.03.2026;12000\n";
  await screen.getByLabel("Fișierul de importat").setInputFiles({ name: "imobilizari.csv", mimeType: "text/csv", buffer: Buffer.from(csv) });
  await click("Importă fișierul");
  await said("Adăugate: 1, existente: 0");
  await row("SERVER").waitFor();

  const failed = [];
  // Each file of e2e/parts starts in the first company, in the order of the names.
  const parts = new URL("parts/", import.meta.url);
  // `PARTS=sales,staff` runs only these.
  const wanted = process.env.PARTS?.split(",");
  for (const name of (await readdir(parts)).filter((n) => n.endsWith(".mjs") && (wanted?.includes(n.slice(0, -4)) ?? true)).sort()) {
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row("Exemplu SRL").click();
    await click("Lucrez cu societatea selectată");
    await title("Articole contabile");
    const { default: run } = await import(new URL(name, parts));
    try {
      await run({ page, screen, go, title, row, fill, click, pick, said, cellOf, amounts, range, shot, settled, asks, asked, login, questions, problems });
      console.log(`part ${name} passed`);
    } catch (error) {
      // `KEEP_GOING=1` tells every part that fails, instead of the first one only.
      if (!process.env.KEEP_GOING) throw error;
      failed.push(name);
      console.log(`part ${name} FAILED: ${error.stack.split("\n").filter((l) => !/node:internal/.test(l)).slice(0, 14).join("\n")}`);
      await page.screenshot({ path: `${shots ?? "."}/esec-${name}.png` });
      answer = true;
      await page.reload();
      await page.locator("dialog.choose").getByRole("button", { name: "Configurare societăți" }).click();
      await title("Configurare societăți");
    }
  }
  assert.deepEqual(failed, []);

  assert.deepEqual(problems, []);
  assert.equal(questions.filter((q) => !q.includes("4427")).length, 0, questions.join("; "));
  console.log("UI test passed");
} catch (error) {
  await shot("esec");
  console.log("screen text:", (await screen.innerText()).slice(0, 600), "\nmessage:", await page.locator("#message").innerText(), "\nproblems:", problems);
  throw error;
} finally {
  await browser.close();
}
