// Turns the rows of a table into CSV, TXT, XML or XLSX files, without any library.
// A table is `{ titles, numeric, rows }`, with every cell already as text.

const plain = (text) => text.replace(/[\s\u00a0]/g, "");
const isNumber = (text) => /^-?\d+(\.\d+)?$/.test(plain(text)) && !/^-?0\d/.test(plain(text));

/**
 * A spreadsheet would run a text that starts like a formula, so it is quoted. A program that
 * splits at another separator would see such a start inside the text too.
 */
const inert = (text, numeric) => (numeric && isNumber(text) ? plain(text) : text.replace(/((?:^|[;,\t\r\n])\s*)(?=[=+\-@])/g, "$1'"));

const separated = ({ titles, numeric, rows }, separator) => [titles.map((t) => [t, false]), ...rows.map((r) => r.map((c, i) => [c, numeric[i]]))]
  .map((row) => row.map(([cell, number]) => {
    const value = inert(cell, number);
    return value.includes(separator) || /["\r\n]/.test(value) ? `"${value.replaceAll('"', '""')}"` : value;
  }).join(separator)).join("\r\n") + "\r\n";

// Characters that XML cannot carry are dropped.
const escaped = (text) => text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\ud800-\udfff\ufffe\uffff]/gu, "")
  .replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

const xml = ({ titles, numeric, rows }) => `<?xml version="1.0" encoding="UTF-8"?>\n<Date>\n${rows.map((row) =>
  `<Linie>${row.map((cell, i) => `<Camp nume="${escaped(titles[i])}">${escaped(numeric[i] && isNumber(cell) ? plain(cell) : cell)}</Camp>`).join("")}</Linie>`).join("\n")}\n</Date>\n`;

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc32 = (bytes) => (bytes.reduce((c, b) => crcTable[(c ^ b) & 0xff] ^ (c >>> 8), 0xffffffff) ^ 0xffffffff) >>> 0;

/** A ZIP archive that stores its files without compression. */
function zip(files) {
  const encoder = new TextEncoder();
  const u16 = (n) => [n & 255, (n >> 8) & 255];
  const u32 = (n) => [...u16(n & 0xffff), ...u16(n >>> 16)];
  const parts = [];
  const directory = [];
  let offset = 0;
  for (const [name, content] of files) {
    const path = encoder.encode(name);
    const data = encoder.encode(content);
    // Version, UTF-8 names, stored, no time, 1 January 1980.
    const common = [...u16(20), ...u16(0x800), ...u16(0), ...u16(0), ...u16(0x21), ...u32(crc32(data)), ...u32(data.length), ...u32(data.length), ...u16(path.length), ...u16(0)];
    parts.push(new Uint8Array([...u32(0x04034b50), ...common]), path, data);
    directory.push(new Uint8Array([...u32(0x02014b50), ...u16(20), ...common, ...u16(0), ...u16(0), ...u16(0), ...u32(0), ...u32(offset)]), path);
    offset += 30 + path.length + data.length;
  }
  const size = directory.reduce((sum, part) => sum + part.length, 0);
  const end = new Uint8Array([...u32(0x06054b50), ...u32(0), ...u16(files.length), ...u16(files.length), ...u32(size), ...u32(offset), ...u16(0)]);
  return new Blob([...parts, ...directory, end]);
}

function xlsx({ titles, numeric, rows }) {
  // Text goes in as inline strings, which a spreadsheet never reads as formulas.
  const cell = (text, number) => (number && isNumber(text)
    ? `<c><v>${plain(text)}</v></c>`
    : `<c t="inlineStr"><is><t xml:space="preserve">${escaped(text)}</t></is></c>`);
  const line = (cells) => `<row>${cells.join("")}</row>`;
  const sheet = [line(titles.map((t) => cell(t, false))), ...rows.map((row) => line(row.map((c, i) => cell(c, numeric[i]))))].join("");
  const head = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
  const office = "application/vnd.openxmlformats-officedocument.spreadsheetml";
  const schemas = "http://schemas.openxmlformats.org";
  return zip([
    ["[Content_Types].xml", `${head}<Types xmlns="${schemas}/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${office}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${office}.worksheet+xml"/></Types>`],
    ["_rels/.rels", `${head}<Relationships xmlns="${schemas}/package/2006/relationships"><Relationship Id="rId1" Type="${schemas}/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
    ["xl/workbook.xml", `${head}<workbook xmlns="${schemas}/spreadsheetml/2006/main" xmlns:r="${schemas}/officeDocument/2006/relationships"><sheets><sheet name="Date" sheetId="1" r:id="rId1"/></sheets></workbook>`],
    ["xl/_rels/workbook.xml.rels", `${head}<Relationships xmlns="${schemas}/package/2006/relationships"><Relationship Id="rId1" Type="${schemas}/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`],
    ["xl/worksheets/sheet1.xml", `${head}<worksheet xmlns="${schemas}/spreadsheetml/2006/main"><sheetData>${sheet}</sheetData></worksheet>`],
  ]);
}

export const formats = {
  xlsx: ["Excel (XLSX)", xlsx],
  csv: ["CSV", (t) => new Blob(["\ufeff", separated(t, ",")], { type: "text/csv;charset=utf-8" })],
  txt: ["Text (TXT)", (t) => new Blob(["\ufeff", separated(t, "\t")], { type: "text/plain;charset=utf-8" })],
  xml: ["XML", (t) => new Blob([xml(t)], { type: "application/xml" })],
};

export { keepFile as download } from "./saving.js";

