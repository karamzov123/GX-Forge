use gx_formats::lz;
use gx_formats::coli::ColiFile;
use gx_track::CourseSlot;
use std::fs;
use std::path::PathBuf;

#[test]
fn every_retail_coli_imports_and_exports_identically() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(
            std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(),
            Some("1"),
            "GX_RETAIL_FILES is required when GX_REQUIRE_RETAIL=1"
        );
        return;
    };
    let stage = PathBuf::from(root).join("stage");
    let mut paths: Vec<_> = fs::read_dir(&stage)
        .unwrap_or_else(|e| panic!("{}: {e}", stage.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "lz")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("COLI_COURSE"))
        })
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 37);

    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy();
        let id_text = name
            .strip_prefix("COLI_COURSE")
            .and_then(|value| value.strip_suffix(".lz"))
            .unwrap_or_else(|| panic!("{name}: invalid COLI course filename"));
        assert!(id_text.len() == 2 && id_text.bytes().all(|byte| byte.is_ascii_digit()), "{name}: course id must be two digits");
        let id: u16 = id_text
            .parse()
            .unwrap_or_else(|e| panic!("{name}: invalid course id: {e}"));
        let compressed = fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let decompressed = lz::decompress(&compressed).unwrap_or_else(|e| panic!("{name}: {e}"));
        CourseSlot::new(id).unwrap_or_else(|e| panic!("{name}: {e}"));
        let coli = ColiFile::from_bytes(&decompressed).unwrap_or_else(|e| panic!("{name}: import failed: {e}"));
        assert_eq!(coli.bytes(), decompressed, "{name}");
    }
}

#[test]
fn retail_limits_are_the_maxima_over_every_retail_course() {
    use gx_track::budget::{RETAIL_LIMITS, StageFootprint, StageLimits};
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(
            std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(),
            Some("1"),
            "GX_RETAIL_FILES is required when GX_REQUIRE_RETAIL=1"
        );
        return;
    };
    let stage = PathBuf::from(root).join("stage");
    let declared = |name: &str| {
        let header = fs::read(stage.join(name)).unwrap();
        u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize
    };
    let mut maxima = StageLimits {
        coli_decompressed: 0,
        coli_load_peak: 0,
        gma_decompressed: 0,
        tpl_decompressed: 0,
        stage_decompressed_total: 0,
        static_records: 0,
    };
    for slot in [
        1, 3, 5, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 21, 24, 25, 26, 27, 28, 29, 31, 32, 33, 34,
        35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 49, 50,
    ] {
        let coli_lz = fs::read(stage.join(format!("COLI_COURSE{slot:02}.lz"))).unwrap();
        let coli = lz::decompress(&coli_lz).unwrap();
        let footprint = StageFootprint::measure(
            &coli,
            &coli_lz,
            declared(&format!("st{slot:02}.gma.lz")),
            declared(&format!("st{slot:02}.tpl.lz")),
        )
        .unwrap_or_else(|e| panic!("course {slot}: {e}"));
        footprint
            .check(&RETAIL_LIMITS)
            .unwrap_or_else(|e| panic!("course {slot}: {e}"));
        maxima.coli_decompressed = maxima.coli_decompressed.max(footprint.coli_decompressed);
        maxima.coli_load_peak = maxima.coli_load_peak.max(footprint.coli_load_peak().unwrap());
        maxima.gma_decompressed = maxima.gma_decompressed.max(footprint.gma_decompressed);
        maxima.tpl_decompressed = maxima.tpl_decompressed.max(footprint.tpl_decompressed);
        maxima.stage_decompressed_total = maxima
            .stage_decompressed_total
            .max(footprint.stage_decompressed_total().unwrap());
        maxima.static_records = maxima.static_records.max(footprint.static_records);
    }
    // (More are moving parts, which no retail course has.)
    assert_eq!(maxima, StageLimits { static_records: 1, ..RETAIL_LIMITS });
}

