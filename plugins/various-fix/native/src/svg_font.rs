//! Server initials in a script Discord's SVG font lacks, drawn with the
//! family the system's UI text draws them with.
//!
//! usvg falls back to the first installed face holding the character, in
//! file name order, which draws Chinese initials in DFKai-SB on Windows. Its
//! fallback is hooked to try the family DirectWrite's system fallback maps the
//! character to, and to leave the pick to usvg when that family isn't in its
//! font database.

use std::sync::{
   OnceLock,
   atomic::{
      AtomicUsize,
      Ordering,
   },
};

use phoenix_sigs::locate::svg_font::SvgFallback;

use crate::host;

/// A `fontdb::ID`: its slot's version, never zero, then the slot's index.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Id {
   version: u32,
   index:   u32,
}

/// What `slotmap::Iter::next` writes: a face's ID, a zero version after the
/// last face, and the face.
#[repr(C)]
struct Next {
   id:   Id,
   face: *const u8,
}

/// The fallback closure's call, an `Option<ID>` coming back as its two words.
type SelectFn = unsafe fn(*const u8, u32, *const Id, usize, *const *const u8) -> (u32, u32);
type FaceFn = unsafe extern "C" fn(*const u8, u32, u32) -> *const u8;
/// The iterator is four words.
type IterFn = unsafe extern "C" fn(*mut [usize; 4], *const u8) -> *mut [usize; 4];
type NextFn = unsafe extern "C" fn(*mut Next, *mut [usize; 4]) -> *mut Next;
type HasCharFn = unsafe extern "C" fn(*const u8, u32, u32, u32) -> bool;

/// A face's family list holds `(String, Language)` pairs.
const FAMILY_SIZE: usize = 0x20;
/// More families than any face names, or a list not read right.
const MOST_FAMILIES: usize = 64;

static FOUND: OnceLock<SvgFallback> = OnceLock::new();
/// The entry running the original, set by each load's hook.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

pub fn install(found: SvgFallback) {
   let found = FOUND.get_or_init(|| found);
   match host::hook(found.select, select as *const () as usize) {
      Ok(original) => {
         ORIGINAL.store(original, Ordering::Release);
         host::info(&format!("server initials: hooked {:#x}", found.select));
      },
      Err(status) => {
         host::warn(&format!(
            "server initials: hooking {:#x} failed ({status})",
            found.select
         ));
      },
   }
}

/// `T` at `offset` into `base`.
///
/// # Safety
///
/// `base + offset` holds a `T`.
const unsafe fn at<T: Copy>(base: *const u8, offset: usize) -> T {
   // SAFETY: forwarded from the caller.
   unsafe { base.add(offset).cast::<T>().read_unaligned() }
}

/// The fallback closure, `(closure, char, exclude ptr, len, &Arc<Database>)`.
unsafe fn select(
   closure: *const u8,
   c: u32,
   exclude: *const Id,
   len: usize,
   db: *const *const u8,
) -> (u32, u32) {
   // A panic must not unwind into usvg.
   // SAFETY: usvg's arguments, which `pick` checks before reading.
   if host::live()
      && let Ok(Some(id)) = std::panic::catch_unwind(|| unsafe { pick(c, exclude, len, db) })
   {
      return (id.version, id.index);
   }
   // SAFETY: the hook stored the original's entry before pointing the
   // closure here.
   let original =
      unsafe { std::mem::transmute::<usize, SelectFn>(ORIGINAL.load(Ordering::Acquire)) };
   // SAFETY: the trampoline runs the original with usvg's arguments.
   unsafe { original(closure, c, exclude, len, db) }
}

/// The face usvg should draw `c` with, from the family the system's UI
/// text draws it with, skipping the faces in `exclude`, the first being the
/// font the text names.
///
/// # Safety
///
/// The arguments are the fallback closure's.
unsafe fn pick(c: u32, exclude: *const Id, len: usize, db: *const *const u8) -> Option<Id> {
   let found = FOUND.get()?;
   let ch = char::from_u32(c)?;
   if exclude.is_null() || len == 0 || db.is_null() {
      return None;
   }
   // SAFETY: usvg's `&[ID]` and `&Arc<Database>`, its database past the
   // counts.
   let (exclude, db) = unsafe {
      (
         std::slice::from_raw_parts(exclude, len),
         (*db).add(found.arc_data),
      )
   };
   // SAFETY: `face` has the signature `FaceFn` and returns a live face or
   // null.
   let base = unsafe {
      std::mem::transmute::<usize, FaceFn>(found.face)(db, exclude[0].version, exclude[0].index)
   };
   if base.is_null() {
      return None;
   }
   // SAFETY: a face's weight and style fields.
   let (weight, style) = unsafe { (at::<u16>(base, found.weight), at::<u8>(base, found.style)) };
   let family = crate::dwrite::mapped(ch, weight)?;
   // SAFETY: `db` is usvg's database, borrowed for the call.
   unsafe { best(found, db, &family, exclude, c, weight, style) }
}

/// The face of `family` holding `c`, not in `exclude`, of `style` and
/// closest to `weight` when there is a choice.
///
/// # Safety
///
/// `db` is a live `fontdb::Database`, and `found` was located in its binary.
unsafe fn best(
   found: &SvgFallback,
   db: *const u8,
   family: &str,
   exclude: &[Id],
   c: u32,
   weight: u16,
   style: u8,
) -> Option<Id> {
   // SAFETY: the located functions have these signatures, and the iterator
   // borrows `db` only while this runs.
   unsafe {
      let iter = std::mem::transmute::<usize, IterFn>(found.iter);
      let next = std::mem::transmute::<usize, NextFn>(found.next);
      let has_char = std::mem::transmute::<usize, HasCharFn>(found.has_char);
      let mut faces = [0; 4];
      iter(&raw mut faces, db);
      let mut best: Option<(Id, (bool, u16))> = None;
      loop {
         let mut face = Next {
            id:   Id {
               version: 0,
               index:   0,
            },
            face: std::ptr::null(),
         };
         next(&raw mut face, &raw mut faces);
         if face.id.version == 0 || face.face.is_null() {
            break;
         }
         let rank = (
            at::<u8>(face.face, found.style) != style,
            at::<u16>(face.face, found.weight).abs_diff(weight),
         );
         if best.is_some_and(|(_, best)| best <= rank)
            || exclude.contains(&face.id)
            || !names(found, face.face, family)
            || !has_char(db, face.id.version, face.id.index, c)
         {
            continue;
         }
         best = Some((face.id, rank));
      }
      best.map(|(id, _)| id)
   }
}

/// Whether `face` names `family` in any language.
///
/// # Safety
///
/// `face` is a live `FaceInfo`.
unsafe fn names(found: &SvgFallback, face: *const u8, family: &str) -> bool {
   // SAFETY: the face's family list, each entry a `String` (capacity,
   // pointer, length) then a language; a list or name that does not read as
   // one is skipped.
   unsafe {
      let list = at::<*const u8>(face, found.families);
      let len = at::<usize>(face, found.families_len);
      if list.is_null() || len > MOST_FAMILIES {
         return false;
      }
      (0..len).any(|i| {
         let entry = list.add(i * FAMILY_SIZE);
         let (cap, ptr, len) = (
            at::<usize>(entry, 0),
            at::<*const u8>(entry, 8),
            at::<usize>(entry, 16),
         );
         !ptr.is_null()
            && len <= cap
            && len == family.len()
            && std::slice::from_raw_parts(ptr, len).eq_ignore_ascii_case(family.as_bytes())
      })
   }
}
