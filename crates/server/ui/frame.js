// The common frame of the windows, as in the reference program: the row of tools at the top, with "Adaug",
// "Modific" and "Șterg" that become "Salvez" and "Renunț" while a record is typed, the
// tables, the boxes that find a record, and at the bottom the operations and "Ieșire".
// A record is typed in its row of the table.
import { combine } from "./combo.js";
import { icon } from "./icons.js";
import { widths } from "./widths.js";
import { afterShow } from "./common.js";
import { hints, layouts } from "./layouts.js";
import { allowed, app, button, el, guarded, leaveScreen, open, roDate, windowOf } from "./ui.js";

/** Names of buttons that show as a picture. */
const tools = { "Căutare": "search", "Filtrare": "filter", "Copiere": "copy", "Lipire": "paste", "Export date": "export", "Imprimare": "print", "Nr. crt.": "numbered",
  "Solduri zero": "zero", "Cont": "sheet", "Import": "import", "Atașamente": "attach", "Salt": "jump", "Generare XML": "xml", "Grafic": "chart",
  "Import documente": "import", "Import din fișier": "import", "Import linii": "import", "Import produse": "import", "Import extras": "import", "Import din magazine online": "download", "E-mail client": "mail", "E-mail (ciorne)": "mail",
  "Fișa partenerului": "sheet", "Fișa contului": "sheet", "Fișa articolului": "itemCard", "e-Transport": "etransport", "Operare rapidă": "forward", "Etichete": "labels", "Discount": "discount",
  "Anexă coduri și greutăți": "print", "Monetar": "coins", "Actualizare": "renew", "Deschide operația": "jump", "Ordin de deplasare": "print", "Tipărire cu cod de bare": "pos", "Decizia de numerotare": "print" };
/** In the order of the reference program; what it does not have comes after. */
const order = ["search", "export", "copy", "paste", "attach", "import", "sheet", "print", "filter", "zero", "chart", "jump", "xml", "numbered"];
const record = /^(Adaug|Modific|Șterg)( linie| linia| persoană| persoana| comandă| comanda| termen| termenul)?$/;
const pictures = [[/^Validez|^Validare/, "lock"], [/^Devalid/, "unlock"], [/^Tipăr|^NIR|^Bon de predare|^Imprim/, "print"], [/mail/i, "mail"], [/^e-Transport/, "etransport"], [/^e-Factura/, "efactura"]];

/** The name of a button, without the dots that promise a window. */
const labelOf = (node) => ((node.matches("button") ? node : node.querySelector("button"))?.textContent.trim() ?? "").replace(/(?<=\S)\.\.\.$/, "");
/** "Detalii" and "Listă" are one button. */
const isTabs = (bar) => Boolean(bar.querySelector(":scope > [aria-pressed]"));

/** The picture of a button in the place of its text, which stays for those who cannot see it. */
function pictured(node, text = labelOf(node)) {
  const name = tools[text];
  if (!name || node.classList.contains("tool")) return Boolean(name);
  const [hint = text, key] = hints[text] ?? [];
  node.replaceChildren(icon(name), el("span", { class: "sr" }, text));
  node.title = `${hint}${key ? ` (Alt+${key.toUpperCase()})` : ""}`;
  if (key) node.dataset.key = key;
  node.classList.add("tool");
  return true;
}

/** "Adaug linie" with the letter that the reference program takes underlined. */
const letters = { Adaug: 1, Modific: 1, "Șterg": 1 };
function lettered(node) {
  const [, word, rest] = /^(Adaug|Modific|Șterg)( (?:lini|persoan|comand)\S+)$/.exec(node.textContent.trim()) ?? [];
  if (!word) return;
  const at = letters[word];
  if (node.dataset.key) node.dataset.also = node.dataset.key;
  node.dataset.key = word[at];
  node.replaceChildren(el("span", {}, word.slice(0, at), el("u", {}, word[at]), word.slice(at + 1) + rest));
}

let lists = 0;
/** One button that opens a list of others. */
function listOf(text, nodes, props = {}) {
  const id = `list-${(lists += 1)}`;
  const list = el("div", { id, class: "list", popover: "auto" }, ...nodes);
  const opener = button(text, () => list.togglePopover(), { "aria-haspopup": "true", ...props });
  // The browser closes an open list on the press; the click that follows must not open it again.
  opener.addEventListener("pointerdown", () => { opener.dataset.open = list.matches(":popover-open") ? "1" : ""; });
  opener.addEventListener("click", (event) => { if (opener.dataset.open) { opener.dataset.open = ""; event.stopImmediatePropagation(); } }, true);
  list.addEventListener("toggle", (event) => {
    if (event.newState !== "open") return;
    const at = opener.getBoundingClientRect();
    const size = list.getBoundingClientRect();
    const below = at.bottom + size.height < innerHeight;
    list.style.top = `${below ? at.bottom : Math.max(0, at.top - size.height)}px`;
    list.style.left = `${Math.max(0, Math.min(at.left, innerWidth - size.width - 4))}px`;
    list.querySelector("button:enabled")?.focus();
  });
  list.addEventListener("click", (event) => { if (event.target.closest("button")) list.hidePopover(); }, true);
  list.addEventListener("keydown", (event) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); list.hidePopover(); opener.focus(); }
    if (!step) return;
    event.preventDefault();
    const all = [...list.querySelectorAll("button:enabled")];
    all[(all.indexOf(document.activeElement) + step + all.length) % all.length]?.focus();
  });
  return el("span", { class: "opens" }, opener, list);
}
const MORE = "Mai multe ▾";

/**
 * Puts the buttons of a row in the order of the plan: pictures for the tools, lists for the
 * names that share one button, and the rest under "Mai multe".
 */
function row(plan, right, buttons, all) {
  const left = new Map(buttons.map((node) => [labelOf(node), node]));
  const take = (name) => {
    const node = left.get(name);
    left.delete(name);
    // The file of a declaration is made at the bottom of its window, by a button with words.
    if (!all && name === "Generare XML") return node;
    if (node && !pictured(node, name) && hints[name]) node.title = hints[name][0];
    return node;
  };
  const one = (entry) => {
    if (entry === "-") return el("span", { class: "gap" });
    if (typeof entry === "string") return take(entry);
    const nodes = entry[1].map((name) => left.get(name)).filter(Boolean);
    for (const name of entry[1]) left.delete(name);
    return nodes.length ? listOf(entry[0], nodes) : null;
  };
  const start = plan.map(one).filter(Boolean);
  const end = right.map(one).filter(Boolean);
  // A button that is hidden now may show later, so it goes along too.
  const others = [...left.values()].filter((node) => !record.test(labelOf(node)));
  const rest = all && others.length ? [listOf(MORE, others, { class: "others" })] : [];
  return { start, end, rest };
}

