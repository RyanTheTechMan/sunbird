//! Win64 toolbar and redraw ABI.

use phoenix_hook::image::Image;
use phoenix_sigs::{index::Index, locate::gpui::view_notify};

use super::{Native, STACK_LEN, STACK_PTR};
use crate::focused_stream::camera::windows::base;

pub(in crate::focused_stream) fn resolve(
   image: &Image<'_>,
   ix: &Index<'_>,
   stage: usize,
) -> Option<((usize, usize), Native)> {
   let base = base(image)?;
   if stage == base + 0x0597_D94B {
      return for_2653(image, ix, base);
   }
   let bytes = |rva, expected: &[u8]| {
      let at = base + rva;
      image.is_code(at) && image.read(at, expected.len()) == Some(expected)
   };
   if stage != base + 0x0676_5B34
      // The stage keeps Window and Context at rbp+0x5a0 and +0x5a8.
      || !bytes(0x0676_5635, &[0x4c, 0x8b, 0xbd, 0xa8, 5, 0, 0, 0x4c, 0x8b, 0x8d, 0xa0, 5, 0, 0])
      // The tray passes its output, view state, Window, and App. The caller
      // then reads the returned slide from the new structure at +8.
      || !bytes(0x0671_2293, &[0x4d, 0x8b, 0x0c, 0x24, 0x48, 0x8d, 0xbd, 0x40, 4, 0, 0])
      || !bytes(0x0671_22A8, &[0x48, 0x89, 0xda, 0x49, 0x89, 0xf0, 0xe8, 0x75, 0x7c, 0xfd,
         0xff, 0x8a, 0x1f, 0xf3, 0x0f, 0x10, 0x47, 8])
      || !bytes(0x066E_9FE2, &[0x44, 0x88, 0x36, 0xf3, 0x0f, 0x11, 0x76, 4, 0xf3, 0x0f, 0x11, 0x7e, 8])
      // GPUI Window's current view uses the verified render stack fields.
      || !bytes(0x0035_C7E4, &[0x48, 0x8b, 0x91, 0xe0, 0x29, 0, 0, 0x48, 0x85, 0xd2, 0x74, 0x14,
         0x48, 0x8b, 0x89, 0xd8, 0x29, 0, 0, 0x8b, 0x44, 0xd1, 0xf8, 0x8b, 0x54, 0xd1, 0xfc])
      // App::notify saves its App and two entity arguments before lookup.
      || !bytes(0x003C_C506, &[0x45, 0x89, 0xc1, 0x41, 0x89, 0xd0, 0x48, 0x89, 0xce, 0x89, 0x95,
         0x80, 0, 0, 0, 0x44, 0x89, 0x8d, 0x84, 0, 0, 0])
   {
      return None;
   }
   let notify = base + 0x003C_C4E0;
   if let Ok(view) = view_notify(ix)
      && (view.notify, view.entity_stack_ptr, view.entity_stack_len) != (notify, STACK_PTR, STACK_LEN)
   {
      return None;
   }
   // SAFETY: the image's verified accessor and App argument layout agree.
   let native = unsafe { Native::from_address(notify, STACK_PTR, STACK_LEN) };
   Some(((base + 0x0671_22AE, base + 0x066E_9F28), native))
}

fn for_2653(
   image: &Image<'_>,
   ix: &Index<'_>,
   base: usize,
) -> Option<((usize, usize), Native)> {
   let bytes = |rva, expected: &[u8]| {
      let at = base + rva;
      image.is_code(at) && image.read(at, expected.len()) == Some(expected)
   };
   let notify = base + 0x09D8_D890;
   let stack_ptr = 0x2c68;
   let stack_len = 0x2c70;
   // Window and Context use the same stage slots. The tray's result still
   // stores its slide at +8, but the saved Window stack has moved.
   if !bytes(0x0597_D44C, &[0x4c, 0x8b, 0xbd, 0xa8, 5, 0, 0, 0x4c, 0x8b, 0x8d, 0xa0, 5, 0, 0])
      || !bytes(0x0594_A594, &[0x4d, 0x8b, 0x0c, 0x24, 0x48, 0x8d, 0xbd, 0xe0, 4, 0, 0])
      || !bytes(0x0594_A5A9, &[0x48, 0x89, 0xda, 0x49, 0x89, 0xf0, 0xe8, 0xe8, 0x97, 0xfd,
         0xff, 0x8a, 0x1f, 0xf3, 0x0f, 0x10, 0x47, 8])
      || !bytes(0x0592_3E56, &[0x44, 0x88, 0x36, 0xf3, 0x0f, 0x11, 0x76, 4, 0xf3, 0x0f, 0x11, 0x7e, 8])
      || !bytes(0x09DB_C8F4, &[0x48, 0x8b, 0x91, 0x70, 0x2c, 0, 0, 0x48, 0x85, 0xd2])
      || !bytes(0x09DB_C900, &[0x48, 0x8b, 0x89, 0x68, 0x2c, 0, 0, 0x8b, 0x44, 0xd1, 0xf8,
         0x8b, 0x54, 0xd1, 0xfc])
      || !bytes(0x09D8_D8B3, &[0x45, 0x89, 0xc6, 0x41, 0x89, 0xd7, 0x48, 0x89, 0xcf,
         0x89, 0x55, 0x60, 0x44, 0x89, 0x45, 0x64])
   {
      return None;
   }
   if let Ok(view) = view_notify(ix)
      && (view.notify, view.entity_stack_ptr, view.entity_stack_len) != (notify, stack_ptr, stack_len)
   {
      return None;
   }
   // SAFETY: the direct Window accessor and App call guard agree.
   let native = unsafe { Native::from_address(notify, stack_ptr, stack_len) };
   Some(((base + 0x0594_A5AF, base + 0x0592_3D9C), native))
}
