//! Shared layout, model ownership, and native camera zoom routing.

use std::{
   cell::{Cell, RefCell},
   ffi::c_void,
   mem::{MaybeUninit, offset_of},
   ptr,
   sync::OnceLock,
};

use crate::{
   gpui::{self, RawAnyElement, gpui_px},
   layout::{self, Target},
};

use super::{OverlayAvoidance, Rect, Viewport, focus_target, zoom_panel_size};

const CONTROLS_INSET: f32 = 8.0;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "arm64/camera.rs"]
pub(super) mod macos;
#[path = "cross_platform/camera.rs"]
pub(super) mod windows;

pub(super) unsafe fn has_camera(tile: *const u64) -> bool {
   // SAFETY: the caller checked the participant variant, and the platform's
   // camera locator validated the active-video flag in this build.
   NATIVE.get().is_some() && unsafe { tile.cast::<u8>().add(0x13).read() & 1 != 0 }
}

#[repr(C)]
struct VideoSize {
   ready: u32,
   width: u32,
   height: u32,
}

// The native renderer consumes the entity and its optional view. Keep an
// independent native reference for each of the two render calls.
#[repr(C)]
struct ZoomEntity([u64; 4]);

#[repr(C)]
struct PictureProps {
   zoom: ZoomEntity,
   call_view: [u64; 4],
   id: u64,
   size: [f32; 2],
}

#[repr(C)]
struct ControlProps {
   zoom: ZoomEntity,
   id: u64,
   visibility: [u64; 4],
}

#[repr(C, align(16))]
struct ZoomElement([u8; 0x88]);

#[cfg(target_os = "macos")]
type OriginalFrame = unsafe extern "C" fn(*mut u64, u64, u32, *mut c_void, f32);
#[cfg(target_os = "windows")]
type OriginalFrame = unsafe extern "C" fn(*mut u64, u64, u32, f32, *mut c_void) -> *mut u64;
type Dimensions = unsafe extern "C" fn(*mut VideoSize, u64, u32, *mut c_void);
type Model = unsafe extern "C" fn(*mut ZoomEntity, *const u8, usize, *mut c_void, *mut c_void);
type CloneModel = unsafe extern "C" fn(*mut ZoomEntity, *const ZoomEntity);
type DropModel = unsafe extern "C" fn(*mut ZoomEntity);
type Picture = unsafe extern "C" fn(*mut ZoomElement, *mut PictureProps, *mut c_void, *mut c_void);
type Controls = unsafe extern "C" fn(*mut ZoomElement, *mut ControlProps, *mut c_void, *mut c_void);
type IntoAny = unsafe extern "C" fn(*mut RawAnyElement, *mut ZoomElement);

pub(super) struct Native {
   original_frame: OriginalFrame,
   #[cfg(target_os = "windows")]
   model_factory: windows::ModelFactory,
   dimensions: Dimensions,
   models: Models,
   picture: Picture,
   controls: Controls,
   into_any: IntoAny,
}

pub(super) static NATIVE: OnceLock<Native> = OnceLock::new();

