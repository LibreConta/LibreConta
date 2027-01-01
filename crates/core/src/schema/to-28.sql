-- "Declarații ANAF": each declaration that stands in a folder of the company, by the name of
-- its file, and what became of it at ANAF.
CREATE TABLE filing (
    id         INTEGER PRIMARY KEY,
    -- The file without its ending, as D300_98765438_2026-03.
    name       TEXT NOT NULL UNIQUE,
    kind       TEXT NOT NULL,
    -- 2026-03, or 2026 for a yearly one.
    period     TEXT NOT NULL DEFAULT '',
    rectifying INTEGER NOT NULL DEFAULT 0 CHECK (rectifying IN (0, 1)),
    -- The folder of its newest file.
    folder     TEXT NOT NULL,
    made       TEXT NOT NULL,
    -- Of the XML, also of the one inside a PDF.
    digest     TEXT NOT NULL,
    -- The PDF beside it holds the same XML.
    pdf        TEXT NOT NULL DEFAULT '',
    -- Where the XML stands, if there is one.
    xml        TEXT NOT NULL DEFAULT '',
    signed     INTEGER NOT NULL DEFAULT 0 CHECK (signed IN (0, 1)),
    signer     TEXT NOT NULL DEFAULT '',
    -- A PDF with other content was signed after the XML was made: a person has to choose.
    conflict   INTEGER NOT NULL DEFAULT 0 CHECK (conflict IN (0, 1)),
    -- An unsigned PDF with other content is newer.
    newer      INTEGER NOT NULL DEFAULT 0 CHECK (newer IN (0, 1)),
    -- What the validator said, about the file with this digest.
    checked    TEXT NOT NULL DEFAULT '',
    accepted   INTEGER NOT NULL DEFAULT 0 CHECK (accepted IN (0, 1)),
    remarks    TEXT NOT NULL DEFAULT '',
    -- The registration number of one that was handed in at a counter.
    counter_id TEXT NOT NULL DEFAULT ''
) STRICT;

-- Every time it was sent, the newest last. The receipt is the proof, so it stands in the books.
CREATE TABLE filing_sent (
    id          INTEGER PRIMARY KEY,
    filing      INTEGER NOT NULL REFERENCES filing (id) ON DELETE CASCADE,
    digest      TEXT NOT NULL,
    at          TEXT NOT NULL,
    user        TEXT NOT NULL,
    certificate TEXT NOT NULL DEFAULT '',
    receipt_id  TEXT NOT NULL DEFAULT '',
    -- A person wrote this number: it can be that of another declaration.
    typed       INTEGER NOT NULL DEFAULT 0 CHECK (typed IN (0, 1)),
    state       TEXT NOT NULL CHECK (state IN ('unsure', 'waiting', 'accepted', 'faulty', 'invalid')),
    said        TEXT NOT NULL DEFAULT '',
    receipt     BLOB
) STRICT;

CREATE INDEX filing_sent_of ON filing_sent (filing);
