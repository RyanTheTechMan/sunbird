//! Keep the separately rendered focused view in step with the native toolbar.

use std::{cell::RefCell, ffi::c_void, sync::OnceLock};

use crate::layout::{self, Target};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "arm64/chrome.rs"]
pub(super) mod macos;
#[path = "cross_platform/chrome.rs"]
pub(super) mod windows;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct EntityId {
   generation: u32,
   index:      u32,
}

type Notify = unsafe extern "C" fn(*mut c_void, u32, u32);

pub(super) struct Native {
   notify:    Notify,
   stack_ptr: usize,
   stack_len: usize,
}

const STACK_PTR: usize = 0x29d8;
const STACK_LEN: usize = 0x29e0;

impl Native {
   unsafe fn from_address(notify: usize, stack_ptr: usize, stack_len: usize) -> Self {
      Self {
         // SAFETY: the platform locator verifies the App method and stack.
         notify: unsafe { std::mem::transmute::<usize, Notify>(notify) },
         stack_ptr,
         stack_len,
      }
   }
}

pub(super) static NATIVE: OnceLock<Native> = OnceLock::new();

#[derive(Clone, Copy)]
struct Animation {
   reveal: f32,
   focused: Option<EntityId>,
}

impl Animation {
   fn sample(&mut self, reveal: f32) -> Option<EntityId> {
      if !reveal.is_finite() {
         return None;
      }
      let reveal = reveal.clamp(0.0, 1.0);
      let changed = self.reveal.to_bits() != reveal.to_bits();
      self.reveal = reveal;
      self.focused.filter(|_| changed)
   }
}

struct WindowAnimation {
   window: *mut c_void,
   app:    *mut c_void,
   track:  Animation,
}

thread_local! {
   static TRACKS: RefCell<Vec<WindowAnimation>> = const { RefCell::new(Vec::new()) };
}

fn with_animation<T>(
   window: *mut c_void,
   app: *mut c_void,
   update: impl FnOnce(&mut Animation) -> T,
) -> T {
   TRACKS.with_borrow_mut(|tracks| {
      let index = tracks.iter().position(|entry| entry.window == window && entry.app == app);
      let mut entry = index.map_or_else(
         || WindowAnimation {
            window,
            app,
            track: Animation { reveal: 1.0, focused: None },
         },
         |index| tracks.remove(index),
      );
      let result = update(&mut entry.track);
      if tracks.len() == 8 {
         tracks.remove(0);
      }
      tracks.push(entry);
      result
   })
}

/// Register the rendering entity for redraw and use the latest sample from
/// this Window's own toolbar.
pub(super) unsafe fn focused_reveal(
   window: *mut c_void,
   app: *mut c_void,
   enabled: bool,
) -> f32 {
   let Some(native) = NATIVE.get() else { return 1.0 };
   if window.is_null() || app.is_null() {
      return 1.0;
   }
   let focused = if enabled {
      // SAFETY: the stage shim passes its live Window on the GPUI thread.
      let (ptr, len) = unsafe {
         (
            window.cast::<*const EntityId>().byte_add(native.stack_ptr).read(),
            window.cast::<usize>().byte_add(native.stack_len).read(),
         )
      };
      if ptr.is_null() || len == 0 || len > isize::MAX as usize / size_of::<EntityId>() {
         None
      } else {
         // SAFETY: the last entity is the active focused-view render.
         Some(unsafe { ptr.add(len - 1).read() })
      }
   } else {
      None
   };
   with_animation(window, app, |track| {
      track.focused = focused;
      track.reveal
   })
}

pub(super) unsafe extern "C" fn tray_reveal(window: *mut c_void, app: *mut c_void, reveal: f32) {
   let Some(native) = NATIVE.get() else { return };
   if window.is_null()
      || app.is_null()
      || !layout::current(Target::FocusedStream)
         .and_then(|rules| rules.member_row_animation)
         .is_some_and(|motion| motion.hidden_controls_offset.is_some())
   {
      return;
   }
   if let Some(entity) = with_animation(window, app, |track| track.sample(reveal)) {
      // SAFETY: the tray is rendering on the same live Window and App. GPUI
      // queues invalidation by generation and index for the next render pass.
      unsafe { (native.notify)(app, entity.generation, entity.index) };
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn tray_redraws_the_focused_view_through_both_animation_endpoints() {
      let entity = EntityId { generation: 2, index: 7 };
      let mut track = Animation { reveal: 1.0, focused: Some(entity) };
      assert!(track.sample(1.0).is_none());
      for reveal in [0.75, 0.25, 0.0, 0.125, 0.75, 1.0] {
         assert!(track.sample(reveal) == Some(entity));
         assert!(track.sample(reveal).is_none());
      }
      assert!(track.sample(f32::NAN).is_none());
   }
}
