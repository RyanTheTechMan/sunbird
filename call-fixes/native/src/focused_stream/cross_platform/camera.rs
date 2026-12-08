//! Windows x64's verified Phoenix 2498 camera render entry points.

use phoenix_hook::image::{Format, Image};

#[cfg(target_os = "windows")]
use std::{ffi::c_void, mem::MaybeUninit};
#[cfg(target_os = "windows")]
use super::{
   CloneModel, Controls, Dimensions, DropModel, IntoAny, Models, Native, OriginalFrame, Picture,
   ZoomEntity,
};

pub(in crate::focused_stream) struct Sites {
   pub calls: [(usize, usize); 5],
   #[cfg(target_os = "windows")]
   functions: [usize; 9],
   #[cfg(target_os = "windows")]
   into_any: usize,
}

pub(in crate::focused_stream) fn base(image: &Image<'_>) -> Option<usize> {
   if image.format != Format::Pe || image.pointer_width != 8 {
      return None;
   }
   image.segments.iter().filter(|section| section.executable)
      .map(|section| section.addr).min()?.checked_sub(0x1000)
}

impl Sites {
   pub fn resolve(image: &Image<'_>) -> Option<Self> {
      let base = base(image)?;
      let bytes = |rva, expected: &[u8]| {
         let at = base + rva;
         (image.is_code(at) && image.read(at, expected.len()) == Some(expected)).then_some(at)
      };
      let call = |rva, expected: &[u8], target_rva| {
         let at = bytes(rva, expected)? + expected.len();
         if image.read(at, 1)? != [0xe8] {
            return None;
         }
         let displacement = i32::from_le_bytes(image.read(at + 1, 4)?.try_into().ok()?);
         let target = (at + 5).checked_add_signed(displacement as isize)?;
         (target == base + target_rva && image.is_code(target)).then_some((at, target))
      };
      // Participant record: ready camera, user ID, and media selector zero.
      call(0x066E_785C, &[0x80, 0x7a, 0x13, 0, 0x74, 0x11, 0x48, 0x8b, 0x52, 8,
         0x48, 0x89, 0xf1, 0x45, 0x31, 0xc0], 0x069F_E410)?;
      let frame = call(0x067A_D1B3, &[0x48, 0x89, 0x74, 0x24, 0x20, 0x48, 0x8d, 0x8d,
         0x30, 6, 0, 0, 0x41, 0xb0, 1, 0x41, 0x0f, 0x28, 0xd9], 0x06A0_2DE1)?;
      // Animating the two pan axes leaves results in XMM7 and XMM8.
      bytes(0x067A_D132, &[0x0f, 0x28, 0xf8])?;
      bytes(0x067A_D198, &[0x44, 0x0f, 0x28, 0xc0])?;
      bytes(0x06A0_2EDD, &[0x48, 0x83, 0x26, 0])?; // absent frame slot
      let dimensions = call(0x0672_1505, &[0x48, 0x8b, 0x50, 0x20, 0x48, 0x8d, 0x4d,
         0xc0, 0x41, 0xb0, 1, 0x49, 0x89, 0xf1], 0x069F_E410)?;
      let minimap = call(0x0672_18AA, &[0x41, 0xb0, 1, 0x41, 0xb1, 1], 0x0689_1124)?;
      let badge = call(0x064B_A4DD, &[0x48, 0x8d, 0x8d, 0xa0, 5, 0, 0, 0x48, 0x8d,
         0x95, 0xd0, 0x0b, 0, 0], 0x004D_8070)?;
      // The styled outer tile is still in the input Div after background.
      call(0x0678_26B4, &[0x48, 0x8d, 0x95, 0xd0, 5, 0, 0], 0x064B_1B45)?;
      let backdrop = call(0x0678_26F3, &[0x48, 0x8d, 0x8d, 0xd0, 5, 0, 0, 0x48, 0x8d,
         0x95, 0xb0, 0x0b, 0, 0, 0x4c, 0x8d, 0x8d, 0x80, 9, 0, 0], 0x064C_11AC)?;
      // The model constructor calls consume a native String and ElementId.
      let functions = [
         frame.1,
         dimensions.1,
         bytes(0x00F0_BD97, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x4c, 0x89, 0xc7])?,
         bytes(0x0640_3FAF, &[0x55, 0x56, 0x48, 0x81, 0xec, 0x88, 0, 0, 0])?,
         bytes(0x063C_1139, &[0x55, 0x56, 0x48, 0x81, 0xec, 0x88, 0, 0, 0])?,
         bytes(0x0CF1_E7A0, &[0x55, 0x41, 0x56, 0x56, 0x57, 0x53])?,
         bytes(0x00F8_A110, &[0x55, 0x48, 0x83, 0xec, 0x30])?,
         bytes(0x067A_CC8A, &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54])?,
         bytes(0x0672_134C, &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54])?,
      ];
      let into_any = bytes(0x0CF2_EC00, &[0xe9, 0xab, 0x38, 0x42, 0xf3])?;
      let _ = (functions, into_any);
      Some(Self {
         calls: [frame, dimensions, minimap, badge, backdrop],
         #[cfg(target_os = "windows")]
         functions,
         #[cfg(target_os = "windows")]
         into_any,
      })
   }
}