const namesOf = (...plans) => new Set(plans.flatMap((plan) => plan ?? []).flatMap((entry) => (typeof entry === "string" ? [entry] : entry[1])));

/** The buttons at the bottom, also those that come with each chosen document. */
function bottomRow(root, plan, come = []) {
  const place = root.querySelector(":scope > .foot > .operations");
  if (!plan.foot || !place) return;
  root.low ??= new Map([...place.querySelectorAll("button:not([aria-haspopup])")].map((node) => [labelOf(node), node]));
  if (!come.length) return;
  for (const node of come) root.low.set(labelOf(node), node);
  place.replaceChildren(...row(plan.foot, [], [...root.low.values()], false).start);
  for (const node of place.children) decorate(node);
}

/** The row over the lines of a document: its own buttons, and the tools that go with them. */
function lineRow(root) {
  const plan = layouts[root.layout ?? root.win?.name];
  if (!plan) return;
  for (const node of root.querySelectorAll(":scope > .under .bar > button, .planned .orders > .bar > button")) lettered(node);
  if (!plan.lines) return;
  const bars = [...root.querySelectorAll(":scope > div:not(.strip, .foot) > .bar")];
  const bar = bars.find((node) => [...node.children].some((b) => b.matches("button") && / lini[ea]$/.test(labelOf(b)))) ?? (root.win.name === "payroll" ? bars[0] : null);
  if (!bar) return;
  const links = root.querySelector(":scope > .links");
  // A tool of the whole document stands in the first row already; only its state is new.
  const above = namesOf(plan.head, plan.right);
  const inner = [...root.querySelectorAll(":scope > div:not(.strip, .foot, .holder, .sided, .links) > .bar > button")].filter((node) => !record.test(labelOf(node)) && !node.matches(".standin"));
  bottomRow(root, plan, inner.filter((node) => namesOf(plan.foot).has(labelOf(node))));
  for (const node of links?.querySelectorAll("button") ?? []) {
    if (!above.has(labelOf(node))) continue;
    const placed = [...root.querySelectorAll(":scope > .strip button")].find((other) => labelOf(other) === labelOf(node));
    if (placed) { placed.disabled = node.disabled; node.remove(); }
  }
  const loose = [...bar.querySelectorAll(":scope > button:not(.standin), :scope > .tools > button"), ...(links?.querySelectorAll("button") ?? [])];
  const buttons = loose.filter((node) => !record.test(labelOf(node)));
  if (!buttons.length && bar.dataset.placed) return;
  // What was placed before and comes again takes the place of the old one.
  for (const node of bar.querySelectorAll(":scope > .placed")) node.remove();
  bar.dataset.placed = "1";
  const table = bar.parentElement.querySelector(":scope > .grid");
  if (table?.model) for (const name of ["Căutare", "Export date", "Copiere", "Lipire"]) if (plan.lines.includes(name)) buttons.push(over(table, name));
  for (const node of bar.querySelectorAll(":scope > button")) lettered(node);
  const { start, end, rest } = row(plan.lines, plan.linesRight ?? [], buttons, true);
  const after = [...bar.children].filter((node) => node.matches("button") && record.test(labelOf(node))).at(-1);
  // Read aloud, the tools of the lines are not those of the documents.
  for (const node of start) if (node.dataset.lines) node.querySelector(".sr").textContent += " în linii";
  const tools_ = el("span", { class: "tools placed" }, ...start);
  if (after) after.after(tools_); else bar.prepend(tools_);
  bar.append(el("span", { class: "ends placed" }, ...end, ...rest));
}
/** A common tool that works with one table, as the row over the lines has. */
function over(table, name) {
  const common = document.querySelectorAll("#screen .strip .tool");
  const twin = [...common].find((node) => labelOf(node) === name);
  return button(name, (event) => { app.activeGrid = table; return twin?.run(event); }, { "data-lines": "1" });
}

