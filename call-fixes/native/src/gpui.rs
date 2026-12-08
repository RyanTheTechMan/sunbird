//! The native builders and style fields used by the focused tile and overlays.

use std::{
   ffi::c_void,
   sync::OnceLock,
};

use phoenix_sigs::{
   index::Index,
   layout,
   locate::{
      gpui::gpui,
      gpui_layout::{
         GpuiLayout,
         StyleOffsets,
         gpui_layouts,
      },
   },
};

#[repr(C, align(16))]
pub struct RawDiv([u8; layout::DIV_CAP]);

#[repr(C, align(8))]
pub struct RawAnyElement([u8; layout::ANY_ELEMENT]);

type DivNew = unsafe extern "C" fn(*mut RawDiv, *const c_void) -> *mut RawDiv;
type DivStyle = unsafe extern "C" fn(*mut RawDiv) -> *mut u8;
type DivIntoAny = unsafe extern "C" fn(*mut RawAnyElement, *mut RawDiv) -> *mut RawAnyElement;
type DivPushAny = unsafe extern "C" fn(*mut c_void, *mut RawAnyElement);

struct Builders {
   caller_loc:   usize,
   div_new:      DivNew,
   div_style:    DivStyle,
   div_into_any: DivIntoAny,
   div_push_any: DivPushAny,
   layout:       GpuiLayout,
}

static BUILDERS: OnceLock<Builders> = OnceLock::new();

pub fn resolve(
   index: &Index<'_>,
) -> Result<(phoenix_sigs::locate::gpui::Gpui, GpuiLayout), String> {
   let symbols = gpui(index)?;
   let layout = gpui_layouts(index, &symbols)?;
   symbols
      .div_push_any
      .ok_or("GPUI AnyElement child builder unavailable")?;
   Ok((symbols, layout))
}

pub fn install(index: &Index<'_>) -> Result<(), String> {
   let (symbols, layout) = resolve(index)?;
   let div_new = return_slot_first(symbols.div_new)?;
   let div_into_any = return_slot_first(symbols.div_into_any)?;
   // SAFETY: the locators verify the GPUI functions' roles and native layouts.
   let builders = unsafe {
      Builders {
         caller_loc: symbols.caller_loc,
         div_new: std::mem::transmute::<usize, DivNew>(div_new),
         div_style: std::mem::transmute::<usize, DivStyle>(symbols.div_style_mut),
         div_into_any: std::mem::transmute::<usize, DivIntoAny>(div_into_any),
         div_push_any: std::mem::transmute::<usize, DivPushAny>(symbols.div_push_any.unwrap()),
         layout,
      }
   };
   BUILDERS
      .set(builders)
      .map_err(|_| "GPUI builders already installed".to_owned())
}

fn return_slot_first(address: usize) -> Result<usize, String> {
   #[cfg(target_arch = "aarch64")]
   let address = phoenix_hook::image::sret_caller(address)
      .ok_or("could not allocate GPUI return-slot thunk")?;
   Ok(address)
}

pub fn raw_div() -> Option<RawDiv> {
   let builders = BUILDERS.get()?;
   let mut div = RawDiv([0; layout::DIV_CAP]);
   // SAFETY: the buffer fits the verified Div and caller_loc is static host
   // data.
   unsafe { (builders.div_new)(&raw mut div, builders.caller_loc as *const c_void) };
   Some(div)
}

pub fn style_div(div: &mut RawDiv, apply: impl FnOnce(&Style)) {
   // SAFETY: raw_div initialized this Div.
   unsafe { style_borrowed_div((div as *mut RawDiv).cast(), apply) };
}

pub unsafe fn style_borrowed_div(div: *mut c_void, apply: impl FnOnce(&Style)) {
   if let Some(builders) = BUILDERS.get()
      && !div.is_null()
   {
      // SAFETY: the caller supplies a live Div in the verified native layout.
      let ptr = unsafe { (builders.div_style)(div.cast()) };
      if !ptr.is_null() {
         apply(&Style {
            ptr,
            at: &builders.layout.style,
         });
      }
   }
}

pub fn push_any(parent: &mut RawDiv, child: &mut RawAnyElement) -> bool {
   let Some(builders) = BUILDERS.get() else {
      return false;
   };
   // SAFETY: the decoded field is the Div's native AnyElement child vector.
   unsafe {
      let children = parent.0.as_mut_ptr().add(builders.layout.div.children);
      (builders.div_push_any)(children.cast(), child);
   }
   true
}

#[cfg(any(all(target_os = "macos", target_arch = "aarch64"), all(target_os = "windows", target_arch = "x86_64")))]
pub fn push_div(parent: &mut RawDiv, child: RawDiv) {
   let mut any = std::mem::MaybeUninit::uninit();
   if BUILDERS.get().is_some() {
      write_any(child, any.as_mut_ptr());
      // SAFETY: write_any uses the installed builder to initialize this slot.
      push_any(parent, unsafe { any.assume_init_mut() });
   }
}

pub fn write_any(mut parent: RawDiv, output: *mut RawAnyElement) {
   if let Some(builders) = BUILDERS.get() {
      // SAFETY: the focused call wrapper supplies the native return slot.
      unsafe { (builders.div_into_any)(output, &raw mut parent) };
   }
}

pub fn gpui_px(pixels: f32) -> u64 {
   u64::from(pixels.to_bits()) << 32
}

pub struct Style {
   ptr:    *mut u8,
   pub at: &'static StyleOffsets,
}

impl Style {
   fn put<T>(&self, offset: usize, value: T) {
      if offset + size_of::<T>() <= self.at.bytes {
         // SAFETY: the write fits the borrowed style.
         unsafe { self.ptr.add(offset).cast::<T>().write_unaligned(value) };
      }
   }

   fn read<T: Copy>(&self, offset: usize) -> Option<T> {
      if offset + size_of::<T>() > self.at.bytes {
         return None;
      }
      // SAFETY: the field fits the borrowed style.
      Some(unsafe { self.ptr.add(offset).cast::<T>().read_unaligned() })
   }

   #[cfg(any(all(target_os = "macos", target_arch = "aarch64"), all(target_os = "windows", target_arch = "x86_64")))]
   pub fn set_byte(&self, offset: usize, value: u8) {
      self.put(offset, value);
   }

   #[cfg(any(all(target_os = "macos", target_arch = "aarch64"), all(target_os = "windows", target_arch = "x86_64")))]
   pub fn clear_background(&self) {
      // The Phoenix 2498 camera locator checks the unstyled Div constructor.
      self.put(self.at.background + 4, 2u32);
   }

   pub fn byte(&self, offset: usize) -> Option<u8> {
      self.read(offset)
   }

   pub fn pixel_length(&self, offset: usize) -> Option<f32> {
      let encoded = self.read::<u64>(offset)?;
      let value = f32::from_bits((encoded >> 32) as u32);
      (encoded as u32 == 0 && value.is_finite()).then_some(value)
   }

   pub fn length(&self, offset: usize, value: u64) {
      self.put(offset, value);
   }

   pub fn float(&self, offset: usize, value: f32) {
      self.put(offset, 1u32);
      self.put(offset + 4, value);
   }
}
