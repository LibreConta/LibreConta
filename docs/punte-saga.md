# Legătura cu programul SAGA C

Legătura ține aceeași societate și în LibreConta, și în SAGA C. Pentru fiecare societate alegeți cât lucrează împreună cele două
programe. Numai un utilizator Admin poate porni legătura.

## Ce vă trebuie

- Societatea în LibreConta, cu același cod fiscal ca în SAGA C. De obicei este preluată din SAGA C.
- Baza de date a societății din SAGA C, adică fișierul `cont_baza.fdb`, la care ajunge calculatorul pe care rulează LibreConta.
- Pentru scriere: motorul Firebird, adică programul care lucrează cu baza de date. Se instalează odată cu programul SAGA C.
  Citirea nu are nevoie de el.
- Pentru scriere: baza de date de versiunea 3.0.607 a programului SAGA C.

## Unde este

Deschideți societatea. Alegeți Administrare, „Preluare din SAGA C”. Sub lista de preluare din SAGA C este partea „Legătura cu SAGA C”.
Alegeți dosarul societății din SAGA C sau fișierul `cont_baza.fdb` din el.

## Cele trei feluri

| Alegerea | Ce face |
|---|---|
| „Oprit” | programele lucrează separat |
| „Numai citire” | LibreConta citește ce s-a schimbat în SAGA C și nu scrie nimic acolo |
| „Citire și scriere” | ce lucrați în LibreConta ajunge în SAGA C, iar ce lucrați în SAGA C ajunge în LibreConta |

**Prima legătură** aduce registrele din LibreConta la ce este acum în SAGA C. Programul vă întreabă înainte. Face întâi o arhivă,
numită `inainte-de-sincronizare-…`. Ce ați lucrat numai în LibreConta rămâne în acea arhivă. La prima legătură nu se scrie nimic
în SAGA C.

Programul nu sincronizează singur. Sincronizarea o porniți dumneavoastră:

1. Închideți programul SAGA C.
2. „Verific ce s-a schimbat” arată ce ar trece în fiecare parte. Nu schimbă nimic.
3. „Sincronizez acum” aduce cele două la fel. Poate dura câteva minute.

## Ce trece din SAGA C în LibreConta

Trece ce aduce o preluare din SAGA C: conturile, articolele contabile, terții, articolele, gestiunile, documentele cu plățile lor,
stocurile și închiderile de lună. Setările trec numai dacă le-ați schimbat în SAGA C.

Câteva părți trec întregi, nu înregistrare cu înregistrare. Când se schimbă ceva în SAGA C într-o astfel de parte, toată partea
vine din SAGA C și o înlocuiește pe cea din LibreConta:

- salariați și salarii;
- efecte de plată (cecuri și bilete);
- mașini și foi de parcurs;
- comenzi și contracte;
- alerte;
- acționari și filiale;
- articole alternative în rețete;
- prețuri și coduri pe clienți;
- adrese de livrare;
- tipuri de articole;
- conturi SAF-T și istoricul e-Factura;
- reevaluări.

Ce adăugați sau schimbați în LibreConta într-o astfel de parte nu ajunge în SAGA C. Rămâne în LibreConta. Programul nu înlocuiește
o astfel de parte fără să întrebe. Când se schimbă mai târziu aceeași parte și în SAGA C, arată un conflict pentru toată partea, de
exemplu „Efecte de plată”. Alegeți ce parte rămâne.

## Ce trece din LibreConta în SAGA C

Numai în felul „Citire și scriere”:

- conturile, furnizorii, clienții, gestiunile și articolele, cu rețetele lor;
- soldurile inițiale ale unei societăți care a început în ianuarie;
- intrările și ieșirile, cu liniile, plățile și articolele lor contabile;
- intrările și ieșirile în valută, cu taxa vamală, comisionul, accizele și plățile lor în valută;
- facturile de cheltuieli asociate unei intrări (de exemplu transportul), cu partea lor din costul mărfii;
- transferurile, bonurile de consum, producția și inventarierile;
- darea în folosință și casarea obiectelor de inventar, și modificările de preț cu un singur articol pe document;
- mijloacele fixe cu amortizarea lor lunară, și cheltuielile și veniturile în avans;
- articolele contabile scrise de mână și notele de salarii;
- închiderile de lună și blocarea lunilor închise.

În felul „Numai citire”, ce lucrați în LibreConta rămâne numai în LibreConta. Programul vă spune câte înregistrări sunt.

## Ce rămâne numai în LibreConta