/** Sorts the parts of the bars of a screen into their places. */
export function frame(root) {
  if (!root.win) return;
  root.querySelector(":scope > h1")?.classList.add("caption");
  root.dataset.name = root.win.name;
  // The bars are not printed, so the paper says whose report it is and of which period.
  const { span } = root.win;
  if (span && root.querySelector(".when")) root.querySelector(":scope > h1").after(el("p", { class: "printed" }, `${app.firm.name} | ${roDate(span.from)} - ${roDate(span.to)}`));
  const strip = el("div", { class: "strip" });
  const records = el("div", { class: "records" });
  const foot = el("div", { class: "foot" });
  const operations = el("div", { class: "operations" });
  const bars = [...root.querySelectorAll(":scope > .bar")];
  const firstTable = root.querySelector(".grid:not(.aside)");
  for (const bar of bars) {
    if (bar.matches(".links, .stay, .filters")) continue;
    if (isTabs(bar)) { bar.classList.add("tabs"); continue; }
    const parts = [...bar.children];
    const own = parts.filter((node) => node.matches("button") && record.test(labelOf(node)));
    const quick = parts.filter((node) => node.querySelector?.('input[type="search"]'));
    const typed = parts.filter((node) => !own.includes(node) && !quick.includes(node) && node.matches("label, fieldset, input, select, .when, .lists, .file-field"));
    records.append(...own);
    if (quick.length) root.locate = quick;
    // A bar with fields asks for something: its own buttons stay beside them.
    if (typed.length && !own.length) { bar.classList.add("filters"); continue; }
    operations.append(...parts.filter((node) => node.matches("button, .prints") && !own.includes(node)));
    const left = [...bar.children].filter((node) => !quick.includes(node));
    if (left.length) bar.classList.add("filters", ...(own.length ? ["more"] : []));
    else if (!quick.length || bar.children.length === quick.length) bar.remove();
  }
  const row_ = root.querySelector(":scope > .tools");
  if (records.children.length) strip.append(records);
  const own = layouts[root.layout ?? root.win.name];
  // A screen without a plan keeps what serves its table at hand, and the rest behind "Mai multe".
  const plan = own ?? { head: records.children.length ? ["Căutare", "Export date", "Copiere", "Lipire"] : ["Căutare", "Export date"] };
  if (row_) {
    if (firstTable || own) {
      const wide = own ? [...root.querySelectorAll(":scope > .bar.filters > button")] : [];
      const linked = [...root.querySelectorAll(":scope > .links > button")].filter((node) => namesOf(plan.head, plan.right).has(labelOf(node)));
      const bottom = namesOf(plan.foot);
      const low = [...operations.querySelectorAll("button"), ...wide].filter((node) => !plan.foot || bottom.has(labelOf(node)));
      const high = [...operations.querySelectorAll("button"), ...wide, ...linked].filter((node) => !low.includes(node));
      const placed = row(plan.head, plan.right ?? [], [...row_.children, ...high], true);
      row_.replaceChildren(...placed.start);
      strip.append(row_, el("span", { class: "ends" }, ...placed.rest, ...placed.end));
      if (own) operations.replaceChildren(...(plan.foot ? row(plan.foot, [], low, false).start : low));
      root.classList.toggle("low", Boolean(plan.low));
      root.classList.toggle("flat", Boolean(plan.flat));
    } else {
      const icons = [...row_.children].map((node) => {
        const name = tools[node.textContent.trim()];
        pictured(node);
        return [name && order.includes(name) ? order.indexOf(name) : order.length, node];
      });
      row_.replaceChildren(...icons.sort((a, b) => a[0] - b[0]).map(([, node]) => node));
      strip.append(row_);
    }
  }
  // Fields that narrow the list stand in the row of tools.
  const narrow = root.querySelector(":scope > .narrow");
  if (narrow) strip.insertBefore(narrow, strip.querySelector(":scope > .ends"));
  if (strip.children.length) {
    const top = plan?.under && firstTable ? [...root.children].find((node) => node.contains(firstTable)) : null;
    const tabs = root.querySelector(":scope > h1 + .tabs");
    if (top) top.before(strip); else (tabs ?? root.querySelector(":scope > h1")).after(strip);
  }
  // The rarely used filters of a screen of records open with ">>".
  const more = [...root.querySelectorAll(":scope > .bar.filters")];
  if (records.children.length && more.length && firstTable) folded(root, strip, more);
  for (const node of operations.children) decorate(node);
  const side = root.querySelector(":scope > .card > .side");
  if (side) side.append(operations, exit());
  else {
    foot.append(operations, ...root.querySelectorAll(":scope > .sums"), exit());
    root.append(foot);
  }
  if (firstTable?.model && !firstTable.closest(".tax-page")) locate(root, firstTable);
  pages(root);
  lineRow(root);
  root.classList.toggle("report", !records.children.length);
  dress(root);
  greyEmpty(root);
}

/** The settings of a company are pages of one window, as in the reference program. */
const settings = [["firms", "Societăți"], ["companyInfo", "Informații generale"], ["autoAccounts", "Conturi automate"], ["settings", "Setări diverse"], ["tradeSettings", "Setări comerciale"], ["rates", "Cursuri valutare"]];
function pages(root) {
  if (windowOf(root.win.name) !== "firms" || !app.firm) return;
  root.querySelector(":scope > h1").after(el("div", { class: "bar tabs pages" }, ...settings.filter(([name]) => allowed(name)).map(([name, title]) =>
    el("button", { type: "button", "aria-pressed": String(name === root.win.name), onclick: guarded(() => open(name)) }, title))));
}

const FOLD = "libreconta.filters";
const unfolded = () => { try { return JSON.parse(localStorage.getItem(FOLD) ?? "{}"); } catch { return {}; } };
function folded(root, strip, bars) {
  const { name } = root.win;
  const draw = (open) => { root.classList.toggle("unfolded", open); for (const bar of bars) bar.hidden = !open; toggle.setAttribute("aria-expanded", String(open)); toggle.textContent = open ? "Filtre <<" : "Filtre >>"; };
  const toggle = el("button", { type: "button", class: "expand", title: "Perioada, filtrele și coloanele extinse", onclick: () => {
    const open = bars[0].hidden;
    localStorage.setItem(FOLD, JSON.stringify({ ...unfolded(), [name]: open }));
    draw(open);
  } }, "Filtre >>");
  strip.append(toggle);
  strip.after(...bars);
  const kept = unfolded();
  draw(kept[name] ?? kept["*"] ?? false);
}

function decorate(part) {
  const node = part.matches("button") ? part : part.querySelector(":scope > button");
  const picture = node && !node.querySelector(".icon") && pictures.find(([pattern]) => pattern.test(labelOf(node)));
  if (picture) node.prepend(icon(picture[1]));
}
const exit = () => {
  const node = button("_Ieșire", leaveScreen, { class: "exit" });
  node.prepend(icon("exit"));
  return node;
};

/** Under the first table: the search box of the screen and what the chosen record is. */
function locate(root, table) {
  const line = el("div", { class: "locate" });
  const shown = table.model.columns.filter((c) => /^(Nr\. int\.|Nr\. doc\.|Cod|Furnizor|Client|Denumire|Simbol|Nume|Nr\.inv\.|Cod fiscal|Cod fiscal \/ CNP|Denumirea societății)$/.test(c.title)
    // In the chart of accounts the code of a record is its account.
    || (root.win?.name === "accounts" && c.title === "Cont")).slice(0, 4);
  // "Cod" reads "Caut după cod", while "CNP" keeps its letters.
  const asked = (title) => `Caut după ${title === "Cod fiscal / CNP" ? "CUI / CNP" : /^\p{Lu}\p{Ll}/u.test(title) ? title[0].toLocaleLowerCase("ro") + title.slice(1) : title}`;
  const boxes = shown.map((column) => el("input", { type: "text", class: "find", "aria-label": `Caut după ${column.title}`, title: asked(column.title),
    oninput: (e) => table.locate(e.target.value, column),
    onkeydown: (e) => { if (e.key === "Enter") { e.preventDefault(); table.focus(); } } }));
  const titled = boxes.map((box, at) => el("label", { class: "finder" }, el("span", { "aria-hidden": "true" }, asked(shown[at].title)), box));
  const follow = () => {
    const row = root.classList.contains("adding") ? null : table.model.selected();
    boxes.forEach((box, at) => { if (document.activeElement !== box) box.value = row ? table.model.cellText(shown[at], row) : ""; });
  };
  table.addEventListener("click", () => setTimeout(follow));
  table.addEventListener("keydown", () => setTimeout(follow));
  follow();
  line.append(...titled, ...(root.locate ?? []));
  if (!line.children.length) return;
  (table.closest(".sided") ?? table).after(line);
  // Each box stands under its column, as far as the one before it leaves the place free.
  const under = () => {
    const heads = table.querySelectorAll("thead tr:last-child th");
    let end = line.getBoundingClientRect().left;
    titled.forEach((label, at) => {
      const th = heads[table.model.columns.indexOf(shown[at])]?.getBoundingClientRect();
      if (!th?.width) return;
      const gap = at ? 6 : 0;
      // The title over a box shows whole, however narrow its column is.
      label.style.width = `${Math.max(90, th.width - 4, label.firstChild.scrollWidth)}px`;
      label.style.marginLeft = `${Math.max(0, th.left - end - gap)}px`;
      end = label.getBoundingClientRect().right;
    });
  };
  new ResizeObserver(under).observe(table.querySelector("table"));
  table.addEventListener("scroll", under);
}

