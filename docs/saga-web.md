# Preluarea din SAGA WEB

SAGA WEB este ediția din browser a programului SAGA C, pe serverele producătorului (web.sagasoft.ro). O societate de acolo ajunge în
LibreConta pe două căi. LibreConta numai citește și nu schimbă nimic în SAGA WEB. Trimite acolo numai cheia, codul fiscal și
perioada cerută.

| Calea | Ce vine | Ce vă trebuie |
|---|---|---|
| Arhiva | tot istoricul, ca la o preluare din SAGA C; nu se trimite nimic | arhiva descărcată din SAGA WEB |
| Cheia de acces | începutul unei luni: terți, articole, gestiuni, solduri, stocuri | o cheie făcută de un utilizator Admin din SAGA WEB |

Alegeți arhiva când puteți. Cu cheia nu vin facturile, plățile, articolele contabile, imobilizările și salariile.

> [!IMPORTANT]
> Nicio cale nu a fost încercată cu o societate reală din SAGA WEB. Calea cu arhiva a fost încercată cu arhive din SAGA C. Calea cu
> cheia a fost încercată cu un înlocuitor care răspunde cum spune documentația publică a serviciului. Comparați rezultatul cu
> SAGA WEB înainte de a lucra mai departe.

## Calea cu arhiva

1. Faceți în SAGA WEB o arhivă a societății și descărcați-o pe calculatorul pe care rulează LibreConta.
2. În LibreConta alegeți Administrare, „Preluare din SAGA C”.
3. Scrieți calea arhivei, sau alegeți dosarul în care este, apoi apăsați „Caut”.
4. Scrieți denumirea societății, pentru că arhiva nu o conține. Apăsați „Preiau societățile bifate”.

Programul primește orice ZIP în care este o singură bază de date `.fdb`, oricum s-ar numi, și baza de date neîmpachetată. Dacă în
arhivă este altceva, mesajul spune ce a găsit. La sfârșit se compară rulajul fiecărui cont, în fiecare lună, cu cel din datele vechi.

## Calea cu cheia de acces

1. Faceți societatea în LibreConta, cu același cod fiscal ca în SAGA WEB, și deschideți-o. Nu validați „Preluare date contabile”.
2. În SAGA WEB alegeți Utilizatori, „Integrare API”, „Generează cheie de acces”. Faceți o cheie numai pentru această preluare.
3. În SAGA WEB închideți luna de dinaintea celei cu care începeți în LibreConta.
4. În LibreConta alegeți Administrare, „Preluare din SAGA C”. În partea „Din SAGA WEB” apăsați „Citesc cu o cheie de acces...”.
5. Puneți cheia și luna de începere, apoi apăsați „Citesc din SAGA WEB”.
6. Citiți ce ar veni. Nu s-a scris încă nimic.
7. Apăsați „Scriu în societate”. Programul face întâi o arhivă, `inainte-de-preluarea-web-…`.
8. Dacă nu mai aveți nevoie de cheie, ștergeți-o sau înlocuiți-o în SAGA WEB.

**Așteptarea.** SAGA WEB dă balanța și situația stocurilor o singură dată la 10 minute pentru un cod fiscal. Când trebuie, programul
așteaptă singur și arată cât mai este. Puteți închide fereastra. Dacă citirea se oprește la mijloc, ce a venit nu se mai cere a doua
oară. Ce s-a citit așteaptă în memorie o oră.

**Cheia nouă.** SAGA WEB poate schimba cheia la orice răspuns, iar cea veche nu mai este bună. Programul o folosește imediat pe cea
nouă și o pune în câmp. Dacă aceeași cheie este folosită și de alt program, de exemplu de magazinul online, puneți-o și acolo.
Programul nu scrie cheia în fișiere sau în jurnale și nu o arată altui utilizator. Pe cea nouă o ține în memorie cel mult o zi, sau
până când este oprit.

### Ce vine și cum

- **Conturile** din balanța analitică. Cele care lipsesc aici se adaugă, cu denumirea și tipul de acolo. La un cont care este deja
  aici se ia numai tipul (activ, pasiv sau bifuncțional), iar programul o spune.
- **Soldurile.** La începerea din ianuarie vin soldurile finale din decembrie. La începerea în cursul anului vin soldurile de la 1
  ianuarie și totalul sumelor până la luna de începere. Vin numai în lei. Preluarea datelor contabile se validează singură.
- **Clienții și furnizorii**, cu codurile lor, deci și cu aceleași conturi analitice.
- **Articolele**, cu prețul, cota de TVA, tipul și grupa. Grupa o au numai articolele cu stoc, pentru că lista de articole din
  SAGA WEB nu o spune.
- **Gestiunile**, cantitativ-valorice și la cost. SAGA WEB nu spune felul lor. Pe cea global-valorică sau la preț de vânzare faceți-o
  întâi aici, cu același cod.
- **Stocurile**, ca stocuri inițiale validate.

Terții, articolele, grupele și gestiunile care sunt deja aici cu același cod rămân cum sunt. Dacă un articol are aici altă denumire,
stocul lui nu vine, ca să nu ajungă la alt articol.

După ce sunt puse într-o copie a registrelor, balanța și stocurile sunt comparate cu cele citite. Dacă un sold diferă, nu se scrie
nimic. Un stoc care nu poate veni, de exemplu unul negativ, este lăsat deoparte. Programul spune câte au venit și care au rămas.

### Când ceva nu vine

| Mesajul | Ce faceți |
|---|---|
| „SAGA WEB nu a primit cheia” | faceți altă cheie și verificați codul fiscal al societății |
| „Conturi de cheltuieli și venituri cu sold” | închideți luna în SAGA WEB și citiți din nou |
| „Contul 378 are sold” | o gestiune este la preț de vânzare; faceți-o întâi aici, cu același cod |
| „Codul de articol … este aici …” | același cod este al altui articol; schimbați denumirea de aici dacă este același |
| „Din stocurile de la … vin numai …” | citiți motivele de sub tabel; restul stocului introduceți-l de mână |
| „S-a făcut tipul de articol…” | verificați conturile lui în „Tipuri de articole” |
| „Preluarea datelor contabile este deja validată” | devalidați-o, sau luați numai listele |
| „Balanța din SAGA WEB nu se leagă” | nu s-a scris nimic; verificați acolo conturile numite |

După ce ați îndreptat ceva aici, „Verific din nou” repetă verificarea cu datele citite deja.

Facturile neachitate nu vin. Soldul fiecărui client și furnizor este în contul lui analitic. Ca să închideți facturile una câte una,
introduceți-le pe cele neachitate cu data lor din trecut.

LibreConta nu este făcut, avizat sau susținut de SAGA Software SRL.
