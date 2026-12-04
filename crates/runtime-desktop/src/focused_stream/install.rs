//! Installation runs before Phoenix starts rendering, so rollback can restore
//! bytes or detach a hook without racing a live caller.

use phoenix_hook::image::Image;
#[cfg(x86_desktop)]
use phoenix_hook::{Hook as _, Inline};

pub(super) struct CodeEdit {
   site: usize,
   original: Vec<u8>,
   replacement: Vec<u8>,
}

impl CodeEdit {
   pub(super) fn new(
      image: &Image<'static>,
      site: usize,
      replacement: Vec<u8>,
   ) -> Result<Self, String> {
      let original = image
         .read(site, replacement.len())
         .ok_or_else(|| format!("code patch at {site:#x} is unmapped"))?
         .to_vec();
      Ok(Self {
         site,
         original,
         replacement,
      })
   }

   fn apply(&self, image: &Image<'static>) -> Result<(), String> {
      if image.read(self.site, self.original.len()) != Some(self.original.as_slice()) {
         return Err(format!(
            "code at {:#x} changed during focused call installation",
            self.site
         ));
      }
      // SAFETY: the adapter is installed before any renderer can enter.
      unsafe { image.write_code(self.site, &self.replacement) }.map_err(|err| err.to_string())
   }
}

enum Installed {
   Code(CodeEdit),
   #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
   Islands(CodeEdit),
   #[cfg(x86_desktop)]
   Inline(Inline),
}

pub(super) struct Transaction<'a> {
   image: &'a Image<'static>,
   installed: Vec<Installed>,
}

impl<'a> Transaction<'a> {
   pub(super) const fn new(image: &'a Image<'static>) -> Self {
      Self {
         image,
         installed: Vec::new(),
      }
   }

   pub(super) fn write(&mut self, patch: CodeEdit) -> Result<(), String> {
      patch.apply(self.image)?;
      self.installed.push(Installed::Code(patch));
      Ok(())
   }

   #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
   pub(super) fn write_islands(&mut self, patch: CodeEdit) -> Result<(), String> {
      patch.apply(self.image)?;
      self.installed.push(Installed::Islands(patch));
      Ok(())
   }

   #[cfg(x86_desktop)]
   pub(super) fn hook(&mut self, site: usize, shim: extern "C" fn()) -> Result<usize, String> {
      use std::ptr::NonNull;
      let target = NonNull::new(site as *mut _)
         .filter(|_| self.image.is_code(site))
         .ok_or_else(|| format!("hook site {site:#x} is unmapped"))?;
      let detour = NonNull::new(shim as *const () as *mut _).expect("a function has an address");
      // SAFETY: all sites are verified and the renderer has yet to start.
      let hook = unsafe { Inline::attach(target, detour) }.map_err(|err| err.to_string())?;
      let original = hook.original().addr().get();
      self.installed.push(Installed::Inline(hook));
      Ok(original)
   }

   pub(super) fn commit(mut self) {
      self.installed.clear();
   }
}

impl Drop for Transaction<'_> {
   fn drop(&mut self) {
      #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
      let mut can_restore_islands = true;
      for hook in self.installed.drain(..).rev() {
         // SAFETY: all sites are verified and the renderer has yet to start.
         let restored = unsafe {
            match hook {
               Installed::Code(patch) => self.image.write_code(patch.site, &patch.original),
               #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
               Installed::Islands(patch) => {
                  if !can_restore_islands {
                     continue;
                  }
                  self.image.write_code(patch.site, &patch.original)
               },
               #[cfg(x86_desktop)]
               Installed::Inline(hook) => hook.detach(),
            }
         };
         if let Err(err) = restored {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
               can_restore_islands = false;
            }
            log::error!("focused stream: could not roll back hook: {err}");
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use std::borrow::Cow;

   use phoenix_hook::image::{Format, Segment};

   use super::*;

   #[test]
   fn a_failure_at_each_step_restores_every_prior_edit() {
      for fail_at in 0..7 {
         let storage = vec![0_u8; 64];
         let addr = storage.as_ptr().addr();
         let image = Image {
            path: String::new(),
            format: Format::MachO,
            build_id: None,
            segments: vec![Segment {
               addr,
               bytes: Cow::Owned(storage),
               executable: false,
               writable: true,
            }],
            eh_frame_hdr: None,
            arm_exidx: None,
            pdata: None,
            pointer_width: 8,
            function_starts: None,
            data_hits: Default::default(),
         };
         {
            let mut transaction = Transaction::new(&image);
            for step in 0..7 {
               let site = addr + step * 8;
               let mut patch = CodeEdit::new(&image, site, vec![1; 4]).unwrap();
               if step == fail_at {
                  patch.original[0] = 2;
                  assert!(transaction.write(patch).is_err());
                  break;
               }
               transaction.write(patch).unwrap();
               assert_eq!(image.read(site, 4), Some(&[1; 4][..]));
            }
         }
         assert_eq!(image.read(addr, 64), Some(&[0; 64][..]));
      }
   }
}
