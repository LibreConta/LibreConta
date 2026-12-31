// The page that describes the public API. It draws what /api/v1/openapi.json says, so it cannot
// say something else than the program does.
const el = (tag, props = {}, ...children) => {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key === "class") node.className = value;
    else if (value === true) node.setAttribute(key, "");
    else if (value !== undefined && value !== null && value !== false) node.setAttribute(key, value);
  }
  node.append(...children.flat().filter((c) => c !== null && c !== undefined));
  return node;
};
const said = { ro: { find: "Caut o operație", all: "Toate", takes: "Ce trimiteți", gives: "Ce primiți", parameters: "Parametri", example: "Exemplu", none: "Nu am găsit nimic. Încercați alt cuvânt.", personal: "date personale", field: "Câmp", type: "Tip", always: "mereu", start: "Cum începeți", count: (n) => `${n} operații` },
  en: { find: "Find an operation", all: "All", takes: "What you send", gives: "What you get", parameters: "Parameters", example: "Example", none: "Nothing found. Try another word.", personal: "personal data", field: "Field", type: "Type", always: "always", start: "How to start", count: (n) => `${n} operations` } };
let language = localStorage.getItem("libreconta.docs") ?? (navigator.language.startsWith("ro") ? "ro" : "en");
const description = await (await fetch("/api/v1/openapi.json")).json();
const at = (ref) => ref.split("/").slice(1).reduce((value, name) => value[name], description);
const real = (part) => (part?.$ref ? at(part.$ref) : part);
const half = (text) => { const [ro, en] = (text ?? "").split(" / "); return language === "ro" ? ro : en ?? ro; };
/** `**bold**` and `code`, the only marks that the text has. */
const marked = (text) => text.split(/(\*\*[^*]+\*\*|`[^`]+`)/).map((part) => (part.startsWith("**") ? el("strong", {}, part.slice(2, -2)) : part.startsWith("`") ? el("code", {}, part.slice(1, -1)) : part));

const typeOf = (schema) => {
  const types = [schema?.type ?? []].flat();
  const name = types.filter((t) => t !== "null").join(" | ") || "…";
  return `${schema?.format ? `${name} (${schema.format})` : name}${types.includes("null") ? "?" : ""}${schema?.items ? ` ${typeOf(schema.items)}` : ""}`;
};
/** The fields, those inside others with a dot: `lines[].account`. */
function fields(schema, before = "", out = []) {
  const target = schema?.items && [schema.type].flat().includes("array") ? schema.items : schema;
  for (const [name, part] of Object.entries(target?.properties ?? {})) {
    const list = Boolean(part.items);
    out.push([`${before}${name}${list ? "[]" : ""}`, typeOf(part), target.required?.includes(name)]);
    if (out.length < 400) fields(part, `${before}${name}${list ? "[]" : ""}.`, out);
  }
  return out;
}
const table = (schema) => {
  const rows = fields(schema);
  if (!rows.length) return el("p", { class: "note" }, typeOf(schema));
  return el("table", {}, el("thead", {}, el("tr", {}, el("th", {}, said[language].field), el("th", {}, said[language].type), el("th", {}, ""))),
    el("tbody", {}, rows.map(([name, type, always]) => el("tr", {}, el("td", {}, el("code", {}, name)), el("td", {}, type), el("td", { class: "note" }, always ? said[language].always : "")))));
};
const sample = (schema, deep = 0) => {
  if (!schema || deep > 4) return null;
  if (schema.examples) return schema.examples[0];
  const type = [schema.type ?? []].flat().find((t) => t !== "null");
  if (type === "object") return Object.fromEntries(Object.entries(schema.properties ?? {}).map(([name, part]) => [name, sample(part, deep + 1)]));
  if (type === "array") return [sample(schema.items, deep + 1)].filter((v) => v !== null);
  return { string: "", integer: 1, number: 1, boolean: false }[type] ?? null;
};
function example(method, path, operation) {
  const query = (operation.parameters ?? []).map(real).filter((p) => p.in === "query" && !["limit", "offset", "sort", "changed_since"].includes(p.name));
  const address = `${location.origin}/api/v1${path.replace("{company}", "0001").replace(/\{(\w+)\}/g, "1")}${query.length ? `?${query.map((p) => `${p.name}=${encodeURIComponent(p.schema.examples?.[0] ?? "…")}`).join("&")}` : ""}`;
  const body = operation.requestBody?.content["application/json"]?.schema;
  return [`curl ${method === "GET" ? "" : `-X ${method} `}'${address}' \\`, `  -H 'Authorization: Bearer lc_…'${body ? " \\" : ""}`,
    ...(body ? ["  -H 'Content-Type: application/json' \\", ...(method === "POST" ? ["  -H 'Idempotency-Key: un-text-al-dumneavoastra' \\"] : []), `  -d '${JSON.stringify(sample(body), null, 2)}'`] : [])].join("\n");
}
function details(method, path, operation) {
  const words = said[language];
  const parameters = (operation.parameters ?? []).map(real);
  const takes = Object.entries(operation.requestBody?.content ?? {})[0];
  const gives = Object.entries(operation.responses["200"].content)[0];
  return [parameters.length ? el("div", {}, el("h4", {}, words.parameters), el("ul", {}, parameters.map((p) => el("li", {}, el("code", {}, p.name), ` ${{ path: "", query: "?", header: "header" }[p.in]} `, el("span", { class: "note" }, half(p.description) || typeOf(p.schema)))))) : null,
    takes ? el("div", {}, el("h4", {}, words.takes, " ", el("span", { class: "note" }, takes[0])), table(takes[1].schema)) : null,
    el("div", {}, el("h4", {}, words.gives, " ", el("span", { class: "note" }, gives[0])), table(gives[1].schema)),
    el("div", {}, el("h4", {}, words.example), el("pre", {}, example(method, path, operation)))];
}

function draw() {
  const words = said[language];
  document.documentElement.lang = language;
  const all = Object.entries(description.paths).flatMap(([path, methods]) => Object.entries(methods).map(([method, operation]) => ({ path, method: method.toUpperCase(), operation, text: `${path} ${operation.summary} ${operation.description}`.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "") })));
  let group = "";
  const list = el("div", { class: "operations" });
  const count = el("span", { class: "note" });
  const find = el("input", { type: "search", placeholder: words.find, "aria-label": words.find, oninput: () => show() });
  const tags = el("nav", {}, ["", ...description.tags.map((t) => t.name)].map((name) => el("button", { type: "button", "data-group": name, onclick: () => { group = name; show(); } }, name ? half(description.tags.find((t) => t.name === name).description) : words.all)));
  const show = () => {
    const wanted = find.value.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").split(/\s+/).filter(Boolean);
    const found = all.filter((o) => (!group || o.operation.tags[0] === group) && wanted.every((w) => o.text.includes(w)));
    for (const button of tags.children) button.setAttribute("aria-pressed", String(button.dataset.group === group));
    count.textContent = words.count(found.length);
    list.replaceChildren(...found.map(({ path, method, operation }) => {
      const node = el("details", {}, el("summary", {}, el("span", { class: `method ${method}` }, method), el("code", {}, path), el("span", {}, language === "ro" ? operation.summary : operation.description), operation["x-personal-data"] ? el("span", { class: "personal" }, words.personal) : null));
      node.addEventListener("toggle", () => { if (node.open && node.children.length === 1) node.append(...details(method, path, operation).filter(Boolean)); });
      return node;
    }), ...(found.length ? [] : [el("p", {}, words.none)]));
  };
  const other = el("button", { type: "button", onclick: () => { language = language === "ro" ? "en" : "ro"; localStorage.setItem("libreconta.docs", language); draw(); } }, language === "ro" ? "English" : "Română");
  document.body.replaceChildren(el("header", {}, el("img", { src: "/mark.svg", alt: "", width: 28 }), el("h1", {}, "API LibreConta"), other, el("a", { href: "/api/v1/openapi.json", download: "libreconta-openapi.json" }, "openapi.json")),
    el("section", { class: "intro" }, el("h2", {}, words.start), description.info.description.trim().split("\n\n---\n\n")[language === "ro" ? 0 : 1].split("\n\n").map((p) => el("p", {}, marked(p)))),
    el("div", { class: "find" }, find, count), tags, list);
  show();
}
draw();
