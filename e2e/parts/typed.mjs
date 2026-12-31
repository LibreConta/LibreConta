// Three documents typed with the keyboard alone, as they were typed in the reference program in the
// recorded session of February 2026, and the entries that the reference program made of them. The cells and the
// letters are those of the reference program: a document starts at its number, a whole date goes on by itself.
import assert from "node:assert/strict";

const PURCHASE = [["6022", "401.00001", "200.00"], ["628", "401.00001", "100.00"], ["4426", "401.00001", "42.00"], ["4426", "401.00001", "21.00"], ["6022", "4426", "21.00"]];
const SALE = [["4111.00001", "707", "255.50"], ["4111.00001", "4427", "53.66"]];
const ENTRY = [["607", "371", "1000.00"]];

export default async ({ page, screen, title, said, settled, range }) => {
  const { keyboard } = page;
  const type = async (...keys) => {
    for (const key of keys) {
      if (/^(Shift\+Tab|Tab|Enter|Escape|F\d+|Alt\+.|End)$/.test(key)) await keyboard.press(key);
      else await keyboard.type(key);
      await page.waitForTimeout(40);
    }
  };
  const opened = async () => { await screen.locator(".form.inline").waitFor(); await settled(); };
  const line = async (...keys) => {
    await type("Alt+d");
    await opened();
    await type(...keys, "Alt+s");
    await said("Linia a fost salvată");
    await settled();
  };
  /** What the journal has for a document, without what an entry in lines adds as its head. */
  const booked = (number) => page.evaluate(async (number) => {
    const { book } = await import("/ui.js");
    const rows = await book("GET", "/entries?from=2026-04-01&to=2026-04-30");
    return rows.filter((r) => r.document === number).map((r) => [r.debit, r.credit, r.amount]).sort();
  }, number);

  // The purchase FF10: 3 x 33.3333 of a service, and fuel with half of the VAT deductible.
  await type("F3");
  await title("Intrări");
  await range("2026-04-01", "2026-04-30");
  await type("Alt+a");
  await opened();
  await type("FF10T", "Tab", "1", "Tab", "Tab", "Tab", "05042026", "Alt+s");
  await said("Documentul FF10T a fost salvat");
  await settled();
  await line("Tab", "SERVICII PAZA", "Tab", "Tab", "Tab", "3", "Tab", "33.3333", "Tab", "Tab", "Tab", "Tab", "Tab", "628", "Tab");
  await line("Tab", "MOTORINA", "Tab", "LITRI", "Tab", "Tab", "1", "Tab", "200", "Tab", "Tab", "Tab", "Tab", "N", "Tab", "6022", "Tab");
  await type("Alt+v");
  await said(/^Validat$/);
  assert.deepEqual(await booked("FF10T"), [...PURCHASE].sort(), "the purchase is booked as in the reference program");

  // The sale of ten pieces at 25.55, with the number that the program gives.
  await type("F4");
  await title("Ieșiri");
  await range("2026-04-01", "2026-04-30");
  await type("Alt+a");
  await opened();
  await type("V1T", "Tab", "1", "Tab", "Tab", "Tab", "12042026", "Alt+s");
  await said("Documentul V1T a fost salvat");
  await settled();
  await line("Tab", "MARFA X", "Tab", "Tab", "Tab", "10", "Tab", "25.55", "Tab", "Tab", "Tab", "Tab", "707", "Tab");
  await type("Alt+v");
  await said(/^Validat$/);
  assert.deepEqual(await booked("V1T"), [...SALE].sort(), "the sale is booked as in the reference program");

  // An entry of the accountant.
  await page.evaluate(async () => (await import("/ui.js")).open("entries"));
  await title("Articole contabile");
  await type("Alt+a");
  await opened();
  await type("20042026", "D1T", "Tab", "607", "Tab", "371", "Tab", "1000", "Tab", "Alt+s");
  await said(/salvat/);
  await settled();
  assert.deepEqual(await booked("D1T"), ENTRY, "the entry is the one that was typed");
};
