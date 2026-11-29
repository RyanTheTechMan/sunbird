//! Apple silicon's focused call and tile ABI.

use std::{
   ffi::c_void,
   sync::{
      OnceLock,
      atomic::{AtomicUsize, Ordering},
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::focused_stream::{self, InlinePath};

use super::{
   MEMBER_STRIP_ORIGINAL, MEMBER_STRIP_RETURN, SPACER_ORIGINAL, STAGE_ORIGINAL, arm_spacer,
   capture_member_strip, overlays, place_tile, prepare, take_viewport,
};
use crate::gpui::RawAnyElement;

type TileFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *mut c_void,
   *mut c_void,
   usize,
   usize,
   *mut c_void,
   *mut c_void,
   f32,
   f32,
);

static TILE: OnceLock<TileFn> = OnceLock::new();
static PRIMARY_RETURN: AtomicUsize = AtomicUsize::new(0);
static NAME_BOTTOM_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static NAME_BADGE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ZOOM_LIFT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(super) fn install(image: &Image<'static>, stage: usize, path: InlinePath) -> bool {
   let shape = [
      (stage - 0x1c8, 0xbd00_3fea), // available width at sp+0x3c
      (stage - 0x118, 0x1e20_292c), // usable stage height in s12
      (stage - 0x130, 0xaa15_03e0), // focused tile in x21 goes to the aspect helper
      (stage - 0x128, 0x4ea0_1c0d), // aspect ratio in s13
      (stage - 0x1c, 0x9103_73e8),  // fit helper output at sp+0xdc
      (stage, 0xbd40_3fe0),         // read available width after helper
      (stage - 0x20, 0x1e27_034f), // animation sample from w26 to s15
      (stage - 0x18, 0x4eaf_1de0), // sample passed as the fit helper's first float
      (stage + 0x8c, 0xbd40_ebe0), // member row top is loaded from sp+0xe8
      (path.spacer, 0xbd40_e7e0), // spacer slot at sp+0xe4
      (path.spacer + 0x8c, 0x9103_73e8), // fit output at sp+0xdc
      (path.spacer + 0x90, 0x9100_4108), // member toggle offset, fit output + 0x10
      (path.return_to - 0x18, 0xaa15_03e1), // same focused tile goes to the wrapper
      (path.entry, 0xd102_43ff),  // main wrapper's stack frame
      (path.entry + 0x14, 0xaa02_03f5), // preserve layout mode from x2
      (path.entry + 0x20, 0x3901_43e3), // byte flag from x3
   ];
   if shape.iter().any(|&(at, word)| image.read_u32(at) != Some(word)) {
      log::warn!("focused stream: call layout ABI guard failed");
      return false;
   }
   // SAFETY: prepare runs before the renderer starts. The guarded instruction
   // shape establishes the live registers, frame slots and tile signature.
   let Some(stage_orig) = (unsafe {
      crate::hook::<usize>(image, stage, stage_shim as *const () as usize, "focused stream stage")
   }) else {
      return false;
   };
   STAGE_ORIGINAL.store(stage_orig, Ordering::Release);
   // SAFETY: the verified spacer load is in the same renderer's frame.
   let Some(spacer_orig) = (unsafe {
      crate::hook::<usize>(image, path.spacer, spacer_shim as *const () as usize, "focused stream spacer")
   }) else { return false };
   SPACER_ORIGINAL.store(spacer_orig, Ordering::Release);
   PRIMARY_RETURN.store(path.return_to, Ordering::Release);
   // SAFETY: the wrapper returns AnyElement through x8 and uses x0..x5
   // plus s0/s1. The thunk passes the original caller in the spare x7.
   let address = unsafe { image.hook_sret_entry(path.entry, tile_detour as *const () as usize, Some(7)) };
   let Ok(address) = address else {
      log::warn!("focused stream: could not hook the inline tile wrapper: {address:?}");
      return false;
   };
   // SAFETY: the trampoline uses the checked signature with the sret slot first.
   let tile_orig = unsafe { std::mem::transmute::<usize, TileFn>(address) };
   TILE.set(tile_orig).is_ok()
}

pub(super) fn install_overlays(image: &Image<'static>, ix: &crate::located::LazyIndex<'_>) {
   let locate = || -> Result<(usize, usize), String> {
      let name = crate::located::get("focused_stream::name_bottom", || focused_stream::name_bottom(ix))?;
      let zoom = crate::located::get("focused_stream::zoom_lift", || focused_stream::zoom_lift(ix))?;
      Ok((name, zoom))
   };
   let (name, zoom) = match locate() {
      Ok(sites) => sites,
      Err(error) => {
         log::warn!("focused stream: overlay positioning unavailable: {error}");
         return;
      },
   };
   let badge = crate::located::get("focused_stream::name_badge_after", || {
      focused_stream::name_badge_after(ix, name)
   });
   // SAFETY: the locator verified a bottom setter accepting the saved s0.
   let Some(name_orig) = (unsafe {
      crate::hook::<usize>(image, name, name_bottom_shim as *const () as usize, "focused stream name inset")
   }) else { return };
   NAME_BOTTOM_ORIGINAL.store(name_orig, Ordering::Release);
   // SAFETY: the zoom lift setter also takes its inset as a scalar in s0.
   let Some(zoom_orig) = (unsafe {
      crate::hook::<usize>(image, zoom, zoom_lift_shim as *const () as usize, "focused stream zoom lift")
   }) else { return };
   ZOOM_LIFT_ORIGINAL.store(zoom_orig, Ordering::Release);
   overlays::READY.store(true, Ordering::Release);
   log::info!("focused stream: name inset {name:#x}, zoom lift {zoom:#x}");
   let badge = match badge {
      Ok(badge) => badge,
      Err(error) => {
         log::warn!("focused stream: independent name badge positioning unavailable: {error}");
         return;
      },
   };
   // SAFETY: the locator verified the native margin setter's owned Div input.
   let Some(badge_orig) = (unsafe {
      crate::hook::<usize>(image, badge, name_badge_shim as *const () as usize, "focused stream name badge")
   }) else { return };
   NAME_BADGE_ORIGINAL.store(badge_orig, Ordering::Release);
   log::info!("focused stream: name badge {badge:#x}");
   let path = crate::located::get("focused_stream::member_strip_path", || focused_stream::member_strip_path(ix));
   let path = match path {
      Ok(path) => path,
      Err(error) => {
         log::warn!("focused stream: member overlay avoidance unavailable: {error}");
         return;
      },
   };
   // SAFETY: the locator verified the row frame, tile dimensions and count.
   if let Some(original) = unsafe {
      crate::hook::<usize>(image, path.geometry, member_strip_shim as *const () as usize, "focused member strip")
   } {
      MEMBER_STRIP_ORIGINAL.store(original, Ordering::Release);
      MEMBER_STRIP_RETURN.store(path.return_to, Ordering::Release);
      log::info!("focused stream: member strip dimensions {:#x}", path.geometry);
   }
}

macro_rules! hook_frame {
   ($invoke:path, $original:path, $($capture:literal),+ $(,)?) => { core::arch::naked_asm!(
      // This is a mid-function hook, so even volatile registers are live.
      "sub sp, sp, #0x2c0",
      "stp x0, x1, [sp, #0x0]",
      "stp x2, x3, [sp, #0x10]",
      "stp x4, x5, [sp, #0x20]",
      "stp x6, x7, [sp, #0x30]",
      "stp x8, x9, [sp, #0x40]",
      "stp x10, x11, [sp, #0x50]",
      "stp x12, x13, [sp, #0x60]",
      "stp x14, x15, [sp, #0x70]",
      "stp x16, x17, [sp, #0x80]",
      "stp q0, q1, [sp, #0xa0]",
      "stp q2, q3, [sp, #0xc0]",
      "stp q4, q5, [sp, #0xe0]",
      "stp q6, q7, [sp, #0x100]",
      "stp q8, q9, [sp, #0x120]",
      "stp q10, q11, [sp, #0x140]",
      "stp q12, q13, [sp, #0x160]",
      "stp q14, q15, [sp, #0x180]",
      "stp q16, q17, [sp, #0x1a0]",
      "stp q18, q19, [sp, #0x1c0]",
      "stp q20, q21, [sp, #0x1e0]",
      "stp q22, q23, [sp, #0x200]",
      "stp q24, q25, [sp, #0x220]",
      "stp q26, q27, [sp, #0x240]",
      "stp q28, q29, [sp, #0x260]",
      "stp q30, q31, [sp, #0x280]",
      "mrs x16, nzcv",
      "stp x30, x16, [sp, #0x90]",
      $($capture,)+
      "bl {invoke}",
      "ldp x30, x16, [sp, #0x90]",
      "msr nzcv, x16",
      "ldp x0, x1, [sp, #0x0]",
      "ldp x2, x3, [sp, #0x10]",
      "ldp x4, x5, [sp, #0x20]",
      "ldp x6, x7, [sp, #0x30]",
      "ldp x8, x9, [sp, #0x40]",
      "ldp x10, x11, [sp, #0x50]",
      "ldp x12, x13, [sp, #0x60]",
      "ldp x14, x15, [sp, #0x70]",
      "ldp x16, x17, [sp, #0x80]",
      "ldp q0, q1, [sp, #0xa0]",
      "ldp q2, q3, [sp, #0xc0]",
      "ldp q4, q5, [sp, #0xe0]",
      "ldp q6, q7, [sp, #0x100]",
      "ldp q8, q9, [sp, #0x120]",
      "ldp q10, q11, [sp, #0x140]",
      "ldp q12, q13, [sp, #0x160]",
      "ldp q14, q15, [sp, #0x180]",
      "ldp q16, q17, [sp, #0x1a0]",
      "ldp q18, q19, [sp, #0x1c0]",
      "ldp q20, q21, [sp, #0x1e0]",
      "ldp q22, q23, [sp, #0x200]",
      "ldp q24, q25, [sp, #0x220]",
      "ldp q26, q27, [sp, #0x240]",
      "ldp q28, q29, [sp, #0x260]",
      "ldp q30, q31, [sp, #0x280]",
      "add sp, sp, #0x2c0",
      "adrp x16, {original}@PAGE",
      "ldr x16, [x16, {original}@PAGEOFF]",
      "br x16",
      invoke = sym $invoke,
      original = sym $original,
   ) };
}

#[unsafe(naked)]
extern "C" fn stage_shim() {
   hook_frame!(prepare, STAGE_ORIGINAL,
      "ldr s0, [sp, #0x2fc]",
      "str s0, [sp, #0x2a0]",
      "str s12, [sp, #0x2a4]",
      "str s9, [sp, #0x2a8]",
      "str s15, [sp, #0x2ac]",
      "str s13, [sp, #0x2b0]",
      "add x0, sp, #0x2a0",
      "add x1, sp, #0x3a4",
      "add x2, sp, #0x3a8",
      "mov x3, x21",
   );
}

#[unsafe(naked)]
extern "C" fn spacer_shim() {
   hook_frame!(arm_spacer, SPACER_ORIGINAL, "add x0, sp, #0x3a4", "add x1, sp, #0x3ac");
}

#[unsafe(naked)]
extern "C" fn member_strip_shim() {
   hook_frame!(capture_member_strip, MEMBER_STRIP_ORIGINAL,
      "ldr x0, [x29, #8]",
      "ldr x1, [sp, #0x300]",
      "ldr x2, [sp, #0x308]",
      "cmn x2, #1",
      "cset w2, ne",
      "add x3, sp, #0x330",
   );
}

#[unsafe(naked)]
extern "C" fn name_bottom_shim() {
   hook_frame!(overlays::move_name, NAME_BOTTOM_ORIGINAL, "ldr x1, [sp]", "add x0, sp, #0xa0");
}

#[unsafe(naked)]
extern "C" fn name_badge_shim() {
   hook_frame!(overlays::place_name, NAME_BADGE_ORIGINAL, "ldr x0, [sp]");
}

#[unsafe(naked)]
extern "C" fn zoom_lift_shim() {
   hook_frame!(overlays::place_zoom, ZOOM_LIFT_ORIGINAL, "ldr x1, [sp]", "add x0, sp, #0xa0");
}

unsafe extern "C" fn tile_detour(
   sret: *mut RawAnyElement,
   tile: *mut c_void,
   state: *mut c_void,
   mode: usize,
   flags: usize,
   window: *mut c_void,
   cx: *mut c_void,
   return_to: usize,
   width: f32,
   height: f32,
) {
   let Some(original) = TILE.get() else {
      return;
   };
   let primary = return_to == PRIMARY_RETURN.load(Ordering::Acquire);
   let viewport = if primary {
      take_viewport()
   } else {
      None
   };
   let (width, height) = viewport.map_or((width, height), |view| (view.rect.width, view.rect.height));
   let render = || {
      // SAFETY: the detour has Phoenix's ABI and forwards its live arguments.
      unsafe { original(sret, tile, state, mode, flags, window, cx, width, height) };
   };
   if primary {
      overlays::render_tile(viewport, render);
   } else {
      render();
   }
   if let Some(viewport) = viewport {
      // SAFETY: the builder initialized its AnyElement output.
      unsafe { place_tile(sret, viewport) };
   }
}
