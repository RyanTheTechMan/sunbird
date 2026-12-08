fn main() {
   let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
   let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
   for (name, active) in [
      ("x86_desktop", os == "windows" && arch == "x86_64"),
      (
         "desktop_locators",
         matches!(
            (os.as_str(), arch.as_str()),
            ("macos", "aarch64") | ("windows", "x86_64")
         ),
      ),
   ] {
      println!("cargo::rustc-check-cfg=cfg({name})");
      if active {
         println!("cargo::rustc-cfg={name}");
      }
   }
}
