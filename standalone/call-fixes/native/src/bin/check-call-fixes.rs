fn main() -> Result<(), Box<dyn std::error::Error>> {
   let path = std::env::args_os()
      .nth(1)
      .ok_or("usage: check-call-fixes <Discord executable>")?;
   call_fixes_native::check_binary(std::path::Path::new(&path))?;
   println!("Call Fixes adapter checks passed");
   Ok(())
}
