fn main() -> Result<(), Box<dyn std::error::Error>> {
   let mut args = std::env::args_os().skip(1);
   let path = args
      .next()
      .ok_or("usage: check-call-fixes <Discord executable> [--camera]")?;
   let camera = match args.next() {
      Some(flag) if flag == "--camera" && args.next().is_none() => true,
      None => false,
      Some(_) => return Err("expected --camera after the executable".into()),
   };
   call_fixes_native::check_binary(std::path::Path::new(&path), camera)?;
   println!("Call Fixes adapter checks passed");
   Ok(())
}
