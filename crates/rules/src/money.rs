use alloc::string::{String, ToString};
use alloc::vec::Vec;

const PERCENT_DIVISOR: i64 = 100;
const HALF_A_CENT_IN_PERCENT_CENTS: i64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Unknown,
    Unlimited,
    Amount(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coinsurance {
    Unknown,
    Percent(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    pub deductible: Limit,
    pub coinsurance: Coinsurance,
    pub annual_max: Limit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Used {
    pub deductible_cents: i64,
    pub maximum_cents: i64,
}

pub const COVERAGE_CATEGORIES: &[&str] = &[
    "diagnostic",
    "xray",
    "preventive",
    "restorative",
    "crowns",
    "endodontics",
    "periodontics",
    "prosthodontics",
    "oral_surgery",
    "orthodontics",
    "adjunctive",
    "implants",
];

pub fn cdt_coverage_category(code: &str) -> Option<&'static str> {
    let bytes = code.as_bytes();
    if bytes.len() != 5 || !bytes[0].eq_ignore_ascii_case(&b'D') {
        return None;
    }
    let num: u16 = code[1..].parse().ok()?;
    match num {
        200..=399 => Some("xray"),
        100..=999 => Some("diagnostic"),
        1000..=1999 => Some("preventive"),
        2710..=2799 => Some("crowns"),
        2000..=2999 => Some("restorative"),
        3000..=3999 => Some("endodontics"),
        4000..=4999 => Some("periodontics"),
        6000..=6199 => Some("implants"),
        5000..=6999 => Some("prosthodontics"),
        7000..=7999 => Some("oral_surgery"),
        8000..=8999 => Some("orthodontics"),
        9000..=9999 => Some("adjunctive"),
        _ => None,
    }
}

pub fn coverage_category_fallback(category: &str) -> Option<&'static str> {
    match category {
        "xray" => Some("diagnostic"),
        "crowns" => Some("restorative"),
        "implants" => Some("prosthodontics"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub fee_cents: i64,
    pub allowed_cents: i64,
    pub in_network: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRule {
    pub line: Line,
    pub coinsurance: Coinsurance,
    pub deductible_applies: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    pub writeoff_cents: i64,
    pub deductible_cents: i64,
    pub payer_cents: Option<(i64, i64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PayerAmounts {
    pub writeoff_cents: i64,
    pub insurer_cents: i64,
    pub patient_cents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownReason {
    NoCoverage,
    TermsUnknown,
    NoFee,
    NoAllowedFee,
    SecondPayer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrequencyLimitFacts {
    pub carrier: String,
    pub category: String,
    pub max_count: i64,
    pub window_months: i64,
    pub same_tooth: bool,
    pub last_on: String,
    pub last_tooth: Option<String>,
}

impl FrequencyLimitFacts {
    fn note(&self) -> String {
        let same_tooth = if self.same_tooth {
            " on the same tooth"
        } else {
            ""
        };
        let last_tooth = self
            .last_tooth
            .as_deref()
            .map_or(String::new(), |tooth| alloc::format!(" on #{tooth}"));
        alloc::format!(
            "{} pays for {}{} {} in {} months. The last{} was {}, so no insurance payment is expected and the full fee is the patient's. The payer's EOB decides.",
            self.carrier,
            service_phrase(&self.category),
            same_tooth,
            times_phrase(self.max_count),
            self.window_months,
            last_tooth,
            self.last_on
        )
    }
}

fn service_phrase(category: &str) -> &str {
    match category {
        "crown" => "a crown",
        "exam" => "an exam",
        "xray" => "an x-ray",
        "prophy" => "a cleaning",
        "fluoride" => "a fluoride treatment",
        "perio" => "periodontal treatment",
        "limited_exam" => "a limited exam",
        "pa" => "a periapical x-ray",
        other => other,
    }
}

fn times_phrase(count: i64) -> String {
    match count {
        1 => "once".to_string(),
        2 => "twice".to_string(),
        count => alloc::format!("{count} times"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Basis {
    Estimate,
    EstimateInBenefitYear {
        year_start: String,
    },
    OutOfNetworkEstimate,
    OutOfNetworkEstimateInBenefitYear {
        year_start: String,
    },
    Dhmo,
    FrequencyLimit(FrequencyLimitFacts),
    FromEob {
        carrier: String,
        second_payer_open: bool,
        line_open: bool,
    },
    SelfPay,
    Unknown(UnknownReason),
}

impl Basis {
    pub fn kind(&self) -> &'static str {
        match self {
            Basis::Estimate
            | Basis::EstimateInBenefitYear { .. }
            | Basis::OutOfNetworkEstimate
            | Basis::OutOfNetworkEstimateInBenefitYear { .. } => "estimate",
            Basis::Dhmo => "dhmo",
            Basis::FrequencyLimit(_) => "frequency_limit",
            Basis::FromEob { .. } => "from_eob",
            Basis::SelfPay => "self_pay",
            Basis::Unknown(_) => "unknown",
        }
    }

    pub fn note(&self) -> String {
        match self {
            Basis::Estimate => {
                "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year. The payer's EOB decides."
            }
            Basis::EstimateInBenefitYear { year_start } => {
                return alloc::format!(
                    "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from {year_start}. The payer's EOB decides."
                );
            }
            Basis::OutOfNetworkEstimate => {
                "Out of network: no contractual write-off; figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year. The payer's EOB decides."
            }
            Basis::OutOfNetworkEstimateInBenefitYear { year_start } => {
                return alloc::format!(
                    "Out of network: no contractual write-off; figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from {year_start}. The payer's EOB decides."
                );
            }
            Basis::Dhmo => {
                "DHMO fee schedule: covered procedures are paid under the monthly capitation, with only the patient copay due."
            }
            Basis::FrequencyLimit(facts) => return facts.note(),
            Basis::FromEob {
                carrier,
                second_payer_open,
                line_open,
            } => {
                let still_open = match (line_open, second_payer_open) {
                    (false, false) => "",
                    (true, false) => "; part of this line is still open",
                    (false, true) => "; a second payer is still open",
                    (true, true) => {
                        "; part of this line and a second payer are still open"
                    }
                };
                return alloc::format!("From the {carrier} EOB{still_open}.");
            }
            Basis::Unknown(UnknownReason::TermsUnknown) => {
                "The plan's deductible, coinsurance or annual max is not on file."
            }
            Basis::Unknown(UnknownReason::NoCoverage) => "No coverage on file for this date.",
            Basis::Unknown(UnknownReason::NoFee) => {
                "No fee for this code in the fee schedule in use."
            }
            Basis::Unknown(UnknownReason::NoAllowedFee) => {
                "The plan's allowed-fee schedule has no fee for this code."
            }
            Basis::Unknown(UnknownReason::SecondPayer) => {
                "A second payer's share is not figured; no coordination method is on file."
            }
            Basis::SelfPay => {
                "No insurance coverage on file for this date; full fee is the patient's."
            }
        }
        .to_string()
    }
}

struct Remaining {
    deductible_cents: Option<i64>,
    maximum_cents: i64,
}

impl Remaining {
    fn start(terms: &Terms, used: Used) -> Option<Remaining> {
        let deductible_cents = match terms.deductible {
            Limit::Amount(cents) => Some((cents - used.deductible_cents).max(0)),
            Limit::Unlimited => None,
            Limit::Unknown => return None,
        };
        let maximum_cents = match terms.annual_max {
            Limit::Amount(cents) => (cents - used.maximum_cents).max(0),
            Limit::Unlimited => i64::MAX,
            Limit::Unknown => return None,
        };
        Some(Remaining {
            deductible_cents,
            maximum_cents,
        })
    }

    fn take(
        &mut self,
        covered_cents: i64,
        percent: i64,
        deductible_applies: bool,
    ) -> (i64, i64) {
        let deductible_cents = if deductible_applies {
            let Some(left) = self.deductible_cents.as_mut() else {
                return (0, 0);
            };
            let applied = (*left).min(covered_cents);
            *left -= applied;
            applied
        } else {
            0
        };
        let share_cents = ((covered_cents - deductible_cents) * percent
            + HALF_A_CENT_IN_PERCENT_CENTS)
            / PERCENT_DIVISOR;
        let insurer_cents = share_cents.min(self.maximum_cents);
        self.maximum_cents -= insurer_cents;
        (deductible_cents, insurer_cents)
    }
}

fn split_line_rule(rule: LineRule, remaining: Option<&mut Remaining>) -> Split {
    let line = rule.line;
    let covered_cents = line.allowed_cents.min(line.fee_cents);
    let writeoff_cents = if line.in_network {
        line.fee_cents - covered_cents
    } else {
        0
    };
    let responsibility_cents = if line.in_network {
        covered_cents
    } else {
        line.fee_cents
    };
    if responsibility_cents == 0 && writeoff_cents == 0 {
        return Split {
            writeoff_cents: 0,
            deductible_cents: 0,
            payer_cents: Some((0, 0)),
        };
    }
    let (Some(remaining), Coinsurance::Percent(percent)) = (remaining, rule.coinsurance) else {
        return Split {
            writeoff_cents,
            deductible_cents: 0,
            payer_cents: None,
        };
    };
    let (deductible_cents, insurer_cents) =
        remaining.take(covered_cents, percent, rule.deductible_applies);
    Split {
        writeoff_cents,
        deductible_cents,
        payer_cents: Some((insurer_cents, responsibility_cents - insurer_cents)),
    }
}

pub fn share_lines(lines: &[LineRule], terms: &Terms, used: Used) -> Vec<Split> {
    let mut remaining = Remaining::start(terms, used);
    lines
        .iter()
        .map(|rule| split_line_rule(*rule, remaining.as_mut()))
        .collect()
}

pub fn share(lines: &[Line], terms: &Terms, used: Used) -> Vec<Split> {
    let rules: Vec<LineRule> = lines
        .iter()
        .map(|line| LineRule {
            line: *line,
            coinsurance: terms.coinsurance,
            deductible_applies: true,
        })
        .collect();
    share_lines(&rules, terms, used)
}

pub fn split(line: Line, terms: &Terms) -> Split {
    split_line_rule(
        LineRule {
            line,
            coinsurance: terms.coinsurance,
            deductible_applies: true,
        },
        Remaining::start(terms, Used::default()).as_mut(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: Line = Line {
        fee_cents: 145_000,
        allowed_cents: 118_000,
        in_network: true,
    };

    fn insurer_cents(splits: &[Split]) -> Vec<Option<i64>> {
        splits
            .iter()
            .map(|split| split.payer_cents.map(|(insurer_cents, _)| insurer_cents))
            .collect()
    }

    #[test]
    fn amounts_already_used_reduce_the_deductible_and_the_maximum_left() {
        let terms = Terms {
            deductible: Limit::Amount(5_000),
            coinsurance: Coinsurance::Percent(50),
            annual_max: Limit::Amount(60_000),
        };
        let used = Used {
            deductible_cents: 3_000,
            maximum_cents: 58_000,
        };
        let splits = share(&[LINE, LINE], &terms, used);
        assert_eq!(insurer_cents(&splits), [Some(2_000), Some(0)]);
        assert_eq!(
            splits
                .iter()
                .map(|split| split.deductible_cents)
                .collect::<Vec<_>>(),
            [2_000, 0]
        );
        let nothing_used = share(&[LINE, LINE], &terms, Used::default());
        assert_eq!(insurer_cents(&nothing_used), [Some(56_500), Some(3_500)]);
        assert_eq!(
            nothing_used
                .iter()
                .map(|split| split.deductible_cents)
                .collect::<Vec<_>>(),
            [5_000, 0]
        );
    }

    #[test]
    fn basis_kind_and_note_name_the_estimate_and_each_unknown_reason() {
        let estimate = Basis::Estimate;
        assert_eq!(estimate.kind(), "estimate");
        assert_eq!(
            estimate.note(),
            "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year. The payer's EOB decides."
        );
        let reasons = [
            (
                UnknownReason::NoCoverage,
                "No coverage on file for this date.",
            ),
            (
                UnknownReason::TermsUnknown,
                "The plan's deductible, coinsurance or annual max is not on file.",
            ),
            (
                UnknownReason::NoFee,
                "No fee for this code in the fee schedule in use.",
            ),
            (
                UnknownReason::NoAllowedFee,
                "The plan's allowed-fee schedule has no fee for this code.",
            ),
        ];
        for (reason, note) in reasons {
            let basis = Basis::Unknown(reason);
            assert_eq!(basis.kind(), "unknown");
            assert_eq!(basis.note(), note);
            assert_ne!(basis.note(), estimate.note());
        }
    }

    #[test]
    fn from_eob_basis_names_the_carrier_and_whether_a_second_payer_is_open() {
        let closed = Basis::FromEob {
            carrier: "Delta".to_string(),
            second_payer_open: false,
            line_open: false,
        };
        let open = Basis::FromEob {
            carrier: "Aetna".to_string(),
            second_payer_open: true,
            line_open: false,
        };
        assert_eq!(closed.kind(), "from_eob");
        assert_eq!(open.kind(), "from_eob");
        assert_eq!(closed.note(), "From the Delta EOB.");
        assert_eq!(
            open.note(),
            "From the Aetna EOB; a second payer is still open."
        );
    }

    #[test]
    fn share_lines_applies_category_rates_deductible_waivers_and_unknown_category() {
        let terms = Terms {
            deductible: Limit::Amount(5_000),
            coinsurance: Coinsurance::Unknown,
            annual_max: Limit::Amount(100_000),
        };
        let preventive = LineRule {
            line: Line {
                fee_cents: 6_000,
                allowed_cents: 6_000,
                in_network: true,
            },
            coinsurance: Coinsurance::Percent(100),
            deductible_applies: false,
        };
        let restorative = LineRule {
            line: Line {
                fee_cents: 10_000,
                allowed_cents: 7_000,
                in_network: true,
            },
            coinsurance: Coinsurance::Percent(80),
            deductible_applies: true,
        };
        let crown = LineRule {
            line: Line {
                fee_cents: 3_333,
                allowed_cents: 3_333,
                in_network: true,
            },
            coinsurance: Coinsurance::Percent(50),
            deductible_applies: true,
        };
        let unmapped = LineRule {
            line: Line {
                fee_cents: 4_000,
                allowed_cents: 4_000,
                in_network: true,
            },
            coinsurance: Coinsurance::Unknown,
            deductible_applies: true,
        };
        let splits = share_lines(&[preventive, restorative, crown, unmapped], &terms, Used::default());
        // Preventive: 100% covered, deductible skipped -> insurer 6000, patient 0
        assert_eq!(splits[0].deductible_cents, 0);
        assert_eq!(splits[0].payer_cents, Some((6_000, 0)));
        // Restorative: 5000 deductible, remaining 2000 at 80% -> insurer 1600, patient 5400
        assert_eq!(splits[1].writeoff_cents, 3_000);
        assert_eq!(splits[1].deductible_cents, 5_000);
        assert_eq!(splits[1].payer_cents, Some((1_600, 5_400)));
        // Crown: uneven 33.33 at 50% -> insurer 1667, patient 1666
        assert_eq!(splits[2].deductible_cents, 0);
        assert_eq!(splits[2].payer_cents, Some((1_667, 1_666)));
        // Unmapped category with unknown fallback -> None
        assert_eq!(splits[3].payer_cents, None);
    }

    #[test]
    fn self_pay_basis_has_self_pay_kind_and_note() {
        let basis = Basis::SelfPay;
        assert_eq!(basis.kind(), "self_pay");
        assert_eq!(
            basis.note(),
            "No insurance coverage on file for this date; full fee is the patient's."
        );
    }

    #[test]
    fn zero_fee_line_splits_to_zero_even_when_coinsurance_or_terms_are_unknown() {
        let zero_line = LineRule {
            line: Line {
                fee_cents: 0,
                allowed_cents: 0,
                in_network: true,
            },
            coinsurance: Coinsurance::Unknown,
            deductible_applies: true,
        };
        let known_limits = Terms {
            deductible: Limit::Amount(5_000),
            coinsurance: Coinsurance::Unknown,
            annual_max: Limit::Unlimited,
        };
        let unknown_limits = Terms {
            deductible: Limit::Unknown,
            coinsurance: Coinsurance::Unknown,
            annual_max: Limit::Unknown,
        };
        let expected_zero = Split {
            writeoff_cents: 0,
            deductible_cents: 0,
            payer_cents: Some((0, 0)),
        };
        assert_eq!(split_line_rule(zero_line, None), expected_zero);
        assert_eq!(
            share_lines(&[zero_line], &known_limits, Used::default()),
            vec![expected_zero]
        );
        assert_eq!(
            share_lines(&[zero_line], &unknown_limits, Used::default()),
            vec![expected_zero]
        );

        let nonzero_unknown = LineRule {
            line: Line {
                fee_cents: 4_000,
                allowed_cents: 4_000,
                in_network: true,
            },
            coinsurance: Coinsurance::Unknown,
            deductible_applies: true,
        };
        let mixed = share_lines(&[zero_line, nonzero_unknown], &known_limits, Used::default());
        assert_eq!(mixed[0], expected_zero);
        assert_eq!(mixed[1].payer_cents, None);
    }
}
