//! Sunbird's side of the library: the `Api` it passes, and the calls this
//! library makes through it.

use std::{
   ffi::c_void,
   sync::{
      PoisonError,
      RwLock,
   },
};

type Reply = unsafe extern "C" fn(slot: *mut c_void, bytes: *const u8, len: usize);

/// Sunbird's `native::Api`, ABI version 1.
#[repr(C)]
pub struct Api {
   pub version:       u32,
   pub context:       usize,
   pub log:           unsafe extern "C" fn(context: usize, level: u32, text: *const u8, len: usize),
   pub hook: unsafe extern "C" fn(
      context: usize,
      target: *mut c_void,
      detour: *mut c_void,
      original: *mut *mut c_void,
   ) -> i32,
   pub unhook:        unsafe extern "C" fn(context: usize, target: *mut c_void) -> i32,
   pub query: unsafe extern "C" fn(
      context: usize,
      what: *const u8,
      len: usize,
      reply: Reply,
      slot: *mut c_void,
   ) -> i32,
   pub observe_draw:  usize,
   pub redraw:        unsafe extern "C" fn(context: usize),
   pub index:         unsafe extern "C" fn(context: usize) -> *const c_void,
   pub cached: unsafe extern "C" fn(
      context: usize,
      name: *const u8,
      len: usize,
      reply: Reply,
      slot: *mut c_void,
   ) -> i32,
   pub cache: unsafe extern "C" fn(
      context: usize,
      name: *const u8,
      len: usize,
      value: *const u8,
      value_len: usize,
   ) -> i32,
   pub keep_frames:   usize,
   pub present_again: usize,
   pub backdrop:      usize,
}

const ABI_VERSION: u32 = 1;

#[derive(Clone, Copy)]
struct Host {
   context: usize,
   log:     unsafe extern "C" fn(usize, u32, *const u8, usize),
   hook:    unsafe extern "C" fn(usize, *mut c_void, *mut c_void, *mut *mut c_void) -> i32,
   redraw:  unsafe extern "C" fn(usize),
   index:   unsafe extern "C" fn(usize) -> *const c_void,
   cached:  unsafe extern "C" fn(usize, *const u8, usize, Reply, *mut c_void) -> i32,
   cache:   unsafe extern "C" fn(usize, *const u8, usize, *const u8, usize) -> i32,
}

/// The live load's host, none once it unloads.
static HOST: RwLock<Option<Host>> = RwLock::new(None);

fn host() -> Option<Host> {
   *HOST.read().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps `api`'s calls for this load. False for an API this library can't
/// read.
///
/// # Safety
///
/// `api` is null or Sunbird's, live for the call.
pub unsafe fn set(api: *const Api) -> bool {
   // SAFETY: the caller's.
   let Some(api) = (unsafe { api.as_ref() }) else {
      return false;
   };
   if api.version != ABI_VERSION {
      return false;
   }
   *HOST.write().unwrap_or_else(PoisonError::into_inner) = Some(Host {
      context: api.context,
      log:     api.log,
      hook:    api.hook,
      redraw:  api.redraw,
      index:   api.index,
      cached:  api.cached,
      cache:   api.cache,
   });
   true
}

pub fn clear() {
   *HOST.write().unwrap_or_else(PoisonError::into_inner) = None;
}

/// Whether the library is loaded, so its detours change what they return.
pub fn live() -> bool {
   host().is_some()
}

fn log(level: u32, text: &str) {
   if let Some(host) = host() {
      // SAFETY: Sunbird reads `len` bytes of UTF-8 during the call.
      unsafe { (host.log)(host.context, level, text.as_ptr(), text.len()) };
   }
}

pub fn warn(text: &str) {
   log(1, text);
}

pub fn info(text: &str) {
   log(2, text);
}

/// Sunbird's index parts, built on first ask.
pub fn index() -> Option<*const c_void> {
   let host = host()?;
   // SAFETY: Sunbird's own call; null when Discord's code can't be indexed.
   let parts = unsafe { (host.index)(host.context) };
   (!parts.is_null()).then_some(parts)
}

/// Points `target` at `detour`, returning the entry that runs the original.
pub fn hook(target: usize, detour: usize) -> Result<usize, i32> {
   let host = host().ok_or(-1)?;
   let mut original = std::ptr::null_mut();
   // SAFETY: `target` is a located function whose ABI `detour` shares, and
   // Sunbird writes `original` before the jump.
   let status = unsafe {
      (host.hook)(
         host.context,
         target as *mut c_void,
         detour as *mut c_void,
         &raw mut original,
      )
   };
   if status != 0 || original.is_null() {
      return Err(status);
   }
   Ok(original as usize)
}

/// Asks the windows for a frame, so what a hook changes shows.
pub fn redraw() {
   if let Some(host) = host() {
      // SAFETY: Sunbird's own call.
      unsafe { (host.redraw)(host.context) };
   }
}

unsafe extern "C" fn take(slot: *mut c_void, bytes: *const u8, len: usize) {
   // SAFETY: `slot` is the `Vec` `cached` passed, and Sunbird passes `len`
   // readable bytes.
   unsafe {
      (*slot.cast::<Vec<u8>>()).extend_from_slice(std::slice::from_raw_parts(bytes, len));
   }
}

/// The JSON saved under `name` for this Discord build and library.
pub fn cached(name: &str) -> Option<Vec<u8>> {
   let host = host()?;
   let mut saved = Vec::new();
   // SAFETY: Sunbird reads `name` and replies once into `saved` during the
   // call.
   let status = unsafe {
      (host.cached)(
         host.context,
         name.as_ptr(),
         name.len(),
         take,
         (&raw mut saved).cast(),
      )
   };
   (status == 0).then_some(saved)
}

/// Saves `json` under `name` for later starts.
pub fn cache(name: &str, json: &[u8]) {
   if let Some(host) = host() {
      // SAFETY: Sunbird reads both during the call.
      let status = unsafe {
         (host.cache)(host.context, name.as_ptr(), name.len(), json.as_ptr(), json.len())
      };
      if status != 0 {
         warn(&format!("saving {name} failed ({status})"));
      }
   }
}
