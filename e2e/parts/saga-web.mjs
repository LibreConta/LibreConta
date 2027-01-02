// A company begins from SAGA WEB. Nobody asks the service itself: a stand-in of this file answers as
// its public documentation says, with a new key and a question that comes too early. The program
// asks it when it was started with `LIBRECONTA_SAGA_WEB_PROBA=http://127.0.0.1:PORT`, which only a
// trial build hears.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { crc32 } from "node:zlib";

/** A ZIP with one file, not packed. */
function zipped(name, text) {
  const [title, body] = [Buffer.from(name), Buffer.from(text)];
  const numbers = (...parts) => Buffer.concat(parts.map(([size, value]) => { const b = Buffer.alloc(size); b.writeUIntLE(value, 0, size); return b; }));
  const sizes = [[4, crc32(body)], [4, body.length], [4, body.length], [2, title.length], [2, 0]];
  const file = Buffer.concat([numbers([4, 0x04034b50], [2, 20], [2, 0], [2, 0], [4, 0], ...sizes), title, body]);
  const entry = Buffer.concat([numbers([4, 0x02014b50], [2, 20], [2, 20], [2, 0], [2, 0], [4, 0], ...sizes, [2, 0], [2, 0], [2, 0], [4, 0], [4, 0]), title]);
  return Buffer.concat([file, entry, numbers([4, 0x06054b50], [2, 0], [2, 0], [2, 1], [2, 1], [4, entry.length], [4, file.length], [2, 0])]);
}
const xml = (row) => Object.entries(row).map(([name, value]) => `<${name}>${value}</${name}>`).join("");
const lists = {
  Clienti: [{ Cod: "00001", Denumire: "CLIENT EXEMPLU SRL", Cod_fiscal: "RO12345678", Tara: "RO", Judet: "B", Localitate: "SECTOR1", Discount: "0.00" }],
  Furnizori: [{ Cod: "00001", Denumire: "FURNIZOR EXEMPLU SRL", Cod_fiscal: "RO87654321", Tara: "RO", Localitate: "Cluj-Napoca", Judet: "CJ" }],
  Grupe: [],
  Gestiuni: [{ Cod: "0001", Denumire: "Magazie centrala", Gestionar: "Popescu Ion" }],
  Articole: [{ Cod: "00001", Denumire: "Surub M8", UM: "BUC", Tip: "01", TVA: "21.00", Pret: "2.50", Pret_TVA: "3.03" }, { Cod: "00002", Denumire: "", UM: "BUC", Tip: "01" }],
};
const account = ([CONT, TIP, debit, credit]) => {
  const net = debit - credit;
  return { CONT, DENUMIRE: `CONT ${CONT}`, TIP, DEB_INIT: 0, CRED_INIT: 0, CRED_PREC: 0, DEB_PREC: 0, RULAJ_D: debit, RULAJ_C: credit, TOTAL_DEB: debit, TOTAL_CRED: credit, FIN_D: TIP === "A" ? net : 0, FIN_C: TIP === "A" ? 0 : -net };
};
const balance = [["1012", "P", 0, 200], ["371", "A", 1500, 0], ["401", "P", 100, 1400], ["401.00001", "P", 100, 1400], ["4111", "A", 900, 850], ["4111.00001", "A", 900, 850], ["5121", "A", 50, 100]];
const stock = [{ GESTIUNE: "0001", DEN_GEST: "Magazie centrala", DENUMIRE: "Surub M8", COD_ART: "00001", UM: "BUC", TIP: "01", DEN_TIP: "Marfuri", CONT: "371", CANT_FIN: "600", PRET_MEDIU: "2.5", VALOARE: "1500" }];

/** The service with one good key, which the first answer changes. The stock is asked too early once. */
function service() {
  const own = { key: "CHEIE-DE-PROBA-1", asked: [], early: true };
  own.server = createServer((question, answer) => {
    const [path, period] = question.url.split("?");
    own.asked.push(question.url);
    const say = (status, type, body, headers = {}) => answer.writeHead(status, { "Content-Type": type, ...headers }).end(body);
    const refuse = (status, error, headers) => say(status, "application/json", JSON.stringify({ success: false, error, data: "" }), headers);
    if (question.headers.authorization !== `Bearer ${own.key}` || question.headers["x-saga-cod-fiscal"] !== "12345674") return refuse(401, "Cheie de acces blocata.");
    const renewed = own.key.endsWith("1") ? { "X-Saga-Refresh-Token": own.key = "CHEIE-DE-PROBA-2" } : {};
    const name = path.replace("/Export/Get", "");
    if (lists[name]) {
      if (!lists[name].length) return refuse(400, `Nu exista nicio inregistrare in nomenclatorul ${name}.`, renewed);
      return say(200, "application/zip", zipped(`${name}.xml`, `<?xml version="1.0" encoding="utf-8"?><${name}>${lists[name].map((row) => `<Linie>${xml(row)}</Linie>`).join("")}</${name}>`), renewed);
    }
    assert.match(period, /^dataStart=01\.04\.2026&dataEnd=30\.04\.2026/);
    if (path.endsWith("GetBalanta")) return say(200, "application/xml", `<Balanta>${balance.map((row) => `<LinieBalantaXML>${xml(account(row))}</LinieBalantaXML>`).join("")}</Balanta>`);
    if (own.early) {
      own.early = false;
      return refuse(429, "Too Many Requests", { "Retry-After": "4" });
    }
    return say(200, "application/xml", `<Situatie>${stock.map((row) => `<LinieSituatieXML>${xml(row)}</LinieSituatieXML>`).join("")}</Situatie>`);
  });
  return own;
}

