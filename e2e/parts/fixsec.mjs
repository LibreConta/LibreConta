// What the security fixes changed in the browser: the REGES data can be deleted, an export holds
// no formula and the browser's XLSX reader does not believe the sizes of a file.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, click, said, fill, asks, asked }) => {
  await go("Operații", "REGES");
  await title("REGES");
  // The commands say what they do, and the documents carry the printer.
  for (const name of ["Fișier de mesaje pentru portal", "Transmit liniile bifate", "Preiau răspunsurile"]) await screen.getByRole("button", { name, exact: true }).waitFor();
  for (const name of ["Contract individual", "Act adițional / decizie pe linie", "Decizie de încetare", "Cerere de demisie", "Vechime (adeverință)", "Decizie nominalizare"]) {
    assert.equal(await screen.getByRole("button", { name, exact: true }).locator(".icon").count(), 1, name);
  }
  // A legal ground reads as in a decision, not as the code of the register.
  assert.deepEqual(await page.evaluate(async () => ["Art50LiteraB", "Art52Alin1LiteraC1", "Art56Alin1LitA", "Art54", "altceva"].map((await import("/people.js")).article)),
    ["art. 50 lit. b)", "art. 52 alin. (1) lit. c1)", "art. 56 alin. (1) lit. a)", "art. 54", "altceva"]);
  await click("Date de conectare");
  await screen.locator('.form [name="employer_id"]').waitFor();
  await fill({ employer_id: "A-9", user: "api", password: "secret-de-test" });
  await click("Salvez");
  await said("Datele de conectare au fost salvate");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="password"]')?.placeholder === "păstrată");
  await asks(() => click("Șterg datele de conectare"));
  asked(/Ștergeți datele de conectare REGES/);
  await said("Datele de conectare au fost șterse");
  await page.waitForFunction(() => document.querySelector('#screen .form [name="password"]')?.placeholder === "");

  const exported = await page.evaluate(async () => {
    const { formats } = await import("/export.js");
    const table = { titles: [" =titlu"], numeric: [false], rows: [["  =1+1"], ["\t@x"], ["a; -2"], ["fără = formulă"]] };
    return formats.csv[1](table).text();
  });
  assert.deepEqual(exported.split("\r\n"), [" '=titlu", "  '=1+1", "\t'@x", "a; '-2", "fără = formulă", ""]);

  const read = await page.evaluate(async () => {
    const { xlsxText } = await import("/staff.js");
    const { formats } = await import("/export.js");
    const encoder = new TextEncoder();
    const deflate = async (bytes) => new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(new CompressionStream("deflate-raw"))).arrayBuffer());
    const u16 = (n) => [n & 255, (n >> 8) & 255];
    const u32 = (n) => [...u16(n & 0xffff), ...u16(n >>> 16)];
    // An archive that declares 100 bytes for each of its parts.
    const zip = async (files) => {
      const parts = [];
      const directory = [];
      let offset = 0;
      for (const [name, text] of files) {
        const path = encoder.encode(name);
        const data = await deflate(encoder.encode(text));
        const common = [...u16(20), ...u16(0), ...u16(8), ...u32(0), ...u32(0), ...u32(data.length), ...u32(100), ...u16(path.length), ...u16(0)];
        parts.push(new Uint8Array([...u32(0x04034b50), ...common]), path, data);
        directory.push(new Uint8Array([...u32(0x02014b50), ...u16(20), ...common, ...u16(0), ...u16(0), ...u16(0), ...u32(0), ...u32(offset)]), path);
        offset += 30 + path.length + data.length;
      }
      const size = directory.reduce((sum, part) => sum + part.length, 0);
      const end = new Uint8Array([...u32(0x06054b50), ...u32(0), ...u16(files.length), ...u16(files.length), ...u32(size), ...u32(offset), ...u16(0)]);
      return new File([...parts, ...directory, end], "a.xlsx");
    };
    const outcome = async (file) => {
      try {
        return { length: (await xlsxText(file)).length };
      } catch (error) {
        return { error: error.message };
      }
    };
    const sheet = (rows) => `<worksheet><sheetData>${rows}</sheetData></worksheet>`;
    const inline = (length) => `<row><c t="inlineStr"><is><t>${"A".repeat(length)}</t></is></c></row>`;
    const shared = `<sst><si><t>${"B".repeat(1_000_000)}</t></si></sst>`;
    const repeated = (rows) => zip([["xl/sharedStrings.xml", shared], ["xl/worksheets/sheet1.xml", sheet('<row><c t="s"><v>0</v></c></row>'.repeat(rows))]]);
    const table = { titles: ["Nume", "Data"], numeric: [false, false], rows: [["Pop", "2026-01-05"]] };
    return {
      written: await xlsxText(new File([formats.xlsx[1](table)], "a.xlsx")),
      bomb: await outcome(await zip([["xl/worksheets/sheet1.xml", sheet(inline(30_000_000))]])),
      many: await outcome(await repeated(6000)),
      few: await outcome(await repeated(10)),
    };
  });
  assert.equal(read.written, "Nume;Data\r\nPop;2026-01-05");
  assert.match(read.bomb.error, /prea mare/);
  assert.match(read.many.error, /prea mare/);
  // Each of the ten cells is cut to 4 000 letters.
  assert.equal(read.few.length, 10 * 4000 + 9 * 2);
};
