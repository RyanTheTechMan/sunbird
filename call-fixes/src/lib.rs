use std::cell::Cell;

use sunbird::plugin::{
   host::running_on,
   log::{
      Level,
      write,
   },
   native,
   types::Platform,
};

mod rules;
use rules::{
   Length,
   MemberOverlayAvoidance,
   MemberRowAnimation,
   Placement,
   Reference,
   Rule,
   Rules,
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "behindThumbnails",
      title = "Use full call height",
      description = "Extend the stream behind member thumbnails and call controls. Turn off to \
                     keep it above the thumbnails or controls.",
      default = false
   )]
   full_height: bool,
   #[setting(
      key = "lowerMembersWhenControlsHide",
      title = "Lower members when call controls hide",
      description = "Slide the expanded thumbnails toward the bottom as the call controls hide.",
      default = true
   )]
   lower_members: bool,
}

const ZERO: Length = Length::Pixels(0.0);
const MEMBER_STRIP: Length = Length::Pixels(200.0);
const CALL_CONTROLS: Length = Length::Pixels(72.0);

fn rectangle(bottom: Length) -> Rule {
   Rule {
      relative_to:          Reference::Call,
      inset:                [ZERO, ZERO, bottom, ZERO],
      overlay_bottom_inset: ZERO,
      zoom_bottom_inset:    None,
   }
}

fn member_row(base: Rule, lower_members: bool) -> Rules {
   Rules {
      base,
      when_members_collapsed: None,
      member_row_top_from_call_bottom: Some(MEMBER_STRIP),
      member_row_animation: Some(MemberRowAnimation {
         collapsed_top_from_call_bottom: Length::Pixels(120.0),
         toggle_offset_from_row_top:     Length::Pixels(8.0),
         hidden_controls_offset:         lower_members.then_some(CALL_CONTROLS),
      }),
      member_overlay_avoidance: None,
   }
}

fn placement(options: Options) -> Placement {
   let row = |bottom| member_row(rectangle(bottom), options.lower_members);
   let (stream, participant) = if options.full_height {
      let mut stream = row(ZERO);
      stream.base.overlay_bottom_inset = CALL_CONTROLS;
      stream.base.zoom_bottom_inset = Some(ZERO);
      stream.member_overlay_avoidance = Some(MemberOverlayAvoidance {
         gap:        Length::Pixels(8.0),
         name_width: Length::Pixels(160.0),
      });
      (stream, Some(row(CALL_CONTROLS)))
   } else {
      let mut stream = row(MEMBER_STRIP);
      stream.when_members_collapsed = Some(rectangle(CALL_CONTROLS));
      (stream, None)
   };
   Placement {
      version: rules::PROTOCOL_VERSION,
      stream,
      participant,
   }
}

struct Asset {
   url:    &'static str,
   sha256: &'static str,
}

mod generated {
   use super::Asset;
   include!(concat!(env!("OUT_DIR"), "/adapters.rs"));
}

fn asset() -> Result<Asset, String> {
   match running_on() {
      Platform::Macos => generated::MACOS_ARM64,
      Platform::Windows => generated::WINDOWS_X64,
      _ => return Err("Call Fixes supports Apple silicon and Windows x64".to_owned()),
   }
   .ok_or_else(|| "This Call Fixes package has no adapter for this platform".to_owned())
}

thread_local! {
   static LIBRARY: Cell<Option<u32>> = const { Cell::new(None) };
}

#[derive(serde::Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
enum Status {
   Ready,
   RestartRequired,
   Unavailable { error: String },
}

fn sync(library: u32, options: Options) -> Result<(), String> {
   let request = serde_json::to_vec(&placement(options)).map_err(|e| e.to_string())?;
   let reply = native::call(library, "call_fixes_place", &request)?
      .ok_or("Call Fixes adapter returned no placement status")?;
   match serde_json::from_slice(&reply).map_err(|e| e.to_string())? {
      Status::Ready => Ok(()),
      Status::RestartRequired => {
         write(
            Level::Info,
            "Restart Discord to finish enabling Call Fixes.",
         );
         Ok(())
      },
      Status::Unavailable { error } => Err(error),
   }
}

struct CallFixes;

#[sunbird_sdk::plugin(
   platform: "desktop",
   settings: Options,
   grants: [native],
   description: "Zoom into shared screens and cameras, adjust focused call height, and move member thumbnails down when call controls hide.",
   version: "1.1.1",
   author: "RyanTheTechMan",
)]
impl Plugin for CallFixes {
   async fn init() -> Result<(), String> {
      let asset = asset()?;
      match native::load(asset.url.to_owned(), asset.sha256.to_owned()).await {
         Ok(library) => {
            sync(library, Options::load())?;
            LIBRARY.set(Some(library));
            Ok(())
         },
         // Sunbird prompts and reloads this plugin after consent. Returning
         // success here lets the installer save it before that reload.
         Err(error)
            if error == "waiting for the user to allow native code"
               || error == "the user hasn't allowed this library yet" =>
         {
            Ok(())
         },
         Err(error) => {
            Err(format!(
               "Call Fixes could not load its native adapter: {error}"
            ))
         },
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      if let Some(library) = LIBRARY.get()
         && let Err(error) = sync(library, options)
      {
         write(Level::Warn, &error);
      }
   }
}
