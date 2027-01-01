// Where things are at ANAF, and how ANAF calls them. The portal is new since December 2026 and
// still changes: when a page has moved, this is the only file to correct.
// Tried on 30.12.2026, up to the login. The words are those of its page "Detalii aplicație".
export const links = {
  /** Asks to make a developer of an account that has a user name and a password (3 steps). */
  accountAdded: "https://spv.anaf.ro/public/inregistrare_v2/api/adauga?startFrom=PAS_DEV_Optiuni&language=ro",
  /** Makes a new account (5 steps), also for who has only a certificate. */
  accountNew: "https://spv.anaf.ro/public/inregistrare_v2/api?startFrom=PAS_DEV_Optiuni&language=ro",
  login: "https://spv.anaf.ro/public/autentificare_v2?language=ro",
  /** Where one writes to ANAF. */
  contact: "https://spv.anaf.ro/spv/formularContact_v2",
  /** The film of ANAF about all of this. */
  film: "https://www.youtube.com/watch?v=7BUs0agwpiU",
};
/** The way to the list of applications, in the words of the portal. */
export const path = ["Servicii", "Profil OAuth", "Gestionare aplicații", "Înregistrare aplicație nouă"];
/** The list alone, where an application can be deleted. */
export const listed = path.slice(0, 3);
export const services = ["E-Factura", "E-Transport"];
export const words = { name: "Denumire aplicație", id: "ID client", secret: "Secret client", callback: "URL de callback" };
/** The name that the application gets there. Any name will do. */
export const NAME = "LibreConta";
