//! Server tags give way to the names beside them.
//!
//! A name and its server tag share a row, where the name is the one that
//! shrinks: a narrow row, such as a voice channel's member under a long tag,
//! shows the tag whole and the name as "…" or nothing. Each tag Discord
//! builds is wrapped in a box that shrinks first and clips what no longer
//! fits, so the name keeps its room until the tag is gone.

use std::{
   ffi::c_void,
   panic::AssertUnwindSafe,
   sync::{
      OnceLock,
      atomic::{
         AtomicUsize,
         Ordering,
      },
   },
};

use phoenix_sigs::{
   index::Index,
   layout,
   locate::{
      gpui::{
         Gpui as GpuiFound,
         gpui,
      },
      gpui_layout::{
         GpuiLayout,
         gpui_layouts,
      },
   },
};

use crate::host;

/// The type name `ClanTag`'s element carries, for GPUI's debugging.
const TYPE_NAME: &[u8] = b"mana_html::hosted::clan_tag::ClanTag";

/// How much faster than the rest of its row the tag's box gives up room:
/// enough that it shrinks to nothing before the name shrinks at all.
const SHRINK: f32 = 1000.0;

/// `Overflow::Hidden`.
const OVERFLOW_HIDDEN: u8 = 2;

#[repr(C, align(16))]
struct RawDiv([u8; layout::DIV_CAP]);

#[repr(C, align(8))]
struct AnyElement([u8; layout::ANY_ELEMENT]);

type DivNewFn = unsafe extern "C" fn(*mut RawDiv, *const c_void) -> *mut RawDiv;
type DivMutFn = unsafe extern "C" fn(*mut RawDiv, *mut RawDiv) -> *mut RawDiv;
type DivStyleMutFn = unsafe extern "C" fn(*mut RawDiv) -> *mut u8;
type DivIntoAnyFn = unsafe extern "C" fn(*mut AnyElement, *mut RawDiv) -> *mut AnyElement;
type DivPushAnyFn = unsafe extern "C" fn(*mut c_void, *mut AnyElement);
/// `ClanTag::into_any_element(self) -> AnyElement`, its result returned
/// through the first argument.
type IntoAnyFn = unsafe extern "C" fn(*mut AnyElement, *mut u8) -> *mut AnyElement;

struct Gpui {
   caller_loc:    *const c_void,
   div_new:       DivNewFn,
   div_flex:      DivMutFn,
   div_style_mut: DivStyleMutFn,
   div_into_any:  DivIntoAnyFn,
   div_push_any:  DivPushAnyFn,
   layout:        GpuiLayout,
}

// SAFETY: functions in Discord.exe and a `Location` static in its `.rdata`.
unsafe impl Send for Gpui {}
// SAFETY: as above.
unsafe impl Sync for Gpui {}

static GPUI: OnceLock<Gpui> = OnceLock::new();
/// The entry running the original, set by each load's hook.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

/// What the tags' rows are built with, and where Discord builds a tag.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Found {
   gpui:   GpuiFound,
   layout: GpuiLayout,
   /// `ClanTag::into_any_element`.
   target: usize,
}

pub fn locate(ix: &Index<'_>) -> Result<Found, String> {
   let gpui = gpui(ix)?;
   let layout = gpui_layouts(ix, &gpui)?;
   let target = locate_target(ix)?;
   Ok(Found {
      gpui,
      layout,
      target,
   })
}

fn builders(found: &Found) -> Result<Gpui, String> {
   let (found, layout) = (&found.gpui, found.layout);
   let push = found
      .div_push_any
      .ok_or("this build's Div has no way to take a child element")?;
   // SAFETY: the locator matched each address to the GPUI builder of this
   // signature.
   unsafe {
      Ok(Gpui {
         caller_loc: found.caller_loc as *const c_void,
         div_new: std::mem::transmute::<usize, DivNewFn>(found.div_new),
         div_flex: std::mem::transmute::<usize, DivMutFn>(found.div_flex),
         div_style_mut: std::mem::transmute::<usize, DivStyleMutFn>(found.div_style_mut),
         div_into_any: std::mem::transmute::<usize, DivIntoAnyFn>(found.div_into_any),
         div_push_any: std::mem::transmute::<usize, DivPushAnyFn>(push),
         layout,
      })
   }
}

