// Code 128 (ISO/IEC 15417) as bars of a drawing: set B for text, set C for long runs of figures.

// The widths of bars and spaces of the values 0 to 106, the last one the stop pattern.
const patterns = ("212222 222122 222221 121223 121322 131222 122213 122312 132212 221213 221312 231212 112232 122132 122231 113222 123122 123221 223211 221132 " +
  "221231 213212 223112 312131 311222 321122 321221 312212 322112 322211 212123 212321 232121 111323 131123 131321 112313 132113 132311 211313 " +
  "231113 231311 112133 112331 132131 113123 113321 133121 313121 211331 231131 213113 213311 213131 311123 311321 331121 312113 312311 332111 " +
  "314111 221411 431111 111224 111422 121124 121421 141122 141221 112214 112412 122114 122411 142112 142211 241211 221114 413111 241112 134111 " +
  "111242 121142 121241 114212 124112 124211 411212 421112 421211 212141 214121 412121 111143 111341 131141 114113 114311 411113 411311 113141 " +
  "114131 311141 411131 211412 211214 211232 2331112").split(" ");

/** The values of the symbols of a printable ASCII text, from the start to the check. */
export function values128(text) {
  const values = [];
  let at = 0;
  let set = null;
  const figures = (from) => /^\d*/.exec(text.slice(from))[0].length;
  const plain = () => {
    if (set === null) values.push(104);
    set = "B";
  };
  while (at < text.length) {
    const run = figures(at);
    if (set !== "C" && (run >= 6 || (run >= 4 && (set === null || at + run === text.length)))) {
      // An odd run leaves its first figure to set B.
      if (run % 2) {
        plain();
        values.push(text.charCodeAt(at) - 32);
        at += 1;
      }
      values.push(set === null ? 105 : 99);
      set = "C";
    } else if (set === "C" && run >= 2) {
      values.push(Number(text.slice(at, at + 2)));
      at += 2;
    } else {
      if (set === "C") {
        values.push(100);
        set = "B";
      }
      plain();
      values.push(text.charCodeAt(at) - 32);
      at += 1;
    }
  }
  // The start counts once, each symbol after it as many times as its place.
  const check = values.reduce((sum, value, place) => sum + value * Math.max(1, place), 0) % 103;
  return [...values, check];
}

/** The bars of a text, with the quiet zone of ten modules on each side. */
export function code128(text) {
  const widths = [...values128(text), 106].map((value) => patterns[value]).join("");
  const svg = (tag) => document.createElementNS("http://www.w3.org/2000/svg", tag);
  const drawing = svg("svg");
  let x = 10;
  [...widths].forEach((width, place) => {
    const size = Number(width);
    if (place % 2 === 0) {
      const bar = svg("rect");
      for (const [key, value] of [["x", x], ["y", 0], ["width", size], ["height", 40]]) bar.setAttribute(key, value);
      drawing.append(bar);
    }
    x += size;
  });
  drawing.setAttribute("viewBox", `0 0 ${x + 10} 40`);
  drawing.setAttribute("preserveAspectRatio", "none");
  // A module of 0.25 mm is what a hand scanner reads well.
  drawing.setAttribute("width", `${((x + 10) / 4).toFixed(1)}mm`);
  drawing.setAttribute("height", "12mm");
  return drawing;
}
