//! Windows x64's verified camera render entry points.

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
      Self::for_2498(image, base).or_else(|| Self::for_2653(image, base))
   }

   fn for_2498(image: &Image<'_>, base: usize) -> Option<Self> {
      let bytes = |rva, expected: &[u8]| {
         guarded_code(image, base + rva, expected)
      };
      let call = |rva, expected: &[u8], target_rva| {
         guarded_call(image, base + rva, expected, base + target_rva)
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
      Some(Self::new([frame, dimensions, minimap, badge, backdrop], functions, into_any))
   }

   fn for_2653(image: &Image<'_>, base: usize) -> Option<Self> {
      let bytes = |rva, expected: &[u8]| guarded_code(image, base + rva, expected);
      let call = |rva, expected: &[u8], target_rva| {
         guarded_call(image, base + rva, expected, base + target_rva)
      };
      // The development executable retains the participant record, native
      // media selectors and the two pan lanes. The Divs occupy new slots.
      call(0x0591_FBE5, &[0x80, 0x7a, 0x13, 0, 0x74, 0x11, 0x48, 0x8b, 0x52, 8,
         0x48, 0x89, 0xf1, 0x45, 0x31, 0xc0], 0x0590_9B10)?;
      bytes(0x059C_7B44, &[0x0f, 0x28, 0xf8])?;
      bytes(0x059C_7BAA, &[0x44, 0x0f, 0x28, 0xc0])?;
      bytes(0x0590_F80E, &[0x48, 0x83, 0x26, 0])?;
      let frame = call(0x059C_7BD5, &[0x48, 0x89, 0x74, 0x24, 0x20, 0x48, 0x89, 0xf9,
         0x41, 0xb0, 1, 0x41, 0x0f, 0x28, 0xd9], 0x0590_F712)?;
      let dimensions = call(0x0595_5B68, &[0x48, 0x8b, 0x50, 0x20, 0x48, 0x8d, 0x4d,
         0xc0, 0x41, 0xb0, 1, 0x49, 0x89, 0xf1], 0x0590_9B10)?;
      let minimap = call(0x0595_5F0D, &[0x41, 0xb0, 1, 0x41, 0xb1, 1], 0x0570_AE82)?;
      let badge = call(0x0576_C9E9, &[0x48, 0x8d, 0x8d, 0xc0, 2, 0, 0, 0x48, 0x8d,
         0x95, 0xf0, 0x0c, 0, 0], 0x0C7A_41C0)?;
      call(0x0599_633B, &[0x48, 0x8d, 0x95, 0x60, 7, 0, 0], 0x0576_2ACD)?;
      let backdrop = call(0x0599_637A, &[0x48, 0x8d, 0x8d, 0x60, 7, 0, 0, 0x48, 0x8d,
         0x95, 0x50, 0x0d, 0, 0, 0x4c, 0x8d, 0x8d, 0, 5, 0, 0], 0x0577_269E)?;
      let functions = [
         frame.1,
         dimensions.1,
         call(0x0599_26CA, &[0x48, 0x8d, 0x4d, 0x30], 0x0000_9DB9)?.1,
         call(0x0599_26E2, &[0x48, 0x8d, 0x8d, 0x50, 0x0d, 0, 0, 0x6a, 0x0b, 0x41,
            0x58, 0x48, 0x8d, 0x5d, 0x30, 0x49, 0x89, 0xd9], 0x056E_07C8)?.1,
         call(0x0599_2701, &[0x48, 0x89, 0x5c, 0x24, 0x20, 0x48, 0x8d, 0x8d, 0x60, 7, 0, 0,
            0x4c, 0x8d, 0x85, 0x50, 0x0d, 0, 0, 0x4c, 0x89, 0xe2, 0x49, 0x89, 0xf9],
            0x0569_7B08)?.1,
         call(0x0595_5F2E, &[0x48, 0x8d, 0x8d, 0x88, 6, 0, 0, 0x48, 0x89, 0xf2],
            0x09E1_D030)?.1,
         call(0x0595_6AFB, &[0x48, 0x8d, 0x8d, 0x90, 7, 0, 0], 0x0003_1B64)?.1,
         bytes(0x059C_769C, &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54])?,
         call(0x057C_D08A, &[0x48, 0x89, 0xf1], 0x0595_59AF)?.1,
      ];
      let into_any = call(0x057C_D092, &[0x48, 0x89, 0xd9, 0x48, 0x89, 0xf2], 0x0C7A_3250)?.1;
      bytes(0x0C7A_3250, &[0xe9, 0x0b, 0xac, 0xeb, 0xff])?;
      Some(Self::new([frame, dimensions, minimap, badge, backdrop], functions, into_any))
   }

   fn new(calls: [(usize, usize); 5], functions: [usize; 9], into_any: usize) -> Self {
      let _ = (functions, into_any);
      Self {
         calls,
         #[cfg(target_os = "windows")]
         functions,
         #[cfg(target_os = "windows")]
         into_any,
      }
   }
}

fn guarded_code(image: &Image<'_>, at: usize, expected: &[u8]) -> Option<usize> {
   (image.is_code(at) && image.read(at, expected.len()) == Some(expected)).then_some(at)
}

fn guarded_call(image: &Image<'_>, at: usize, prefix: &[u8], expected: usize) -> Option<(usize, usize)> {
   let site = guarded_code(image, at, prefix)? + prefix.len();
   let bytes = image.read(site, 5)?;
   if bytes[0] != 0xe8 {
      return None;
   }
   let displacement = i32::from_le_bytes(bytes[1..].try_into().ok()?);
   let target = (site + 5).checked_add_signed(displacement as isize)?;
   (target == expected && image.is_code(target)).then_some((site, target))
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