export default async function sagaWeb({ page, screen, go, title, row, click, shot, settled, asks, asked }) {
  const place = process.env.LIBRECONTA_SAGA_WEB_PROBA;
  if (!place) return console.log("no LIBRECONTA_SAGA_WEB_PROBA: beginning from SAGA WEB was not tried");
  const firm = await page.evaluate(async () => (await import("/ui.js")).app.firm.code);
  const { trial } = await page.evaluate(async (code) => (await import("/auth.js")).api("GET", `/api/saga/web/${code}`), firm);
  assert.equal(trial, true, "the program would ask the service itself: start a trial build with LIBRECONTA_SAGA_WEB_PROBA");
  const web = service();
  await new Promise((ready) => { web.server.listen(Number(new URL(place).port), "127.0.0.1", ready); });
  try {
    await page.evaluate(async () => (await import("/ui.js")).call("POST", "", { name: "Din Web SRL", tax_code: "12345674", county: "Cluj", city: "Cluj-Napoca", address: "Str. Memorandumului nr. 1", trade_register: "J12/100/2025", caen: "6201" }));
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row("Din Web SRL").click();
    await click("Lucrez cu societatea selectată");
    await go("Administrare", "Preluare din SAGA C");
    await title("Preluare din SAGA C");
    const part = screen.getByRole("region", { name: "Din SAGA WEB" });
    await part.scrollIntoViewIfNeeded();
    await shot("din-saga-web");
    const dialog = page.locator("dialog.for-web");
    const press = (name) => dialog.getByRole("button", { name, exact: true }).click();
    const open = async () => {
      await part.getByRole("button", { name: "Citesc cu o cheie de acces..." }).click();
      await dialog.waitFor();
    };
    await open();
    const key = dialog.locator('[name="key"]');
    assert.equal(await key.getAttribute("type"), "password");
    const month = dialog.getByLabel("Luna de începere").first();
    await month.fill("05.2026");
    await month.press("Tab");
    await dialog.getByText("sunt cele de la 30.04.2026").waitFor();

    // A key that is not good is told at once, and the balance is not asked for with it.
    await key.fill("ALTA-CHEIE");
    await press("Citesc din SAGA WEB");
    await dialog.getByRole("alert").filter({ hasText: "nu a primit cheia (Cheie de acces blocata.)" }).waitFor();
    assert.equal(web.asked.length, 1);

    await key.fill("CHEIE-DE-PROBA-1");
    await press("Citesc din SAGA WEB");
    await dialog.getByText("o singură dată la 10 minute").waitFor();
    const words = dialog.locator("p.working");
    assert.equal(await words.getAttribute("role"), "status");
    assert.equal(await words.textContent(), "SAGA WEB cere o pauză înainte de a da stocurile.");
    await shot("din-saga-web-asteapta");
    // It goes on with the window closed.
    await press("Închid");
    await open();
    await dialog.locator("table.came").waitFor({ timeout: 20000 });
    assert.equal(web.asked.length, 9);
    assert.equal(await key.inputValue(), "CHEIE-DE-PROBA-2");
    assert.equal(await key.getAttribute("autocomplete"), "new-password");
    await dialog.getByText("SAGA WEB a schimbat cheia").waitFor();
    assert.equal(await words.textContent(), "Citirea s-a terminat. Nu s-a scris încă nimic.");
    const cells = await dialog.locator("table.came tr", { hasText: "Articole" }).last().locator("td").allTextContents();
    assert.deepEqual(cells, ["2", "1", "0", "1"]);
    await dialog.locator("li.bad", { hasText: "Articolul 00002: Câmpul „Denumire” este obligatoriu" }).waitFor();
    await dialog.locator("p.good", { hasText: "Soldurile de la 30.04.2026 sunt la fel ca în SAGA WEB: 7 conturi" }).waitFor();
    await dialog.locator("p.good", { hasText: "o poziție, în valoare de 1 500.00 lei" }).waitFor();
    await shot("din-saga-web-verificat");
    await key.fill("CHEIA-MEA-NOUA");
    await press("Verific din nou");
    await settled();
    assert.equal(await key.inputValue(), "CHEIA-MEA-NOUA", "what the user types stays");
    await key.fill("CHEIE-DE-PROBA-1");
    await press("Verific din nou");
    await settled();
    assert.equal(web.asked.length, 9, "the service is not asked again");

    await press("Scriu în societate");
    await dialog.getByText("Datele sunt în societate").waitFor();
    assert.equal(await dialog.getByRole("button", { name: "Scriu în societate" }).isVisible(), false);
    await shot("din-saga-web-scris");
    await settled();
    await press("Închid");

    // The books work from May on, with the stock that came.
    await go("Administrare", "Preluare stocuri inițiale");
    await title("Preluare stocuri inițiale");
    await row("Surub M8").waitFor();
    await go("Fișiere", "Clienți");
    await title("Clienți");
    await row("CLIENT EXEMPLU SRL").waitFor();

    // A second time only the lists can come, and what is here stays.
    await go("Administrare", "Preluare din SAGA C");
    await title("Preluare din SAGA C");
    await open();
    const balances = dialog.getByLabel("Soldurile conturilor");
    assert.deepEqual([await balances.isChecked(), await balances.isDisabled()], [false, true]);
    await dialog.getByLabel("Stocurile").uncheck();
    await press("Citesc din SAGA WEB");
    await dialog.locator("table.came").waitFor();
    assert.equal(web.asked.length, 14);
    await press("Închid");

    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row("Din Web SRL").click();
    await asks(() => screen.getByRole("button", { name: "Șterg" }).click());
    asked(/Din Web/);
    await page.locator("dialog.choose").getByRole("button", { name: "Configurare societăți" }).click();
    await title("Configurare societăți");
  } finally {
    web.server.close();
    web.server.closeAllConnections();
  }
}
