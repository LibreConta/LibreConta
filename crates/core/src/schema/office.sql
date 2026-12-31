-- Import, export, maintenance, users and settings.

-- What happened to the records that an Admin can ask about. The triggers write a row, and the
-- operation log fills in who and when, at the end of the same transaction.
CREATE TABLE record_history (
    id     INTEGER PRIMARY KEY AUTOINCREMENT,
    what   TEXT NOT NULL,
    record INTEGER NOT NULL,
    log    INTEGER,
    change TEXT NOT NULL CHECK (change IN ('add', 'modify', 'delete')),
    part   TEXT NOT NULL,
    old    TEXT,
    new    TEXT
) STRICT;

CREATE INDEX record_history_record ON record_history (what, record);
CREATE INDEX record_history_pending ON record_history (log) WHERE log IS NULL;

CREATE TRIGGER history_document_add AFTER INSERT ON document BEGIN
    INSERT INTO record_history (what, record, change, part, new)
    VALUES ('document', NEW.id, 'add', '', json_object('type', NEW.type, 'number', NEW.number, 'partner', NEW.partner, 'date', NEW.date, 'due', NEW.due, 'notes', NEW.notes, 'account', NEW.account));
END;
CREATE TRIGGER history_document_change AFTER UPDATE ON document WHEN json_object('type', OLD.type, 'number', OLD.number, 'partner', OLD.partner, 'date', OLD.date, 'due', OLD.due, 'notes', OLD.notes, 'account', OLD.account)
        IS NOT json_object('type', NEW.type, 'number', NEW.number, 'partner', NEW.partner, 'date', NEW.date, 'due', NEW.due, 'notes', NEW.notes, 'account', NEW.account) BEGIN
    INSERT INTO record_history (what, record, change, part, old, new)
    VALUES ('document', NEW.id, 'modify', '', json_object('type', OLD.type, 'number', OLD.number, 'partner', OLD.partner, 'date', OLD.date, 'due', OLD.due, 'notes', OLD.notes, 'account', OLD.account), json_object('type', NEW.type, 'number', NEW.number, 'partner', NEW.partner, 'date', NEW.date, 'due', NEW.due, 'notes', NEW.notes, 'account', NEW.account));
END;
CREATE TRIGGER history_document_drop AFTER DELETE ON document BEGIN
    INSERT INTO record_history (what, record, change, part, old)
    VALUES ('document', OLD.id, 'delete', '', json_object('type', OLD.type, 'number', OLD.number, 'partner', OLD.partner, 'date', OLD.date, 'due', OLD.due, 'notes', OLD.notes, 'account', OLD.account));
END;

CREATE TRIGGER history_document_line_add AFTER INSERT ON document_line BEGIN
    INSERT INTO record_history (what, record, change, part, new)
    VALUES ('document', NEW.document, 'add', 'line', json_object('name', NEW.name, 'quantity', NEW.quantity, 'price', NEW.price, 'value', NEW.value, 'vat', NEW.vat, 'total', NEW.total, 'account', NEW.account, 'warehouse', NEW.warehouse));
END;
CREATE TRIGGER history_document_line_change AFTER UPDATE ON document_line WHEN json_object('name', OLD.name, 'quantity', OLD.quantity, 'price', OLD.price, 'value', OLD.value, 'vat', OLD.vat, 'total', OLD.total, 'account', OLD.account, 'warehouse', OLD.warehouse)
        IS NOT json_object('name', NEW.name, 'quantity', NEW.quantity, 'price', NEW.price, 'value', NEW.value, 'vat', NEW.vat, 'total', NEW.total, 'account', NEW.account, 'warehouse', NEW.warehouse) BEGIN
    INSERT INTO record_history (what, record, change, part, old, new)
    VALUES ('document', NEW.document, 'modify', 'line', json_object('name', OLD.name, 'quantity', OLD.quantity, 'price', OLD.price, 'value', OLD.value, 'vat', OLD.vat, 'total', OLD.total, 'account', OLD.account, 'warehouse', OLD.warehouse), json_object('name', NEW.name, 'quantity', NEW.quantity, 'price', NEW.price, 'value', NEW.value, 'vat', NEW.vat, 'total', NEW.total, 'account', NEW.account, 'warehouse', NEW.warehouse));
