-- Employees, payroll and REGES.

-- Why an employee pays no income tax, and the full norm when it is under 8 hours.
CREATE TABLE employee_setup (
    employee  INTEGER PRIMARY KEY REFERENCES employee (id) ON DELETE CASCADE,
    exemption TEXT NOT NULL CHECK (exemption IN ('', 'disability', 'research')),
    full_norm INTEGER NOT NULL CHECK (full_norm IN (0, 6, 7))
) STRICT;

-- The activities that share the cost of one salary. Hundredths of a percent, 100% in all.
CREATE TABLE employee_activity (
    employee INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    activity INTEGER NOT NULL REFERENCES grp (id),
    share    INTEGER NOT NULL CHECK (share BETWEEN 1 AND 10000),
    PRIMARY KEY (employee, activity)
) STRICT, WITHOUT ROWID;

-- The salary entries of one activity.
CREATE TABLE payroll_activity (
    entry    INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    activity INTEGER NOT NULL REFERENCES grp (id)
) STRICT;

-- What a permanent bonus has beside its name and percentage. Without a row it is a
-- percentage of the salary for the worked time that also counts for annual leave.
CREATE TABLE bonus_rule (
    bonus     INTEGER PRIMARY KEY REFERENCES bonus (id) ON DELETE CASCADE,
    amount    INTEGER NOT NULL CHECK (amount >= 0),
    on_worked INTEGER NOT NULL CHECK (on_worked IN (0, 1)),
    on_salary INTEGER NOT NULL CHECK (on_salary IN (0, 1)),
    in_leave  INTEGER NOT NULL CHECK (in_leave IN (0, 1)),
    mobility  INTEGER NOT NULL CHECK (mobility IN (0, 1))
) STRICT;

CREATE TABLE bonus_base (
    bonus INTEGER NOT NULL REFERENCES bonus (id) ON DELETE CASCADE,
    base  INTEGER NOT NULL REFERENCES bonus (id),
    PRIMARY KEY (bonus, base)
) STRICT, WITHOUT ROWID;

-- The dates of one assignment and what replaces the bonus of the list.
CREATE TABLE employee_bonus_term (
    employee INTEGER NOT NULL REFERENCES employee (id) ON DELETE CASCADE,
    bonus    INTEGER NOT NULL REFERENCES bonus (id) ON DELETE CASCADE,
    start    TEXT,
    stop     TEXT,
    percent  INTEGER CHECK (percent >= 0),
    amount   INTEGER CHECK (amount >= 0),
    PRIMARY KEY (employee, bonus)
) STRICT, WITHOUT ROWID;

-- Overtime and night types of the user. Without a percentage only an amount is typed.
CREATE TABLE hour_kind (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    name    TEXT NOT NULL UNIQUE,
    percent INTEGER CHECK (percent >= 0)
) STRICT;

CREATE TABLE payroll_hour (
    payroll  INTEGER NOT NULL REFERENCES payroll (id) ON DELETE CASCADE,
    employee INTEGER NOT NULL REFERENCES employee (id),
    kind     INTEGER NOT NULL REFERENCES hour_kind (id),
    hours    INTEGER NOT NULL CHECK (hours BETWEEN 0 AND 744),
    percent  INTEGER CHECK (percent >= 0),
    amount   INTEGER NOT NULL CHECK (amount >= 0),
    PRIMARY KEY (payroll, employee, kind)
) STRICT, WITHOUT ROWID;

-- The window of tickets and benefits in kind of one employee in one payroll.
CREATE TABLE payroll_ticket (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    payroll  INTEGER NOT NULL REFERENCES payroll (id) ON DELETE CASCADE,
    employee INTEGER NOT NULL REFERENCES employee (id),
    kind     TEXT NOT NULL CHECK (kind IN ('meal', 'gift', 'holiday', 'nursery', 'cultural',
        'benefit', 'mobility', 'sport', 'tourism', 'food', 'lodging', 'other')),
    note     TEXT NOT NULL,
    count    INTEGER NOT NULL CHECK (count BETWEEN 1 AND 1000),
    unit     INTEGER NOT NULL CHECK (unit > 0)
) STRICT;

