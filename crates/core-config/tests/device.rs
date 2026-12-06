use std::collections::BTreeMap;

use core_config::{ConfigError, DeviceSettings, Sidebar, WarningKind, Window};

#[test]
fn reads_defaults_from_an_empty_file() {
    let loaded = DeviceSettings::parse("").expect("empty text is valid TOML");
    assert!(loaded.warnings.is_empty());
    let settings = loaded.value;

    assert_eq!(settings, DeviceSettings::default());
    assert_eq!(settings.window, Window::default());
    assert_eq!(settings.window.width, 1280.0);
    assert_eq!(settings.window.height, 800.0);
    assert!(!settings.window.maximized);
    assert_eq!(settings.left_sidebar.width, 260.0);
    assert!(!settings.left_sidebar.collapsed);
    assert!(settings.right_sidebar.collapsed);
    assert!(settings.recent_vaults.is_empty());
    assert!(settings.last_open_files.is_empty());
}

#[test]
fn reads_window_sidebars_and_recent_state() {
    let loaded = DeviceSettings::parse(
        r#"
recent_vaults = ["/home/nacho/notes", "/tmp/vault"]
split_ratio = 0.75

[last_open_files]
"/home/nacho/notes" = ["Welcome.md", "Notes/Today.md"]

[window]
width = 1600
height = 900
maximized = true

[left_sidebar]
width = 300
collapsed = true

[right_sidebar]
width = 320
"#,
    )
    .expect("valid TOML");

    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let settings = loaded.value;
    assert_eq!(settings.recent_vaults, ["/home/nacho/notes", "/tmp/vault"]);
    assert_eq!(settings.window.width, 1600.0);
    assert_eq!(settings.window.height, 900.0);
    assert!(settings.window.maximized);
    assert_eq!(settings.left_sidebar.width, 300.0);
    assert_eq!(settings.split_ratio, 0.75);
    assert!(settings.left_sidebar.collapsed);
    assert_eq!(settings.right_sidebar.width, 320.0);
    // Untouched fields keep their defaults.
    assert!(settings.right_sidebar.collapsed);

    let mut expected = BTreeMap::new();
    expected.insert(
        "/home/nacho/notes".to_owned(),
        vec!["Welcome.md".to_owned(), "Notes/Today.md".to_owned()],
    );
    assert_eq!(settings.last_open_files, expected);
}

#[test]
fn invalid_values_fall_back_with_a_warning() {
    let loaded = DeviceSettings::parse(
        r#"
recent_vaults = "not a list"

[last_open_files]
"/v" = [1, 2]
"/other" = "single.md"

[window]
width = 0
maximized = "yes"

[left_sidebar]
width = -10

[unknown]
zoom = 1
"#,
    )
    .expect("invalid values are not a parse error");

    let settings = &loaded.value;
    assert!(settings.recent_vaults.is_empty());
    assert_eq!(settings.window.width, 1280.0);
    assert!(!settings.window.maximized);
    assert_eq!(settings.left_sidebar.width, 260.0);
    assert!(settings.last_open_files.is_empty());

    for key in [
        "recent_vaults",
        "last_open_files./v",
        "last_open_files./other",
        "window.width",
        "window.maximized",
        "left_sidebar.width",
    ] {
        assert!(
            loaded
                .warnings
                .iter()
                .any(|warning| warning.key == key && warning.kind == WarningKind::InvalidValue),
            "no warning for `{key}` in {:?}",
            loaded.warnings
        );
    }
    assert!(
        loaded
            .warnings
            .iter()
            .any(|warning| warning.key == "unknown" && warning.kind == WarningKind::UnknownKey)
    );
}

#[test]
fn serializes_and_parses_back() {
    let mut settings = DeviceSettings {
        recent_vaults: vec!["/home/nacho/notes".to_owned()],
        ..DeviceSettings::default()
    };
    settings
        .last_open_files
        .insert("/home/nacho/notes".to_owned(), vec!["Today.md".to_owned()]);
    settings.window.width = 1440.0;
    settings.left_sidebar = Sidebar {
        width: 280.0,
        collapsed: true,
    };

    let text = settings.to_toml().expect("device settings serialize");
    let loaded = DeviceSettings::parse(&text).expect("written settings parse");

    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value, settings);
}

#[test]
fn text_that_is_not_toml_is_an_error() {
    assert!(matches!(
        DeviceSettings::parse("[window\nwidth = 1"),
        Err(ConfigError::Parse(_))
    ));
}

#[test]
fn a_split_ratio_outside_zero_to_one_falls_back() {
    let loaded = DeviceSettings::parse("split_ratio = 1.5\n").expect("valid TOML");
    assert_eq!(loaded.value.split_ratio, 0.5);
    assert!(
        loaded
            .warnings
            .iter()
            .any(|warning| warning.key == "split_ratio"),
        "{:?}",
        loaded.warnings
    );
}

#[test]
fn the_interface_zoom_reads_and_round_trips() {
    assert_eq!(DeviceSettings::default().ui_zoom, 1.0);
    let loaded = DeviceSettings::parse("ui_zoom = 1.3\n").expect("valid TOML");
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    assert_eq!(loaded.value.ui_zoom, 1.3);

    let text = loaded.value.to_toml().expect("serializes");
    let again = DeviceSettings::parse(&text)
        .expect("round trip parses")
        .value;
    assert_eq!(again.ui_zoom, 1.3, "{text}");
}

#[test]
fn an_interface_zoom_outside_the_range_falls_back() {
    for text in ["ui_zoom = 0.2\n", "ui_zoom = 5.0\n", "ui_zoom = nan\n"] {
        let loaded = DeviceSettings::parse(text).expect("valid TOML");
        assert_eq!(loaded.value.ui_zoom, 1.0, "{text}");
        assert!(
            loaded
                .warnings
                .iter()
                .any(|warning| warning.key == "ui_zoom"),
            "{text}: {:?}",
            loaded.warnings
        );
    }
}
