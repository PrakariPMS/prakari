use chrono::{Datelike, NaiveDate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relationship {
    SelfSubscriber,
    Spouse,
    Child,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub relationship: Relationship,
    pub subscriber_birth_date: Option<NaiveDate>,
    pub medicaid: bool,
    pub effective_from: NaiveDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    MedicaidLast,
    OwnPlanFirst,
    BirthdayRule,
    LongerCoverage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primary {
    First,
    Second,
}

fn primary_of(first_wins: bool) -> Primary {
    if first_wins {
        Primary::First
    } else {
        Primary::Second
    }
}

fn calendar_birthday(date: NaiveDate) -> (u32, u32) {
    (date.month(), date.day())
}

pub fn suggested_primary(first: &Candidate, second: &Candidate) -> Option<(Primary, Reason)> {
    if first.medicaid != second.medicaid {
        return Some((primary_of(second.medicaid), Reason::MedicaidLast));
    }
    let first_own = first.relationship == Relationship::SelfSubscriber;
    let second_own = second.relationship == Relationship::SelfSubscriber;
    if first_own != second_own {
        return Some((primary_of(first_own), Reason::OwnPlanFirst));
    }
    if first.relationship != Relationship::Child || second.relationship != Relationship::Child {
        return None;
    }
    let (Some(first_birth), Some(second_birth)) =
        (first.subscriber_birth_date, second.subscriber_birth_date)
    else {
        return None;
    };
    let first_birthday = calendar_birthday(first_birth);
    let second_birthday = calendar_birthday(second_birth);
    if first_birthday != second_birthday {
        return Some((
            primary_of(first_birthday < second_birthday),
            Reason::BirthdayRule,
        ));
    }
    if first.effective_from == second.effective_from {
        return None;
    }
    Some((
        primary_of(first.effective_from < second.effective_from),
        Reason::LongerCoverage,
    ))
}

#[cfg(test)]
mod tests {
    use super::{Candidate, Primary, Reason, Relationship, suggested_primary};
    use chrono::NaiveDate;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn coverage(
        relationship: Relationship,
        birth: Option<&str>,
        medicaid: bool,
        effective_from: &str,
    ) -> Candidate {
        Candidate {
            relationship,
            subscriber_birth_date: birth.map(date),
            medicaid,
            effective_from: date(effective_from),
        }
    }

    fn mother() -> Candidate {
        coverage(Relationship::Child, Some("1985-03-14"), false, "2020-01-01")
    }

    fn father() -> Candidate {
        coverage(Relationship::Child, Some("1979-08-02"), false, "2010-01-01")
    }

    fn december_first() -> Candidate {
        coverage(Relationship::Child, Some("1980-12-01"), false, "2010-01-01")
    }

    fn january_thirty_first() -> Candidate {
        coverage(Relationship::Child, Some("1990-01-31"), false, "2020-01-01")
    }

    fn may_twentieth() -> Candidate {
        coverage(Relationship::Child, Some("1980-05-20"), false, "2010-01-01")
    }

    fn may_third() -> Candidate {
        coverage(Relationship::Child, Some("1990-05-03"), false, "2020-01-01")
    }

    fn medicaid_child() -> Candidate {
        coverage(Relationship::Child, Some("1979-03-14"), true, "2010-01-01")
    }

    fn commercial_child() -> Candidate {
        coverage(Relationship::Child, Some("1985-08-02"), false, "2020-01-01")
    }

    fn medicaid_own() -> Candidate {
        coverage(
            Relationship::SelfSubscriber,
            Some("1979-03-14"),
            true,
            "2010-01-01",
        )
    }

    fn commercial_spouse() -> Candidate {
        coverage(
            Relationship::Spouse,
            Some("1985-08-02"),
            false,
            "2020-01-01",
        )
    }

    fn own_plan() -> Candidate {
        coverage(
            Relationship::SelfSubscriber,
            Some("1990-11-20"),
            false,
            "2022-06-01",
        )
    }

    fn spouse_plan() -> Candidate {
        coverage(
            Relationship::Spouse,
            Some("1970-01-15"),
            false,
            "2005-01-01",
        )
    }

    fn child_plan() -> Candidate {
        coverage(Relationship::Child, Some("1972-02-02"), false, "2006-04-04")
    }

    fn other_plan() -> Candidate {
        coverage(Relationship::Other, Some("1968-12-31"), false, "2001-08-08")
    }

    fn older_shorter() -> Candidate {
        coverage(Relationship::Child, Some("1975-06-15"), false, "2018-01-01")
    }

    fn younger_longer() -> Candidate {
        coverage(Relationship::Child, Some("1995-06-15"), false, "2009-05-01")
    }

    fn equal_start_older() -> Candidate {
        coverage(Relationship::Child, Some("1975-06-15"), false, "2014-02-02")
    }

    fn equal_start_younger() -> Candidate {
        coverage(Relationship::Child, Some("1995-06-15"), false, "2014-02-02")
    }

    fn other_side(primary: Primary) -> Primary {
        match primary {
            Primary::First => Primary::Second,
            Primary::Second => Primary::First,
        }
    }

    #[test]
    fn the_parent_whose_birthday_comes_earlier_in_the_year_is_primary_though_the_other_parent_is_older()
     {
        assert_eq!(
            suggested_primary(&mother(), &father()),
            Some((Primary::First, Reason::BirthdayRule))
        );
        assert_eq!(
            suggested_primary(&father(), &mother()),
            Some((Primary::Second, Reason::BirthdayRule))
        );
    }

    #[test]
    fn a_december_birthday_loses_to_a_january_one_and_day_breaks_a_tie_of_month() {
        assert_eq!(
            suggested_primary(&december_first(), &january_thirty_first()),
            Some((Primary::Second, Reason::BirthdayRule))
        );
        assert_eq!(
            suggested_primary(&january_thirty_first(), &december_first()),
            Some((Primary::First, Reason::BirthdayRule))
        );
        assert_eq!(
            suggested_primary(&may_twentieth(), &may_third()),
            Some((Primary::Second, Reason::BirthdayRule))
        );
        assert_eq!(
            suggested_primary(&may_third(), &may_twentieth()),
            Some((Primary::First, Reason::BirthdayRule))
        );
    }

    #[test]
    fn medicaid_is_last_even_with_the_earlier_birthday_and_even_as_the_patients_own_plan() {
        assert_eq!(
            suggested_primary(&medicaid_child(), &commercial_child()),
            Some((Primary::Second, Reason::MedicaidLast))
        );
        assert_eq!(
            suggested_primary(&commercial_child(), &medicaid_child()),
            Some((Primary::First, Reason::MedicaidLast))
        );
        assert_eq!(
            suggested_primary(&medicaid_own(), &commercial_spouse()),
            Some((Primary::Second, Reason::MedicaidLast))
        );
        assert_eq!(
            suggested_primary(&commercial_spouse(), &medicaid_own()),
            Some((Primary::First, Reason::MedicaidLast))
        );
    }

    #[test]
    fn the_patients_own_plan_comes_before_a_plan_that_covers_them_as_a_spouse_or_child() {
        assert_eq!(
            suggested_primary(&own_plan(), &spouse_plan()),
            Some((Primary::First, Reason::OwnPlanFirst))
        );
        assert_eq!(
            suggested_primary(&spouse_plan(), &own_plan()),
            Some((Primary::Second, Reason::OwnPlanFirst))
        );
        assert_eq!(
            suggested_primary(&own_plan(), &child_plan()),
            Some((Primary::First, Reason::OwnPlanFirst))
        );
        assert_eq!(
            suggested_primary(&child_plan(), &own_plan()),
            Some((Primary::Second, Reason::OwnPlanFirst))
        );
        assert_eq!(
            suggested_primary(&own_plan(), &other_plan()),
            Some((Primary::First, Reason::OwnPlanFirst))
        );
        assert_eq!(
            suggested_primary(&other_plan(), &own_plan()),
            Some((Primary::Second, Reason::OwnPlanFirst))
        );
    }

    #[test]
    fn equal_birthdays_fall_to_the_plan_in_force_longer_and_equal_starts_give_no_suggestion() {
        assert_eq!(
            suggested_primary(&older_shorter(), &younger_longer()),
            Some((Primary::Second, Reason::LongerCoverage))
        );
        assert_eq!(
            suggested_primary(&younger_longer(), &older_shorter()),
            Some((Primary::First, Reason::LongerCoverage))
        );
        assert_eq!(
            suggested_primary(&equal_start_older(), &equal_start_younger()),
            None
        );
        assert_eq!(
            suggested_primary(&equal_start_younger(), &equal_start_older()),
            None
        );
    }

    #[test]
    fn a_missing_birth_date_two_own_plans_two_medicaid_plans_and_spouse_or_other_pairs_give_no_suggestion()
     {
        let known = coverage(Relationship::Child, Some("1985-03-14"), false, "2024-01-01");
        let missing = coverage(Relationship::Child, None, false, "2001-01-01");
        let missing_later = coverage(Relationship::Child, None, false, "2024-01-01");
        let own_earlier = coverage(
            Relationship::SelfSubscriber,
            Some("1970-01-15"),
            false,
            "2005-01-01",
        );
        let own_later = coverage(
            Relationship::SelfSubscriber,
            Some("1990-11-20"),
            false,
            "2022-06-01",
        );
        let medicaid_spouse =
            coverage(Relationship::Spouse, Some("1985-03-14"), true, "2010-01-01");
        let medicaid_child = coverage(Relationship::Child, Some("1979-08-02"), true, "2024-05-01");
        let spouse_march = coverage(
            Relationship::Spouse,
            Some("1985-03-14"),
            false,
            "2010-01-01",
        );
        let spouse_august = coverage(
            Relationship::Spouse,
            Some("1979-08-02"),
            false,
            "2020-01-01",
        );
        let other_january = coverage(Relationship::Other, Some("1990-01-31"), false, "2008-03-01");
        let other_december = coverage(Relationship::Other, Some("1980-12-01"), false, "2021-09-01");
        let child_march = coverage(Relationship::Child, Some("1985-03-14"), false, "2010-01-01");
        let pairs = [
            (known, missing),
            (missing, missing_later),
            (own_earlier, own_later),
            (medicaid_spouse, medicaid_child),
            (spouse_march, spouse_august),
            (other_january, other_december),
            (spouse_march, other_january),
            (child_march, spouse_august),
            (child_march, other_december),
        ];
        for (first, second) in pairs {
            assert_eq!(suggested_primary(&first, &second), None);
            assert_eq!(suggested_primary(&second, &first), None);
        }
    }

    #[test]
    fn both_medicaid_plans_fall_through_to_own_plan_birthday_and_longer_coverage() {
        let medicaid_mother = coverage(Relationship::Child, Some("1985-03-14"), true, "2020-01-01");
        let medicaid_father = coverage(Relationship::Child, Some("1979-08-02"), true, "2010-01-01");
        assert_eq!(
            suggested_primary(&medicaid_mother, &medicaid_father),
            Some((Primary::First, Reason::BirthdayRule))
        );
        assert_eq!(
            suggested_primary(&medicaid_father, &medicaid_mother),
            Some((Primary::Second, Reason::BirthdayRule))
        );
        let medicaid_self = coverage(
            Relationship::SelfSubscriber,
            Some("1990-11-20"),
            true,
            "2022-06-01",
        );
        let medicaid_spouse =
            coverage(Relationship::Spouse, Some("1970-01-15"), true, "2005-01-01");
        assert_eq!(
            suggested_primary(&medicaid_self, &medicaid_spouse),
            Some((Primary::First, Reason::OwnPlanFirst))
        );
        assert_eq!(
            suggested_primary(&medicaid_spouse, &medicaid_self),
            Some((Primary::Second, Reason::OwnPlanFirst))
        );
        let older = coverage(Relationship::Child, Some("1975-06-15"), true, "2018-01-01");
        let younger = coverage(Relationship::Child, Some("1995-06-15"), true, "2009-05-01");
        assert_eq!(
            suggested_primary(&older, &younger),
            Some((Primary::Second, Reason::LongerCoverage))
        );
        assert_eq!(
            suggested_primary(&younger, &older),
            Some((Primary::First, Reason::LongerCoverage))
        );
        let tied_older = coverage(Relationship::Child, Some("1975-06-15"), true, "2014-02-02");
        let tied_younger = coverage(Relationship::Child, Some("1995-06-15"), true, "2014-02-02");
        assert_eq!(suggested_primary(&tied_older, &tied_younger), None);
        assert_eq!(suggested_primary(&tied_younger, &tied_older), None);
    }

    #[test]
    fn swapping_the_plans_swaps_the_answer_and_keeps_the_reason() {
        let deciding = [
            (mother(), father(), Primary::First, Reason::BirthdayRule),
            (
                december_first(),
                january_thirty_first(),
                Primary::Second,
                Reason::BirthdayRule,
            ),
            (
                may_twentieth(),
                may_third(),
                Primary::Second,
                Reason::BirthdayRule,
            ),
            (
                medicaid_child(),
                commercial_child(),
                Primary::Second,
                Reason::MedicaidLast,
            ),
            (
                medicaid_own(),
                commercial_spouse(),
                Primary::Second,
                Reason::MedicaidLast,
            ),
            (
                own_plan(),
                spouse_plan(),
                Primary::First,
                Reason::OwnPlanFirst,
            ),
            (
                own_plan(),
                child_plan(),
                Primary::First,
                Reason::OwnPlanFirst,
            ),
            (
                own_plan(),
                other_plan(),
                Primary::First,
                Reason::OwnPlanFirst,
            ),
            (
                older_shorter(),
                younger_longer(),
                Primary::Second,
                Reason::LongerCoverage,
            ),
        ];
        for (first, second, primary, reason) in deciding {
            assert_eq!(suggested_primary(&first, &second), Some((primary, reason)));
            assert_eq!(
                suggested_primary(&second, &first),
                Some((other_side(primary), reason))
            );
        }
    }
}
