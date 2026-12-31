// The online services, with nothing that reaches them: what is off says so and sends
// nothing, what an Admin turns on asks first and never shows a secret, and what is made on
// this computer works (the second source of rates, a statement from an XML file, a payment
// link of euPlătesc). No step may need a network.
import assert from "node:assert/strict";

export default async function online({ page, screen, go, title, row, click, said, shot, settled, asks, asked }) {
  const failed = (text) => page.locator("#message .error", { hasText: text }).waitFor();
  const panel = page.locator("dialog.panel");
  const period = (from, to) => page.evaluate(async (value) => Object.assign((await import("/ui.js")).app, value), { from, to });
  const service = (name, root = screen) => root.locator(`fieldset[data-service="${name}"]`);
  const secret = "cs_secretul_de_proba";

  // The register of ANAF is off: the buttons say how to turn it on.
  await page.keyboard.press("F12");
  await title("Clienți");
  await click("Verificare toți clienții");
  await failed(/Conexiunea cu ANAF este oprită/);
  await row("Client Test SRL").click();
  await click("Verificare");
  await failed(/Conexiunea cu ANAF este oprită/);
  assert.match(await screen.getByRole("button", { name: "Verificare toți clienții" }).getAttribute("title"), /Se trimite numai codul fiscal|se trimite numai codul fiscal/);

  // What the screens do with an answer of the register. The test gives the answer in place of
  // the server, so the program asks nobody.
  const everyone = { id: 1, code: "00001", name: "Client Test SRL", tax_code: "RO1243", outcome: "verified", message: "plătitor de TVA" };
  await page.route("**/partner-checks/customers", (route) => route.request().method() === "POST"
    ? route.fulfill({ json: { results: [everyone], next: null, left: 0 } })
    : route.continue());
  await click("Verificare toți clienții");
  await screen.getByText("Verificați: 1, necunoscuți: 0, omiși: 0, erori: 0. La ANAF se trimite numai codul fiscal.").waitFor();
  await screen.locator("td", { hasText: "plătitor de TVA" }).waitFor();
  await page.unroute("**/partner-checks/customers");

  // A typed fiscal code of a new supplier fills the form. Nothing is saved.
  const register = { name: "FURNIZOR DIN REGISTRU SRL", address: "Str. Lungă nr. 7", city: "Cluj-Napoca", county: "CJ", trade_register: "J12/5/2020" };
  await page.route("**/partner-lookup", (route) => route.fulfill({ json: { tax_code: "RO99990001", register } }));
  await page.keyboard.press("F3");
  await title("Intrări");
  await click("Adaug");
  await settled();
  const search = screen.getByLabel("Caută furnizor");
  await search.fill("99990001");
  await asks(() => search.press("Enter"));
  asked(/Îl adăugăm/);
  await page.waitForFunction((name) => document.querySelector('dialog.panel [name="name"]')?.value === name, register.name);
  assert.equal(await panel.locator('[name="tax_code"]').inputValue(), "RO99990001");
  assert.equal(await panel.locator('[name="trade_register"]').inputValue(), register.trade_register);
  await panel.getByRole("button", { name: "Renunț" }).click();
  await panel.waitFor({ state: "detached" });
  await page.unroute("**/partner-lookup");
  // The new purchase is left too.
  await click("Renunț");

  // The second source of rates, chosen by the Admin. Nothing is fetched.
  await go("Administrare", "Cursuri valutare");
  await title("Cursuri valutare");
  await screen.locator('[name="source"]').selectOption("ecb");
  await click("Salvez sursa și preluarea automată");
  await said("Sursa cursului a fost salvată");
  await screen.getByRole("button", { name: "Preluare de la BCE" }).waitFor();
  await screen.getByText("Contabilitatea cere de regulă cursul BNR").waitFor();
  await shot("cursuri-bce");
  await settled();
  await screen.locator('[name="source"]').selectOption("bnr");
  await click("Salvez sursa și preluarea automată");
  await screen.getByRole("button", { name: "Preluare de la BNR" }).waitFor();

  // The stock of a shop: not configured, so nothing leaves; the connection is a question.
  await go("Situații", "Situație stocuri");
  await title("Situație stocuri");
  await click("Export în magazin online");
  const woo = service("woocommerce");
  await woo.getByText("Neconectat").waitFor();
  await click("Trimit stocul");
  await failed(/nu este configurată/);
  await woo.locator('[name="address"]').fill("http://magazin.exemplu.ro");
  await woo.locator('[name="user"]').fill("ck_proba");
  await woo.locator('[name="secret"]').fill(secret);
  await woo.getByRole("button", { name: "Salvez conexiunea" }).click();
  await failed(/https/);
  await woo.locator('[name="address"]').fill("https://magazin.exemplu.ro/shop");
  await asks(() => woo.getByRole("button", { name: "Salvez conexiunea" }).click());
  asked(/Porniți conexiunea cu WooCommerce/);
  await woo.getByText("Conectat (magazin.exemplu.ro)").waitFor();
  await settled();
  assert.equal(await woo.locator('[name="secret"]').inputValue(), "", "a stored secret is not shown");
  assert.equal((await page.content()).includes(secret), false);
  await shot("magazin-online");
  await asks(() => woo.getByRole("button", { name: "Șterg conexiunea" }).click());
  asked(/Ștergeți conexiunea cu WooCommerce/);
  await woo.getByText("Neconectat").waitFor();

  // The orders of a shop, from the sales.
  await page.keyboard.press("F4");
  await title("Ieșiri");
  await click("Import din magazine online");
  await click("Preiau comenzile");
  await failed(/nu este configurată/);
  await click("Închid importul");

  // The bank journal: the courier is not configured; a file of collections is read.
  await page.keyboard.press("F6");
  await title("Jurnal de bancă");
  await click("Import extras");
  await service("dpd").getByText("Neconectat").waitFor();
  await click("Preiau extrasul DPD");
  await failed(/DPD nu este configurată/);
  const xml = "<Incasari><Linie><Data>25.03.2026</Data><Numar>XML-1</Numar><Suma>12.34</Suma><Cont>5121</Cont>"
    + "<Explicatie>virament</Explicatie><CodFiscal>1243</CodFiscal></Linie></Incasari>";
  await screen.getByLabel("Extras de cont").setInputFiles({ name: "I_25-03-2026.xml", mimeType: "application/xml", buffer: Buffer.from(xml) });
  await screen.locator('[aria-label="Cont XML-1"]').waitFor();
  await screen.locator("td", { hasText: "Client Test SRL" }).first().waitFor();
  await shot("extras-xml");
  await click("Închid");

  // A payment link of euPlătesc is made here and printed on the invoice.
  await period("2026-01-01", "2026-12-31");
  const sale = await page.evaluate(async () => {
    const { book } = await import("/ui.js");
    const rows = await book("GET", "/documents?direction=out&from=2026-01-01&to=2026-12-31");
    return rows.find((d) => d.validated && Number(d.unpaid) > 0);
  });
  assert.ok(sale, "a validated sale with money still to collect");
  await page.keyboard.press("F4");
  await title("Ieșiri");
  const chosen = screen.locator("tbody tr").filter({ has: page.locator(`td:text-is("${sale.number}")`) }).filter({ hasText: sale.partner_name }).first();
  await chosen.click();
  const more = () => panel.getByRole("button", { name: "Mai multe" }).click();
  await click("Tipărire factură");
  await more();
  await panel.getByText("Conexiuni pentru plăți").click();
  const euplatesc = service("euplatesc", panel);
  await euplatesc.locator('[name="user"]').fill("testaccount");
  await euplatesc.locator('[name="secret"]').fill("00112233445566778899AABBCCDDEEFF");
  await asks(() => euplatesc.getByRole("button", { name: "Salvez conexiunea" }).click());
  asked(/Porniți conexiunea cu euPlătesc/);
  await euplatesc.getByText("Conectat.").waitFor();
  await panel.getByRole("button", { name: "Renunț" }).click();
  await panel.waitFor({ state: "detached" });
  await click("Tipărire factură");
  await more();
  await panel.getByRole("button", { name: "Creez link euPlătesc" }).click();
  await panel.getByText(/Link euplatesc: https:\/\/secure\.euplatesc\.ro\//).waitFor();
  await shot("link-de-plata");
  await panel.getByRole("button", { name: "Accept" }).click();
  await page.locator("body > .sheet .pay-link", { hasText: "secure.euplatesc.ro" }).waitFor({ state: "attached" });
  await click("Tipărire factură");
  await more();
  await panel.getByRole("button", { name: "Șterg linkul" }).click();
  await panel.getByText(/Link euplatesc:/).waitFor({ state: "detached" });
  await panel.getByText("Conexiuni pentru plăți").click();
  await asks(() => service("euplatesc", panel).getByRole("button", { name: "Șterg conexiunea" }).click());
  asked(/Ștergeți conexiunea cu euPlătesc/);
  await service("euplatesc", panel).getByText("Neconectat").waitFor();
  await panel.getByRole("button", { name: "Renunț" }).click();
  await panel.waitFor({ state: "detached" });

  // Without an access code, the first opening asks for it; "Renunț" opens the screen.
  await go("Operații", "e-Facturi");
  await title("e-Facturi");
  const access = screen.locator("fieldset.access");
  await access.waitFor();
  await shot("cod-acces-efactura");
  await access.getByRole("button", { name: "Continui fără ANAF" }).click();
  await access.waitFor({ state: "detached" });
  await click("Import primite");
  await screen.getByRole("button", { name: "Preiau fișierul" }).waitFor();
  await settled();
  assert.equal(await access.count(), 0, "it stays away");

  await go("Diverse", "e-Transport");
  await title("e-Transport");
  await access.waitFor();
  await access.getByRole("button", { name: "Generează cod acces" }).click();
  await screen.locator("h2", { hasText: "Conexiunea cu ANAF (SPV)" }).waitFor();
  await screen.getByRole("button", { name: "Cod de acces SPV" }).waitFor();
  await settled();

  // A typed fiscal code of a new partner of a notification. The test answers for the server
  // and keeps what the screen would have saved.
  let saved = null;
  const books = /\/companies\/\d{4}\/(suppliers|customers)$/;
  await page.route("**/partner-lookup", (route) => route.fulfill({ json: { tax_code: "RO99990001", register } }));
  await page.route(books, (route) => {
    if (route.request().method() !== "POST") return route.continue();
    saved = { ...route.request().postDataJSON(), id: 1 };
    return route.fulfill({ json: saved });
  });
  await page.route("**/partner-verification/**", (route) => route.fulfill({ json: { partner: saved } }));
  await go("Diverse", "e-Transport");
  await title("e-Transport");
  await click("Adaug");
  await settled();
  const partner = screen.locator('.form [name="partner_name"]');
  await partner.fill("99990001");
  await asks(() => partner.press("Tab"));
  asked(/Îl adăugăm/);
  await page.waitForFunction((name) => document.querySelector('#screen .form [name="partner_name"]')?.value === name, register.name);
  assert.equal(await screen.locator('.form [name="partner_code"]').inputValue(), "99990001");
  assert.deepEqual([saved.tax_code, saved.address, saved.trade_register], ["RO99990001", register.address, register.trade_register]);
  await settled();
  await page.unroute("**/partner-lookup");
  await page.unroute(books);
  await page.unroute("**/partner-verification/**");
  // The notification is left without saving.
  await screen.locator(".form[data-dirty]").evaluateAll((forms) => forms.forEach((form) => delete form.dataset.dirty));
}
