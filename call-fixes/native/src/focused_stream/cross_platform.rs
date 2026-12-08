//! Win64 and SysV have separate call-tile signatures and stage frame slots.

use std::{
   ffi::c_void,
   sync::atomic::{
      AtomicUsize,
      Ordering,
   },
};

use phoenix_hook::image::Image;

use super::{
   CodeEdit,
   InstallError,
   MEMBER_STRIP_ORIGINAL,
   MEMBER_STRIP_RETURN,
   SPACER_ORIGINAL,
   STAGE_ORIGINAL,
   Sites,
   arm_register_spacer,
   arm_spacer,
   capture_member_strip,
   install::Transaction,
   overlays,
   place_tile,
   prepare,
   prepare_register_row,
   take_viewport,
};
use crate::gpui::RawAnyElement;

type TileFn = unsafe extern "C" fn(
   *mut RawAnyElement,
   *mut c_void,
   *mut c_void,
   f32,
   f32,
   u8,
   u8,
   *mut c_void,
   *mut c_void,
) -> *mut RawAnyElement;

static TILE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static NAME_BOTTOM_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static NAME_BADGE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ZOOM_LIFT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(super) fn install(image: &Image<'static>, sites: &Sites) -> Result<(), InstallError> {
   let (target, replacement) = image
      .prepare_call(sites.tile.call_site, &[], tile_detour as *const () as usize)
      .map_err(|err| err.to_string())?;
   if target != sites.tile.entry {
      return Err("focused stream: verified call no longer targets the tile wrapper".into());
   }
   let tile = CodeEdit::new(image, sites.tile.call_site, replacement)?;
   let inlined = crate::locate::windows_inlined_fit(image, sites.stage);
   let spacer_call = if inlined {
      // The stage hook overwrites part of an instruction. ShadowHook would
      // then decode those leftover bytes when scanning this same renderer
      // for the spacer hook. Redirect its verified call without rescanning.
      let (site, expected) = crate::locate::windows_inlined_spacer_call(image, sites.tile.spacer)?;
      let (target, bytes) = image
         .prepare_call(site, &[], inlined_spacer_shim as *const () as usize)
         .map_err(|err| err.to_string())?;
      if target != expected {
         return Err("focused stream: verified spacer call target changed".into());
      }
      Some((target, CodeEdit::new(image, site, bytes)?))
   } else {
      None
   };
   let stage: extern "C" fn() = if inlined { inlined_stage_shim } else { stage_shim };
   let entries: [(usize, extern "C" fn(), &AtomicUsize); 4] = [
      (sites.name, name_bottom_shim, &NAME_BOTTOM_ORIGINAL),
      (sites.zoom, zoom_lift_shim, &ZOOM_LIFT_ORIGINAL),
      (sites.badge, name_badge_shim, &NAME_BADGE_ORIGINAL),
      (
         sites.strip.geometry,
         member_strip_shim,
         &MEMBER_STRIP_ORIGINAL,
      ),
   ];
   if entries.iter().any(|(site, ..)| !image.is_code(*site)) {
      return Err("focused stream: a hook site is outside executable code".into());
   }
   Transaction::run(image, |transaction| {
      STAGE_ORIGINAL.store(transaction.hook(sites.stage, stage)?, Ordering::Release);
      if let Some((original, patch)) = spacer_call {
         SPACER_ORIGINAL.store(original, Ordering::Release);
         transaction.write(patch)?;
      } else {
         let original = transaction.hook(sites.tile.spacer, spacer_shim)?;
         SPACER_ORIGINAL.store(original, Ordering::Release);
      }
      for (site, shim, original) in entries {
         original.store(transaction.hook(site, shim)?, Ordering::Release);
      }
      MEMBER_STRIP_RETURN.store(sites.strip.return_to, Ordering::Release);
      TILE_ORIGINAL.store(target, Ordering::Release);
      transaction.write(tile)
   })
}

