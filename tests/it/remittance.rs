use crate::common::samples::{CROWN, MIXED, PREDETERMINATION, body, text, x12};
use chrono::NaiveDate;
use prakari::remittance::{
    PaymentMethod, ProviderAdjustment, RemittanceError, RemittanceLine, parse,
};

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

type LineView = (
    String,
    String,
    i64,
    i64,
    Option<i64>,
    Option<NaiveDate>,
    Vec<(String, i64)>,
);

fn line_view(line: &RemittanceLine) -> LineView {
    (
        line.code.clone(),
        line.submitted_code.clone(),
        line.charge_cents,
        line.paid_cents,
        line.allowed_cents,
        line.service_date,
        line.adjustments
            .iter()
            .map(|adjustment| (adjustment.code(), adjustment.amount_cents))
            .collect(),
    )
}

fn line(
    code: &str,
    charge: i64,
    paid: i64,
    allowed: Option<i64>,
    service: Option<NaiveDate>,
    adjustments: &[(&str, i64)],
) -> LineView {
    (
        code.to_string(),
        code.to_string(),
        charge,
        paid,
        allowed,
        service,
        adjustments
            .iter()
            .map(|(code, cents)| (code.to_string(), *cents))
            .collect(),
    )
}

fn refused(text: &str) -> RemittanceError {
    parse(text).unwrap_err()
}

fn replaced(sample: &[&str], from: &str, to: &str) -> String {
    let whole = text(sample, "\n");
    assert_eq!(whole.matches(from).count(), 1, "{from}");
    whole.replacen(from, to, 1)
}

fn swap(lines: &mut [String], from: &str, to: &str) {
    let found = lines
        .iter_mut()
        .find(|line| line.starts_with(from))
        .unwrap();
    *found = to.to_string();
}

#[test]
fn the_crown_remittance_parses_to_the_payment_the_claim_and_both_lines_with_their_adjustments() {
    let parsed = parse(&text(CROWN, "\n")).unwrap();
    assert_eq!(parsed.len(), 1);
    let remittance = &parsed[0];
    assert_eq!(
        (
            remittance.handling.as_str(),
            remittance.total_cents,
            remittance.method,
            remittance.paid_on,
            remittance.trace.as_str(),
            remittance.payer_id.as_str(),
            remittance.payer_name.as_str(),
            remittance.payer_code.as_str(),
            remittance.payee_name.as_str(),
            remittance.payee_id.as_str(),
        ),
        (
            "I",
            73_250,
            PaymentMethod::Check,
            date(2026, 11, 20),
            "0004512788",
            "1941234567",
            "EXAMPLE DENTAL PLAN",
            "99999",
            "MAPLE STREET DENTAL",
            "1234567893",
        )
    );
    assert!(remittance.provider_adjustments.is_empty());
    let claim = &remittance.claims[0];
    assert_eq!(
        (
            claim.control_number.as_str(),
            claim.status.as_str(),
            claim.charge_cents,
            claim.paid_cents,
            claim.patient_cents,
            claim.payer_control_number.as_str(),
            claim.patient_last_name.as_str(),
            claim.patient_first_name.as_str(),
            claim.member_id.as_str(),
        ),
        (
            "01JD3K7Q2M8X5V9R4T6W1Y0ZAB",
            "1",
            180_000,
            73_250,
            Some(73_250),
            "EDP2026324000017",
            "RIVERA",
            "ELENA",
            "XJ4400217",
        )
    );
    assert!(claim.adjustments.is_empty());
    let service = Some(date(2026, 10, 28));
    assert_eq!(
        claim.lines.iter().map(line_view).collect::<Vec<_>>(),
        vec![
            line(
                "D2740",
                145_000,
                59_000,
                Some(118_000),
                service,
                &[("CO-45", 27_000), ("PR-2", 59_000)]
            ),
            line(
                "D2950",
                35_000,
                14_250,
                Some(28_500),
                service,
                &[("CO-45", 6_500), ("PR-2", 14_250)]
            ),
        ]
    );
    assert_eq!(
        claim
            .lines
            .iter()
            .map(|line| (line.control_number.as_str(), line.paid_units.as_str()))
            .collect::<Vec<_>>(),
        vec![("1", "1"), ("2", "1")]
    );
}