/// `ClanTag::into_any_element`: of the small functions storing the tag's
/// type name, the one called from the most places, each a place Discord
/// shows a tag.
fn locate_target(ix: &Index<'_>) -> Result<usize, String> {
   const MOST_BYTES: usize = 0x200;
   const FEWEST_CALLERS: usize = 3;
   let mut best: Option<(usize, usize)> = None;
   for hit in ix.text(TYPE_NAME) {
      for func in ix.loaders(hit..hit + 1).iter() {
         if func.size() > MOST_BYTES {
            continue;
         }
         let callers = ix.call_sites(func.start).len();
         if best.is_none_or(|(_, most)| callers > most) {
            best = Some((func.start, callers));
         }
      }
   }
   match best {
      Some((start, callers)) if callers >= FEWEST_CALLERS => Ok(start),
      _ => Err("no server tag element found".to_owned()),
   }
}

pub fn install(found: &Found) {
   let target = found.target;
   if GPUI.get().is_none() {
      match builders(found) {
         Ok(gpui) => {
            let _ = GPUI.set(gpui);
         },
         Err(err) => {
            host::warn(&format!("server tags: {err}"));
            return;
         },
      }
   }
   match host::hook(target, into_any as *const () as usize) {
      Ok(original) => {
         ORIGINAL.store(original, Ordering::Release);
         host::info(&format!("server tags: hooked {target:#x}"));
      },
      Err(status) => host::warn(&format!("server tags: hooking {target:#x} failed ({status})")),
   }
}

unsafe extern "C" fn into_any(out: *mut AnyElement, tag: *mut u8) -> *mut AnyElement {
   // SAFETY: the hook stored the original's entry before pointing the
   // function here.
   let original =
      unsafe { std::mem::transmute::<usize, IntoAnyFn>(ORIGINAL.load(Ordering::Acquire)) };
   // SAFETY: the caller's arguments.
   let out = unsafe { original(out, tag) };
   if host::live()
      && !out.is_null()
      && let Some(gpui) = GPUI.get()
   {
      // A panic must not unwind into Discord.
      // SAFETY: `out` holds the element just built.
      let _ = std::panic::catch_unwind(AssertUnwindSafe(|| unsafe { wrap(gpui, out) }));
   }
   out
}

/// Moves the element at `out` into a row that shrinks before the rest of its
/// parent and clips it, and puts the row in its place.
///
/// # Safety
///
/// `out` holds a live `AnyElement`, which this moves.
unsafe fn wrap(gpui: &Gpui, out: *mut AnyElement) {
   let mut div = RawDiv([0; layout::DIV_CAP]);
   let mut row = RawDiv([0; layout::DIV_CAP]);
   // SAFETY: the located builders, each moving the `Div` it takes into a
   // buffer that fits one; the style box is the `Div`'s own, and each write
   // lands in a field the layout decoded inside it.
   unsafe {
      (gpui.div_new)(&raw mut div, gpui.caller_loc);
      (gpui.div_flex)(&raw mut row, &raw mut div);
      let style = (gpui.div_style_mut)(&raw mut row);
      if !style.is_null() {
         let at = &gpui.layout.style;
         let put = |field: usize, bytes: &[u8]| {
            if field + bytes.len() <= at.bytes {
               std::ptr::copy_nonoverlapping(bytes.as_ptr(), style.add(field), bytes.len());
            }
         };
         let mut shrink = [0; 8];
         shrink[..4].copy_from_slice(&1u32.to_le_bytes());
         shrink[4..].copy_from_slice(&SHRINK.to_le_bytes());
         put(at.flex_shrink, &shrink);
         put(at.min_size[0], &0u64.to_le_bytes());
         put(at.overflow_x, &[OVERFLOW_HIDDEN]);
      }
      let children = row.0.as_mut_ptr().add(gpui.layout.div.children).cast::<c_void>();
      (gpui.div_push_any)(children, out);
      (gpui.div_into_any)(out, &raw mut row);
   }
}