// The guarded renderer already has an aligned stack. The extra space leaves
// the SysV red zone untouched and supplies Win64's 32-byte shadow space.
macro_rules! hook_frame {
   ($invoke:path, $original:path, $($capture:literal),+ $(,)?) => {
      hook_frame!(0x230, ""; $invoke, $original, $($capture),+)
   };
   ($frame:literal, $finish:literal; $invoke:path, $original:path, $($capture:literal),+ $(,)?) => {
      core::arch::naked_asm!(
         "lea rsp, [rsp - {frame}]",
         "mov [rsp + 0x20], rax",
         "mov [rsp + 0x28], rcx",
         "mov [rsp + 0x30], rdx",
         "mov [rsp + 0x38], rsi",
         "mov [rsp + 0x40], rdi",
         "mov [rsp + 0x48], r8",
         "mov [rsp + 0x50], r9",
         "mov [rsp + 0x58], r10",
         "mov [rsp + 0x60], r11",
         "pushfq",
         "pop rax",
         "mov [rsp + 0x68], rax",
         "movdqu [rsp + 0x70], xmm0",
         "movdqu [rsp + 0x80], xmm1",
         "movdqu [rsp + 0x90], xmm2",
         "movdqu [rsp + 0xa0], xmm3",
         "movdqu [rsp + 0xb0], xmm4",
         "movdqu [rsp + 0xc0], xmm5",
         "movdqu [rsp + 0xd0], xmm6",
         "movdqu [rsp + 0xe0], xmm7",
         "movdqu [rsp + 0xf0], xmm8",
         "movdqu [rsp + 0x100], xmm9",
         "movdqu [rsp + 0x110], xmm10",
         "movdqu [rsp + 0x120], xmm11",
         "movdqu [rsp + 0x130], xmm12",
         "movdqu [rsp + 0x140], xmm13",
         "movdqu [rsp + 0x150], xmm14",
         "movdqu [rsp + 0x160], xmm15",
         $($capture,)+
         "call {invoke}",
         "movdqu xmm0, [rsp + 0x70]",
         "movdqu xmm1, [rsp + 0x80]",
         "movdqu xmm2, [rsp + 0x90]",
         "movdqu xmm3, [rsp + 0xa0]",
         "movdqu xmm4, [rsp + 0xb0]",
         "movdqu xmm5, [rsp + 0xc0]",
         "movdqu xmm6, [rsp + 0xd0]",
         "movdqu xmm7, [rsp + 0xe0]",
         "movdqu xmm8, [rsp + 0xf0]",
         "movdqu xmm9, [rsp + 0x100]",
         "movdqu xmm10, [rsp + 0x110]",
         "movdqu xmm11, [rsp + 0x120]",
         "movdqu xmm12, [rsp + 0x130]",
         "movdqu xmm13, [rsp + 0x140]",
         "movdqu xmm14, [rsp + 0x150]",
         "movdqu xmm15, [rsp + 0x160]",
         "push qword ptr [rsp + 0x68]",
         "popfq",
         "mov rax, [rsp + 0x20]",
         "mov rcx, [rsp + 0x28]",
         "mov rdx, [rsp + 0x30]",
         "mov rsi, [rsp + 0x38]",
         "mov rdi, [rsp + 0x40]",
         "mov r8, [rsp + 0x48]",
         "mov r9, [rsp + 0x50]",
         "mov r10, [rsp + 0x58]",
         "mov r11, [rsp + 0x60]",
         "lea rsp, [rsp + {frame}]",
         $finish,
         "jmp qword ptr [rip + {original}]",
         frame = const $frame,
         invoke = sym $invoke,
         original = sym $original,
      )
   };
}

#[unsafe(naked)]
extern "C" fn stage_shim() {
   hook_frame!(
      prepare,
      STAGE_ORIGINAL,
      "movss [rsp + 0x170], xmm8",
      "movss [rsp + 0x174], xmm9",
      "mov eax, [rbp + 0x458]",
      "mov [rsp + 0x178], eax",
      "movss [rsp + 0x17c], xmm15",
      "movss [rsp + 0x180], xmm12",
      "lea rcx, [rsp + 0x170]",
      "lea rdx, [rbp + 0x2ec]",
      "lea r8, [rbp + 0x2f0]",
      "mov r9, [rbp + 0x448]",
   );
}

