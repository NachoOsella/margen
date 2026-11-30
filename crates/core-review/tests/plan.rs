use core_review::{
    EXAM_RETENTION, EXAM_WINDOW_DAYS, ExamPlan, PlanConfig, Rating, Record, ReviewLog, Scheduler,
};
use std::collections::BTreeMap;
use time::Duration;
use time::macros::{date, datetime};

fn cards(count: usize) -> Vec<String> {
    (0..count)
        .map(|index| format!("Note{index:03}.md#^c-1"))
        .collect()
}

#[test]
fn warns_when_the_new_cards_do_not_fit_the_deadline() {
    let plan = ExamPlan::new(
        &cards(340),
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 07),
        PlanConfig::default(),
    );

    assert_eq!(plan.days_left(), 6);
    assert_eq!(plan.new_cards, 340);
    assert_eq!(plan.new_cards_per_day(), 57);
    assert!(!plan.is_feasible(), "57 new cards a day is over the limit");
    assert_eq!(
        plan.warning().as_deref(),
        Some("340 new cards in 6 days: 57 per day")
    );
}

#[test]
fn a_plan_inside_the_daily_limit_has_no_warning() {
    let plan = ExamPlan::new(
        &cards(100),
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 11),
        PlanConfig::default(),
    );

    assert_eq!(plan.days_left(), 10);
    assert_eq!(plan.new_cards_per_day(), 10);
    assert!(plan.is_feasible());
    assert_eq!(plan.warning(), None);
}

#[test]
fn counts_only_the_cards_that_were_never_reviewed() {
    let scheduler = Scheduler::new();
    let mut log = ReviewLog::new();
    log.push(Record::new(
        "Note000.md#^c-1",
        datetime!(2024-12-01 09:00 UTC),
        Rating::Good,
        "laptop",
    ));
    log.push(Record::new(
        "Note001.md#^c-1",
        datetime!(2024-12-02 09:00 UTC),
        Rating::Again,
        "phone",
    ));
    let states = log.rebuild(&scheduler);

    let plan = ExamPlan::new(
        &cards(10),
        &states,
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 06),
        PlanConfig::default(),
    );

    assert_eq!(plan.scope, 10);
    assert_eq!(plan.new_cards, 8);
    assert_eq!(plan.reviewed(), 2);
    assert_eq!(plan.new_cards_per_day(), 2);
    assert!(plan.is_feasible());
}

#[test]
fn counts_a_card_once_when_the_scope_repeats_it() {
    let scope = [
        "A.md#^c-1".to_string(),
        "A.md#^c-1".to_string(),
        "B.md#^c-2".to_string(),
    ];
    let plan = ExamPlan::new(
        &scope,
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 03),
        PlanConfig::default(),
    );

    assert_eq!(plan.scope, 2);
    assert_eq!(plan.new_cards_per_day(), 1);
}

#[test]
fn an_exam_today_is_one_day_of_work() {
    let plan = ExamPlan::new(
        &cards(30),
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 01),
        PlanConfig::default(),
    );

    assert_eq!(plan.days_left(), 0);
    assert_eq!(plan.new_cards_per_day(), 30);
    assert!(!plan.is_feasible());
    assert_eq!(
        plan.warning().as_deref(),
        Some("30 new cards and the exam is today")
    );
}

#[test]
fn a_past_exam_is_never_negative() {
    let plan = ExamPlan::new(
        &cards(5),
        &BTreeMap::new(),
        date!(2025 - 01 - 10),
        date!(2025 - 01 - 01),
        PlanConfig::default(),
    );

    assert_eq!(plan.days_left(), 0);
    assert_eq!(plan.new_cards_per_day(), 5);
    assert_eq!(plan.retention_on(date!(2025 - 01 - 10)), 0.9);
}

#[test]
fn an_empty_scope_needs_nothing() {
    let plan = ExamPlan::new(
        &[],
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 02),
        PlanConfig::default(),
    );

    assert_eq!(plan.new_cards, 0);
    assert_eq!(plan.new_cards_per_day(), 0);
    assert!(plan.is_feasible());
    assert_eq!(plan.warning(), None);
}

#[test]
fn raises_the_retention_target_in_the_final_week() {
    let plan = ExamPlan::new(
        &cards(10),
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 15),
        PlanConfig::default(),
    );

    assert_eq!(plan.retention_on(date!(2025 - 01 - 15)), EXAM_RETENTION);
    assert_eq!(plan.retention_on(date!(2025 - 01 - 08)), EXAM_RETENTION);
    assert_eq!(plan.retention_on(date!(2025 - 01 - 07)), 0.9);
    assert_eq!(plan.retention_on(date!(2025 - 01 - 01)), 0.9);

    let first_day = plan.exam_date - Duration::days(EXAM_WINDOW_DAYS);
    assert_eq!(plan.retention_on(first_day), EXAM_RETENTION);
    assert_eq!(plan.retention_on(first_day - Duration::days(1)), 0.9);
}

#[test]
fn keeps_the_configured_base_retention_until_the_final_week() {
    let config = PlanConfig {
        base_retention: 0.85,
        daily_new_limit: 5,
    };
    let plan = ExamPlan::new(
        &cards(10),
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 20),
        config,
    );

    assert_eq!(plan.retention_on(date!(2025 - 01 - 02)), 0.85);
    assert_eq!(plan.retention_on(date!(2025 - 01 - 20)), EXAM_RETENTION);
    assert_eq!(plan.new_cards_per_day(), 1);
    assert!(plan.is_feasible());
}

#[test]
fn a_tighter_daily_limit_makes_a_plan_infeasible() {
    let config = PlanConfig {
        base_retention: 0.9,
        daily_new_limit: 4,
    };
    let plan = ExamPlan::new(
        &cards(100),
        &BTreeMap::new(),
        date!(2025 - 01 - 01),
        date!(2025 - 01 - 11),
        config,
    );

    assert_eq!(plan.new_cards_per_day(), 10);
    assert!(!plan.is_feasible());
}

#[test]
fn the_plan_dates_are_whole_days_not_instants() {
    let plan = ExamPlan::new(
        &cards(6),
        &BTreeMap::new(),
        date!(2025 - 03 - 01),
        date!(2025 - 03 - 07),
        PlanConfig::default(),
    );
    assert_eq!(
        plan.exam_date - plan.today,
        Duration::days(6),
        "the calendar difference does not depend on a time of day"
    );
    assert_eq!(plan.new_cards_per_day(), 1);
}