-- What the accountant types on a line beside the columns of `payroll_line`.
CREATE TABLE payroll_extra (
    payroll           INTEGER NOT NULL,
    employee          INTEGER NOT NULL,
    unpaid_hours      INTEGER NOT NULL,
    technical_percent INTEGER,
    severance         INTEGER NOT NULL,
    plan              INTEGER,
    -- The vouchers of the line come from the window of tickets.
    from_window       INTEGER NOT NULL CHECK (from_window IN (0, 1)),
    benefit           INTEGER NOT NULL,
    PRIMARY KEY (payroll, employee),
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- What a line is made of, for the statements. Kept as computed.
CREATE TABLE payroll_part (
    payroll  INTEGER NOT NULL,
    employee INTEGER NOT NULL,
    kind     TEXT NOT NULL CHECK (kind IN ('bonus', 'mobility', 'hour', 'parental', 'redirect')),
    name     TEXT NOT NULL,
    percent  INTEGER,
    amount   INTEGER NOT NULL,
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT;

-- Art. 123^1 Cod fiscal: a part of the income tax that goes to an entity.
CREATE TABLE tax_redirect (
    employee INTEGER PRIMARY KEY REFERENCES employee (id) ON DELETE CASCADE,
    name     TEXT NOT NULL,
    tax_code TEXT NOT NULL,
    iban     TEXT NOT NULL,
    percent  INTEGER NOT NULL CHECK (percent BETWEEN 0 AND 350),
    amount   INTEGER NOT NULL CHECK (amount >= 0),
    start    TEXT NOT NULL,
    stop     TEXT NOT NULL CHECK (stop >= start)
) STRICT;

-- The monthly pay at the reduced time or at the other place of work (codes 10 and 11).
CREATE TABLE sick_new_pay (
    sick   INTEGER PRIMARY KEY REFERENCES sick_leave (id) ON DELETE CASCADE,
    salary INTEGER NOT NULL CHECK (salary >= 0)
) STRICT;

-- A percentage of the user that replaces the one of the law from a date.
CREATE TABLE sick_percent (
    code    TEXT NOT NULL,
    since   TEXT NOT NULL,
    percent INTEGER NOT NULL CHECK (percent BETWEEN 1 AND 100),
    PRIMARY KEY (code, since)
) STRICT, WITHOUT ROWID;

-- The average gross salary of the economy, when the user adds a value.
CREATE TABLE average_wage (
    month  TEXT PRIMARY KEY,
    amount INTEGER NOT NULL CHECK (amount > 0),
    source TEXT NOT NULL
) STRICT;

CREATE TABLE asset_flag (
    asset      INTEGER PRIMARY KEY REFERENCES asset (id) ON DELETE CASCADE,
    intangible INTEGER NOT NULL CHECK (intangible IN (0, 1))
) STRICT;

-- REGES-ONLINE. The connection data is in `reges.json` of the data folder (reges_store.rs).
CREATE TABLE reges_message (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    operation   INTEGER REFERENCES reges_operation (id) ON DELETE CASCADE,
    received    TEXT NOT NULL,
    receipt     TEXT NOT NULL,
    success     INTEGER NOT NULL CHECK (success IN (0, 1)),
    description TEXT NOT NULL,
    reference   TEXT NOT NULL,
    UNIQUE (receipt, description, reference)
) STRICT;

-- The yellow cells of one payroll line: what the accountant wrote over, for that month.
CREATE TABLE rest_line_override (
    payroll     INTEGER NOT NULL REFERENCES payroll (id) ON DELETE CASCADE,
    employee    INTEGER NOT NULL REFERENCES employee (id),
    norm        INTEGER CHECK (norm BETWEEN 0 AND 8),
    hours       INTEGER CHECK (hours BETWEEN 0 AND 744),
    extras      INTEGER CHECK (extras >= 0),
    leave_hours INTEGER CHECK (leave_hours BETWEEN 0 AND 744),
    leave_pay   INTEGER CHECK (leave_pay >= 0),
    held_base   INTEGER CHECK (held_base >= 0),
    held        INTEGER CHECK (held >= 0),
    PRIMARY KEY (payroll, employee)
) STRICT, WITHOUT ROWID;

-- The base of an hour type of the user; without a row the setting of the company holds.
CREATE TABLE rest_hour_base (
    kind       INTEGER PRIMARY KEY REFERENCES hour_kind (id) ON DELETE CASCADE,
    on_bonuses INTEGER NOT NULL CHECK (on_bonuses IN (0, 1))
) STRICT;
