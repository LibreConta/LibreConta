API-ul public LibreConta: tot ce poate face un utilizator pe ecrane, pentru programe.

**Cheia.** Un Admin o face în program: Administrare, Acces API. Se trimite la fiecare cerere: `Authorization: Bearer lc_…`. Cheia nu poate niciodată mai mult decât utilizatorul în numele căruia lucrează.

**De pe alt calculator.** Când programul este deschis pentru rețeaua firmei fără HTTPS, API-ul și `/mcp` răspund și acolo. Cheia circulă atunci neprotejată, așa că HTTPS este calea mai bună. Din internet programul răspunde numai cu HTTPS.

**Date personale.** Fără bifa „Date personale”, cheia nu deschide ecranele cu salariați, salarii și asociați. În celelalte răspunsuri, CNP, IBAN și seria și numărul actului de identitate apar ca `[ascuns]`, și în mijlocul unui text, iar un fișier care nu este text nu se dă. `[ascuns]` nu se trimite înapoi: cererea este refuzată. Un câmp ascuns pe care îl lăsați afară dintr-o modificare rămâne cum este. Bifa nu ascunde însă registrele contabile: cheia le citește și fără ea. Acolo stau totalurile salariilor, iar în explicațiile diurnelor și ale plăților pot fi nume de salariați.

**Listele** vin în pagini: `{ "data": [...], "total": 123, "next_offset": 200 }`. Folosiți `limit`, `offset`, `sort`, `where[câmp]=valoare` și, unde există, `changed_since`.

**Greșelile** au textul de pe ecran, un cod și, când se știe, câmpul: `{ "error": "...", "code": "invalid", "fields": [{ "field": "lines[0].account", "error": "..." }] }`.

**Întrebările.** Unde ecranul întreabă „Continuați?”, răspunsul este 409 cu `question` și `key`. Trimiteți din nou cu antetul `Confirmed: key` ca să răspundeți da.

**Fără dubluri.** Cu `Idempotency-Key: un-text-al-dumneavoastră`, aceeași cerere trimisă de două ori se face o singură dată.

**Asistenții.** Ce cere o cheie de asistent și nu se poate lua înapoi așteaptă hotărârea unei persoane: răspunsul este 202 cu `waiting`. Așteaptă și ce hotărăște pentru toată firma sau despre bani, însemnat aici cu `x-decides`: setările de impozite și TVA, conturile, cursurile, prețurile de vânzare, plajele de numere, formularele de tipărire, setările și drepturile de salarizare, datele de deschidere. La fel, un cont, un IBAN, un termen de plată, un discount, o cotă, un salariu sau un preț schimbat într-o fișă care există.

**Probă.** Cu `Check-Only: true` se fac toate verificările și nu se salvează nimic. Altă valoare decât `true` sau `false` este refuzată.

**Sumele** sunt texte cu punct, `"1210.00"`. **Datele** sunt `AAAA-LL-ZZ`. **Fișierele** se trimit cu `Content-Type: application/octet-stream` și vin cu numele în `Content-Disposition`.

**Mesajele** pleacă spre adresa dumneavoastră când se întâmplă ceva în contabilitate, semnate după Standard Webhooks (antetele `webhook-id`, `webhook-timestamp`, `webhook-signature`). Se pun tot din Acces API.

---

The public API of LibreConta: whatever a user can do on the screens, for programs.

**The key.** An Admin makes it in the program: Administrare, Acces API. Send it with every request: `Authorization: Bearer lc_…`. A key can never do more than the user in whose name it works.

**From another computer.** When the program is open to the network of the firm without HTTPS, the API and `/mcp` answer there too. The key then travels unprotected, so HTTPS is the better way. From the internet the program answers only with HTTPS.

**Personal data.** Without the box "Date personale", a key does not open the screens of employees, salaries and shareholders. In the other answers, personal numeric codes, IBANs and the series and number of identity cards appear as `[ascuns]`, also in the middle of a text, and a file that is not text is not given. Do not send `[ascuns]` back: the request is refused. A covered field that you leave out of a change stays as it is. The box does not hide the accounting registers: the key reads them without it too. The totals of salaries stand there, and names of employees can stand in the explanations of per diems and payments.

**Lists** come in pages: `{ "data": [...], "total": 123, "next_offset": 200 }`. Use `limit`, `offset`, `sort`, `where[field]=value` and, where it exists, `changed_since`.

**Mistakes** have the words of the screen, a code and, when it is known, the field: `{ "error": "...", "code": "invalid", "fields": [{ "field": "lines[0].account", "error": "..." }] }`.

**Questions.** Where the screen asks "Continuați?", the answer is 409 with `question` and `key`. Send the request again with the header `Confirmed: key` to say yes.

**No doubles.** With `Idempotency-Key: a-text-of-yours`, the same request sent twice is done once.

**Assistants.** What the key of an assistant asks for and cannot be taken back waits for a person: the answer is 202 with `waiting`. So does what decides for the whole company or about money, marked here with `x-decides`: tax and VAT settings, accounts, exchange rates, sale prices, number ranges, print forms, payroll settings and rights, opening data. So does another account, IBAN, term of payment, discount, rate, salary or price in a record that is already there.

**Trial.** With `Check-Only: true` every check runs and nothing is kept. A value other than `true` or `false` is refused.

**Amounts** are texts with a dot, `"1210.00"`. **Dates** are `YYYY-MM-DD`. **Files** are sent with `Content-Type: application/octet-stream` and come with their name in `Content-Disposition`.

**Messages** go to your address when something happens in the books, signed as in Standard Webhooks (the headers `webhook-id`, `webhook-timestamp`, `webhook-signature`). They are set up in Acces API too.
