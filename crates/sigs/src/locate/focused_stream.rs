//! Finds the inline call and stream renderers across desktop Phoenix builds.
//!
//! These accessibility IDs live in the Rust UI code on macOS, Windows, and
//! Linux. A locator fails closed when an ID disappears or stops identifying a
//! unique renderer.

use phoenix_hook::image::Format;

use crate::{
   Found,
   index::{Func, Index, Isa, Native, Op},
};

#[cfg(desktop_locators)]
use iced_x86::Mnemonic;

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Deserialize, serde::Serialize)]
pub struct InlinePath {
   pub spacer:    usize,
   pub entry:     usize,
   pub return_to: usize,
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Deserialize, serde::Serialize)]
pub struct MemberStripPath {
   pub geometry:  usize,
   pub return_to: usize,
}

/// Whether the runtime has a focused call adapter for this binary.
#[must_use]
pub const fn supports_platform(isa: Isa, format: Format) -> bool {
   matches!(
      (isa, format),
      (Isa::Aarch64, Format::MachO)
         | (Isa::X86_64 { win64: true }, Format::Pe)
         | (Isa::X86_64 { win64: false }, Format::Elf)
   )
}

/// Geometry immediately before the focused member strip iterates its tiles.
/// The guards cover the saved caller, tile dimensions, and item count slots.
#[cfg(desktop_locators)]
pub fn member_strip_path(ix: &Index<'_>) -> Found<MemberStripPath> {
   let strip = ix.literal(b"focused-strip-tiles").one("focused member strip renderer")?;
   let (prefix, shape): (&[u8], &[u8]) = match ix.isa {
      Isa::Aarch64 => (
         &[0xfd, 0x7b, 0x06, 0xa9, 0xfd, 0x83, 0x01, 0x91, 0xff, 0x43, 0x07, 0xd1],
         &[0xe1, 0x03, 0x0f, 0x2d, 0xe8, 0xa7, 0x43, 0xa9,
           0x09, 0x15, 0x09, 0x8b, 0xea, 0xc3, 0x00, 0x91,
           0x4a, 0x61, 0x00, 0x91, 0xeb, 0x27, 0x40, 0xf9],
      ),
      Isa::X86_64 { win64: true } => (
         &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53,
           0x48, 0x81, 0xec, 0x28, 0x02, 0x00, 0x00, 0x48, 0x8d, 0xac, 0x24, 0x80, 0x00, 0x00, 0x00],
         &[0xf3, 0x0f, 0x11, 0x40, 0x04, 0x48, 0x8d, 0x4d, 0x48, 0x4c, 0x8b, 0x41, 0xf0,
           0x4c, 0x8b, 0x49, 0xf8, 0x49, 0xc1, 0xe1, 0x05],
      ),
      Isa::X86_64 { win64: false } => (
         &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x53,
           0x48, 0x81, 0xec, 0xe8, 0x01, 0x00, 0x00],
         &[0xf3, 0x0f, 0x11, 0x40, 0x04, 0x48, 0x8d, 0x8c, 0x24, 0x38, 0x01, 0x00, 0x00,
           0x48, 0x8b, 0x51, 0xf0, 0x48, 0x8b, 0x79, 0xf8, 0x48, 0xc1, 0xe7, 0x05],
      ),
      _ => return Err("no member strip geometry adapter for this ISA".to_owned()),
   };
   let (prefix_offset, write_size) = match ix.isa {
      Isa::Aarch64 => (12, 4),
      _ => (0, 5),
   };
   if ix.image.read(strip.start + prefix_offset, prefix.len()) != Some(prefix) {
      return Err("member strip call frame changed".to_owned());
   }
   let body = ix.image.read(strip.start, strip.size()).ok_or("member strip code unavailable")?;
   let mut candidates = body.windows(shape.len()).enumerate().filter(|(_, bytes)| *bytes == shape);
   let (offset, _) = candidates.next().ok_or("member strip geometry changed")?;
   if candidates.next().is_some() {
      return Err("member strip geometry matched more than once".to_owned());
   }
   let geometry = strip.start + offset + write_size;

   let layout = call_layout(ix)?;
   let return_to = if matches!(ix.isa, Isa::X86_64 { win64: false }) {
      // Linux dispatches the strip through the GOT. The verified continuation
      // restores two arguments and reads the row's Y in the focused renderer.
      let continuation = [
         0x48, 0x83, 0xc4, 0x10, 0x48, 0x8d, 0xbc, 0x24, 0xe0, 0, 0, 0,
         0xf3, 0x0f, 0x10, 0x44, 0x24, 0x34,
      ];
      let body = ix.image.read(layout.start, layout.size()).ok_or("focused layout code unavailable")?;
      let mut sites = body.windows(6 + continuation.len()).enumerate().filter_map(|(offset, op)| {
         (op.starts_with(&[0xff, 0x15]) && op[6..] == continuation).then_some(layout.start + offset + 6)
      });
      sites.next().filter(|_| sites.next().is_none())
   } else {
      let steps = layout.steps();
      let mut calls = steps.windows(2).filter(|pair| {
         matches!(pair[0].op, Op::Call(addr) if addr == strip.start)
      });
      let first = calls.next().map(|pair| pair[1].at);
      first.filter(|_| calls.next().is_none())
   }.ok_or("focused call did not identify the member strip caller")?;
   Ok(MemberStripPath { geometry, return_to })
}

