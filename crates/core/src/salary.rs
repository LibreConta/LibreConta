//! The tax rules of salaries (Cod fiscal art. 77, 146, 156, 168, 220^3) and the working
//! calendar (Codul muncii art. 139). Payroll amounts are whole lei.

use chrono::{Datelike, Days, NaiveDate, Weekday};

use crate::decimal::divide;
use crate::money::Money;
use crate::{Error, Result};

pub(crate) const CAS_PERCENT: i64 = 25;
pub(crate) const CASS_PERCENT: i64 = 10;
const TAX_PERCENT: i64 = 10;
/// Ten-thousandths: 2.25%.
const CAM_RATE: i64 = 225;
/// The basic deduction ends this far above the minimum wage.
const DEDUCTION_BAND: i64 = 2_000;

/// `amount * numerator / denominator` in whole lei, rounded half up.
pub(crate) fn share(amount: Money, numerator: i64, denominator: i64) -> Result<Money> {
    let value = divide(
        i128::from(amount.bani()) * i128::from(numerator),
        i128::from(denominator) * 100,
    );
    i64::try_from(value * 100)
        .map(Money::from_bani)
        .map_err(|_| Error::TooLarge)
}

/// What the rules need to know about the income of one person in one month.
#[derive(Debug, Clone, Copy, Default)]
pub struct Income {
    /// All of the gross income, with meal vouchers. It chooses the basic deduction.
    pub gross: Money,
    pub cas_base: Money,
    pub cass_base: Money,
    pub taxable: Money,
    /// The minimum wage in force in the month.
    pub minimum: Money,
    /// The deduction is given only at the main job.
    pub main_job: bool,
    pub taxed: bool,
    pub dependants: u32,
    pub under_26: bool,
    /// Children under 18 who go to school.
    pub pupils: u32,
    /// Retentions that lower the taxable base.
    pub relief: Money,
    /// Contributions due on income that is not taxed. They do not lower the taxable one.
    pub exempt_contributions: Money,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Taxes {
    pub cas: Money,
    pub cass: Money,
    pub net_income: Money,
    pub deduction: Money,
    pub base: Money,
    pub tax: Money,
}

/// The personal deduction of Cod fiscal art. 77, before the limit of the net income.
pub fn deduction(income: &Income) -> Result<Money> {
    if !income.main_job {
        return Ok(Money::ZERO);
    }
    let lei = |value: i64| Money::from_bani(value * 100);
    let low = income.gross <= income.minimum + lei(DEDUCTION_BAND);
    let mut total = Money::ZERO;
    if low {
        // Thousandths of the minimum wage, half a point less for each started 50 lei.
        let start: i64 = [200, 250, 300, 350, 450][income.dependants.min(4) as usize];
        let above = (income.gross - income.minimum).max(Money::ZERO).bani();
        let steps = (above + 4_999) / 5_000;
        total += share(income.minimum, start - 5 * steps, 1_000)?;
        if income.under_26 {
            total += share(income.minimum, 15, 100)?;
        }
    }
    Ok(total + lei(100 * i64::from(income.pupils)))
}

pub fn taxes(income: &Income) -> Result<Taxes> {
    let cas = share(income.cas_base, CAS_PERCENT, 100)?;
    let cass = share(income.cass_base, CASS_PERCENT, 100)?;
    let net_income = (income.taxable - cas - cass + income.exempt_contributions).max(Money::ZERO);
    if !income.taxed {
        return Ok(Taxes {
            cas,
            cass,
            net_income,
            ..Taxes::default()
        });
    }
    let deduction = deduction(income)?.min(net_income);
    let base = (net_income - deduction - income.relief).max(Money::ZERO);
    Ok(Taxes {
        cas,
        cass,
        net_income,
        deduction,
        base,
        tax: share(base, TAX_PERCENT, 100)?,
    })
}

/// The individual contribution to the pension on an amount.
pub(crate) fn cas(base: Money) -> Result<Money> {
    share(base, CAS_PERCENT, 100)
}

/// The employer's contribution on the gross pay of all employees together.
pub fn cam(base: Money) -> Result<Money> {
    share(base, CAM_RATE, 10_000)
}

/// The CAS that the employer owes for work in hard and in special conditions (art. 138 b) and
/// c), art. 146 (7)): 4% and 8% of the CAS bases of all these employees together, each
/// rounded once, as declaration 112 does.
pub(crate) fn employer_cas(hard: Money, special: Money) -> Result<(Money, Money)> {
    Ok((share(hard, 4, 100)?, share(special, 8, 100)?))
}

/// The days worked of a payroll line as declaration 112 counts them: the hours worked and
/// of annual leave in days of the norm. A day with an indemnity of medical leave is not one
/// of them, also when the person works on it (codes 10 and 11).
pub(crate) fn declared_days(hours: u32, norm: u32, month_days: i64, indemnified: u32) -> i64 {
    (i64::from(hours) / i64::from(norm.max(1)))
        .min(month_days - i64::from(indemnified))
        .max(0)
}

/// What the employer adds so that a contribution is not below the one of the minimum base
/// (art. 146 alin. (5^6) and 168 alin. (6^1)): the minimum base and the amount, both zero
/// when the base of the person is not under it.
pub(crate) fn top_up(
    minimum_base: Money,
    base: Money,
    paid: Money,
    percent: i64,
) -> Result<(Money, Money)> {
    if base <= Money::ZERO || base >= minimum_base {
        return Ok((Money::ZERO, Money::ZERO));
    }
    let amount = (share(minimum_base, percent, 100)? - paid).max(Money::ZERO);
    Ok((minimum_base, amount))
}

/// The Orthodox Easter Sunday, for the years 1900 to 2099.
fn easter(year: i32) -> Option<NaiveDate> {
    let (a, b, c) = (year % 4, year % 7, year % 19);
    let d = (19 * c + 15) % 30;
    let e = (2 * a + 4 * b - d + 34) % 7;
    let march = u32::try_from(d + e + 114).ok()?;
    // The Julian date, 13 days behind.
    NaiveDate::from_ymd_opt(year, march / 31, march % 31 + 1)?.checked_add_days(Days::new(13))
}

/// The days off of Codul muncii art. 139.
pub fn legal_holidays(year: i32) -> Vec<(NaiveDate, &'static str)> {
    let fixed = [
        (1, 1, "Anul Nou"),
        (1, 2, "Anul Nou"),
        (1, 6, "Botezul Domnului"),
        (1, 7, "Sfântul Ioan Botezătorul"),
        (1, 24, "Unirea Principatelor Române"),
        (5, 1, "Ziua Muncii"),
        (6, 1, "Ziua Copilului"),
        (8, 15, "Adormirea Maicii Domnului"),
        (11, 30, "Sfântul Andrei"),
        (12, 1, "Ziua Națională"),
        (12, 25, "Crăciunul"),
        (12, 26, "Crăciunul"),
    ];
    let mut days: Vec<(NaiveDate, &str)> = fixed
        .into_iter()
        .filter_map(|(m, d, name)| Some((NaiveDate::from_ymd_opt(year, m, d)?, name)))
        .collect();
    if let Some(easter) = easter(year) {
        // Good Friday, both days of Easter and both days of Pentecost.
        let movable = [
            (-2, "Vinerea Mare"),
            (0, "Paștele"),
            (1, "Paștele"),
            (49, "Rusaliile"),
            (50, "Rusaliile"),
        ];
        days.extend(movable.into_iter().filter_map(|(offset, name)| {
            let day = easter.checked_add_signed(chrono::Duration::days(offset))?;
            Some((day, name))
        }));
    }
    days.sort();
    days.dedup_by_key(|(day, _)| *day);
    days
}

pub(crate) fn is_weekend(day: NaiveDate) -> bool {
    matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
}

/// The birth date inside a personal code. Empty when the code does not give one.
pub(crate) fn birth_date(cnp: &str, today: NaiveDate) -> Option<NaiveDate> {
    if cnp.len() != 13 || !cnp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = |from: usize| cnp[from..from + 2].parse::<u32>().ok();
    let short = i32::try_from(number(1)?).ok()?;
    let year = match cnp.as_bytes()[0] {
        b'1' | b'2' => 1900 + short,
        b'3' | b'4' => 1800 + short,
        b'5' | b'6' => 2000 + short,
        // Residents and foreigners: the century that does not put the birth ahead.
        _ if 2000 + short <= today.year() => 2000 + short,
        _ => 1900 + short,
    };
    NaiveDate::from_ymd_opt(year, number(3)?, number(5)?)
}

/// Full years on a date.
pub(crate) fn age(born: NaiveDate, on: NaiveDate) -> u32 {
    on.years_since(born).unwrap_or(0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn lei(value: i64) -> Money {
        Money::from_bani(value * 100)
    }

    fn income(gross: i64, dependants: u32) -> Income {
        Income {
            gross: lei(gross),
            minimum: lei(4_050),
            main_job: true,
            dependants,
            ..Income::default()
        }
    }

    #[test]
    fn deduction_follows_the_table_of_art_77() {
        for (gross, dependants, expected) in [
            (3_000, 0, 810),
            (4_050, 0, 810),
            (4_051, 0, 790),
            (4_100, 0, 790),
            (4_101, 0, 770),
            (6_050, 0, 0),
            (6_051, 0, 0),
            (4_050, 1, 1_013),
            (4_050, 4, 1_823),
            (4_050, 7, 1_823),
            (6_050, 4, 1_013),
            (6_051, 4, 0),
        ] {
            let got = deduction(&income(gross, dependants)).unwrap();
            assert_eq!(got, lei(expected), "{gross} with {dependants}");
        }
    }

    #[test]
    fn supplements_for_the_young_and_for_pupils() {
        let young = Income {
            under_26: true,
            pupils: 2,
            ..income(4_050, 0)
        };
        assert_eq!(deduction(&young).unwrap(), lei(810 + 608 + 200));
        // Above the band only the pupils still count.
        let high = Income {
            gross: lei(9_000),
            ..young
        };
        assert_eq!(deduction(&high).unwrap(), lei(200));
        let second_job = Income {
            main_job: false,
            ..young
        };
        assert_eq!(deduction(&second_job).unwrap(), Money::ZERO);
    }

    #[test]
    fn calendar_of_2026() {
        let days: Vec<String> = legal_holidays(2026)
            .iter()
            .map(|(d, _)| d.format("%m-%d").to_string())
            .collect();
        // 1 June is also the second day of Pentecost.
        assert_eq!(
            days,
            [
                "01-01", "01-02", "01-06", "01-07", "01-24", "04-10", "04-12", "04-13", "05-01",
                "05-31", "06-01", "08-15", "11-30", "12-01", "12-25", "12-26"
            ]
        );
    }

    #[test]
    fn age_from_the_personal_code() {
        let today: NaiveDate = "2026-02-01".parse().unwrap();
        let born = birth_date("5000229010015", today).unwrap();
        assert_eq!(born.to_string(), "2000-02-29");
        assert_eq!(age(born, today), 25);
        assert_eq!(birth_date("123", today), None);
    }
}