END;
CREATE TRIGGER history_document_line_drop AFTER DELETE ON document_line BEGIN
    INSERT INTO record_history (what, record, change, part, old)
    VALUES ('document', OLD.document, 'delete', 'line', json_object('name', OLD.name, 'quantity', OLD.quantity, 'price', OLD.price, 'value', OLD.value, 'vat', OLD.vat, 'total', OLD.total, 'account', OLD.account, 'warehouse', OLD.warehouse));
END;

CREATE TRIGGER history_stock_doc_add AFTER INSERT ON stock_doc BEGIN
    INSERT INTO record_history (what, record, change, part, new)
    VALUES ('stock', NEW.id, 'add', '', json_object('kind', NEW.kind, 'number', NEW.number, 'date', NEW.date, 'warehouse', NEW.warehouse, 'target', NEW.target, 'item', NEW.item, 'quantity', NEW.quantity, 'notes', NEW.notes, 'validated', NEW.validated));
END;
CREATE TRIGGER history_stock_doc_change AFTER UPDATE ON stock_doc WHEN json_object('kind', OLD.kind, 'number', OLD.number, 'date', OLD.date, 'warehouse', OLD.warehouse, 'target', OLD.target, 'item', OLD.item, 'quantity', OLD.quantity, 'notes', OLD.notes, 'validated', OLD.validated)
        IS NOT json_object('kind', NEW.kind, 'number', NEW.number, 'date', NEW.date, 'warehouse', NEW.warehouse, 'target', NEW.target, 'item', NEW.item, 'quantity', NEW.quantity, 'notes', NEW.notes, 'validated', NEW.validated) BEGIN
    INSERT INTO record_history (what, record, change, part, old, new)
    VALUES ('stock', NEW.id, 'modify', '', json_object('kind', OLD.kind, 'number', OLD.number, 'date', OLD.date, 'warehouse', OLD.warehouse, 'target', OLD.target, 'item', OLD.item, 'quantity', OLD.quantity, 'notes', OLD.notes, 'validated', OLD.validated), json_object('kind', NEW.kind, 'number', NEW.number, 'date', NEW.date, 'warehouse', NEW.warehouse, 'target', NEW.target, 'item', NEW.item, 'quantity', NEW.quantity, 'notes', NEW.notes, 'validated', NEW.validated));
END;
CREATE TRIGGER history_stock_doc_drop AFTER DELETE ON stock_doc BEGIN
    INSERT INTO record_history (what, record, change, part, old)
    VALUES ('stock', OLD.id, 'delete', '', json_object('kind', OLD.kind, 'number', OLD.number, 'date', OLD.date, 'warehouse', OLD.warehouse, 'target', OLD.target, 'item', OLD.item, 'quantity', OLD.quantity, 'notes', OLD.notes, 'validated', OLD.validated));
END;

CREATE TRIGGER history_stock_line_add AFTER INSERT ON stock_line BEGIN
    INSERT INTO record_history (what, record, change, part, new)
    VALUES ('stock', NEW.doc, 'add', 'line', json_object('item', NEW.item, 'warehouse', NEW.warehouse, 'quantity', NEW.quantity, 'price', NEW.price, 'value', NEW.value, 'notes', NEW.notes));
END;
CREATE TRIGGER history_stock_line_change AFTER UPDATE ON stock_line WHEN json_object('item', OLD.item, 'warehouse', OLD.warehouse, 'quantity', OLD.quantity, 'price', OLD.price, 'value', OLD.value, 'notes', OLD.notes)
        IS NOT json_object('item', NEW.item, 'warehouse', NEW.warehouse, 'quantity', NEW.quantity, 'price', NEW.price, 'value', NEW.value, 'notes', NEW.notes) BEGIN
    INSERT INTO record_history (what, record, change, part, old, new)
    VALUES ('stock', NEW.doc, 'modify', 'line', json_object('item', OLD.item, 'warehouse', OLD.warehouse, 'quantity', OLD.quantity, 'price', OLD.price, 'value', OLD.value, 'notes', OLD.notes), json_object('item', NEW.item, 'warehouse', NEW.warehouse, 'quantity', NEW.quantity, 'price', NEW.price, 'value', NEW.value, 'notes', NEW.notes));
