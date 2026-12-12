use crate::common::*;
use chrono::{FixedOffset, TimeZone};
use prakari::analytics::{self, ScorecardRequest};
use prakari::charges;
use prakari::clinical::{self, CompletedProcedure};
use prakari::commands::{CommandError, Reader};
use prakari::db::Clock;
use prakari::local_time::LocalRange;
use prakari::permissions::Permission;
use prakari::practice_preferences::{self, AnalyticsGoals, PracticePreferenceError};
use prakari::reports::catalog;
use prakari::reports::model::{DefaultPeriod, PeriodName, ReportRequest};
use prakari::schedule::{self, NewAppointment, ResourceSegment};

fn fixed_noon(year: i32, month: u32, day: u32) -> chrono::DateTime<FixedOffset> {
    FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
}

#[test]
fn new_period_names_and_prior_period_resolve_consistently() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(fixed_noon(2026, 11, 15)));

    let trailing = ReportRequest {
        period: Some(PeriodName::Trailing90Days),
        ..ReportRequest::default()
    }
    .resolve_period(&books.db, DefaultPeriod::ThisMonth)
    .unwrap()
    .unwrap();
    assert_eq!(trailing.from, date("2026-08-18"));
    assert_eq!(trailing.to, date("2026-11-15"));
    assert_eq!((trailing.to - trailing.from).num_days() + 1, 90);
    let prior_trailing = trailing.prior_period().unwrap();
    assert_eq!(prior_trailing.to, date("2026-08-17"));
    assert_eq!((prior_trailing.to - prior_trailing.from).num_days() + 1, 90);

    let last_12 = ReportRequest {
        period: Some(PeriodName::Last12Months),
        ..ReportRequest::default()
    }
    .resolve_period(&books.db, DefaultPeriod::ThisMonth)
    .unwrap()
    .unwrap();
    assert_eq!(last_12.from, date("2025-12-01"));
    assert_eq!(last_12.to, date("2026-11-30"));

    let last_6 = ReportRequest {
        period: Some(PeriodName::Last6Months),
        ..ReportRequest::default()
    }
    .resolve_period(&books.db, DefaultPeriod::ThisMonth)
    .unwrap()
    .unwrap();
    assert_eq!(last_6.from, date("2026-06-01"));
    assert_eq!(last_6.to, date("2026-11-30"));

    // Reports index / production honors trailing_90_days and last_12_months
    let report = catalog::run_report(
        &books.db,
        &READER,
        "production",
        &ReportRequest {
            period: Some(PeriodName::Trailing90Days),
            ..ReportRequest::default()
        },
    )
    .unwrap();
    let p = report.period.unwrap();
    assert_eq!(p.from, date("2026-08-18"));
    assert_eq!(p.to, date("2026-11-15"));
}

#[test]
fn analytics_goals_validate_audit_and_enforce_setup_office() {
    let books = books();
    assert_eq!(
        practice_preferences::analytics_goals(&books.db, &READER).unwrap(),
        AnalyticsGoals::default()
    );

    let goals = AnalyticsGoals {
        monthly_production_goal_cents: Some(12_500_000),
        collection_rate_target_pct: Some(98),
        case_acceptance_target_pct: Some(65),
        hygiene_reappointment_target_pct: Some(85),
        schedule_utilization_target_pct: Some(88),
        no_show_rate_max_pct: Some(3),
    };
    let saved =
        practice_preferences::set_analytics_goals(&books.db, &request("goals-ok", "h"), goals)
            .unwrap();
    assert_eq!(saved, goals);
    assert_eq!(
        practice_preferences::analytics_goals(&books.db, &READER).unwrap(),
        goals
    );

    let audit_count: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'set_analytics_goals' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);

    let invalid = practice_preferences::set_analytics_goals(
        &books.db,
        &request("goals-bad", "h"),
        AnalyticsGoals {
            collection_rate_target_pct: Some(105),
            ..AnalyticsGoals::default()
        },
    );
    assert!(matches!(
        invalid,
        Err(CommandError::PracticePreference(
            PracticePreferenceError::InvalidAnalyticsGoals(_)
        ))
    ));

    let no_setup_user = "01JA0000000000000000000820";
    create_role(
        &books.db,
        "test-role-analytics-prod-only",
        "Prod Only",
        &[Permission::ReportProduction],
    );
    insert_user(&books.db, no_setup_user, "Prod User");
    assign_role(
        &books.db,
        no_setup_user,
        "test-role-analytics-prod-only",
        None,
    );
    let forbidden = practice_preferences::set_analytics_goals(
        &books.db,
        &request_by(no_setup_user, "goals-denied", "h"),
        goals,
    );
    assert!(matches!(
        forbidden,
        Err(CommandError::Forbidden {
            permission: Permission::SetupOffice
        })
    ));
}

