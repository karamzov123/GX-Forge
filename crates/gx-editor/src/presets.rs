//! Ready-made things that come from files: the Studio's moods and motions,
//! the library's kinds of model, and the starter tracks of the Home page.
//! The editor's own are `presets/built-in.json` in its source; the user's
//! are every `.json` in the `presets` folder beside the settings file, in
//! the same form. One of the user's with the name of a built-in one takes
//! its place. A `layout.json` put there is a starter track by itself.

use crate::categories::Category;
use gx_track::layout::{Layout, LayoutPoint};
use gx_track::stage_studio::{FogCurveTrack, ObjectAnimation, WeatherConfig};
use gx_track::atmosphere::VenueAtmosphere;
use gx_track::sky::Made;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// A sky, and what falls through it. Only what it names is changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mood {
    pub name: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    atmosphere: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    weather: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    fog_curves: Map<String, Value>,
    /// The owner's own pictures and models its sky names, in base64.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, String>,
}

/// The most bytes the files of one mood may have together.
const MAX_MOOD_FILES: usize = 24 << 20;

/// `now` with the fields `over` names changed.
fn overlaid<T: Serialize + DeserializeOwned>(now: &T, over: &Map<String, Value>) -> Result<T, String> {
    let mut value = serde_json::to_value(now).map_err(|e| e.to_string())?;
    let fields = value.as_object_mut().ok_or("not an object")?;
    fields.extend(over.clone());
    serde_json::from_value(value).map_err(|e| e.to_string())
}

