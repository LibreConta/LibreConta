// A field that chooses a file. The browser writes its own field in the language of the browser,
// so the program draws a button and the name of the file, and the real field lies unseen over
// them: the click, the keys, the labels and the screen readers still meet it.
import { counted, el, say } from "./ui.js";

/** Whether the field takes the file, by the list that its chooser follows. */
const fits = (accept, file) => !accept || accept.split(",").some((kind) => (kind.startsWith(".") ? file.name.toLowerCase().endsWith(kind) : file.type === kind));
/** ".xml,text/xml" reads "XML". */
const kindsOf = (accept) => [...new Set(accept.split(",").map((kind) => kind.split("/").pop().replace(".", "").toUpperCase()))].join(", ");

export function fileField(input) {
  const name = el("span", { "aria-hidden": "true" });
  const node = el("span", { class: "file-field" }, input, el("span", { class: "file-button", "aria-hidden": "true" }, input.multiple ? "Aleg fișierele…" : "Aleg fișierul…"), name);
  const draw = () => {
    const files = [...input.files];
    name.textContent = !files.length ? "niciun fișier ales" : files.length === 1 ? files[0].name : counted(files.length, "fișier ales", "fișiere alese");
    name.className = files.length ? "file-name" : "file-name none";
    // An empty title also keeps the browser from showing a tooltip of its own.
    input.title = files.map((file) => file.name).join("\n");
  };
  input.addEventListener("change", draw);
  // Enter opens the chooser, as on a button; in a record it does not go to the next field.
  input.addEventListener("keydown", (event) => { if (event.key === "Enter") event.stopPropagation(); });
  // The program empties a field without an event.
  const own = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value");
  Object.defineProperty(input, "value", { configurable: true, get() { return own.get.call(this); }, set(value) { own.set.call(this, value); draw(); } });
  // The desktop program cancels what is dropped anywhere, so a drop is taken here.
  node.addEventListener("dragover", (event) => {
    if (input.disabled || !event.dataTransfer.types.includes("Files")) return;
    event.preventDefault();
    node.classList.add("over");
  });
  node.addEventListener("dragleave", () => node.classList.remove("over"));
  node.addEventListener("drop", (event) => {
    node.classList.remove("over");
    if (input.disabled || !event.dataTransfer.files.length) return;
    event.preventDefault();
    event.stopPropagation();
    const dropped = [...event.dataTransfer.files].slice(0, input.multiple ? undefined : 1);
    const other = dropped.find((file) => !fits(input.accept, file));
    if (other) return say(`Fișierul „${other.name}” nu se potrivește aici. Alegeți un fișier ${kindsOf(input.accept)}`, true);
    const taken = new DataTransfer();
    for (const file of dropped) taken.items.add(file);
    input.files = taken.files;
    for (const kind of ["input", "change"]) input.dispatchEvent(new Event(kind, { bubbles: true }));
  });
  draw();
  return node;
}
