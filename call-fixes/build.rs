use std::{
   env,
   fs,
   path::PathBuf,
};

fn main() {
   let mut output = String::new();
   for platform in ["MACOS_ARM64", "WINDOWS_X64"] {
      let url = format!("CALL_FIXES_{platform}_URL");
      let hash = format!("CALL_FIXES_{platform}_SHA256");
      println!("cargo:rerun-if-env-changed={url}");
      println!("cargo:rerun-if-env-changed={hash}");
      let asset = match (env::var(url), env::var(hash)) {
         (Ok(url), Ok(sha256)) => {
            assert!(
               url.starts_with("https://"),
               "{platform} adapter URL must be HTTPS"
            );
            assert!(
               sha256.len() == 64 && sha256.bytes().all(|byte| byte.is_ascii_hexdigit()),
               "{platform} adapter SHA-256 must be 64 hexadecimal digits"
            );
            format!("Some(Asset {{ url: {url:?}, sha256: {sha256:?} }})")
         },
         (Err(env::VarError::NotPresent), Err(env::VarError::NotPresent)) => "None".to_owned(),
         _ => panic!("set both URL and SHA-256 for the {platform} adapter"),
      };
      output.push_str(&format!(
         "pub(super) const {platform}: Option<Asset> = {asset};\n"
      ));
   }
   let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("adapters.rs");
   fs::write(path, output).unwrap();
}