fn fields<T: Serialize>(of: &T) -> Map<String, Value> {
    match serde_json::to_value(of) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

impl Mood {
    /// The whole sky, weather and fog of the track in `root`, with the files
    /// of its own that its sky names.
    /// (Not a skyline as older layouts have it.)
    pub fn of(name: &str, layout: &Layout, root: &Path) -> Result<Mood, String> {
        let studio = &layout.studio;
        let mut atmosphere = VenueAtmosphere { custom_backdrop: None, ..layout.atmosphere.clone() };
        // (An older layout's panorama is a layer.)
        if atmosphere.custom_skybox.is_some() {
            atmosphere.set_layers(Some(atmosphere.layers(1)));
        }
        let mut files = BTreeMap::new();
        let mut size = 0;
        for layer in atmosphere.sky.iter_mut().flatten() {
            let Some(path) = layer.made.as_mut().and_then(Made::file_mut) else { continue };
            let bytes = gx_project::read_own(root, path, MAX_MOOD_FILES as u64, "sky").map_err(|e| e.to_string())?;
            let full = path.replace('\\', "/");
            let file = full.rsplit('/').next().unwrap_or_default().to_string();
            let data = gx_project::pack::base64(&bytes);
            // Two files of one name in two folders.
            let file = (1..).map(|n| if n == 1 { file.clone() } else { format!("{n}-{file}") }).find(|f| files.get(f).is_none_or(|there| *there == data)).expect("a free name");
            if files.insert(file.clone(), data).is_none() {
                size += bytes.len();
            }
            *path = file;
        }
        if size > MAX_MOOD_FILES {
            return Err(format!("the sky's own files are {} MB; a preset holds {} MB", size >> 20, MAX_MOOD_FILES >> 20));
        }
        Ok(Mood { name: name.to_string(), atmosphere: fields(&atmosphere), weather: fields(&studio.weather), fog_curves: fields(&studio.fog_curves), files })
    }

    /// Whether it brings rain or particles.
    pub fn has_weather(&self) -> bool {
        overlaid(&WeatherConfig::default(), &self.weather).is_ok_and(|w| w.rain_enabled || w.mote_preset != gx_track::stage_studio::MotePreset::None)
    }

    /// Only the sky a track has in `slot`: no fog and no weather.
    pub fn of_sky(name: &str, layout: &Layout, slot: u8, root: &Path) -> Result<Mood, String> {
        let mut layout = layout.clone();
        if layout.atmosphere.venue == gx_track::atmosphere::Venue::SlotDefault {
            layout.atmosphere.venue = layout.atmosphere.venue.resolve_for_slot(slot);
        }
        let mut mood = Mood::of(name, &layout, root)?;
        mood.atmosphere.retain(|field, _| field == "venue" || field == "sky");
        (mood.weather, mood.fog_curves) = Default::default();
        Ok(mood)
    }

    /// The mood on a track without its files, to see that it is one.
    fn worn(&self, atmosphere: &VenueAtmosphere, weather: &WeatherConfig, fog: &FogCurveTrack) -> Result<(VenueAtmosphere, WeatherConfig, FogCurveTrack), String> {
        let mut atmosphere = atmosphere.clone();
        // Another sky comes as it is, not with the layers of the one before.
        if self.atmosphere.contains_key("venue") || self.atmosphere.contains_key("sky") {
            atmosphere.set_layers(None);
        }
        Ok((overlaid(&atmosphere, &self.atmosphere)?, overlaid(weather, &self.weather)?, overlaid(fog, &self.fog_curves)?))
    }

    /// Give the track in `root` this mood; the files it brings go into the
    /// track's `assets` folder.
    pub fn put_on(&self, root: &Path, atmosphere: &mut VenueAtmosphere, weather: &mut WeatherConfig, fog: &mut FogCurveTrack) -> Result<(), String> {
        let mut new = self.worn(atmosphere, weather, fog)?;
        for path in new.0.sky.iter_mut().flatten().filter_map(|l| l.made.as_mut()).filter_map(Made::file_mut) {
            if let Some(data) = self.files.get(path) {
                *path = crate::places::store(root, path, &gx_project::pack::unbase64(data)?)?;
            }
        }
        (*atmosphere, *weather, *fog) = new;
        Ok(())
    }

    /// A mood names only files it holds, and those only by a plain name.
    fn check(&self) -> Result<(), String> {
        let plain = |name: &str| [".png", ".glb"].iter().any(|end| name.to_ascii_lowercase().ends_with(end)) && !name.starts_with('.') && !name.contains(['/', '\\', ':']);
        if let Some(bad) = self.files.keys().find(|name| !plain(name)) {
            return Err(format!("{}: {bad} is not a plain name of a .png or .glb", self.name));
        }
        // (Base64 is four letters for three bytes.)
        if self.files.values().map(String::len).sum::<usize>() / 4 * 3 > MAX_MOOD_FILES + 1024 {
            return Err(format!("{}: its files are too large", self.name));
        }
        let atmosphere = Value::Object(self.atmosphere.clone());
        let elsewhere: Vec<String> = own_files(&atmosphere).into_iter().filter(|file| !self.files.contains_key(file)).collect();
        if !elsewhere.is_empty() {
            return Err(format!("{}: it names {}, which it does not hold", self.name, elsewhere.join(", ")));
        }
        let worn = self.worn(&Default::default(), &Default::default(), &Default::default()).map_err(|e| format!("{}: {e}", self.name))?.0;
        if let Some(bad) = worn.sky.iter().flatten().filter_map(|l| l.made.as_ref()?.file()).find(|file| !self.files.contains_key(*file)) {
            return Err(format!("{}: it names {bad}, which it does not hold", self.name));
        }
        if gx_project::pack::names_only_own_files(&atmosphere) { Ok(()) } else { Err(format!("{}: it names a file outside the track", self.name)) }
    }
}

/// A motion for an object of the game's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub name: String,
    #[serde(flatten)]
    animation: ObjectAnimation,
}

impl Motion {
    pub fn of(name: &str, animation: &ObjectAnimation) -> Motion {
        Motion { name: name.to_string(), animation: animation.clone() }
    }

    pub fn animation(&self) -> ObjectAnimation {
        ObjectAnimation { enabled: true, ..self.animation.clone() }
    }
}

/// A track to begin with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Starter {
    pub name: String,
    /// A few words under the name.
    #[serde(default)]
    pub about: String,
    pub layout: Layout,
}

