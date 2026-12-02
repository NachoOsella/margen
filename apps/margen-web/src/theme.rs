use rune::{Color, El, ScrollSpec, TextStyle, col, el, text};

use crate::WebAppState;

#[derive(Clone, Copy)]
pub(crate) struct Theme {
    pub bg: Color,
    pub surface: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub selection: Color,
    pub alert: Color,
    pub green: Color,
    pub blue: Color,
}

impl Theme {
    pub fn new(light: bool) -> Self {
        let c = |value| rune::color::hex(value).expect("valid palette color");
        if light {
            Self {
                bg: c("#faf7ef"),
                surface: c("#f1ece1"),
                ink: c("#292620"),
                muted: c("#665d50"),
                line: c("#dcd3c4"),
                accent: c("#84452c"),
                on_accent: c("#fff8ee"),
                selection: c("#ece1d3"),
                alert: c("#9b3729"),
                green: c("#426440"),
                blue: c("#3f596c"),
            }
        } else {
            Self {
                bg: c("#201e1b"),
                surface: c("#282521"),
                ink: c("#f0e8da"),
                muted: c("#b2a796"),
                line: c("#443e35"),
                accent: c("#e7ae86"),
                on_accent: c("#301d12"),
                selection: c("#3b3028"),
                alert: c("#f3a397"),
                green: c("#b2c594"),
                blue: c("#acbdce"),
            }
        }
    }

    pub fn line(self) -> El {
        el().w_full().h(1.0).fill(self.line)
    }

    pub fn title(self, label: impl Into<String>) -> El {
        text(label.into())
            .font(TextStyle::new(32.0, 600.0))
            .color(self.ink)
            .wrap()
            .w_full()
            .role("heading")
            .level(1)
    }

    pub fn caption(self, label: impl Into<String>) -> El {
        text(label.into())
            .font(TextStyle::new(13.0, 400.0))
            .color(self.muted)
            .wrap()
    }

    pub fn item(self, key: impl Into<String>, label: impl Into<String>) -> El {
        let label = label.into();
        el().key(key.into())
            .role("button")
            .label(label.clone())
            .h(48.0)
            .px(9.0)
            .center()
            .hover_fill(self.selection)
            .focus_ring(2.0, -2.0, self.accent)
            .child(
                text(label)
                    .font(TextStyle::new(13.0, 600.0))
                    .color(self.ink)
                    .truncate(),
            )
    }

    pub fn primary(self, key: &str, label: &str) -> El {
        el().key(key)
            .role("button")
            .label(label)
            .h(48.0)
            .px(14.0)
            .center()
            .radius(4.0)
            .fill(self.accent)
            .focus_ring(2.0, 2.0, self.accent)
            .child(
                text(label)
                    .font(TextStyle::new(14.0, 600.0))
                    .color(self.on_accent),
            )
    }
}

impl WebAppState {
    pub(crate) fn t<'a>(&self, en: &'a str, es: &'a str) -> &'a str {
        if self.spanish { es } else { en }
    }
}

pub(crate) fn scroll(key: &str) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.0)
        .shrink()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
}
