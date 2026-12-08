//! The family DirectWrite's system fallback draws a character with, in the
//! user's locale, through raw COM vtables.

use std::sync::OnceLock;

type Com = *mut *const usize;

#[repr(C)]
#[derive(PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);

#[link(name = "dwrite")]
unsafe extern "system" {
   fn DWriteCreateFactory(kind: u32, iid: *const Guid, factory: *mut Com) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
   fn GetUserDefaultLocaleName(name: *mut u16, len: i32) -> i32;
}

static IID_IDWRITE_FACTORY2: Guid = Guid(0x0439_FC60, 0xCA44, 0x4994, [
   0x8D, 0xEE, 0x3A, 0x9A, 0xF7, 0xB7, 0x32, 0xEC,
]);

type OutFn = unsafe extern "system" fn(Com, *mut Com) -> i32;

/// Method `index` of `this`'s vtable, as `F`.
///
/// # Safety
///
/// `this` is a live COM object whose method at `index` has the signature
/// `F`.
unsafe fn method<F: Copy>(this: Com, index: usize) -> F {
   // SAFETY: forwarded from the caller; a vtable slot is a function pointer.
   unsafe { std::mem::transmute_copy(&*(*this).add(index)) }
}

/// # Safety
///
/// `this` is a live COM object the caller owns a reference to.
unsafe fn release(this: Com) {
   // SAFETY: `IUnknown::Release` is slot 2 of every COM vtable.
   unsafe { method::<unsafe extern "system" fn(Com) -> u32>(this, 2)(this) };
}

/// The `*out` a successful `call` wrote.
fn out(what: &str, call: impl FnOnce(*mut Com) -> i32) -> Result<Com, String> {
   let mut object = std::ptr::null_mut();
   let hr = call(&raw mut object);
   if hr < 0 || object.is_null() {
      return Err(format!("{what} failed: {hr:#x}"));
   }
   Ok(object)
}

/// The `en-us` name of `names`, or its first.
///
/// # Safety
///
/// `names` is a live `IDWriteLocalizedStrings`.
unsafe fn english(names: Com) -> Option<String> {
   // SAFETY: slots 4, 7 and 8 are `FindLocaleName`, `GetStringLength` and
   // `GetString`, and every buffer holds what they write.
   unsafe {
      let find: unsafe extern "system" fn(Com, *const u16, *mut u32, *mut i32) -> i32 =
         method(names, 4);
      let len: unsafe extern "system" fn(Com, u32, *mut u32) -> i32 = method(names, 7);
      let get: unsafe extern "system" fn(Com, u32, *mut u16, u32) -> i32 = method(names, 8);
      let locale: Vec<u16> = "en-us".encode_utf16().chain([0]).collect();
      let (mut index, mut exists) = (0, 0);
      if find(names, locale.as_ptr(), &raw mut index, &raw mut exists) < 0 || exists == 0 {
         index = 0;
      }
      let mut n = 0;
      if len(names, index, &raw mut n) < 0 {
         return None;
      }
      let mut buf = vec![0u16; n as usize + 1];
      if get(names, index, buf.as_mut_ptr(), n + 1) < 0 {
         return None;
      }
      buf.truncate(n as usize);
      String::from_utf16(&buf).ok()
   }
}

static IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
static IID_IDWRITE_TEXT_ANALYSIS_SOURCE: Guid = Guid(0x688E_1A58, 0x5094, 0x47C8, [
   0xAD, 0xC8, 0xFB, 0xCE, 0xA6, 0x0A, 0xE9, 0x2B,
]);
const E_NOINTERFACE: i32 = 0x8000_4002_u32.cast_signed();
/// `LOCALE_NAME_MAX_LENGTH`.
const LOCALE_LEN: usize = 85;
/// `DWRITE_FONT_STRETCH_NORMAL`.
const STRETCH_NORMAL: u32 = 5;

/// An `IDWriteTextAnalysisSource` over one character in one locale, living
/// on the stack of the call it is passed to.
#[repr(C)]
struct Source {
   vtable: *const SourceVtable,
   text:   [u16; 2],
   len:    u32,
   locale: [u16; LOCALE_LEN],
}

#[repr(C)]
struct SourceVtable {
   query:        unsafe extern "system" fn(*mut Source, *const Guid, *mut *mut Source) -> i32,
   add_ref:      unsafe extern "system" fn(*mut Source) -> u32,
   release:      unsafe extern "system" fn(*mut Source) -> u32,
   text_at:      unsafe extern "system" fn(*mut Source, u32, *mut *const u16, *mut u32) -> i32,
   text_before:  unsafe extern "system" fn(*mut Source, u32, *mut *const u16, *mut u32) -> i32,
   direction:    unsafe extern "system" fn(*mut Source) -> u32,
   locale:       unsafe extern "system" fn(*mut Source, u32, *mut u32, *mut *const u16) -> i32,
   substitution: unsafe extern "system" fn(*mut Source, u32, *mut u32, *mut Com) -> i32,
}

static SOURCE: SourceVtable = SourceVtable {
   query:        source_query,
   add_ref:      source_count,
   release:      source_count,
   text_at:      source_text_at,
   text_before:  source_text_before,
   direction:    source_direction,
   locale:       source_locale,
   substitution: source_substitution,
};