// --- The tables ---------------------------------------------------------------------------

/** The columns that the program computes, and what is still owed. */
const computed = [[/^Valoare/, "calc"], [/^TVA( \(|$)/, "calc"], [/^Total/, "calc strong"], [/^Neachitat/, "owed"], [/^(Adaos|Repartizat)/, "calc"]];
const headScreens = new Set(["purchases", "sales", "purchasesFx", "salesFx"]);

/** The least width of the usual columns: an empty table is typed in as well. */
const least = { "Fișier sursă": 220, "Denumire": 200, "Denumire articol": 200, "Explicație": 220, "Furnizor": 180, "Client": 180, "Denumirea societății": 230, "Denumirea contului": 240, "Informații suplimentare": 130,
  "Tip": 50, "Gestiune": 84, "Cod": 66, "UM": 46, "Cantitate": 62, "Preț unitar": 74, "Valoare": 70, "Total": 70, "TVA": 60, "TVA %": 42, "Cont": 70, "Cont debit": 80, "Cont credit": 80,
  "Nr. doc.": 76, "Nr. document": 80, "Data": 84, "Scadent": 84, "Suma": 76, "Nume": 110, "Nume + Prenume": 190, "CNP": 98, "Prenume": 100, "Cod fiscal": 84, "Nedeductibil": 74 };

/** Empty lines down to the bottom of a table, a class for the computed columns. */
function dress(root) {
  const tables = [...root.querySelectorAll(".grid")];
  tables.forEach((node, index) => {
    const table = node.querySelector("table");
    if (!table?.tHead || node.closest("dialog, .sheet, .paper")) return;
    if (!node.dataset.dressed) {
      node.dataset.dressed = "1";
      for (const th of table.tHead.rows[table.tHead.rows.length - 1].cells) {
        // Norms and cheques have long rows, whose explanation may be narrower.
        const width = th.textContent === "Explicație" && ["workNorms", "cheques"].includes(root.win?.name) ? 120 : least[th.textContent];
        // The type of a line is a name, that of a document a letter.
        if (width) th.style.minWidth = `${th.textContent === "Tip" && index > 0 ? 110 : width}px`;
      }
      if (node.model) widths(root, node, index);
      const foot = table.tFoot ?? table.createTFoot();
      const line = foot.insertRow(0);
      line.className = "filler";
      line.setAttribute("aria-hidden", "true");
      for (const title of table.tHead.rows[table.tHead.rows.length - 1].cells) line.insertCell().className = title.className.replace(/\b(box|num)\b/g, "").trim();
      if (headScreens.has(root.win?.name) && index === 0) {
        [...table.tHead.rows[table.tHead.rows.length - 1].cells].forEach((th, at) => {
          const found = computed.find(([title]) => title.test(th.textContent));
          if (found) marks(node, at + 1, found[1]);
        });
      }
      watcher.observe(node);
    }
    level(node);
  });
}
const sheet = new CSSStyleSheet();
document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
const known = new Set();
/** A rule for one column of the tables with that mark, made once. */
function marks(node, at, kind) {
  const name = `mark-${at}-${kind.replace(" ", "-")}`;
  node.classList.add(name);
  if (known.has(name)) return;
  known.add(name);
  const colour = kind === "owed" ? "var(--owed)" : "var(--calc)";
  sheet.insertRule(`.${name} :is(tbody, tfoot) td:nth-child(${at}) { background-color: ${colour};${kind.includes("strong") ? " font-weight: 700;" : ""} }`);
}

/** The empty line takes what the records leave of the height. */
function level(node) {
  const table = node.querySelector("table");
  const line = table?.tFoot?.querySelector(".filler");
  if (!line) return;
  const used = table.tHead.offsetHeight + [...table.tBodies].reduce((sum, body) => sum + body.offsetHeight, 0) + (table.tFoot.querySelector(".total")?.offsetHeight ?? 0);
  const over = used + 1 - node.clientHeight;
  // Scrolled to its end, a longer table still starts with a whole row under the titles.
  const row = table.tBodies[0]?.rows[0]?.offsetHeight || 21;
  // A table that is as high as its rows would grow with this line, and the line with it.
  const left = over <= row ? Math.max(0, -over) : (row - (over % row)) % row;
  const wanted = `${left}px`;
  if (line.style.height !== wanted) line.style.height = wanted;
}
const watcher = new ResizeObserver((seen) => { for (const { target } of seen) level(target); });

// A start that ends with a dot, as that of an analytic account, is there to be continued: the
// cursor goes after it instead of typing over it.
document.addEventListener("focusin", (event) => {
  const box = event.target;
  if (box.matches?.(".screen .form input[name]:not([type])") && box.value.endsWith(".")) queueMicrotask(() => box.setSelectionRange(box.value.length, box.value.length));
});

// --- Typing in the row --------------------------------------------------------------------

const plain = (text) => text.toLocaleLowerCase("ro").normalize("NFD").replace(/[\u0300-\u036f.:*]/g, "").replace(/\s+/g, " ").trim();
/** Labels of fields that stand under a column with another name. */
const alias = { "tip articol": "tip", "denumire articol/serviciu": "denumire", "articol": "denumire", "cod articol": "cod", "descriere": "denumire", "pret vanzare + tva": "pret vanzare",
  "tva i": "tva i", "nr document": "nr doc", "cota tva": "tva %", "gestiunea": "gestiune", "simbolul": "simbol" };
const nameOf = (label) => plain([...label.childNodes].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent).join(" "));

