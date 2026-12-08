//! various-fix's native library: server tags give way to the names beside
//! them, and server initials in a script Discord's SVG font lacks draw with
//! the font the system's UI text uses.
//!
//! What it patches is located once per Discord build over Sunbird's index,
//! which takes seconds, and saved. Later starts hook from what was saved in
//! [`sunbird_native_early`], before Discord draws anything, so the server
//! list's initials are drawn patched too.

mod clan_tag;
mod dwrite;
mod host;
mod svg_font;

use std::sync::{
   Mutex,
   OnceLock,
   PoisonError,
   atomic::{
      AtomicBool,
      Ordering,
   },
};

use phoenix_hook::image::Image;
use phoenix_sigs::index::{
   Index,
   Isa,
   Parts,
};

pub use host::Api;

/// The name what was located is saved under.
const LOCATED: &str = "located";

/// What this library patches in one Discord build.
#[derive(serde::Serialize, serde::Deserialize)]
struct Located {
   clan_tag: Option<clan_tag::Found>,
   svg_font: Option<phoenix_sigs::locate::svg_font::SvgFallback>,
}

/// Discord's executable, the first module Windows lists.
fn image() -> Option<&'static Image<'static>> {
   static IMAGE: OnceLock<Option<&'static Image<'static>>> = OnceLock::new();
   *IMAGE.get_or_init(|| {
      // SAFETY: Discord.exe stays mapped for the life of the process.
      let mut images = unsafe { Image::loaded() };
      (!images.is_empty()).then(|| &*Box::leak(Box::new(images.swap_remove(0))))
   })
}

/// Sunbird's index of Discord's code, read through this copy of
/// `phoenix-sigs`.
fn index() -> Option<Index<'static>> {
   let image = image()?;
   let parts = host::index()?;
   // SAFETY: Sunbird lends parts of its index of this image, kept for the
   // life of the process.
   match unsafe { Index::from_parts(image, Isa::HOST, &*parts.cast::<Parts>()) } {
      Ok(index) => Some(index),
      Err(err) => {
         host::warn(&format!("index: {err}"));
         None
      },
   }
}

fn locate() -> Option<Located> {
   fn found<T>(what: &str, result: Result<T, String>) -> Option<T> {
      result
         .map_err(|err| host::warn(&format!("{what}: {err}")))
         .ok()
   }
   let index = index()?;
   Some(Located {
      clan_tag: found("server tags", clan_tag::locate(&index)),
      svg_font: found("server initials", phoenix_sigs::locate::svg_font::svg_fallback(&index)),
   })
}

/// Whether this load's hooks are on.
static HOOKED: AtomicBool = AtomicBool::new(false);
/// Serializes hooking, as init can start before an early start's ends.
static HOOKING: Mutex<()> = Mutex::new(());

fn hook(located: &Located) {
   let _held = HOOKING.lock().unwrap_or_else(PoisonError::into_inner);
   if HOOKED.swap(true, Ordering::AcqRel) {
      return;
   }
   if let Some(found) = &located.clan_tag {
      clan_tag::install(found);
   }
   if let Some(found) = located.svg_font {
      svg_font::install(found);
   }
   host::redraw();
}

/// Hooks from what an earlier start saved. False when nothing was.
fn hook_saved() -> bool {
   let Some(saved) = host::cached(LOCATED) else {
      return false;
   };
   match serde_json::from_slice::<Located>(&saved) {
      Ok(located) => {
         hook(&located);
         true
      },
      Err(err) => {
         host::warn(&format!("what was saved doesn't read: {err}"));
         false
      },
   }
}

fn locate_and_hook() {
   let Some(located) = locate() else {
      host::warn("Discord's code can't be read, nothing changed");
      return;
   };
   if let Ok(json) = serde_json::to_vec(&located) {
      host::cache(LOCATED, &json);
   }
   hook(&located);
}

/// # Safety
///
/// `api` is Sunbird's, live for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sunbird_native_early(api: *const Api) -> i32 {
   // SAFETY: the caller's.
   if !unsafe { host::set(api) } {
      return 1;
   }
   hook_saved();
   0
}

/// # Safety
///
/// `api` is Sunbird's, live for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sunbird_native_init(api: *const Api) -> i32 {
   // SAFETY: the caller's.
   if !unsafe { host::set(api) } {
      return 1;
   }
   if HOOKED.load(Ordering::Acquire) || hook_saved() {
      return 0;
   }
   match std::thread::Builder::new()
      .name("various-fix".to_owned())
      .spawn(locate_and_hook)
   {
      Ok(_) => 0,
      Err(_) => 2,
   }
}

/// Sunbird takes the hooks off after this returns.
#[unsafe(no_mangle)]
pub extern "C" fn sunbird_native_unload() {
   let _held = HOOKING.lock().unwrap_or_else(PoisonError::into_inner);
   HOOKED.store(false, Ordering::Release);
   host::clear();
}