unsafe extern "system" fn source_query(
   this: *mut Source,
   iid: *const Guid,
   out: *mut *mut Source,
) -> i32 {
   // SAFETY: DirectWrite passes a live IID and a slot for the interface.
   unsafe {
      if *iid == IID_IUNKNOWN || *iid == IID_IDWRITE_TEXT_ANALYSIS_SOURCE {
         *out = this;
         0
      } else {
         *out = std::ptr::null_mut();
         E_NOINTERFACE
      }
   }
}

/// The source outlives every call that takes it, so counts are not kept.
const unsafe extern "system" fn source_count(_: *mut Source) -> u32 {
   1
}

unsafe extern "system" fn source_text_at(
   this: *mut Source,
   at: u32,
   text: *mut *const u16,
   len: *mut u32,
) -> i32 {
   // SAFETY: `this` is a live source, and DirectWrite passes slots for the
   // text and its length.
   unsafe {
      let source = &*this;
      if at < source.len {
         *text = source.text.as_ptr().add(at as usize);
         *len = source.len - at;
      } else {
         *text = std::ptr::null();
         *len = 0;
      }
   }
   0
}

unsafe extern "system" fn source_text_before(
   this: *mut Source,
   at: u32,
   text: *mut *const u16,
   len: *mut u32,
) -> i32 {
   // SAFETY: as in `source_text_at`.
   unsafe {
      let source = &*this;
      if at > 0 && at <= source.len {
         *text = source.text.as_ptr();
         *len = at;
      } else {
         *text = std::ptr::null();
         *len = 0;
      }
   }
   0
}

/// `DWRITE_READING_DIRECTION_LEFT_TO_RIGHT`.
const unsafe extern "system" fn source_direction(_: *mut Source) -> u32 {
   0
}

unsafe extern "system" fn source_locale(
   this: *mut Source,
   at: u32,
   len: *mut u32,
   locale: *mut *const u16,
) -> i32 {
   // SAFETY: as in `source_text_at`.
   unsafe {
      let source = &*this;
      *len = source.len.saturating_sub(at);
      *locale = source.locale.as_ptr();
   }
   0
}

unsafe extern "system" fn source_substitution(
   this: *mut Source,
   at: u32,
   len: *mut u32,
   substitution: *mut Com,
) -> i32 {
   // SAFETY: as in `source_text_at`.
   unsafe {
      *len = (*this).len.saturating_sub(at);
      *substitution = std::ptr::null_mut();
   }
   0
}

/// The system's fallback, kept for the life of the process.
fn system_fallback() -> Option<Com> {
   static SYSTEM: OnceLock<usize> = OnceLock::new();
   let fallback = *SYSTEM.get_or_init(|| {
      // SAFETY: a shared factory (kind 0), released once its slot 26,
      // `GetSystemFontFallback`, wrote a fallback that is never released.
      unsafe {
         out("DWriteCreateFactory", |o| {
            DWriteCreateFactory(0, &raw const IID_IDWRITE_FACTORY2, o)
         })
         .and_then(|factory| {
            let get_system: OutFn = method(factory, 26);
            let system = out("GetSystemFontFallback", |o| get_system(factory, o));
            release(factory);
            system
         })
         .map_or(0, |system| system as usize)
      }
   });
   (fallback != 0).then_some(fallback as Com)
}

/// The family the system's fallback draws `c` with, in the user's locale
/// and at `weight`, when a font lacks it.
pub fn mapped(c: char, weight: u16) -> Option<String> {
   let fallback = system_fallback()?;
   let mut source = Source {
      vtable: &raw const SOURCE,
      text:   [0; 2],
      len:    0,
      locale: [0; LOCALE_LEN],
   };
   source.len = u32::try_from(c.encode_utf16(&mut source.text).len()).ok()?;
   let room = i32::try_from(source.locale.len()).ok()?;
   // SAFETY: the buffer holds `room` characters.
   if unsafe { GetUserDefaultLocaleName(source.locale.as_mut_ptr(), room) } == 0 {
      source.locale[..5].copy_from_slice(&[0x65, 0x6E, 0x2D, 0x75, 0x73]);
   }
   // SAFETY: slot 3 of `IDWriteFontFallback` is `MapCharacters`, which
   // only reads `source` during the call. A null collection and family mean
   // the system's and none. The font's slot 3 is `GetFontFamily` and the
   // family's 6 `GetFamilyNames`; each object got is released.
   unsafe {
      let map: unsafe extern "system" fn(
         Com,
         *mut Source,
         u32,
         u32,
         Com,
         *const u16,
         u32,
         u32,
         u32,
         *mut u32,
         *mut Com,
         *mut f32,
      ) -> i32 = method(fallback, 3);
      let (mut mapped, mut font, mut scale) = (0, std::ptr::null_mut(), 1.0);
      let hr = map(
         fallback,
         &raw mut source,
         0,
         source.len,
         std::ptr::null_mut(),
         std::ptr::null(),
         weight.into(),
         0,
         STRETCH_NORMAL,
         &raw mut mapped,
         &raw mut font,
         &raw mut scale,
      );
      if hr < 0 || font.is_null() {
         return None;
      }
      let family_of: OutFn = method(font, 3);
      let family = out("GetFontFamily", |o| family_of(font, o));
      release(font);
      let family = family.ok()?;
      let names_of: OutFn = method(family, 6);
      let names = out("GetFamilyNames", |o| names_of(family, o));
      release(family);
      let names = names.ok()?;
      let name = english(names);
      release(names);
      name
   }
}

