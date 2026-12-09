//! Win64 and SysV have separate call-tile signatures and stage frame slots.

use std::{
   ffi::c_void,
   sync::atomic::{
      AtomicUsize,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::index::Index;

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

#[cfg(target_os = "windows")]
use super::{camera, chrome};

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

#[cfg(target_os = "windows")]
static CAMERA_DIMENSIONS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_os = "windows")]
static CAMERA_MINIMAP_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_os = "windows")]
static CAMERA_BADGE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_os = "windows")]
static CAMERA_BACKDROP_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_os = "windows")]
static TRAY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(super) fn install(
   image: &Image<'static>, ix: &Index<'_>, sites: &Sites,
) -> Result<(), InstallError> {
   #[cfg(not(target_os = "windows"))]
   let _ = ix;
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
   #[cfg(target_os = "windows")]
   let camera = camera::windows::Sites::resolve(image)
      .map(|sites| {
         let hooks: [(extern "C" fn(), Option<&AtomicUsize>); 5] = [
            (camera_frame_shim, None),
            (camera_dimensions_shim, Some(&CAMERA_DIMENSIONS_ORIGINAL)),
            (camera_minimap_shim, Some(&CAMERA_MINIMAP_ORIGINAL)),
            (camera_badge_shim, Some(&CAMERA_BADGE_ORIGINAL)),
            (camera_backdrop_shim, Some(&CAMERA_BACKDROP_ORIGINAL)),
         ];
         let edits = sites.calls.into_iter().zip(hooks)
            .map(|((site, expected), (shim, storage))| {
               let (target, bytes) = image.prepare_call(site, &[], shim as *const () as usize)
                  .map_err(|error| error.to_string())?;
               if target != expected {
                  return Err("focused call: Windows camera call target changed".to_owned());
               }
               if let Some(storage) = storage {
                  storage.store(target, Ordering::Release);
               }
               CodeEdit::new(image, site, bytes)
            })
            .collect::<Result<Vec<_>, _>>()?;
         Ok::<_, String>((sites.bind(), edits))
      })
      .transpose()?;
   #[cfg(target_os = "windows")]
   let (camera_native, camera_edits) =
      camera.map_or_else(|| (None, Vec::new()), |(native, edits)| (Some(native), edits));
   #[cfg(target_os = "windows")]
   let chrome = chrome::windows::resolve(image, ix, sites.stage)
      .map(|((site, expected), native)| {
         let (target, bytes) = image.prepare_call(site, &[], tray_detour as *const () as usize)
            .map_err(|error| error.to_string())?;
         if target != expected {
            return Err("focused call: Windows toolbar call target changed".to_owned());
         }
         let edit = CodeEdit::new(image, site, bytes)?;
         TRAY_ORIGINAL.store(target, Ordering::Release);
         Ok((native, edit))
      })
      .transpose()?;
   #[cfg(target_os = "windows")]
   let (chrome_native, chrome_edit) =
      chrome.map_or((None, None), |(native, edit)| (Some(native), Some(edit)));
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
      #[cfg(target_os = "windows")]
      for edit in camera_edits {
         transaction.write(edit)?;
      }
      #[cfg(target_os = "windows")]
      if let Some(edit) = chrome_edit {
         transaction.write(edit)?;
      }
      transaction.write(tile)
   })?;
   #[cfg(target_os = "windows")]
   if let Some(chrome) = chrome_native {
      let _ = chrome::NATIVE.set(chrome);
      log::info!("focused call: Windows member row follows the toolbar animation");
   }
   #[cfg(target_os = "windows")]
   if let Some(camera) = camera_native {
      let _ = camera::NATIVE.set(camera);
      log::info!("focused call: native Windows camera zoom enabled");
   }
   Ok(())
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
      "mov rax, [rbp + 0x5a0]",
      "mov [rsp + 0x198], rax",
      "mov rax, [rbp + 0x5a8]",
      "mov [rsp + 0x1a0], rax",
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
      "movss [rsp + 0x170], xmm9",
      "mov eax, [rbp + 0x42c]",
      "mov [rsp + 0x174], eax",
      "lea r9, [rsp + 0x170]",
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

#[cfg(target_os = "windows")]
type TrayAnimation = unsafe extern "C" fn(
   *mut [u32; 3], *mut c_void, *mut c_void, *mut c_void,
) -> *mut [u32; 3];

#[cfg(target_os = "windows")]
unsafe extern "C" fn tray_detour(
   output: *mut [u32; 3],
   state: *mut c_void,
   window: *mut c_void,
   app: *mut c_void,
) -> *mut [u32; 3] {
   let original = TRAY_ORIGINAL.load(Ordering::Acquire);
   // SAFETY: the redirected call verifies the original and output slots.
   let original = unsafe { std::mem::transmute::<usize, TrayAnimation>(original) };
   let result = unsafe { original(output, state, window, app) };
   // SAFETY: the original initialized the slide at output offset +8.
   let reveal = f32::from_bits(unsafe { output.cast::<u32>().add(2).read() });
   // SAFETY: the tray's Window and App are still live on the UI thread.
   unsafe { chrome::tray_reveal(window, app, reveal) };
   result
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn camera_frame_shim() {
   core::arch::naked_asm!(
      "sub rsp, 0x48",
      "mov rax, [rsp + 0x70]", // native fifth argument, App
      "mov [rsp + 0x20], rax",
      "movss [rsp + 0x28], xmm7", // native horizontal pan
      "movss [rsp + 0x30], xmm8", // native vertical pan
      "call {capture}",
      "add rsp, 0x48",
      "ret",
      capture = sym camera::capture_frame,
   );
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn camera_dimensions_shim() {
   hook_frame!(
      0x238, ""; camera::select_camera, CAMERA_DIMENSIONS_ORIGINAL,
      "mov rcx, [rsp + 0x30]", // native user ID
      "lea rdx, [rsp + 0x48]", // native media selector in r8
   );
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn camera_minimap_shim() {
   hook_frame!(
      0x238, ""; camera::select_camera_minimap, CAMERA_MINIMAP_ORIGINAL,
      "mov rcx, [rsp + 0x30]",
      "lea rdx, [rsp + 0x48]",
   );
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn camera_badge_shim() {
   hook_frame!(
      0x238, ""; camera::anchor_badge, CAMERA_BADGE_ORIGINAL,
      "mov rcx, [rsp + 0x30]",
   );
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn camera_backdrop_shim() {
   hook_frame!(
      0x238, ""; camera::show_call_backdrop, CAMERA_BACKDROP_ORIGINAL,
      "mov rcx, [rsp + 0x30]",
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
   let render = |[width, height]: [f32; 2]| {
      // SAFETY: the original wrapper has this live ABI.
      unsafe { original(sret, tile, state, width, height, mode, flags, window, cx) }
   };
   #[cfg(target_os = "windows")]
   {
      let focus = camera::Focus {
         tile: state.cast(),
         window,
         context: cx,
         size: [width, height],
         viewport,
      };
      // SAFETY: the verified tile wrapper supplies the live render context.
      if unsafe { focus.render(sret, |size| { overlays::render_tile(viewport, || render(size)); }) } {
         return sret;
      }
   }
   #[cfg(not(target_os = "windows"))]
   let out = overlays::render_tile(viewport, || render([width, height]));
   #[cfg(target_os = "windows")]
   let out = sret;
   if let Some(viewport) = viewport {
      // SAFETY: the builder initialized its AnyElement output.
      unsafe { place_tile(sret, viewport) };
   }
   out
}
