use core_config::{Platform, Settings, Study, Warning, WarningKind};

fn load(source: &str) -> core_config::Loaded<Settings> {
    Settings::parse(source, Platform::Other).expect("valid TOML")
}

fn warning<'a>(warnings: &'a [Warning], key: &str) -> &'a Warning {
    warnings
        .iter()
        .find(|warning| warning.key == key)
        .unwrap_or_else(|| panic!("no warning for `{key}` in {warnings:?}"))
}

#[test]
fn starts_at_twenty_cards_and_obsidians_retention() {
    let study = Settings::default().study;
    assert_eq!(study.new_cards_per_day, 20);
    assert_eq!(study.desired_retention, 0.90);
    assert_eq!(study.exam_retention, 0.95);
    assert_eq!(study, Study::default());

    let loaded = load("");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.study, study);
}

#[test]
fn reads_a_partial_study_section() {
    let loaded = load("[study]\nnew_cards_per_day = 40\n");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.study.new_cards_per_day, 40);
    assert_eq!(loaded.value.study.desired_retention, 0.90);
    assert_eq!(loaded.value.study.exam_retention, 0.95);

    let loaded = load("[study]\ndesired_retention = 0.85\nexam_retention = 0.97\n");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.study.new_cards_per_day, 20);
    assert_eq!(loaded.value.study.desired_retention, 0.85);
    assert_eq!(loaded.value.study.exam_retention, 0.97);
}

#[test]
fn accepts_the_edges_of_each_range() {
    let loaded =
        load("[study]\nnew_cards_per_day = 0\ndesired_retention = 0.70\nexam_retention = 0.99\n");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.study.new_cards_per_day, 0);
    assert_eq!(loaded.value.study.desired_retention, 0.70);
    assert_eq!(loaded.value.study.exam_retention, 0.99);

    let loaded =
        load("[study]\nnew_cards_per_day = 500\ndesired_retention = 0.99\nexam_retention = 0.70\n");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.study.new_cards_per_day, 500);
    assert_eq!(loaded.value.study.desired_retention, 0.99);
    assert_eq!(loaded.value.study.exam_retention, 0.70);
}

#[test]
fn out_of_range_values_warn_and_fall_back() {
    let loaded =
        load("[study]\nnew_cards_per_day = 501\ndesired_retention = 0.5\nexam_retention = 1.0\n");
    let study = &loaded.value.study;
    assert_eq!(study.new_cards_per_day, 20);
    assert_eq!(study.desired_retention, 0.90);
    assert_eq!(study.exam_retention, 0.95);
    assert_eq!(loaded.warnings.len(), 3, "{:?}", loaded.warnings);
    for key in [
        "study.new_cards_per_day",
        "study.desired_retention",
        "study.exam_retention",
    ] {
        let warning = warning(&loaded.warnings, key);
        assert_eq!(warning.kind, WarningKind::InvalidValue, "{warning}");
        assert!(warning.detail.contains("using the default"), "{warning}");
    }
    assert!(
        warning(&loaded.warnings, "study.new_cards_per_day")
            .detail
            .contains("at most 500"),
        "the range is in the message"
    );
    assert!(
        warning(&loaded.warnings, "study.exam_retention")
            .detail
            .contains("0.7 to 0.99"),
        "the range is in the message"
    );
}

#[test]
fn a_negative_new_card_count_falls_back() {
    let loaded = load("[study]\nnew_cards_per_day = -1\n");
    assert_eq!(loaded.value.study.new_cards_per_day, 20);
    let warning = warning(&loaded.warnings, "study.new_cards_per_day");
    assert_eq!(warning.kind, WarningKind::InvalidValue);
}

#[test]
fn a_retention_outside_the_float_range_falls_back() {
    let loaded = load("[study]\ndesired_retention = 0.699\nexam_retention = 0.991\n");
    assert_eq!(loaded.value.study.desired_retention, 0.90);
    assert_eq!(loaded.value.study.exam_retention, 0.95);
    assert_eq!(loaded.warnings.len(), 2, "{:?}", loaded.warnings);
}

#[test]
fn an_unknown_study_key_is_reported_and_left_out_of_the_value() {
    let loaded = load("[study]\nnew_cards_per_day = 30\nsession_length = 10\n");
    assert_eq!(loaded.value.study.new_cards_per_day, 30);
    let warning = warning(&loaded.warnings, "study.session_length");
    assert_eq!(warning.kind, WarningKind::UnknownKey);
    assert_eq!(loaded.warnings.len(), 1);
}

#[test]
fn round_trips_through_the_settings_file() {
    let mut settings = Settings::default();
    settings.study.new_cards_per_day = 35;
    settings.study.desired_retention = 0.85;
    settings.study.exam_retention = 0.97;

    let text = settings.to_toml().expect("settings serialize");
    assert!(text.contains("[study]"), "{text}");
    assert!(text.contains("new_cards_per_day = 35"), "{text}");
    assert!(text.contains("desired_retention = 0.85"), "{text}");
    assert!(text.contains("exam_retention = 0.97"), "{text}");

    let loaded = load(&text);
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value, settings);
}

#[test]
fn a_file_without_the_section_keeps_the_defaults_and_gains_it_on_write() {
    let loaded = load("[editor]\nfont_size = 18.0\n");
    assert_eq!(loaded.value.study, Study::default());
    let text = loaded.value.to_toml().expect("settings serialize");
    assert!(
        text.contains("[study]"),
        "the whole file is written: {text}"
    );
    assert_eq!(load(&text).value.study, Study::default());
}