function columnOf(columns, label) {
  const input = label.querySelector("[name]");
  if (!input) return -1;
  const byKey = columns.findIndex((c) => c.key === input.name);
  if (byKey >= 0) return byKey;
  const title = nameOf(label);
  const wanted = alias[title] ?? title;
  return columns.findIndex((c) => plain(c.title) === wanted || plain(c.title) === title);
}

let last = "";
document.addEventListener("click", (event) => {
  const node = event.target.closest?.(".screen button");
  if (node && !node.closest(".form, .afloat, .grid")) last = node.textContent.trim();
}, true);

/** The fields that the program asks for before it saves, window by window. */
const register_ = ["debit", "credit"];
const needed = { suppliers: ["name"], customers: ["name"], agents: ["name"], accounts: ["symbol", "name"], warehouses: ["name"], items: ["name"], itemTypes: ["name", "account"], groups: ["code", "name"],
  branches: ["tax_code"], employees: ["name", "first_name", "contract_number", "cnp"], assets: ["name", "class", "value"], purchases: ["number", "partner"], sales: ["partner"], purchasesFx: ["number", "partner"],
  salesFx: ["partner"], entries: register_, cash: register_, bank: register_, advances: register_, cashFx: register_, bankFx: register_, advancesFx: register_, orders: ["partner"],
  contracts: ["partner"], deferrals: ["counterpart"], shareholders: ["name"], vehicles: ["registration"], reminders: ["text"] };
/** What an empty box shows where the form of its value is not plain. */
// An example begins with "ex. ", so that the box does not look filled; a rule of its form does not.
const examples = { tax_code: "ex. RO12345678", county: "ex. CJ", country: "ex. RO", iban: "ex. RO49AAAA1B31007593840000", iban_1: "ex. RO49AAAA1B31007593840000", iban_2: "ex. RO49AAAA1B31007593840000",
  id_card: "ex. AB 123456", cnp: "13 cifre", child_cnp: "13 cifre", barcode: "13 cifre", registration: "ex. CJ01ABC", symbol: "ex. 4111.001",
  analytic_371: "ex. 371.01", analytic_378: "ex. 378.01", analytic_4428: "ex. 4428.01", analytic_607: "ex. 607.01", analytic_707: "ex. 707.01" };

/** Marks what must be filled and puts the examples into the empty boxes. */
function guide(form, screen) {
  for (const input of form.querySelectorAll("input[name], select[name]")) {
    if (examples[input.name] && !input.placeholder && !input.readOnly) input.placeholder = examples[input.name];
    if (needed[screen]?.includes(input.name)) input.required = true;
  }
}

/** Puts a form that edits a record over its row, or gives it a small window of its own. */
function settle(form, root) {
  const main = form.querySelector(":scope > .bar > button.main");
  const cancel = [...form.querySelectorAll(":scope > .bar > button")].find((b) => b.dataset.key === "r");
  const tables = [...root.querySelectorAll(".grid")].filter((g) => g.model && !g.closest("form"));
  if (!main || !cancel || !tables.length || form.closest("dialog")) return;
  form.dataset.settled = "1";
  guide(form, root.win?.name);
  const labels = [...form.querySelectorAll(":scope > label")];
  let best = { table: null, count: 0, places: [] };
  // Lines are typed in a table under that of the documents, also when more titles match in it.
  const wanted = / lini[ea]$/.test(last) && tables.length > 1 ? tables.slice(1) : / consum$/.test(last) ? tables.slice(-1) : tables;
  for (const table of wanted) {
    const places = labels.map((label) => columnOf(table.model.columns, label));
    const count = new Set(places.filter((p) => p >= 0)).size;
    if (count > best.count) best = { table, count, places };
  }
  // A form with many more fields than columns, as the rights of a user, is a window.
  const inline = form.querySelectorAll("[name]").length - best.count <= 26 && best.count >= 3 && best.count * 3 >= Math.min(labels.length, best.table.model.columns.length) && /^(Adaug|Modific)/.test(last);
  if (!inline) return afloat(form, root);
  inRow(form, root, best, labels, { main, cancel });
}

/** What the reference program asks in a small window over the screen: a payment, a discount. */
function afloat(form, root) {
  const holder = form.parentElement;
  if (holder === root || holder.closest(".form, dialog, .details")) return;
  holder.classList.add("afloat");
  if (last) holder.dataset.title = last;
  // A new payroll or branch leaves nothing of the chosen one in sight, as a record typed in its row.
  const table = root.querySelector(".grid:not(.aside)");
  const restored = last === "Adaug" && ["payroll", "branches"].includes(root.win?.name) ? setAside(root, table) : () => {};
  const gone = new MutationObserver(() => {
    if (!holder.querySelector(".form")) { holder.classList.remove("afloat"); restored(); gone.disconnect(); }
  });
  gone.observe(holder, { childList: true });
}