/// The same fit as the older wrapper, with the row top and spacer kept in SIMD
/// registers.
#[unsafe(naked)]
extern "C" fn inlined_stage_shim() {
   hook_frame!(
      prepare_register_row,
      STAGE_ORIGINAL,
      "mov eax, [rbp + 0x570]",
      "mov [rsp + 0x170], eax",
      "mov eax, [rbp + 0x578]",
      "mov [rsp + 0x174], eax",
      "mov [rsp + 0x178], eax",
      "movss [rsp + 0x17c], xmm14",
      "movss [rsp + 0x180], xmm6",
      "lea rcx, [rsp + 0x170]",
      "lea rdx, [rbp + 0x3f8]",
      "lea r8, [rbp + 0x3fc]",
      "mov rax, [rbp + 0x568]",
      "mov [rsp + 0x188], rax",
      "lea rax, [rsp + 0x120]",
      "mov [rsp + 0x190], rax",
      "lea r9, [rsp + 0x188]",
   );
}

#[unsafe(naked)]
extern "C" fn inlined_spacer_shim() {
   // The redirected call already pushed its return address. Align the stack
   // for the callback, then pass the updated spacer in XMM1 to the original.
   hook_frame!(
      0x238, "movaps xmm1, xmm8"; arm_register_spacer,
      SPACER_ORIGINAL,
      "lea rcx, [rbp + 0x3f8]",
      "lea rdx, [rbp + 0x400]",
      "lea r8, [rsp + 0xf0]",
   );
}

#[unsafe(naked)]
extern "C" fn spacer_shim() {
   hook_frame!(
      arm_spacer,
      SPACER_ORIGINAL,
      "lea rcx, [rbp + 0x2ec]",
      "lea rdx, [rbp + 0x2f4]"
   );
}

#[unsafe(naked)]
extern "C" fn member_strip_shim() {
   hook_frame!(
      capture_member_strip,
      MEMBER_STRIP_ORIGINAL,
      "mov rcx, [rbp + 0x1e8]",
      "mov rdx, [rbp + 0x40]",
      "xor r8d, r8d",
      "cmp qword ptr [rbp + 0x48], -1",
      "setne r8b",
      "mov eax, [rbp + 0x16c]",
      "mov [rsp + 0x170], eax",
      "mov eax, [rbp + 0x170]",
      "mov [rsp + 0x174], eax",
      "mov eax, [rbp + 0x140]",
      "mov [rsp + 0x178], eax",
      "lea r9, [rsp + 0x170]",
   );
}

#[unsafe(naked)]
extern "C" fn name_bottom_shim() {
   hook_frame!(
      overlays::move_name,
      NAME_BOTTOM_ORIGINAL,
      "lea rcx, [rsp + 0x90]",
      "mov rdx, [rsp + 0x30]"
   );
}

#[unsafe(naked)]
extern "C" fn name_badge_shim() {
   hook_frame!(
      overlays::place_name,
      NAME_BADGE_ORIGINAL,
      "mov rcx, [rsp + 0x30]"
   );
}

#[unsafe(naked)]
extern "C" fn zoom_lift_shim() {
   hook_frame!(
      overlays::place_zoom,
      ZOOM_LIFT_ORIGINAL,
      "lea rcx, [rsp + 0x90]",
      "mov rdx, [rsp + 0x30]"
   );
}

unsafe extern "C" fn tile_detour(
   sret: *mut RawAnyElement,
   tile: *mut c_void,
   state: *mut c_void,
   width: f32,
   height: f32,
   mode: u8,
   flags: u8,
   window: *mut c_void,
   cx: *mut c_void,
) -> *mut RawAnyElement {
   let address = TILE_ORIGINAL.load(Ordering::Acquire);
   // SAFETY: the call site was verified and holds the original wrapper's
   // address.
   let original = unsafe { std::mem::transmute::<usize, TileFn>(address) };
   let viewport = take_viewport();
   let (width, height) =
      viewport.map_or((width, height), |view| (view.rect.width, view.rect.height));
   // SAFETY: both ABIs place the two floats and six remaining inputs in
   // Phoenix's observed registers and stack slots.
   let out = overlays::render_tile(viewport, || {
      // SAFETY: the original wrapper has this live ABI.
      unsafe { original(sret, tile, state, width, height, mode, flags, window, cx) }
   });
   if let Some(viewport) = viewport {
      // SAFETY: the builder initialized its AnyElement output.
      unsafe { place_tile(sret, viewport) };
   }
   out
}
