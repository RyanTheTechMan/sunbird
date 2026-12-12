//! Phoenix 2498 Apple silicon toolbar and redraw ABI.

use phoenix_hook::image::Image;
use phoenix_sigs::{index::Index, locate::gpui::view_notify};

use super::{Native, STACK_LEN, STACK_PTR};

pub(in crate::focused_stream) const TRAY_RESUME: u32 = 0x394F_C3F3; // ldrb w19, [sp, #0x3f0]
pub(in crate::focused_stream) const COMPACT_TRAY_RESUME: u32 = 0x4EA1_1C28; // mov v8.16b, v1.16b

pub(in crate::focused_stream) fn resolve(
   image: &Image<'_>,
   ix: &Index<'_>,
   stage: usize,
) -> Option<([usize; 2], Native)> {
   let base = super::super::arm64::phoenix_2498_base(image)?;
   if stage != base.checked_add(0x0343_B9B0)? {
      return None;
   }
   let words = |offset: usize, expected: &[u32]| {
      expected.iter().enumerate().all(|(i, &word)| {
         image.read_u32(base + offset + i * 4) == Some(word)
      })
   };
   if !words(0x0343_B694, &[0xA941_DFB8]) // focused view's Window and Context in x24, x23
      || !words(0x0342_4548, &[0xAA03_03F5, 0xAA02_03F9]) // tray Context and Window
      || !words(0x0342_4590, &[
         0xF940_02A2, // App from Context
         0x910F_C3E8, // return slot at sp+0x3f0
         0xAA14_03E0,
         0xAA19_03E1,
         0x97FF_BDDD, // evaluate the native toolbar animation
         TRAY_RESUME,
         0xBD43_FBE0, // slide at return slot +8
      ])
      || !words(0x0342_40A0, &[0x9739_1D53]) // capture the compact tray's Context and Window
      || !words(0x0026_B5EC, &[0xAA03_03F7, 0xAA02_03F5, 0xD65F_03C0])
      || !words(0x0342_40D8, &[
         0xF940_0062,
         0xAA15_03E1,
         0x97FF_BF04, // evaluate the same animation in the compact tray
         COMPACT_TRAY_RESUME, // slide in s1
      ])
   {
      return None;
   }
   let notify = base.checked_add(0x004E_9860)?;
   // The live plugin index may not resolve the notification closure. On the
   // verified executable, check the Window accessor and App method directly.
   if !words(0x0040_4DB8, &[
      0xF954_F008, // Window's entity stack length at +0x29e0
      0xB400_00A8,
      0xF954_EC09, // Window's entity stack pointer at +0x29d8
      0x8B08_0D28,
      0x297F_0500, // two u32s in the current entity
      0xD65F_03C0,
   ]) || !words(0x004E_9860, &[
      0xD104_C3FF,
      0xA90D_6FFC,
      0xA90E_67FA,
      0xA90F_5FF8,
      0xA910_57F6,
      0xA911_4FF4,
      0xA912_7BFD,
      0x9104_83FD,
      0xAA00_03F4, // live App in x0
      0x2903_0BE1, // entity generation and index in w1 and w2
      0x9102_03E8,
      0x9115_C000,
   ]) {
      return None;
   }
   if let Ok(view) = view_notify(ix)
      && (view.notify, view.entity_stack_ptr, view.entity_stack_len)
         != (notify, STACK_PTR, STACK_LEN)
   {
      return None;
   }
   // SAFETY: the build ID and instruction guards verify the App method.
   let native = unsafe { Native::from_address(notify, STACK_PTR, STACK_LEN) };
   Some(([base + 0x0342_45A4, base + 0x0342_40E4], native))
}