impl Starter {
    /// A start line on open ground: the first lap's guide goes from there.
    pub fn draw_your_own() -> Starter {
        let mut layout = demo();
        layout.points = [300.0, 0.0, -500.0].map(|z| LayoutPoint { x: 0.0, y: 600.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec();
        (layout.open, layout.start) = (true, 1);
        layout.effects = Default::default();
        Starter { name: "Blank".into(), about: "a start line on open ground, and a guide".into(), layout }
    }

    pub fn outline(&self) -> Vec<[f32; 2]> {
        outline_of(&self.layout)
    }
}

/// The lap road of `layout` from above.
pub fn outline_of(layout: &Layout) -> Vec<[f32; 2]> {
    let points = layout.points.iter().map(|p| [p.x, p.z]).collect();
    if layout.open { points } else { crate::start_page::closed(points) }
}

/// The bundled demo track.
pub fn demo() -> Layout {
    serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).expect("bundled demo-effects.json is valid")
}

/// A preset, for saving.
pub enum Preset {
    Mood(Mood),
    Motion(Motion),
    Track(Box<Starter>),
}

/// Everything ready-made, the editor's own first.
#[derive(Clone, Debug, Default)]
pub struct Presets {
    pub moods: Vec<Mood>,
    pub motions: Vec<Motion>,
    pub categories: Vec<Category>,
    pub tracks: Vec<Starter>,
    /// What could not be read, and why.
    pub problems: Vec<String>,
}

/// Add `new` to `list`, in the place of one with its name.
fn add<T>(list: &mut Vec<T>, new: T, name: impl Fn(&T) -> &str) {
    match list.iter_mut().find(|old| name(old).eq_ignore_ascii_case(name(&new))) {
        Some(old) => *old = new,
        None => list.push(new),
    }
}

impl Presets {
    /// Take in the text of the file called `file` (`stem` without its
    /// ending). What is wrong is noted; the rest of it still counts.
    fn take_in(&mut self, file: &str, stem: &str, text: &[u8]) {
        let value: Value = match serde_json::from_slice(text) {
            Ok(value) => value,
            Err(error) => return self.problems.push(format!("presets/{file}: {error}")),
        };
        let Value::Object(all) = value else { return self.problems.push(format!("presets/{file}: not a JSON object")) };
        // A track's own layout file.
        if all.contains_key("points") {
            return self.take_track(file, json!({ "name": stem, "layout": all }));
        }
        for (kind, list) in all {
            let Value::Array(list) = list else {
                self.problems.push(format!("presets/{file}: \"{kind}\" is not a list"));
                continue;
            };
            for item in list {
                let result = match kind.as_str() {
                    "moods" => read::<Mood>(item).and_then(|mood| {
                        mood.check()?;
                        add(&mut self.moods, mood, |m| &m.name);
                        Ok(())
                    }),
                    "motions" => read::<Motion>(item).and_then(|motion| {
                        if motion.animation.keyframes.is_empty() {
                            return Err(format!("{}: it has no keyframes", motion.name));
                        }
                        add(&mut self.motions, motion, |m| &m.name);
                        Ok(())
                    }),
                    "categories" => read::<Category>(item).and_then(|category| {
                        let category = category.tidy()?;
                        add(&mut self.categories, category, |c| &c.name);
                        Ok(())
                    }),
                    "tracks" => {
                        self.take_track(file, item);
                        Ok(())
                    }
                    _ => Err(format!("there is no kind \"{kind}\" (moods, motions, categories, tracks)")),
                };
                if let Err(problem) = result {
                    self.problems.push(format!("presets/{file}: {problem}"));
                }
            }
        }
    }

    fn take_track(&mut self, file: &str, item: Value) {
        let starter = no_files(&item).and_then(|()| read::<Starter>(item)).and_then(|starter| {
            starter.layout.check().map_err(|e| format!("{}: {e}", starter.name))?;
            Ok(starter)
        });
        match starter {
            Ok(mut starter) => {
                if starter.about.is_empty() {
                    starter.about = format!("{} pts · yours", starter.layout.points.len());
                }
                add(&mut self.tracks, starter, |t| &t.name);
            }
            Err(problem) => self.problems.push(format!("presets/{file}: {problem}")),
        }
    }

