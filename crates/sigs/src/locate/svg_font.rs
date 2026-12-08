//! usvg's default fallback for characters an SVG text's font lacks, with the
//! `fontdb` calls and fields it reads, found from its log line.

use crate::{
   Found,
   index::{
      Index,
      Op,
   },
};

/// What usvg logs when it falls back, in the closure that picks the face.
const FALLBACK_LOG: &[u8] = b"Fallback from ";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SvgFallback {
   /// The closure's `Fn::call`, Rust ABI: `(closure, char, &[ID] ptr, len,
   /// &mut Arc<Database>) -> Option<ID>`, an ID being its version then its
   /// index.
   pub select:       usize,
   /// `Database::face`, `(&Database, version, index) -> Option<&FaceInfo>`.
   pub face:         usize,
   /// `SlotMap::iter`, `(out, &SlotMap) -> out`: the faces in the order the
   /// fallback tries them.
   pub iter:         usize,
   /// `slotmap::Iter::next`, `(out, &mut Iter) -> out`: an ID, a zero version
   /// at the end, then the face.
   pub next:         usize,
   /// `Database::has_char`, `(&Database, version, index, char) -> bool`.
   pub has_char:     usize,
   /// Where an `Arc<Database>` keeps the database.
   pub arc_data:     usize,
   /// A `FaceInfo`'s `weight`, a `u16`.
   pub weight:       usize,
   /// A `FaceInfo`'s `style`, a one-byte enum.
   pub style:        usize,
   /// A `FaceInfo`'s `families`, a `Vec<(String, Language)>`: its pointer
   /// and its length.
   pub families:     usize,
   pub families_len: usize,
}

/// The closure is the one function loading [`FALLBACK_LOG`].
///
/// Its calls open
/// with `face(base)`, `faces()`, the iterator's `next`, `contains` and
/// `has_char`, its first field step adds the `Arc`'s counts to the
/// database pointer, and the first two 8-byte loads after `has_char` read the
/// face's families for the log. The style check reads the base face's style,
/// then its weight, the function's only 2-byte load.
pub fn svg_fallback(ix: &Index<'_>) -> Found<SvgFallback> {
   let func = ix.literal(FALLBACK_LOG).one("usvg fallback")?;
   let steps = func.steps();
   let calls = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(callee) => Some((at, callee)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let [(_, face), (_, iter), (_, next), _, (after, has_char), ..] = calls[..] else {
      return Err("usvg fallback: fewer than five calls".to_owned());
   };
   let arc_data = steps
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Offset { reg, base, offset } if reg == base => usize::try_from(offset).ok(),
            _ => None,
         }
      })
      .ok_or("usvg fallback: database offset not found")?;
   let loads = |size: u8| {
      steps[..after].iter().filter_map(move |step| {
         match step.op {
            Op::Load {
               base,
               offset,
               size: read,
               ..
            } if read == size => Some((base, usize::try_from(offset).ok()?)),
            _ => None,
         }
      })
   };
   let mut weights = loads(2);
   let (Some((face_reg, weight)), None) = (weights.next(), weights.next()) else {
      return Err("usvg fallback: not one weight load".to_owned());
   };
   let style = loads(1)
      .find_map(|(base, offset)| (base == face_reg).then_some(offset))
      .ok_or("usvg fallback: style load not found")?;
   let mut reads = steps[after..].iter().filter_map(|step| {
      match step.op {
         Op::Load {
            base,
            offset,
            size: 8,
            ..
         } => Some((base, usize::try_from(offset).ok()?)),
         _ => None,
      }
   });
   let (Some((base, families)), Some((len_base, families_len))) = (reads.next(), reads.next())
   else {
      return Err("usvg fallback: family reads not found".to_owned());
   };
   if base != len_base {
      return Err("usvg fallback: family reads from different faces".to_owned());
   }
   Ok(SvgFallback {
      select: func.start,
      face,
      iter,
      next,
      has_char,
      arc_data,
      weight,
      style,
      families,
      families_len,
   })
}