function inRow(form, root, { table, places }, labels, { main, cancel }) {
  const holder = form.parentElement;
  const adds = last.startsWith("Adaug");
  // A screen that says where the cursor starts keeps its word; the first field of the form as it
  // is written is only where it starts by itself.
  const written = form.querySelector("[name]:not([readonly], [type=hidden])");
  const focused = form.contains(document.activeElement) && document.activeElement !== written ? document.activeElement : null;
  const lead = labels.filter((label) => label.classList.contains("leading"));
  const extras = el("div", { class: "extras" });
  // A column that shows only with ">>" has no room for its field while it is folded.
  const folded_ = (at) => !root.classList.contains("unfolded") && table.querySelectorAll("thead tr:last-child th")[at]?.classList.contains("more");
  // A field of class "below" stays under the row, though its column is in the table.
  const cells = labels.map((label, at) => ({ label, at: places[at] })).filter((c) => c.at >= 0 && !folded_(c.at) && !lead.includes(c.label) && !c.label.classList.contains("below")).sort((a, b) => a.at - b.at);
  for (const { label, at } of cells) {
    label.classList.add("cell");
    label.style.gridColumn = String(at + 1);
    const input = label.querySelector("[name]");
    input.title ||= table.model.columns[at].title;
    // What the row shows over the field is the title of its column.
    label.dataset.title = table.model.columns[at].title;
  }
  const rest = [...form.children].filter((node) => !cells.some((c) => c.label === node) && !lead.includes(node) && node !== main.parentElement);
  form.prepend(...cells.map((c) => c.label));
  extras.append(...rest);
  // The two buttons stand in the row of tools; what else the form has stays with it.
  main.classList.add("moved");
  cancel.classList.add("moved");
  if ([...main.parentElement.children].every((node) => node.matches(".moved, [hidden]"))) main.parentElement.classList.add("moved");
  // A cell marked to be asked last keeps its column, and Tab reaches it after all the others.
  form.append(extras, ...cells.map((c) => c.label).filter((label) => label.dataset.stop === "last"), main.parentElement);
  if (lead.length) form.prepend(el("div", { class: "lead" }, ...lead));
  form.classList.toggle("led", lead.length > 0);
  form.classList.add("inline");
  root.classList.add("editing");
  const nameOf = (select) => {
    const at = cells.find((c) => c.label.contains(select))?.at;
    return cells.find((c) => c.at === at && !c.label.contains(select))?.label.querySelector("input[name]:not([type=checkbox])") ?? null;
  };
  for (const select of form.querySelectorAll("select")) combine(select, select.options[0]?.value === "" ? nameOf(select) : null);

  // The holder of the form moves over the table and scrolls with it.
  const home = el("div", { hidden: true });
  holder.before(home);
  holder.classList.add("over");
  table.append(holder);
  const narrowed = widen(table, cells);
  // A column has its star while the field that it shows must be filled; that can change while typing.
  const star = () => {
    const needs = new Set(cells.filter(({ label }) => !label.hidden && label.querySelector("[name]:required:not([readonly])")).map(({ at }) => at));
    const titles = table.querySelectorAll("thead tr:last-child th");
    for (const { at } of cells) titles[at].classList.toggle("must", needs.has(at));
  };
  const lineUp = () => {
    const titles = [...table.querySelectorAll("thead tr:last-child th")];
    const whole = table.querySelector("table");
    const row = adds ? null : table.model ? table.model.reveal() : table.querySelector('tbody tr[aria-selected="true"]');
    const body = whole.tBodies[0];
    const records_ = [...body.rows].filter((r) => !r.matches(".total, .rest") && r.checkVisibility());
    const under = records_.at(-1);
    holder.style.top = `${row ? row.offsetTop : under ? under.offsetTop + under.offsetHeight : body.offsetTop || whole.tHead.offsetHeight}px`;
    holder.style.width = `${whole.offsetWidth}px`;
    form.style.gridTemplateColumns = titles.map((th) => `${th.offsetWidth}px`).join(" ");
    extras.style.width = `${table.clientWidth - 24}px`;
    share(form, cells);
    star();
    makeRoom(root, table, holder);
  };
  lineUp();
  // Room for the row under the last record, and for the further fields under it.
  table.classList.add("typing");
  // With another size of the window, or of the further fields, they are brought in sight again.
  const sized = new ResizeObserver(() => { lineUp(); inSightOf(root, table, holder); });
  sized.observe(table);
  // The further fields come and go with what is chosen.
  sized.observe(holder);
  form.addEventListener("change", () => requestAnimationFrame(lineUp));
  requestAnimationFrame(() => { lineUp(); inSightOf(root, table, holder); });
  // The field that has the cursor shows whole, and its title with it.
  form.addEventListener("focusin", (event) => event.target.closest(".cell")?.scrollIntoView({ block: "nearest", inline: "nearest" }));

  codeCell(form);
  share(form, cells);
  star();
  // Moving the form took the focus away.
  const wanted = focused ?? stopsOf(form)[0];
  const cursor = wanted?.classList.contains("under") ? wanted.parentElement.querySelector(".combo, .date") : wanted;
  cursor?.focus({ preventScroll: true });
  // What is typed takes the place of what the program proposed.
  if (cursor?.matches("input:not([type=checkbox])")) cursor.select();

  const swapped = swap(root, table, main, cancel);
  // A new record of the window: the rest of it still shows the one chosen before. In a register the
  // row of a new day stands in the lower table, among the lines of the chosen day.
  const restored = last === "Adaug" ? setAside(root, table) : () => {};
  const over = () => {
    if (form.isConnected && holder.contains(form)) return;
    watch.disconnect();
    sized.disconnect();
    restored();
    swapped();
    narrowed();
    for (const th of table.querySelectorAll("thead th.must")) th.classList.remove("must");
    for (let node = table; node && node !== root; node = node.parentElement) node.style.minHeight = "";
    table.style.scrollPaddingTop = "";
    root.classList.remove("editing");
    table.classList.remove("typing");
    holder.classList.remove("over");
    holder.removeAttribute("style");
    if (home.isConnected) home.replaceWith(holder);
  };
  const watch = new MutationObserver(over);
  watch.observe(holder, { childList: true });
}

/** Where Tab stops in a record that is typed: what can be typed in or pressed, as it is seen. */
const stopsOf = (form) => [...form.querySelectorAll("input, select, textarea, button, summary, a[href]")]
  .filter((node) => !node.disabled && !node.readOnly && node.tabIndex >= 0 && node.checkVisibility({ visibilityProperty: true }));

// While a record is typed, Tab goes round its fields, then "Salvez" and "Renunț", and nowhere
// else: not to the boxes that find a record, the menu or the table below.
document.addEventListener("keydown", (event) => {
  if (event.key !== "Tab" || event.altKey || event.ctrlKey || event.metaKey || document.querySelector("dialog[open]")) return;
  const root = document.getElementById("screen");
  const at = event.target;
  // The menu, and a small window or a list opened beside the record, keep their own order.
  if (!root || !(at === document.body || root.contains(at)) || at.closest(".afloat, [popover]")) return;
  const form = at.closest(".form.inline") ?? [...root.querySelectorAll(".form.inline")].at(-1);
  if (!form) return;
  const stops = [...stopsOf(form), ...root.querySelectorAll(".standin:enabled")];
  if (!stops.length) return;
  event.preventDefault();
  const step = event.shiftKey ? -1 : 1;
  let index = stops.indexOf(at);
  // From a field that is only read, on to the next one that is written.
  if (index < 0 && form.contains(at)) {
    const after = stops.findIndex((node) => at.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING);
    index = (after < 0 ? stops.length : after) - (step > 0 ? 1 : 0);
  }
  const next = stops[index < 0 ? (step > 0 ? 0 : stops.length - 1) : (index + step + stops.length) % stops.length];
  next.focus();
  // As the Tab key of the browser does: what is typed takes the place of what stands there.
  if (next.matches("input:not([type=checkbox], [type=radio], [type=file])")) next.select();
});