- Din statele de salarii trec numai notele contabile.
- O casare validată trece abia după ce faceți descărcarea stocului din luna ei. Până atunci programul o arată aici.
- Un cont din planul standard care lipsește din SAGA C, de exemplu 6351, trece abia când îl folosiți.
- Din aceste documente trec numai notele contabile:
  - o intrare în valută cu poziții tarifare sau cu transport pe linii;
  - un document în valută cu TVA la încasare;
  - o factură asociată scrisă în valută, și intrarea în valută care are o factură asociată.
- Din reevaluarea de la sfârșitul lunii trec numai notele contabile.
- Contractele, comenzile și fișierele atașate nu trec.
- Ce schimbați numai în LibreConta într-una dintre părțile întregi de mai sus nu trece.
- Ștergerea unui cont, furnizor, client, articol sau a unei gestiuni nu trece: acela rămâne în SAGA C.

După „Verific ce s-a schimbat” programul arată ce rămâne numai în LibreConta, cu numărul de înregistrări.

**Înregistrări care opresc scrierea.** Programul nu știe cum le ține programul SAGA C, deci nu le scrie:

- stocul inițial, dezmembrarea, operația specială și reglarea;
- modificarea de preț cu mai multe articole pe un document, sau numai pentru o gestiune;
- casarea în care o linie ia obiecte din mai multe dări în folosință;
- operațiile mijloacelor fixe: modernizarea, reevaluarea, suspendarea, reactivarea, casarea și vânzarea;
- soldurile inițiale schimbate, la o societate care a început în cursul anului.

Dacă o astfel de înregistrare este validată, sincronizarea nu pornește și programul spune care este. Devalidați-o și
faceți-o în SAGA C, sau puneți legătura pe „Numai citire”. O modificare de preț sau o casare se poate și împărți pe mai multe documente sau linii.

Două mijloace fixe nu pot avea același număr de inventar. Dacă în ambele programe a apărut unul nou cu același număr, schimbați
numărul în LibreConta și reluați.

## Literele și textele lungi

Baza de date din SAGA C nu poate păstra ș, ț și ă. Ele ajung în SAGA C ca s, t și a. Alte semne pe care ea nu le are ajung în SAGA C
ca `?`. Textele prea lungi se scurtează în SAGA C, iar programul vă spune câte.

## Când ambele părți au schimbat aceeași înregistrare

Atunci nu se scrie nimic, în niciun program. Apare un tabel: înregistrarea, ce s-a întâmplat în LibreConta și ce s-a întâmplat în SAGA C,
și în ce diferă cele două. La fel întreabă programul și pentru o setare schimbată în ambele părți.
Pentru fiecare alegeți „Rămâne cea de aici” sau „Rămâne cea din SAGA C”. Deasupra sunt „Toate de aici” și „Toate din SAGA C”.
Apoi sincronizați din nou.

> [!WARNING]
> La o parte întreagă, de exemplu salariile, „Rămâne cea din SAGA C” înlocuiește toată partea din LibreConta cu cea din SAGA C.
> Ce ați schimbat numai în LibreConta în acea parte dispare din registre. Dacă nu sunteți sigur, faceți întâi o arhivă.

Dacă în ambele programe a apărut un terț sau un articol nou cu același cod și alt nume, schimbați codul în LibreConta și reluați.

Declarațiile 300 salvate în SAGA C vin aici, fiecare la luna ei. Cele salvate în LibreConta rămân și nu trec în SAGA C, care și le face
singur. Dacă aceeași lună este salvată în ambele, cu alte sume, programul vă întreabă care rămâne. Numai la prima legătură nu
întreabă: rămâne cea din SAGA C, cea de aici este în arhiva făcută atunci, iar raportul o spune.

O sumă neachitată corectată de mână trece în ambele sensuri. Dacă ați corectat-o la același document și aici, și în SAGA C, programul
vă întreabă care rămâne.

**Ștergeri în SAGA C.** Un cont, un terț, un articol sau o gestiune șters în SAGA C rămâne cât timp îl folosește ceva din
LibreConta; la „Citire și scriere” este scris din nou în SAGA C. Un document șters în SAGA C, dar plătit în LibreConta, este un
conflict. Când lipsesc deodată cel puțin zece înregistrări, programul întreabă dacă nu cumva s-a restaurat în SAGA C o arhivă mai veche.

## Cum scrie programul

Programul nu schimbă direct baza de date din SAGA C.

1. Face o copie a bazei de date din SAGA C.
2. Scrie schimbările în copie, cu motorul Firebird.
3. Citește copia din nou, ca la o preluare. O compară cu registrele din LibreConta: articole contabile, mișcări de stoc, totaluri și
   sume neachitate.
4. Numai dacă sunt la fel, copia ia locul bazei de date din SAGA C, dintr-o singură mișcare.

