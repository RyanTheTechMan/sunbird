//! Win64 and SysV have separate call-tile signatures and stage frame slots.

use std::{
   ffi::c_void,
   sync::atomic::{AtomicUsize, Ordering},
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::focused_stream::{self, InlinePath};

use super::{
   MEMBER_STRIP_ORIGINAL, MEMBER_STRIP_RETURN, SPACER_ORIGINAL, STAGE_ORIGINAL, arm_spacer,
   capture_member_strip, overlays, place_tile, prepare, take_viewport,
};
use crate::gpui::RawAnyElement;

type TileFn = unsafe extern "C" fn(
   *mut RawAnyElement, *mut c_void, *mut c_void, f32, f32, u8,
   u8, *mut c_void, *mut c_void,
) -> *mut RawAnyElement;

static TILE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static PRIMARY_RETURN: AtomicUsize = AtomicUsize::new(0);
static NAME_BOTTOM_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static NAME_BADGE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ZOOM_LIFT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub(super) fn install(image: &Image<'static>, stage: usize, path: InlinePath) -> bool {
   #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
   let geometry_guard = image.read(stage, 6) == Some(&[0x41, 0xb7, 0x02, 0x45, 0x84, 0xed][..]) // mov r15b, 2; test r13b, r13b
      && has(image, stage - 0x500, 0x500, &[0xf3, 0x0f, 0x10, 0xbd, 0x58, 0x04, 0x00, 0x00]) // raw height -> xmm7
      && has(image, stage - 0x500, 0x500, &[0xf3, 0x44, 0x0f, 0x10, 0x85, 0x50, 0x04, 0x00, 0x00]) // width -> xmm8
      && has(image, stage - 0x500, 0x500, &[0xf3, 0x44, 0x0f, 0x58, 0xcf]) // usable height -> xmm9
      && image.read(stage - 0x2b, 5) == Some(&[0x66, 0x44, 0x0f, 0x6e, 0xfe][..]) // animation sample -> xmm15
      && image.read(stage + 0x75, 5) == Some(&[0xf3, 0x45, 0x0f, 0x5e, 0xf4][..]) // divide by aspect in xmm12
      && image.read(stage + 0x103, 8) == Some(&[0xf3, 0x0f, 0x10, 0x8d, 0xf0, 2, 0, 0][..]); // member row top
   #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
   let geometry_guard = image.read(stage, 6) == Some(&[0x41, 0xb6, 0x02, 0x45, 0x84, 0xed][..]) // mov r14b, 2; test r13b, r13b
      && has(image, stage - 0x600, 0x600, &[0x0f, 0x29, 0x44, 0x24, 0x70]) // raw width saved
      && has(image, stage - 0x600, 0x600, &[0xf3, 0x0f, 0x11, 0x4c, 0x24, 0x08]) // raw height saved
      && has(image, stage - 0x600, 0x600, &[0xf3, 0x0f, 0x58, 0xc2, 0xf3, 0x0f, 0x11, 0x44, 0x24, 0x28]) // usable height
      && image.read(stage - 0x143, 10) == Some(&[0xf3, 0x0f, 0x5d, 0xc1, 0xf3, 0x0f, 0x11, 0x44, 0x24, 0x30][..]) // save animation sample
      && image.read(stage - 0x118, 6) == Some(&[0xf3, 0x0f, 0x5e, 0x44, 0x24, 0x10][..]) // divide by saved aspect
      && image.read(stage - 0x4a4, 5) == Some(&[0x48, 0x89, 0x5c, 0x24, 0x38][..]) // save the focused tile
      && image.read(stage + 0x138, 6) == Some(&[0xf3, 0x0f, 0x10, 0x44, 0x24, 0x34][..]) // member row top
      && image.read(stage + 0x36a, 5) == Some(&[0x48, 0x8b, 0x5c, 0x24, 0x38][..]); // restore the focused tile

   #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
   let tile_guard = image.read(path.entry, 9) == Some(&[0x55, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xec][..])
      && has(image, path.entry, 0x50, &[0xf3, 0x0f, 0x10, 0x85, 0x90, 0, 0, 0]) // Win64 stack height
      && image.read(path.spacer + 0x11d, 7) == Some(&[0x48, 0x8d, 0x85, 0xf4, 0x02, 0, 0][..]) // member toggle y slot
      && image.read(path.return_to - 0x10, 7) == Some(&[0x4c, 0x8b, 0x85, 0x48, 4, 0, 0][..]); // focused tile argument
   #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
   let tile_guard = image.read(path.entry, 12) == Some(&[0x55, 0x41, 0x57, 0x41, 0x56, 0x53, 0x48, 0x83, 0xec, 0x68, 0x89, 0xcd][..])
      && has(image, path.entry, 0x40, &[0x44, 0x88, 0x40, 0x12]) // fifth integer argument is a byte flag
      && image.read(path.spacer + 0xec, 8) == Some(&[0x48, 0x8d, 0x8c, 0x24, 0xb4, 0, 0, 0][..]) // member toggle y slot
      && image.read(path.return_to - 0x1b, 3) == Some(&[0x48, 0x89, 0xda][..]); // focused tile argument

   if !geometry_guard || !tile_guard {
      log::warn!("focused stream: x86 viewer ABI guard failed");
      return false;
   }

   // SAFETY: install runs before the renderer. The guards above establish the
   // mid-function frame slots and arguments for this target's ABI.
   let Some(stage_orig) = (unsafe {
      crate::hook::<usize>(image, stage, stage_shim as *const () as usize, "focused stream stage")
   }) else {
      return false;
   };
   STAGE_ORIGINAL.store(stage_orig, Ordering::Release);
   // SAFETY: the locator verified the spacer load immediately upstream of the main tile.
   let Some(spacer_orig) = (unsafe {
      crate::hook::<usize>(image, path.spacer, spacer_shim as *const () as usize, "focused stream spacer")
   }) else { return false };
   SPACER_ORIGINAL.store(spacer_orig, Ordering::Release);
   PRIMARY_RETURN.store(path.return_to, Ordering::Release);
   // SAFETY: the checked wrapper ABI is unchanged by the caller gate.
   let Some(tile_orig) = (unsafe {
      crate::hook::<usize>(image, path.entry, tile_shim as *const () as usize, "focused stream tile")
   }) else {
      return false;
   };
   TILE_ORIGINAL.store(tile_orig, Ordering::Release);
   true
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
   // SAFETY: the locator verified the focused stream name bottom setter.
   let Some(name_orig) = (unsafe {
      crate::hook::<usize>(image, name, name_bottom_shim as *const () as usize, "focused stream name inset")
   }) else { return };
   NAME_BOTTOM_ORIGINAL.store(name_orig, Ordering::Release);
   // SAFETY: the locator verified the live scalar argument at the native lift site.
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

fn has(image: &Image<'_>, start: usize, len: usize, pattern: &[u8]) -> bool {
   image
      .read(start, len)
      .is_some_and(|bytes| bytes.windows(pattern.len()).any(|window| window == pattern))
}

// The guarded renderer already has an aligned stack. The extra space leaves
// the SysV red zone untouched and supplies Win64's 32-byte shadow space.
macro_rules! hook_frame {
   ($invoke:path, $original:path, $($capture:literal),+ $(,)?) => {
      core::arch::naked_asm!(
         "lea rsp, [rsp - 0x230]",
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
         "lea rsp, [rsp + 0x230]",
         "jmp qword ptr [rip + {original}]",
         invoke = sym $invoke,
         original = sym $original,
      )
   };
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn stage_shim() {
   hook_frame!(prepare, STAGE_ORIGINAL,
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

#[cfg(target_os = "linux")]
#[unsafe(naked)]
extern "C" fn stage_shim() {
   hook_frame!(prepare, STAGE_ORIGINAL,
      "mov eax, [rsp + 0x2a0]",
      "mov [rsp + 0x170], eax",
      "mov eax, [rsp + 0x258]",
      "mov [rsp + 0x174], eax",
      "mov eax, [rsp + 0x238]",
      "mov [rsp + 0x178], eax",
      "mov eax, [rsp + 0x260]",
      "mov [rsp + 0x17c], eax",
      "mov eax, [rsp + 0x240]",
      "mov [rsp + 0x180], eax",
      "lea rdi, [rsp + 0x170]",
      "lea rsi, [rsp + 0x27c]",
      "lea rdx, [rsp + 0x264]",
      "mov rcx, [rsp + 0x268]",
   );
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn spacer_shim() {
   hook_frame!(arm_spacer, SPACER_ORIGINAL, "lea rcx, [rbp + 0x2ec]", "lea rdx, [rbp + 0x2f4]");
}

#[cfg(target_os = "linux")]
#[unsafe(naked)]
extern "C" fn spacer_shim() {
   hook_frame!(arm_spacer, SPACER_ORIGINAL, "lea rdi, [rsp + 0x27c]", "lea rsi, [rsp + 0x2e4]");
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn member_strip_shim() {
   hook_frame!(capture_member_strip, MEMBER_STRIP_ORIGINAL,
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

#[cfg(target_os = "linux")]
#[unsafe(naked)]
extern "C" fn member_strip_shim() {
   hook_frame!(capture_member_strip, MEMBER_STRIP_ORIGINAL,
      "mov rdi, [rsp + 0x448]",
      "mov rsi, [rsp + 0x360]",
      "xor edx, edx",
      "cmp qword ptr [rsp + 0x368], -1",
      "setne dl",
      "mov eax, [rsp + 0x240]",
      "mov [rsp + 0x170], eax",
      "mov eax, [rsp + 0x244]",
      "mov [rsp + 0x174], eax",
      "mov eax, [rsp + 0x278]",
      "mov [rsp + 0x178], eax",
      "lea rcx, [rsp + 0x170]",
   );
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn name_bottom_shim() {
   hook_frame!(overlays::move_name, NAME_BOTTOM_ORIGINAL, "lea rcx, [rsp + 0x90]", "mov rdx, [rsp + 0x30]");
}

#[cfg(target_os = "linux")]
#[unsafe(naked)]
extern "C" fn name_bottom_shim() {
   hook_frame!(overlays::move_name, NAME_BOTTOM_ORIGINAL, "lea rdi, [rsp + 0x70]", "mov rsi, [rsp + 0x38]");
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn name_badge_shim() {
   hook_frame!(overlays::place_name, NAME_BADGE_ORIGINAL, "mov rcx, [rsp + 0x30]");
}

#[cfg(target_os = "linux")]
#[unsafe(naked)]
extern "C" fn name_badge_shim() {
   hook_frame!(overlays::place_name, NAME_BADGE_ORIGINAL, "mov rdi, [rsp + 0x38]");
}

#[cfg(target_os = "windows")]
#[unsafe(naked)]
extern "C" fn zoom_lift_shim() {
   hook_frame!(overlays::place_zoom, ZOOM_LIFT_ORIGINAL, "lea rcx, [rsp + 0x90]", "mov rdx, [rsp + 0x30]");
}

#[cfg(target_os = "linux")]
#[unsafe(naked)]
extern "C" fn zoom_lift_shim() {
   hook_frame!(overlays::place_zoom, ZOOM_LIFT_ORIGINAL, "lea rdi, [rsp + 0x70]", "mov rsi, [rsp + 0x38]");
}

#[unsafe(naked)]
extern "C" fn tile_shim() {
   core::arch::naked_asm!(
      // r11 is caller-saved and is not a parameter in either ABI.
      "mov r11, [rip + {return_to}]",
      "cmp [rsp], r11",
      "jne 2f",
      "jmp {detour}",
      "2:",
      "jmp qword ptr [rip + {original}]",
      return_to = sym PRIMARY_RETURN,
      detour = sym tile_detour,
      original = sym TILE_ORIGINAL,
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
   // SAFETY: the caller gate runs after installation and this is the wrapper's trampoline.
   let original = unsafe { std::mem::transmute::<usize, TileFn>(address) };
   let viewport = take_viewport();
   let (width, height) = viewport.map_or((width, height), |view| (view.rect.width, view.rect.height));
   // SAFETY: both ABIs place the two floats and six remaining inputs in
   // Phoenix's observed registers and stack slots.
   let out = overlays::render_tile(viewport, || {
      // SAFETY: the caller gate selects the verified wrapper with this live ABI.
      unsafe { original(sret, tile, state, width, height, mode, flags, window, cx) }
   });
   if let Some(viewport) = viewport {
      // SAFETY: the builder initialized its AnyElement output.
      unsafe { place_tile(sret, viewport) };
   }
   out
}