/** The buttons that do not work with the chosen record: they look through the list, or they work
 * on the record that is typed, as "Egalizare" and the series and lot of an opening stock. */
const ofList = ["Căutare", "Export date", "Filtrare", "Filtre", "Detalii", "Listă", "Nr. crt.", "Solduri zero", "Egalizare", "Serii", "Lot"];

/** While a record is added, nothing on the screen belongs to another one: what stands under the
 * list is left out with a line that says when it comes, the boxes that find a record are empty and
 * the buttons of the chosen record are off. Gives what brings all of it back. */
function setAside(root, table) {
  const lower = table !== root.querySelector(".grid:not(.aside)");
  if (lower) table.classList.add("fresh");
  const rest = [];
  // The bar over the lines works on one of them.
  const over = lower ? [...table.parentElement.querySelectorAll(":scope > .bar button")] : [];
  for (let node = table; node !== root; node = node.parentElement) {
    for (let next = node.nextElementSibling; next; next = next.nextElementSibling) {
      // The base of a medical leave is counted for the certificate that is typed.
      if (next.matches(".strip, .foot, .locate, .holder, .afloat, .tabs, .sick-base, .note, [hidden], dialog")) continue;
      // The buttons of the lines of a payroll keep their place, at rest: only the lines wait.
      const lines = next.matches(".detail-lines") && next.querySelector(":scope > .grid");
      if (lines) over.push(...next.querySelectorAll(":scope > .bar button"));
      rest.push(lines || next);
    }
  }
  const off = [...root.querySelectorAll(":scope > .strip button, :scope > .foot .operations button"), ...over, ...rest.flatMap((node) => [...node.querySelectorAll("button")])]
    .filter((node) => !node.disabled && !node.matches(".standin, .expand") && !ofList.includes(labelOf(node)));
  for (const node of off) node.disabled = true;
  for (const node of rest) node.classList.add("waiting");
  const said = rest.find((node) => node.matches(".grid") || node.querySelector(".grid")) ?? rest[0];
  // A window can say in its own words what comes after the record is saved.
  if (said) said.dataset.later = root.dataset.later ?? (rest.some((node) => / lini[ea]/.test(node.textContent)) ? "Liniile se adaugă după ce salvați documentul." : "Se completează după ce salvați înregistrarea.");
  root.classList.add("adding");
  const boxes = [...root.querySelectorAll(".locate .find")].map((box) => [box, box.value]);
  for (const [box] of boxes) box.value = "";
  return () => {
    for (const node of off) node.disabled = false;
    for (const node of rest) { node.classList.remove("waiting"); delete node.dataset.later; }
    for (const [box, value] of boxes) box.value = value;
    table.classList.remove("fresh");
    root.classList.remove("adding");
  };
}

/** "Modific", "Șterg" and the validations work with a chosen record: an empty list has none. */
function greyEmpty(root) {
  const tables = [...root.querySelectorAll(".grid")].filter((g) => g.model && !g.closest("form, dialog"));
  const bars = [...root.querySelectorAll(".strip .records, .screen .bar")].filter((bar) => [...bar.children].some((node) => record.test(labelOf(node))) && !bar.closest(".form, dialog"));
  for (const bar of bars) {
    const table = tables.find((node) => bar.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING);
    if (!table || table.model.all().length) continue;
    const main = table === root.querySelector(".grid:not(.aside)");
    const nodes = [...bar.querySelectorAll("button"), ...(main ? root.querySelectorAll(":scope > .foot .operations button") : [])];
    for (const node of nodes) if (/^(Modific|Șterg|Validez|Devalidez)/.test(labelOf(node))) node.disabled = true;
  }
}

/** While a record is typed, its list takes the height that the titles, the row and the further
 * fields need, as far as the window has it; what stands under the list moves down. */
function makeRoom(root, table, holder) {
  const head = table.querySelector("thead").offsetHeight;
  const foot = root.querySelector(":scope > .foot")?.offsetHeight ?? 0;
  const bar = table.offsetHeight - table.clientHeight;
  const need = Math.min(head + holder.offsetHeight + bar + 2, root.clientHeight - foot - 8);
  // What stands around the table in its part of the window, a title or a bar, keeps its height.
  const around = [];
  for (let node = table; node && node !== root; node = node.parentElement) around.push([node, node.offsetHeight - table.offsetHeight]);
  for (const [node, more] of around) node.style.minHeight = `${need + more}px`;
  table.style.scrollPaddingTop = `${head}px`;
}

/** Scrolls the list and the window so that the titles, the row and its further fields show. */
function inSightOf(root, table, holder) {
  const head = table.querySelector("thead").offsetHeight;
  // As little as shows the whole panel, but the row never goes under the titles.
  const under = holder.offsetTop - head;
  holder.style.paddingBottom = "";
  const whole = holder.offsetTop + holder.offsetHeight - table.clientHeight;
  const wanted = whole > under ? under : Math.min(under, Math.max(whole, table.scrollTop));
  // Scrolled by whole lines, so that the titles cut none of them.
  const line = table.querySelector("tbody tr:not(.rest)")?.offsetHeight;
  const top = line ? Math.min(under, Math.ceil(wanted / line) * line) : wanted;
  // Room under the panel, when the list would end before that line.
  const missing = top - (table.scrollHeight - table.clientHeight);
  if (missing > 0) holder.style.paddingBottom = `${missing}px`;
  table.scrollTop = top;
  const [view, list, panel] = [root, table, holder].map((node) => node.getBoundingClientRect());
  const bottom = view.bottom - (root.querySelector(":scope > .foot")?.offsetHeight ?? 0);
  if (list.top < view.top) root.scrollTop -= view.top - list.top;
  else if (panel.bottom > bottom) root.scrollTop += Math.min(panel.bottom - bottom, list.top - view.top);
}

/** The least width of a field that is typed in a row, by what it holds. */
const room = { "Țara destinație": 240, country: 62, county: 66, email: 160, address: 200, iban: 214, street: 160, employee: 160, norm_name: 160, destination: 160, purpose: 200, model: 140, job: 140, place: 150, doctor: 150,
  partner: 150, warehouse: 130, target: 130, work_point: 130, agent: 130, bank: 110, barcode: 110, cnp: 110, child_cnp: 110, city: 100, delegate: 100, keeper: 100, id_issuer: 90, phone: 90,
  number: 76, id_number: 80, vehicle: 80, initial_number: 80, rate: 64, ref_rate: 64, reception_rate: 64, id_series: 60, series: 60, initial_series: 60, cor_code: 62, salary: 70, advance: 70, year: 44, "Tip concediu": 140, "Cod bare": 176, "Cod NC": 84, "Cod CPV": 84 };

