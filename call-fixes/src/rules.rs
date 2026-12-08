//! Rule types for positioning desktop call surfaces.

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
   FocusedStream,
   FocusedParticipant,
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
pub enum Reference {
   Call,
   Stage,
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
pub enum Length {
   Pixels(f32),
   Fraction(f32),
}

#[cfg(not(target_arch = "wasm32"))]
impl Length {
   #[must_use]
   pub fn resolve(self, extent: f32) -> f32 {
      match self {
         Self::Pixels(px) => px,
         Self::Fraction(fraction) => fraction * extent,
      }
   }
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
pub struct Rule {
   pub relative_to:          Reference,
   pub inset:                [Length; 4],
   pub overlay_bottom_inset: Length,
   pub zoom_bottom_inset:    Option<Length>,
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
pub struct Rules {
   pub base:                            Rule,
   pub when_members_collapsed:          Option<Rule>,
   pub member_row_top_from_call_bottom: Option<Length>,
   pub member_row_animation:            Option<MemberRowAnimation>,
   pub member_overlay_avoidance:        Option<MemberOverlayAvoidance>,
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
pub struct MemberRowAnimation {
   pub collapsed_top_from_call_bottom: Length,
   pub toggle_offset_from_row_top:     Length,
   pub hidden_controls_offset:         Option<Length>,
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
pub struct MemberOverlayAvoidance {
   pub gap:        Length,
   pub name_width: Length,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
   pub x:      f32,
   pub y:      f32,
   pub width:  f32,
   pub height: f32,
}

#[cfg(not(target_arch = "wasm32"))]
impl Rect {
   #[must_use]
   pub fn valid(self) -> bool {
      self.x.is_finite()
         && self.y.is_finite()
         && self.width.is_finite()
         && self.width > 0.0
         && self.height.is_finite()
         && self.height > 0.0
   }
}

#[cfg(not(target_arch = "wasm32"))]
impl Rule {
   #[must_use]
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

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
   pub version:     u8,
   pub stream:      Rules,
   pub participant: Option<Rules>,
}

pub const PROTOCOL_VERSION: u8 = 1;
