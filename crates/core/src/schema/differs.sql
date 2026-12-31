-- Instalments that the user took out of a contract; the plan does not write them again.
CREATE TABLE installment_removed (
    contract INTEGER NOT NULL REFERENCES contract (id) ON DELETE CASCADE,
    number   INTEGER NOT NULL,
    PRIMARY KEY (contract, number)
) STRICT, WITHOUT ROWID;

-- The permanent alerts of "Memento", off in a new company. A monthly alert has its day, a
-- quarterly one the day of the month after the quarter, a yearly one its day and month.
-- Terms as SAGA C 3.0.607 proposes them (seen 27.12.2026); the user changes them.
CREATE TABLE permanent_alert (
    key       TEXT PRIMARY KEY,
    position  INTEGER NOT NULL,
    text      TEXT NOT NULL,
    term      TEXT NOT NULL CHECK (term IN ('monthly', 'quarterly', 'yearly')),
    day       INTEGER NOT NULL CHECK (day BETWEEN 1 AND 31),
    month     INTEGER NOT NULL CHECK (month BETWEEN 0 AND 12),
    warn_days INTEGER NOT NULL CHECK (warn_days BETWEEN 0 AND 3650),
    active    INTEGER NOT NULL DEFAULT 0 CHECK (active IN (0, 1))
) STRICT, WITHOUT ROWID;

INSERT INTO permanent_alert (key, position, text, term, day, month, warn_days) VALUES
    ('d100', 1, 'Declarația 100 (obligații de plată la bugetul de stat)', 'quarterly', 25, 0, 5),
    ('d300', 2, 'Decontul de TVA (formular 300)', 'monthly', 25, 0, 5),
    ('d390', 3, 'Declarația recapitulativă (formular 390)', 'quarterly', 25, 0, 5),
    ('d394', 4, 'Declarația informativă 394', 'monthly', 25, 0, 5),
    ('budget', 5, 'Plata obligațiilor la bugetul de stat', 'monthly', 25, 0, 5),
    ('insurance', 6, 'Plata contribuțiilor sociale', 'monthly', 25, 0, 5),
    ('d112', 7, 'Declarația 112 (contribuții, impozit pe salarii)', 'monthly', 25, 0, 5),
    ('payroll', 8, 'Statul de salarii', 'monthly', 25, 0, 5),
    ('statements', 9, 'Situațiile financiare anuale', 'yearly', 30, 4, 10),
    ('semiannual', 10, 'Raportarea contabilă semestrială', 'yearly', 15, 8, 10),
    ('d094', 11, 'Declarația 094 (cifra de afaceri)', 'yearly', 25, 1, 10),
    ('d392', 12, 'Declarația informativă 392', 'yearly', 25, 1, 10),
    ('d398', 13, 'Declarația specială de TVA 398', 'quarterly', 25, 0, 5);

-- The sale whose cost an entry of the stock step takes out. A receipt and an invoice can
-- have the same number.
CREATE TABLE stock_entry_sale (
    entry    INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE
) STRICT;

-- "Ok" of "Numere si serii": one mark for each kind of document, for the numbering decision.
CREATE TABLE number_kind (
    kind   TEXT PRIMARY KEY,
    marked INTEGER NOT NULL CHECK (marked IN (0, 1))
) STRICT, WITHOUT ROWID;