/// The main inline stream's spacer and tile call.
///
/// The same builder is also used by other tiles, and the inputs have been rounded or
/// scaled since the fitting pass, so neither the builder nor its size is an id.
#[cfg(desktop_locators)]
pub fn inline_path(ix: &Index<'_>) -> Found<InlinePath> {
   let layout = call_layout(ix)?;
   let stage = geometry_ready(ix)?;
   let tile = call_tile_builder(ix)?.start;
   let spacer_load: &[u8] = match ix.isa {
      Isa::Aarch64 => &[0xe0, 0xe7, 0x40, 0xbd], // ldr s0, [sp, #0xe4]
      Isa::X86_64 { win64: true } => &[0xf3, 0x0f, 0x10, 0x8d, 0xec, 0x02, 0x00, 0x00],
      Isa::X86_64 { win64: false } => &[0xf3, 0x0f, 0x10, 0x44, 0x24, 0x4c],
      _ => return Err("no inline stream adapter for this ISA".to_owned()),
   };
   let steps = layout.steps();
   let mut matches = Vec::new();
   for spacer in steps.iter().filter(|step| step.at > stage) {
      if ix.image.read(spacer.at, spacer_load.len()) != Some(spacer_load) {
         continue;
      }
      // The spacer is built just before a call through two small wrappers.
      // Require that chain to end at the accessibility-marked tile builder.
      for pair in steps.windows(2).filter(|pair| {
         pair[0].at > spacer.at && pair[0].at - spacer.at <= 0xa0
      }) {
         let Op::Call(entry) = pair[0].op else { continue };
         if leads_to_tile(ix, entry, tile) {
            matches.push(InlinePath { spacer: spacer.at, entry, return_to: pair[1].at });
         }
      }
   }
   match matches.as_slice() {
      [path] => Ok(*path),
      _ => Err(format!("primary inline stream path matched {} times", matches.len())),
   }
}

#[cfg(desktop_locators)]
fn leads_to_tile(ix: &Index<'_>, entry: usize, tile: usize) -> bool {
   let small_wrapper = |addr| ix.function(addr).filter(|func| {
      func.start == addr && func.size() <= 0x400
   });
   small_wrapper(entry).is_some_and(|wrapper| wrapper.calls().into_iter().any(|callee| {
      callee == tile || small_wrapper(callee).is_some_and(|inner| inner.calls().contains(&tile))
   }))
}

pub fn call_layout<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   ix.literal(b"focused-strip-popout")
      .one("focused call layout renderer")
}

/// The zoomed picture used by a focused stream and by its pop-out viewer.
/// Both IDs must still be loaded by the same renderer after a Phoenix update.
pub fn zoom_picture<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   let picture = ix
      .literal(b"stream-zoom-picture")
      .one("stream zoom picture renderer")?;
   let scale = ix
      .literal(b"stream-zoom-scale")
      .one("stream zoom scale renderer")?;
   if picture.start != scale.start {
      return Err("stream zoom picture and scale moved to different renderers".to_owned());
   }
   Ok(picture)
}

