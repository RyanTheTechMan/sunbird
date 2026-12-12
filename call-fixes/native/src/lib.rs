//! Call Fixes' companion for Sunbird's native plugin loader.

use std::{
   ffi::c_void,
   path::Path,
   sync::{
      Mutex,
      OnceLock,
      PoisonError,
   },
};

use phoenix_hook::image::{
   Format,
   Image,
};
pub use phoenix_sigs::{
   Found,
   index,
};
use phoenix_sigs::{
   file::{
      BinaryFile,
      Machine,
   },
   index::{
      Index,
      Isa,
      Parts,
   },
};

mod focused_stream;
mod gpui;
mod layout;
mod locate;
#[path = "../../src/rules.rs"] mod rules;

type Reply = unsafe extern "C" fn(*mut c_void, *const u8, usize);

/// The prefix shared by Sunbird v0.7.2 and later versions of native ABI 1.
/// Fields past index are deliberately excluded.
#[repr(C)]
#[derive(Clone, Copy)]
struct Api {
   version:      u32,
   context:      usize,
   log:          unsafe extern "C" fn(usize, u32, *const u8, usize),
   hook:         unsafe extern "C" fn(usize, *mut c_void, *mut c_void, *mut *mut c_void) -> i32,
   unhook:       unsafe extern "C" fn(usize, *mut c_void) -> i32,
   query:        unsafe extern "C" fn(usize, *const u8, usize, Reply, *mut c_void) -> i32,
   observe_draw: unsafe extern "C" fn(usize, Option<unsafe extern "C" fn(usize, i32)>) -> i32,
   redraw:       unsafe extern "C" fn(usize),
   index:        unsafe extern "C" fn(usize) -> *const c_void,
}

static INSTALLATION: OnceLock<Result<(), String>> = OnceLock::new();
static ACTIVE: Mutex<Option<Api>> = Mutex::new(None);

fn active() -> std::sync::MutexGuard<'static, Option<Api>> {
   ACTIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

unsafe fn read_api(api: *const Api) -> Option<Api> {
   if api.is_null() || unsafe { api.cast::<u32>().read() } != 1 {
      return None;
   }
   // SAFETY: ABI 1 guarantees this prefix through index.
   Some(unsafe { api.read() })
}

fn text_log(api: Api, level: u32, message: &str) {
   // SAFETY: the host copies the bytes during the call.
   unsafe { (api.log)(api.context, level, message.as_ptr(), message.len()) };
}