    /// The editor's own, and what is in `folder`.
    fn read(folder: Option<&Path>) -> Presets {
        let mut all = Presets::default();
        all.take_in("built-in.json", "built-in", include_bytes!("../presets/built-in.json"));
        all.tracks.push(Starter { name: "Demo Circuit".into(), about: "13 pts · boosts & recover".into(), layout: demo() });
        all.take_in("tracks.json", "tracks", include_bytes!("../presets/tracks.json"));
        let mut files: Vec<PathBuf> = folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.retain(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")));
        files.sort();
        for file in files {
            let name = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
            let (full, stem) = (name(file.file_name()), name(file.file_stem()));
            match std::fs::read(&file) {
                Ok(text) => all.take_in(&full, &stem, &text),
                Err(error) => all.problems.push(format!("presets/{full}: {error}")),
            }
        }
        all
    }
}

fn read<T: DeserializeOwned>(item: Value) -> Result<T, String> {
    let name = item["name"].as_str().unwrap_or("one without a name").to_string();
    if item["name"].as_str().is_none_or(|n| n.trim().is_empty()) {
        return Err("a preset has no \"name\"".into());
    }
    serde_json::from_value(item).map_err(|e| format!("{name}: {e}"))
}

struct Store {
    all: Option<Arc<Presets>>,
    folder: Option<PathBuf>,
}

static STORE: RwLock<Store> = RwLock::new(Store { all: None, folder: None });

/// Everything ready-made now.
pub fn all() -> Arc<Presets> {
    if let Some(all) = &STORE.read().unwrap_or_else(|poisoned| poisoned.into_inner()).all {
        return all.clone();
    }
    reload()
}

/// Read the files again.
pub fn reload() -> Arc<Presets> {
    let mut store = STORE.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = Arc::new(Presets::read(store.folder.as_deref()));
    store.all = Some(all.clone());
    all
}

/// Use the user's own in `folder` too.
pub fn open(folder: PathBuf) {
    STORE.write().unwrap_or_else(|poisoned| poisoned.into_inner()).folder = Some(folder);
    reload();
}

/// The user's folder, made if it is not there yet.
pub fn folder() -> Result<PathBuf, String> {
    let folder = STORE.read().unwrap_or_else(|poisoned| poisoned.into_inner()).folder.clone().ok_or("there is no settings folder to keep presets in")?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(folder)
}

/// `name`, or with a number after it when a starter track has it already.
pub fn free_track_name(name: &str) -> String {
    let all = all();
    let taken = |name: &str| all.tracks.iter().any(|t| t.name.eq_ignore_ascii_case(name));
    (1..).map(|n| if n == 1 { name.to_string() } else { format!("{name} {n}") }).find(|name| !taken(name)).expect("a free name")
}

/// Keep `preset` in a file of its own and offer it from now on.
pub fn save(preset: &Preset) -> Result<PathBuf, String> {
    let file = write(&folder()?, preset)?;
    reload();
    Ok(file)
}

fn write(folder: &Path, preset: &Preset) -> Result<PathBuf, String> {
    let (kind, name, value) = match preset {
        Preset::Mood(mood) => ("mood", &mood.name, json!({ "moods": [mood] })),
        Preset::Motion(motion) => ("motion", &motion.name, json!({ "motions": [motion] })),
        Preset::Track(track) => {
            no_files(&serde_json::to_value(&track.layout).map_err(|e| e.to_string())?)?;
            ("track", &track.name, json!({ "tracks": [track] }))
        }
    };
    let plain: String = name.trim().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    if plain.trim_matches('-').is_empty() {
        return Err("give it a name first".into());
    }
    // Its own earlier file is replaced; one that holds another is not.
    let holds_this = |file: &Path| {
        let there: Value = std::fs::read(file).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default();
        there[format!("{kind}s")].as_array().is_some_and(|list| list.len() == 1 && list[0]["name"] == name.as_str())
    };
    let file = (1..)
        .map(|n| folder.join(if n == 1 { format!("{kind}-{plain}.json") } else { format!("{kind}-{plain}-{n}.json") }))
        .find(|file| !file.exists() || holds_this(file))
        .expect("a free name");
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())? + "\n";
    let staging = file.with_extension("json.tmp");
    std::fs::write(&staging, text).and_then(|()| std::fs::rename(&staging, &file)).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

/// A preset is one file: one that names others (a stranger's could name any
/// on this computer) is refused, saved or read.
fn no_files(value: &Value) -> Result<(), String> {
    let own = own_files(value);
    if !own.is_empty() {
        return Err(format!("a preset cannot hold textures or models of your own, and this one names {}", own.join(", ")));
    }
    if gx_project::pack::names_only_own_files(value) { Ok(()) } else { Err("it names a file outside the track".into()) }
}

/// The .png and .glb files a layout names.
fn own_files(value: &Value) -> Vec<String> {
    let mut files = match value {
        Value::String(text) if [".png", ".glb"].iter().any(|end| text.to_ascii_lowercase().ends_with(end)) => vec![text.clone()],
        Value::Array(list) => list.iter().flat_map(own_files).collect(),
        Value::Object(all) => all.values().flat_map(own_files).collect(),
        _ => Vec::new(),
    };
    files.sort();
    files.dedup();
    files
}

/// A "Save…" button that asks for a name; the name when it was given.
pub fn save_button(ui: &mut eframe::egui::Ui, text: &str, about: &str) -> Option<String> {
    use eframe::egui;
    let id = ui.id().with(("save_preset", about));
    let mut given = None;
    let config = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let (response, _) = egui::containers::menu::MenuButton::new(text).config(config).ui(ui, |ui| {
        let mut name: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        // (Fields and buttons have no edges in a menu; here they need them.)
        ui.style_mut().visuals = ui.ctx().style().visuals.clone();
        ui.weak(about);
        let field = ui.add(egui::TextEdit::singleline(&mut name).hint_text("name").desired_width(180.0));
        if ui.memory(|m| m.focused().is_none()) && !field.lost_focus() {
            field.request_focus();
        }
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            if (ui.add_enabled(!name.trim().is_empty(), egui::Button::new("Save")).clicked() || entered) && !name.trim().is_empty() {
                given = Some(name.trim().to_string());
                ui.close();
            }
            if ui.button("Presets folder").on_hover_text("Put files others gave you here; delete one to be rid of it").clicked() {
                if let Ok(folder) = folder() {
                    crate::paths::show_folder(&folder);
                }
                ui.close();
            }
        });
        ui.data_mut(|d| d.insert_temp(id, if given.is_some() { String::new() } else { name }));
    });
    response.on_hover_text(about);
    given
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Click, type, Enter: no field to look for first.
    #[test]
    fn a_name_can_be_typed_as_soon_as_the_window_is_open() {
        use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
        let ctx = egui::Context::default();
        let (mut at, mut time) = (Rect::NOTHING, 0.0);
        let mut frame = |events: Vec<Event>| {
            time += 0.1;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))), time: Some(time), events, ..Default::default() };
            let mut given = None;
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    given = save_button(ui, "Save sky…", "about");
                    at = ui.min_rect();
                });
            });
            (given, at.left_top() + Vec2::splat(8.0))
        };
        let on = frame(Vec::new()).1;
        let click = |pressed| Event::PointerButton { pos: on, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(vec![Event::PointerMoved(on)]);
        frame(vec![click(true)]);
        frame(vec![click(false)]);
        frame(Vec::new());
        frame(Vec::new());
        frame(vec![Event::Text("Evening sea".into())]);
        let key = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let mut given = frame(vec![key(true)]).0;
        given = given.or(frame(vec![key(false)]).0);
        assert_eq!(given.as_deref(), Some("Evening sea"));
    }

    #[test]
    fn the_built_in_presets_are_whole() {
        let all = Presets::read(None);
        assert_eq!(all.problems, Vec::<String>::new());
        assert_eq!((all.moods.len(), all.motions.len(), all.categories.len()), (5, 4, 10));
        assert_eq!(all.tracks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Demo Circuit", "Clean Oval", "Technical Circuit", "Three goals", "A way out"]);
        let own = Starter::draw_your_own().layout;
        assert!(own.open && own.points[own.start].z == 0.0 && own.check().is_ok(), "{:?}", own.check());
        // A mood changes what it names and nothing else.
        let (mut sky, mut weather, mut fog) = (VenueAtmosphere::default(), WeatherConfig { rain_speed: 2.5, ..Default::default() }, FogCurveTrack::default());
        all.moods.iter().find(|m| m.name == "Embers").unwrap().put_on(Path::new(""), &mut sky, &mut weather, &mut fog).unwrap();
        assert_eq!((sky.venue, weather.mote_color, weather.rain_speed), (gx_track::atmosphere::Venue::FireField, [255, 120, 45], 2.5));
        assert_eq!(fog, FogCurveTrack::default());
    }

    #[test]
    fn files_in_the_folder_add_replace_and_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        put("a.json", r#"{ "moods": [ { "name": "embers", "weather": { "mote_color": [1, 2, 3] } }, { "name": "Odd", "weather": { "rain_speed": "fast" } } ],
            "categories": [ { "name": "Gates", "keywords": ["gate"] }, { "name": "All", "keywords": [""] } ], "tunes": [ { "name": "x" } ] }"#);
        put("broken.json", "{");
        put("My hill.json", &serde_json::to_string(&demo()).unwrap());
        put("readme.txt", "not looked at");
        let all = Presets::read(Some(dir.path()));
        assert_eq!(all.moods.len(), 5, "embers takes the place of Embers");
        assert_eq!(all.categories.len(), 11);
        assert!(all.categories.last().unwrap().matches("SAN_BIG_GATE"));
        assert_eq!(all.tracks.last().map(|t| t.name.as_str()), Some("My hill"));
        for (word, count) in [("Odd", 1), ("All", 1), ("tunes", 1), ("broken.json", 1)] {
            assert_eq!(all.problems.iter().filter(|p| p.contains(word)).count(), count, "{word}: {:?}", all.problems);
        }
    }

    #[test]
    fn save_asks_for_a_name_and_enter_gives_it() {
        use eframe::egui::{self, Event, Key, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        let frame = |events: Vec<Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), events, ..Default::default() };
            let (mut given, mut at) = (None, egui::Pos2::ZERO);
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    at = ui.cursor().min + egui::vec2(10.0, 8.0);
                    given = save_button(ui, "Save…", "Keep it");
                });
            });
            (given, at)
        };
        let (_, at) = frame(vec![]);
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(vec![Event::PointerMoved(at), button(true)]);
        frame(vec![button(false)]);
        frame(vec![]);
        frame(vec![]);
        assert_eq!(frame(vec![Event::Text("Evening".into())]).0, None);
        let enter = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        assert_eq!(frame(vec![enter]).0.as_deref(), Some("Evening"));
        assert_eq!(frame(vec![Event::Text("x".into())]).0, None, "it is shut");
    }

    #[test]
    fn a_mood_brings_the_skys_own_files_and_no_others() {
        use gx_track::sky::{LayerKind, SkyLayer};
        let (from, to, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(from.path().join("assets")).unwrap();
        std::fs::create_dir(to.path().join("assets")).unwrap();
        for (file, text) in [("assets/sky.png", "one"), ("sky.png", "two"), ("moon.glb", "three")] {
            std::fs::write(from.path().join(file), text).unwrap();
        }
        // The other track has a picture of that name already.
        std::fs::write(to.path().join("assets/sky.png"), "theirs").unwrap();
        let picture = |file: &str| SkyLayer::own(LayerKind::Dome, Made::Picture(file.into()));
        let mut layout = demo();
        layout.atmosphere.set_layers(Some(vec![picture("assets/sky.png"), picture("sky.png"), picture("sky.png"), SkyLayer::own(LayerKind::Sun, Made::Model("moon.glb".into())), SkyLayer::new(LayerKind::Sun, 10, "FOR_SUN01")]));
        layout.atmosphere.fog_color = Some([1, 2, 3]);
        write(folder.path(), &Preset::Mood(Mood::of_sky("Mine", &layout, 9, from.path()).unwrap())).unwrap();
        let all = Presets::read(Some(folder.path()));
        assert_eq!(all.problems, Vec::<String>::new());
        let mut sky = VenueAtmosphere { fog_color: Some([9; 3]), custom_skybox: Some("old.png".into()), ..Default::default() };
        let (mut weather, mut fog) = Default::default();
        all.moods.last().unwrap().put_on(to.path(), &mut sky, &mut weather, &mut fog).unwrap();
        let layers = sky.layers(9);
        let held: Vec<String> = layers.iter().filter_map(|l| l.made.as_ref()?.file()).map(|file| std::fs::read_to_string(to.path().join(file)).unwrap()).collect();
        assert_eq!((held, layers.len()), (vec!["one".to_string(), "two".into(), "two".into(), "three".into()], 5));
        assert_eq!(std::fs::read_to_string(to.path().join("assets/sky.png")).unwrap(), "theirs");
        assert_eq!(sky.fog_color, Some([9; 3]), "the fog is not the sky's");
        // A plain venue is that venue's sky, whatever was there before.
        let plain = Presets::read(None);
        let venue = plain.moods.iter().find(|m| m.atmosphere.contains_key("venue")).unwrap();
        venue.put_on(to.path(), &mut sky, &mut weather, &mut fog).unwrap();
        assert!(!sky.has_own_layers());
        // A file that is gone is said; strange names are refused.
        std::fs::remove_file(from.path().join("moon.glb")).unwrap();
        assert!(Mood::of("Mine", &layout, from.path()).unwrap_err().contains("moon.glb"));
        let mut strange = Presets::default();
        let named = |file: &str, held: &str| json!({ "moods": [{ "name": "S", "atmosphere": { "sky": [{ "kind": "dome", "made": { "picture": file } }] }, "files": { held: "AAAA" } }] }).to_string();
        for (file, held) in [("../a.png", "../a.png"), ("/a.png", "/a.png"), ("a.png", "b.png"), ("a.txt", "a.txt"), ("a", "b.png"), ("C:a.png", "C:a.png")] {
            strange.take_in("s.json", "s", named(file, held).as_bytes());
        }
        assert!(strange.moods.is_empty() && strange.problems.len() == 6, "{:?}", strange.problems);
    }

    #[test]
    fn what_is_saved_is_offered_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut layout = demo();
        layout.atmosphere.venue = gx_track::atmosphere::Venue::Space;
        layout.studio.weather.rain_enabled = true;
        write(dir.path(), &Preset::Mood(Mood::of("Night / rain", &layout, dir.path()).unwrap())).unwrap();
        let motion = Presets::read(None).motions[1].animation();
        write(dir.path(), &Preset::Motion(Motion::of("Mine", &motion))).unwrap();
        let track = |layout: &Layout| Preset::Track(Box::new(Starter { name: "Hill".into(), about: String::new(), layout: layout.clone() }));
        write(dir.path(), &track(&layout)).unwrap();
        let all = Presets::read(Some(dir.path()));
        assert_eq!(all.problems, Vec::<String>::new());
        let (mut sky, mut weather, mut fog) = Default::default();
        all.moods.last().unwrap().put_on(dir.path(), &mut sky, &mut weather, &mut fog).unwrap();
        assert_eq!((&sky, &weather, &fog), (&layout.atmosphere, &layout.studio.weather, &layout.studio.fog_curves));
        assert_eq!(all.motions.last().unwrap().animation(), motion);
        assert_eq!(all.tracks.last().unwrap().layout, layout);
        // Files of one's own are not in it, so it is refused.
        layout.scenery.push(serde_json::from_value(json!({ "model": "models/tree.glb", "position": [0.0, 0.0, 0.0] })).unwrap());
        assert!(write(dir.path(), &track(&layout)).unwrap_err().contains("models/tree.glb"));
        let mut strange = Presets::default();
        strange.take_in("s.json", "s", br#"{ "moods": [ { "name": "S", "atmosphere": { "custom_skybox": "/home/someone/a.png" } }, { "name": "T", "atmosphere": { "custom_skybox": "//host/a" } } ] }"#);
        assert!(strange.moods.is_empty() && strange.problems.len() == 2, "{:?}", strange.problems);
        assert!(write(dir.path(), &Preset::Mood(Mood::of(" / ", &layout, dir.path()).unwrap())).is_err());
        // The same name again replaces it; a name that only looks the same in
        // the file's name does not.
        let count = || std::fs::read_dir(dir.path()).unwrap().count();
        let before = count();
        write(dir.path(), &Preset::Mood(Mood::of("Night / rain", &layout, dir.path()).unwrap())).unwrap();
        assert_eq!(count(), before);
        write(dir.path(), &Preset::Mood(Mood::of("Night - rain", &layout, dir.path()).unwrap())).unwrap();
        assert_eq!(count(), before + 1);
    }
}