#[test]
fn compiled_checkpoints_match_retail_on_simple_root_segments() {
    use gx_track::checkpoints::compile;
    use gx_track::curve::SegmentCurves;
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"));
        return;
    };
    let stage = PathBuf::from(root).join("stage");
    let (mut compared, mut skipped) = (0usize, 0usize);
    let mut worst = [0f32; 6]; // position, normal, d, width, distance-abs, end-normal
    for slot in [
        1, 3, 5, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 21, 24, 25, 26, 27, 28, 29, 31, 32, 33, 34,
        35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 49, 50,
    ] {
        let bytes = lz::decompress(&fs::read(stage.join(format!("COLI_COURSE{slot:02}.lz"))).unwrap()).unwrap();
        let u = |o: usize| u32::from_be_bytes(bytes[o..o + 4].try_into().unwrap());
        let f = |o: usize| f32::from_bits(u(o));
        let nodes = u(0x0c) as usize;
        for node in 0..u(0x08) as usize {
            let entry = nodes + node * 12;
            let (count, record, segment) = (u(entry), u(entry + 4) as usize, u(entry + 8) as usize);
            // (`Channel::evaluate` finds its key by halves.)
            if segment != 0 {
                let curves = SegmentCurves::read(&bytes, segment).unwrap();
                assert!(curves.channels.iter().all(|c| c.keys.is_sorted_by(|a, b| a.time <= b.time)), "course {slot} node {node}");
            }
            if count != 1 || segment == 0 || (u(segment + 0xc) as i32) > 0 {
                skipped += 1;
                continue;
            }
            let curves = SegmentCurves::read(&bytes, segment).unwrap();
            let compiled = compile(&curves, f(record), f(record + 4), f(record + 0x40));
            let vec3 = |o: usize| [f(o), f(o + 4), f(o + 8)];
            let max_diff = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0f32, f32::max);
            let errors = [
                max_diff(compiled.start.position, vec3(record + 0x18)).max(max_diff(compiled.end.position, vec3(record + 0x34))),
                max_diff(compiled.start.normal, vec3(record + 0x0c)),
                (compiled.start.d - f(record + 0x08)).abs().max((compiled.end.d - f(record + 0x24)).abs()),
                (compiled.width - f(record + 0x48)).abs(),
                (compiled.distance_end - f(record + 0x44)).abs(),
                max_diff(compiled.end.normal, vec3(record + 0x28)),
            ];
            if std::env::var_os("GX_PRINT_WORST").is_some() && (errors[1] > 0.01 || errors[3] > 0.01) {
                eprintln!("course {slot} node {node}: {errors:?}");
            }
            for (w, e) in worst.iter_mut().zip(errors) {
                *w = w.max(e);
            }
            compared += 1;
        }
    }
    eprintln!("compared {compared}, skipped {skipped}, worst {worst:?}");
    // Nodes on childless root segments with one checkpoint; hierarchical
    // segments (parent/child transform composition) are not modelled yet.
    assert_eq!((compared, skipped), (295, 7177));
    let limits = [0.01, 0.002, 0.1, 0.001, 1.5, 0.002];
    for (index, (worst, limit)) in worst.iter().zip(limits).enumerate() {
        assert!(*worst <= limit, "error {index}: {worst} > {limit}");
    }
}

