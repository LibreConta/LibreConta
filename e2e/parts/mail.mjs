// E-mail through an SMTP server: the page "Mail", the unpaid invoices of all customers, an
// invoice, a printed list and the Intrastat declaration. The server is a stand-in of this
// computer, so no message leaves it. Removes the settings and the address at the end.
import assert from "node:assert/strict";
import { createServer } from "node:net";

/** A relay of this computer: no encryption and no password, as the program allows there. */
async function smtp() {
  const received = [];
  const server = createServer((socket) => {
    let buffer = "";
    let message = { to: [] };
    let data = null;
    const say = (text) => socket.write(`${text}\r\n`);
    socket.on("error", () => {});
    socket.on("data", (chunk) => {
      buffer += chunk.toString("latin1");
      for (let at; (at = buffer.indexOf("\r\n")) >= 0;) {
        const line = buffer.slice(0, at);
        buffer = buffer.slice(at + 2);
        if (data && line !== ".") data.push(line);
        else if (data) {
          received.push({ ...message, data: data.join("\r\n") });
          data = null;
          say("250 ok");
        } else if (line.startsWith("EHLO")) say("250 test");
        else if (line.startsWith("MAIL FROM:")) { message = { to: [] }; say("250 ok"); }
        else if (line.startsWith("RCPT TO:")) { message.to.push(line.slice(9, -1)); say("250 ok"); }
        else if (line === "DATA") { data = []; say("354 go"); }
        else if (line === "QUIT") socket.end("221 bye\r\n");
        else say("502 no");
      }
    });
    say("220 test");
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { received, port: server.address().port, close: () => server.close() };
}

/** The decoded text and attachments of a message. */
const parts = (message) => message.data.split("--=_libreconta_parte").slice(1, -1)
  .map((block) => Buffer.from(block.split("\r\n\r\n")[1], "base64").toString("utf8"));

export default async function mail({ page, screen, go, title, row, click, said, shot, settled, asks, asked }) {
  const panel = page.locator("dialog.panel");
  const preview = page.locator("dialog.preview");
  const server = await smtp();
  const address = async (value) => {
    await page.keyboard.press("F12");
    await title("Clienți");
    await row("Client Test SRL").click();
    await click("Modific");
    await settled();
    await screen.locator('.form [name="email"]').fill(value);
    await click("Salvez");
    await said("salvat");
  };
  const maintenance = async () => {
    await go("Administrare", "Întreținere BD");
    await title("Întreținerea bazei de date");
    await click("Mail");
    await screen.locator('.form [name="server"]').waitFor();
    await settled();
  };
  const range = async () => {
    await settled();
    await screen.locator('.bar [name="to"]').fill("2026-03-31");
    await screen.locator('.bar [name="from"]').fill("2026-01-01");
    await settled();
    await page.waitForTimeout(150);
    await settled();
  };
  /** The window of a printed page: one recipient, then the question and the message. */
  const sendPage = async (to) => {
    await panel.locator('[name="to"]').fill(to);
    await asks(() => panel.getByRole("button", { name: "Trimit", exact: true }).click());
    asked(/Trimit „.*” de pe adresa firma@exemplu\.ro către/);
    await said("Mesaj trimis");
  };

  await address("client@exemplu.ro");

  // The settings are saved only when the test message goes.
  await maintenance();
  await screen.locator('.form [name="server"]').fill("127.0.0.1");
  await screen.locator('.form [name="address"]').fill("firma@exemplu.ro");
  await screen.locator('.form [name="port"]').fill(String(server.port));
  await screen.locator('.form [name="ssl"]').uncheck();
  await click("Test");
  await said("setările au fost salvate");
  await screen.getByRole("button", { name: "Aplică aceleași setări pentru toate firmele din program" }).waitFor();
  assert.deepEqual(server.received[0].to, ["firma@exemplu.ro"]);
  await shot("mail-setari");

  // One message for each customer with a balance, with the progress and the results.
  await go("Situații", "Situație clienți");
  await title("Situație clienți");
  await range();
  await asks(() => click("E-mail"));
  asked(/Trimit 1 mesaje cu facturile neachitate.*Client Test SRL \(client@exemplu\.ro\)/);
  await panel.getByText("Gata: 1 din 1 mesaje trimise").waitFor();
  await panel.locator("tbody tr", { hasText: "Client Test SRL" }).getByText("trimis", { exact: true }).waitFor();
  await shot("mail-trimitere");
  await panel.getByRole("button", { name: "Închid" }).click();
  const statement = server.received[1];
  assert.deepEqual(statement.to, ["client@exemplu.ro"]);
  assert.match(statement.data, /filename="facturi-neachitate-Client-Test-SRL\.html"/);
  assert.match(parts(statement)[1], /Facturi neachitate[\s\S]*Client Test SRL/);

  // The page of one partner sends his invoices alone.
  await row("Client Test SRL").click();
  await settled();
  await click("Facturi - Client Test SRL");
  await settled();
  await asks(() => click("E-mail"));
  asked(/Trimit 1 mesaje cu facturile neachitate.*Client Test SRL/);
  await panel.getByText("Gata: 1 din 1 mesaje trimise").waitFor();
  await panel.getByRole("button", { name: "Închid" }).click();
  assert.deepEqual(server.received[2].to, ["client@exemplu.ro"]);
  await click("Situație generală");

  // The envelope of the invoices.
  await page.keyboard.press("F4");
  await title("Ieșiri");
  await range();
  await row("Client Test SRL").click();
  await settled();
  await asks(() => click("E-mail client"));
  asked(/Trimit „Factură.*către client@exemplu\.ro/);
  await said("Factura a fost trimisă");
  const invoice = server.received[3];
  assert.match(parts(invoice)[1], /Furnizor[\s\S]*Client Test SRL/);

  // A printed list, to a typed address.
  await click("Imprimare");
  await panel.getByRole("button", { name: "E-mail", exact: true }).click();
  await sendPage("altcineva@exemplu.ro");
  assert.deepEqual(server.received[4].to, ["altcineva@exemplu.ro"]);
  assert.match(parts(server.received[4])[1], /<table/);
  await panel.getByRole("button", { name: "Renunț" }).click();

  // The Intrastat declaration from its preview.
  await go("Diverse", "Declarația Intrastat");
  await title("Declarația Intrastat");
  await click("Previzualizare și e-mail");
  const [excel] = await Promise.all([page.waitForEvent("download"), preview.getByRole("button", { name: "Export Excel" }).click()]);
  assert.equal(excel.suggestedFilename(), "declaratia-statistica-intrastat.xlsx");
  await preview.getByRole("button", { name: "E-mail", exact: true }).click();
  await sendPage("statistica@exemplu.ro");
  assert.match(server.received[5].data, /filename="declaratia-statistica-intrastat\.html"/);
  await preview.getByRole("button", { name: "Închid" }).click();

  // As before: no server, so drafts again.
  await maintenance();
  await asks(() => click("Șterg setările"));
  asked(/Ștergeți setările serverului de mail/);
  await said("Setările de mail au fost șterse");
  await click("Salvare / Indexare");
  await settled();
  await go("Situații", "Situație clienți");
  await title("Situație clienți");
  await screen.getByRole("button", { name: "E-mail (ciorne)" }).waitFor();
  await address("");
  server.close();
}
