//! Keys that wait their turn behind a key whose meaning is not settled yet.
//!
//! Every key action passes through here in the order the keys moved. A
//! tap-hold key with a [`TypingHold`] stops the line until it is a tap or a
//! hold, so a key that waited still gets the modifiers and layers it was
//! pressed under: their releases wait behind it.

use embassy_time::{Duration, Instant};
use rmk_types::action::{Action, KeyAction};
use rmk_types::keycode::{HidKeyCode, KeyCode};
use rmk_types::modifier::ModifierCombination;
use rmk_types::morse::HOLD;

use crate::config::TypingHold;
use crate::event::{KeyboardEvent, KeyboardEventPos};
use crate::keyboard::Keyboard;
use crate::keyboard::typing::{Later, Verdict, decide};

/// Key events that can wait behind an undecided key; past it the undecided key
/// is settled as a tap.
pub(crate) const WAITING_MAX: usize = 32;

#[derive(Clone, Copy, Debug)]
pub(crate) struct WaitingKey {
    event: KeyboardEvent,
    action: KeyAction,
    is_combo: bool,
    time: Instant,
    /// It waited: a key before it may have changed the layer since, and its
    /// release may have cleared the layer it was cached under.
    look_up_again: bool,
    stage: Stage,
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Arrived,
    Undecided {
        rules: TypingHold,
        hold_timeout: Duration,
        typing: bool,
        repeats_tap: bool,
    },
    /// Pressed under a layer key that may be on its way up: until this time,
    /// the layer key's release goes first.
    LayerMayEnd(Instant),
}

/// A layer key that is down and has a leave grace.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HeldLayerKey {
    pos: KeyboardEventPos,
    grace: Duration,
    /// A key was pressed under it, so it has done what it was pressed for.
    used: bool,
}

/// A tap-hold key that is down with its role settled.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SettledKey {
    pos: KeyboardEventPos,
    action: Action,
    is_tap: bool,
}

/// Whether text keys mean something else while `action` is held.
fn changes_other_keys(action: Action) -> bool {
    match action {
        Action::Key(KeyCode::Hid(key)) => key.is_modifier(),
        Action::Modifier(_)
        | Action::LayerOn(_)
        | Action::LayerOnWithModifier(..)
        | Action::LayerOff(_)
        | Action::TriLayerLower
        | Action::TriLayerUpper
        | Action::OneShotLayer(_)
        | Action::OneShotModifier(_) => true,
        _ => false,
    }
}

/// Whether holding `action` is part of typing text: Shift and layer keys.
fn pauses_the_typing_clock(action: Action) -> bool {
    match action {
        Action::Key(KeyCode::Hid(key)) => matches!(key, HidKeyCode::LShift | HidKeyCode::RShift),
        Action::Modifier(modifiers) => !has_shortcut_modifier(modifiers),
        Action::LayerOn(_) | Action::TriLayerLower | Action::TriLayerUpper => true,
        _ => false,
    }
}

/// Whether `modifiers` holds Ctrl, Alt or Gui.
pub(crate) fn has_shortcut_modifier(modifiers: ModifierCombination) -> bool {
    let shift = ModifierCombination::new().with_left_shift(true).with_right_shift(true);
    (modifiers & !shift).into_bits() != 0
}

/// Whether `key` types into text. Enter, Tab, Escape and the navigation keys
/// do not: what follows them could be anything.
pub(crate) fn types_text(key: HidKeyCode) -> bool {
    (HidKeyCode::A <= key && key <= HidKeyCode::Kc0)
        || (HidKeyCode::Space <= key && key <= HidKeyCode::Slash)
        || (HidKeyCode::KpSlash <= key && key <= HidKeyCode::KpDot && key != HidKeyCode::KpEnter)
        || matches!(key, HidKeyCode::Backspace | HidKeyCode::Delete)
}

