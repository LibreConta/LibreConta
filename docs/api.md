# API-ul LibreConta și serverul MCP

[English below](#libreconta-api-and-mcp-server)

API-ul este interfața prin care alte programe lucrează cu LibreConta: un magazin online, un ERP (programul de gestiune al
firmei) sau un script. MCP este un standard prin care un asistent AI, ca Claude sau Codex, folosește funcțiile unui program.

- Prin API faceți ce face un utilizator pe ecrane, cu aceleași reguli, drepturi și întrebări.
- Ce ține de Configurare (utilizatori, chei, rețea, restaurare, ANAF, setări) nu se deschide cu nicio cheie.
- Lista completă a operațiilor este în program: `http://127.0.0.1:7340/api/v1/docs`. Aceeași listă în format OpenAPI (formatul
  obișnuit de descriere a unui API) este la `/api/v1/openapi.json`. Acum sunt 795 de operații.

## Primul apel în trei pași

LibreConta trebuie să fie pornit. Adresa de mai jos este cea de pe calculatorul programului. Dacă portul 7340 este ocupat,
fereastra programului folosește altul; adresa este scrisă în fișierul `adresa` din dosarul cu date. Exemplele sunt pentru un
terminal Linux. Pe Windows folosiți `curl.exe` și schimbați ghilimelele.

### 1. Faceți o cheie

În program, un Admin deschide Administrare, „Acces API”, și apasă „Adaug o cheie”. Cheia are:

- un nume, ca să o recunoașteți;
- utilizatorul în numele căruia lucrează;
- societățile pe care le vede;
- drepturile în plus față de citire (fără bife, cheia numai citește);
- dreptul la salarii și date personale, separat;
- data până la care este bună și numărul de cereri pe minut (120, dacă nu schimbați).

Cheia începe cu `lc_` și se arată o singură dată.

    CHEIE='lc_…'
    API=http://127.0.0.1:7340/api/v1

### 2. Citiți

    curl $API/companies -H "Authorization: Bearer $CHEIE"

```json
{"data":[{"blocked":false,"code":"0001","name":"Exemplu SRL","tax_code":"1235"}],"next_offset":null,"total":1}
```

    curl "$API/companies/0001/suppliers?limit=2&sort=name" -H "Authorization: Bearer $CHEIE"

### 3. Scrieți

Cheia are nevoie de dreptul „Adaugă”. Verificați întâi, fără să salvați:

    curl -X POST $API/companies/0001/suppliers \
      -H "Authorization: Bearer $CHEIE" -H 'Content-Type: application/json' \
      -H 'Check-Only: true' \
      -d '{"name":"Partener Nou SRL","tax_code":"RO1235","address":"Str. Exemplu 1","city":"Cluj-Napoca","county":"CJ"}'

```json
{"checked":true}
```

Apoi salvați, cu un text al dumneavoastră în `Idempotency-Key`:

    curl -X POST $API/companies/0001/suppliers \
      -H "Authorization: Bearer $CHEIE" -H 'Content-Type: application/json' \
      -H 'Idempotency-Key: furnizor-1' \
      -d '{"name":"Partener Nou SRL","tax_code":"RO1235","address":"Str. Exemplu 1","city":"Cluj-Napoca","county":"CJ"}'

Răspunsul este furnizorul salvat, cu `id` și `code`.

O factură se face în trei cereri: `POST …/documents` (cu `direction`, `number`, `date`, `partner`), apoi
`POST …/documents/{id}/lines` pentru fiecare linie, apoi `POST …/documents/validation` cu `{"ids":[…]}`.

## Ce poate o cheie

- Niciodată mai mult decât utilizatorul în numele căruia lucrează.
- Cheia unui Admin lucrează ca un utilizator obișnuit, nu ca Admin. Are numai drepturile bifate la cheie. Nu deschide
  Configurare și nu lucrează în lunile închise.
- Fără dreptul la date personale, ecranele cu salariați, salarii și asociați nu se deschid. În celelalte răspunsuri, CNP,
  IBAN și actul de identitate apar ca `[ascuns]`, și în mijlocul unui text, de exemplu în observații. Un fișier care nu este
  text nu se dă. Registrele contabile se citesc și fără el: acolo stau totalurile salariilor, iar în explicațiile diurnelor
  și ale plăților pot fi nume de salariați.
- Într-un text programul recunoaște aceste date după forma lor, deci pot scăpa unele: o serie de act fără „CI” sau „BI”
  lângă numele unei hârtii, un cont dintr-o țară necunoscută fără „IBAN” sau „cont” înainte, cifrele dintr-un câmp de cod de
  bare. Nu scrieți date personale în observații dacă dați chei fără acest drept.
- `[ascuns]` nu se trimite înapoi, nici în mijlocul unui text: cererea este refuzată. Un câmp ascuns pe care îl lăsați afară
  dintr-o modificare rămâne cum este.
- O citire nu schimbă nimic. Un XML e-Factura descărcat cu o cheie rămâne în trimiterea automată; pe ecran, descărcarea îl
  scoate.
- „Jurnal operare” arată ce a făcut: utilizatorul, apoi „prin” și numele cheii.
- Cheia se oprește sau se șterge din „Acces API”. Ce aștepta aprobare de la ea se încheie atunci.

## De pe alt calculator

API-ul (`/api/v1`) și serverul MCP (`/mcp`) răspund acolo unde intră și colegii.

- **În rețeaua firmei, fără HTTPS** merg la adresa scrisă în paginile „Acces API” și „Asistenți AI”, de exemplu
  `http://192.168.1.10:7340/api/v1`. Cheia circulă atunci neprotejată: cine ascultă în rețea o poate copia.
- **HTTPS este calea mai bună**, și în rețeaua firmei: vedeți [server.md](server.md).
- **Din internet** merg numai cu HTTPS. Fără HTTPS programul refuză cererea.

## Reguli pentru cereri

**Sume și date.** Sumele sunt texte cu punct, `"1210.00"`. Datele sunt `AAAA-LL-ZZ`.

**Fișiere.** Le trimiteți cu `Content-Type: application/octet-stream`. Vin cu numele în `Content-Disposition`.
O cerere are cel mult 64 MB.

**Întrebări.** Unde ecranul întreabă „Continuați?”, răspunsul este 409, cu `question` și `key`:

```json
{"code":"question","error":"Fără cod fiscal (CNP) sau adresă, facturile acestui furnizor nu ajung corect în declarațiile 394 și 406. Continuați?","key":"206b3e4c3d839165","question":"…","yes":false}
```

Ca să răspundeți „da”, trimiteți din nou aceeași cerere cu antetul `Confirmed: 206b3e4c3d839165`.

**Greșeli.** Au textul de pe ecran, un cod și, când se știe, câmpul:

```json
{"code":"invalid","error":"Contul 9999 nu există în planul de conturi","fields":[{"field":"debit","error":"Contul 9999 nu există în planul de conturi"}]}
```

| Stare HTTP | Ce înseamnă |
|---|---|
| 401 | cheie lipsă, necunoscută, oprită sau expirată |
| 403 | cheia sau utilizatorul nu are dreptul |
| 404, 405 | adresa sau metoda nu există în API |
| 409 | o întrebare, sau aceeași cerere este încă în lucru |
| 413 | cererea este prea mare |
| 422 | cererea are o greșeală |
| 429 | prea multe cereri într-un minut; antetul `Retry-After` spune cât să așteptați |

## Fără dubluri

Trimiteți `Idempotency-Key` (cel mult 200 de caractere) la orice cerere care schimbă ceva. Dacă trimiteți aceeași cerere
încă o dată cu același text, programul o face o singură dată. Al doilea răspuns este cel dintâi, cu antetul
`idempotent-replayed: true`.

- Același text cu altă cerere primește 422, `other_request`.
- O cerere refuzată nu a schimbat nimic. O puteți corecta și trimite cu același text.
- Dacă o cerere s-a întrerupt, repetarea primește 409, `in_progress`. Căutați întâi înregistrarea.
- Programul ține minte textele cel puțin 7 zile.

## Verificare fără salvare

Cu antetul `Check-Only: true` se fac toate verificările și nu se salvează nimic. Altă valoare decât `true` sau `false` este
refuzată. Operațiile care trimit ceva în afara programului, de exemplu la ANAF sau prin e-mail, nu se pot verifica așa.

## Liste și ce s-a schimbat

O listă vine pe pagini: `{"data":[…],"total":123,"next_offset":200}`.

| Parametru | Ce face |
|---|---|
| `limit` | rânduri pe pagină: 200, cel mult 1000 |
| `offset` | de la al câtelea rând |
| `sort` | câmpul de ordonare; `-date` înseamnă descrescător |
| `where[câmp]=valoare` | numai rândurile cu acea valoare |
| `changed_since` | numai ce s-a adăugat sau modificat de atunci (UTC) |

`changed_since` merge la documente, articole contabile, furnizori, clienți, articole și documente de stoc.

Pentru tot ce s-a schimbat într-o societate, cu tot cu ștergerile, cereți `/companies/0001/changes?after=0`. Fiecare rând
are un `id`, ce s-a schimbat (`what`, `record`) și cum (`change`: `add`, `modify`, `delete`). Data viitoare cereți `after=`
cu ultimul `id`.

## Mesaje trimise de program (webhooks)

Programul poate anunța alt program când se întâmplă ceva. Un Admin adaugă adresa în „Acces API”, „Adaug o adresă”: numele,
adresa, societatea și evenimentele. Adresa trebuie să fie `https://`.

O adresă din rețeaua firmei sau de pe calculatorul programului este refuzată la adăugare și din nou la fiecare trimitere. Dacă
celălalt program este acolo, un Admin bifează întâi, în Administrare, „Întreținere BD”, pagina „Client-Server”: „Mesajele către
alte programe pot pleca și în rețeaua firmei sau la acest calculator”. Acolo merge și `http://`.

| Eveniment | Când |
|---|---|
| `document.validated` | un document a fost validat |
| `document.devalidated` | un document a fost devalidat |
| `payment.received` | o încasare de la un client |
| `payment.made` | o plată către un furnizor |
| `anaf.answer` | ANAF a răspuns pentru o factură trimisă |
| `invoice.received` | a sosit o factură prin SPV |
| `month.closed` | o lună a fost închisă |

Mesajul este un `POST` cu JSON:

```json
{"type":"document.validated","timestamp":"2026-12-30T17:03:16Z","company":"0001",
 "data":{"document":{"id":18,"direction":"in","type":"","number":"FX 100","date":"2026-12-15","due":"2026-12-15",
   "total":"121.00","partner":{"id":8,"code":"00005","name":"Partener Nou SRL","tax_code":"RO1235"}}}}
```

Răspundeți cu o stare 2xx în cel mult 20 de secunde. Altfel programul încearcă din nou, după 1, 5 și 30 de minute, apoi după
2, 5, 10, 14 și 24 de ore. După ultima încercare mesajul apare ca „nu a ajuns”. Îl puteți trimite din nou din „Mesaje
trimise”. Același mesaj poate sosi de două ori, cu același `webhook-id`. Programul nu urmează redirecționări.

**Semnătura** respectă [Standard Webhooks](https://www.standardwebhooks.com). Secretul, care începe cu `whsec_`, apare o
singură dată, când adăugați adresa. Dacă s-a pierdut, ștergeți adresa și adăugați-o din nou. Verificați fiecare mesaj:

```python
import base64, hashlib, hmac, time

def este_de_la_libreconta(secret, headers, body):
    """secret: textul "whsec_..." din program; body: octetii primiti, neschimbati."""
    key = base64.b64decode(secret.removeprefix("whsec_"))
    ident = headers["webhook-id"]
    moment = headers["webhook-timestamp"]
    if abs(time.time() - int(moment)) > 300:
        return False
    signed = f"{ident}.{moment}.".encode() + body
    expected = "v1," + base64.b64encode(hmac.new(key, signed, hashlib.sha256).digest()).decode()
    return hmac.compare_digest(expected, headers["webhook-signature"])
```

## Asistenți AI (MCP)

Un Admin deschide Administrare, „Asistenți AI”, și apasă „Adaug un asistent”. Fiecare asistent are cheia lui. La început numai
citește. Bifați ce mai poate cere.

- Ce adaugă asistentul rămâne nevalidat.
- Validarea, ștergerea, articolele contabile și alte operații care contează imediat, plățile, e-mailul și trimiterea la ANAF
  nu se fac direct. La fel hotărârile pentru toată firma sau despre bani: setările de impozite și TVA, conturile, cursurile,
  prețurile de vânzare, plajele de numere, setările de salarizare, datele de deschidere. La fel conturile, prețurile, cotele
  și termenele schimbate într-o fișă care există: contul, IBAN-ul, scadența, discountul și limita de sold ale unui partener,
  tipul și prețul unui articol, un salariu, prețul de pe o comandă, durata și conturile unui mijloc fix sau ale unui
  scadențar, orice schimbare a unui contract. Așteaptă în „De aprobat” hotărârea unei persoane. Asistentul le poate cere
  numai dacă dreptul este bifat la cheie și îl are și utilizatorul cheii.
- O cerere pe care nu o hotărăște nimeni expiră după 7 zile. Cât așteaptă, asistentul nu mai poate modifica înregistrarea.
  Dacă o schimbă altcineva după ce ați deschis lista, aprobarea este refuzată și deschideți lista din nou. La fel când s-a
  schimbat o factură sau altă înregistrare pe care cererea numai o numește, de exemplu factura unei plăți.
- La uneltele care scriu, asistentul poate da `repeat_key`, un text al lui: același apel trimis din nou cu același text se
  face o singură dată, ca la `Idempotency-Key`.
- Fără bifa de date personale, CNP, IBAN și sumele salariilor apar ca `[ascuns]`.
- Când cheia este oprită sau expiră, cererile ei se încheie. Dacă între timp cheia a pierdut dreptul, cererea nu se mai
  poate aproba și se încheie.
- Ce citește asistentul ajunge la firma care îl face.
- Textele scrise de alții, de exemplu pe o factură primită, sunt marcate ca date, nu ca instrucțiuni.

Sunt 19 unelte directe: societăți, parteneri, articole, documente, cine nu a plătit, balanța, fișa contului, stocul,
decontul 300 și altele. Celelalte funcții asistentul le caută cu `search_functions` și le cheamă cu `call_function`.

Pagina „Asistenți AI” dă rândurile de mai jos gata scrise, cu căile și cheia dumneavoastră.

### Asistentul pe același calculator

Programul `libreconta-server --mcp` leagă asistentul de LibreConta. LibreConta trebuie să fie pornit. În exemple schimbați
căile.

Claude Code:

    claude mcp add libreconta --env LIBRECONTA_KEY=lc_… -- /opt/libreconta/libreconta-server --mcp --data /var/lib/libreconta

Claude Desktop, în `claude_desktop_config.json`:

```json
{"mcpServers":{"libreconta":{"command":"/opt/libreconta/libreconta-server",
  "args":["--mcp","--data","/var/lib/libreconta"],"env":{"LIBRECONTA_KEY":"lc_…"}}}}
```

Codex, în `~/.codex/config.toml`:

```toml
[mcp_servers.libreconta]
command = "/opt/libreconta/libreconta-server"
args = ["--mcp", "--data", "/var/lib/libreconta"]
env = { LIBRECONTA_KEY = "lc_…" }
```

Programul `--mcp` află adresa din dosarul cu date. Dacă nu poate citi dosarul, de exemplu când LibreConta este un serviciu
cu alt utilizator, puneți și variabila `LIBRECONTA_URL=http://127.0.0.1:7340`.

### Asistentul pe alt calculator

Adresa este `/mcp`. Din internet merge numai cu HTTPS. În rețeaua firmei merge și fără HTTPS, dar cheia circulă neprotejată:
vedeți „De pe alt calculator”, mai sus.

    claude mcp add --transport http libreconta https://conta.firma.ro/mcp --header "Authorization: Bearer lc_…"

Codex, cu cheia în variabila `LIBRECONTA_KEY`:

```toml
[mcp_servers.libreconta]
url = "https://conta.firma.ro/mcp"
bearer_token_env_var = "LIBRECONTA_KEY"
```

Serverul MCP a fost încercat cu bibliotecile oficiale de client, nu cu Claude sau Codex. Proba este
[e2e/mcp-clients.mjs](../e2e/mcp-clients.mjs); comentariul de la începutul fișierului spune de ce are nevoie și cum se rulează.

---

# LibreConta API and MCP server

The API lets other programs work with LibreConta: an online shop, an ERP or a script. MCP is a standard through which an AI
assistant, such as Claude or Codex, calls the functions of a program.

- Through the API you do what a user does on the screens, with the same rules, rights and questions.
- No key opens the settings of the program: users, keys, network, restore, the ANAF connection.
- The complete list of operations is in the program: `http://127.0.0.1:7340/api/v1/docs`, and in OpenAPI form at
  `/api/v1/openapi.json`. There are 795 operations now.

The words of the screens, the messages and the answers of the program are in Romanian.

## A first call in three steps

LibreConta must be running. If port 7340 is busy, the window of the program takes another one; the address is in the file
`adresa` in the data folder. The examples are for a Linux shell.

**1. Make a key.** An Admin opens Administrare, "Acces API", "Adaug o cheie". A key has a name, the user in whose name it works,
companies, rights beyond reading (none ticked: it only reads), a separate right to salaries and personal data, a last day and a
number of requests per minute (120 unless you change it). The key starts with `lc_` and is shown once.

    KEY='lc_…'
    API=http://127.0.0.1:7340/api/v1

**2. Read.**

    curl $API/companies -H "Authorization: Bearer $KEY"
    curl "$API/companies/0001/suppliers?limit=2&sort=name" -H "Authorization: Bearer $KEY"

**3. Write.** The key needs the right to add ("Adaugă"). Check first, then save:

    curl -X POST $API/companies/0001/suppliers \
      -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
      -H 'Check-Only: true' \
      -d '{"name":"Partener Nou SRL","tax_code":"RO1235","address":"Str. Exemplu 1","city":"Cluj-Napoca","county":"CJ"}'

    curl -X POST $API/companies/0001/suppliers \
      -H "Authorization: Bearer $KEY" -H 'Content-Type: application/json' \
      -H 'Idempotency-Key: supplier-1' \
      -d '{"name":"Partener Nou SRL","tax_code":"RO1235","address":"Str. Exemplu 1","city":"Cluj-Napoca","county":"CJ"}'

An invoice takes three requests: `POST …/documents` (`direction`, `number`, `date`, `partner`), then
`POST …/documents/{id}/lines` for each line, then `POST …/documents/validation` with `{"ids":[…]}`.

## What a key can do

- Never more than the user in whose name it works.
- The key of an Admin works as an ordinary user, not as an Admin. It has only the rights ticked on the key. It opens no
  settings and does not work in closed months.
- Without the right to personal data, the screens of employees, salaries and shareholders stay closed. In the other answers,
  personal numeric codes, IBANs and identity cards appear as `[ascuns]`, also in the middle of a text such as the notes. A
  file that is not text is not given. The accounting registers are read without it too: the totals of salaries stand there,
  and names of employees can stand in the explanations of per diems and payments.
- In a text the program finds such data by their form, so some can slip through: the series of an identity card without "CI"
  or "BI" beside the name of another paper, an account of an unknown country without "IBAN" or "cont" before it, the figures
  of a bar code field. Do not write personal data in notes when you give out keys without this right.
- A read changes nothing. An e-invoice XML that is downloaded with a key stays in the automatic sending; a download on the
  screen takes it out.
- The operation log names the user, then "prin" and the name of the key.
- A key is stopped or deleted in "Acces API".

## From another computer

The API (`/api/v1`) and the MCP server (`/mcp`) answer where the colleagues come in too.

- **In the network of the firm, without HTTPS,** they are at the address shown on the pages "Acces API" and "Asistenți AI", such
  as `http://192.168.1.10:7340/api/v1`. The key then travels unprotected: who listens in that network can copy it.
- **HTTPS is the better way,** in the network of the firm too: see [server.md](server.md), in Romanian.
- **From the internet** they answer only with HTTPS. Without HTTPS the program refuses the request.

## Rules of the requests

- **Amounts** are texts with a dot, `"1210.00"`. **Dates** are `YYYY-MM-DD`.
- **Files** go with `Content-Type: application/octet-stream` and come with their name in `Content-Disposition`. A request is at
  most 64 MB.
- **Questions.** Where the screen asks "Continuați?", the answer is 409 with `question` and `key`. Send the same request
  again with `Confirmed: <key>` to say yes.
- **Mistakes** carry `error`, `code` and, when known, `fields`, each with `field` and `error`.
- **Statuses:** 401 bad key; 403 no right; 404 or 405 not in the API; 409 a question, or the same request is still running;
  413 too large; 422 a mistake in the request; 429 too many requests (see `Retry-After`).

## No doubles

Send `Idempotency-Key` (at most 200 characters) with every request that changes something. The same request sent again with
the same text is done once; the second answer carries `idempotent-replayed: true`. The same text with another request gets
422. A refused request changed nothing and may be sent again. A request that was cut off gets 409 `in_progress`: look for
the record first. The texts are remembered for at least 7 days.

## Check without saving

With `Check-Only: true` every check runs and nothing is kept. A value other than `true` or `false` is refused. Operations
that send something outside, such as to ANAF or by e-mail, cannot be checked like that.

## Lists and changes

A list comes in pages: `{"data":[…],"total":123,"next_offset":200}`. Use `limit` (200, at most 1000), `offset`, `sort`
(`-date` for descending), `where[field]=value` and `changed_since` (UTC). `changed_since` works for documents, entries,
suppliers, customers, items and stock documents. For everything that changed in a company, deletions included, ask
`/companies/0001/changes?after=0`, then `after=` the last `id` that you got.

## Webhooks

An Admin adds an address in "Acces API", with a company and events: `document.validated`, `document.devalidated`,
`payment.received`, `payment.made`, `anaf.answer`, `invoice.received`, `month.closed`. The address must be `https://`.

An address in the network of the firm or on the computer of the program is refused when it is added and again with each message.
When the other program is there, an Admin first ticks "Mesajele către alte programe pot pleca și în rețeaua firmei sau la acest
calculator" in Administrare, "Întreținere BD", page "Client-Server". There `http://` works too.

A message is a `POST` with JSON (`type`, `timestamp`, `company`, `data`). Answer with a 2xx status within 20 seconds. Else
the program tries again after 1, 5 and 30 minutes, then after 2, 5, 10, 14 and 24 hours. The same message can arrive twice
with the same `webhook-id`. Redirects are not followed.

The signature follows [Standard Webhooks](https://www.standardwebhooks.com). The secret (`whsec_…`) is shown once, when
the address is added. When it is lost, remove the address and add it again.
The Python function above checks a message.

## AI assistants (MCP)

An Admin opens Administrare, "Asistenți AI", "Adaug un asistent". Each assistant has its own key. At first it only reads.

- What an assistant adds stays a draft that is not validated.
- Validating, deleting, entries that count at once, payments, e-mail and sending to ANAF wait in "De aprobat" for a person.
  So do decisions for the whole company or about money: tax and VAT settings, accounts, exchange rates, sale prices, number
  ranges, payroll settings, opening data. The same holds for accounts, prices, rates and terms changed in a record that is
  there: the account, IBAN, due days, discount and balance limit of a partner, the type and price of an item, a salary, the
  price on an order, the duration and accounts of a fixed asset or a deferral, any change of a contract. The assistant can
  ask for them only when its key has that right and the user of the key has it too.
- A request that nobody decides ends after 7 days. While it waits, the assistant cannot change the record. When somebody else
  changes it after you opened the list, the approval is refused and you open the list again. So it is when an invoice or another
  record has changed that the request only names, such as the invoice of a payment.
- The tools that write take `repeat_key`, a text of the assistant: the same call sent again with the same text is done once,
  as with `Idempotency-Key`.
- Without the right to personal data, personal numeric codes, IBANs and salary amounts appear as `[ascuns]`. A request that
  sends `[ascuns]` back is refused. A covered field that is left out of a change stays as it is.
- When a key is stopped or ends, what it asked for ends too. When the key has lost the right meanwhile, the request cannot be
  approved any more and ends.
- What the assistant reads goes to the company that makes it.
- Texts written by others are marked as data, not instructions.

There are 19 direct tools; the other functions are found with `search_functions` and called with `call_function`. The page
"Asistenți AI" gives the lines to copy, with your paths and your key.

On the same computer the assistant starts `libreconta-server --mcp`, and LibreConta must be running. The settings for Claude
Code, Claude Desktop and Codex are the ones above. If that program cannot read the data folder, set
`LIBRECONTA_URL=http://127.0.0.1:7340`. From another computer use `/mcp`: see "From another computer" above.

The MCP server was tried with the official client libraries, not with Claude or Codex themselves. The trial is
[e2e/mcp-clients.mjs](../e2e/mcp-clients.mjs); the comment at its top says what it needs and how to run it.
