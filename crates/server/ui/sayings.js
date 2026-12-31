// The line under the logo of the empty desktop: another one each time the desktop is seen again.
// No line names another program or its makers.
export const SAYINGS = [
  "Software deschis, pentru minți deschise.",
  "Pentru că simțim nevoia de a evolua.",
  "Nu rămânem blocați în 1995 - promitem!",
  "Închidem luna, nu mintea.",
  "Închidem conturi, deschidem drumuri.",
  "Progresul nu cere cheie de licență.",
  "Mijloace fixe, da. Idei fixe, nu.",
  "Pasivi suntem doar în bilanț.",
  "„Nu se poate” a fost stornat.",
  "Am reportat soldurile, nu și mentalitatea.",
  "Ideile învechite sunt amortizate integral.",
  "La inventar am găsit idei în plus.",
  "Avem cheltuieli în avans. Și idei la fel.",
  "Deductibilitate limitată, imaginație nelimitată.",
  "Singura noastră limită este plafonul de casă.",
  "Dăm credit ideilor noi.",
  "Rutina a ajuns la scadență.",
  "371 = 401. Progres = curaj.",
  "Dinozaurii aveau și ei un program stabil.",
  "Am aerisit. Mirosea a 1995.",
  "Anii '90 au sunat. Își vor butoanele înapoi.",
  "Bun venit în mileniul acesta.",
  "Actualizăm programul, nu doar anul din subsol.",
  "Respectăm istoria. De aceea am lăsat-o în urmă.",
  "Ferestre noi, aer proaspăt.",
  "Compatibil cu viitorul.",
  "Nostalgia stă bine în album, nu în meniu.",
  "Evoluția este inclusă. Preț: 0 lei.",
  "Nu ne e frică de butonul „Modific”.",
  "Am apăsat „Adaug” la idei și „Șterg” la scuze.",
];
const LAST = "libreconta.saying";

/** Puts another line under the logo, never the one that stood there last. */
export function newSaying() {
  const others = SAYINGS.filter((text) => text !== localStorage.getItem(LAST));
  const text = others[Math.floor(Math.random() * others.length)];
  localStorage.setItem(LAST, text);
  document.getElementById("saying").textContent = text;
}
newSaying();
