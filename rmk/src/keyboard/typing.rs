//! What the keyboard believes the typist is doing, and what that makes of a
//! tap-hold key. Nothing here reads a clock: every time is handed in.

use embassy_time::{Duration, Instant};
use heapless::Vec;

use crate::config::TypingHold;
use crate::event::KeyboardEventPos;

/// Whether text is being typed, judged from the last text key.
#[derive(Debug, Default)]
pub(crate) struct TypingState {
    last_text: Option<Instant>,
    /// Shift and layer keys held. The pause does not run while one is down.
    pausers: Vec<KeyboardEventPos, 8>,
    paused_at: Option<Instant>,
}

impl TypingState {
    /// A key that produces text went down.
    pub(crate) fn text(&mut self, at: Instant) {
        self.last_text = Some(at);
    }

    /// Something happened after which the next key could be anything.
    pub(crate) fn unsure(&mut self) {
        self.last_text = None;
    }

    /// A Shift or layer key went down.
    pub(crate) fn pauser_pressed(&mut self, pos: KeyboardEventPos, at: Instant) {
        if self.pausers.is_empty() {
            self.paused_at = Some(at);
        }
        if !self.pausers.contains(&pos) {
            let _ = self.pausers.push(pos);
        }
    }

    /// Any key came up; only a Shift or layer key matters.
    pub(crate) fn released(&mut self, pos: KeyboardEventPos, at: Instant) {
        self.pausers.retain(|held| *held != pos);
        if self.pausers.is_empty()
            && let Some(paused_at) = self.paused_at.take()
            && let Some(last_text) = &mut self.last_text
        {
            *last_text += at.saturating_duration_since(paused_at.max(*last_text));
        }
    }

    pub(crate) fn is_typing(&self, at: Instant, pause: Duration) -> bool {
        self.last_text.is_some_and(|last_text| {
            let until = self.paused_at.map_or(at, |paused_at| at.min(paused_at));
            until.saturating_duration_since(last_text) < pause
        })
    }
}

/// A key event after an undecided tap-hold key went down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Later {
    /// The undecided key itself came up.
    OwnRelease,
    /// A key on the same hand went down.
    SameHandPress,
    /// A key on the other hand, or a thumb key, went down.
    OtherPress,
    /// A key that went down after the undecided one came up.
    OtherRelease,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Tap,
    Hold,
    /// Undecided until another event, or this time.
    Wait(Instant),
}

