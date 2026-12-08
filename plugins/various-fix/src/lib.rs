use sunbird::plugin::{
   log::{
      Level,
      write,
   },
   native::load,
};

/// The native library, built from `native/` for Windows x64.
const LIBRARY: &str =
   "https://github.com/patyhank/sunbird/releases/download/various-fix-v0.1.1/various_fix_native.dll";
const LIBRARY_SHA256: &str = "c8f08ec050c56ce8117ce92015a4e66eaf12614dc43bef3b1e690f78f91dac32";

struct VariousFix;

#[sunbird_sdk::plugin(
   platform: "desktop",
   grants: [native],
   description: "Server tags give way to names in narrow rows, and server initials draw with your system's font",
   version: "0.1.1",
   author: "patyhank",
)]
impl Plugin for VariousFix {
   async fn init() -> Result<(), String> {
      if let Err(err) = load(LIBRARY.to_owned(), LIBRARY_SHA256.to_owned()).await {
         write(Level::Warn, &format!("native library: {err}"));
      }
      Ok(())
   }
}