/// The call tile applies its animated lift to the native zoom panel.
pub fn zoom_lift(ix: &Index<'_>) -> Found<usize> {
   let tile = call_tile_builder(ix)?;
   let lift = ix.literal(b"stream-zoom-lift")
      .filter(|func| func.start == tile.start)
      .one("call tile zoom lift")?;
   // Linux hands the animation scalar to the stream overlay child, which
   // scales it and makes the same bottom margin call as the other builds.
   let renderer = if matches!(ix.isa, Isa::X86_64 { win64: false }) {
      stream_overlay(ix)?
   } else {
      lift
   };
   let matches: Vec<_> = renderer.steps().into_iter().filter_map(|step| {
      let Op::Call(setter) = step.op else { return None };
      let is_lift = match ix.isa {
         Isa::Aarch64 => ix.image.read_u32(step.at - 8) == Some(0x1e20_0960)
            && ix.image.read_u32(setter + 0x20) == Some(0x1e26_0108)
            && ix.image.read_u32(setter + 0x24) == Some(0xd360_7d08)
            && ix.image.read_u32(setter + 0x28) == Some(0xf901_1408),
         Isa::X86_64 { win64: true } => {
            ix.image.read(step.at - 4, 4) == Some(&[0x41, 0x0f, 0x28, 0xd1][..])
               && ix.image.read(setter + 0x2b, 15) == Some(&[
                  0x66, 0x0f, 0x7e, 0xf1, 0x48, 0xc1, 0xe1, 0x20,
                  0x48, 0x89, 0x88, 0x28, 2, 0, 0,
               ][..])
         },
         Isa::X86_64 { win64: false } => {
            ix.image.read(step.at - 3, 3) == Some(&[0x0f, 0x28, 0xc1][..])
               && ix.image.read(setter + 0x1f, 15) == Some(&[
                  0x66, 0x0f, 0x7e, 0xc1, 0x48, 0xc1, 0xe1, 0x20,
                  0x48, 0x89, 0x88, 0x28, 2, 0, 0,
               ][..])
         },
         _ => false,
      };
      is_lift.then_some(step.at)
   }).collect();
   match matches.as_slice() {
      [site] => Ok(*site),
      _ => Err(format!("stream zoom lift setter matched {} times", matches.len())),
   }
}

/// The name badge's bottom inset setter in the call stream overlay.
pub fn name_bottom(ix: &Index<'_>) -> Found<usize> {
   let overlay = stream_overlay(ix)?;
   let mut matches = Vec::new();
   let children = overlay.calls().into_iter().filter_map(|entry| ix.function(entry));
   for div in std::iter::once(overlay).chain(children) {
      for step in div.steps() {
         let Op::Call(style) = step.op else { continue };
         let is_bottom = match ix.isa {
            Isa::Aarch64 => ix.image.read_u32(style + 0x20) == Some(0x1e26_0108)
               && ix.image.read_u32(style + 0x24) == Some(0xd360_7d08)
               && ix.image.read_u32(style + 0x28) == Some(0xf900_ec08),
            Isa::X86_64 { win64: false } => {
               ix.image.read(step.at - 3, 3) == Some(&[0x0f, 0x28, 0xc1][..])
                  && ix.image.read(style + 0x1f, 15) == Some(&[
                  0x66, 0x0f, 0x7e, 0xc1, 0x48, 0xc1, 0xe1, 0x20,
                  0x48, 0x89, 0x88, 0xd8, 1, 0, 0,
               ][..])
            },
            Isa::X86_64 { win64: true } => {
               ix.image.read(step.at - 3, 3) == Some(&[0x0f, 0x28, 0xd7][..])
                  && ix.image.read(style + 0x2b, 15) == Some(&[
                  0x66, 0x0f, 0x7e, 0xf1, 0x48, 0xc1, 0xe1, 0x20,
                  0x48, 0x89, 0x88, 0xd8, 1, 0, 0,
               ][..])
            },
            _ => false,
         };
         if is_bottom {
            matches.push(step.at);
         }
      }
   }
   matches.sort_unstable();
   matches.dedup();
   match matches.as_slice() {
      [site] => Ok(*site),
      _ => Err(format!("stream name bottom setter matched {} times", matches.len())),
   }
}

/// The badge's own margin setter, before the name and zoom become siblings
/// in the outer stream overlay row.
pub fn name_badge(ix: &Index<'_>) -> Found<usize> {
   name_badge_after(ix, name_bottom(ix)?)
}

