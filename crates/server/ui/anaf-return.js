// ANAF has sent the browser back here. The assistant waits in another tab of the same browser and
// takes the address; when nobody takes it, the user copies it.
const $ = (id) => document.getElementById(id);
const channel = new BroadcastChannel("libreconta.anaf");
const byHand = setTimeout(() => {
  $("said").textContent = "LibreConta nu a preluat răspunsul.";
  for (const id of ["by-hand", "address", "copy"]) $(id).hidden = false;
  $("address").value = location.href;
}, 2500);
channel.addEventListener("message", ({ data }) => {
  if (data !== "taken") return;
  clearTimeout(byHand);
  $("said").textContent = /[?&]error=/.test(location.search) ? "ANAF a refuzat autorizarea. Motivul și ce puteți face sunt în LibreConta; puteți închide această filă."
    : "Gata. Puteți închide această filă și vă întoarceți la LibreConta.";
});
$("copy").addEventListener("click", async () => {
  await navigator.clipboard?.writeText(location.href).catch(() => {});
  $("address").select();
  $("copy").textContent = "Copiat";
});
channel.postMessage({ address: location.href });
