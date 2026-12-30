//! Skies built into the race, with the retail disc (`GX_RETAIL_ISO`).

use gx_formats::coli::flags::OBJECT_HIDDEN;
use gx_formats::coli_layout::{DynamicObjectInfo, dynamic_objects};
use gx_formats::{gma, lz};
use gx_project::sky::{SkyReader, layer_objects, lowered, vertex_key};
use gx_project::{BuildReport, ProjectError, ProjectFolder, TrackVisuals, TrackWorkspace};
use gx_track::CourseSlot;
use gx_track::atmosphere::{VENUES, Venue, VenueAtmosphere};
use gx_track::layout::Layout;
use gx_track::sky::{LayerKind, Made, SkyLayer};
use std::path::PathBuf;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn retail_iso() -> Option<PathBuf> {
    let iso = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from);
    assert!(iso.is_some() || std::env::var("GX_REQUIRE_RETAIL").as_deref() != Ok("1"), "GX_RETAIL_ISO is required");
    iso
}

struct Bench {
    iso: PathBuf,
    workspace: TrackWorkspace,
    layout: Layout,
    _dir: tempfile::TempDir,
}

impl Bench {
    fn new() -> Option<Self> {
        let iso = retail_iso()?;
        let dir = tempfile::tempdir().unwrap();
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        let workspace = TrackWorkspace::create(&iso, &dir.path().join("track"), &layout).unwrap();
        Some(Self { iso, workspace, layout, _dir: dir })
    }

    fn build(&self, slot: u8, atmosphere: VenueAtmosphere, any_size: bool) -> Result<(ProjectFolder, BuildReport), ProjectError> {
        let layout = Layout { atmosphere, ..self.layout.clone() };
        let visuals = TrackVisuals { allow_over_budget: any_size, ..TrackVisuals::course01_default() };
        self.workspace.generate(&layout, CourseSlot::new(slot.into()).unwrap(), &self.iso, &visuals)
    }
}

fn skies(project: &ProjectFolder) -> Vec<DynamicObjectInfo> {
    dynamic_objects(&project.export_coli_bytes()).unwrap().into_iter().filter(|o| o.models.iter().any(|m| m.starts_with("GXF_SKY"))).collect()
}

fn of(venue: Venue) -> VenueAtmosphere {
    VenueAtmosphere { venue, ..Default::default() }
}

#[test]
fn every_venues_sky_models_are_on_the_disc_with_their_objects() -> TestResult {
    let Some(iso) = retail_iso() else { return Ok(()) };
    let mut reader = SkyReader::new(&iso, std::path::Path::new(""));
    for venue in VENUES {
        for layer in venue.sky_layers() {
            let sky = reader.read(&layer).map_err(|e| format!("{venue:?}: {e}"))?;
            assert!(sky.objects.iter().all(|o| o.flags & 1 == 1), "{} is not seen by one player", layer.model);
            let (_, radius) = sky.sphere().ok_or("no size")?;
            assert!(radius > 500.0, "{venue:?} {} is {radius} wide", layer.model);
        }
    }
    let phantom = reader.read(&SkyLayer::new(LayerKind::Dome, 28, "RAI_SKY_SPHERE"))?;
    assert!(phantom.objects[0].raw_anim.is_some(), "Phantom Road's sky turns");
    assert_eq!(reader.read(&SkyLayer::new(LayerKind::Dome, 16, "CAS_SKY_DOME"))?.objects.len(), 6);
    Ok(())
}