/// Hierarchical segments: single-child chains from a root down to its road
/// segment compose as `Π (T·Rz·Ry·Rx·S)`. Every checkpoint on an unscaled
/// chain of 2 or 3 segments (e.g. COURSE01's banked and twisted roots:
/// path → roll → road) must match retail; other chains are reported.
#[test]
fn composed_segment_chains_match_retail_checkpoints() {
    use gx_track::checkpoints::compile;
    use gx_track::curve::SegmentChain;
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"));
        return;
    };
    let stage = PathBuf::from(root).join("stage");
    let (mut exact, mut other, mut other_ok) = (0usize, 0usize, 0usize);
    let mut worst = [0f32; 3];
    let (mut tube_ok, mut tube_total, mut tube_worst) = (0usize, 0usize, [0f32; 3]);
    let mut tube_failures = Vec::new();
    // Half-pipe leaves (0x00800c00, and 0x00800c01 on cylinder courses).
    let (mut half_ok, mut half_total, mut half_failures) = (0usize, 0usize, Vec::new());
    let (mut halfcyl_ok, mut halfcyl_total) = (0usize, 0usize);
    // Profile road (0x00200c00): checkpoints follow the chain above the leaf.
    let (mut profile_ok, mut profile_total) = (0usize, 0usize);
    for entry in fs::read_dir(&stage).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !(name.starts_with("COLI_COURSE") && name.ends_with(".lz")) {
            continue;
        }
        let bytes = lz::decompress(&fs::read(&path).unwrap()).unwrap();
        let u = |o: usize| u32::from_be_bytes(bytes[o..o + 4].try_into().unwrap());
        let f = |o: usize| f32::from_bits(u(o));
        let nodes = u(0x0c) as usize;
        for node in 0..u(0x08) as usize {
            let entry = nodes + node * 12;
            let (count, record, segment) = (u(entry), u(entry + 4) as usize, u(entry + 8) as usize);
            if count != 1 || (u(segment + 0xc) as i32) <= 0 {
                continue;
            }
            let Some(chain) = SegmentChain::read(&bytes, segment).unwrap() else {
                continue;
            };
            let compiled = compile(&chain, f(record), f(record + 4), f(record + 0x40));
            let vec3 = |o: usize| [f(o), f(o + 4), f(o + 8)];
            let max_diff = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0f32, f32::max);
            let errors = [
                max_diff(compiled.start.position, vec3(record + 0x18)).max(max_diff(compiled.end.position, vec3(record + 0x34))),
                max_diff(compiled.start.normal, vec3(record + 0x0c)).max(max_diff(compiled.end.normal, vec3(record + 0x28))),
                (compiled.width - f(record + 0x48)).abs(),
            ];
            let unscaled = chain.segments[..chain.segments.len() - 1]
                .iter()
                .all(|segment| (0..100).all(|i| (segment.scale(i as f32 * 0.1)[0] - 1.0).abs() < 1e-6));
            let ok = errors[0] < 0.05 && errors[1] < 0.005 && errors[2] < 0.001;
            // Chains now end at any shape leaf: road keeps the strict
            // accounting below, tubes (pipe/cylinder) are reported apart,
            // other shapes (half-pipe, types 9-14) are not checked here.
            let leaf = gx_track::curve::leaf_flags(&bytes, segment).unwrap().unwrap_or(0);
            if leaf & gx_track::curve::SHAPE_MASK == gx_track::generate::PROFILE_FLAGS & gx_track::curve::SHAPE_MASK {
                let mut above = chain.clone();
                above.segments.pop();
                let c = compile(&above, f(record), f(record + 4), f(record + 0x40));
                let ok = max_diff(c.start.position, vec3(record + 0x18)).max(max_diff(c.end.position, vec3(record + 0x34))) < 0.05
                    && (c.width - f(record + 0x48)).abs() < 0.05;
                profile_total += 1;
                profile_ok += usize::from(ok);
                continue;
            }
            if leaf & 0x0100_0000 != 0 {
                tube_total += 1;
                tube_ok += usize::from(ok);
                for (w, e) in tube_worst.iter_mut().zip(errors) {
                    *w = w.max(e);
                }
                if !ok && tube_failures.len() < 5 {
                    tube_failures.push(format!("{name} node {node}: {errors:?}"));
                }
                continue;
            }
            if leaf & 0x0080_0000 != 0 {
                if leaf & 1 != 0 {
                    halfcyl_total += 1;
                    halfcyl_ok += usize::from(ok);
                } else {
                    half_total += 1;
                    half_ok += usize::from(ok);
                    if !ok && half_failures.len() < 5 {
                        half_failures.push(format!("{name} node {node}: {errors:?}"));
                    }
                }
                continue;
            }
            if leaf & 0x0200_0000 == 0 {
                continue;
            }
            if unscaled && (2..=3).contains(&chain.segments.len()) {
                assert!(ok, "{name} node {node}: {errors:?}");
                for (w, e) in worst.iter_mut().zip(errors) {
                    *w = w.max(e);
                }
                exact += 1;
            } else {
                other += 1;
                other_ok += usize::from(ok);
            }
        }
    }
    eprintln!("unscaled 2-3 segment chains: {exact} match (worst {worst:?}); other chains: {other_ok}/{other}");
    eprintln!("tube (pipe/cylinder) chains: {tube_ok}/{tube_total} match (worst {tube_worst:?}); first failures: {tube_failures:?}");
    eprintln!("half-pipe chains: {half_ok}/{half_total} match, first failures {half_failures:?}; cylinder half stages: {halfcyl_ok}/{halfcyl_total}");
    assert!(half_total >= 100 && half_ok == half_total, "retail half-pipe checkpoints compile from the chain down to the half-pipe leaf");
    assert_eq!(halfcyl_ok, halfcyl_total);
    eprintln!("profile road chains (without the leaf): {profile_ok}/{profile_total}");
    assert!(profile_total >= 480 && profile_ok == profile_total, "{profile_ok}/{profile_total}");
    assert!(tube_total >= 80, "Long Pipe + Cylinder Knot alone have 85 tube leaves: {tube_total}");
    assert_eq!(tube_ok, tube_total, "retail pipe/cylinder checkpoints must compile from their chains: {tube_failures:?}");
    assert!(exact > 900, "{exact}");
}

