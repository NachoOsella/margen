use std::collections::BTreeMap;

use crate::key::{VimKeyEvent, format_sequence, parse_sequence};

/// Limits command multiplication and allocation from arbitrarily long numeric prefixes.
pub(crate) const MAX_COUNT: usize = 10_000;

pub(crate) fn push_digit(count: &mut usize, key: VimKeyEvent) -> bool {
    if let Some(digit) = key.plain_char().and_then(|c| c.to_digit(10))
        && (digit != 0 || *count != 0)
    {
        *count = (*count * 10 + digit as usize).min(MAX_COUNT);
        true
    } else {
        false
    }
}

pub(crate) fn display(count: usize, keys: &[VimKeyEvent]) -> String {
    let mut pending = if count == 0 {
        String::new()
    } else {
        count.to_string()
    };
    pending.push_str(&format_sequence(keys));
    pending
}

#[derive(Default)]
pub(crate) struct Match<'a> {
    pub exact: Option<&'a str>,
    pub longer: bool,
}

impl<'a> Match<'a> {
    pub fn add(&mut self, keys: &[VimKeyEvent], notation: &str, target: &'a str) {
        if let Ok(binding) = parse_sequence(notation)
            && binding.starts_with(keys)
        {
            if binding.len() == keys.len() {
                self.exact = Some(target);
            } else {
                self.longer = true;
            }
        }
    }
}

pub(crate) fn custom<'a>(
    bindings: &'a BTreeMap<String, String>,
    keys: &[VimKeyEvent],
) -> Match<'a> {
    let mut result = Match::default();
    for (notation, target) in bindings {
        result.add(keys, notation, target);
    }
    result
}

#[derive(Debug, Default)]
pub(crate) struct Chords {
    keys: Vec<VimKeyEvent>,
    count: usize,
}

pub(crate) enum Lookup<'a> {
    Action(&'a str, usize),
    Pending(String),
    Ignored,
}

impl Chords {
    pub fn reset(&mut self) {
        self.keys.clear();
        self.count = 0;
    }

    pub fn handle<'a>(
        &mut self,
        event: VimKeyEvent,
        custom_bindings: &'a BTreeMap<String, String>,
        defaults: &'static [(&'static str, &'static str)],
        aliases: &'static [(&'static str, &'static str)],
        escape_action: Option<&'static str>,
    ) -> Lookup<'a> {
        let event = event.normalized();
        if event.escape() && (!self.keys.is_empty() || self.count > 0) {
            self.reset();
            return Lookup::Pending(String::new());
        }
        self.keys.push(event);
        let custom = custom(custom_bindings, &self.keys);
        if self.keys.len() == 1
            && custom.exact.is_none()
            && !custom.longer
            && push_digit(&mut self.count, event)
        {
            self.keys.clear();
            return Lookup::Pending(display(self.count, &self.keys));
        }
        let notation = format_sequence(&self.keys);
        let mut longer = false;
        let mut exact = None;
        for &(action, binding) in defaults.iter().chain(aliases) {
            if binding == notation {
                exact = Some(action);
            } else if binding.starts_with(&notation) {
                longer = true;
            }
        }
        if let Some(action) = custom.exact {
            let count = self.count.max(1);
            self.reset();
            Lookup::Action(action, count)
        } else if custom.longer {
            Lookup::Pending(display(self.count, &self.keys))
        } else if let Some(action) = exact.or_else(|| {
            if self.keys.len() == 1 && event.escape() {
                escape_action
            } else {
                None
            }
        }) {
            let count = self.count.max(1);
            self.reset();
            Lookup::Action(action, count)
        } else if longer {
            Lookup::Pending(display(self.count, &self.keys))
        } else {
            self.reset();
            Lookup::Ignored
        }
    }
}
