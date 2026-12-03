//! Motion policy: content swaps land in the same frame, only small affordances fade.
//!
//! Rune's default for a commit is a 0.3 s layout spring plus a 0.3 s fade on every mounted or
//! removed element. The shell root carries `El::instant_changes`, so opening a note, switching
//! tabs or panes, expanding a folder, collapsing the sidebar and scrolling to a heading all land
//! at once. What still animates is named here, with its duration.

use core_config::MotionPreference;
use rune::{Anim, Curve, Easing, El, Spring, Transition};

/// Hover highlight out. It lights at once so the pointer always gets immediate feedback.
pub const HOVER_FADE: f32 = 0.10;
/// Menu, popover and palette enter.
pub const POPOVER_ENTER: f32 = 0.12;
/// Menu, popover and palette exit.
pub const POPOVER_EXIT: f32 = 0.08;
/// Button press down and release: a fast, tactile shrink and spring back.
pub const PRESS_DOWN: Anim = Anim::new(Curve::tween(0.05, Easing::EASE_OUT));
pub const PRESS_UP: Anim = Anim::new(Curve::tween(0.14, Easing::EASE_OUT));

fn tween(seconds: f32, easing: Easing) -> Anim {
    Anim::new(Curve::tween(seconds, easing))
}

/// Applies the policy to the shell root: every layout, opacity and presence change inside lands
/// in the frame that caused it, and hover fades are short.
#[allow(dead_code)]
pub fn root(el: El) -> El {
    root_with(el, MotionPreference::Full)
}

/// Applies the configured motion intensity to the shell root.
pub fn root_with(el: El, pref: MotionPreference) -> El {
    let hover = match pref {
        MotionPreference::Full => tween(HOVER_FADE, Easing::EASE_OUT),
        MotionPreference::Reduced => tween(HOVER_FADE * 0.5, Easing::EASE_OUT),
        MotionPreference::Off => Anim::INSTANT,
    };
    el.instant_changes()
        .motion(Spring::NONE)
        .hover_motion_within(Anim::INSTANT, hover)
}

/// A short opacity fade for a menu, popover or palette, at the intensity Appearance › Motion
/// sets. It keeps its own entrance and exit under the root's `instant_changes`.
pub fn popover(el: El, state: &crate::State) -> El {
    popover_with(el, state.settings.config.appearance.motion)
}

/// Applies the configured motion intensity to a menu, popover or palette.
pub fn popover_with(el: El, pref: MotionPreference) -> El {
    match pref {
        MotionPreference::Full => el
            .animated_changes()
            .transition(Transition::opacity())
            .transition_motion(
                tween(POPOVER_ENTER, Easing::EASE_OUT),
                tween(POPOVER_EXIT, Easing::EASE_IN),
            ),
        MotionPreference::Reduced => el
            .animated_changes()
            .transition(Transition::opacity())
            .transition_motion(
                tween(POPOVER_ENTER * 0.5, Easing::EASE_OUT),
                tween(POPOVER_EXIT * 0.5, Easing::EASE_IN),
            ),
        MotionPreference::Off => el.instant_changes().motion(Spring::NONE),
    }
}