#[test]
fn every_retail_coli_accepts_a_generated_loop() {
    use gx_formats::coli::ColiFile;
    use gx_formats::coli_layout::append_generated_track;
    use gx_track::generate::LoopParams;
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(
            std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(),
            Some("1"),
            "GX_RETAIL_FILES is required when GX_REQUIRE_RETAIL=1"
        );
        return;
    };
    let graph = LoopParams::default().stadium().unwrap().to_graph();
    let stage = PathBuf::from(root).join("stage");
    let mut count = 0;
    for entry in fs::read_dir(&stage).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !(name.starts_with("COLI_COURSE") && name.ends_with(".lz")) {
            continue;
        }
        count += 1;
        let original = lz::decompress(&fs::read(&path).unwrap()).unwrap();
        let generated = append_generated_track(&original, &graph).unwrap_or_else(|e| panic!("{name}: {e}"));
        let coli = ColiFile::parse(&generated).unwrap();
        coli.validate_bounds().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(coli.header().track_nodes.count, 64, "{name}");
        assert_eq!(coli.track_length_value().unwrap(), graph.track_length, "{name}");
        assert_eq!(&generated[0xe8..original.len()], &original[0xe8..], "{name}");
    }
    assert_eq!(count, 37);
}

#[test]
fn a_generated_graph_can_point_nodes_at_several_chains() {
    use gx_formats::coli::ColiFile;
    use gx_formats::coli_layout::append_generated_track;
    use gx_track::generate::LoopParams;
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"));
        return;
    };
    let mut graph = LoopParams::default().stadium().unwrap().to_graph();
    let mut pipe = graph.segments.clone();
    pipe.last_mut().unwrap().fields[0..4].copy_from_slice(&0x0100_0000u32.to_be_bytes());
    graph.extra_chains = vec![pipe];
    // One contiguous run per chain: the loader re-relocates a root unless it
    // equals the previous node's (coli_relocation, text+0x13a28).
    let half = graph.checkpoints.len() / 2;
    graph.node_chains = (0..graph.checkpoints.len()).map(|node| u16::from(node >= half)).collect();
    let path = PathBuf::from(root).join("stage/COLI_COURSE01.lz");
    let original = lz::decompress(&fs::read(&path).unwrap()).unwrap();
    let generated = append_generated_track(&original, &graph).unwrap();
    ColiFile::parse(&generated).unwrap().validate_bounds().unwrap();
    let u = |o: usize| u32::from_be_bytes(generated[o..o + 4].try_into().unwrap()) as usize;
    let nodes = u(0x0c);
    for node in 0..graph.checkpoints.len() {
        let root = u(nodes + 12 * node + 8);
        let expected = if node >= half { 0x0100_0000 } else { 0x0200_0c00 };
        assert_eq!(gx_track::curve::leaf_flags(&generated, root).unwrap(), Some(expected), "node {node}");
    }
}

