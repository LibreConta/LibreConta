-- A sale to the company's own tax code, booked as a self-invoice at its validation.
CREATE TABLE self_invoice (
    document INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE
) STRICT;

-- A generated entry that a user changed in the journal. Devalidating what made it deletes
-- the entry, and the change with it.
CREATE TABLE entry_edit (
    entry INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE
) STRICT;

-- The opening sums of an account in a currency, in the columns of those in lei.
CREATE TABLE opening_currency (
    account        TEXT NOT NULL REFERENCES account (symbol),
    currency       TEXT NOT NULL CHECK (length(currency) = 3),
    debit_initial  INTEGER NOT NULL,
    credit_initial INTEGER NOT NULL,
    debit_prior    INTEGER NOT NULL,
    credit_prior   INTEGER NOT NULL,
    PRIMARY KEY (account, currency)
) STRICT, WITHOUT ROWID;

-- What the declaration of beneficial owners asks besides the shareholder.
CREATE TABLE beneficial_owner (
    shareholder  INTEGER PRIMARY KEY REFERENCES shareholder (id) ON DELETE CASCADE,
    birth_date   TEXT,
    birth_city   TEXT NOT NULL,
    birth_region TEXT NOT NULL,
    control      TEXT NOT NULL,
    description  TEXT NOT NULL
) STRICT;

-- A named form of the invoice print, as JSON.
CREATE TABLE print_form (
    name    TEXT PRIMARY KEY,
    options TEXT NOT NULL
) STRICT;

-- The command files sent to the cash register, by document and try.
CREATE TABLE receipt_command (
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    attempt  INTEGER NOT NULL,
    name     TEXT NOT NULL,
    PRIMARY KEY (document, attempt)
) STRICT, WITHOUT ROWID;