#[test]
fn a_status_25_remittance_with_a_greater_than_separator_and_crlf_has_no_payment_and_no_service_dates()
 {
    let sample = text(PREDETERMINATION, "\r\n");
    assert!(sample.contains("~\r\n"));
    let parsed = parse(&sample).unwrap();
    let remittance = &parsed[0];
    assert_eq!(
        (
            remittance.handling.as_str(),
            remittance.method,
            remittance.total_cents,
            remittance.paid_on,
            remittance.trace.as_str(),
        ),
        (
            "H",
            PaymentMethod::NoPayment,
            0,
            date(2026, 11, 18),
            "PTE20261118000042"
        )
    );
    let claim = &remittance.claims[0];
    assert_eq!(
        (
            claim.status.as_str(),
            claim.paid_cents,
            claim.patient_cents,
            claim.payer_control_number.as_str()
        ),
        ("25", 0, Some(73_250), "PTE2026322000042")
    );
    assert_eq!(
        claim.lines.iter().map(line_view).collect::<Vec<_>>(),
        vec![
            line(
                "D2740",
                145_000,
                0,
                Some(118_000),
                None,
                &[("CO-45", 27_000), ("PR-2", 59_000), ("OA-101", 59_000)]
            ),
            line(
                "D2950",
                35_000,
                0,
                Some(28_500),
                None,
                &[("CO-45", 6_500), ("PR-2", 14_250), ("OA-101", 14_250)]
            ),
        ]
    );
}

#[test]
fn a_denial_a_reversal_and_a_netted_payment_parse_with_their_remarks_and_provider_adjustments() {
    let parsed = parse(&text(MIXED, "\n")).unwrap();
    let remittance = &parsed[0];
    assert_eq!(
        (
            remittance.method,
            remittance.total_cents,
            remittance.trace.as_str()
        ),
        (PaymentMethod::NoPayment, 0, "RA20261121000311")
    );
    assert_eq!(
        remittance.provider_adjustments,
        vec![
            ProviderAdjustment {
                code: "L6".into(),
                reference: None,
                amount_cents: -125
            },
            ProviderAdjustment {
                code: "FB".into(),
                reference: Some("RA20261121000311".into()),
                amount_cents: -63_525
            },
        ]
    );
    let claims = &remittance.claims;
    assert_eq!(
        claims
            .iter()
            .map(|claim| (
                claim.control_number.as_str(),
                claim.status.as_str(),
                claim.charge_cents,
                claim.paid_cents,
                claim.patient_cents
            ))
            .collect::<Vec<_>>(),
        vec![
            ("01JD5B2D4F6H8K0M3P5R7T9VWX", "4", 28_500, 0, None),
            (
                "01JD3K7Q2M8X5V9R4T6W1Y0ZAB",
                "22",
                -180_000,
                -73_250,
                Some(-73_250)
            ),
            ("01JD6C1E3G5J7M9P2R4T6V8XYZ", "1", 12_000, 9_600, None),
        ]
    );
    let denied = &claims[0].lines[0];
    assert_eq!(
        (line_view(denied), denied.remarks.clone()),
        (
            line(
                "D4341",
                28_500,
                0,
                None,
                Some(date(2026, 10, 30)),
                &[("CO-16", 20_000), ("CO-96", 8_500)]
            ),
            vec!["N26".to_string()]
        )
    );
    assert_eq!(
        claims[1].lines.iter().map(line_view).collect::<Vec<_>>(),
        vec![
            line(
                "D2740",
                -145_000,
                -59_000,
                None,
                Some(date(2026, 10, 28)),
                &[("CO-45", -27_000), ("PR-2", -59_000)]
            ),
            line(
                "D2950",
                -35_000,
                -14_250,
                None,
                Some(date(2026, 10, 28)),
                &[("CO-45", -6_500), ("PR-2", -14_250)]
            ),
        ]
    );
    assert_eq!(
        line_view(&claims[2].lines[0]),
        line(
            "D1110",
            12_000,
            9_600,
            Some(9_600),
            Some(date(2026, 11, 3)),
            &[("CO-45", 2_400)]
        )
    );
}

#[test]
fn delimiters_are_read_from_the_isa_so_pipes_and_newline_terminators_parse_like_the_original() {
    let original = parse(&text(CROWN, "\n")).unwrap();
    let piped = text(CROWN, "").replace('*', "|").replace('~', "\n");
    assert_eq!(piped.as_bytes()[3], b'|');
    assert_eq!(piped.as_bytes()[105], b'\n');
    assert_eq!(parse(&piped).unwrap(), original);
    let bom = format!("\u{feff} \r\n{}", text(CROWN, "\r\n"));
    assert_eq!(parse(&bom).unwrap(), original);
}

#[test]
fn several_transaction_sets_in_one_file_parse_in_order() {
    let parsed = parse(&x12(&[body(CROWN), body(PREDETERMINATION), body(MIXED)])).unwrap();
    assert_eq!(
        parsed
            .iter()
            .map(|remittance| remittance.trace.as_str())
            .collect::<Vec<_>>(),
        vec!["0004512788", "PTE20261118000042", "RA20261121000311"]
    );
    assert_eq!(parsed[2].claims.len(), 3);
}