/// Big Blue's own road goes under its sea and Sand Ocean's sand fills its
/// middle; another track's road lies over both, as high as it may be.
#[test]
fn the_ground_lies_below_the_road_all_the_way_round() -> TestResult {
    let Some(iso) = retail_iso() else { return Ok(()) };
    let mut reader = SkyReader::new(&iso, std::path::Path::new(""));
    let ring: Vec<[f32; 3]> = (0..64).map(|k| (k as f32 / 64.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| [s * 2500.0, 300.0 + 100.0 * s, c * 1800.0]).collect();
    for layer in gx_track::atmosphere::VENUES.iter().flat_map(|v| v.sky_layers()).filter(|l| l.kind == LayerKind::Ground || l.model == "SAN_GROUND_C26Z") {
        let sky = reader.read(&layer)?;
        // The highest thing seen from above, straight over or under `p`.
        let ground = |layer: &SkyLayer, p: [f32; 3]| -> Result<f32, ProjectError> {
            let mut top = f32::MIN;
            for object in layer_objects(layer, &sky, &ring, 1.0) {
                for (_, t) in gx_formats::gcmf::textured_triangles(&sky.model)? {
                    let [a, b, c] = t.map(|(q, _)| object.point(q));
                    let side = |a: [f32; 3], b: [f32; 3]| (b[2] - a[2]) * (p[0] - a[0]) - (b[0] - a[0]) * (p[2] - a[2]);
                    let (u, v, w) = (side(b, c), side(c, a), side(a, b));
                    if u > 0.0 && v > 0.0 && w > 0.0 {
                        top = top.max((a[1] * u + b[1] * v + c[1] * w) / (u + v + w));
                    }
                }
            }
            Ok(top)
        };
        for p in ring.iter().step_by(4) {
            let height = ground(&layer, *p)?;
            assert!(height <= p[1] - 59.0, "{} is at {height}, the road at {}", layer.model, p[1]);
        }
        // The user may still raise it.
        let raised = SkyLayer { offset: [0.0, 500.0, 0.0], ..layer.clone() };
        let (plain, high) = (ground(&layer, ring[0])?, ground(&raised, ring[0])?);
        assert!(plain == f32::MIN || (high - plain - 500.0).abs() < 1.0, "{}: {plain} {high}", layer.model);
    }
    Ok(())
}

#[test]
fn a_picked_sky_is_in_the_stage_files_of_a_foreign_slot() -> TestResult {
    let Some(bench) = Bench::new() else { return Ok(()) };
    for venue in VENUES {
        let (project, report) = bench.build(9, of(venue), true).map_err(|e| format!("{venue:?}: {e}"))?;
        let sky = report.sky.ok_or("no sky")?;
        let objects = skies(&project);
        assert_eq!((sky.layers, sky.objects), (venue.sky_layers().len(), objects.len()), "{venue:?}");
        let files = project.course_files_for_pc(CourseSlot::new(9)?)?;
        let stage = &files.iter().find(|f| f.0 == "stage/st09.gma.lz").ok_or("no stage")?.1;
        let models: Vec<String> = gma::named_models(&lz::decompress(stage)?)?.into_iter().map(|m| m.0).collect();
        for object in objects {
            assert!(models.contains(&object.models[0]) && object.field_04 == u32::MAX, "{venue:?} {object:?}");
        }
        assert!(files.iter().all(|f| !f.0.starts_with("bg/")), "the venue's archive stays the slot's");
    }
    Ok(())
}

#[test]
fn another_sky_in_a_mute_city_slot_hides_mute_citys() -> TestResult {
    let Some(bench) = Bench::new() else { return Ok(()) };
    let city = |project: &ProjectFolder| -> (usize, usize) {
        let all: Vec<_> = dynamic_objects(&project.export_coli_bytes()).unwrap().into_iter().filter(|o| o.models.iter().any(|m| m == "MUT_STARS_A" || m == "MUT_GROUND_A")).collect();
        (all.len(), all.iter().filter(|o| o.flags & OBJECT_HIDDEN != 0).count())
    };
    // Mute City's own: as it always was.
    for own in [Venue::SlotDefault, Venue::MuteCity] {
        let (project, report) = bench.build(1, of(own), true)?;
        assert_eq!((city(&project), report.sky, skies(&project).len()), ((5, 0), None, 0));
    }
    let (project, report) = bench.build(1, of(Venue::GreenPlant), true)?;
    assert_eq!((city(&project), report.sky.map(|s| s.layers)), ((5, 5), Some(3)));
    // An empty sky is one too.
    let (project, _) = bench.build(1, VenueAtmosphere { sky: Some(vec![]), ..Default::default() }, true)?;
    assert_eq!((city(&project), skies(&project).len()), ((5, 5), 0));
    Ok(())
}

#[test]
fn a_sky_that_cannot_be_built_is_refused_by_name() -> TestResult {
    let Some(bench) = Bench::new() else { return Ok(()) };
    let sky = |layer: SkyLayer| VenueAtmosphere { sky: Some(vec![layer]), ..Default::default() };
    for bad in [SkyLayer::new(LayerKind::Dome, 10, "NO_SUCH_SKY"), SkyLayer { scale: 0.0, ..SkyLayer::new(LayerKind::Dome, 10, "FOR_SKY") }] {
        let error = bench.build(9, sky(bad.clone()), true).unwrap_err().to_string();
        assert!(error.contains(&bad.model), "{error}");
    }
    // A hidden layer is not read at all.
    let hidden = SkyLayer { hidden: true, ..SkyLayer::new(LayerKind::Dome, 10, "NO_SUCH_SKY") };
    bench.build(9, sky(hidden), true)?;
    // A track that never chose a sky is built, with it or without.
    for slot in [1, 5, 9, 14] {
        let (project, report) = bench.build(slot, VenueAtmosphere::default(), false).map_err(|e| format!("slot {slot}: {e}"))?;
        println!("slot {slot}: {:?}, left out {:?}", report.sky, report.sky_left_out);
        assert!(slot == 1 || report.sky.is_some() != report.sky_left_out.is_some());
        project.check_stage_budget()?;
    }
    Ok(())
}

/// A shared pack names the disc's bytes and does not hold them, also those
/// of a sky from another venue's archive.
#[test]
fn a_pack_with_a_picked_sky_holds_no_game_data() -> TestResult {
    let Some(bench) = Bench::new() else { return Ok(()) };
    let info = gx_project::pack::PackInfo { name: "Sky".into(), author: String::new(), about: String::new() };
    let size = |venue| -> Result<usize, Box<dyn std::error::Error>> {
        let layout = Layout { atmosphere: of(venue), ..bench.layout.clone() };
        let pack = bench.workspace.export_pack_with_options(&layout, CourseSlot::new(9)?, &bench.iso, &TrackVisuals::course01_default(), &info, true)?;
        assert!(venue == Venue::Lightning || pack.base.iter().any(|b| b.path.starts_with(&format!("bg/{}.", venue.preset().bg_archive))), "{:?}", pack.base);
        Ok(serde_json::to_vec(&pack)?.len())
    };
    let (own, foreign) = (size(Venue::Lightning)?, size(Venue::PortTown)?);
    assert!(foreign < own + 40_000, "a pack of {foreign} bytes against {own}");
    Ok(())
}

/// Aeropolis's towers stand where its own road has room for them: those in
/// another road's way go under it, the others stay.
#[test]
fn no_tower_stands_on_the_road() -> TestResult {
    let Some(bench) = Bench::new() else { return Ok(()) };
    let mut reader = SkyReader::new(&bench.iso, std::path::Path::new(""));
    let layer = SkyLayer::new(LayerKind::Skyline, 5, "FAR_BILD");
    let sky = reader.read(&layer)?;
    let all = gx_formats::gcmf::vertex_positions(&sky.model)?.len();
    let mut met = 0;
    for radius in [1000.0f32, 2000.0, 3000.0] {
        let ring: Vec<[f32; 3]> = (0..256).map(|k| (k as f32 / 256.0 * std::f32::consts::TAU).sin_cos()).map(|(s, c)| [s * radius, 200.0, c * radius * 0.7]).collect();
        let objects = layer_objects(&layer, &sky, &ring, 1.0);
        let low = lowered(&layer, &sky.model, &objects, &ring);
        met += low.len();
        assert!(low.len() < all, "some of the city is left");
        let model = gx_formats::gcmf::map_vertices(&sky.model, |p, _| [p[0], p[1] - low.get(&vertex_key(p)).copied().unwrap_or(0.0), p[2]])?.unwrap_or_else(|| sky.model.clone());
        // Then nothing is in the way any more.
        assert!(lowered(&layer, &model, &objects, &ring).is_empty(), "radius {radius}");
    }
    assert!(met > 0);
    // And so it is built, under one name with the textures it had.
    let (project, _) = bench.build(9, of(Venue::Aeropolis), true)?;
    assert_eq!(skies(&project).iter().map(|o| &o.models[0]).collect::<std::collections::BTreeSet<_>>().len(), 3);
    Ok(())
}

/// A model of a venue's archive is placed by the course it is seen from.
#[test]
fn a_venue_model_is_placed_and_built_like_a_stage_model() -> TestResult {
    let Some(mut bench) = Bench::new() else { return Ok(()) };
    let preset = Venue::PortTown.preset();
    let files = gx_project::scenery::StageFiles::read(&bench.iso, preset.representative_slot)?;
    let own: Vec<String> = gma::named_models(&files.gma)?.into_iter().map(|m| m.0).collect();
    let archive = gx_project::scenery::StageFiles::read_bg_archive(&bench.iso, preset.bg_archive)?;
    let (name, _) = archive.bg_model_names()?.into_iter().find(|(n, skinned)| !skinned && !own.contains(n)).ok_or("no venue model")?;
    assert!(!files.preview(&name)?.is_empty() && !files.textured_preview(&name)?.is_empty());
    bench.layout.retail_scenery = vec![serde_json::from_value(serde_json::json!({ "stage": preset.representative_slot, "model": name, "position": [0.0, 200.0, 300.0] }))?];
    let (project, report) = bench.build(9, VenueAtmosphere::default(), true)?;
    assert_eq!(report.scenery.map(|s| s.objects), Some(1));
    assert!(dynamic_objects(&project.export_coli_bytes())?.iter().any(|o| o.models.contains(&name)), "{name}");
    // Every venue's archive is found from the course that stands for it.
    for venue in VENUES {
        let preset = venue.preset();
        assert_eq!(gx_track::atmosphere::bg_archive_for_slot(preset.representative_slot), Some(preset.bg_archive));
    }
    Ok(())
}

/// The owner's own layers and the game's in one sky; one of the game's twice
/// with other colours, and its own way otherwise.
#[test]
fn own_layers_and_recoloured_ones_are_built_together() -> TestResult {
    let Some(bench) = Bench::new() else { return Ok(()) };
    let folder = bench._dir.path().join("track");
    // As large as pictures come, and nothing the encoder can make small.
    let side = 2048u32;
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, side, side / 2);
        encoder.set_color(png::ColorType::Rgb);
        let pixels: Vec<u8> = (0..side * side / 2 * 3).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    std::fs::write(folder.join("sky.png"), &png)?;
    let sun = SkyLayer::new(LayerKind::Sun, 10, "FOR_SUN01");
    let blue = gx_track::layout::Adjust { hue: 180.0, ..Default::default() };
    let layers = vec![
        SkyLayer::own(LayerKind::Dome, Made::Picture("sky.png".into())),
        sun.clone(),
        SkyLayer { adjust: Some(blue), yaw: 90.0, ..sun.clone() },
        SkyLayer { yaw: 180.0, ..sun.clone() },
    ];
    let sky = |layers: Vec<SkyLayer>| VenueAtmosphere { sky: Some(layers), ..Default::default() };
    let (project, report) = bench.build(9, sky(layers.clone()), true)?;
    let models: Vec<String> = skies(&project).iter().map(|o| o.models[0].clone()).collect();
    assert_eq!((models.len(), report.sky.as_ref().and_then(|s| s.pictures_at)), (4, Some(1024)));
    assert!(models[1] == models[3] && models[1] != models[2] && models[0] != models[1], "{models:?}");

    // Only its colours are other ones.
    let mut reader = SkyReader::new(&bench.iso, &folder);
    let (plain, other) = (reader.read(&layers[1])?, reader.read(&layers[2])?);
    assert_eq!((&plain.objects, plain.middle), (&other.objects, other.middle));
    assert_eq!(gx_formats::gcmf::textured_triangles(&plain.model)?, gx_formats::gcmf::textured_triangles(&other.model)?);
    assert_ne!(plain.tpl, other.tpl);
    for venue in VENUES {
        for layer in venue.sky_layers() {
            let before = reader.read(&layer)?;
            let after = reader.read(&SkyLayer { adjust: Some(blue), ..layer.clone() })?;
            assert_eq!(gx_formats::gcmf::submesh_looks(&before.model)?, gx_formats::gcmf::submesh_looks(&after.model)?, "{}", layer.model);
        }
    }

    // On a disc the picture gives way before the build does.
    let (project, report) = bench.build(9, sky(layers), false)?;
    println!("on a disc: {:?}", report.sky);
    assert!(report.sky.and_then(|s| s.pictures_at).is_some());
    project.check_stage_budget()?;
    // An older layout's panorama is built too, in the template's venue as well.
    for slot in [1, 9] {
        let (project, _) = bench.build(slot, VenueAtmosphere { custom_skybox: Some("sky.png".into()), ..Default::default() }, true)?;
        assert_eq!(skies(&project).len(), 1);
    }
    let error = bench.build(9, sky(vec![SkyLayer::own(LayerKind::Dome, Made::Picture("gone.png".into()))]), true).unwrap_err().to_string();
    assert!(error.contains("gone.png"), "{error}");
    Ok(())
}