/// Decide a tap-hold key pressed at `pressed` from what has happened by `now`.
pub(crate) fn decide(
    rules: &TypingHold,
    hold_timeout_after_pause: Duration,
    typing: bool,
    pressed: Instant,
    later: impl IntoIterator<Item = (Later, Instant)>,
    now: Instant,
) -> Verdict {
    let (hold_timeout, overlap) = if typing {
        (rules.hold_timeout, rules.overlap)
    } else {
        (hold_timeout_after_pause, rules.pause_overlap)
    };
    let held_at = pressed + hold_timeout;
    let mut other_pressed = None;
    for (event, at) in later {
        if at >= held_at {
            return Verdict::Hold;
        }
        match event {
            Later::SameHandPress => return Verdict::Tap,
            Later::OtherPress if typing && at < pressed + rules.lead => return Verdict::Tap,
            Later::OtherPress => {
                other_pressed.get_or_insert(at);
            }
            Later::OtherRelease => return Verdict::Hold,
            Later::OwnRelease => {
                return match other_pressed {
                    Some(other) if at >= other + overlap => Verdict::Hold,
                    _ => Verdict::Tap,
                };
            }
        }
    }
    if now >= held_at {
        Verdict::Hold
    } else {
        Verdict::Wait(held_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAUSE: Duration = Duration::from_millis(250);

    fn ms(t: u64) -> Instant {
        Instant::from_millis(t)
    }

    fn key(col: u8) -> KeyboardEventPos {
        KeyboardEventPos::key_pos(col, 0)
    }

    mod state {
        use super::*;

        #[test]
        fn a_letter_starts_typing() {
            let mut state = TypingState::default();
            state.text(ms(1000));
            assert!(state.is_typing(ms(1249), PAUSE));
        }

        #[test]
        fn a_pause_as_long_as_the_setting_ends_typing() {
            let mut state = TypingState::default();
            state.text(ms(1000));
            assert_eq!([ms(1249), ms(1250)].map(|t| state.is_typing(t, PAUSE)), [true, false]);
        }

        #[test]
        fn an_unsure_key_ends_typing_at_once() {
            let mut state = TypingState::default();
            state.text(ms(1000));
            let before = state.is_typing(ms(1010), PAUSE);
            state.unsure();
            assert_eq!([before, state.is_typing(ms(1010), PAUSE)], [true, false]);
        }

        #[test]
        fn the_pause_waits_while_shift_is_down() {
            let mut state = TypingState::default();
            state.text(ms(1000));
            state.pauser_pressed(key(1), ms(1100));
            assert!(state.is_typing(ms(3000), PAUSE));
        }

        #[test]
        fn the_pause_goes_on_from_where_it_was_when_shift_comes_up() {
            let mut state = TypingState::default();
            state.text(ms(1000));
            state.pauser_pressed(key(1), ms(1100));
            state.released(key(1), ms(3000));
            assert_eq!([ms(3149), ms(3150)].map(|t| state.is_typing(t, PAUSE)), [true, false]);
        }

        #[test]
        fn the_pause_waits_until_the_last_of_shift_and_a_layer_key_comes_up() {
            let mut state = TypingState::default();
            state.text(ms(1000));
            state.pauser_pressed(key(1), ms(1100));
            state.pauser_pressed(key(2), ms(1200));
            state.released(key(1), ms(1300));
            assert!(state.is_typing(ms(3000), PAUSE));
        }

        #[test]
        fn a_letter_under_shift_restarts_the_pause_when_shift_comes_up() {
            let mut state = TypingState::default();
            state.pauser_pressed(key(1), ms(1000));
            state.text(ms(1500));
            state.released(key(1), ms(2000));
            assert_eq!([ms(2249), ms(2250)].map(|t| state.is_typing(t, PAUSE)), [true, false]);
        }
    }

    mod decision {
        use super::Later::*;
        use super::*;

        const RULES: TypingHold = TypingHold {
            hold_timeout: Duration::from_millis(250),
            lead: Duration::from_millis(100),
            overlap: Duration::from_millis(40),
            pause_overlap: Duration::from_millis(20),
        };
        const AFTER_PAUSE: Duration = Duration::from_millis(175);

        /// The verdict on a key pressed at 0 ms, once the last event has happened.
        fn verdict(typing: bool, later: &[(Later, u64)]) -> Verdict {
            let now = later.last().map_or(0, |(_, t)| *t);
            verdict_at(typing, later, now)
        }

        fn verdict_at(typing: bool, later: &[(Later, u64)], now: u64) -> Verdict {
            let later = later.iter().map(|(l, t)| (*l, ms(*t)));
            decide(&RULES, AFTER_PAUSE, typing, ms(0), later, ms(now))
        }

        #[test]
        fn after_a_pause_a_lone_key_is_held_at_the_hold_timeout() {
            assert_eq!(
                [174, 175].map(|t| verdict_at(false, &[], t)),
                [Verdict::Wait(ms(175)), Verdict::Hold]
            );
        }

        #[test]
        fn while_typing_a_lone_key_is_held_at_the_typing_hold_timeout() {
            assert_eq!(
                [249, 250].map(|t| verdict_at(true, &[], t)),
                [Verdict::Wait(ms(250)), Verdict::Hold]
            );
        }

        #[test]
        fn a_key_let_go_alone_before_its_hold_timeout_is_a_tap() {
            assert_eq!(verdict(false, &[(OwnRelease, 174)]), Verdict::Tap);
        }

        #[test]
        fn a_release_seen_late_still_counts_as_a_hold_when_it_came_after_the_timeout() {
            assert_eq!(verdict_at(false, &[(OwnRelease, 180)], 400), Verdict::Hold);
        }

        #[test]
        fn a_same_hand_key_makes_it_a_tap_in_either_state() {
            assert_eq!(
                [false, true].map(|t| verdict(t, &[(SameHandPress, 120)])),
                [Verdict::Tap; 2]
            );
        }

        #[test]
        fn while_typing_another_hands_key_before_the_lead_makes_it_a_tap() {
            assert_eq!(
                [99, 100].map(|t| verdict(true, &[(OtherPress, t)])),
                [Verdict::Tap, Verdict::Wait(ms(250))]
            );
        }

        #[test]
        fn after_a_pause_another_hands_key_leaves_it_undecided_at_any_lead() {
            assert_eq!(verdict(false, &[(OtherPress, 5)]), Verdict::Wait(ms(175)));
        }

        #[test]
        fn another_hands_key_pressed_and_let_go_inside_it_makes_it_a_hold() {
            assert_eq!(
                [
                    verdict(false, &[(OtherPress, 5), (OtherRelease, 30)]),
                    verdict(true, &[(OtherPress, 100), (OtherRelease, 130)])
                ],
                [Verdict::Hold; 2]
            );
        }

        #[test]
        fn after_a_pause_let_go_first_it_is_a_hold_from_the_pause_overlap() {
            assert_eq!(
                [79, 80].map(|t| verdict(false, &[(OtherPress, 60), (OwnRelease, t)])),
                [Verdict::Tap, Verdict::Hold]
            );
        }

        #[test]
        fn while_typing_let_go_first_it_is_a_hold_from_the_typing_overlap() {
            assert_eq!(
                [159, 160].map(|t| verdict(true, &[(OtherPress, 120), (OwnRelease, t)])),
                [Verdict::Tap, Verdict::Hold]
            );
        }
    }
}