/// Capsule tunnels (road type `0x00400000`: Serial Gaps, Meteor Stream,
/// course 41): the leaf's translation x is the flat half-width, not a move,
/// so every checkpoint sits on the axis, `sx + 2·tx` wide.
#[test]
fn tunnel_checkpoints_compile_on_the_axis_with_their_capsule_width() {
    use gx_track::checkpoints::compile;
    use gx_track::curve::SegmentChain;
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"));
        return;
    };
    let mut per_course = Vec::new();
    for course in [3, 32, 41] {
        let path = PathBuf::from(&root).join(format!("stage/COLI_COURSE{course:02}.lz"));
        let bytes = lz::decompress(&fs::read(&path).unwrap()).unwrap();
        let u = |o: usize| u32::from_be_bytes(bytes[o..o + 4].try_into().unwrap());
        let f = |o: usize| f32::from_bits(u(o));
        let (mut count, nodes) = (0, u(0x0c) as usize);
        for node in 0..u(0x08) as usize {
            let entry = nodes + node * 12;
            let (children, record, segment) = (u(entry), u(entry + 4) as usize, u(entry + 8) as usize);
            if children != 1 {
                continue;
            }
            let Some(chain) = SegmentChain::read(&bytes, segment).unwrap() else { continue };
            if !chain.is_tunnel() {
                continue;
            }
            let c = compile(&chain, f(record), f(record + 4), f(record + 0x40));
            let retail = [f(record + 0x18), f(record + 0x1c), f(record + 0x20)];
            let error = (0..3).map(|k| (c.start.position[k] - retail[k]).abs()).fold(0f32, f32::max);
            assert!(error < 0.05, "course {course} node {node}: {:?} vs {retail:?}", c.start.position);
            assert!((c.width - f(record + 0x48)).abs() < 0.01, "course {course} node {node}: width {}", c.width);
            count += 1;
        }
        per_course.push(count);
    }
    assert_eq!(per_course, [54, 130, 1]);
}

/// Lanes beside each other hang under a path as wide as their road: the
/// courses' checkpoints say which way they face.
#[test]
fn lanes_at_a_fork_face_as_the_retail_checkpoints_do() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"));
        return;
    };
    let (mut same, mut all) = (0, 0);
    for entry in fs::read_dir(PathBuf::from(root).join("stage")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !(name.starts_with("COLI_COURSE") && name.ends_with(".lz")) {
            continue;
        }
        let graph = gx_formats::coli_layout::read_track_graph(&lz::decompress(&fs::read(&path).unwrap()).unwrap()).unwrap();
        for node in &graph.nodes {
            for (k, record) in node.checkpoints.iter().enumerate() {
                let value = |at: usize| f64::from(f32::from_be_bytes(record[at..at + 4].try_into().unwrap()));
                let Some(chain) = gx_track::edit::record_chain(&graph.roots[node.root], k) else { continue };
                let t = value(0) as f32;
                if !chain.is_uneven(t) {
                    continue;
                }
                // (Some lanes begin with no width at all.)
                let Some(gx_track::warp::Frame { forward: faces, .. }) = gx_track::warp::frame(&chain, t) else { continue };
                all += 1;
                same += usize::from((0..3).map(|i| faces[i] * value(0xc + 4 * i)).sum::<f64>() > 0.9999);
            }
        }
    }
    assert!(all > 1000 && same * 1000 >= all * 995, "{same} of {all}");
}
