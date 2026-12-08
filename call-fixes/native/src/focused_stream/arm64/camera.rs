//! Verified Phoenix 2498 camera render ABI on Apple silicon.

use phoenix_hook::image::Image;

use super::{
   CloneModel, Controls, Dimensions, DropModel, IntoAny, Model, Models, Native,
   OriginalFrame, Picture,
};

pub(in crate::focused_stream) const BACKDROP_RESUME: u32 = 0x9104_a3e8; // add x8, sp, #0x128

#[derive(Clone, Copy)]
pub(in crate::focused_stream) struct Sites {
   pub routes: [usize; 2],
   pub frame_slot: usize,
   pub badge_slot: usize,
   pub backdrop_slot: usize,
   original_frame: usize,
   dimensions: usize,
   model: usize,
   clone_model: usize,
   drop_model: usize,
   picture: usize,
   controls: usize,
   into_any: usize,
}

impl Sites {
   pub fn resolve(image: &Image<'_>) -> Option<Self> {
      // These private Rust render ABIs are only known on this camera preview's
      // Apple silicon build. Verify the UUID and the relevant instruction
      // spans in addition to resolving them relative to the mapped header.
      let base = super::super::arm64::phoenix_2498_base(image)?;
      let code = |offset, words: &[u32]| {
         let at = base.checked_add(offset)?;
         (image.is_code(at)
            && words
               .iter()
               .enumerate()
               .all(|(i, &word)| image.read_u32(at + i * 4) == Some(word)))
         .then_some(at)
      };
      // The native aspect-ratio helper checks the participant's video flag
      // before fetching camera dimensions with media selector zero.
      code(
         0x0341135c,
         &[
            0x3940_4c09,
            0x3600_0089,
            0xf940_0400,
            0x5280_0001,
            0x1406_2515,
         ],
      )?;
      let dimensions = code(0x0359a7c0, &[0xaa1e_03e3, 0x972a_2db1])?;
      let model = code(0x03579e64, &[0xd102_43ff, 0xa906_57f6, 0xa907_4ff4])?;
      let clone_model = code(0x003b5dcc, &[0xd101_83ff, 0xa903_57f6, 0xa904_4ff4])?;
      let drop_model = code(0x034d197c, &[0xa9be_4ff4, 0xa901_7bfd, 0x9100_43fd])?;
      let picture = code(0x0360210c, &[0x6db7_33ed, 0x6d01_2beb, 0xaa1e_03e3])?;
      let controls = code(0x035aebe4, &[0xaa1e_03e3, 0x9729_b55d, 0xaa03_03fe])?;
      let into_any = code(0x00400314, &[0x17ff_a262])?;
      let original_frame = code(0x0359ddb0, &[0xaa1e_03e3, 0x972b_8b3e])?;
      let geometry = code(0x035aed0c, &[0x5280_0021, 0xaa16_03e2, 0x97ff_aeab])? + 8;
      let minimap = code(0x035aef98, &[0x5280_0021, 0x5280_0022, 0x97fc_d6ed])? + 8;
      let frame_slot = code(
         0x0360239c,
         &[
            0x4ea0_1c0a, // animated vertical offset in s10
            0xf940_2260,
            0x9102_83e8,
            0x5280_0021,
            0x4eab_1d60, // scale in s11 forwarded in s0
            0xaa15_03e2,
            0x97fe_6e7f,
         ],
      )? + 24;
      code(0x03602370, &[0x4ea0_1c09])?; // animated horizontal offset in s9
      // "tile-name" constructs the participant badge in the same overlay
      // builder as the tile options. Hook after its left, right, and bottom
      // setters have initialized the native Div at sp+0xd18.
      code(0x033194d4, &[0xb004_72c9, 0x9111_c129])?;
      code(0x0346b640, &[0x911b_c3e8, 0x9134_63e0, 0xd65f_03c0])?;
      let badge_slot = code(
         0x03319704,
         &[
            0x94cb_01b4, // left
            0x9743_998f,
            0x1e20_0920,
            0x9405_47cc,
            0x94cb_022a, // right
            0x9743_998b,
            0x1e20_0920,
            0x9405_4912,
            0x94cb_0245, // bottom
            0x9405_47c6,
         ],
      )? + 36;
      // The participant tile's background builder returns a Div in
      // sp+0xb60. Verify the return slot and native empty background tag.
      code(0x0346b060, &[0x912d_83e8, 0x9121_c3e0, 0xd65f_03c0])?;
      code(0x003e611c, &[0x5280_0055])?; // default background tag = 2
      code(0x003e61d4, &[0xb901_5415])?; // tag at Style::background + 4
      code(0x0696d2ac, &[0x9669_e6a3, 0xf900_a81f, 0x9105_6008])?;
      let backdrop_slot = code(
         0x034478a8,
         &[
            0x9400_8dee, // return the styled tile in sp+0xb60
            0x910a_43e1,
            0x9103_b3e2,
            0x97fb_5185,
            BACKDROP_RESUME,
         ],
      )? + 16;
      Some(Self {
         routes: [geometry, minimap],
         frame_slot,
         badge_slot,
         backdrop_slot,
         original_frame,
         dimensions,
         model,
         clone_model,
         drop_model,
         picture,
         controls,
         into_any,
      })
   }

   pub fn bind(self) -> Option<Native> {
      let thunk = phoenix_hook::image::sret_caller;
      // SAFETY: resolve verified the executable, argument order, and each
      // callee. sret_caller moves the explicit result slot to x8.
      unsafe {
         Some(Native {
            original_frame: std::mem::transmute::<usize, OriginalFrame>(thunk(
               self.original_frame,
            )?),
            dimensions: std::mem::transmute::<usize, Dimensions>(thunk(self.dimensions)?),
            models: Models {
               create: std::mem::transmute::<usize, Model>(thunk(self.model)?),
               clone: std::mem::transmute::<usize, CloneModel>(thunk(self.clone_model)?),
               release: std::mem::transmute::<usize, DropModel>(self.drop_model),
            },
            picture: std::mem::transmute::<usize, Picture>(thunk(self.picture)?),
            controls: std::mem::transmute::<usize, Controls>(thunk(self.controls)?),
            into_any: std::mem::transmute::<usize, IntoAny>(thunk(self.into_any)?),
         })
      }
   }
}