impl Keyboard<'_> {
    pub(crate) async fn process_key_action(
        &mut self,
        key_action: &KeyAction,
        event: KeyboardEvent,
        is_combo: bool,
        event_time: Instant,
    ) {
        let waits = !self.waiting.is_empty();
        let key = WaitingKey {
            event,
            action: *key_action,
            is_combo,
            time: event_time,
            look_up_again: waits && (event.pressed || self.press_waits(event.pos, self.waiting.len())),
            stage: Stage::Arrived,
        };
        if waits && self.passes_waiting_keys(&key, self.waiting.len()) {
            self.process_settled_key(key).await;
            return;
        }
        if self.waiting.is_full() {
            self.settle_waiting_keys(true).await;
        }
        let _ = self.waiting.push(key);
        self.settle_waiting_keys(false).await;
    }

    /// Process waiting keys in order until one is still undecided. `force`
    /// settles the first one now, to make room.
    pub(crate) async fn settle_waiting_keys(&mut self, mut force: bool) {
        while let Some(first) = self.waiting.first().copied() {
            let verdict = match first.stage {
                Stage::Arrived => {
                    self.waiting.remove(0);
                    self.process_settled_key(first).await;
                    continue;
                }
                Stage::LayerMayEnd(until) => {
                    let ends = self.waiting[1..]
                        .iter()
                        .take_while(|key| key.time < until && key.event.pos != first.event.pos)
                        .position(|key| self.held_layer_keys.iter().any(|l| l.used && l.pos == key.event.pos));
                    let released = self.waiting[1..].iter().any(|key| key.event.pos == first.event.pos);
                    if let Some(i) = ends {
                        let layer_release = self.waiting.remove(i + 1);
                        self.process_settled_key(layer_release).await;
                    } else if !released && !force && Instant::now() < until {
                        self.wake_at = Some(until);
                        self.release_keys_already_sent().await;
                        return;
                    } else {
                        force = false;
                        self.waiting.remove(0);
                        self.process_settled_key(first).await;
                    }
                    continue;
                }
                Stage::Undecided { repeats_tap: true, .. } => Verdict::Tap,
                Stage::Undecided { .. } if core::mem::take(&mut force) => Verdict::Tap,
                Stage::Undecided {
                    rules,
                    hold_timeout,
                    typing,
                    ..
                } => decide(
                    &rules,
                    hold_timeout,
                    typing,
                    first.time,
                    (1..self.waiting.len()).filter_map(|i| self.evidence(first.event.pos, i)),
                    Instant::now(),
                ),
            };
            match verdict {
                Verdict::Wait(until) => {
                    self.wake_at = Some(until);
                    self.release_keys_already_sent().await;
                    return;
                }
                Verdict::Tap | Verdict::Hold => {
                    self.waiting.remove(0);
                    self.press_settled_role(&first, verdict == Verdict::Tap).await;
                }
            }
        }
        self.wake_at = None;
    }

    /// What the `index`th waiting key says about the undecided key at `pos`.
    fn evidence(&self, pos: KeyboardEventPos, index: usize) -> Option<(Later, Instant)> {
        let key = &self.waiting[index];
        let later = if key.event.pos == pos {
            Later::OwnRelease
        } else if self.changes_others(key) {
            return None;
        } else if !key.event.pressed {
            if !self.press_waits(key.event.pos, index) {
                return None;
            }
            Later::OtherRelease
        } else if self.same_hand(pos, key.event.pos) {
            Later::SameHandPress
        } else {
            Later::OtherPress
        };
        Some((later, key.time))
    }

    fn same_hand(&self, a: KeyboardEventPos, b: KeyboardEventPos) -> bool {
        match (a, b) {
            (KeyboardEventPos::Key(a), KeyboardEventPos::Key(b)) => self
                .keymap
                .hand_at(a.row as usize, a.col as usize)
                .is_same_side(self.keymap.hand_at(b.row as usize, b.col as usize)),
            _ => false,
        }
    }

    /// Whether the press of `pos` is among the first `before` waiting keys.
    fn press_waits(&self, pos: KeyboardEventPos, before: usize) -> bool {
        self.waiting[..before]
            .iter()
            .any(|key| key.event.pressed && key.event.pos == pos)
    }

    /// Whether a waiting key's own meaning is to change what other keys mean.
    fn changes_others(&self, key: &WaitingKey) -> bool {
        if let Some(settled) = self.settled_keys.iter().find(|s| s.pos == key.event.pos) {
            return changes_other_keys(settled.action);
        }
        match key.action {
            KeyAction::Single(action) | KeyAction::Tap(action) => changes_other_keys(action),
            KeyAction::TapHold(..) if self.keymap.typing_hold(&key.action).is_some() => false,
            KeyAction::TapHold(..) | KeyAction::Morse(_) => {
                changes_other_keys(Self::action_from_pattern(self.keymap, &key.action, HOLD))
            }
            _ => false,
        }
    }

    /// Whether `key`, behind the first `before` waiting keys, can go ahead of
    /// them: the release of a key already sent that changes no other key. Held
    /// back, it would leave its key down and repeating.
    fn passes_waiting_keys(&self, key: &WaitingKey, before: usize) -> bool {
        !key.event.pressed && !self.press_waits(key.event.pos, before) && !self.changes_others(key)
    }

    async fn release_keys_already_sent(&mut self) {
        let mut i = 1;
        while i < self.waiting.len() {
            let key = self.waiting[i];
            if self.passes_waiting_keys(&key, i) {
                self.waiting.remove(i);
                self.process_settled_key(key).await;
            } else {
                i += 1;
            }
        }
    }

    /// Process a key whose turn has come. A tap-hold key with a [`TypingHold`]
    /// comes back to the front of the line, undecided.
    async fn process_settled_key(&mut self, key: WaitingKey) {
        let WaitingKey { event, time, .. } = key;
        let action = if key.look_up_again && !key.is_combo {
            self.keymap.get_action_with_layer_cache(event)
        } else {
            key.action
        };
        self.event_time = time;

        if event.pressed {
            let grace = self.keymap.leave_grace(&action);
            if grace > Duration::MIN {
                self.held_layer_keys.retain(|l| l.pos != event.pos);
                let _ = self.held_layer_keys.push(HeldLayerKey {
                    pos: event.pos,
                    grace,
                    used: false,
                });
            } else if !self.changes_others(&WaitingKey { action, ..key }) {
                let grace = self.held_layer_keys.iter().filter(|l| l.used).map(|l| l.grace).max();
                if let Some(grace) = grace
                    && matches!(key.stage, Stage::Arrived)
                    && !key.is_combo
                {
                    // The key left the line to get here, so there is room.
                    let _ = self.waiting.insert(
                        0,
                        WaitingKey {
                            action,
                            look_up_again: true,
                            stage: Stage::LayerMayEnd(time + grace),
                            ..key
                        },
                    );
                    return;
                }
                self.held_layer_keys.iter_mut().for_each(|l| l.used = true);
            }
            if pauses_the_typing_clock(self.held_role(&action)) {
                self.typing.pauser_pressed(event.pos, time);
            }
            if self.last_tap.is_some_and(|(pos, _)| pos != event.pos) {
                self.last_tap = None;
            }
        } else {
            self.typing.released(event.pos, time);
            self.held_layer_keys.retain(|l| l.pos != event.pos);
            if !key.is_combo
                && let Some(i) = self.settled_keys.iter().position(|s| s.pos == event.pos)
            {
                let settled = self.settled_keys.remove(i);
                self.last_tap = settled.is_tap.then_some((event.pos, time));
                self.process_key_action_normal(settled.action, event).await;
                return;
            }
        }
        self.process_key_action_now(&action, event, key.is_combo, time).await;
    }

    /// What holding `key_action` does, for a key that is not left undecided.
    fn held_role(&self, key_action: &KeyAction) -> Action {
        match key_action {
            KeyAction::Single(action) => *action,
            KeyAction::TapHold(..) if self.keymap.typing_hold(key_action).is_some() => Action::No,
            KeyAction::TapHold(..) | KeyAction::Morse(_) => Self::action_from_pattern(self.keymap, key_action, HOLD),
            _ => Action::No,
        }
    }

    /// Put a tap-hold key at the front of the line until its role is known.
    pub(crate) fn leave_undecided(
        &mut self,
        key_action: &KeyAction,
        event: KeyboardEvent,
        time: Instant,
        rules: TypingHold,
    ) {
        let quick_tap = Self::quick_tap_window(self.keymap, key_action).unwrap_or_default();
        let key = WaitingKey {
            event,
            action: *key_action,
            is_combo: false,
            time,
            look_up_again: false,
            stage: Stage::Undecided {
                rules,
                hold_timeout: Self::morse_timeout(self.keymap, key_action, true),
                typing: self.is_typing(time),
                repeats_tap: self.last_tap.is_some_and(|(pos, released)| {
                    pos == event.pos && time.saturating_duration_since(released) <= quick_tap
                }),
            },
        };
        // The key left the line to get here, so there is room.
        let _ = self.waiting.insert(0, key);
    }

    async fn press_settled_role(&mut self, key: &WaitingKey, is_tap: bool) {
        let KeyAction::TapHold(tap, hold, _) = key.action else {
            return;
        };
        let action = if is_tap { tap } else { hold };
        let pos = key.event.pos;
        self.event_time = key.time;
        if !is_tap && pauses_the_typing_clock(action) {
            self.typing.pauser_pressed(pos, key.time);
        }
        self.settled_keys.retain(|s| s.pos != pos);
        let _ = self.settled_keys.push(SettledKey { pos, action, is_tap });
        self.with_modifiers = ModifierCombination::new();
        self.process_key_action_normal(action, key.event).await;
    }

    /// Whether text is being typed at `at`; never while Ctrl, Alt or Gui is held.
    pub(crate) fn is_typing(&self, at: Instant) -> bool {
        !has_shortcut_modifier(self.held_modifiers) && self.typing.is_typing(at, self.keymap.typing_pause())
    }

    /// Tell the typing state that `key` went down.
    pub(crate) fn note_typed_key(&mut self, key: HidKeyCode) {
        if key.is_modifier() || has_shortcut_modifier(self.held_modifiers) {
            return;
        }
        if types_text(key) && !has_shortcut_modifier(self.with_modifiers) {
            self.typing.text(self.event_time);
        } else {
            self.typing.unsure();
        }
    }
}
