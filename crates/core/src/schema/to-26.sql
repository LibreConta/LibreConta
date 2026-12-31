-- SAGA C keeps entries with one account on both sides, typed by hand or taken over. To leave a
-- CHECK out changes nothing in the rows, so only the definition of the table is written again.
PRAGMA writable_schema = ON;
UPDATE sqlite_schema SET sql = replace(sql,
    '    -- Only the stock step books one account on both sides, for a transfer of articles.
    -- Every entry typed by hand is refused before it gets here.
    CHECK (debit <> credit OR explanation GLOB ''Transfer articole (*)''),
', '')
WHERE type = 'table' AND name = 'entry';
PRAGMA writable_schema = RESET;

-- Taxes: the orders of payment and the cash slips that were made for the budget. The books do
-- not follow them; the payment itself is booked from the bank or the cash register.
CREATE TABLE tax_order (
    id               INTEGER PRIMARY KEY,
    -- OP is paid by the bank, FV in cash at the treasury.
    kind             TEXT NOT NULL CHECK (kind IN ('OP', 'FV')),
    number           TEXT NOT NULL,
    date             TEXT NOT NULL,
    -- The declaration that it pays, its month and its obligations.
    source           TEXT NOT NULL,
    month            TEXT NOT NULL,
    codes            TEXT NOT NULL,
    payer_iban       TEXT NOT NULL,
    payer_bank       TEXT NOT NULL,
    beneficiary      TEXT NOT NULL,
    beneficiary_code TEXT NOT NULL,
    beneficiary_iban TEXT NOT NULL,
    beneficiary_bank TEXT NOT NULL,
    amount           INTEGER NOT NULL CHECK (amount > 0),
    details          TEXT NOT NULL,
    evidence         TEXT NOT NULL
) STRICT;
CREATE INDEX tax_order_date ON tax_order (date);

-- The income tax withheld at a purchase from a person, by the tax type that the supplier had
-- then. Declarations 100 and 205 read it. `fund` is the contribution to the environment fund.
CREATE TABLE withheld_tax (
    document INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE,
    kind     TEXT NOT NULL,
    gross    INTEGER NOT NULL,
    base     INTEGER NOT NULL,
    tax      INTEGER NOT NULL,
    fund     INTEGER NOT NULL
) STRICT;

-- Financial statements. Form 40 has a formula for each of its columns, so the column belongs
-- to the key of a formula.
CREATE TABLE statement_formula_by_column (
    entity  TEXT NOT NULL,
    form    TEXT NOT NULL,
    code    TEXT NOT NULL,
    col     INTEGER NOT NULL DEFAULT 0,
    formula TEXT NOT NULL,
    PRIMARY KEY (entity, form, code, col)
) STRICT, WITHOUT ROWID;
INSERT INTO statement_formula_by_column (entity, form, code, formula)
    SELECT entity, form, code, formula FROM statement_formula;
DROP TABLE statement_formula;
ALTER TABLE statement_formula_by_column RENAME TO statement_formula;

-- The texts of the explanatory notes that the accountant wrote. A note without a row here
-- has the text that the program makes from the books.
CREATE TABLE statement_note (
    end_date TEXT NOT NULL,
    note     INTEGER NOT NULL CHECK (note BETWEEN 1 AND 10),
    body     TEXT NOT NULL,
    PRIMARY KEY (end_date, note)
) STRICT, WITHOUT ROWID;

-- Lots and discharges: an issue takes from more than one lot or receipt. A line that takes all
-- its pieces from one of them keeps its row in line_lot and line_pick, as before.
CREATE TABLE line_part (
    line     INTEGER NOT NULL REFERENCES document_line (id) ON DELETE CASCADE,
    place    INTEGER NOT NULL,
    lot      INTEGER REFERENCES lot (id),
    receipt  TEXT NOT NULL,
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (line, place)
) STRICT, WITHOUT ROWID;

CREATE INDEX line_part_lot ON line_part (lot);

CREATE TABLE stock_line_part (
    line     INTEGER NOT NULL REFERENCES stock_line (id) ON DELETE CASCADE,
    place    INTEGER NOT NULL,
    lot      INTEGER REFERENCES lot (id),
    receipt  TEXT NOT NULL,
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (line, place)
) STRICT, WITHOUT ROWID;

CREATE INDEX stock_line_part_lot ON stock_line_part (lot);

-- The same for what a disassembly takes apart. One receipt needs a row here too.
CREATE TABLE stock_doc_part (
    line     INTEGER NOT NULL REFERENCES stock_doc (id) ON DELETE CASCADE,
    place    INTEGER NOT NULL,
    lot      INTEGER REFERENCES lot (id),
    receipt  TEXT NOT NULL,
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (line, place)
) STRICT, WITHOUT ROWID;

CREATE INDEX stock_doc_part_lot ON stock_doc_part (lot);

-- Days before the expiry from which the lot is an alert (0: none), the text that the invoice
-- shows, and the day on which the lot was made.
ALTER TABLE lot ADD COLUMN alert_days INTEGER NOT NULL DEFAULT 0 CHECK (alert_days >= 0);
ALTER TABLE lot ADD COLUMN notes TEXT NOT NULL DEFAULT '';
ALTER TABLE lot ADD COLUMN made TEXT;

-- The number of an article on scales and cash registers; 0 for none.
ALTER TABLE item ADD COLUMN plu INTEGER NOT NULL DEFAULT 0 CHECK (plu >= 0);

-- Salaries: working conditions, timesheets, the definitions of pay and the register of the
-- persons outside the payroll.

-- `CAS individuală`: in hard or special conditions the employer owes CAS too.
ALTER TABLE employee ADD COLUMN conditions TEXT NOT NULL DEFAULT 'normal'
    CHECK (conditions IN ('normal', 'hard', 'special'));

-- The base of the employer's CAS of a line, with the conditions that it was computed in. A
-- line in normal conditions has no row.
CREATE TABLE payroll_conditions (
    payroll    INTEGER NOT NULL,
    employee   INTEGER NOT NULL,
    conditions TEXT NOT NULL CHECK (conditions IN ('hard', 'special')),
    base       INTEGER NOT NULL,
    PRIMARY KEY (payroll, employee),
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- `Foaie colectivă de prezență`: the sheet of a payroll as it was made and typed over. It
-- changes nothing in the pay.
CREATE TABLE timesheet_row (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    payroll    INTEGER NOT NULL REFERENCES payroll (id) ON DELETE CASCADE,
    employee   INTEGER REFERENCES employee (id) ON DELETE SET NULL,
    code       TEXT NOT NULL,
    name       TEXT NOT NULL,
    first_name TEXT NOT NULL,
    job        TEXT NOT NULL,
    work_point TEXT NOT NULL,
    start_hour TEXT NOT NULL,
    end_hour   TEXT NOT NULL,
    -- The hours of a day, which a leave code stands for.
    norm       INTEGER NOT NULL CHECK (norm BETWEEN 0 AND 24),
    -- One mark for each day of the month, separated by `|`.
    days       TEXT NOT NULL,
    overtime   INTEGER NOT NULL CHECK (overtime BETWEEN 0 AND 744),
    night      INTEGER NOT NULL CHECK (night BETWEEN 0 AND 744),
    typed      INTEGER NOT NULL CHECK (typed IN (0, 1)),
    UNIQUE (payroll, employee)
) STRICT;

-- `Ore suplimentare sau de noapte`: whether an own type is night work, and whether it is still
-- offered on a payroll line.
ALTER TABLE hour_kind ADD COLUMN at_night INTEGER NOT NULL DEFAULT 0 CHECK (at_night IN (0, 1));
ALTER TABLE hour_kind ADD COLUMN blocked INTEGER NOT NULL DEFAULT 0 CHECK (blocked IN (0, 1));
UPDATE hour_kind SET at_night = 1 WHERE name LIKE '%noapte%';
-- `Prime, depășiri de plan, alte drepturi`: the percentage that a payroll line proposes.
ALTER TABLE award_kind ADD COLUMN percent INTEGER NOT NULL DEFAULT 0 CHECK (percent >= 0);
ALTER TABLE award_kind ADD COLUMN blocked INTEGER NOT NULL DEFAULT 0 CHECK (blocked IN (0, 1));
-- `Tip spor`: the type of the REGES nomenclature; empty for one of the employer.
ALTER TABLE bonus ADD COLUMN kind TEXT NOT NULL DEFAULT '';
-- The bonus that a part of a line comes from, and what its percentage was taken of. Lines that
-- were computed before have neither.
ALTER TABLE payroll_part ADD COLUMN bonus INTEGER REFERENCES bonus (id);
ALTER TABLE payroll_part ADD COLUMN base INTEGER;

-- `Tichete / Avantaje`: the benefits that art. 76 (4) a) and (4^1) Cod fiscal leave untaxed. A
-- wider CHECK changes nothing in the rows, so only the definition is written again.
PRAGMA writable_schema = ON;
UPDATE sqlite_schema SET sql = replace(sql, '''lodging'', ''other''',
    '''lodging'', ''others'', ''education'', ''present'', ''aid'', ''transport'', ''other''')
WHERE type = 'table' AND name = 'payroll_ticket';
PRAGMA writable_schema = RESET;
-- The holiday that a present was given for; empty for none that the law names.
ALTER TABLE payroll_ticket ADD COLUMN occasion TEXT NOT NULL DEFAULT ''
    CHECK (occasion IN ('', 'easter', 'christmas', 'faith', 'march8', 'june1'));
-- The part of the presents of a line within the limit of their holidays.
ALTER TABLE payroll_declared ADD COLUMN presents_free INTEGER NOT NULL DEFAULT 0;

-- The register of day labourers: `Brut/oră` and `Locul desfășurării activității`.
ALTER TABLE income_record ADD COLUMN hourly INTEGER CHECK (hourly > 0);
ALTER TABLE income_record ADD COLUMN place TEXT NOT NULL DEFAULT '';

-- Work norms.
-- A record of work keeps the name, the unit, the time and the price of its norm on the day it
-- was typed, as SAGA C does. Prices of norms and quantities of records get four decimals.
ALTER TABLE work_record ADD COLUMN norm_name TEXT NOT NULL DEFAULT '';
ALTER TABLE work_record ADD COLUMN unit TEXT NOT NULL DEFAULT '';
ALTER TABLE work_record ADD COLUMN minutes INTEGER NOT NULL DEFAULT 0 CHECK (minutes >= 0);
ALTER TABLE work_record ADD COLUMN price INTEGER NOT NULL DEFAULT 0 CHECK (price >= 0);
UPDATE work_norm SET price = price * 100;
UPDATE work_record SET quantity = quantity * 10,
    (norm_name, unit, minutes, price) =
        (SELECT name, unit, minutes, price FROM work_norm n WHERE n.id = work_record.norm);

-- Vehicle papers.
-- A paper of a vehicle has the date of its document, and "Service" is a kind of its own.
ALTER TABLE vehicle_paper ADD COLUMN document_date TEXT;
PRAGMA writable_schema = ON;
UPDATE sqlite_schema SET sql = replace(sql, '''tachograph'', ''tax''', '''tachograph'', ''tax'', ''repair''')
WHERE type = 'table' AND name = 'vehicle_paper';
PRAGMA writable_schema = RESET;

-- Stock.
-- What a validated sale took: the receipt, the lot and the pieces of each part, with their value.
-- A receipt of an earlier day that is typed later, or another method of discharge, leaves such
-- a sale with its cost, as in SAGA C. Devalidation removes the rows.
CREATE TABLE sale_take (
    line     INTEGER NOT NULL REFERENCES document_line (id) ON DELETE CASCADE,
    place    INTEGER NOT NULL,
    -- Empty where the average cost had mixed the receipts.
    receipt  TEXT NOT NULL,
    lot      INTEGER,
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    cost     INTEGER NOT NULL,
    markup   INTEGER NOT NULL,
    vat      INTEGER NOT NULL,
    PRIMARY KEY (line, place)
) STRICT, WITHOUT ROWID;

-- Fixed assets.
-- The depreciation of a month is what is left over the months that are left, as SAGA C rounds
-- it, so the month in which a remaining value was typed is no longer needed.
ALTER TABLE asset DROP COLUMN typed_after;

-- Items.
-- The weight of one unit with its packaging; `weight` stays the net weight.
ALTER TABLE item ADD COLUMN gross_weight INTEGER NOT NULL DEFAULT 0 CHECK (gross_weight >= 0);

-- SAF-T: `Preluat` of a payment. One that is not taken stays out of the file.
ALTER TABLE saft_payment ADD COLUMN taken INTEGER NOT NULL DEFAULT 1 CHECK (taken IN (0, 1));

-- Medical leave: the initial certificate of an episode that another employer paid. `start` is
-- its first day; a taken company may not have it.
CREATE TABLE sick_initial (
    sick   INTEGER PRIMARY KEY REFERENCES sick_leave (id) ON DELETE CASCADE,
    series TEXT NOT NULL,
    number TEXT NOT NULL,
    start  TEXT
) STRICT;

-- The files attached to a certificate or to another leave go with it.
CREATE TRIGGER attachment_sick AFTER DELETE ON sick_leave BEGIN
    DELETE FROM attachment WHERE what = 'sick' AND record = OLD.id;
END;
CREATE TRIGGER attachment_leave AFTER DELETE ON leave BEGIN
    DELETE FROM attachment WHERE what = 'leave' AND record = OLD.id;
END;

-- `CI`: who issued the identity card, and when.
ALTER TABLE employee ADD COLUMN id_card_by TEXT NOT NULL DEFAULT '';
ALTER TABLE employee ADD COLUMN id_card_date TEXT;

-- `Operare rapidă`: a receipt that waits has its number, how it was paid (the rest is cash),
-- the tick `Ok`, and the last command file that was made for the cash register.
ALTER TABLE pos_receipt ADD COLUMN number INTEGER NOT NULL DEFAULT 0;
ALTER TABLE pos_receipt ADD COLUMN tickets INTEGER NOT NULL DEFAULT 0 CHECK (tickets >= 0);
ALTER TABLE pos_receipt ADD COLUMN card INTEGER NOT NULL DEFAULT 0 CHECK (card >= 0);
ALTER TABLE pos_receipt ADD COLUMN ok INTEGER NOT NULL DEFAULT 1 CHECK (ok IN (0, 1));
ALTER TABLE pos_receipt ADD COLUMN command TEXT NOT NULL DEFAULT '';
UPDATE pos_receipt SET number = id;

-- `Calcul diferențe de curs`: the table of a month as it was validated.
CREATE TABLE revaluation_row (
    month       TEXT NOT NULL,
    account     TEXT NOT NULL REFERENCES account (symbol),
    currency    TEXT NOT NULL,
    name        TEXT NOT NULL,
    rate        INTEGER NOT NULL CHECK (rate > 0),
    balance_fx  INTEGER NOT NULL,
    balance_lei INTEGER NOT NULL,
    recomputed  INTEGER NOT NULL,
    difference  INTEGER NOT NULL,
    -- Its difference was booked.
    taken       INTEGER NOT NULL CHECK (taken IN (0, 1)),
    PRIMARY KEY (month, account, currency)
) STRICT, WITHOUT ROWID;

-- Production orders, serial numbers and inventory numbers.

-- `Comenzi de producție`: what is to be made in variable production. The hand-overs are
-- production notes. A closed order takes no more of them.
CREATE TABLE production_order (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    number   TEXT NOT NULL,
    date     TEXT NOT NULL,
    item     INTEGER NOT NULL REFERENCES item (id),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    -- The price that the hand-overs start with; 0 for the one of their consumption.
    price    INTEGER NOT NULL CHECK (price >= 0),
    notes    TEXT NOT NULL,
    closed   TEXT
) STRICT;

CREATE TABLE production_handover (
    doc              INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE,
    production_order INTEGER NOT NULL REFERENCES production_order (id)
) STRICT;

CREATE INDEX production_handover_order ON production_handover (production_order);

-- `Serii`: the explanation that stands beside a serial number.
ALTER TABLE line_serial ADD COLUMN explanation TEXT NOT NULL DEFAULT '';
ALTER TABLE stock_serial ADD COLUMN explanation TEXT NOT NULL DEFAULT '';
ALTER TABLE stock_doc_serial ADD COLUMN explanation TEXT NOT NULL DEFAULT '';

-- `Nr. inv.` is any text of at most 16 characters.
CREATE TABLE asset_by_text (
    id                   INTEGER PRIMARY KEY AUTOINCREMENT,
    number               TEXT NOT NULL UNIQUE CHECK (length(number) BETWEEN 1 AND 16),
    name                 TEXT NOT NULL,
    document             TEXT NOT NULL,
    warehouse            INTEGER REFERENCES warehouse (id),
    class                TEXT NOT NULL REFERENCES asset_class (code),
    date                 TEXT NOT NULL,
    value                INTEGER NOT NULL CHECK (value > 0),
    months               INTEGER NOT NULL CHECK (months BETWEEN 1 AND 1200),
    method               TEXT NOT NULL CHECK (method IN ('linear', 'accelerated')),
    -- What was depreciated outside the program.
    opening              INTEGER NOT NULL CHECK (opening >= 0),
    opening_months       INTEGER NOT NULL CHECK (opening_months >= 0),
    account              TEXT NOT NULL REFERENCES account (symbol),
    depreciation_account TEXT NOT NULL REFERENCES account (symbol),
    expense_account      TEXT NOT NULL REFERENCES account (symbol)
) STRICT;
INSERT INTO asset_by_text
    SELECT id, CAST(number AS TEXT), name, document, warehouse, class, date, value, months,
        method, opening, opening_months, account, depreciation_account, expense_account
    FROM asset;
DROP TABLE asset;
ALTER TABLE asset_by_text RENAME TO asset;
-- The trigger went with the old table.
CREATE TRIGGER attachment_asset AFTER DELETE ON asset BEGIN
    DELETE FROM attachment WHERE what = 'asset' AND record = OLD.id;
END;

-- Operations of fixed assets.
-- As SAGA C, an operation counts only once it is validated. What was recorded before counts.
ALTER TABLE asset_event ADD COLUMN validated INTEGER NOT NULL DEFAULT 1 CHECK (validated IN (0, 1));

-- Registers: the project chosen for a line. Documents keep theirs on their lines.
CREATE TABLE entry_project (
    entry   INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    project INTEGER NOT NULL REFERENCES grp (id)
) STRICT;

-- Contracts: a line of the invoice content can name its type, warehouse, article and account.
ALTER TABLE contract_line ADD COLUMN item_type TEXT;
ALTER TABLE contract_line ADD COLUMN warehouse INTEGER REFERENCES warehouse (id);
ALTER TABLE contract_line ADD COLUMN item INTEGER REFERENCES item (id);
ALTER TABLE contract_line ADD COLUMN account TEXT REFERENCES account (symbol);

-- Stock.
-- The line that brought the pieces to the warehouse of the sale: the purchase itself, or the
-- transfer. Pieces of one receipt can come by several transfers, some of them later than what
-- went out before the sale. Empty where the average cost had mixed the receipts.
ALTER TABLE sale_take ADD COLUMN arrival TEXT NOT NULL DEFAULT '';

-- The value that no pieces had, left by returns at another price and the like: the sale that took
-- the last pieces took it too, and keeps it when there are more pieces later.
CREATE TABLE sale_leftover (
    line   INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    cost   INTEGER NOT NULL,
    markup INTEGER NOT NULL,
    vat    INTEGER NOT NULL
) STRICT;

-- What the validated sales after a month held of the stock when its costs were booked. What
-- goes out of that month leaves them these pieces for good, so that its costs do not follow the
-- sales that are validated or taken back later.
CREATE TABLE booked_hold (
    step      INTEGER NOT NULL REFERENCES closing_step (id) ON DELETE CASCADE,
    warehouse INTEGER NOT NULL REFERENCES warehouse (id),
    item      INTEGER NOT NULL REFERENCES item (id),
    receipt   TEXT NOT NULL,
    arrival   TEXT NOT NULL,
    lot       INTEGER,
    quantity  INTEGER NOT NULL CHECK (quantity > 0)
) STRICT;

CREATE INDEX booked_hold_step ON booked_hold (step);