fn discord_executable(name: &str, windows: bool) -> bool {
   if windows {
      name.eq_ignore_ascii_case("Discord.exe")
         || name.eq_ignore_ascii_case("DiscordDevelopment.exe")
   } else {
      name.eq_ignore_ascii_case("Discord")
   }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn sunbird_native_early(api: *const Api) -> i32 {
   let Some(api) = (unsafe { read_api(api) }) else {
      return 1;
   };
   let installed = INSTALLATION.get_or_init(|| {
      std::panic::catch_unwind(|| install(api))
         .map_err(|_| "focused call adapter initialization panicked".to_owned())?
   });
   match installed {
      Ok(()) => text_log(api, 2, "Call Fixes adapter installed before rendering"),
      Err(error) => text_log(api, 1, error),
   }
   // A rejected layout still needs to expose its reason to the WASM guest.
   0
}

fn install(api: Api) -> Result<(), String> {
   // SAFETY: the executable stays mapped and rendering has yet to start.
   let images = unsafe { Image::loaded() };
   let image = images
      .into_iter()
      .find(|image| {
         discord_executable(image.file_name(), cfg!(windows))
            && focused_stream::supports_image(image)
      })
      .ok_or("Call Fixes does not recognize this Discord executable")?;
   let image = Box::leak(Box::new(image));
   // SAFETY: the host holds the shared index for the process lifetime.
   let parts = unsafe { (api.index)(api.context).cast::<Parts>().as_ref() };
   let index = parts
      .and_then(|parts| unsafe { Index::from_parts(image, Isa::HOST, parts).ok() })
      .unwrap_or_else(|| Index::new(image, Isa::HOST));
   focused_stream::install(image, &index).map_err(|error| {
      match error {
         focused_stream::InstallError::Unavailable(error) => error,
         focused_stream::InstallError::IncompleteRollback(error) => {
            text_log(
               api,
               0,
               "Call Fixes could not recover an incomplete native patch; exiting before rendering",
            );
            text_log(api, 0, &error);
            std::process::abort()
         },
      }
   })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn sunbird_native_init(api: *const Api) -> i32 {
   let Some(api) = (unsafe { read_api(api) }) else {
      return 1;
   };
   // This is also called after the renderer starts. Only the early path writes
   // code.
   *active() = Some(api);
   0
}

#[unsafe(no_mangle)]
extern "C" fn sunbird_native_unload() {
   if let Some(api) = active().take() {
      layout::clear(api.context);
      // SAFETY: the host callback remains available while it unloads the
      // plugin.
      unsafe { (api.redraw)(api.context) };
   }
}

fn place(config: &[u8]) -> Result<&'static str, String> {
   let installation = match INSTALLATION.get() {
      Some(installation) => installation,
      None => return Ok("restart-required"),
   };
   installation.as_ref().map_err(Clone::clone)?;
   let placement: rules::Placement =
      serde_json::from_slice(config).map_err(|err| err.to_string())?;
   if placement.version != rules::PROTOCOL_VERSION {
      return Err("Call Fixes adapter version differs from its WASM plugin".to_owned());
   }
   let state = active();
   let api = state.ok_or("Call Fixes adapter is unloaded")?;
   layout::set(api.context, placement);
   drop(state);
   // SAFETY: Sunbird owns this callback and it stays mapped until process exit.
   unsafe { (api.redraw)(api.context) };
   Ok("ready")
}

#[unsafe(no_mangle)]
unsafe extern "C" fn call_fixes_place(
   bytes: *const u8,
   length: usize,
   reply: Reply,
   slot: *mut c_void,
) {
   let outcome = if bytes.is_null() || !(1..=8192).contains(&length) {
      Err("Invalid Call Fixes placement payload".to_owned())
   } else {
      // SAFETY: the host supplies a valid payload for the duration of the
      // export.
      place(unsafe { std::slice::from_raw_parts(bytes, length) })
   };
   let response = match outcome {
      Ok(status) => serde_json::json!({ "status": status }),
      Err(error) => serde_json::json!({ "status": "unavailable", "error": error }),
   }
   .to_string();
   // SAFETY: the host copies the reply synchronously.
   unsafe { reply(slot, response.as_ptr(), response.len()) };
}

/// Runs the same read-only validation as the startup adapter on an offline
/// executable.
pub fn check_binary(path: &Path, camera: bool) -> Result<(), Box<dyn std::error::Error>> {
   let bytes = std::fs::read(path)?;
   let file = BinaryFile::parse(&path.display().to_string(), &bytes)?;
   let image = file.image();
   let isa = match (file.machine(), image.format) {
      (Machine::Aarch64, Format::MachO) => Isa::Aarch64,
      (Machine::X86_64, Format::Pe) => Isa::X86_64 { win64: true },
      _ => return Err("no Call Fixes companion for this platform".into()),
   };
   focused_stream::check(image, &Index::new(image, isa), camera)?;
   Ok(())
}

#[cfg(test)]
mod lifecycle_tests {
   use rules::{
      Length,
      PROTOCOL_VERSION,
      Placement,
      Reference,
      Rule,
      Rules,
      Target,
   };

   use super::*;

   const COMPACT: Placement = Placement {
      version:     PROTOCOL_VERSION,
      participant: None,
      stream:      Rules {
         base:                            Rule {
            relative_to:          Reference::Call,
            inset:                [Length::Pixels(0.0); 4],
            overlay_bottom_inset: Length::Pixels(0.0),
            zoom_bottom_inset:    None,
         },
         when_members_collapsed:          None,
         member_row_top_from_call_bottom: None,
         member_row_animation:            None,
         member_overlay_avoidance:        None,
      },
   };

   #[test]
   fn recognizes_the_windows_development_executable() {
      assert!(discord_executable("Discord.exe", true));
      assert!(discord_executable("DISCORDDevelopment.exe", true));
      assert!(!discord_executable("Discord Development Helper.exe", true));
      assert!(discord_executable("Discord", false));
      assert!(!discord_executable("DiscordDevelopment.exe", false));
   }

   #[test]
   fn first_load_requests_restart_and_unload_only_clears_its_placement() {
      let encoded = serde_json::to_vec(&COMPACT).unwrap();
      assert_eq!(place(&encoded).unwrap(), "restart-required");
      assert!(layout::current(Target::FocusedStream).is_none());
      layout::set(5, serde_json::from_slice(&encoded).unwrap());
      layout::set(6, COMPACT);
      layout::clear(5);
      assert!(layout::current(Target::FocusedStream).is_some());
      assert!(layout::current(Target::FocusedParticipant).is_none());
      layout::clear(6);
      assert!(layout::current(Target::FocusedStream).is_none());
   }
}
