// A date is typed as in the desktop program: 05022026, 5.2.2026 or 0502 for this year. It
// shows as 05.02.2026 whatever the language of the browser is. A month, an hour and a date
// with its hour are typed the same way: 022026, 0830, 050220260830. The field of the browser
// stays underneath, keeps the value and gives its calendar.

const two = (n) => String(n).padStart(2, "0");
/** The day of a typed text as `2026-02-05`, or null. */
export function dayOf(typed, year = new Date().getFullYear()) {
  const text = typed.trim();
  if (/^\d{4}-\d{2}-\d{2}$/.test(text)) return text;
  const parts = /^\d+$/.test(text) ? [text.slice(0, 2), text.slice(2, 4), text.slice(4)] : text.split(/[.,/\- ]+/);
  const [d, m, y = ""] = parts.map((p) => p.trim());
  if (!/^\d{1,2}$/.test(d ?? "") || !/^\d{1,2}$/.test(m ?? "") || !/^(\d{2}|\d{4})?$/.test(y)) return null;
  const whole = y.length === 4 ? Number(y) : y ? 2000 + Number(y) : year;
  const day = new Date(whole, Number(m) - 1, Number(d));
  if (day.getMonth() !== Number(m) - 1 || day.getDate() !== Number(d)) return null;
  return `${whole}-${two(m)}-${two(d)}`;
}
const shown = (value) => value.split("-").reverse().join(".");
/** The month of a typed text as `2026-02`, or null. */
export function monthOf(typed) {
  const text = typed.trim();
  const [, m, y] = /^(\d{1,2})[.,/\- ]?(\d{4}|\d{2})$/.exec(text) ?? [];
  const [, year = y?.length === 2 ? `20${y}` : y, month = m] = /^(\d{4})-(\d{1,2})$/.exec(text) ?? [];
  return Number(month) >= 1 && Number(month) <= 12 ? `${year}-${two(month)}` : null;
}
/** The hour of a typed text on 24 hours as `08:30`, or null. */
export function hourOf(typed) {
  const text = typed.trim();
  const [, h, m = "0"] = /^(\d{1,2})(?:[.,: ]?(\d{2}))?$/.exec(text) ?? [];
  return h !== undefined && Number(h) < 24 && Number(m) < 60 ? `${two(h)}:${two(m)}` : null;
}
/** A typed date with its hour as `2026-02-05T08:30`, or null. */
export function momentOf(typed) {
  const text = typed.trim();
  const [, day, hour] = /^(\S+?)(?:T|\s+|(?<=^\d{8}))(\S+)$/.exec(text) ?? [];
  const [d, h] = [day && dayOf(day), hour && hourOf(hour)];
  return d && h ? `${d}T${h}` : null;
}
/** Puts the separators between the digits as they are typed. A first digit of a month or of an
 * hour that cannot start a pair gets its zero. */
function spaced(typed, parts) {
  let digits = typed.replace(/\D/g, "");
  let out = "";
  for (const [size, before, most] of parts) {
    if (!digits) break;
    if (most !== undefined && Number(digits[0]) > most) digits = `0${digits}`;
    out += before + digits.slice(0, size);
    digits = digits.slice(size);
  }
  return out;
}
const kinds = {
  date: { hint: "zz.ll.aaaa", parts: [[2, ""], [2, "."], [4, "."]], read: dayOf, show: shown, calendar: true },
  month: { hint: "ll.aaaa", parts: [[2, "", 1], [4, "."]], read: monthOf, show: shown, calendar: true },
  time: { hint: "oo:mm", parts: [[2, "", 2], [2, ":"]], read: hourOf, show: (value) => value.slice(0, 5) },
  "datetime-local": { hint: "zz.ll.aaaa oo:mm", parts: [[2, ""], [2, "."], [4, "."], [2, " ", 2], [2, ":"]], read: momentOf,
    show: (value) => `${shown(value.slice(0, 10))} ${value.slice(11, 16)}`, calendar: true },
};
export const isDated = (type) => Object.hasOwn(kinds, type);
/** Told about every value that a field of a date shows. */
export const watch = { drawn: null };

/** Puts the typed box over a field of a date, a month or an hour that already stands in its label. */
export function dateBox(input) {
  const kind = kinds[input.type];
  const size = kind.parts.reduce((all, [digits]) => all + digits, 0);
  const box = document.createElement("input");
  box.type = "text";
  box.className = input.type === "date" ? "date" : `date ${input.type === "datetime-local" ? "moment" : input.type}`;
  box.inputMode = "numeric";
  box.autocomplete = "off";
  box.placeholder = kind.hint;
  box.maxLength = kind.hint.length;
  const calendar = document.createElement("button");
  calendar.type = "button";
  calendar.className = "calendar";
  calendar.tabIndex = -1;
  calendar.title = "Calendar";
  calendar.setAttribute("aria-label", "Calendar");
  const draw = () => {
    if (document.activeElement !== box || kind.read(box.value) !== input.value) box.value = input.value ? kind.show(input.value) : "";
    box.disabled = calendar.disabled = input.disabled;
    box.readOnly = input.readOnly;
    box.required = input.required;
    watch.drawn?.(input);
  };
  const commit = () => {
    const day = box.value.trim() ? kind.read(box.value) : "";
    if (day === null) { box.classList.add("wrong"); return; }
    box.classList.remove("wrong");
    if (day === input.value) return draw();
    input.value = day;
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
    draw();
  };
  box.addEventListener("input", (event) => {
    event.stopPropagation();
    // The dots come by themselves while digits are typed, unless the user puts one after a single digit.
    if (event.inputType?.startsWith("insert") && /^[\d.: ]+$/.test(box.value) && box.selectionStart === box.value.length && !/\.\d\.|^\d[.:]| \d:/.test(box.value)) {
      box.value = spaced(box.value, kind.parts);
    }
    if (box.value.replace(/\D/g, "").length === size && kind.read(box.value)) {
      commit();
      // A whole date goes on to the next field by itself, as in the old program.
      if (event.inputType?.startsWith("insert") && box.selectionStart === box.value.length) box.dispatchEvent(new CustomEvent("whole", { bubbles: true }));
    }
  });
  box.addEventListener("change", (event) => { event.stopPropagation(); commit(); });
  box.addEventListener("focus", () => box.select());
  box.addEventListener("blur", () => { commit(); if (box.classList.contains("wrong")) { box.classList.remove("wrong"); draw(); } });
  for (const kind of ["input", "change"]) input.addEventListener(kind, draw);
  calendar.addEventListener("click", (event) => {
    event.preventDefault();
    try { input.showPicker(); } catch { input.focus(); }
  });
  // The program sets values, and says which fields can be typed in, without an event.
  const own = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
  Object.defineProperty(input, "value", { configurable: true, get() { return own.get.call(this); }, set(v) { own.set.call(this, v); draw(); } });
  new MutationObserver(draw).observe(input, { attributes: true, attributeFilter: ["disabled", "readonly", "value"] });
  input.tabIndex = -1;
  input.classList.add("under");
  input.addEventListener("focus", () => box.focus());
  input.before(box);
  if (kind.calendar) input.after(calendar);
  draw();
}
