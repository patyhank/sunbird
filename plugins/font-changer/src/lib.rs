use std::cell::RefCell;

use sunbird::plugin::{
   appearance::{
      Face,
      Look,
      LookError,
      fonts,
      import_font,
      restart,
      set_face,
      set_fonts,
   },
   log::{
      Level,
      write,
   },
   settings::{
      self,
      Kind,
      Select,
      Spec,
      Value,
      define,
      get,
   },
   storage,
   ui::{
      Choice,
      choose,
      toast,
   },
};

/// The two font slots desktop has: setting and storage key, title, and the
/// family Discord draws them with.
const SLOTS: [(&str, &str, &str); 2] = [
   ("main", "Main font", "gg sans"),
   ("mono", "Code font", "gg sans mono"),
];

thread_local! {
   static FAMILIES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
   static SHOWN: RefCell<Option<Look>> = const { RefCell::new(None) };
}

fn failed(err: &LookError) {
   if let LookError::Failed(why) = err {
      write(Level::Warn, why);
      toast(why);
   }
}

fn row(label: &str) -> Choice {
   Choice {
      label:  label.to_owned(),
      icon:   None,
      danger: false,
   }
}

/// Storage holds JSON, so a family is kept as a JSON string.
fn quoted(text: &str) -> String {
   format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn unquoted(json: &str) -> Option<String> {
   let inner = json.strip_prefix('"')?.strip_suffix('"')?;
   Some(inner.replace("\\\"", "\"").replace("\\\\", "\\"))
}

fn show_fonts() {
   let picked = |slot| {
      storage::get(slot)
         .as_deref()
         .and_then(unquoted)
         .unwrap_or_default()
   };
   let look = set_fonts(&picked("main"), &picked("mono"));
   SHOWN.set(None);
   match look {
      Ok(look) => SHOWN.set(Some(look)),
      Err(err) => failed(&err),
   }
}

/// The family `name` searches for among the installed ones and Discord's own:
/// its exact match, the only one containing it, or the one picked from those.
async fn pick(discord: &str, name: &str) -> Option<String> {
   let wanted = name.to_lowercase();
   let matches: Vec<String> = FAMILIES.with_borrow(|families| {
      let all = || std::iter::once(discord).chain(families.iter().map(String::as_str));
      all()
         .find(|family| family.to_lowercase() == wanted)
         .map_or_else(
            || {
               all()
                  .filter(|family| family.to_lowercase().contains(&wanted))
                  .map(str::to_owned)
                  .collect()
            },
            |exact| vec![exact.to_owned()],
         )
   });
   match matches.as_slice() {
      [] => {
         let _ = choose(
            Some("No fonts found".to_owned()),
            Some(name.to_owned()),
            vec![row("OK")],
         )
         .await;
         None
      },
      [only] => Some(only.clone()),
      many => {
         let shown = &many[..many.len().min(30)];
         let rows = shown.iter().map(|family| row(family)).collect();
         let title = format!("{} fonts", many.len());
         let index = choose(Some(title), Some(name.to_owned()), rows).await?;
         shown.get(index as usize).cloned()
      },
   }
}

/// The setting holds a search per comma, and the families picked from their
/// matches are stored as a list in the same order. Discord's own family only
/// counts first, where it keeps Discord's font ahead of the others.
async fn search(slot: &str, discord: &str, query: &str) {
   let names: Vec<&str> = query
      .split(',')
      .map(str::trim)
      .filter(|name| !name.is_empty())
      .collect();
   if names.is_empty() {
      storage::delete(slot);
      return show_fonts();
   }
   let mut fonts: Vec<String> = Vec::new();
   for name in names {
      let Some(font) = pick(discord, name).await else {
         return;
      };
      if font == discord {
         if fonts.is_empty() {
            fonts.push(String::new());
         }
      } else if !fonts.contains(&font) {
         fonts.push(font);
      }
   }
   let _ = storage::set(slot, &quoted(&fonts.join(", ")));
   show_fonts();
}

fn define_desktop() {
   define(&SLOTS.map(|(key, title, discord)| {
      Spec {
         key:         key.to_owned(),
         title:       title.to_owned(),
         description: Some(format!(
            "Font names separated by commas, each drawing what the ones before it lack. {discord} \
             is Discord's, empty for default"
         )),
         kind:        Kind::Text(String::new()),
      }
   }));
}

fn define_phone() {
   let option = |value: &str, label: &str| {
      settings::Choice {
         value: value.to_owned(),
         label: label.to_owned(),
      }
   };
   define(&[
      Spec {
         key:         "font".to_owned(),
         title:       "Font".to_owned(),
         description: Some("Discord's default text on Android.".to_owned()),
         kind:        Kind::Select(Select {
            options: vec![
               option("discord", "Discord"),
               option("system", "System"),
               option("imported", "Imported font"),
            ],
            default: "discord".to_owned(),
         }),
      },
      Spec {
         key:         "import".to_owned(),
         title:       "Import font".to_owned(),
         description: Some("Choose a TTF or OTF file and use it.".to_owned()),
         kind:        Kind::Button(None),
      },
   ]);
}

fn face(value: &str) -> Face {
   match value {
      "system" => Face::System,
      "imported" => Face::Imported,
      _ => Face::Discord,
   }
}

/// Text already on screen keeps its font until Discord restarts, so a live pick offers one.
async fn select(face: Face, live: bool) {
   if let Err(err) = set_face(face).await {
      return failed(&err);
   }
   if !live {
      return;
   }
   let picked = choose(
      Some("Restart Discord?".to_owned()),
      Some("Restart to use the new font everywhere.".to_owned()),
      vec![row("Restart"), row("Later")],
   )
   .await;
   if picked == Some(0)
      && let Err(err) = restart()
   {
      failed(&err);
   }
}

struct FontChanger;

#[sunbird_sdk::plugin(
   platform: ["android", "desktop"],
   grants: [],
   description: "Change Discord's fonts on desktop or import a font on Android",
   version: "0.3.0",
   author: "klfnn",
)]
impl Plugin for FontChanger {
   async fn init() -> Result<(), String> {
      match fonts() {
         Ok(families) => {
            FAMILIES.set(families);
            define_desktop();
            show_fonts();
         },
         Err(LookError::NotOnThisPlatform) => {
            define_phone();
            if let Value::Text(saved) = get("font")
               && saved != "discord"
            {
               select(face(&saved), false).await;
            }
         },
         Err(err) => failed(&err),
      }
      Ok(())
   }

   async fn setting_changed(key: String, value: Value) {
      let Value::Text(text) = value else {
         return;
      };
      match key.as_str() {
         "font" => select(face(&text), true).await,
         slot => {
            if let Some((_, _, discord)) = SLOTS.iter().find(|(key, ..)| *key == slot) {
               search(slot, discord, &text).await;
            }
         },
      }
   }

   async fn setting_pressed(key: String) {
      if key != "import" {
         return;
      }
      match import_font().await {
         Ok(true) => select(Face::Imported, true).await,
         Ok(false) => {},
         Err(err) => failed(&err),
      }
   }
}
