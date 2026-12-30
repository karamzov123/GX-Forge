//! What models and textures are called. The disc's own names are cues for
//! the people who made the game (`C05_MARGEBLOCK03_LOD`); the editor turns
//! them into words, and the user can give anything a name and tags of their
//! own. Those are kept in one file, `names.json` beside the settings, which
//! can be copied to share them. The disc's name always stays findable.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// A name and tags given by the user.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Card {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl Card {
    /// Trimmed, each tag once.
    fn tidy(self) -> Card {
        let mut tags: Vec<String> = Vec::new();
        for tag in self.tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                tags.push(tag.to_string());
            }
        }
        Card { name: self.name.trim().to_string(), tags }
    }
}

/// Every card, by the item's key (`library::Dragged::key`).
struct Book {
    cards: BTreeMap<String, Card>,
    /// Where they are kept (`None`: in memory only, as in tests).
    file: Option<PathBuf>,
    revision: u64,
}

static BOOK: RwLock<Book> = RwLock::new(Book { cards: BTreeMap::new(), file: None, revision: 0 });

fn read<R>(look: impl FnOnce(&Book) -> R) -> R {
    look(&BOOK.read().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

impl Book {
    /// The names in `file`. An entry that cannot be read is passed over
    /// (and stays in the file).
    fn read(file: PathBuf, revision: u64) -> Book {
        let cards = match crate::settings::load(&file) {
            serde_json::Value::Object(all) => all.into_iter().filter_map(|(key, card)| Some((key, serde_json::from_value::<Card>(card).ok()?))).collect(),
            _ => BTreeMap::new(),
        };
        Book { cards, file: Some(file), revision }
    }

    fn set(&mut self, key: &str, card: Card) -> std::io::Result<()> {
        let card = card.tidy();
        if self.cards.get(key).cloned().unwrap_or_default() == card {
            return Ok(());
        }
        let value = if card == Card::default() { None } else { Some(serde_json::to_value(&card).map_err(std::io::Error::other)?) };
        if let Some(file) = &self.file {
            crate::settings::save_entry(file, key, value)?;
        }
        if card == Card::default() {
            self.cards.remove(key);
        } else {
            self.cards.insert(key.to_string(), card);
        }
        self.revision += 1;
        Ok(())
    }

    fn tagged(&self, tag: &str) -> Vec<String> {
        self.cards.iter().filter(|(_, c)| c.tags.iter().any(|t| t == tag)).map(|(key, _)| key.clone()).collect()
    }
}

/// Use the names in `file`.
pub fn open(file: PathBuf) {
    let mut book = BOOK.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    *book = Book::read(file, book.revision + 1);
}

/// Changes whenever a name or a tag does.
pub fn revision() -> u64 {
    read(|book| book.revision)
}

pub fn card(key: &str) -> Card {
    read(|book| book.cards.get(key).cloned().unwrap_or_default())
}

/// Give the item of `key` this name and these tags (empty: none).
pub fn set(key: &str, card: Card) -> std::io::Result<()> {
    BOOK.write().unwrap_or_else(|poisoned| poisoned.into_inner()).set(key, card)
}

/// Every tag in use, in order.
pub fn tags() -> BTreeSet<String> {
    read(|book| book.cards.values().flat_map(|c| c.tags.iter().cloned()).collect())
}

/// The keys of what has `tag`.
pub fn tagged(tag: &str) -> Vec<String> {
    read(|book| book.tagged(tag))
}

/// Whether every word of `needle` (in capitals) is somewhere in `texts`.
pub fn found(needle: &str, texts: &[&str]) -> bool {
    needle.split_whitespace().all(|word| texts.iter().any(|text| text.to_ascii_uppercase().contains(word)))
}

/// The words the disc's model names are made of that do not read as they
/// are: misspelt, joined, cut short or Japanese.
const WORDS: &[(&str, &str)] = &[
    ("AIRCAR", "air car"),
    ("ALL", ""),
    ("AP", "airport"),
    ("APBAR", "airport bar"),
    ("ARCHR", "arch right"),
    ("BACKBONE", "backbone"),
    ("BAKUFIR", "explosion fire"),
    ("BAKUSMOKE", "explosion smoke"),
    ("BEAMBASE", "beam base"),
    ("BEAMLIGHT", "beam light"),
    ("BLDMRG", "buildings"),
    ("BLINDWALL", "blind wall"),
    ("BOAD", "board"),
    ("BROCK", "big rock"),
    ("BTM", "bottom"),
    ("BUIL", "building"),
    ("BILD", "building"),
    ("CAVEHALL", "cave hall"),
    ("CGATE", "gate"),
    ("CLASH", "crash"),
    ("DARKFIRE", "dark fire"),
    ("DASH", "boost pad"),
    ("DOMI", "domicile"),
    ("DRT", "dirt"),
    ("ENEBALL", "energy ball"),
    ("ENEFLASH", "energy flash"),
    ("ENELING", "energy ring"),
    ("ENERING", "energy ring"),
    ("EXP", "explosion"),
    ("FALLLIGHT", "falling light"),
    ("FG", "foreground"),
    ("FIRS", "flames"),
    ("FUTA", "lid"),
    ("GARDRAIL", "guardrail"),
    ("GAT", "gate"),
    ("GATPARTS", "gate parts"),
    ("GPLUS", "plus"),
    ("GROCK", "rock"),
    ("GUIDELING", "guide ring"),
    ("GURAD", "guard"),
    ("HELI", "helicopter"),
    ("HELIPRO", "helicopter rotor"),
    ("HIRAISHIN", "lightning rod"),
    ("HOLOGATE", "hologram gate"),
    ("HYOUSHIKIL", "road sign left"),
    ("HYOUSHIKIR", "road sign right"),
    ("INTARVIEW", "interview"),
    ("INWALL", "inner wall"),
    ("IWA", "rock"),
    ("JAMALASER", "laser barrier"),
    ("JAMP", "jump"),
    ("KUREN", "crane"),
    ("KURENRING", "crane ring"),
    ("LASTGATED", "last gate lower"),
    ("LASTGATEU", "last gate upper"),
    ("LASTLIG", "last light"),
    ("LIG", "light"),
    ("LIGS", "lights"),
    ("LOWCORE", "low core"),
    ("LOWGATE", "low gate"),
    ("LOWTREE", "low tree"),
    ("LT", "light"),
    ("MARGEBLOCK", "blocks"),
    ("MESHTUN", "mesh tunnel"),
    ("MV", "moving"),
    ("OUTP", "outer part"),
    ("OUTROAD", "outer road"),
    ("OUTWALL", "outer wall"),
    ("PLANTENTER", "plant entrance"),
    ("PLANTIN", "plant inside"),
    ("PLANTOUT", "plant outside"),
    ("PLANTTANK", "plant tank"),
    ("POWERUP", "recover strip"),
    ("PYRA", "pyramid"),
    ("RAINROAD", "railroad"),
    ("REDFIRE", "red fire"),
    ("RINGFIRE", "ring of fire"),
    ("ROBOBASE", "robot base"),
    ("ROBOCHEST", "robot chest"),
    ("ROBOSHAFT", "robot shaft"),
    ("SEKIZO", "stone statue"),
    ("SIDEROCK", "side rock"),
    ("SIGNRING", "sign ring"),
    ("SINP", "simple"),
    ("SITA", "lower"),
    ("SKL", "skeleton"),
    ("SLIP", "ice"),
    ("SLOTGATE", "slot gate"),
    ("SLOTREEL", "slot reel"),
    ("STANDBAR", "stand bar"),
    ("STANDROOF", "stand roof"),
    ("STGATE", "start gate"),
    ("STGAT", "start gate"),
    ("TATE", "upright"),
    ("TEX", ""),
    ("TOBIDAI", "jump ramp"),
    ("TONNEL", "tunnel"),
    ("TOPLIGHT", "top light"),
    ("TREECOVER", "tree cover"),
    ("TUN", "tunnel"),
    ("UMI", "sea"),
    ("VIPBOX", "VIP box"),
    ("WAKU", "frame"),
    ("YAJIRUSHI", "arrow"),
    ("YOKO", "sideways"),
];

/// The words that begin a name and only say which stage or venue it is from.
const PLACES: [&str; 13] = ["AER", "BIG", "CAS", "ELE", "FIR", "FOR", "LIG", "MUT", "OCE", "PHA", "POR", "SAN", "TOW"];

/// A disc model's name in words: `C13_GARDRAIL02_LOD` is "Guardrail 2 (far)".
pub fn in_words(name: &str) -> String {
    let mut parts: Vec<&str> = name.split('_').filter(|p| !p.is_empty()).collect();
    // The course or venue it was made for: said elsewhere.
    let course = |p: &str| p.len() == 3 && p.starts_with('C') && p[1..].bytes().all(|b| b.is_ascii_digit());
    if parts.len() > 1 && (course(parts[0]) || PLACES.contains(&parts[0])) {
        parts.remove(0);
    }
    let (mut words, mut far): (Vec<String>, bool) = (Vec::new(), false);
    for part in parts {
        // Letters and digits apart, in their order.
        let mut rest = part;
        while let Some(first) = rest.chars().next() {
            let digits = first.is_ascii_digit();
            let end = rest.find(|c: char| c.is_ascii_digit() != digits).unwrap_or(rest.len());
            let (piece, after) = rest.split_at(end);
            rest = after;
            let upper = piece.to_ascii_uppercase();
            if digits {
                // `01` is 1; a 0 alone stays.
                let number = piece.trim_start_matches('0');
                words.push(if number.is_empty() { "0" } else { number }.to_string());
            } else if upper == "LOD" {
                far = true;
            } else if let Some((_, word)) = WORDS.iter().find(|(w, _)| *w == upper) {
                words.push((*word).to_string());
            } else if upper.len() == 1 {
                words.push(upper);
            } else {
                words.push(upper.to_ascii_lowercase());
            }
        }
    }
    words.retain(|w| !w.is_empty());
    let mut text = words.join(" ");
    if text.is_empty() {
        return name.to_string();
    }
    if let Some(first) = text.get(..1).map(str::to_ascii_uppercase) {
        text.replace_range(..1, &first);
    }
    if far { format!("{text} (far)") } else { text }
}

/// `names.json` beside the settings file.
pub fn beside(settings: &Path) -> PathBuf {
    settings.with_file_name("names.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_names_read_as_words() {
        for (name, words) in [
            ("C01_ROAD01", "Road 1"),
            ("C13_GARDRAIL02_LOD", "Guardrail 2 (far)"),
            ("C10_RAINROAD03", "Railroad 3"),
            ("SAN_BIG_GATE", "Big gate"),
            ("BIG_SINP_TOWER", "Simple tower"),
            ("C05_MARGEBLOCK03_A", "Blocks 3 A"),
            ("C24_YAJIRUSHI01", "Arrow 1"),
            ("KING_COBRA_SKL0", "King cobra skeleton 0"),
            ("MV_GATE01", "Moving gate 1"),
            // Nothing left to say: as it is.
            ("C01_TEX", "C01_TEX"),
            ("", ""),
            ("été_01", "été 1"),
        ] {
            assert_eq!(in_words(name), words, "{name}");
        }
    }

    #[test]
    fn names_and_tags_are_kept_and_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("names.json");
        std::fs::write(&file, r#"{ "retail:1:C01_OLD": { "name": "Old", "tags": ["test-red"] }, "bad": 5 }"#).unwrap();
        let mut book = Book::read(file.clone(), 0);
        assert_eq!(book.cards["retail:1:C01_OLD"].name, "Old");
        let typed = Card { name: " Start arch ".into(), tags: vec!["test-red".into(), " Test-Red".into(), "".into(), "test-mine".into()] };
        book.set("retail:1:C01_NEW", typed.clone()).unwrap();
        book.set("retail:1:C01_NEW", typed).unwrap();
        assert_eq!(book.revision, 1, "the same again changes nothing");
        assert_eq!(book.cards["retail:1:C01_NEW"], Card { name: "Start arch".into(), tags: vec!["test-red".into(), "test-mine".into()] });
        assert_eq!(book.tagged("test-red"), ["retail:1:C01_NEW", "retail:1:C01_OLD"]);
        // Emptied, it is gone from the file too; what could not be read stays there.
        book.set("retail:1:C01_OLD", Card::default()).unwrap();
        let kept = crate::settings::load(&file);
        assert!(kept.get("retail:1:C01_OLD").is_none() && kept["retail:1:C01_NEW"]["name"] == "Start arch" && kept["bad"] == 5, "{kept}");
        assert_eq!(Book::read(file, 0).cards, book.cards);
        assert!(found("ARCH RED", &["Start arch", "test-red"]) && !found("ARCH BLUE", &["Start arch"]) && found("", &[]));
    }
}