/// Locates the inner badge after a previously verified outer inset setter.
pub fn name_badge_after(ix: &Index<'_>, bottom: usize) -> Found<usize> {
   let renderer = ix.function(bottom).ok_or("missing stream name renderer")?;
   let mut matches = renderer.steps().into_iter().filter_map(|step| {
      let Op::Call(setter) = step.op else { return None };
      if step.at <= bottom || step.at - bottom > 0x200 {
         return None;
      }
      let margin_right = match ix.isa {
         Isa::Aarch64 => ix.image.read_u32(step.at - 4) == Some(0x4ea8_1d00)
            && ix.image.read_u32(setter + 0x20) == Some(0x1e26_0108)
            && ix.image.read_u32(setter + 0x24) == Some(0xd360_7d08)
            && ix.image.read_u32(setter + 0x28) == Some(0xf901_1008),
         Isa::X86_64 { win64: true } => {
            ix.image.read(step.at - 3, 3) == Some(&[0x0f, 0x28, 0xd6][..])
               && ix.image.read(setter + 0x2b, 15) == Some(&[
                  0x66, 0x0f, 0x7e, 0xf1, 0x48, 0xc1, 0xe1, 0x20,
                  0x48, 0x89, 0x88, 0x20, 2, 0, 0,
               ][..])
         },
         Isa::X86_64 { win64: false } => {
            ix.image.read(step.at - 6, 6) == Some(&[0xf3, 0x0f, 0x10, 0x44, 0x24, 8][..])
               && ix.image.read(setter + 0x1f, 15) == Some(&[
                  0x66, 0x0f, 0x7e, 0xc1, 0x48, 0xc1, 0xe1, 0x20,
                  0x48, 0x89, 0x88, 0x20, 2, 0, 0,
               ][..])
         },
         _ => false,
      };
      margin_right.then_some(step.at)
   });
   match (matches.next(), matches.next()) {
      (Some(site), None) => Ok(site),
      _ => Err("stream badge margin setter is missing or ambiguous".to_owned()),
   }
}

fn stream_overlay<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   ix.literal(b"stream-options-sr-{}-{}").one("stream tile overlay renderer")
}

/// The call tile builder in the focused call layout.
///
/// Phoenix includes an older tile with this label, so require the builder to sit beside the
/// focused layout's renderer instead of accepting either copy.
pub fn call_tile_builder<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   let layout = call_layout(ix)?;
   ix.literal(b"CALL_TILE_A11Y_LABEL_STREAM")
      .filter(|func| func.start > layout.start && func.start - layout.start < 0x20000)
      .one("focused call tile builder")
}

/// The stream video tile rendered inside a call.
pub fn tile_video_ready<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   ix.literal(b"stream-tile-video-ready")
      .one("call stream video tile renderer")
}

/// The first instruction after Phoenix calculates the usable height and fitted size.
///
/// The layout's incoming height still
/// includes call chrome, so a hook at its entry would enlarge the tile too
/// far. macOS and Windows call a small geometry helper; Linux inlines it.
/// Constrain the search to the focused call layout and verify its surrounding
/// instruction shape, failing closed if a compiler update changes that shape.
#[cfg(desktop_locators)]
pub fn geometry_ready(ix: &Index<'_>) -> Found<usize> {
   let layout = call_layout(ix)?;
   let steps = layout.steps();
   let mut sites = Vec::new();
   for (i, step) in steps.iter().enumerate() {
      if !matches!(step.op, Op::Imm { value: 2, .. }) {
         continue;
      }
      match ix.isa {
         Isa::Aarch64 => {
            // The helper's five floats are ready just after the call. The
            // selection of stream layout mode 2 follows a few comparisons.
            let Some((call_index, callee)) = i.checked_sub(5).and_then(|start| {
               steps[start..i].iter().enumerate().find_map(|(j, before)| {
                  let Op::Call(callee) = before.op else {
                     return None;
                  };
                  Some((start + j, callee))
               })
            }) else {
               continue;
            };
            let Some(helper) = ix.function(callee) else {
               continue;
            };
            if !(100..=500).contains(&helper.size()) || !helper.calls().is_empty() {
               continue;
            }
            if call_index + 5 != i {
               continue;
            }
            sites.push(steps[call_index + 1].at);
         },
         Isa::X86_64 { win64: true } => {
            let Some(before) = i.checked_sub(1).and_then(|j| steps.get(j)) else {
               continue;
            };
            let Op::Call(callee) = before.op else {
               continue;
            };
            let Some(helper) = ix.function(callee) else {
               continue;
            };
            if !(200..=700).contains(&helper.size()) {
               continue;
            }
            sites.push(step.at);
         },
         Isa::X86_64 { win64: false } => {
            // The Linux compiler inlines the five-result geometry helper.
            // Eight consecutive scalar moves write its outputs immediately
            // before mode 2 is selected.
            if i < 8
               || !steps[i - 8..i]
                  .iter()
                  .all(|s| matches!(s.native, Native::X86(Mnemonic::Movss)))
            {
               continue;
            }
            sites.push(step.at);
         },
         _ => {},
      }
   }
   match sites.as_slice() {
      [site] => Ok(*site),
      _ => Err(format!(
         "focused geometry ready site matched {} times",
         sites.len()
      )),
   }
}
