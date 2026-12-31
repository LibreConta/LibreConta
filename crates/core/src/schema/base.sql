CREATE TABLE setting (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

-- The stock method and the first day on which it counts.
CREATE TABLE stock_method (
    since  TEXT PRIMARY KEY,
    method TEXT NOT NULL
        CHECK (method IN ('fifo', 'lifo', 'average', 'manual', 'intermittent'))
) STRICT;

CREATE TABLE account (
    symbol          TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    function        TEXT NOT NULL CHECK (function IN ('A', 'P', 'B')),
    blocked         INTEGER NOT NULL DEFAULT 0 CHECK (blocked IN (0, 1)),
    closing_account TEXT REFERENCES account (symbol)
) STRICT;

CREATE TABLE opening (
    account        TEXT PRIMARY KEY REFERENCES account (symbol),
    debit_initial  INTEGER NOT NULL,
    credit_initial INTEGER NOT NULL,
    debit_prior    INTEGER NOT NULL,
    credit_prior   INTEGER NOT NULL
) STRICT;

-- Only the accounts whose counted value differs from the books, or that have a remark.
CREATE TABLE inventory_count (
    year    INTEGER NOT NULL,
    account TEXT NOT NULL REFERENCES account (symbol),
    counted INTEGER NOT NULL,
    reason  TEXT NOT NULL,
    PRIMARY KEY (year, account)
) STRICT;

CREATE TABLE entry (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    compound    INTEGER,
    header_side TEXT CHECK (header_side IN ('D', 'C')),
    header_explanation TEXT,
    date        TEXT NOT NULL,
    document    TEXT NOT NULL,
    debit       TEXT NOT NULL REFERENCES account (symbol),
    credit      TEXT NOT NULL REFERENCES account (symbol),
    amount      INTEGER NOT NULL,
    explanation TEXT NOT NULL,
    kind        TEXT NOT NULL,
    -- Only the stock step books one account on both sides, for a transfer of articles.
    -- Every entry typed by hand is refused before it gets here.
    CHECK (debit <> credit OR explanation GLOB 'Transfer articole (*)'),
    CHECK ((compound IS NULL) = (header_side IS NULL)),
    CHECK ((compound IS NULL) = (header_explanation IS NULL))
) STRICT;

CREATE INDEX entry_date ON entry (date);
CREATE INDEX entry_debit ON entry (debit, date);
CREATE INDEX entry_credit ON entry (credit, date);
CREATE INDEX entry_compound ON entry (compound) WHERE compound IS NOT NULL;

CREATE TABLE closing_step (
    id    INTEGER PRIMARY KEY AUTOINCREMENT,
    month TEXT NOT NULL,
    step  TEXT NOT NULL
        CHECK (step IN ('stock', 'discharge', 'vat', 'depreciation', 'tax', 'result', 'month')),
    UNIQUE (month, step)
) STRICT;

CREATE TABLE closing_entry (
    step  INTEGER NOT NULL REFERENCES closing_step (id) ON DELETE CASCADE,
    entry INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (step, entry)
) STRICT, WITHOUT ROWID;

CREATE TABLE operation_log (
    id     INTEGER PRIMARY KEY AUTOINCREMENT,
    at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    user   TEXT NOT NULL,
    action TEXT NOT NULL,
    detail TEXT NOT NULL
) STRICT;

CREATE TABLE grp (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    category TEXT NOT NULL
        CHECK (category IN ('activities', 'projects', 'suppliers', 'customers', 'items')),
    code     TEXT NOT NULL,
    name     TEXT NOT NULL,
    caen     TEXT NOT NULL,
    UNIQUE (category, code)
) STRICT;

CREATE TABLE agent (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    code      TEXT NOT NULL UNIQUE,
    name      TEXT NOT NULL,
    phone     TEXT NOT NULL,
    id_series TEXT NOT NULL,
    id_number TEXT NOT NULL,
    id_issuer TEXT NOT NULL,
    vehicle   TEXT NOT NULL
) STRICT;

CREATE TABLE partner (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    kind           TEXT NOT NULL CHECK (kind IN ('S', 'C')),
    code           TEXT NOT NULL,
    name           TEXT NOT NULL,
    tax_code       TEXT NOT NULL,
    account        TEXT NOT NULL REFERENCES account (symbol),
    country        TEXT NOT NULL CHECK (length(country) = 2),
    county         TEXT NOT NULL,
    city           TEXT NOT NULL,
    address        TEXT NOT NULL,
    iban           TEXT NOT NULL,
    bank           TEXT NOT NULL,
    phone          TEXT NOT NULL,
    email          TEXT NOT NULL,
    trade_register TEXT NOT NULL,
    agent          INTEGER REFERENCES agent (id),
    grp            INTEGER REFERENCES grp (id),
    delegate       TEXT NOT NULL,
    id_series      TEXT NOT NULL,
    id_number      TEXT NOT NULL,
    id_issuer      TEXT NOT NULL,
    vehicle        TEXT NOT NULL,
    discount       INTEGER NOT NULL CHECK (discount BETWEEN 0 AND 10000),
    due_days       INTEGER NOT NULL CHECK (due_days >= 0),
    status         TEXT NOT NULL CHECK (status IN ('active', 'blocked', 'warning', 'affiliate')),
    balance_limit  INTEGER NOT NULL CHECK (balance_limit >= 0),
    tax_kind       TEXT NOT NULL,
    notes          TEXT NOT NULL,
    UNIQUE (kind, code)
) STRICT;

CREATE TABLE warehouse (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    code          TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    kind          TEXT NOT NULL CHECK (kind IN ('value', 'quantity')),
    keeper        TEXT NOT NULL,
    at_sale_price INTEGER NOT NULL CHECK (at_sale_price IN (0, 1)),
    analytic_371  TEXT REFERENCES account (symbol),
    analytic_378  TEXT REFERENCES account (symbol),
    analytic_4428 TEXT REFERENCES account (symbol),
    analytic_607  TEXT REFERENCES account (symbol),
    analytic_707  TEXT REFERENCES account (symbol),
    vat           INTEGER CHECK (vat BETWEEN 0 AND 10000),
    activity      INTEGER REFERENCES grp (id)
) STRICT;

CREATE TABLE item_type (
    code               TEXT PRIMARY KEY,
    name               TEXT NOT NULL,
    account            TEXT NOT NULL REFERENCES account (symbol),
    difference_account TEXT REFERENCES account (symbol),
    vat_account        TEXT REFERENCES account (symbol),
    expense_account    TEXT REFERENCES account (symbol),
    income_account     TEXT REFERENCES account (symbol),
    purchasable        INTEGER NOT NULL CHECK (purchasable IN (0, 1)),
    consumable         INTEGER NOT NULL CHECK (consumable IN (0, 1)),
    sellable           INTEGER NOT NULL CHECK (sellable IN (0, 1)),
    produced           INTEGER NOT NULL CHECK (produced IN (0, 1)),
    unstocked          INTEGER NOT NULL CHECK (unstocked IN (0, 1))
) STRICT;

CREATE TABLE item (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    code           TEXT NOT NULL UNIQUE,
    name           TEXT NOT NULL,
    unit           TEXT NOT NULL,
    vat            INTEGER NOT NULL CHECK (vat BETWEEN 0 AND 10000),
    item_type      TEXT NOT NULL REFERENCES item_type (code),
    price          INTEGER NOT NULL CHECK (price >= 0),
    price_with_vat INTEGER NOT NULL CHECK (price_with_vat >= 0),
    in_currency    INTEGER NOT NULL CHECK (in_currency IN (0, 1)),
    barcode        TEXT NOT NULL,
    grp            INTEGER REFERENCES grp (id),
    activity       INTEGER REFERENCES grp (id),
    min_stock      INTEGER NOT NULL CHECK (min_stock >= 0),
    weight         INTEGER NOT NULL CHECK (weight >= 0),
    blocked        INTEGER NOT NULL CHECK (blocked IN (0, 1)),
    notes          TEXT NOT NULL,
    nc_code        TEXT NOT NULL,
    cpv_code       TEXT NOT NULL
) STRICT;

CREATE TABLE document (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    direction     TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    type          TEXT NOT NULL,
    internal      INTEGER,
    number        TEXT NOT NULL,
    partner       INTEGER NOT NULL REFERENCES partner (id),
    cash_vat      INTEGER NOT NULL CHECK (cash_vat IN (0, 1)),
    date          TEXT NOT NULL,
    due           TEXT NOT NULL,
    spv_id        TEXT NOT NULL,
    document_date TEXT,
    notes         TEXT NOT NULL,
    agent         INTEGER REFERENCES agent (id),
    -- Both are set by validation and empty before it. `owed` is what can be paid.
    account       TEXT REFERENCES account (symbol),
    owed          INTEGER,
    CHECK ((account IS NULL) = (owed IS NULL))
) STRICT;

CREATE INDEX document_date ON document (direction, date);

CREATE TABLE document_line (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    document      INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    item_type     TEXT REFERENCES item_type (code),
    warehouse     INTEGER REFERENCES warehouse (id),
    item          INTEGER REFERENCES item (id),
    name          TEXT NOT NULL,
    unit          TEXT NOT NULL,
    rate          INTEGER NOT NULL CHECK (rate BETWEEN 0 AND 10000),
    quantity      INTEGER NOT NULL CHECK (quantity <> 0),
    price         INTEGER NOT NULL,
    value         INTEGER NOT NULL,
    vat           INTEGER NOT NULL,
    total         INTEGER NOT NULL,
    deductibility TEXT NOT NULL CHECK (deductibility IN ('', 'I', 'N50')),
    account       TEXT NOT NULL REFERENCES account (symbol),
    notes         TEXT NOT NULL,
    -- Sale price of one piece with VAT, as typed. Only for warehouses kept at sale price.
    sale_price    INTEGER,
    -- Set by validation: the sale value of a purchase line and the VAT inside it.
    retail        INTEGER,
    retail_vat    INTEGER,
    CHECK (total = value + vat),
    CHECK ((retail IS NULL) = (retail_vat IS NULL))
) STRICT;

CREATE INDEX document_line_document ON document_line (document);

CREATE TABLE document_entry (
    document INTEGER NOT NULL REFERENCES document (id),
    entry    INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (document, entry)
) STRICT, WITHOUT ROWID;

-- What settles a document: a cash, bank or settlement entry, or a storno document.
CREATE TABLE payment (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    document  INTEGER NOT NULL REFERENCES document (id),
    other     INTEGER REFERENCES document (id),
    date      TEXT NOT NULL,
    amount    INTEGER NOT NULL CHECK (amount <> 0),
    account   TEXT REFERENCES account (symbol),
    entry     INTEGER REFERENCES entry (id),
    vat_entry INTEGER REFERENCES entry (id),
    CHECK ((entry IS NULL) = (other IS NOT NULL)),
    CHECK ((entry IS NULL) = (account IS NULL))
) STRICT;

CREATE INDEX payment_document ON payment (document);
CREATE INDEX payment_entry ON payment (entry);
CREATE INDEX payment_vat_entry ON payment (vat_entry);

-- The part of a cash-VAT document that one payment settles.
CREATE TABLE payment_vat (
    payment       INTEGER NOT NULL REFERENCES payment (id) ON DELETE CASCADE,
    rate          INTEGER NOT NULL,
    deductibility TEXT NOT NULL,
    total         INTEGER NOT NULL,
    vat           INTEGER NOT NULL,
    nondeductible INTEGER NOT NULL,
    PRIMARY KEY (payment, rate, deductibility)
) STRICT, WITHOUT ROWID;

-- The stock operations other than purchases and sales.
CREATE TABLE stock_doc (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    kind      TEXT NOT NULL CHECK (kind IN ('opening', 'transfer', 'consumption', 'production',
                  'count', 'use', 'scrap', 'disassembly', 'special', 'adjustment', 'price')),
    number    TEXT NOT NULL,
    date      TEXT NOT NULL,
    warehouse INTEGER REFERENCES warehouse (id),
    -- The receiving warehouse of a transfer.
    target    INTEGER REFERENCES warehouse (id),
    -- The product of a production, or the item that is taken apart.
    item      INTEGER REFERENCES item (id),
    -- Negative on the note that gives back what a sale consumed.
    quantity  INTEGER NOT NULL CHECK (quantity >= 0 OR kind = 'production'),
    price     INTEGER NOT NULL CHECK (price >= 0),
    notes     TEXT NOT NULL,
    -- The sale price with VAT and the rate of the product, set by validation.
    sale_price INTEGER,
    sale_rate  INTEGER,
    validated INTEGER NOT NULL DEFAULT 0 CHECK (validated IN (0, 1))
) STRICT;

CREATE TABLE stock_line (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    doc        INTEGER NOT NULL REFERENCES stock_doc (id) ON DELETE CASCADE,
    -- Empty for the warehouse of the document.
    warehouse  INTEGER REFERENCES warehouse (id),
    item       INTEGER NOT NULL REFERENCES item (id),
    -- The item that receives a transfer. Empty for the same one.
    target     INTEGER REFERENCES item (id),
    -- Counted pieces in a stocktaking. Negative for a special discharge.
    quantity   INTEGER NOT NULL,
    price      INTEGER NOT NULL CHECK (price >= 0),
    -- The value of a receipt, or the amount an adjustment takes out of the stock.
    value      INTEGER NOT NULL,
    account    TEXT REFERENCES account (symbol),
    notes      TEXT NOT NULL,
    -- Set by validation. For a price change, `previous_price` is the earlier price of the item.
    retail     INTEGER,
    retail_vat INTEGER,
    -- The sale price with VAT and the rate, for goods that come in at a cost.
    sale_price INTEGER,
    sale_rate  INTEGER,
    previous_price INTEGER
) STRICT;

CREATE INDEX stock_line_doc ON stock_line (doc);

-- What one piece of a product consumes.
CREATE TABLE recipe (
    item      INTEGER NOT NULL REFERENCES item (id) ON DELETE CASCADE,
    component INTEGER NOT NULL REFERENCES item (id),
    quantity  INTEGER NOT NULL CHECK (quantity > 0),
    PRIMARY KEY (item, component),
    CHECK (item <> component)
) STRICT, WITHOUT ROWID;

CREATE TABLE minimum_wage (
    month  TEXT PRIMARY KEY,
    amount INTEGER NOT NULL CHECK (amount > 0),
    source TEXT NOT NULL
) STRICT;

-- Changes to the legal holidays. A day with `free` = 0 is worked.
CREATE TABLE holiday (
    date TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    free INTEGER NOT NULL CHECK (free IN (0, 1))
) STRICT;

CREATE TABLE bonus (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    name    TEXT NOT NULL UNIQUE,
    percent INTEGER NOT NULL CHECK (percent >= 0)
) STRICT;

CREATE TABLE employee (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    code            TEXT NOT NULL UNIQUE,
    name            TEXT NOT NULL,
    first_name      TEXT NOT NULL,
    work_point      TEXT NOT NULL,
    cor_code        TEXT NOT NULL,
    job             TEXT NOT NULL,
    hired           TEXT NOT NULL,
    contract        TEXT NOT NULL
        CHECK (contract IN ('permanent', 'collaborator', 'administrator', 'assimilated',
                            'day_labourer', 'copyright', 'lease', 'sports', 'association')),
    main_job        INTEGER NOT NULL CHECK (main_job IN (0, 1)),
    daily_hours     INTEGER NOT NULL CHECK (daily_hours BETWEEN 0 AND 8),
    monthly_hours   INTEGER NOT NULL CHECK (monthly_hours BETWEEN 0 AND 744),
    cas_due         INTEGER NOT NULL CHECK (cas_due IN (0, 1)),
    leave_days      INTEGER NOT NULL CHECK (leave_days BETWEEN 0 AND 366),
    salary_kind     TEXT NOT NULL CHECK (salary_kind IN ('monthly', 'hourly', 'plan')),
    advance         INTEGER NOT NULL CHECK (advance >= 0),
    salary          INTEGER NOT NULL CHECK (salary >= 0),
    hourly          INTEGER NOT NULL CHECK (hourly >= 0),
    cnp             TEXT NOT NULL,
    county          TEXT NOT NULL,
    city            TEXT NOT NULL,
    street          TEXT NOT NULL,
    street_number   TEXT NOT NULL,
    postal_code     TEXT NOT NULL,
    block           TEXT NOT NULL,
    staircase       TEXT NOT NULL,
    floor           TEXT NOT NULL,
    apartment       TEXT NOT NULL,
    sector          TEXT NOT NULL,
    phone           TEXT NOT NULL,
    country         TEXT NOT NULL,
    nationality     TEXT NOT NULL,
    contract_number TEXT NOT NULL UNIQUE,
    contract_date   TEXT,
    health_house    TEXT NOT NULL,
    taxed           INTEGER NOT NULL CHECK (taxed IN (0, 1)),
    pensioner       INTEGER NOT NULL CHECK (pensioner IN (0, 1)),
    no_cam          INTEGER NOT NULL CHECK (no_cam IN (0, 1)),
    no_health       INTEGER NOT NULL CHECK (no_health IN (0, 1)),
    base_is_salary  INTEGER NOT NULL CHECK (base_is_salary IN (0, 1)),
    payment_method  TEXT NOT NULL,
    id_card         TEXT NOT NULL,
    email           TEXT NOT NULL,
    start_hour      TEXT NOT NULL,
    end_hour        TEXT NOT NULL,
    account_542     INTEGER NOT NULL CHECK (account_542 IN (0, 1)),
    last_day        TEXT
) STRICT;

CREATE TABLE dependant (
    employee   INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    name       TEXT NOT NULL,
    first_name TEXT NOT NULL,
    cnp        TEXT NOT NULL,
    start      TEXT,
    stop       TEXT,
    pupil      INTEGER NOT NULL CHECK (pupil IN (0, 1)),
    PRIMARY KEY (employee, position)
) STRICT, WITHOUT ROWID;

CREATE TABLE employee_bonus (
    employee INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    bonus    INTEGER NOT NULL REFERENCES bonus (id),
    PRIMARY KEY (employee, bonus)
) STRICT, WITHOUT ROWID;

CREATE TABLE leave (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    employee INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    kind     TEXT NOT NULL
        CHECK (kind IN ('annual', 'unpaid', 'suspension', 'technical', 'child_care', 'parental',
                        'reduced_50', 'reduced_80', 'technical_oug30')),
    start    TEXT NOT NULL,
    stop     TEXT NOT NULL CHECK (stop >= start),
    note     TEXT NOT NULL
) STRICT;

CREATE TABLE retention (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    employee INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    name     TEXT NOT NULL,
    start    TEXT NOT NULL,
    stop     TEXT,
    percent  INTEGER NOT NULL CHECK (percent BETWEEN 0 AND 10000),
    applied  TEXT NOT NULL CHECK (applied IN ('salary', 'bonuses', 'worked', 'gross', 'net')),
    amount   INTEGER NOT NULL CHECK (amount >= 0),
    source   TEXT NOT NULL
        CHECK (source IN ('net', 'taxable', 'base_only', 'worked', 'gross', 'none')),
    account  TEXT REFERENCES account (symbol),
    total    INTEGER NOT NULL CHECK (total >= 0)
) STRICT;

CREATE TABLE payroll (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    number       INTEGER NOT NULL UNIQUE,
    month        TEXT NOT NULL UNIQUE,
    payment_date TEXT NOT NULL,
    hours        INTEGER NOT NULL,
    minimum_wage INTEGER NOT NULL,
    validated    INTEGER NOT NULL DEFAULT 0 CHECK (validated IN (0, 1))
) STRICT;

-- The figures are kept as computed, so a validated payroll does not change.
CREATE TABLE payroll_line (
    payroll         INTEGER NOT NULL REFERENCES payroll (id) ON DELETE CASCADE,
    employee        INTEGER NOT NULL REFERENCES employee (id),
    set_salary      INTEGER,
    set_advance     INTEGER,
    absence_hours   INTEGER NOT NULL,
    overtime_1      INTEGER NOT NULL,
    overtime_2      INTEGER NOT NULL,
    night_hours     INTEGER NOT NULL,
    vouchers        INTEGER NOT NULL,
    norm            INTEGER NOT NULL,
    salary          INTEGER NOT NULL,
    permanent       INTEGER NOT NULL,
    hours           INTEGER NOT NULL,
    salary_worked   INTEGER NOT NULL,
    extras          INTEGER NOT NULL,
    leave_hours     INTEGER NOT NULL,
    leave_pay       INTEGER NOT NULL,
    gross           INTEGER NOT NULL,
    cas             INTEGER NOT NULL,
    cass            INTEGER NOT NULL,
    net_income      INTEGER NOT NULL,
    deduction       INTEGER NOT NULL,
    base            INTEGER NOT NULL,
    tax             INTEGER NOT NULL,
    net             INTEGER NOT NULL,
    advance         INTEGER NOT NULL,
    retained_base   INTEGER NOT NULL,
    retained        INTEGER NOT NULL,
    rest            INTEGER NOT NULL,
    cam_base        INTEGER NOT NULL,
    cas_difference  INTEGER NOT NULL,
    cass_difference INTEGER NOT NULL,
    technical_pay   INTEGER NOT NULL,
    sick_hours      INTEGER NOT NULL,
    sick_employer   INTEGER NOT NULL,
    sick_fund       INTEGER NOT NULL,
    tax_free        INTEGER NOT NULL,
    -- The salary income and days that count for the base of later medical leaves.
    insured         INTEGER NOT NULL,
    insured_days    INTEGER NOT NULL,
    no_tax_free     INTEGER NOT NULL CHECK (no_tax_free IN (0, 1)),
    PRIMARY KEY (payroll, employee)
) STRICT, WITHOUT ROWID;

CREATE TABLE payroll_item (
    payroll  INTEGER NOT NULL,
    employee INTEGER NOT NULL,
    item     INTEGER NOT NULL CHECK (item BETWEEN 0 AND 6),
    amount   INTEGER NOT NULL,
    PRIMARY KEY (payroll, employee, item),
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE payroll_retention (
    payroll   INTEGER NOT NULL,
    employee  INTEGER NOT NULL,
    name      TEXT NOT NULL,
    account   TEXT NOT NULL REFERENCES account (symbol),
    from_pay  INTEGER NOT NULL,
    from_base INTEGER NOT NULL,
    -- What is taken off the gross pay: it is neither paid nor owed to anyone.
    from_gross INTEGER NOT NULL,
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT;

CREATE TABLE payroll_entry (
    payroll INTEGER NOT NULL REFERENCES payroll (id),
    entry   INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    -- The credit account of the entry is then to be paid.
    payable INTEGER NOT NULL CHECK (payable IN (0, 1)),
    PRIMARY KEY (payroll, entry)
) STRICT, WITHOUT ROWID;

CREATE TABLE payroll_payment (
    payroll INTEGER NOT NULL REFERENCES payroll (id),
    entry   INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (payroll, entry)
) STRICT, WITHOUT ROWID;

-- The classes of fixed assets. Titles of groups have no duration.
CREATE TABLE asset_class (
    code  TEXT PRIMARY KEY,
    name  TEXT NOT NULL,
    years INTEGER CHECK (years > 0)
) STRICT;

CREATE TABLE asset (
    id                   INTEGER PRIMARY KEY AUTOINCREMENT,
    number               INTEGER NOT NULL UNIQUE,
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
    -- Recorded months when the remaining value or life was last typed.
    typed_after          INTEGER NOT NULL CHECK (typed_after >= 0),
    account              TEXT NOT NULL REFERENCES account (symbol),
    depreciation_account TEXT NOT NULL REFERENCES account (symbol),
    expense_account      TEXT NOT NULL REFERENCES account (symbol)
) STRICT;

CREATE TABLE asset_event (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    asset    INTEGER NOT NULL REFERENCES asset (id) ON DELETE CASCADE,
    kind     TEXT NOT NULL CHECK (kind IN
                 ('modernization', 'suspension', 'reactivation', 'scrapping', 'sale',
                  'revaluation_gross', 'revaluation_net')),
    date     TEXT NOT NULL,
    document TEXT NOT NULL,
    amount   INTEGER NOT NULL CHECK (amount >= 0),
    months   INTEGER NOT NULL CHECK (months >= 0),
    note     TEXT NOT NULL
) STRICT;

-- The amount is the one of the entry. It goes when the entry goes.
CREATE TABLE asset_depreciation (
    asset INTEGER NOT NULL REFERENCES asset (id),
    month TEXT NOT NULL,
    entry INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (asset, month)
) STRICT, WITHOUT ROWID;

-- Medical certificates. `initial` links a continuation to the first one of the episode.
CREATE TABLE sick_leave (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    employee           INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    series             TEXT NOT NULL,
    number             TEXT NOT NULL,
    initial            INTEGER REFERENCES sick_leave (id),
    granted            TEXT NOT NULL,
    code               TEXT NOT NULL,
    diagnosis          TEXT NOT NULL,
    emergency_code     TEXT NOT NULL,
    contagious_code    TEXT NOT NULL,
    place              INTEGER NOT NULL CHECK (place BETWEEN 1 AND 5),
    start              TEXT NOT NULL,
    stop               TEXT NOT NULL CHECK (stop >= start),
    percent            INTEGER CHECK (percent BETWEEN 1 AND 100),
    base_days          INTEGER CHECK (base_days > 0),
    base_income        INTEGER CHECK (base_income >= 0),
    expert_note        TEXT NOT NULL,
    child_cnp          TEXT NOT NULL,
    doctor             TEXT NOT NULL,
    national_programme INTEGER NOT NULL CHECK (national_programme IN (0, 1))
) STRICT;

CREATE TABLE payroll_sick (
    payroll             INTEGER NOT NULL,
    employee            INTEGER NOT NULL,
    sick                INTEGER NOT NULL REFERENCES sick_leave (id),
    percent             INTEGER NOT NULL,
    days                INTEGER NOT NULL,
    days_employer       INTEGER NOT NULL,
    days_fund           INTEGER NOT NULL,
    employer            INTEGER NOT NULL,
    fund                INTEGER NOT NULL,
    difference_employer INTEGER NOT NULL,
    difference_fund     INTEGER NOT NULL,
    base_days           INTEGER NOT NULL,
    base_income         INTEGER NOT NULL,
    daily               INTEGER NOT NULL,
    PRIMARY KEY (payroll, employee, sick),
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- The entries that took a scrapped or sold asset out of the books.
CREATE TABLE asset_event_entry (
    event INTEGER NOT NULL REFERENCES asset_event (id) ON DELETE CASCADE,
    entry INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (event, entry)
) STRICT, WITHOUT ROWID;

-- The general data of the financial statements.
CREATE TABLE statement_info (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

-- Values typed over the computed ones, in whole lei.
CREATE TABLE statement_edit (
    end_date TEXT NOT NULL,
    entity   TEXT NOT NULL,
    form     TEXT NOT NULL,
    code     TEXT NOT NULL,
    col      INTEGER NOT NULL,
    value    INTEGER NOT NULL,
    PRIMARY KEY (end_date, entity, form, code, col)
) STRICT, WITHOUT ROWID;

CREATE TABLE statement_formula (
    entity  TEXT NOT NULL,
    form    TEXT NOT NULL,
    code    TEXT NOT NULL,
    formula TEXT NOT NULL,
    PRIMARY KEY (entity, form, code)
) STRICT, WITHOUT ROWID;

CREATE TABLE statement_version (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    end_date TEXT NOT NULL,
    entity   TEXT NOT NULL,
    source   TEXT NOT NULL,
    saved_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    note     TEXT NOT NULL
) STRICT;

CREATE TABLE statement_value (
    version INTEGER NOT NULL REFERENCES statement_version (id) ON DELETE CASCADE,
    form    TEXT NOT NULL,
    code    TEXT NOT NULL,
    col     INTEGER NOT NULL,
    value   INTEGER NOT NULL,
    typed   INTEGER NOT NULL CHECK (typed IN (0, 1)),
    PRIMARY KEY (version, form, code, col)
) STRICT, WITHOUT ROWID;

-- Tax codes that the accountant chose for the SAF-T file.
CREATE TABLE saft_entry_code (
    entry INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    code  TEXT NOT NULL
) STRICT;

CREATE TABLE saft_document_code (
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    rate     INTEGER NOT NULL,
    code     TEXT NOT NULL,
    PRIMARY KEY (document, rate)
) STRICT, WITHOUT ROWID;

-- The code that every entry on the account takes, for taxes withheld at source.
CREATE TABLE saft_account_code (
    account TEXT PRIMARY KEY REFERENCES account (symbol) ON DELETE CASCADE,
    code    TEXT NOT NULL
) STRICT;

-- What the accountant adds to a payment that carries a withheld tax.
CREATE TABLE saft_payment (
    entry   INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    code    TEXT NOT NULL,
    base    INTEGER NOT NULL,
    percent INTEGER NOT NULL CHECK (percent BETWEEN 0 AND 10000),
    note    TEXT NOT NULL
) STRICT;

CREATE TABLE shareholder (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    code             TEXT NOT NULL UNIQUE,
    name             TEXT NOT NULL,
    first_name       TEXT NOT NULL,
    legal_person     INTEGER NOT NULL CHECK (legal_person IN (0, 1)),
    tax_code         TEXT NOT NULL,
    administrator    INTEGER NOT NULL CHECK (administrator IN (0, 1)),
    -- Hundredths of a percent.
    share            INTEGER NOT NULL CHECK (share BETWEEN 0 AND 10000),
    shares           INTEGER NOT NULL CHECK (shares >= 0),
    dividend_account TEXT NOT NULL REFERENCES account (symbol),
    id_series        TEXT NOT NULL,
    id_issuer        TEXT NOT NULL,
    id_date          TEXT,
    county           TEXT NOT NULL,
    city             TEXT NOT NULL,
    sector           TEXT NOT NULL,
    street           TEXT NOT NULL,
    street_number    TEXT NOT NULL,
    block            TEXT NOT NULL,
    staircase        TEXT NOT NULL,
    floor            TEXT NOT NULL,
    apartment        TEXT NOT NULL,
    postal_code      TEXT NOT NULL,
    country          TEXT NOT NULL,
    citizenship      TEXT NOT NULL,
    phone            TEXT NOT NULL,
    email            TEXT NOT NULL,
    iban             TEXT NOT NULL,
    notes            TEXT NOT NULL
) STRICT;

CREATE TABLE dividend (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    number  TEXT NOT NULL,
    date    TEXT NOT NULL,
    year    INTEGER NOT NULL
) STRICT;

-- The amounts and the rate are kept as booked.
CREATE TABLE dividend_line (
    dividend    INTEGER NOT NULL REFERENCES dividend (id) ON DELETE CASCADE,
    shareholder INTEGER NOT NULL REFERENCES shareholder (id),
    gross       INTEGER NOT NULL CHECK (gross > 0),
    rate        INTEGER NOT NULL,
    tax         INTEGER NOT NULL,
    PRIMARY KEY (dividend, shareholder)
) STRICT, WITHOUT ROWID;

CREATE TABLE dividend_entry (
    dividend INTEGER NOT NULL REFERENCES dividend (id),
    entry    INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (dividend, entry)
) STRICT, WITHOUT ROWID;

CREATE TABLE vehicle (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    registration TEXT NOT NULL UNIQUE,
    model        TEXT NOT NULL,
    category     TEXT NOT NULL,
    fuel         TEXT NOT NULL,
    driver       TEXT NOT NULL,
    -- Litres per 100 km, in hundredths.
    consumption  INTEGER NOT NULL CHECK (consumption >= 0),
    notes        TEXT NOT NULL
) STRICT;

CREATE TABLE vehicle_paper (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    vehicle     INTEGER NOT NULL REFERENCES vehicle (id) ON DELETE CASCADE,
    kind        TEXT NOT NULL
        CHECK (kind IN ('insurance', 'casco', 'inspection', 'vignette', 'service', 'other',
            'other_insurance', 'licence', 'tachograph', 'tax')),
    number      TEXT NOT NULL,
    supplier    TEXT NOT NULL,
    valid_from  TEXT NOT NULL,
    valid_until TEXT NOT NULL,
    cost        INTEGER NOT NULL,
    notes       TEXT NOT NULL
) STRICT;

CREATE TABLE trip (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    vehicle        INTEGER NOT NULL REFERENCES vehicle (id) ON DELETE CASCADE,
    number         TEXT NOT NULL,
    date           TEXT NOT NULL,
    driver         TEXT NOT NULL,
    purpose        TEXT NOT NULL,
    odometer_start INTEGER NOT NULL CHECK (odometer_start >= 0),
    odometer_end   INTEGER NOT NULL CHECK (odometer_end >= 0),
    -- Fuel bought on the trip, in hundredths of a litre.
    fuel           INTEGER NOT NULL CHECK (fuel >= 0),
    -- "2026-03-01T08:00", or empty.
    departure      TEXT NOT NULL,
    arrival        TEXT NOT NULL,
    value          INTEGER NOT NULL CHECK (value >= 0),
    -- Litres per 100 km of this trip, in hundredths; empty for that of the vehicle.
    norm           INTEGER CHECK (norm >= 0)
) STRICT;

CREATE TABLE trip_leg (
    trip     INTEGER NOT NULL REFERENCES trip (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    origin   TEXT NOT NULL,
    target   TEXT NOT NULL,
    km       INTEGER NOT NULL CHECK (km >= 0),
    PRIMARY KEY (trip, position)
) STRICT, WITHOUT ROWID;

CREATE TABLE per_diem (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    employee    INTEGER NOT NULL REFERENCES employee (id),
    country     TEXT NOT NULL,
    currency    TEXT NOT NULL,
    departure   TEXT NOT NULL,
    arrival     TEXT NOT NULL,
    -- Lei for one unit of the currency, in ten-thousandths.
    rate        INTEGER NOT NULL CHECK (rate > 0),
    -- The granted amount for a day, in the currency.
    granted     INTEGER NOT NULL CHECK (granted >= 0),
    -- As computed when saved, so that a later change of a table does not move them.
    half_days   INTEGER NOT NULL,
    legal       INTEGER NOT NULL,
    exempt      INTEGER NOT NULL,
    total       INTEGER NOT NULL,
    taxable     INTEGER NOT NULL,
    account     TEXT NOT NULL REFERENCES account (symbol),
    paid_on     TEXT,
    purpose     TEXT NOT NULL,
    destination TEXT NOT NULL
) STRICT;

CREATE TABLE per_diem_payment (
    per_diem INTEGER NOT NULL REFERENCES per_diem (id),
    entry    INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (per_diem, entry)
) STRICT, WITHOUT ROWID;

CREATE TABLE work_norm (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    name    TEXT NOT NULL UNIQUE,
    unit    TEXT NOT NULL,
    -- Time of one unit in minutes.
    minutes INTEGER NOT NULL CHECK (minutes >= 0),
    price   INTEGER NOT NULL CHECK (price >= 0)
) STRICT;

CREATE TABLE work_record (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    date     TEXT NOT NULL,
    employee INTEGER NOT NULL REFERENCES employee (id),
    norm     INTEGER NOT NULL REFERENCES work_norm (id),
    -- Thousandths of a unit.
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    note     TEXT NOT NULL
) STRICT;

-- Sale prices besides the one of the item: per customer, per customer group, or the second
-- general price when both are empty.
CREATE TABLE item_price (
    item    INTEGER NOT NULL REFERENCES item (id) ON DELETE CASCADE,
    partner INTEGER REFERENCES partner (id) ON DELETE CASCADE,
    grp     INTEGER REFERENCES grp (id) ON DELETE CASCADE,
    price   INTEGER NOT NULL CHECK (price >= 0),
    CHECK (partner IS NULL OR grp IS NULL)
) STRICT;

CREATE TABLE item_code (
    item    INTEGER NOT NULL REFERENCES item (id) ON DELETE CASCADE,
    partner INTEGER NOT NULL REFERENCES partner (id) ON DELETE CASCADE,
    code    TEXT NOT NULL,
    PRIMARY KEY (item, partner)
) STRICT, WITHOUT ROWID;

-- The number ranges of documents. An empty user means every user.
CREATE TABLE number_range (
    id     INTEGER PRIMARY KEY AUTOINCREMENT,
    kind   TEXT NOT NULL,
    year   INTEGER NOT NULL,
    first  TEXT NOT NULL,
    last   TEXT NOT NULL,
    user   TEXT NOT NULL,
    mode   TEXT NOT NULL
) STRICT;

CREATE TABLE reminder (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    text      TEXT NOT NULL,
    due       TEXT NOT NULL,
    warn_days INTEGER NOT NULL CHECK (warn_days >= 0),
    done      INTEGER NOT NULL CHECK (done IN (0, 1)),
    prepared  INTEGER NOT NULL DEFAULT 0 CHECK (prepared IN (0, 1))
) STRICT;

CREATE TABLE branch (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    tax_code TEXT NOT NULL UNIQUE,
    address  TEXT NOT NULL
) STRICT;

CREATE TABLE employee_branch (
    employee INTEGER PRIMARY KEY REFERENCES employee (id) ON DELETE CASCADE,
    branch   INTEGER NOT NULL REFERENCES branch (id)
) STRICT;

-- One import of a file, and what it made, so that it can be undone.
CREATE TABLE import_batch (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    user TEXT NOT NULL,
    kind TEXT NOT NULL,
    file TEXT NOT NULL
) STRICT;

CREATE TABLE import_item (
    id     INTEGER PRIMARY KEY AUTOINCREMENT,
    batch  INTEGER NOT NULL REFERENCES import_batch (id) ON DELETE CASCADE,
    what   TEXT NOT NULL,
    record INTEGER NOT NULL,
    -- The earlier state of a record that the import changed, as JSON.
    before TEXT
) STRICT;

-- The codes of other programs, to find the same record again.
CREATE TABLE external_code (
    what   TEXT NOT NULL,
    code   TEXT NOT NULL,
    record INTEGER NOT NULL,
    PRIMARY KEY (what, code)
) STRICT, WITHOUT ROWID;

-- Trade extensions.

-- An invoice line taken from a delivery note line. `value` and `vat` are what the
-- validation of the invoice reversed out of 408 or 418.
CREATE TABLE note_link (
    line      INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    note_line INTEGER NOT NULL REFERENCES document_line (id),
    value     INTEGER,
    vat       INTEGER
) STRICT;

CREATE INDEX note_link_note ON note_link (note_line);

-- A purchase whose value belongs in the acquisition cost of the goods of another one.
CREATE TABLE cost_link (
    goods INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    cost  INTEGER NOT NULL UNIQUE REFERENCES document (id),
    PRIMARY KEY (goods, cost),
    CHECK (goods <> cost)
) STRICT, WITHOUT ROWID;

CREATE TABLE line_serial (
    line   INTEGER NOT NULL REFERENCES document_line (id) ON DELETE CASCADE,
    serial TEXT NOT NULL,
    PRIMARY KEY (line, serial)
) STRICT, WITHOUT ROWID;

CREATE TABLE stock_serial (
    line   INTEGER NOT NULL REFERENCES stock_line (id) ON DELETE CASCADE,
    serial TEXT NOT NULL,
    PRIMARY KEY (line, serial)
) STRICT, WITHOUT ROWID;

CREATE TABLE line_activity (
    line     INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    activity INTEGER NOT NULL REFERENCES grp (id)
) STRICT;

CREATE TABLE stock_line_activity (
    line     INTEGER PRIMARY KEY REFERENCES stock_line (id) ON DELETE CASCADE,
    activity INTEGER NOT NULL REFERENCES grp (id)
) STRICT;

-- A consumption or put-into-use voucher made from a purchase.
CREATE TABLE purchase_voucher (
    voucher  INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE,
    document INTEGER NOT NULL REFERENCES document (id)
) STRICT;

CREATE TABLE stock_doc_employee (
    doc      INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE,
    employee INTEGER NOT NULL REFERENCES employee (id)
) STRICT;

-- Suppliers that apply cash VAT, as checked by the user.
CREATE TABLE cash_vat_partner (
    partner INTEGER PRIMARY KEY REFERENCES partner (id) ON DELETE CASCADE
) STRICT;

-- Lei for one unit, with six decimals, as published on `date`.
CREATE TABLE exchange_rate (
    currency TEXT NOT NULL CHECK (length(currency) = 3),
    date     TEXT NOT NULL,
    rate     INTEGER NOT NULL CHECK (rate > 0),
    source   TEXT NOT NULL CHECK (source IN ('typed', 'bnr', 'ecb')),
    PRIMARY KEY (currency, date)
) STRICT, WITHOUT ROWID;

-- A purchase or sale in foreign currency. `document_line` keeps the amounts in lei.
CREATE TABLE document_fx (
    document       INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE,
    currency       TEXT NOT NULL CHECK (length(currency) = 3),
    -- The rate of the invoice date, used for VAT.
    rate           INTEGER NOT NULL CHECK (rate > 0),
    -- The rate at which the goods are booked.
    reception_rate INTEGER NOT NULL CHECK (reception_rate > 0),
    duty_account       TEXT REFERENCES account (symbol),
    commission_account TEXT REFERENCES account (symbol),
    excise_account     TEXT REFERENCES account (symbol),
    vat_account        TEXT REFERENCES account (symbol),
    -- What is owed in the currency, set by validation.
    owed           INTEGER
) STRICT;

-- The customs tariff positions of one import declaration.
CREATE TABLE tariff_position (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    document   INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    code       TEXT NOT NULL,
    transport  INTEGER NOT NULL CHECK (transport >= 0),
    duty       INTEGER NOT NULL CHECK (duty >= 0),
    commission INTEGER NOT NULL CHECK (commission >= 0),
    excise     INTEGER NOT NULL CHECK (excise >= 0),
    UNIQUE (document, code)
) STRICT;

CREATE TABLE line_fx (
    line       INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    price      INTEGER NOT NULL,
    value      INTEGER NOT NULL,
    vat        INTEGER NOT NULL,
    transport  INTEGER NOT NULL,
    duty       INTEGER NOT NULL,
    commission INTEGER NOT NULL,
    excise     INTEGER NOT NULL,
    -- The base of the VAT in lei.
    vat_base   INTEGER NOT NULL,
    tariff     INTEGER REFERENCES tariff_position (id) ON DELETE SET NULL
) STRICT;

-- The currency side of a payment. `payment.amount` keeps the booked lei that it settles.
CREATE TABLE payment_fx (
    payment  INTEGER PRIMARY KEY REFERENCES payment (id) ON DELETE CASCADE,
    amount   INTEGER NOT NULL,
    -- The part of the month-end revaluations that this payment settles.
    revalued INTEGER NOT NULL,
    -- The lei that moved on the money account. Zero for a storno settlement.
    cash     INTEGER NOT NULL,
    -- The entry of the exchange difference.
    difference INTEGER REFERENCES entry (id)
) STRICT;

-- The movement in currency of a monetary account. A debit is positive.
CREATE TABLE entry_fx (
    entry    INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    account  TEXT NOT NULL REFERENCES account (symbol),
    currency TEXT NOT NULL CHECK (length(currency) = 3),
    amount   INTEGER NOT NULL,
    -- The rate at which the line was booked.
    rate     INTEGER NOT NULL CHECK (rate > 0),
    PRIMARY KEY (entry, account)
) STRICT, WITHOUT ROWID;

CREATE INDEX entry_fx_account ON entry_fx (account);

-- The currency side of an opening balance of a money account.
CREATE TABLE opening_fx (
    account  TEXT PRIMARY KEY REFERENCES account (symbol),
    currency TEXT NOT NULL CHECK (length(currency) = 3),
    amount   INTEGER NOT NULL
) STRICT;

-- The month-closing steps of this module.
CREATE TABLE trade_step (
    month TEXT NOT NULL,
    step  TEXT NOT NULL CHECK (step IN ('revaluation', 'deferral')),
    PRIMARY KEY (month, step)
) STRICT, WITHOUT ROWID;

CREATE TABLE trade_step_entry (
    month TEXT NOT NULL,
    step  TEXT NOT NULL,
    entry INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (month, step, entry),
    FOREIGN KEY (month, step) REFERENCES trade_step ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- What a revaluation added to the booked lei of an open document.
CREATE TABLE revalued_document (
    month      TEXT NOT NULL,
    step       TEXT NOT NULL DEFAULT 'revaluation',
    document   INTEGER NOT NULL REFERENCES document (id),
    difference INTEGER NOT NULL,
    rate       INTEGER NOT NULL CHECK (rate > 0),
    PRIMARY KEY (month, document),
    FOREIGN KEY (month, step) REFERENCES trade_step ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- A cheque or promissory note, issued to a supplier or received from a customer.
CREATE TABLE instrument (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    account TEXT NOT NULL REFERENCES account (symbol),
    partner INTEGER NOT NULL REFERENCES partner (id),
    number  TEXT NOT NULL,
    date    TEXT NOT NULL,
    due     TEXT NOT NULL,
    amount  INTEGER NOT NULL CHECK (amount > 0),
    alert   INTEGER NOT NULL CHECK (alert IN (0, 1)),
    entry   INTEGER NOT NULL REFERENCES entry (id),
    notes   TEXT NOT NULL
) STRICT;

CREATE TABLE instrument_settlement (
    instrument INTEGER NOT NULL REFERENCES instrument (id),
    entry      INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    amount     INTEGER NOT NULL CHECK (amount > 0),
    PRIMARY KEY (instrument, entry)
) STRICT, WITHOUT ROWID;

CREATE TABLE trade_order (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
    number    TEXT NOT NULL,
    date      TEXT NOT NULL,
    delivery  TEXT,
    closed    TEXT,
    partner   INTEGER NOT NULL REFERENCES partner (id),
    currency  TEXT NOT NULL,
    notes     TEXT NOT NULL
) STRICT;

CREATE TABLE order_line (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    trade_order INTEGER NOT NULL REFERENCES trade_order (id) ON DELETE CASCADE,
    item_type TEXT REFERENCES item_type (code),
    item      INTEGER REFERENCES item (id),
    name      TEXT NOT NULL,
    unit      TEXT NOT NULL,
    rate      INTEGER NOT NULL CHECK (rate BETWEEN 0 AND 10000),
    quantity  INTEGER NOT NULL CHECK (quantity > 0),
    price     INTEGER NOT NULL CHECK (price >= 0),
    delivery  TEXT,
    closed    TEXT
) STRICT;

CREATE TABLE order_consumption (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    trade_order INTEGER NOT NULL REFERENCES trade_order (id) ON DELETE CASCADE,
    -- Empty when typed by hand.
    line        INTEGER REFERENCES order_line (id) ON DELETE CASCADE,
    item        INTEGER NOT NULL REFERENCES item (id),
    quantity    INTEGER NOT NULL CHECK (quantity > 0)
) STRICT;

CREATE TABLE order_link (
    line       INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    order_line INTEGER NOT NULL REFERENCES order_line (id)
) STRICT;

CREATE TABLE contract_type (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    name            TEXT NOT NULL UNIQUE,
    recurrence      TEXT NOT NULL
        CHECK (recurrence IN ('monthly', 'quarterly', 'halfyearly', 'yearly', 'index')),
    currency        TEXT NOT NULL,
    unlimited       INTEGER NOT NULL CHECK (unlimited IN (0, 1)),
    -- Percent for each day, with four decimals.
    penalty         INTEGER NOT NULL CHECK (penalty >= 0),
    due_days        INTEGER NOT NULL CHECK (due_days >= 0),
    income_account  TEXT NOT NULL REFERENCES account (symbol),
    penalty_account TEXT REFERENCES account (symbol),
    advance_account TEXT REFERENCES account (symbol),
    rate_text       TEXT NOT NULL,
    activity        INTEGER REFERENCES grp (id),
    unit            TEXT NOT NULL,
    price           INTEGER NOT NULL CHECK (price >= 0),
    vat             INTEGER NOT NULL CHECK (vat BETWEEN 0 AND 10000)
) STRICT;

CREATE TABLE contract (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    type         INTEGER NOT NULL REFERENCES contract_type (id),
    number       TEXT NOT NULL,
    partner      INTEGER NOT NULL REFERENCES partner (id),
    advance      INTEGER NOT NULL CHECK (advance >= 0),
    value        INTEGER NOT NULL CHECK (value >= 0),
    installments INTEGER NOT NULL CHECK (installments >= 0),
    amount       INTEGER NOT NULL CHECK (amount >= 0),
    start        TEXT NOT NULL,
    closed       INTEGER NOT NULL CHECK (closed IN (0, 1)),
    notes        TEXT NOT NULL
) STRICT;

-- Lines copied into each invoice of the contract.
CREATE TABLE contract_line (
    contract INTEGER NOT NULL REFERENCES contract (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    name     TEXT NOT NULL,
    unit     TEXT NOT NULL,
    rate     INTEGER NOT NULL,
    quantity INTEGER NOT NULL,
    price    INTEGER NOT NULL,
    PRIMARY KEY (contract, position)
) STRICT, WITHOUT ROWID;

CREATE TABLE installment (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    contract   INTEGER NOT NULL REFERENCES contract (id) ON DELETE CASCADE,
    number     INTEGER NOT NULL,
    date       TEXT NOT NULL,
    advance    INTEGER NOT NULL CHECK (advance IN (0, 1)),
    -- In the currency of the contract type. For an index contract, set when invoiced.
    amount     INTEGER NOT NULL,
    previous_index INTEGER,
    current_index  INTEGER,
    document   INTEGER REFERENCES document (id) ON DELETE SET NULL,
    printed    INTEGER NOT NULL DEFAULT 0 CHECK (printed IN (0, 1)),
    UNIQUE (contract, number)
) STRICT;

CREATE TABLE deferral (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    kind        TEXT NOT NULL CHECK (kind IN ('expense', 'income')),
    number      TEXT NOT NULL,
    start       TEXT NOT NULL,
    stop        TEXT NOT NULL,
    months      INTEGER NOT NULL CHECK (months > 0),
    account     TEXT NOT NULL REFERENCES account (symbol),
    counterpart TEXT NOT NULL REFERENCES account (symbol),
    value       INTEGER NOT NULL,
    months_left INTEGER NOT NULL CHECK (months_left >= 0),
    value_left  INTEGER NOT NULL,
    notes       TEXT NOT NULL,
    activity    INTEGER REFERENCES grp (id)
) STRICT;

CREATE TABLE deferral_posting (
    month    TEXT NOT NULL,
    step     TEXT NOT NULL DEFAULT 'deferral',
    deferral INTEGER NOT NULL REFERENCES deferral (id) ON DELETE CASCADE,
    amount   INTEGER NOT NULL,
    PRIMARY KEY (month, deferral),
    FOREIGN KEY (month, step) REFERENCES trade_step ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- Cash-register receipts typed at the point of sale and not yet booked as a sale.
CREATE TABLE pos_receipt (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    date     TEXT NOT NULL,
    partner  INTEGER NOT NULL REFERENCES partner (id),
    warehouse INTEGER NOT NULL REFERENCES warehouse (id),
    document INTEGER REFERENCES document (id) ON DELETE SET NULL
) STRICT;

CREATE TABLE pos_line (
    receipt  INTEGER NOT NULL REFERENCES pos_receipt (id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    item     INTEGER NOT NULL REFERENCES item (id),
    quantity INTEGER NOT NULL CHECK (quantity > 0),
    -- With VAT, as on the receipt.
    price    INTEGER NOT NULL CHECK (price >= 0),
    PRIMARY KEY (receipt, position)
) STRICT, WITHOUT ROWID;

-- Every column of the tables above that refers to an account.
CREATE VIEW trade_account_use (symbol) AS
    SELECT duty_account FROM document_fx UNION ALL SELECT commission_account FROM document_fx
    UNION ALL SELECT excise_account FROM document_fx UNION ALL SELECT vat_account FROM document_fx
    UNION ALL SELECT account FROM entry_fx UNION ALL SELECT account FROM instrument
    UNION ALL SELECT account FROM opening_fx
    UNION ALL SELECT income_account FROM contract_type
    UNION ALL SELECT penalty_account FROM contract_type
    UNION ALL SELECT advance_account FROM contract_type
    UNION ALL SELECT account FROM deferral UNION ALL SELECT counterpart FROM deferral;

-- Typed for one e-invoice and found nowhere else.
CREATE TABLE efactura_extra (
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    field    TEXT NOT NULL,
    value    TEXT NOT NULL,
    PRIMARY KEY (document, field)
) STRICT, WITHOUT ROWID;

-- The last file generated for a document.
CREATE TABLE efactura_file (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    document  INTEGER NOT NULL UNIQUE REFERENCES document (id) ON DELETE CASCADE,
    name      TEXT NOT NULL,
    xml       TEXT NOT NULL,
    state     TEXT NOT NULL CHECK (state IN ('generated', 'sent', 'accepted', 'rejected')),
    upload_id TEXT NOT NULL,
    message   TEXT NOT NULL,
    created   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
) STRICT;

-- A received invoice with the file as it arrived.
CREATE TABLE efactura_received (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    upload_id TEXT NOT NULL UNIQUE,
    received  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    file_name TEXT NOT NULL,
    original  BLOB NOT NULL,
    supplier  TEXT NOT NULL,
    tax_code  TEXT NOT NULL,
    number    TEXT NOT NULL,
    date      TEXT NOT NULL,
    total     INTEGER NOT NULL,
    cancelled INTEGER NOT NULL DEFAULT 0 CHECK (cancelled IN (0, 1)),
    document  INTEGER REFERENCES document (id) ON DELETE SET NULL,
    -- `out` for an invoice of the company that another program sent.
    direction TEXT NOT NULL DEFAULT 'in' CHECK (direction IN ('in', 'out')),
    currency  TEXT NOT NULL DEFAULT 'RON'
) STRICT;

-- What the accountant typed for a declaration of a period: fields and ticks.
CREATE TABLE declaration_field (
    form   TEXT NOT NULL,
    period TEXT NOT NULL,
    field  TEXT NOT NULL,
    value  TEXT NOT NULL,
    PRIMARY KEY (form, period, field)
) STRICT, WITHOUT ROWID;

-- A saved return 300: its period and the rows as they were.
CREATE TABLE d300_saved (
    period TEXT PRIMARY KEY,
    months INTEGER NOT NULL CHECK (months IN (1, 3)),
    refund INTEGER NOT NULL CHECK (refund IN (0, 1))
) STRICT;

CREATE TABLE d300_row (
    period TEXT NOT NULL REFERENCES d300_saved (period) ON DELETE CASCADE,
    row    TEXT NOT NULL,
    base   INTEGER NOT NULL,
    vat    INTEGER NOT NULL,
    PRIMARY KEY (period, row)
) STRICT, WITHOUT ROWID;

-- A notification of RO e-Transport with its header fields and goods.
CREATE TABLE transport (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    state    TEXT NOT NULL CHECK (state IN ('draft', 'generated', 'sent', 'accepted',
                 'confirmation', 'confirmed', 'rejected', 'deleted')),
    uit      TEXT NOT NULL,
    document INTEGER REFERENCES document (id) ON DELETE SET NULL,
    -- The transfer that the notification was made from.
    stock_doc INTEGER REFERENCES stock_doc (id) ON DELETE SET NULL,
    -- What went to SPV last and waits for its answer: `notice`, `correction`,
    -- `confirmation`, `deletion` or `vehicle`; empty when nothing waits.
    pending   TEXT NOT NULL DEFAULT '',
    upload_id TEXT NOT NULL DEFAULT '',
    message   TEXT NOT NULL DEFAULT ''
) STRICT;

CREATE TABLE transport_field (
    transport INTEGER NOT NULL REFERENCES transport (id) ON DELETE CASCADE,
    field     TEXT NOT NULL,
    value     TEXT NOT NULL,
    PRIMARY KEY (transport, field)
) STRICT, WITHOUT ROWID;

CREATE TABLE transport_line (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    transport INTEGER NOT NULL REFERENCES transport (id) ON DELETE CASCADE,
    name      TEXT NOT NULL,
    purpose   TEXT NOT NULL,
    nc_code   TEXT NOT NULL,
    unit      TEXT NOT NULL,
    quantity  INTEGER NOT NULL CHECK (quantity >= 0),
    net       INTEGER NOT NULL CHECK (net >= 0),
    gross     INTEGER NOT NULL CHECK (gross >= 0),
    value     INTEGER NOT NULL CHECK (value >= 0),
    notes     TEXT NOT NULL,
    item_type TEXT NOT NULL DEFAULT ''
) STRICT;

-- The SGR packaging: what a container is, and which one a sellable item comes in.
CREATE TABLE sgr_packaging (
    item     INTEGER PRIMARY KEY REFERENCES item (id) ON DELETE CASCADE,
    volume   INTEGER NOT NULL CHECK (volume > 0),
    material TEXT NOT NULL CHECK (material IN ('plastic', 'metal', 'glass'))
) STRICT;

CREATE TABLE sgr_link (
    item      INTEGER PRIMARY KEY REFERENCES item (id) ON DELETE CASCADE,
    packaging INTEGER NOT NULL REFERENCES sgr_packaging (item)
) STRICT;

-- The packaging line that the program added for an item line.
CREATE TABLE sgr_line (
    line   INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    source INTEGER NOT NULL UNIQUE REFERENCES document_line (id) ON DELETE CASCADE
) STRICT;

-- Zilieri, drepturi de autor, arendă and sports contracts: the register of days and income.
CREATE TABLE income_record (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    employee  INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    date      TEXT NOT NULL,
    hours     INTEGER NOT NULL CHECK (hours BETWEEN 0 AND 12),
    gross     INTEGER NOT NULL CHECK (gross > 0),
    cas_base  INTEGER NOT NULL CHECK (cas_base >= 0),
    cass_base INTEGER NOT NULL CHECK (cass_base >= 0),
    note      TEXT NOT NULL
) STRICT;

CREATE TABLE income_payroll (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    month        TEXT NOT NULL UNIQUE,
    payment_date TEXT NOT NULL,
    validated    INTEGER NOT NULL DEFAULT 0 CHECK (validated IN (0, 1))
) STRICT;

CREATE TABLE income_line (
    payroll   INTEGER NOT NULL REFERENCES income_payroll (id) ON DELETE CASCADE,
    position  INTEGER NOT NULL,
    employee  INTEGER NOT NULL REFERENCES employee (id),
    kind      TEXT NOT NULL,
    date      TEXT NOT NULL,
    hours     INTEGER NOT NULL,
    gross     INTEGER NOT NULL,
    expense   INTEGER NOT NULL,
    cas_base  INTEGER NOT NULL,
    cass_base INTEGER NOT NULL,
    cas       INTEGER NOT NULL,
    cass      INTEGER NOT NULL,
    base      INTEGER NOT NULL,
    tax       INTEGER NOT NULL,
    net       INTEGER NOT NULL,
    PRIMARY KEY (payroll, position)
) STRICT, WITHOUT ROWID;

CREATE TABLE income_entry (
    payroll INTEGER NOT NULL REFERENCES income_payroll (id),
    entry   INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (payroll, entry)
) STRICT, WITHOUT ROWID;

CREATE TABLE income_payment (
    payroll INTEGER NOT NULL REFERENCES income_payroll (id),
    entry   INTEGER NOT NULL UNIQUE REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (payroll, entry)
) STRICT, WITHOUT ROWID;

-- The beneficiaries of declaration 205 of a year. `auto` rows come from the purchases.
CREATE TABLE d205_row (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    year          INTEGER NOT NULL,
    auto          INTEGER NOT NULL CHECK (auto IN (0, 1)),
    kind          TEXT NOT NULL,
    name          TEXT NOT NULL,
    cnp           TEXT NOT NULL,
    nonresident   INTEGER NOT NULL CHECK (nonresident IN (0, 1)),
    foreign_code  TEXT NOT NULL,
    state         TEXT NOT NULL,
    regime        INTEGER NOT NULL CHECK (regime IN (0, 2, 3)),
    base          INTEGER NOT NULL CHECK (base >= 0),
    tax           INTEGER NOT NULL CHECK (tax >= 0),
    gain          INTEGER NOT NULL CHECK (gain >= 0),
    loss          INTEGER NOT NULL CHECK (loss >= 0),
    distributed   INTEGER NOT NULL CHECK (distributed >= 0),
    paid          INTEGER NOT NULL CHECK (paid >= 0),
    in_kind       INTEGER NOT NULL CHECK (in_kind >= 0),
    guarantee     INTEGER NOT NULL CHECK (guarantee >= 0)
) STRICT;

-- Certificates: who pays, when the user chooses it instead of the code.
CREATE TABLE sick_payer (
    sick  INTEGER PRIMARY KEY REFERENCES sick_leave (id) ON DELETE CASCADE,
    payer TEXT NOT NULL CHECK (payer IN ('FS', 'CCI', 'FAAMBP'))
) STRICT;

-- Vacation bonus, quarterly bonuses and other entitlements with their own tax flags.
CREATE TABLE award_kind (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    cas  INTEGER NOT NULL CHECK (cas IN (0, 1)),
    cass INTEGER NOT NULL CHECK (cass IN (0, 1)),
    tax  INTEGER NOT NULL CHECK (tax IN (0, 1)),
    cam  INTEGER NOT NULL CHECK (cam IN (0, 1))
) STRICT;

INSERT INTO award_kind (name, cas, cass, tax, cam)
VALUES ('Primă de vacanță', 1, 1, 1, 1), ('Primă trimestrială', 1, 1, 1, 1);

CREATE TABLE award (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    employee INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    month    TEXT NOT NULL,
    kind     INTEGER NOT NULL REFERENCES award_kind (id),
    amount   INTEGER NOT NULL CHECK (amount > 0),
    UNIQUE (employee, month, kind)
) STRICT;

-- What the employee file holds beside the payroll: seniority from before and the bank account.
CREATE TABLE employee_detail (
    employee        INTEGER PRIMARY KEY REFERENCES employee (id) ON DELETE CASCADE,
    iban            TEXT NOT NULL,
    previous_years  INTEGER NOT NULL CHECK (previous_years BETWEEN 0 AND 80),
    previous_months INTEGER NOT NULL CHECK (previous_months BETWEEN 0 AND 11),
    previous_days   INTEGER NOT NULL CHECK (previous_days BETWEEN 0 AND 30)
) STRICT;

CREATE TABLE salary_history (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    employee INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    since    TEXT NOT NULL,
    salary   INTEGER NOT NULL,
    hourly   INTEGER NOT NULL,
    daily_hours INTEGER NOT NULL,
    job      TEXT NOT NULL,
    cor_code TEXT NOT NULL,
    document TEXT NOT NULL
) STRICT;

CREATE TABLE work_point (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    name    TEXT NOT NULL UNIQUE,
    tax_code TEXT NOT NULL,
    county  TEXT NOT NULL,
    city    TEXT NOT NULL,
    address TEXT NOT NULL,
    siruta  INTEGER CHECK (siruta > 0)
) STRICT;

-- The texts of certificates and decisions that the user changed.
CREATE TABLE document_template (
    key   TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    body  TEXT NOT NULL
) STRICT;

-- REGES: the fields of the register that the payroll does not have.
CREATE TABLE reges_record (
    employee INTEGER PRIMARY KEY REFERENCES employee (id) ON DELETE CASCADE,
    data     TEXT NOT NULL,
    employee_ref TEXT NOT NULL,
    contract_ref TEXT NOT NULL
) STRICT;

CREATE TABLE reges_operation (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    employee    INTEGER NOT NULL REFERENCES employee (id) ON DELETE RESTRICT,
    operation   TEXT NOT NULL,
    recorded    TEXT NOT NULL,
    data        TEXT NOT NULL,
    status      TEXT NOT NULL CHECK (status IN ('pending', 'sent', 'confirmed', 'error')),
    message_id  TEXT NOT NULL,
    receipt     TEXT NOT NULL,
    response    TEXT NOT NULL
) STRICT;

-- What a revaluation changed, fixed on the day it was recorded.
CREATE TABLE asset_revaluation (
    event               INTEGER PRIMARY KEY REFERENCES asset_event (id) ON DELETE CASCADE,
    value_change        INTEGER NOT NULL,
    depreciation_change INTEGER NOT NULL,
    reserve_change      INTEGER NOT NULL,
    expense_change      INTEGER NOT NULL
) STRICT;
