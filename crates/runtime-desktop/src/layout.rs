//! Plugin-owned geometry rules for native desktop UI surfaces.

use std::sync::{
   Mutex,
   PoisonError,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
   FocusedStream,
   FocusedParticipant,
}

impl Target {
   pub fn parse(name: &str) -> Option<Self> {
      match name {
         "call.focusedStream" => Some(Self::FocusedStream),
         "call.focusedParticipant" => Some(Self::FocusedParticipant),
         _ => None,
      }
   }

   pub fn supported(self) -> bool {
      match self {
         Self::FocusedStream | Self::FocusedParticipant => crate::focused_stream::supported(),
      }
   }
}

#[derive(Clone, Copy)]
pub enum Reference {
   Call,
   Stage,
}

#[derive(Clone, Copy)]
pub enum Length {
   Pixels(f32),
   Fraction(f32),
}

impl Length {
   pub fn resolve(self, extent: f32) -> f32 {
      match self {
         Self::Pixels(px) => px,
         Self::Fraction(fraction) => fraction * extent,
      }
   }
}

#[derive(Clone, Copy)]
pub struct Rule {
   pub relative_to: Reference,
   pub inset: [Length; 4],
   pub overlay_bottom_inset: Length,
   pub zoom_bottom_inset: Option<Length>,
}

#[derive(Clone, Copy)]
pub struct Rules {
   pub base:                            Rule,
   pub when_members_collapsed:          Option<Rule>,
   pub member_row_top_from_call_bottom: Option<Length>,
   pub member_row_animation:            Option<MemberRowAnimation>,
   pub member_overlay_avoidance:        Option<MemberOverlayAvoidance>,
}

#[derive(Clone, Copy)]
pub struct MemberRowAnimation {
   pub collapsed_top_from_call_bottom: Length,
   pub toggle_offset_from_row_top:     Length,
}

#[derive(Clone, Copy)]
pub struct MemberOverlayAvoidance {
   pub gap:        Length,
   pub name_width: Length,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
   pub x:      f32,
   pub y:      f32,
   pub width:  f32,
   pub height: f32,
}

impl Rect {
   pub fn valid(self) -> bool {
      self.x.is_finite()
         && self.y.is_finite()
         && self.width.is_finite()
         && self.width > 0.0
         && self.height.is_finite()
         && self.height > 0.0
   }
}

impl Rule {
   pub fn resolve(self, anchor: Rect) -> Option<Rect> {
      if !anchor.valid() {
         return None;
      }
      let [top, right, bottom, left] = self.inset;
      let left = left.resolve(anchor.width);
      let top = top.resolve(anchor.height);
      let rect = Rect {
         x:      anchor.x + left,
         y:      anchor.y + top,
         width:  anchor.width - left - right.resolve(anchor.width),
         height: anchor.height - top - bottom.resolve(anchor.height),
      };
      rect.valid().then_some(rect)
   }
}

struct Registration {
   id:     u64,
   owner:  String,
   target: Target,
   rules:  Rules,
}

struct Registry {
   next:    u64,
   entries: Vec<Registration>,
}

impl Registry {
   const fn new() -> Self {
      Self {
         next:    1,
         entries: Vec::new(),
      }
   }

   fn set(&mut self, owner: &str, target: Target, rules: Rules) -> u64 {
      let id = self.next;
      self.next += 1;
      self.entries.push(Registration {
         id,
         owner: owner.to_owned(),
         target,
         rules,
      });
      id
   }

   fn update(&mut self, id: u64, rules: Rules) -> bool {
      let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
         return false;
      };
      entry.rules = rules;
      true
   }

   fn retain(&mut self, keep: impl FnMut(&Registration) -> bool) -> bool {
      let before = self.entries.len();
      self.entries.retain(keep);
      self.entries.len() != before
   }

   fn current(&self, target: Target) -> Option<Rules> {
      self.entries.iter().rfind(|entry| entry.target == target).map(|entry| entry.rules)
   }
}

static RULES: Mutex<Registry> = Mutex::new(Registry::new());

pub fn current(target: Target) -> Option<Rules> {
   RULES.lock().unwrap_or_else(PoisonError::into_inner).current(target)
}

pub fn set(owner: &str, target: Target, rules: Rules) -> u64 {
   let id = RULES.lock().unwrap_or_else(PoisonError::into_inner).set(owner, target, rules);
   crate::accessories::invalidate_discord_windows();
   id
}

pub fn update(id: u64, rules: Rules) {
   let changed = RULES.lock().unwrap_or_else(PoisonError::into_inner).update(id, rules);
   if changed {
      crate::accessories::invalidate_discord_windows();
   }
}

fn remove(keep: impl FnMut(&Registration) -> bool) {
   let changed = RULES.lock().unwrap_or_else(PoisonError::into_inner).retain(keep);
   if changed {
      crate::accessories::invalidate_discord_windows();
   }
}

pub fn release(id: u64) {
   remove(|entry| entry.id != id);
}

pub fn unload(owner: &str) {
   remove(|entry| entry.owner != owner);
}

#[cfg(test)]
#[expect(clippy::float_cmp, reason = "synthetic layout fixtures have exact expected pixel values")]
mod tests {
   use super::*;

   const TARGET: Target = Target::FocusedStream;
   const ANCHOR: Rect = Rect { x: 4.0, y: 8.0, width: 1000.0, height: 500.0 };
   const ZERO: Length = Length::Pixels(0.0);
   const FULL: Rule = Rule {
      relative_to: Reference::Call,
      inset: [ZERO; 4],
      overlay_bottom_inset: ZERO,
      zoom_bottom_inset: None,
   };
   const RIGHT: Rule = Rule {
      relative_to: Reference::Call,
      inset: [Length::Pixels(16.0), Length::Pixels(16.0), ZERO, Length::Fraction(0.5)],
      ..FULL
   };

   #[test]
   fn rule_resolves_inside_its_anchor_and_tracks_resize() {
      assert_eq!(FULL.resolve(ANCHOR), Some(ANCHOR));
      assert_eq!(RIGHT.resolve(ANCHOR), Some(Rect { x: 504.0, y: 24.0, width: 484.0, height: 484.0 }));
      let smaller = Rect { width: 500.0, ..ANCHOR };
      assert_eq!(RIGHT.resolve(smaller).unwrap().x, 254.0);
      assert!(RIGHT.resolve(Rect { width: 30.0, ..ANCHOR }).is_none());
      assert!(RIGHT.resolve(Rect { height: f32::NAN, ..ANCHOR }).is_none());
   }

   #[test]
   fn updates_keep_precedence_and_removal_restores_the_previous_rule() {
      let mut rules = Registry::new();
      let full = Rules {
         base: FULL,
         when_members_collapsed: None,
         member_row_top_from_call_bottom: None,
         member_row_animation: None,
         member_overlay_avoidance: None,
      };
      let right = Rules { base: RIGHT, when_members_collapsed: None, ..full };
      let first = rules.set("one", TARGET, full);
      let second = rules.set("two", TARGET, right);
      assert!(rules.update(first, full));
      assert_eq!(rules.current(TARGET).unwrap().base.resolve(ANCHOR), RIGHT.resolve(ANCHOR));
      assert!(rules.retain(|entry| entry.id != second));
      assert!(!rules.update(second, right));
      assert_eq!(rules.current(TARGET).unwrap().base.resolve(ANCHOR), Some(ANCHOR));
      assert!(rules.retain(|entry| entry.owner != "one"));
      assert!(rules.current(TARGET).is_none());
   }
}