thread_local! {
   static SOURCE: Cell<Option<u64>> = const { Cell::new(None) };
   static TRANSFORM: Cell<Option<ZoomTransform>> = const { Cell::new(None) };
   static MINIMAP_VISIBLE: Cell<bool> = const { Cell::new(false) };
   static TILE_STYLE: Cell<Option<TileStyle>> = const { Cell::new(None) };
   static FOCUSED_MODEL: RefCell<Option<OwnedModel>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CameraKey {
   id: u64,
   window: *mut c_void,
   app: *mut c_void,
}

struct OwnedModel {
   key: CameraKey,
   entity: ZoomEntity,
   release: DropModel,
}

impl Drop for OwnedModel {
   fn drop(&mut self) {
      // SAFETY: the cached entity owns one native reference.
      unsafe { (self.release)(&raw mut self.entity) };
   }
}

struct Models {
   create: Model,
   clone: CloneModel,
   release: DropModel,
}

impl Models {
   unsafe fn for_render(&self, key: CameraKey) -> (ZoomEntity, ZoomEntity) {
      let reuse =
         FOCUSED_MODEL.with_borrow(|model| model.as_ref().is_some_and(|model| model.key == key));
      if !reuse {
         let label = format!("call-fixes-camera-{}", key.id);
         let mut entity = MaybeUninit::uninit();
         // SAFETY: the focused tile passes a live Window and App.
         unsafe {
            (self.create)(
               entity.as_mut_ptr(),
               label.as_ptr(),
               label.len(),
               key.window,
               key.app,
            );
         }
         FOCUSED_MODEL.replace(Some(OwnedModel {
            key,
            // SAFETY: the native constructor initializes its entity output.
            entity: unsafe { entity.assume_init() },
            release: self.release,
         }));
      }
      FOCUSED_MODEL.with_borrow(|model| {
         let model = model.as_ref().expect("focused camera model");
         let mut picture = MaybeUninit::uninit();
         let mut controls = MaybeUninit::uninit();
         // SAFETY: each renderer consumes its own reference. The cache
         // keeps the original entity alive between camera redraws.
         unsafe {
            (self.clone)(picture.as_mut_ptr(), &raw const model.entity);
            (self.clone)(controls.as_mut_ptr(), &raw const model.entity);
            (picture.assume_init(), controls.assume_init())
         }
      })
   }
}

struct CameraSource {
   previous_id: Option<u64>,
   previous_transform: Option<ZoomTransform>,
   previous_minimap_visible: bool,
}

impl CameraSource {
   fn enter(id: u64) -> Self {
      Self {
         previous_id: SOURCE.replace(Some(id)),
         previous_transform: TRANSFORM.take(),
         previous_minimap_visible: MINIMAP_VISIBLE.take(),
      }
   }
}

impl Drop for CameraSource {
   fn drop(&mut self) {
      SOURCE.set(self.previous_id);
      TRANSFORM.set(self.previous_transform);
      MINIMAP_VISIBLE.set(self.previous_minimap_visible);
   }
}

/// The native zoom renderers request a screen share. Only the synthetic
/// camera component with the active user ID selects the camera feed.
pub(super) unsafe extern "C" fn select_camera(id: u64, selector: *mut u64) {
   if SOURCE.get() == Some(id) {
      // SAFETY: the platform shim supplies the saved selector slot.
      unsafe { selector.write(0) };
   }
}

pub(super) unsafe extern "C" fn select_camera_minimap(id: u64, selector: *mut u64) {
   if SOURCE.get() == Some(id) {
      MINIMAP_VISIBLE.set(true);
      // SAFETY: the minimap shim supplies the same saved selector slot.
      unsafe { select_camera(id, selector) };
   }
}

pub(super) struct Focus {
   pub tile: *const u64,
   pub window: *mut c_void,
   pub context: *mut c_void,
   pub size: [f32; 2],
   pub viewport: Option<Viewport>,
}

struct CameraView {
   key: CameraKey,
   size: [f32; 2],
   origin: [f32; 2],
   aspect: f32,
}

struct ZoomUi {
   input: RawAnyElement,
   controls: RawAnyElement,
   transform: Option<ZoomTransform>,
   minimap_visible: bool,
}

fn controls_lift(
   tile: Rect,
   avoid: OverlayAvoidance,
   bottom: f32,
   aspect: f32,
   expanded: bool,
) -> f32 {
   let Some(row) = avoid.strip else { return 0.0 };
   let scale = row.height / 112.0;
   let [width, height] = if expanded {
      let [width, height] = zoom_panel_size(aspect, 1.0);
      // The native panel has 4px padding and an 80px minimum controls row.
      [(width.max(80.0) + 8.0) * scale, (height + 8.0) * scale]
   } else {
      [32.0 * scale; 2]
   };
   let panel = Rect {
      x: tile.x + tile.width - CONTROLS_INSET - width,
      y: tile.y + tile.height - bottom - height,
      width,
      height,
   };
   panel.y - avoid.place(panel).y
}

#[derive(Clone, Copy)]
struct ZoomTransform {
   scale: f32,
   pan: [f32; 2],
}

impl ZoomTransform {
   fn bounds(self, size: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
      if !(1.0..=5.0).contains(&self.scale) || self.pan.iter().any(|pan| !pan.is_finite()) {
         return None;
      }
      let scaled = size.map(|v| v * self.scale);
      let extra = std::array::from_fn::<_, 2, _>(|i| (scaled[i] - size[i]) * 0.5);
      let origin = std::array::from_fn(|i| self.pan[i].clamp(-extra[i], extra[i]) - extra[i]);
      Some((origin, scaled))
   }
}

#[derive(Clone, Copy)]
struct CameraCrop {
   origin: [f32; 2],
   size: [f32; 2],
   badge_insets: [f32; 3],
}

impl CameraCrop {
   fn from_zoom(viewport: [f32; 2], camera: &CameraView, zoom: ZoomTransform) -> Option<Self> {
      let (offset, _) = zoom.bounds(camera.size)?;
      let size = viewport.map(|value| value * zoom.scale);
      let origin =
         std::array::from_fn(|axis| offset[axis] + camera.origin[axis] * (1.0 - zoom.scale));
      // Translate the original viewport's three badge edges into the larger tile.
      let badge_insets = [
         -origin[0],
         origin[0] + size[0] - viewport[0],
         origin[1] + size[1] - viewport[1],
      ];
      Some(Self {
         origin,
         size,
         badge_insets,
      })
   }
}

#[derive(Clone, Copy)]
struct TileStyle {
   badge_insets: Option<[f32; 3]>,
}

pub(super) unsafe extern "C" fn show_call_backdrop(div: *mut c_void) {
   if TILE_STYLE.get().is_some() {
      // SAFETY: the verified slot holds the focused camera tile's Div.
      unsafe { gpui::style_borrowed_div(div, |style| style.clear_background()) };
   }
}

pub(super) unsafe extern "C" fn anchor_badge(div: *mut c_void) {
   let Some(insets) = TILE_STYLE.get().and_then(|style| style.badge_insets) else {
      return;
   };
   // SAFETY: this hook receives the live native name container after its
   // absolute left, right, and bottom insets were set, before it is moved.
   unsafe {
      gpui::style_borrowed_div(div, |style| {
         let edges = [style.at.inset[3], style.at.inset[1], style.at.inset[2]];
         for (edge, offset) in edges.into_iter().zip(insets) {
            if let Some(native) = style.pixel_length(edge) {
               style.length(edge, gpui_px(native + offset));
            }
         }
      });
   }
}

impl Focus {
   pub(super) unsafe fn render(
      self,
      output: *mut RawAnyElement,
      render_tile: impl FnOnce([f32; 2]),
   ) -> bool {
      let size = self.size;
      // SAFETY: the inline tile call supplies the live render context.
      let Some((native, camera)) = (unsafe { self.camera_view(size) }) else {
         render_tile(size);
         return false;
      };
      let (Some(mut wrapper), Some(mut controls_layer), Some(mut input_layer)) =
         (gpui::raw_div(), gpui::raw_div(), gpui::raw_div())
      else {
         render_tile(self.size);
         return false;
      };

      // Build the controls from the focused camera regardless of which
      // native video element the tile will choose to render.
      let mut ui = unsafe { native.elements(camera.key, camera.size) };
      let picture = ui
         .transform
         .filter(|transform| transform.scale > 1.0)
         .and_then(|transform| CameraCrop::from_zoom(size, &camera, transform))
         .and_then(|crop| Some((crop, gpui::raw_div()?)));
      let [width, height] = size;
      gpui::style_div(&mut wrapper, |style| {
         style.length(style.at.size[0], gpui_px(width));
         style.length(style.at.size[1], gpui_px(height));
         style.float(style.at.flex_shrink, 0.0);
         if let Some(view) = self.viewport.filter(|view| view.wrap_tile) {
            let left = view.rect.x - (view.stage_width - width) * 0.5;
            style.length(style.at.inset[3], gpui_px(left));
         }
         if picture.is_some() {
            style.set_byte(style.at.overflow_x, OVERFLOW_HIDDEN);
            style.set_byte(style.at.overflow_y, OVERFLOW_HIDDEN);
         }
      });
      let toolbar_inset = self.viewport.map_or(0.0, |view| view.overlay_bottom_inset);
      let bottom = toolbar_inset + camera.origin[1] + CONTROLS_INSET;
      let lift = self.viewport.map_or(0.0, |view| {
         view.overlay_avoidance.map_or(0.0, |avoid| {
            controls_lift(view.rect, avoid, bottom, camera.aspect, ui.minimap_visible)
         })
      });
      gpui::style_div(&mut controls_layer, |style| {
         style.set_byte(style.at.position, ABSOLUTE);
         style.length(style.at.inset[1], gpui_px(CONTROLS_INSET));
         style.length(style.at.inset[2], gpui_px(bottom + lift));
      });
      set_frame(&mut input_layer, camera.origin, camera.size);
      let crop = picture.as_ref().map(|(crop, _)| *crop);
      let mut badge_insets = crop.map_or([0.0; 3], |crop| crop.badge_insets);
      badge_insets[2] += toolbar_inset;
      let previous_style = TILE_STYLE.replace(Some(TileStyle {
         badge_insets: (crop.is_some() || toolbar_inset > 0.0).then_some(badge_insets),
      }));
      render_tile(crop.map_or(size, |crop| crop.size));
      TILE_STYLE.set(previous_style);

      // SAFETY: render_tile initialized the original native tile element.
      let mut tile = unsafe { ptr::read(output) };
      if let Some((crop, mut canvas)) = picture {
         set_frame(&mut canvas, crop.origin, crop.size);
         gpui::push_any(&mut canvas, &mut tile);
         gpui::push_div(&mut wrapper, canvas);
      } else {
         gpui::push_any(&mut wrapper, &mut tile);
      }
      gpui::push_any(&mut input_layer, &mut ui.input);
      gpui::push_any(&mut controls_layer, &mut ui.controls);
      gpui::push_div(&mut wrapper, input_layer);
      gpui::push_div(&mut wrapper, controls_layer);
      gpui::write_any(wrapper, output);
      true
   }

   unsafe fn camera_view(
      &self,
      [width, height]: [f32; 2],
   ) -> Option<(&'static Native, CameraView)> {
      let native = NATIVE.get()?;
      // SAFETY: the common inline call ABI supplies the focused tile enum.
      let is_participant = !self.tile.is_null()
         && focus_target(unsafe { self.tile.read() }) == Some(Target::FocusedParticipant);
      if !is_participant || layout::current(Target::FocusedStream).is_none() {
         FOCUSED_MODEL.take();
         return None;
      }
      if self.window.is_null()
         || self.context.is_null()
         || ![width, height].iter().all(|&v| v.is_finite() && v > 1.0)
      {
         return None;
      }
      // SAFETY: the participant variant stores a user ID at +8. The call
      // context provides the App borrow used by the native zoom constructor.
      let key = CameraKey {
         id: unsafe { self.tile.add(1).read() },
         window: self.window,
         app: unsafe { self.context.cast::<*mut c_void>().read() },
      };
      if key.app.is_null() || key.id == 0 {
         return None;
      }

      let mut video = VideoSize {
         ready: 0,
         width: 0,
         height: 0,
      };
      // SAFETY: the participant renderer queries native camera dimensions
      // with this user ID, App pointer, and the camera selector.
      unsafe { (native.dimensions)(&raw mut video, key.id, 0, key.app) };
      if video.ready != 1 || video.width == 0 || video.height == 0 {
         return None;
      }
      let aspect = video.width as f32 / video.height as f32;
      let size = [width.min(height * aspect), height.min(width / aspect)];
      Some((
         native,
         CameraView {
            key,
            size,
            origin: [(width - size[0]) * 0.5, (height - size[1]) * 0.5],
            aspect,
         },
      ))
   }
}

/// Capture the transform computed by ZoomedPicture. Its camera instance
/// serves as the gesture surface while the native tile draws video.
#[cfg(target_os = "macos")]
pub(super) unsafe extern "C" fn capture_frame(
   output: *mut u64,
   id: u64,
   selector: u32,
   app: *mut c_void,
   scale: f32,
   pan_x: f32,
   pan_y: f32,
) {
   if unsafe { record_transform(output, id, scale, [pan_x, pan_y]) } {
      return;
   }
   if let Some(native) = NATIVE.get() {
      // SAFETY: other uses keep the original frame call and its arguments.
      unsafe { (native.original_frame)(output, id, selector, app, scale) };
   }
}

#[cfg(target_os = "windows")]
pub(super) unsafe extern "C" fn capture_frame(
   output: *mut u64,
   id: u64,
   selector: u32,
   scale: f32,
   app: *mut c_void,
   pan_x: f32,
   pan_y: f32,
) -> *mut u64 {
   if unsafe { record_transform(output, id, scale, [pan_x, pan_y]) } {
      return output;
   }
   if let Some(native) = NATIVE.get() {
      // SAFETY: the verified Win64 call forwards the same arguments.
      return unsafe { (native.original_frame)(output, id, selector, scale, app) };
   }
   // SAFETY: the renderer supplies the valid return slot even when dormant.
   unsafe { output.write(0) };
   output
}

unsafe fn record_transform(output: *mut u64, id: u64, scale: f32, pan: [f32; 2]) -> bool {
   if SOURCE.get() != Some(id) {
      return false;
   }
   TRANSFORM.set(Some(ZoomTransform { scale, pan }));
   // SAFETY: each verified frame callee represents an absent video element
   // by writing zero to the first word of its return slot.
   unsafe { output.write(0) };
   true
}

const ABSOLUTE: u8 = 1;
const OVERFLOW_HIDDEN: u8 = 2;

fn set_frame(div: &mut gpui::RawDiv, origin: [f32; 2], size: [f32; 2]) {
   gpui::style_div(div, |style| {
      style.set_byte(style.at.position, ABSOLUTE);
      style.length(style.at.inset[3], gpui_px(origin[0]));
      style.length(style.at.inset[0], gpui_px(origin[1]));
      style.length(style.at.size[0], gpui_px(size[0]));
      style.length(style.at.size[1], gpui_px(size[1]));
      style.float(style.at.flex_shrink, 0.0);
   });
}

impl Native {
   unsafe fn elements(&self, key: CameraKey, size: [f32; 2]) -> ZoomUi {
      let _source = CameraSource::enter(key.id);
      let mut picture = MaybeUninit::uninit();
      let mut controls = MaybeUninit::uninit();
      // SAFETY: the native functions consume the cloned entity references.
      // The optional views are absent. The native picture and controls
      // attach their input handlers to the same retained model.
      unsafe {
         let (picture_model, controls_model) = self.models.for_render(key);
         let mut picture_props = PictureProps {
            zoom: picture_model,
            call_view: [0; 4],
            id: key.id,
            size,
         };
         let mut control_props = ControlProps {
            zoom: controls_model,
            id: key.id,
            visibility: [0; 4],
         };
         (self.picture)(
            picture.as_mut_ptr(),
            &raw mut picture_props,
            key.window,
            key.app,
         );
         (self.controls)(
            controls.as_mut_ptr(),
            &raw mut control_props,
            key.window,
            key.app,
         );
         let mut picture_any = MaybeUninit::uninit();
         let mut controls_any = MaybeUninit::uninit();
         (self.into_any)(picture_any.as_mut_ptr(), picture.as_mut_ptr());
         (self.into_any)(controls_any.as_mut_ptr(), controls.as_mut_ptr());
         ZoomUi {
            input: picture_any.assume_init(),
            controls: controls_any.assume_init(),
            transform: TRANSFORM.take(),
            minimap_visible: MINIMAP_VISIBLE.get(),
         }
      }
   }
}

const _: () = {
   assert!(size_of::<PictureProps>() == 0x50);
   assert!(offset_of!(PictureProps, id) == 0x40);
   assert!(offset_of!(PictureProps, size) == 0x48);
   assert!(size_of::<ControlProps>() == 0x48);
   assert!(offset_of!(ControlProps, id) == 0x20);
   assert!(offset_of!(ControlProps, visibility) == 0x28);
};

#[cfg(test)]
mod tests {
   use super::*;

   const TILE: Rect = Rect {
      x: 7.0,
      y: 13.0,
      width: 600.0,
      height: 800.0,
   };

   fn member_row(right: f32, top: f32, progress: f32) -> OverlayAvoidance {
      OverlayAvoidance {
         options: layout::MemberOverlayAvoidance {
            gap: layout::Length::Pixels(8.0),
            name_width: layout::Length::Pixels(160.0),
         },
         expanded_top: top,
         progress,
         stream_aspect: 1.0,
         strip: Some(Rect {
            x: 20.0,
            y: top,
            width: right - 20.0,
            height: 112.0,
         }),
      }
   }

   #[test]
   fn controls_lift_only_when_the_native_footprint_overlaps_the_row() {
      // The right edge is 599. Portrait needs 88px and the 4:3 panel
      // needs 168px. The compact button always needs 32px.
      for (aspect, expanded, panel_left) in [
         (9.0 / 16.0, false, 567.0),
         (4.0 / 3.0, false, 567.0),
         (9.0 / 16.0, true, 511.0),
         (4.0 / 3.0, true, 431.0),
      ] {
         let place = |row_right, row_top| {
            controls_lift(TILE, member_row(row_right, row_top, 1.0), 80.0, aspect, expanded)
         };
         assert_eq!(place(panel_left - 1.0, 720.0), 0.0);
         assert_eq!(place(panel_left, 720.0), 0.0);
         assert_eq!(place(panel_left + 1.0, 720.0), 21.0);
         assert_eq!(place(panel_left + 1.0, 733.0), 0.0);
         assert_eq!(place(panel_left + 1.0, 734.0), 0.0);
         assert_eq!(place(panel_left + 1.0, 732.0), 9.0);
      }
   }

   #[test]
   fn expanded_panel_follows_member_and_toolbar_animation() {
      let frames = [0.0, 0.25, 0.5, 0.75, 1.0];
      for progress in frames.into_iter().chain(frames.into_iter().rev()) {
         let bottom = |row_top| {
            733.0 - controls_lift(TILE, member_row(575.0, row_top, progress), 80.0, 0.5625, true)
         };
         assert_eq!(bottom(680.0), 733.0 - 61.0 * progress);
         assert_eq!(bottom(720.0), 733.0 - 21.0 * progress);
         assert_eq!(bottom(752.0), 733.0);
      }
   }

   #[test]
   fn camera_crop_centers_zoom_and_clamps_pan_to_the_edges() {
      let size = [600.0, 1000.0];
      let neutral = ZoomTransform {
         scale: 1.0,
         pan: [0.0, 0.0],
      };
      let zoomed = ZoomTransform {
         scale: 2.0,
         pan: [0.0, 0.0],
      };
      assert_eq!(neutral.bounds(size), Some(([0.0, 0.0], size)));
      assert_eq!(
         zoomed.bounds(size),
         Some(([-300.0, -500.0], [1200.0, 2000.0]))
      );
      let panned = ZoomTransform {
         pan: [50.0, -200.0],
         ..zoomed
      };
      assert_eq!(
         panned.bounds(size),
         Some(([-250.0, -700.0], [1200.0, 2000.0]))
      );
      let at_edge = ZoomTransform {
         pan: [400.0, -600.0],
         ..zoomed
      };
      assert_eq!(
         at_edge.bounds(size),
         Some(([0.0, -1000.0], [1200.0, 2000.0]))
      );
   }

   #[test]
   fn panning_anchors_both_horizontal_edges_and_the_bottom_of_the_badge() {
      let viewport = [800.0, 1000.0];
      let camera = CameraView {
         key: CameraKey {
            id: 10,
            window: ptr::null_mut(),
            app: ptr::null_mut(),
         },
         size: [600.0, 1000.0],
         origin: [100.0, 0.0],
         aspect: 0.6,
      };
      let crop = CameraCrop::from_zoom(
         viewport,
         &camera,
         ZoomTransform {
            scale: 2.0,
            pan: [50.0, -200.0],
         },
      )
      .unwrap();
      assert_eq!(crop.origin, [-350.0, -700.0]);
      assert_eq!(crop.size, [1600.0, 2000.0]);
      assert_eq!(crop.badge_insets, [350.0, 450.0, 300.0]);
   }

   #[test]
   fn redraws_clone_the_existing_model_and_switching_camera_releases_it() {
      use std::sync::atomic::{AtomicU64, Ordering};

      static CREATED: AtomicU64 = AtomicU64::new(0);
      static RELEASED: AtomicU64 = AtomicU64::new(0);

      unsafe extern "C" fn create(
         output: *mut ZoomEntity,
         _label: *const u8,
         _len: usize,
         _window: *mut c_void,
         _app: *mut c_void,
      ) {
         let serial = CREATED.fetch_add(1, Ordering::Relaxed) + 1;
         // SAFETY: the test caller provides an uninitialized output slot.
         unsafe { output.write(ZoomEntity([serial; 4])) };
      }

      unsafe extern "C" fn duplicate(output: *mut ZoomEntity, entity: *const ZoomEntity) {
         // SAFETY: the fixture supplies two live slots with distinct ownership.
         unsafe { output.write(ZoomEntity((*entity).0)) };
      }

      unsafe extern "C" fn release(_entity: *mut ZoomEntity) {
         RELEASED.fetch_add(1, Ordering::Relaxed);
      }

      let models = Models {
         create,
         clone: duplicate,
         release,
      };
      let camera = CameraKey {
         id: 10,
         window: ptr::null_mut(),
         app: ptr::null_mut(),
      };
      let next = CameraKey { id: 11, ..camera };
      let render = |key| {
         // SAFETY: the mocked native functions never use Window or App.
         let (picture, controls) = unsafe { models.for_render(key) };
         assert_eq!(picture.0, controls.0);
         picture.0[0]
      };

      assert_eq!(render(camera), 1);
      assert_eq!(render(camera), 1);
      assert_eq!(RELEASED.load(Ordering::Relaxed), 0);
      assert_eq!(render(next), 2);
      assert_eq!(RELEASED.load(Ordering::Relaxed), 1);
      drop(FOCUSED_MODEL.take());
      assert_eq!(RELEASED.load(Ordering::Relaxed), 2);
   }

   #[test]
   fn camera_source_does_not_redirect_another_video_or_outlive_render() {
      let select = |id, initializer| {
         let mut selector = initializer;
         // SAFETY: the selector lives for the duration of the callback.
         unsafe { select_camera(id, &raw mut selector) };
         selector
      };
      let minimap = |id| {
         let mut selector = 1;
         // SAFETY: the selector lives for the duration of the callback.
         unsafe { select_camera_minimap(id, &raw mut selector) };
         selector
      };
      assert_eq!(select(10, 1), 1);
      assert_eq!(minimap(10), 1);
      assert!(!MINIMAP_VISIBLE.get());
      {
         let _scope = CameraSource::enter(10);
         assert_eq!(select(10, 1), 0);
         assert_eq!(select(11, 1), 1);
         assert_eq!(minimap(11), 1);
         assert!(!MINIMAP_VISIBLE.get());
         assert_eq!(minimap(10), 0);
         assert!(MINIMAP_VISIBLE.get());
         {
            let _nested = CameraSource::enter(11);
            assert!(!MINIMAP_VISIBLE.get());
            assert_eq!(select(10, 1), 1);
            assert_eq!(select(11, 1), 0);
         }
         assert_eq!(select(10, 1), 0);
         assert!(MINIMAP_VISIBLE.get());
      }
      assert_eq!(select(10, 1), 1);
      assert!(!MINIMAP_VISIBLE.get());
   }
}