#[cfg(target_os = "windows")]
type MakeString = unsafe extern "C" fn(*mut [usize; 3], *const u8, usize);
#[cfg(target_os = "windows")]
type MakeElementId = unsafe extern "C" fn(*mut [usize; 5], *const u8, usize, *const [usize; 3]);
#[cfg(target_os = "windows")]
type MakeModel = unsafe extern "C" fn(
   *mut ZoomEntity, *mut c_void, *mut [usize; 5], *mut c_void, *mut [usize; 3],
);

#[cfg(target_os = "windows")]
pub(super) struct ModelFactory {
   make_string: MakeString,
   make_id: MakeElementId,
   make_model: MakeModel,
}

#[cfg(target_os = "windows")]
impl Sites {
   pub fn bind(&self) -> Native {
      let [frame, dimensions, string, id, model, clone, release, picture, controls] = self.functions;
      // SAFETY: resolve verifies the Win64 return slots, arguments, and callees.
      unsafe {
         Native {
            original_frame: std::mem::transmute::<usize, OriginalFrame>(frame),
            dimensions: std::mem::transmute::<usize, Dimensions>(dimensions),
            model_factory: ModelFactory {
               make_string: std::mem::transmute::<usize, MakeString>(string),
               make_id: std::mem::transmute::<usize, MakeElementId>(id),
               make_model: std::mem::transmute::<usize, MakeModel>(model),
            },
            models: Models {
               create: create_model,
               clone: std::mem::transmute::<usize, CloneModel>(clone),
               release: std::mem::transmute::<usize, DropModel>(release),
            },
            picture: std::mem::transmute::<usize, Picture>(picture),
            controls: std::mem::transmute::<usize, Controls>(controls),
            into_any: std::mem::transmute::<usize, IntoAny>(self.into_any),
         }
      }
   }
}

#[cfg(target_os = "windows")]
unsafe extern "C" fn create_model(
   out: *mut ZoomEntity,
   label: *const u8,
   len: usize,
   window: *mut c_void,
   app: *mut c_void,
) {
   let factory = &super::NATIVE.get().expect("installed camera model").model_factory;
   let mut string = MaybeUninit::uninit();
   let mut id = MaybeUninit::uninit();
   let prefix = b"stream-zoom";
   // SAFETY: only native constructors allocate and consume the String and
   // ElementId. Both are passed exactly as in Phoenix's screen-share path.
   unsafe {
      (factory.make_string)(string.as_mut_ptr(), label, len);
      (factory.make_id)(id.as_mut_ptr(), prefix.as_ptr(), prefix.len(), string.as_ptr());
      (factory.make_model)(out, window, id.as_mut_ptr(), app, string.as_mut_ptr());
   }
}