#[test]
fn a_file_whose_delimiters_cannot_be_read_is_refused_as_not_x12() {
    let cut = text(CROWN, "\n").chars().take(105).collect::<String>();
    let cases: Vec<(&str, String)> = vec![
        ("empty", String::new()),
        ("not x12", "HELLO".into()),
        ("isa cut short", cut),
        (
            "terminator is the element separator",
            replaced(CROWN, "*P*:~", "*P*:*"),
        ),
        (
            "component separator is a letter",
            replaced(CROWN, "*P*:~", "*P*A~"),
        ),
    ];
    for (name, file) in cases {
        assert_eq!(refused(&file), RemittanceError::NotX12, "{name}");
    }
}

fn one_amount_file(amount: &str) -> String {
    x12(&[vec![
        "BPR*I*0*C*NON************20261120".to_string(),
        "TRN*1*T1*1941234567".to_string(),
        format!("CLP*C1*1*{amount}*0***R1"),
        format!("SVC*AD:D0120*{amount}*0"),
        format!("CAS*CO*45*{amount}"),
    ]])
}

#[test]
fn money_in_every_allowed_form_reads_as_whole_cents() {
    let forms = [
        ("46", 4_600),
        ("810.8", 81_080),
        ("142.50", 14_250),
        ("-732.5", -73_250),
        (".5", 50),
        ("0", 0),
        ("100000000000", 10_000_000_000_000),
    ];
    for (form, expected) in forms {
        let parsed = parse(&one_amount_file(form)).unwrap();
        let claim = &parsed[0].claims[0];
        assert_eq!(
            (
                claim.charge_cents,
                claim.lines[0].charge_cents,
                claim.lines[0].adjustments[0].amount_cents
            ),
            (expected, expected, expected),
            "{form}"
        );
    }
}

#[test]
fn money_with_three_decimals_a_separator_a_sign_an_exponent_or_past_the_cap_is_refused() {
    let forms = [
        "142.505",
        "1,450",
        "+5",
        "5.",
        "-",
        "1e3",
        "",
        "abc",
        "1.2.3",
        "--5",
        "100000000000.01",
        "99999999999999999999",
    ];
    for form in forms {
        assert_eq!(
            refused(&one_amount_file(form)),
            RemittanceError::Damaged,
            "{form:?}"
        );
    }
}

#[test]
fn an_unbalanced_file_is_refused_whole_naming_the_line_the_claim_or_the_payment() {
    let mut split_between_lines = body(CROWN);
    swap(
        &mut split_between_lines,
        "SVC*AD:D2740",
        "SVC*AD:D2740*1451*590**1",
    );
    swap(
        &mut split_between_lines,
        "SVC*AD:D2950",
        "SVC*AD:D2950*349*142.5**1",
    );
    let mut claim_charge = body(CROWN);
    swap(
        &mut claim_charge,
        "CLP",
        "CLP*01JD3K7Q2M8X5V9R4T6W1Y0ZAB*1*1801*732.5*732.5*12*EDP2026324000017*11*1",
    );
    let mut payment_total = body(CROWN);
    swap(
        &mut payment_total,
        "BPR",
        "BPR*I*732.4*C*CHK************20261120",
    );
    let mut claim_level_adjustment = body(CROWN);
    let at = claim_level_adjustment
        .iter()
        .position(|line| line.starts_with("AMT*AU"))
        .unwrap();
    claim_level_adjustment.insert(at, "CAS*OA*23*5".to_string());
    let mut withheld = body(MIXED);
    swap(
        &mut withheld,
        "PLB",
        "PLB*1234567893*20261231*L6*-1.25*FB:RA20261121000311*-635.24",
    );
    let cases = [
        (
            "line",
            split_between_lines,
            "claim 01JD3K7Q2M8X5V9R4T6W1Y0ZAB, line D2740",
        ),
        ("claim", claim_charge, "claim 01JD3K7Q2M8X5V9R4T6W1Y0ZAB"),
        ("payment", payment_total, "payment 0004512788"),
        (
            "claim-level adjustment",
            claim_level_adjustment,
            "claim 01JD3K7Q2M8X5V9R4T6W1Y0ZAB",
        ),
        ("provider adjustment", withheld, "payment RA20261121000311"),
    ];
    for (name, lines, place) in cases {
        assert_eq!(
            refused(&x12(&[lines])),
            RemittanceError::DoesNotBalance {
                place: place.to_string()
            },
            "{name}"
        );
    }
}

#[test]
fn one_unbalanced_transaction_refuses_the_whole_file_even_when_another_balances() {
    let mut broken = body(PREDETERMINATION);
    swap(&mut broken, "BPR", "BPR*H*1*C*NON************20261118");
    assert_eq!(
        refused(&x12(&[body(CROWN), broken])),
        RemittanceError::DoesNotBalance {
            place: "payment PTE20261118000042".to_string()
        }
    );
}