END;
CREATE TRIGGER history_stock_line_drop AFTER DELETE ON stock_line BEGIN
    INSERT INTO record_history (what, record, change, part, old)
    VALUES ('stock', OLD.doc, 'delete', 'line', json_object('item', OLD.item, 'warehouse', OLD.warehouse, 'quantity', OLD.quantity, 'price', OLD.price, 'value', OLD.value, 'notes', OLD.notes));
END;

CREATE TRIGGER history_entry_add AFTER INSERT ON entry BEGIN
    INSERT INTO record_history (what, record, change, part, new)
    VALUES ('entry', NEW.id, 'add', '', json_object('date', NEW.date, 'document', NEW.document, 'debit', NEW.debit, 'credit', NEW.credit, 'amount', NEW.amount, 'explanation', NEW.explanation));
END;
CREATE TRIGGER history_entry_change AFTER UPDATE ON entry WHEN json_object('date', OLD.date, 'document', OLD.document, 'debit', OLD.debit, 'credit', OLD.credit, 'amount', OLD.amount, 'explanation', OLD.explanation)
        IS NOT json_object('date', NEW.date, 'document', NEW.document, 'debit', NEW.debit, 'credit', NEW.credit, 'amount', NEW.amount, 'explanation', NEW.explanation) BEGIN
    INSERT INTO record_history (what, record, change, part, old, new)
    VALUES ('entry', NEW.id, 'modify', '', json_object('date', OLD.date, 'document', OLD.document, 'debit', OLD.debit, 'credit', OLD.credit, 'amount', OLD.amount, 'explanation', OLD.explanation), json_object('date', NEW.date, 'document', NEW.document, 'debit', NEW.debit, 'credit', NEW.credit, 'amount', NEW.amount, 'explanation', NEW.explanation));
END;
CREATE TRIGGER history_entry_drop AFTER DELETE ON entry BEGIN
    INSERT INTO record_history (what, record, change, part, old)
    VALUES ('entry', OLD.id, 'delete', '', json_object('date', OLD.date, 'document', OLD.document, 'debit', OLD.debit, 'credit', OLD.credit, 'amount', OLD.amount, 'explanation', OLD.explanation));
END;

CREATE TRIGGER history_partner_add AFTER INSERT ON partner BEGIN
    INSERT INTO record_history (what, record, change, part, new)
    VALUES ('partner', NEW.id, 'add', '', json_object('code', NEW.code, 'name', NEW.name, 'tax_code', NEW.tax_code, 'address', NEW.address, 'iban', NEW.iban, 'bank', NEW.bank));
END;
CREATE TRIGGER history_partner_change AFTER UPDATE ON partner WHEN json_object('code', OLD.code, 'name', OLD.name, 'tax_code', OLD.tax_code, 'address', OLD.address, 'iban', OLD.iban, 'bank', OLD.bank)
        IS NOT json_object('code', NEW.code, 'name', NEW.name, 'tax_code', NEW.tax_code, 'address', NEW.address, 'iban', NEW.iban, 'bank', NEW.bank) BEGIN
    INSERT INTO record_history (what, record, change, part, old, new)
    VALUES ('partner', NEW.id, 'modify', '', json_object('code', OLD.code, 'name', OLD.name, 'tax_code', OLD.tax_code, 'address', OLD.address, 'iban', OLD.iban, 'bank', OLD.bank), json_object('code', NEW.code, 'name', NEW.name, 'tax_code', NEW.tax_code, 'address', NEW.address, 'iban', NEW.iban, 'bank', NEW.bank));
END;
CREATE TRIGGER history_partner_drop AFTER DELETE ON partner BEGIN
    INSERT INTO record_history (what, record, change, part, old)
    VALUES ('partner', OLD.id, 'delete', '', json_object('code', OLD.code, 'name', OLD.name, 'tax_code', OLD.tax_code, 'address', OLD.address, 'iban', OLD.iban, 'bank', OLD.bank));
END;

