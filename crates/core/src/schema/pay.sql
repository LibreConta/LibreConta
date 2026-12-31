-- The hours of the three predefined types of a payroll line: the percentages typed on the
-- line (empty: that of the settings) and what each type pays.
CREATE TABLE payroll_overtime (
    payroll       INTEGER NOT NULL,
    employee      INTEGER NOT NULL,
    percent_1     INTEGER,
    percent_2     INTEGER,
    percent_night INTEGER,
    pay_1         INTEGER NOT NULL,
    pay_2         INTEGER NOT NULL,
    pay_night     INTEGER NOT NULL,
    PRIMARY KEY (payroll, employee),
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- The statements of the other persons that were booked in the note of a payroll. One that
-- was booked on its own has no row and does not follow the payroll.
CREATE TABLE payroll_income (
    payroll   INTEGER NOT NULL REFERENCES payroll (id) ON DELETE CASCADE,
    statement INTEGER NOT NULL UNIQUE REFERENCES income_payroll (id) ON DELETE CASCADE,
    PRIMARY KEY (payroll, statement)
) STRICT, WITHOUT ROWID;
