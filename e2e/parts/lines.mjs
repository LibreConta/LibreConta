// The amounts of a document line follow what is typed last, as seen in the reference program: a value or a total
// gives the price back, and a VAT typed over the computed one moves the value, not the total.
import assert from "node:assert/strict";

export default async ({ screen, go, title, row, fill, click, said, settled, range, asks, asked }) => {
  const field = (name) => screen.locator(`.form [name="${name}"]`).first();
  const type = async (name, text) => {
    await field(name).fill(text);
    await field(name).press("Tab");
    await settled();
  };
  const shows = async (expected) => {
    const found = {};
    for (const name of Object.keys(expected)) found[name] = Number(await field(name).inputValue());
    assert.deepEqual(found, expected);
  };

  for (const menu of ["Intrări", "Ieșiri"]) {
    await go("Operații", menu);
    await title(menu);
    await range("2026-03-01", "2026-03-31");
    await click("Adaug");
    await fill({ number: "LINII1", date: "2026-03-20" });
    await field("partner").selectOption({ index: 1 });
    await click("Salvez");
    await said("Documentul LINII1 a fost salvat");
    await click("Adaug linie");
    await fill({ name: "Proba" });
    await type("quantity", "6");
    await type("price", "100");
    await shows({ value: 600, total: 726, vat: 126 });
    await type("total", "100");
    await shows({ value: 82.64, total: 100, vat: 17.36, price: 13.7733 });
    await type("value", "100");
    await shows({ value: 100, total: 121, vat: 21, price: 16.6667 });
    await type("quantity", "1");
    await type("price", "100");
    await type("vat", "20.99");
    await shows({ value: 100.01, total: 121, vat: 20.99 });
    await field("vat").fill("20.98");
    await click("Salvez");
    await said("Linia a fost salvată");
    await screen.locator("tbody tr", { hasText: "Proba" }).filter({ hasText: "100.02" }).filter({ hasText: "20.98" }).waitFor();
    await row("LINII1").click();
    await asks(() => click("Șterg"));
    asked(/Ștergeți documentul/);
    await settled();
  }
};
