-- e-Factura and e-Transport.

-- What a partner needs only for e-invoices: the buyer identifier (BT-46), and whether
-- the register of ANAF has it in RO e-Factura.
CREATE TABLE efactura_partner (
    -- When two partners are merged, what the kept one has stays.
    partner    INTEGER PRIMARY KEY ON CONFLICT IGNORE REFERENCES partner (id) ON DELETE CASCADE,
    identifier TEXT NOT NULL,
    registered INTEGER CHECK (registered IN (0, 1))
) STRICT;

-- An address where goods are loaded or delivered: the list of a customer, or that of the
-- company when the partner is empty.
CREATE TABLE delivery_place (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    partner     INTEGER REFERENCES partner (id) ON DELETE CASCADE,
    code        TEXT NOT NULL,
    name        TEXT NOT NULL,
    street      TEXT NOT NULL,
    city        TEXT NOT NULL,
    county      TEXT NOT NULL,
    postal_code TEXT NOT NULL,
    phone       TEXT NOT NULL DEFAULT '',
    email       TEXT NOT NULL DEFAULT ''
) STRICT;

-- A file that goes inside the e-invoice of a document (BG-24).
CREATE TABLE efactura_attachment (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    name     TEXT NOT NULL,
    mime     TEXT NOT NULL,
    content  BLOB NOT NULL
) STRICT;

-- What happened to the e-invoice of a document, the oldest first.
CREATE TABLE efactura_event (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    text     TEXT NOT NULL
) STRICT;

-- A message of SPV, with the archive as it was downloaded.
CREATE TABLE spv_message (
    id        TEXT PRIMARY KEY,
    upload_id TEXT NOT NULL,
    kind      TEXT NOT NULL,
    created   TEXT NOT NULL,
    details   TEXT NOT NULL,
    text      TEXT NOT NULL,
    content   BLOB,
    read      INTEGER NOT NULL DEFAULT 0 CHECK (read IN (0, 1))
) STRICT;

-- How an article of a supplier was entered last time.
CREATE TABLE efactura_item_link (
    partner   INTEGER NOT NULL REFERENCES partner (id) ON DELETE CASCADE,
    key       TEXT NOT NULL,
    label     TEXT NOT NULL,
    account   TEXT NOT NULL REFERENCES account (symbol) ON DELETE CASCADE,
    item_type TEXT REFERENCES item_type (code) ON DELETE SET NULL,
    item      INTEGER REFERENCES item (id) ON DELETE CASCADE,
    warehouse INTEGER REFERENCES warehouse (id) ON DELETE SET NULL,
    PRIMARY KEY (partner, key) ON CONFLICT IGNORE
) STRICT, WITHOUT ROWID;

-- A discount of one line: a separate line on 667 or 709 that belongs to `target`, or
-- the value taken off the line itself. `value` is that of `line` when it was recorded.
CREATE TABLE line_discount (
    line   INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    target INTEGER REFERENCES document_line (id) ON DELETE CASCADE,
    amount INTEGER NOT NULL,
    value  INTEGER NOT NULL
) STRICT;