Înainte de prima scriere dintr-o zi, programul păstrează baza de date din SAGA C așa cum era. O pune în dosarul societății din
LibreConta, ca `punte/cont_baza-AAAA-LL-ZZ.fdb`. Ține ultimele 14 astfel de copii. Baza de dinainte de ultima scriere este
`punte/ultima.fdb`.

> [!IMPORTANT]
> Înainte de prima „Citire și scriere” faceți o arhivă din SAGA C și țineți-o în alt loc.

**Cum vă întoarceți.** Puneți legătura pe „Oprit”, închideți programul SAGA C și copiați `punte/ultima.fdb` peste `cont_baza.fdb` din
dosarul societății din SAGA C. Pentru starea de la începutul unei zile, copiați fișierul cu data ei.

Lângă baza de date din SAGA C apare un fișier mic, `cont_baza.fdb.libreconta`. El spune care sincronizare a scris ultima. Nu îl
ștergeți: fără el, programul vă cere să alegeți din nou baza de date.

Programul nu folosește nicio parolă a programului SAGA C.

## Când ceva nu merge

| Ce se întâmplă | Ce face programul |
|---|---|
| motorul Firebird refuză o comandă | nu schimbă nimic în SAGA C și arată răspunsul lui |
| copia nu iese la fel cu registrele | se oprește, nu schimbă nimic și arată primele diferențe |
| baza de date din SAGA C este acum de altă versiune | nu scrie; puneți legătura pe „Numai citire” |
| baza de date se schimbă în timpul sincronizării | nu scrie în ea; închideți programul SAGA C și reluați |
| cineva lucrează în LibreConta în timpul sincronizării | se oprește; reluați |
| baza de date este încă folosită în SAGA C | nu o înlocuiește; închideți SAGA C și reluați |
| nu mai este loc pe discul cu datele din LibreConta | nu schimbă nimic în SAGA C; faceți loc și reluați |
| sincronizarea s-a întrerupt: a căzut curentul, sau a rămas deschis programul SAGA C | următoarea sincronizare termină singură ce a rămas |
| după întrerupere s-a lucrat mai departe în SAGA C | ce ați lucrat în LibreConta așteaptă și trece atunci, o singură dată |
| registrele din LibreConta au fost restaurate dintr-o arhivă | vă cere să alegeți din nou baza de date |

După o întrerupere nu trebuie să alegeți din nou baza de date.

## Arhiva pentru programul SAGA C

Puteți duce o societate din LibreConta în SAGA C ca arhivă. În partea de legătură, apăsați „Fac o arhivă pentru SAGA C…”.

1. Faceți în SAGA C o societate nouă, goală.
2. Închideți programul SAGA C și alegeți în LibreConta dosarul acelei societăți.
3. Restaurați în SAGA C arhiva făcută, din „Salvare/Restaurare”.

LibreConta completează o copie a bazei de date a societății goale. O verifică: o citește ca la o preluare și o compară. Apoi o
împachetează la fel cum își face arhivele programul SAGA C.

Arhiva are nevoie de motorul Firebird și de versiunea 3.0.607 din SAGA C. O societate care are deja date este refuzată. Programul
arată ce nu are loc în arhivă. LibreConta păstrează ultimele 3 arhive făcute.

Trec și setările pe care le citește o preluare: metoda de descărcare din stoc, perioada fiscală TVA, închiderea lunară sau
trimestrială, opțiunile de stoc și adresa societății. Metoda este cea de acum: în SAGA C nu există o metodă pentru fiecare lună. Un
mijloc fix cu modernizări, reevaluări sau alte operații rămâne în LibreConta; trec numai notele lui contabile.

Dacă societatea a început în cursul anului, după restaurare devalidați și validați din nou „Preluare date contabile” în SAGA C.
Altfel soldurile preluate stau la conturi, dar lipsesc din balanțele programului SAGA C.

## Limite

- Închideți programul SAGA C, pe toate calculatoarele din rețea, cât LibreConta scrie în baza de date. Nu se poate lucra în amândouă în același timp.
- Scrierea merge numai la versiunea 3.0.607 a bazei de date din SAGA C.
- Legătura a fost încercată numai pe bazele de test ale unei societăți inventate, nu pe datele unei firme reale.
- Niciun contabil nu a verificat ce scrie programul în SAGA C.
- Nimeni nu a restaurat încă o arhivă făcută de LibreConta cu butonul din SAGA C. Butonul cere o licență.
- Pe un Windows adevărat legătura nu a fost încercată. A mers în Wine, cu LibreConta și programul SAGA C pe același calculator.

LibreConta nu este făcut, avizat sau susținut de SAGA Software SRL.