CREATE TRIGGER history_item_add AFTER INSERT ON item BEGIN
    INSERT INTO record_history (what, record, change, part, new)
    VALUES ('item', NEW.id, 'add', '', json_object('code', NEW.code, 'name', NEW.name, 'unit', NEW.unit, 'vat', NEW.vat, 'price', NEW.price, 'barcode', NEW.barcode));
END;
CREATE TRIGGER history_item_change AFTER UPDATE ON item WHEN json_object('code', OLD.code, 'name', OLD.name, 'unit', OLD.unit, 'vat', OLD.vat, 'price', OLD.price, 'barcode', OLD.barcode)
        IS NOT json_object('code', NEW.code, 'name', NEW.name, 'unit', NEW.unit, 'vat', NEW.vat, 'price', NEW.price, 'barcode', NEW.barcode) BEGIN
    INSERT INTO record_history (what, record, change, part, old, new)
    VALUES ('item', NEW.id, 'modify', '', json_object('code', OLD.code, 'name', OLD.name, 'unit', OLD.unit, 'vat', OLD.vat, 'price', OLD.price, 'barcode', OLD.barcode), json_object('code', NEW.code, 'name', NEW.name, 'unit', NEW.unit, 'vat', NEW.vat, 'price', NEW.price, 'barcode', NEW.barcode));
END;
CREATE TRIGGER history_item_drop AFTER DELETE ON item BEGIN
    INSERT INTO record_history (what, record, change, part, old)
    VALUES ('item', OLD.id, 'delete', '', json_object('code', OLD.code, 'name', OLD.name, 'unit', OLD.unit, 'vat', OLD.vat, 'price', OLD.price, 'barcode', OLD.barcode));
END;

-- Files attached to records.
CREATE TABLE attachment (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    what    TEXT NOT NULL,
    record  INTEGER NOT NULL,
    name    TEXT NOT NULL,
    size    INTEGER NOT NULL,
    at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    user    TEXT NOT NULL,
    content BLOB NOT NULL
) STRICT;

CREATE INDEX attachment_record ON attachment (what, record);

-- Ids are never used again, but a deleted record should not leave its files behind.
CREATE TRIGGER attachment_entry AFTER DELETE ON entry BEGIN
    DELETE FROM attachment WHERE what = 'entry' AND record = OLD.id;
END;
CREATE TRIGGER attachment_partner AFTER DELETE ON partner BEGIN
    DELETE FROM attachment WHERE what = 'partner' AND record = OLD.id;
END;
CREATE TRIGGER attachment_item AFTER DELETE ON item BEGIN
    DELETE FROM attachment WHERE what = 'item' AND record = OLD.id;
END;
CREATE TRIGGER attachment_document AFTER DELETE ON document BEGIN
    DELETE FROM attachment WHERE what = 'document' AND record = OLD.id;
END;
CREATE TRIGGER attachment_stock AFTER DELETE ON stock_doc BEGIN
    DELETE FROM attachment WHERE what = 'stock' AND record = OLD.id;
END;
CREATE TRIGGER attachment_employee AFTER DELETE ON employee BEGIN
    DELETE FROM attachment WHERE what = 'employee' AND record = OLD.id;
END;
CREATE TRIGGER attachment_asset AFTER DELETE ON asset BEGIN
    DELETE FROM attachment WHERE what = 'asset' AND record = OLD.id;
END;
CREATE TRIGGER attachment_contract AFTER DELETE ON contract BEGIN
    DELETE FROM attachment WHERE what = 'contract' AND record = OLD.id;
END;
CREATE TRIGGER attachment_order AFTER DELETE ON trade_order BEGIN
    DELETE FROM attachment WHERE what = 'order' AND record = OLD.id;
END;

-- Changes of the tax and VAT status, with the day each took effect.
CREATE TABLE fiscal_change (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    kind      TEXT NOT NULL CHECK (kind IN ('vat', 'cash_vat', 'tax')),
    value     TEXT NOT NULL,
    effective TEXT NOT NULL,
    note      TEXT NOT NULL
) STRICT;

-- The daily runs of the automatic e-Factura sending, with what each sent and could not.
CREATE TABLE efactura_auto_run (
    day    TEXT PRIMARY KEY,
    report TEXT NOT NULL
) STRICT;