/** How wide a list is that shows its longest entry. */
function listWidth(select) {
  const copy = select.cloneNode(true);
  copy.removeAttribute("name");
  copy.style.cssText = "position: absolute; visibility: hidden; width: auto; font-size: 12px";
  document.body.append(copy);
  const width = copy.offsetWidth;
  copy.remove();
  return width;
}

/** Gives the columns of the fields room enough, so that nothing is typed blind, and gives what
 * takes it back. A row that becomes wider than the window scrolls. */
function widen(table, cells) {
  const titles = [...table.querySelectorAll("thead tr:last-child th")];
  const before = new Map();
  for (const { label, at } of cells) {
    const input = label.querySelector("[name]");
    if (input.type === "checkbox") continue;
    const list = input.matches("select:not(.under)") ? Math.min(180, listWidth(input)) : 0;
    // A date needs room for its ten signs and the calendar.
    const wanted = label.querySelector(".date") ? 94 : Math.max(36, Number(input.dataset.room ?? 0), room[titles[at].textContent] ?? room[input.name] ?? 0, list);
    const th = titles[at];
    if (!before.has(th)) before.set(th, th.style.minWidth);
    if (parseFloat(th.style.minWidth || 0) < wanted) th.style.minWidth = `${wanted}px`;
  }
  return () => { for (const [th, width] of before) th.style.minWidth = width; };
}

/** Two fields of one column, as a free name and the list of articles: the one in use shows. */
function share(form, cells) {
  // Tab passes over what the program fills in.
  for (const { label } of cells) for (const input of label.querySelectorAll("input:not(.under)")) input.tabIndex = input.readOnly ? -1 : 0;
  const columns = Map.groupBy(cells, (c) => c.at);
  for (const group of columns.values()) {
    if (group.length < 2) continue;
    const open = group.filter((c) => !c.label.hidden);
    const used = open.find((c) => { const i = c.label.querySelector("[name]"); return i.matches("select") || !i.readOnly; }) ?? open[0];
    const choice = open.find((c) => c.label.querySelector("select"));
    for (const c of group) c.label.classList.toggle("behind", c !== (choice ?? used));
  }
}

/** "Modific" and "Șterg" of the table give their places to "Salvez" and "Renunț". */
function swap(root, table, main, cancel) {
  const strips = [...root.querySelectorAll(".strip .records, .bar")].filter((bar) => [...bar.children].some((node) => record.test(node.textContent.trim()))
    // The bar of the production orders is theirs alone.
    && (!bar.closest(".orders") || bar.parentElement.contains(table)));
  // The nearest bar before the table.
  const strip = strips.filter((bar) => bar.compareDocumentPosition(table) & Node.DOCUMENT_POSITION_FOLLOWING).at(-1) ?? strips[0];
  if (!strip) { main.classList.remove("moved"); cancel.classList.remove("moved"); main.parentElement.classList.remove("moved"); return () => {}; }
  const own = [...strip.children].filter((node) => record.test(node.textContent.trim()));
  // A button that only waits for the form is not one that was off before it.
  const kept = own.map((node) => [node, node.disabled && !node.dataset.waiting, node.hidden]);
  const stand = (real, text) => {
    const node = button(text, () => real.run(new Event("click")), { class: "standin" });
    node.removeAttribute("data-key");
    return node;
  };
  const save = stand(main, "_Salvez");
  const leave = stand(cancel, "_Renunț");
  own[0].after(save, leave);
  own.forEach((node, at) => { if (at === 0) node.disabled = true; else node.hidden = true; });
  return () => {
    save.remove();
    leave.remove();
    for (const [node, disabled, hidden] of kept) { node.disabled = disabled; node.hidden = hidden; }
  };
}

/** The code of a partner or of an article can be typed, as in the reference program; it chooses the record. */
function codeCell(form) {
  const code = form.querySelector("[name=code]");
  const select = form.querySelector("select[name=partner], select[name=item]");
  if (!code || !select || !code.readOnly || select.disabled) return;
  code.readOnly = false;
  code.addEventListener("change", (event) => {
    event.stopPropagation();
    const typed = code.value.trim().toLocaleLowerCase("ro");
    if (!typed) return;
    const options = [...select.options].filter((o) => o.value && !o.disabled);
    const codeOf = (o) => o.text.split(" ")[0].toLocaleLowerCase("ro");
    const found = options.find((o) => codeOf(o) === typed) ?? options.find((o) => codeOf(o).replace(/^0+/, "") === typed.replace(/^0+/, ""));
    if (!found) return;
    select.value = found.value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
}

/** What a button shows beside its screen, such as an accounting note, in a small window. */
function beside(holder) {
  const empty = !holder.childElementCount;
  const typed = holder.querySelector(":scope > .form, :scope > .afloat") ?? holder.querySelector(".form.inline");
  if (empty || typed) { if (empty) holder.classList.remove("afloat"); return; }
  holder.classList.add("afloat");
  if (last) holder.dataset.title = last;
  if (!holder.querySelector(":scope > .closing")) holder.append(el("div", { class: "bar closing" }, button("Închid", () => holder.replaceChildren(), { "data-key": "r" })));
}

const observed = new MutationObserver((changes) => {
  const roots = new Set();
  const rows = new Set();
  for (const { target, addedNodes } of changes) {
    const root = target.closest?.(".screen");
    if (!root) continue;
    if (target.parentElement === root && addedNodes.length && !target.matches(".strip, .foot, .holder")) rows.add(root);
    if (target.matches(".holder")) beside(target);
    for (const node of addedNodes) {
      if (node.nodeType !== Node.ELEMENT_NODE) continue;
      const form = node.matches("form.form") ? node : node.querySelector("form.form");
      if (form && !form.dataset.settled && form.isConnected) settle(form, root);
      if (node.matches(".grid") || node.querySelector(".grid")) roots.add(root);
      if (node.matches("tr")) roots.add(root);
    }
  }
  for (const root of rows) if (root.querySelector(":scope > .foot")) { lineRow(root); greyEmpty(root); }
  for (const root of roots) dress(root);
});
observed.observe(document.getElementById("place"), { childList: true, subtree: true });

afterShow.push(frame);
