// Where every file goes that the program makes. A browser downloads it; the window of the
// program gives it to the program, which writes it among the downloads of the user.
export const way = { keep: null };

export const keepFile = (blob, name) => (way.keep ?? downloaded)(blob, name);

export function downloaded(blob, name) {
  const link = Object.assign(document.createElement("a"), { href: URL.createObjectURL(blob), download: name });
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
}