#[test]
fn morning_huddle_combines_day_book_goals_highlights_and_yesterday_summary() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(fixed_noon(2026, 11, 12)));
    execute(
        &books.db,
        "UPDATE office SET daily_production_goal_cents = 500000 WHERE id = ?1",
        [PRAKARI_OFFICE],
    );
    insert_code(&books.db, "code-exam", "D0150");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-exam", Some(15_000));
    insert_prakari_operatory(&books.db, PRAKARI_OPERATORY, PRAKARI_OFFICE);
    insert_prakari_provider_office(
        &books.db,
        PRAKARI_PROVIDER,
        PRAKARI_OFFICE,
        "2020-01-01",
        None,
    );
    for weekday in 0..7 {
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: Some(PRAKARI_PROVIDER),
                operatory_id: None,
                weekday,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
        insert_prakari_availability_rule(
            &books.db,
            &WeeklyRule {
                office_id: PRAKARI_OFFICE,
                provider_id: None,
                operatory_id: Some(PRAKARI_OPERATORY),
                weekday,
                start_time: "08:00",
                end_time: "17:00",
                effective_from: "2020-01-01",
                effective_to: None,
            },
        );
    }

    // Yesterday (2026-11-11): 1 completed appointment + 150.00 completed charge
    let yesterday = date("2026-11-11");
    let yest_start = format!("{yesterday}T09:00:00");
    let yest_end = format!("{yesterday}T10:00:00");
    let yest_range = LocalRange {
        starts_local: Some(&yest_start),
        ends_local: Some(&yest_end),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    let yesterday_appt = schedule::book_appointment(
        &books.db,
        &request("huddle-yest-appt", "h"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: yest_range,
            operatory: Some(ResourceSegment {
                resource_id: PRAKARI_OPERATORY,
                range: yest_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: yest_range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap()
    .appointment_id;
    execute(
        &books.db,
        "UPDATE appointment SET status = 'completed' WHERE id = ?1",
        [&yesterday_appt],
    );
    let yest_proc = clinical::complete_procedure(
        &books.db,
        &request("huddle-yest-proc", "h"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: "code-exam",
            service_date: yesterday,
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            appointment_id: Some(&yesterday_appt),
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("huddle-yest-chg", "h"), &yest_proc).unwrap();

    // Today (2026-11-12): patient scheduled unconfirmed with balance due (150.00)
    let today = date("2026-11-12");
    let today_start = format!("{today}T10:00:00");
    let today_end = format!("{today}T11:00:00");
    let today_range = LocalRange {
        starts_local: Some(&today_start),
        ends_local: Some(&today_end),
        start_utc_offset: None,
        end_utc_offset: None,
    };
    schedule::book_appointment(
        &books.db,
        &request("huddle-today-appt", "h"),
        &NewAppointment {
            patient_id: &books.patient_id,
            office_id: PRAKARI_OFFICE,
            visit: today_range,
            operatory: Some(ResourceSegment {
                resource_id: PRAKARI_OPERATORY,
                range: today_range,
            }),
            dentist: Some(ResourceSegment {
                resource_id: PRAKARI_PROVIDER,
                range: today_range,
            }),
            hygienist: None,
            appointment_type_id: None,
        },
    )
    .unwrap();

    let huddle = analytics::morning_huddle(&books.db, &READER, PRAKARI_OFFICE, None).unwrap();
    assert_eq!(huddle.date, today);
    assert_eq!(huddle.scheduled_count, 1);
    assert_eq!(huddle.unconfirmed_count, 1);
    assert_eq!(huddle.total_patient_balance_cents, 15_000);
    assert!(huddle.scheduled_production_cents.is_some());
    assert_eq!(huddle.daily_production_goal_cents, Some(500_000));
    assert_eq!(huddle.provider_summaries.len(), 1);
    assert_eq!(huddle.provider_summaries[0].booked_minutes, 60);
    assert_eq!(huddle.highlights.len(), 1);
    assert!(
        huddle.highlights[0]
            .flags
            .contains(&"unconfirmed".to_string())
    );
    assert!(
        huddle.highlights[0]
            .flags
            .contains(&"balance_due".to_string())
    );
    assert_eq!(huddle.yesterday.date, yesterday);
    assert_eq!(huddle.yesterday.completed_count, 1);
    assert_eq!(huddle.yesterday.completed_production_cents, 15_000);
}

#[test]
fn practice_scorecard_computes_deltas_attaches_goals_and_gates_financial_kpis() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(fixed_noon(2026, 11, 15)));
    insert_code(&books.db, "code-crown", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-crown", Some(100_000));

    let goals = AnalyticsGoals {
        monthly_production_goal_cents: Some(250_000),
        collection_rate_target_pct: Some(95),
        ..AnalyticsGoals::default()
    };
    practice_preferences::set_analytics_goals(&books.db, &request("sc-goals", "h"), goals).unwrap();

    // Prior period: 2026-10-16..2026-10-31 -> 1000.00
    let prior_proc = clinical::complete_procedure(
        &books.db,
        &request("sc-prior", "h"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: "code-crown",
            service_date: date("2026-10-20"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            appointment_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("sc-prior-chg", "h"), &prior_proc).unwrap();

    // Current period: 2026-11-01..2026-11-16 -> 2000.00 (2 procedures)
    for (idx, on) in [date("2026-11-05"), date("2026-11-10")]
        .into_iter()
        .enumerate()
    {
        let proc_id = clinical::complete_procedure(
            &books.db,
            &request(&format!("sc-cur-{idx}"), "h"),
            &CompletedProcedure {
                chart_id: &books.chart_id,
                procedure_code_id: "code-crown",
                service_date: on,
                provider_id: PRAKARI_PROVIDER,
                office_id: PRAKARI_OFFICE,
                target: whole_mouth(),
                plan_item_id: None,
                appointment_id: None,
                material: None,
                alloy: None,
                missing_tooth_override: None,
            },
        )
        .unwrap()
        .procedure_id;
        charges::post_charge(
            &books.db,
            &request(&format!("sc-cur-chg-{idx}"), "h"),
            &proc_id,
        )
        .unwrap();
    }

    let req = ScorecardRequest {
        period: None,
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-16")),
        office_id: Some(PRAKARI_OFFICE.to_string()),
    };

    let full = analytics::practice_scorecard(&books.db, &READER, &req).unwrap();
    assert!(full.includes_financial);
    assert_eq!(full.goals, goals);
    assert_eq!(full.net_production_cents.current, Some(200_000));
    assert_eq!(full.net_production_cents.prior, Some(100_000));
    assert_eq!(full.net_production_cents.delta, Some(100_000));
    assert_eq!(full.net_production_cents.target, Some(250_000));
    assert_eq!(full.collection_rate_bp.target, Some(9_500));
    assert_eq!(full.ar_total_cents, Some(300_000));

    // Production-only reader gets production KPIs without ReportFinancial KPIs
    let prod_user = "01JA0000000000000000000830";
    create_role(
        &books.db,
        "test-role-sc-prod-only",
        "Prod Only",
        &[Permission::ReportProduction],
    );
    insert_user(&books.db, prod_user, "Prod Reader");
    assign_role(&books.db, prod_user, "test-role-sc-prod-only", None);
    let prod_only =
        analytics::practice_scorecard(&books.db, &Reader { user_id: prod_user }, &req).unwrap();
    assert!(!prod_only.includes_financial);
    assert_eq!(prod_only.net_production_cents.current, Some(200_000));
    assert_eq!(prod_only.net_collections_cents.current, None);
    assert_eq!(prod_only.collection_rate_bp.current, None);
    assert_eq!(prod_only.ar_total_cents, None);
}

#[test]
fn practice_scorecard_cache_hits_audit_reads_invalidate_on_write_and_isolate_reader_scopes() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(fixed_noon(2026, 11, 15)));
    insert_code(&books.db, "code-crown", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-crown", Some(100_000));

    let proc_id = clinical::complete_procedure(
        &books.db,
        &request("sc-cache-1", "h"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: "code-crown",
            service_date: date("2026-11-05"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            appointment_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("sc-cache-chg-1", "h"), &proc_id).unwrap();

    let req = ScorecardRequest {
        period: None,
        from: Some(date("2026-11-01")),
        to: Some(date("2026-11-16")),
        office_id: Some(PRAKARI_OFFICE.to_string()),
    };

    let first = analytics::practice_scorecard(&books.db, &READER, &req).unwrap();
    let second = analytics::practice_scorecard(&books.db, &READER, &req).unwrap();
    assert_eq!(first, second);
    let audit_count: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'practice_scorecard' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 2, "cache hits must still write read audits");

    // Different permission scopes must not share a cached scorecard.
    let prod_user = "01JA0000000000000000000831";
    create_role(
        &books.db,
        "test-role-sc-cache-prod",
        "Cache Prod Only",
        &[Permission::ReportProduction],
    );
    insert_user(&books.db, prod_user, "Cache Prod Reader");
    assign_role(&books.db, prod_user, "test-role-sc-cache-prod", None);
    let scoped =
        analytics::practice_scorecard(&books.db, &Reader { user_id: prod_user }, &req).unwrap();
    assert!(!scoped.includes_financial);
    assert_eq!(scoped.net_collections_cents.current, None);
    assert_eq!(scoped.ar_total_cents, None);

    // Writing a new charge invalidates the cache immediately.
    let proc_id_2 = clinical::complete_procedure(
        &books.db,
        &request("sc-cache-2", "h"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: "code-crown",
            service_date: date("2026-11-06"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            appointment_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("sc-cache-chg-2", "h"), &proc_id_2).unwrap();

    let after_charge = analytics::practice_scorecard(&books.db, &READER, &req).unwrap();
    assert_eq!(after_charge.net_production_cents.current, Some(200_000));
    assert_eq!(after_charge.ar_total_cents, Some(200_000));

    // Updating analytics goals also invalidates the cache immediately.
    let updated_goals = AnalyticsGoals {
        monthly_production_goal_cents: Some(300_000),
        ..AnalyticsGoals::default()
    };
    practice_preferences::set_analytics_goals(&books.db, &request("sc-cache-goals", "h"), updated_goals)
        .unwrap();
    let after_goals = analytics::practice_scorecard(&books.db, &READER, &req).unwrap();
    assert_eq!(after_goals.net_production_cents.target, Some(300_000));
}

#[test]
fn practice_scorecard_trends_defaults_to_last_6_months_gates_financial_audits_reads_and_invalidates_on_write() {
    let mut books = books();
    books.db.set_clock(Clock::Fixed(fixed_noon(2026, 11, 15)));
    insert_code(&books.db, "code-crown", "D2740");
    insert_fee(&books.db, PRACTICE_SCHEDULE, "code-crown", Some(100_000));

    let proc_id = clinical::complete_procedure(
        &books.db,
        &request("tr-1", "h"),
        &CompletedProcedure {
            chart_id: &books.chart_id,
            procedure_code_id: "code-crown",
            service_date: date("2026-11-05"),
            provider_id: PRAKARI_PROVIDER,
            office_id: PRAKARI_OFFICE,
            target: whole_mouth(),
            plan_item_id: None,
            appointment_id: None,
            material: None,
            alloy: None,
            missing_tooth_override: None,
        },
    )
    .unwrap()
    .procedure_id;
    charges::post_charge(&books.db, &request("tr-chg-1", "h"), &proc_id).unwrap();

    let default_req = ScorecardRequest {
        period: None,
        from: None,
        to: None,
        office_id: Some(PRAKARI_OFFICE.to_string()),
    };
    let first = analytics::practice_scorecard_trends(&books.db, &READER, &default_req).unwrap();
    assert_eq!(first.scorecard.period.from, date("2026-06-01"));
    assert_eq!(first.scorecard.period.to, date("2026-11-30"));
    assert_eq!(first.months.len(), 6);
    assert_eq!(
        first.months.iter().map(|m| m.month.as_str()).collect::<Vec<_>>(),
        vec!["2026-06", "2026-07", "2026-08", "2026-09", "2026-10", "2026-11"]
    );
    // Months without activity do not fabricate 0% rates
    assert_eq!(first.months[0].net_production_cents, Some(0));
    assert_eq!(first.months[0].net_collections_cents, Some(0));
    assert_eq!(first.months[0].collection_rate_bp, None);
    assert_eq!(first.months[0].case_acceptance_rate_bp, None);
    assert_eq!(first.months[0].no_show_rate_bp, None);
    assert_eq!(first.months[5].net_production_cents, Some(100_000));
    assert_eq!(first.months[5].collection_rate_bp, Some(0));

    let second = analytics::practice_scorecard_trends(&books.db, &READER, &default_req).unwrap();
    assert_eq!(first, second);
    let audit_count: i64 = books
        .db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM audit_event WHERE action = 'practice_scorecard_trends' AND outcome = 'success'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 2, "trends cache hits must still write read audits");

    // Non-financial reader receives None for net collections and collection rate across months
    let prod_user = "01JA0000000000000000000832";
    create_role(
        &books.db,
        "test-role-trends-prod",
        "Trends Prod Only",
        &[Permission::ReportProduction],
    );
    insert_user(&books.db, prod_user, "Trends Prod Reader");
    assign_role(&books.db, prod_user, "test-role-trends-prod", None);
    let scoped =
        analytics::practice_scorecard_trends(&books.db, &Reader { user_id: prod_user }, &default_req)
            .unwrap();
    assert!(!scoped.scorecard.includes_financial);
    assert!(scoped.months.iter().all(|m| m.net_collections_cents.is_none() && m.collection_rate_bp.is_none()));

    // Updating goals invalidates cached trends immediately
    practice_preferences::set_analytics_goals(
        &books.db,
        &request("tr-goals-1", "h"),
        AnalyticsGoals {
            collection_rate_target_pct: Some(97),
            ..AnalyticsGoals::default()
        },
    )
    .unwrap();
    let after_goals =
        analytics::practice_scorecard_trends(&books.db, &READER, &default_req).unwrap();
    assert_eq!(after_goals.scorecard.goals.collection_rate_target_pct, Some(97));
}
