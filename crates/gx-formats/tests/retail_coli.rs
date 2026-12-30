mod common;

use gx_formats::bin::Writer;
use gx_formats::coli::{CheckpointPlaneKind, ColiFile, TrackNodeReferenceField};
use gx_formats::lz;

#[test]
fn every_retail_header_round_trips_and_validates() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("COLI_COURSE")
        })
        .collect();
    assert_eq!(paths.len(), 37);
    for path in &paths {
        let data = lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let name = path.display();
        let file = ColiFile::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut w = Writer::new();
        file.write(&mut w).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(w.into_inner(), data, "{name}");
        assert_eq!(file.serialize(), data, "{name}");
        assert_eq!(file.header().unk_ptr_0x20, 0xE8, "{name}");
        assert_eq!(file.header().unknown_0x24, 0xFC, "{name}");
        assert_eq!(file.header().grid_subdivisions, [8, 8], "{name}");
        assert!(file.header().track_nodes.count > 0, "{name}");
        let static_objects = file
            .static_objects()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            static_objects.len(),
            file.header().static_objects.count as usize,
            "{name}"
        );
        let dynamic_objects = file
            .dynamic_objects()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            dynamic_objects.len(),
            file.header().dynamic_object_count as usize,
            "{name}"
        );
        assert_eq!(
            file.dynamic_objects_bytes().unwrap().len(),
            dynamic_objects.len() * 64,
            "{name}"
        );
        assert!(
            !file.dynamic_objects_trailer_bytes().unwrap().is_empty(),
            "{name}: dynamic post-record bytes must remain outside record view"
        );
        assert!(
            dynamic_objects.get(dynamic_objects.len()).is_none(),
            "{name}"
        );
        let trailer = file.dynamic_objects_trailer_bytes().unwrap();
        assert!(
            !trailer.is_empty(),
            "{name}: dynamic trailer must be retained"
        );
        assert_eq!(
            file.static_objects_bytes().unwrap().len(),
            static_objects.len() * 16,
            "{name}"
        );
        assert_eq!(file.fog().unwrap().len(), 1, "{name}");
        assert_eq!(
            file.unknown_triggers().unwrap().len(),
            file.header().unknown_triggers.count as usize,
            "{name}"
        );
        assert_eq!(
            file.visual_effect_triggers().unwrap().len(),
            file.header().visual_effect_triggers.count as usize,
            "{name}"
        );
        assert_eq!(
            file.course_metadata_triggers().unwrap().len(),
            file.header().course_metadata_triggers.count as usize,
            "{name}"
        );
        assert_eq!(
            file.arcade_checkpoint_triggers().unwrap().len(),
            file.header().arcade_checkpoint_triggers.count as usize,
            "{name}"
        );
        assert_eq!(
            file.story_object_triggers().unwrap().len(),
            file.header().story_object_triggers.count as usize,
            "{name}"
        );
        let unknown_colliders = file
            .unknown_colliders()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            unknown_colliders.len(),
            file.header().unknown_colliders.count as usize,
            "{name}"
        );
        let fog = file.fog().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(fog.len(), 1, "{name}");
        assert_eq!(file.fog_bytes().unwrap().len(), 0x24, "{name}");
        for (name, pair, records) in [
            (
                "unknown_triggers",
                file.header().unknown_triggers,
                file.unknown_triggers().unwrap(),
            ),
            (
                "visual_effect_triggers",
                file.header().visual_effect_triggers,
                file.visual_effect_triggers().unwrap(),
            ),
            (
                "course_metadata_triggers",
                file.header().course_metadata_triggers,
                file.course_metadata_triggers().unwrap(),
            ),
            (
                "arcade_checkpoint_triggers",
                file.header().arcade_checkpoint_triggers,
                file.arcade_checkpoint_triggers().unwrap(),
            ),
        ] {
            assert_eq!(records.len(), pair.count as usize, "{name}: {name}");
            assert_eq!(records.iter().count(), records.len(), "{name}: {name}");
            assert!(records.get(records.len()).is_none(), "{name}: {name}");
        }
        let story = file.story_object_triggers().unwrap();
        assert_eq!(
            story.len(),
            file.header().story_object_triggers.count as usize,
            "{name}: story_object_triggers"
        );
        assert_eq!(story.iter().count(), story.len());
        assert!(story.get(story.len()).is_none());
        let origin_objects = file
            .origin_objects()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            origin_objects.len(),
            file.header().origin_objects.count as usize,
            "{name}"
        );
        for origin in origin_objects.iter() {
            assert!(
                origin.static_object_index() < static_objects.len(),
                "{name}"
            );
            assert_eq!(
                origin.raw(),
                file.header().static_objects.ptr + (origin.static_object_index() as u32) * 16,
                "{name}"
            );
        }
        let track = file
            .track_nodes_bytes()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            track.len(),
            file.header().track_nodes.count as usize * 12,
            "{name}"
        );
        let grid = file
            .checkpoint_grid_range()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(grid.start < grid.end && grid.end <= file.len(), "{name}");
        file.validate_track_node_references()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let checkpoint_grid = file
            .checkpoint_grid()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(checkpoint_grid.len(), 64, "{name}");
        for cell in checkpoint_grid.iter().flatten() {
            let indices: Vec<_> = cell.indices().collect();
            assert!(
                indices.windows(2).all(|pair| pair[0] < pair[1]),
                "{name}: checkpoint list is not sorted and unique"
            );
            assert!(
                indices
                    .iter()
                    .all(|&index| usize::from(index) < file.header().track_nodes.count as usize),
                "{name}: checkpoint index out of range"
            );
            assert_eq!(cell.raw().len() % 2, 0, "{name}");
            assert_eq!(&cell.raw()[cell.raw().len() - 2..], &[0xff, 0xff], "{name}");
        }
        let track_view = file.track_nodes().unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            track_view.len(),
            file.header().track_nodes.count as usize,
            "{name}"
        );
        assert_eq!(track_view.iter().count(), track_view.len(), "{name}");
        assert!(track_view.get(track_view.len()).is_none(), "{name}");
        for index in 0..track_view.len() {
            for field in [
                TrackNodeReferenceField::RawFileRelativeReference0x04,
                TrackNodeReferenceField::RawFileRelativeReference0x08,
            ] {
                let reference = file
                    .track_node_reference(index, field)
                    .unwrap_or_else(|e| panic!("{name}: {e}"))
                    .unwrap();
                assert_eq!(reference.node_index, index, "{name}");
                assert_eq!(reference.field, field, "{name}");
                if reference.raw_file_relative_offset != 0 {
                    let target =
                        file.checked_file_relative_target(reference.raw_file_relative_offset);
                    if let Some(target) = target {
                        assert!(target < file.len(), "{name}");
                        assert!(
                            file.checked_file_relative_range(reference.raw_file_relative_offset, 1)
                                .is_some(),
                            "{name}"
                        );
                    }
                }
            }
        }
        let report = file
            .validation_report()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(report.file_len, data.len(), "{name}");
        assert!(
            report.known_ranges.iter().any(|r| r.name == "header"),
            "{name}"
        );
        assert!(!report.opaque_ranges.is_empty(), "{name}");
        assert!(!report.relocation_blockers.is_empty(), "{name}");
        assert!(
            report
                .relocation_blockers
                .iter()
                .any(|b| b.code == "opaque-span-ownership"),
            "{name}"
        );
        assert!(
            report
                .unresolved_pointer_like_fields
                .iter()
                .any(|field| field.field == "unk_ptr_0x20"),
            "{name}"
        );
        assert!(
            report
                .opaque_ranges
                .iter()
                .all(|range| range.start < range.end && range.end <= data.len()),
            "{name}"
        );
        assert!(
            report
                .unowned_ranges
                .iter()
                .all(|range| range.start < range.end && range.end <= data.len()),
            "{name}"
        );

        let before = file.serialize();
        assert_eq!(file.serialize(), before, "{name}");
        let surface = file
            .surface_attribute_area_bytes()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            surface.len(),
            file.header().surface_attribute_areas.count as usize * 20,
            "{name}"
        );
        let surface_view = file
            .surface_attribute_areas()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            surface_view.len(),
            file.header().surface_attribute_areas.count as usize,
            "{name}"
        );
        assert_eq!(surface_view.iter().count(), surface_view.len(), "{name}");
        assert!(surface_view.get(surface_view.len()).is_none(), "{name}");
        let mut saw_sentinel = false;
        for (index, area) in surface_view.iter().enumerate() {
            assert!(area.start_distance().is_finite(), "{name}: area {index}");
            assert!(area.end_distance().is_finite(), "{name}: area {index}");
            assert!(area.lateral_start().is_finite(), "{name}: area {index}");
            assert!(area.lateral_end().is_finite(), "{name}: area {index}");
            if area.is_sentinel() {
                assert_eq!(index + 1, surface_view.len(), "{name}");
                saw_sentinel = true;
            }
        }
        assert!(saw_sentinel, "{name}: missing surface-area sentinel");
        assert!(
            file.opaque_spans()
                .windows(2)
                .all(|pair| pair[0].start < pair[0].end && pair[0].end == pair[1].start),
            "{name}"
        );
        assert!(
            file.pointer_targets()
                .windows(2)
                .all(|pair| pair[0].offset < pair[1].offset),
            "{name}"
        );
    }
}

#[test]
fn retail_unknown_colliders_have_verified_36_byte_records() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("COLI_COURSE")
        })
        .collect();
    assert_eq!(paths.len(), 37);
    let mut non_null = 0;
    for path in paths {
        let data = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let file = ColiFile::parse(&data).unwrap();
        let pair = file.header().unknown_colliders;
        if pair.count == 0 {
            assert_eq!(pair.ptr, 0, "{}", path.display());
            continue;
        }
        non_null += 1;
        let name = path.display();
        assert_eq!(pair.count, 6, "{name}");
        assert_eq!(pair.ptr, 0x1730, "{name}");
        assert_eq!(
            file.unknown_colliders_bytes().unwrap().len(),
            6 * 36,
            "{name}"
        );
        let view = file.unknown_colliders().unwrap();
        assert_eq!(view.len(), 6, "{name}");
        assert_eq!(view.iter().count(), 6, "{name}");
        assert!(view.get(6).is_none(), "{name}");
        for (index, raw) in view.iter().enumerate() {
            assert_eq!(
                raw,
                &data[0x1730 + index * 36..0x1730 + (index + 1) * 36],
                "{name}"
            );
        }
    }
    assert_eq!(non_null, 1);
}

#[test]
fn every_retail_track_node_0x08_target_has_the_proven_opaque_extent() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .collect();
    assert_eq!(paths.len(), 37);
    let mut total_nodes = 0;
    for path in paths {
        let data = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let file = ColiFile::parse(&data).unwrap();
        let nodes = file.track_nodes().unwrap();
        total_nodes += nodes.len();
        for index in 0..nodes.len() {
            let range = file
                .track_node_0x08_target_range(index)
                .unwrap()
                .unwrap_or_else(|| panic!("{} node {index} has null +0x08", path.display()));
            assert_eq!(range.len(), 0x50, "{} node {index}", path.display());
            assert!(range.end <= data.len(), "{} node {index}", path.display());
            let mask = file
                .track_node_0x08_control_mask(index)
                .unwrap()
                .unwrap_or_else(|| panic!("{} node {index} has null +0x08", path.display()));
            assert_eq!(
                mask,
                u32::from_be_bytes(data[range.start + 0x38..range.start + 0x3c].try_into().unwrap()),
                "{} node {index}",
                path.display(),
            );
            let record = file
                .track_node_0x04_target_record_range(index)
                .unwrap()
                .unwrap_or_else(|| panic!("{} node {index} has null +0x04", path.display()));
            assert_eq!(record.len(), 0x50, "{} node {index}", path.display());
            assert!(record.end <= data.len(), "{} node {index}", path.display());
            let count = nodes.get(index).unwrap().checkpoint_count() as usize;
            for checkpoint_index in 0..count {
                assert!(
                    file.track_node_0x04_checkpoint_connection_flags(index, checkpoint_index)
                        .unwrap()
                        .is_some(),
                    "{} node {index} checkpoint {checkpoint_index}",
                    path.display()
                );
                let pair = file
                    .track_node_0x04_target_f32_pair_0x40_0x44(index, checkpoint_index)
                    .unwrap()
                    .unwrap();
                assert!(
                    pair.0.is_finite() && pair.1.is_finite(),
                    "{} node {index} checkpoint {checkpoint_index}: {pair:?}",
                    path.display()
                );
                let distance = file
                    .track_node_0x04_checkpoint_distance_range(index, checkpoint_index)
                    .unwrap()
                    .unwrap();
                assert!(
                    distance.start_distance <= distance.end_distance,
                    "{} node {index} checkpoint {checkpoint_index}: {distance:?}",
                    path.display()
                );
            }
        }
    }
    assert_eq!(total_nodes, 7472);
}

#[test]
fn every_retail_track_node_is_a_valid_track_segment_node_and_curve_config() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .collect();
    assert_eq!(paths.len(), 37);

    let mut total_nodes = 0usize;
    let mut static_nodes = 0usize;
    let mut animated_nodes = 0usize;

    for path in &paths {
        let data = lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let name = path.display();
        let file = ColiFile::parse(&data).unwrap();
        let nodes = file.track_nodes().unwrap();
        total_nodes += nodes.len();

        for index in 0..nodes.len() {
            let range = file
                .track_node_0x08_target_range(index)
                .unwrap()
                .unwrap_or_else(|| panic!("{name}: node {index} missing +0x08"));
            let node_bytes = &data[range.start..range.end];
            let segment_node = gx_formats::track_segment::TrackSegmentNode::parse(node_bytes)
                .unwrap_or_else(|e| panic!("{name}: node {index} parse failed: {e}"));

            // Round-trip byte check
            assert_eq!(
                segment_node.to_bytes(),
                node_bytes,
                "{name}: node {index} roundtrip mismatch"
            );

            // Scale, rotation, translation components must all be finite
            assert!(segment_node.scale.iter().all(|v| v.is_finite()));
            assert!(segment_node.rotation.iter().all(|v| v.is_finite()));
            assert!(segment_node.translation.iter().all(|v| v.is_finite()));

            // Curve config offset check
            let cfg_off = segment_node.curve_config_offset as usize;
            assert!(
                cfg_off + gx_formats::track_segment::CurveConfig::SIZE <= data.len(),
                "{name}: node {index} cfg offset {cfg_off:#x} out of bounds"
            );

            let cfg_bytes = &data[cfg_off..cfg_off + gx_formats::track_segment::CurveConfig::SIZE];
            let curve_config = gx_formats::track_segment::CurveConfig::parse(cfg_bytes)
                .unwrap_or_else(|e| panic!("{name}: node {index} cfg parse failed: {e}"));

            assert_eq!(
                curve_config.to_bytes(),
                cfg_bytes,
                "{name}: node {index} cfg roundtrip mismatch"
            );

            if curve_config.has_curves() {
                animated_nodes += 1;
            } else {
                static_nodes += 1;
            }
        }
    }

    assert_eq!(total_nodes, 7472);
    assert_eq!(static_nodes, 5021);
    assert_eq!(animated_nodes, 2451);
}

#[test]
fn every_retail_course_has_a_plausible_editable_track_length() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .collect();
    assert_eq!(paths.len(), 37);
    for path in &paths {
        let data = gx_formats::lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let mut file = gx_formats::coli::ColiFile::from_bytes(&data).unwrap();
        let length = file.track_length_value().unwrap();
        assert!((6_000.0..50_000.0).contains(&length), "{}: {length}", path.display());
        file.set_track_length_value(length + 0.5).unwrap();
        let reparsed = gx_formats::coli::ColiFile::from_bytes(file.bytes()).unwrap();
        assert_eq!(reparsed.track_length_value().unwrap(), length + 0.5);
        let changed = data.iter().zip(file.bytes()).filter(|(a, b)| a != b).count();
        assert!((1..=4).contains(&changed), "{}", path.display());
    }
}

/// The checkpoint plane structure, proven across every retail course.
///
/// Each `0x1C` plane struct is `d`, a unit `normal`, and a `position`, and the
/// header `bounds` field is exactly the XZ extent of those positions.
#[test]
fn every_retail_checkpoint_plane_is_a_unit_plane_matching_the_header_bounds() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("COLI_COURSE")
        })
        .collect();
    assert_eq!(paths.len(), 37);

    let mut planes = 0usize;
    let mut worst_normal = 0.0f32;
    let mut worst_plane = 0.0f32;
    for path in &paths {
        let data = lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let name = path.display();
        let file = ColiFile::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));

        file.validate_bounds()
            .unwrap_or_else(|e| panic!("{name}: {e}"));

        let nodes = file.track_nodes().unwrap_or_else(|e| panic!("{name}: {e}"));
        for node_index in 0..nodes.len() {
            let count = nodes.get(node_index).unwrap().checkpoint_count() as usize;
            for checkpoint_index in 0..count {
                let active = file
                    .track_node_0x04_checkpoint_active(node_index, checkpoint_index)
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(active.is_some(), "{name}: active state missing");
                let (start, end) = file
                    .checkpoint_planes(node_index, checkpoint_index)
                    .unwrap_or_else(|e| panic!("{name}: {e}"))
                    .unwrap_or_else(|| panic!("{name}: node {node_index} record is out of range"));
                for plane in [start, end] {
                    planes += 1;
                    let length = plane
                        .normal
                        .iter()
                        .map(|c| c * c)
                        .sum::<f32>()
                        .sqrt();
                    let dot: f32 = plane
                        .normal
                        .iter()
                        .zip(plane.position)
                        .map(|(n, p)| n * p)
                        .sum();
                    // f32 cancellation on coordinates up to ~4800 leaves an
                    // absolute residual, so compare relative to the magnitude.
                    let residual = (plane.d + dot).abs() / dot.abs().max(1.0);
                    assert!(
                        plane.position.iter().all(|c| c.is_finite()),
                        "{name}: node {node_index} position is not finite"
                    );
                    worst_normal = worst_normal.max((length - 1.0).abs());
                    worst_plane = worst_plane.max(residual);
                }
            }
        }
    }
    assert_eq!(planes, 18_404);
    assert!(worst_normal < 1e-5, "worst |normal| error {worst_normal}");
    assert!(worst_plane < 1e-3, "worst plane residual {worst_plane}");
}


#[test]
fn every_retail_course_accepts_one_in_memory_checkpoint_position_edit() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("COLI_COURSE")
        })
        .collect();
    assert_eq!(paths.len(), 37);

    for path in &paths {
        let data = lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let name = path.display();
        let mut file = ColiFile::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let before_len = file.len();
        let (mut position, _) = file
            .checkpoint_planes(0, 0)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
            .unwrap_or_else(|| panic!("{name}: first checkpoint is unavailable"));
        position.position[0] += 0.125;
        let mut tx = file.begin_checkpoint_transaction();
        tx.stage_checkpoint_plane_position(0, 0, CheckpointPlaneKind::Start, position.position)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        tx.commit(&mut file)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(file.len(), before_len, "{name}");
        file.validate_bounds()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_ne!(file.bytes(), data.as_slice(), "{name}: edit was not published");
    }
}

/// Verify that every retail course contains a valid static collision record (0x4b0 bytes)
/// at `header.static_collider_meshes`, and that all 17,045 non-zero retail collision
/// polygon records conform to the proven geometric invariants (coplanarity, unit normal,
/// and inward-pointing paired vectors). The pointer spans also expose trailing zero
/// capacity slots, which are retained by the parser but are not collision polygons.
#[test]
fn every_retail_course_has_valid_collision_record_and_geometry() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("COLI_COURSE")
        })
        .collect();
    assert_eq!(paths.len(), 37);

    let mut total_triangles = 0usize;
    let mut total_quads = 0usize;
    let mut total_valid_triangles = 0usize;
    let mut total_valid_quads = 0usize;

    for path in &paths {
        let data = lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        let file = ColiFile::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));

        assert_eq!(file.header().boost_plates_active, 1, "{name}: record count != 1");
        let rec_off = file.header().static_collider_meshes as usize;
        assert!(rec_off + gx_formats::collision::StaticCollisionRecord::SIZE <= data.len());

        let record = gx_formats::collision::StaticCollisionRecord::parse_from_coli(&data, rec_off)
            .unwrap_or_else(|e| panic!("{name}: collision parse failed: {e}"));

        assert!(record.bounding_sphere.radius >= 0.0);
        assert!(record.bounding_sphere.center.iter().all(|c| c.is_finite()));

        total_triangles += record.triangles.len();
        total_quads += record.quads.len();

        for (i, tri) in record.triangles.iter().enumerate() {
            // Course 41 has 5 trailing unreferenced degenerate records
            let norm_len = (tri.normal[0]*tri.normal[0] + tri.normal[1]*tri.normal[1] + tri.normal[2]*tri.normal[2]).sqrt();
            if norm_len > 1e-6 {
                assert!(tri.is_valid(1e-4), "{name}: tri {i} failed validation");
                total_valid_triangles += 1;
            }
        }

        for (i, quad) in record.quads.iter().enumerate() {
            let norm_len = (quad.normal[0]*quad.normal[0] + quad.normal[1]*quad.normal[1] + quad.normal[2]*quad.normal[2]).sqrt();
            if norm_len > 1e-6 {
                assert!(quad.is_valid(1e-4), "{name}: quad {i} failed validation");
                total_valid_quads += 1;
            }
        }

        // Verify grid cell indices point to existing polygons
        for layer in &record.grid_a.layers {
            for cell in layer {
                for &idx in cell {
                    assert!(idx >= 0 && (idx as usize) < record.triangles.len(), "{name}: grid A index {idx} out of range");
                }
            }
        }
        for layer in &record.grid_b.layers {
            for cell in layer {
                for &idx in cell {
                    assert!(idx >= 0 && (idx as usize) < record.quads.len(), "{name}: grid B index {idx} out of range");
                }
            }
        }
    }

    // The pointer spans include trailing zero capacity slots. Only non-zero
    // records are collision polygons and carry the proven geometry invariants.
    assert_eq!(total_valid_triangles, 14_771);
    assert_eq!(total_valid_quads, 2_274);
    assert_eq!(total_valid_triangles + total_valid_quads, 17_045);
    assert_eq!(total_triangles - total_valid_triangles, 49);
    assert_eq!(total_quads - total_valid_quads, 36);
}

#[test]
fn every_retail_checkpoint_grid_accepts_a_same_length_valid_list_mutation() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("COLI_COURSE")
        })
        .collect();
    assert_eq!(paths.len(), 37);
    let mut mutated_courses = 0;

    for path in paths {
        let name = path.display().to_string();
        let original = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let file = ColiFile::parse(&original).unwrap_or_else(|e| panic!("{name}: {e}"));
        let grid = file.checkpoint_grid().unwrap();
        let node_count = file.header().track_nodes.count as usize;
        let mut mutated = original.clone();
        let mut selected = None;

        'cells: for cell in grid.iter().flatten() {
            let indices: Vec<_> = cell.indices().collect();
            for (position, &old) in indices.iter().enumerate() {
                let lower = position.checked_sub(1).map(|i| indices[i] as usize);
                let upper = indices.get(position + 1).map(|&i| i as usize);
                for candidate in 0..node_count {
                    if candidate == old as usize
                        || lower.is_some_and(|value| candidate <= value)
                        || upper.is_some_and(|value| candidate >= value)
                    {
                        continue;
                    }
                    let offset = cell.raw_offset() as usize + position * 2;
                    mutated[offset..offset + 2]
                        .copy_from_slice(&(candidate as u16).to_be_bytes());
                    selected = Some((cell.raw_offset(), position, old, candidate as u16));
                    break 'cells;
                }
            }
        }

        let Some((raw_offset, position, old, replacement)) = selected else {
            assert!(name.ends_with("COLI_COURSE41.lz"), "{name}: no mutation slot");
            continue;
        };
        mutated_courses += 1;
        assert_ne!(old, replacement, "{name}");
        assert_eq!(mutated.len(), original.len(), "{name}");
        let byte_offset = raw_offset as usize + position * 2;
        assert_ne!(&mutated[byte_offset..byte_offset + 2], &original[byte_offset..byte_offset + 2], "{name}");

        let changed = ColiFile::parse(&mutated).unwrap_or_else(|e| panic!("{name}: {e}"));
        changed
            .validate_track_node_references()
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let changed_grid = changed.checkpoint_grid().unwrap();
        assert_eq!(changed_grid.len(), 64, "{name}");
        let changed_cell = changed_grid
            .iter()
            .flatten()
            .find(|cell| cell.raw_offset() == raw_offset)
            .unwrap_or_else(|| panic!("{name}: mutated cell disappeared"));
        let changed_indices: Vec<_> = changed_cell.indices().collect();
        assert_eq!(changed_indices[position], replacement, "{name}");
        assert!(
            changed_indices.windows(2).all(|pair| pair[0] < pair[1]),
            "{name}: mutation broke list ordering"
        );
    }
    assert_eq!(mutated_courses, 36);
}




#[test]
fn every_retail_coli_has_a_consistent_loader_relocation_inventory() {
    use gx_formats::coli_relocation::relocation_sites;
    let Some(files) = common::retail_files() else {
        return;
    };
    // Predicted relocation counts. They match loaded COLI buffers in 36 retail
    // MEM1 dumps (working notes "2026-09-22-coli-relocation-inventory").
    const EXPECTED: &[(u32, usize)] = &[
        (1, 1962), (3, 2316), (5, 6041), (7, 2137), (8, 1471), (9, 2126), (10, 5133),
        (11, 2620), (13, 2233), (14, 2539), (15, 3139), (16, 1380), (17, 3279), (21, 5534),
        (24, 1700), (25, 3069), (26, 1809), (27, 4149), (28, 3226), (29, 2386), (31, 3095),
        (32, 1662), (33, 1288), (34, 3179), (35, 4223), (36, 1435), (37, 1311), (38, 1310),
        (39, 1421), (40, 1643), (41, 5199), (42, 2237), (43, 2449), (44, 3009), (45, 3276),
        (49, 449), (50, 1659),
    ];
    let mut total = 0;
    for &(course, expected) in EXPECTED {
        let name = format!("COLI_COURSE{course:02}.lz");
        let bytes = lz::decompress(&std::fs::read(files.join("stage").join(&name)).unwrap()).unwrap();
        let sites = relocation_sites(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(sites.len(), expected, "{name}");
        total += sites.len();

        // Every pointer the parser follows is one the loader relocates.
        let targets: std::collections::HashSet<u32> = sites.iter().map(|site| site.target).collect();
        let header_targets: std::collections::HashSet<u32> =
            sites.iter().filter(|site| site.offset < 0xe8).map(|site| site.target).collect();
        let file = ColiFile::parse(&bytes).unwrap();
        for (field, array) in file.header().array_ptrs() {
            if array.ptr != 0 {
                assert!(header_targets.contains(&array.ptr), "{name}: {field}");
            }
        }
        for (field, pointer) in file.header().pointers() {
            assert!(header_targets.contains(&pointer), "{name}: {field}");
        }
        for cell in file.checkpoint_grid().unwrap().iter().flatten() {
            assert!(targets.contains(&cell.raw_offset()), "{name}: grid list");
        }
    }
    assert_eq!(total, 97_094);
}

#[test]
fn every_retail_coli_survives_a_header_gap_round_trip() {
    use gx_formats::coli::HEADER_SIZE;
    use gx_formats::coli_layout::{insert_gap, remove_gap};
    use gx_formats::coli_relocation::relocation_sites;
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .collect();
    assert_eq!(paths.len(), 37);
    const GAP: usize = 0x1000;
    for path in paths {
        let name = path.display().to_string();
        let original = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let gapped = insert_gap(&original, HEADER_SIZE, GAP).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(gapped.len(), original.len() + GAP, "{name}");
        assert!(gapped[HEADER_SIZE..HEADER_SIZE + GAP].iter().all(|&b| b == 0), "{name}");

        let before = relocation_sites(&original).unwrap();
        let after = relocation_sites(&gapped).unwrap();
        assert_eq!(before.len(), after.len(), "{name}");
        for (old, new) in before.iter().zip(&after) {
            let moved = |value: usize| if value >= HEADER_SIZE { value + GAP } else { value };
            assert_eq!(new.offset, moved(old.offset), "{name}");
            assert_eq!(new.target as usize, moved(old.target as usize), "{name}");
        }
        // Every byte outside a relocation site is unchanged after the shift.
        let sites: std::collections::HashSet<usize> = before.iter().map(|s| s.offset).collect();
        for (offset, &byte) in original.iter().enumerate() {
            if sites.contains(&(offset & !3)) {
                continue;
            }
            let moved = if offset >= HEADER_SIZE { offset + GAP } else { offset };
            assert_eq!(gapped[moved], byte, "{name} byte {offset:#x}");
        }

        let restored = remove_gap(&gapped, HEADER_SIZE, GAP).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(restored, original, "{name}");
    }
}

#[test]
fn every_retail_track_graph_can_be_appended_and_repointed() {
    use gx_formats::coli_layout::append_track_graph;
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .collect();
    assert_eq!(paths.len(), 37);
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let compressed = std::fs::read(&path).unwrap();
        let original = lz::decompress(&compressed).unwrap();
        for scrub in [false, true] {
            let appended =
                append_track_graph(&original, scrub).unwrap_or_else(|e| panic!("{name} scrub={scrub}: {e}"));
            let reparsed = ColiFile::parse(&appended).unwrap();
            let before = ColiFile::parse(&original).unwrap();
            // Same nodes, same checkpoint planes, new location.
            assert_ne!(reparsed.header().track_nodes.ptr, before.header().track_nodes.ptr);
            assert_eq!(reparsed.header().track_nodes.count, before.header().track_nodes.count);
            assert_eq!(
                reparsed.checkpoint_plane_positions().unwrap(),
                before.checkpoint_plane_positions().unwrap(),
                "{name}"
            );
            assert_eq!(reparsed.track_length_value().unwrap(), before.track_length_value().unwrap());
            if scrub {
                // Moving only the node array while header +0x0c still points at
                // the old copy cannot be scrubbed.
                let nodes = gx_formats::coli_layout::track_graph_intervals(&original).unwrap()[0].clone();
                let error = gx_formats::coli_layout::relocate_intervals(&original, &[nodes], &[], true)
                    .unwrap_err()
                    .to_string();
                assert!(error.contains("cannot scrub"), "{name}: {error}");
            }
            if std::env::var_os("GX_PRINT_SIZES").is_some() {
                eprintln!(
                    "{name} scrub={scrub} {} -> {} bytes, lz {} (extent {})",
                    original.len(),
                    appended.len(),
                    lz::compress(&appended).len(),
                    compressed.len()
                );
            }
        }
    }
}

#[test]
fn course01_first_straight_curve_keyframe_reads_and_sets_in_place() {
    use gx_formats::coli_layout::{curve_keyframe, set_curve_keyframe_value};
    use gx_formats::coli_relocation::relocation_sites;
    let Some(files) = common::retail_files() else {
        return;
    };
    let original =
        lz::decompress(&std::fs::read(files.join("stage/COLI_COURSE01.lz")).unwrap()).unwrap();
    // Root segment of nodes 0..=30; translation-Y keyframe 3 (t = 5/3).
    let keyframe = curve_keyframe(&original, 5, 7, 3).unwrap();
    assert_eq!(keyframe.interpolation, 2);
    assert!((keyframe.time - 5.0 / 3.0).abs() < 1e-5);
    assert!((keyframe.value - 0.99186).abs() < 1e-3, "{}", keyframe.value);

    let raised = set_curve_keyframe_value(&original, 5, 7, 3, keyframe.value + 20.0).unwrap();
    assert_eq!(raised.len(), original.len());
    let differing: Vec<_> = (0..original.len()).filter(|&i| raised[i] != original[i]).collect();
    assert!(differing.iter().all(|&i| (keyframe.offset + 8..keyframe.offset + 12).contains(&i)));
    assert_eq!(relocation_sites(&raised).unwrap(), relocation_sites(&original).unwrap());
    assert_eq!(curve_keyframe(&raised, 5, 7, 3).unwrap().value, keyframe.value + 20.0);

    assert!(curve_keyframe(&original, 5, 9, 0).is_err());
    assert!(curve_keyframe(&original, 5, 7, 23).is_err());
    assert!(curve_keyframe(&original, 182, 7, 0).is_err());
    assert!(set_curve_keyframe_value(&original, 5, 7, 3, f32::NAN).is_err());
}

/// Re-encoding every retail collision polygon from its vertices reproduces
/// its plane and paired vectors: paired vector i is `n x edge_i` scaled by
/// `|(v1 - v0) x (v2 - v0)|` (triangles) or `|(v1 - v0) x (v3 - v0)|` (quads).
#[test]
fn retail_collision_polygons_reencode_from_their_vertices() {
    let Some(files) = common::retail_files() else {
        return;
    };
    fn close(a: &[f32], b: &[f32], scale: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 2e-3 * scale.max(1.0))
    }
    let (mut triangles, mut quads) = (0, 0);
    for path in common::walk(&files.join("stage"), ".lz") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("COLI_COURSE") {
            continue;
        }
        let data = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let file = ColiFile::parse(&data).unwrap();
        let record = gx_formats::collision::StaticCollisionRecord::parse_from_coli(
            &data,
            file.header().static_collider_meshes as usize,
        )
        .unwrap();
        let referenced = |grid: &gx_formats::collision::SpatialGrid2D| -> std::collections::BTreeSet<usize> {
            grid.layers.iter().flatten().flatten().map(|&i| i as usize).collect()
        };
        let (tri_refs, quad_refs) = (referenced(&record.grid_a), referenced(&record.grid_b));
        for tri in tri_refs.iter().map(|&i| &record.triangles[i]) {
            let [v0, v1, v2] = tri.vertices;
            let built = gx_formats::collision::TrianglePolygonRecord::from_vertices(v0, v1, v2)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let scale = tri.paired_vectors.iter().flatten().fold(1.0f32, |m, v| m.max(v.abs()));
            assert!(close(&built.normal, &tri.normal, 1.0), "{name}: triangle normal");
            assert!(close(built.paired_vectors.as_flattened(), tri.paired_vectors.as_flattened(), scale), "{name}: triangle paired vectors");
            triangles += 1;
        }
        for quad in quad_refs.iter().map(|&i| &record.quads[i]) {
            let [v0, v1, v2, v3] = quad.vertices;
            let built = gx_formats::collision::QuadPolygonRecord::from_vertices(v0, v1, v2, v3)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let scale = quad.paired_vectors.iter().flatten().fold(1.0f32, |m, v| m.max(v.abs()));
            assert!(close(&built.normal, &quad.normal, 1.0), "{name}: quad normal");
            assert!(close(built.paired_vectors.as_flattened(), quad.paired_vectors.as_flattened(), scale), "{name}: quad paired vectors");
            quads += 1;
        }
    }
    assert_eq!((triangles, quads), (14_771, 2_274));
}

#[test]
fn replacing_static_surfaces_keeps_course01_loadable() {
    use gx_formats::coli_layout::{SURFACE_DASH, SURFACE_RECOVER, SurfacePolygon, replace_static_surfaces};
    let Some(files) = common::retail_files() else {
        return;
    };
    let data = lz::decompress(&std::fs::read(files.join("stage/COLI_COURSE01.lz")).unwrap()).unwrap();
    let polygons = [
        SurfacePolygon { layer: SURFACE_DASH, vertices: vec![[-10.0, 600.0, 10.0], [-10.0, 600.0, -10.0], [10.0, 600.0, -10.0], [10.0, 600.0, 10.0]] },
        SurfacePolygon { layer: SURFACE_RECOVER, vertices: vec![[40.0, 600.0, 0.0], [40.0, 600.0, -50.0], [48.0, 600.0, -50.0]] },
    ];
    let out = replace_static_surfaces(&data, &polygons).unwrap();
    let file = ColiFile::parse(&out).unwrap();
    let record = gx_formats::collision::StaticCollisionRecord::parse_from_coli(&out, file.header().static_collider_meshes as usize).unwrap();
    let listed = |grid: &gx_formats::collision::SpatialGrid2D, layer: usize| -> std::collections::BTreeSet<i16> {
        grid.layers[layer].iter().flatten().copied().collect()
    };
    assert_eq!(listed(&record.grid_b, SURFACE_DASH), [0].into());
    assert_eq!(listed(&record.grid_a, SURFACE_RECOVER), [0].into());
    for layer in 0..14 {
        if layer != SURFACE_DASH {
            assert!(listed(&record.grid_b, layer).is_empty());
        }
        if layer != SURFACE_RECOVER {
            assert!(listed(&record.grid_a, layer).is_empty());
        }
    }
    // The untouched header data is byte-identical.
    assert_eq!(out[..0x1c], data[..0x1c]);
}

#[test]
fn dynamic_object_transforms_round_trip_on_course01() {
    use gx_formats::coli_layout::{dynamic_object_matrix, dynamic_objects, set_dynamic_object_transform};
    let Some(files) = common::retail_files() else {
        return;
    };
    let data = lz::decompress(&std::fs::read(files.join("stage/COLI_COURSE01.lz")).unwrap()).unwrap();
    let mut checked = 0;
    for object in dynamic_objects(&data).unwrap() {
        let Some(m) = dynamic_object_matrix(&data, object.index).unwrap() else {
            continue;
        };
        let scale: Vec<f32> = (0..3)
            .map(|k| {
                let at = object.offset + 0x20 + 4 * k;
                f32::from_be_bytes(data[at..at + 4].try_into().unwrap())
            })
            .collect();
        if scale.iter().any(|s| s.abs() < 1e-6) {
            continue;
        }
        let rotation: [[f32; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| m[r][c] / scale[c]));
        let out = set_dynamic_object_transform(&data, object.index, rotation, object.translation).unwrap();
        let angles = object.offset + 0x18..object.offset + 0x1e;
        let old: Vec<i32> = data[angles.clone()].chunks(2).map(|c| i16::from_be_bytes([c[0], c[1]]) as i32).collect();
        let new: Vec<i32> = out[angles].chunks(2).map(|c| i16::from_be_bytes([c[0], c[1]]) as i32).collect();
        // Equal up to one s16 step, or the same rotation at a gimbal pole.
        let again = dynamic_object_matrix(&out, object.index).unwrap().unwrap();
        for (a, b) in again.as_flattened().iter().zip(m.as_flattened()) {
            assert!((a - b).abs() <= 1e-3 * b.abs().max(1.0), "object {}: {old:?} -> {new:?}", object.index);
        }
        checked += 1;
    }
    assert!(checked > 100, "{checked}");
}

/// Retail tube courses put dash surfaces (layer 3) on their tube walls and
/// ceilings, not only on flat floor: the surface test works at any
/// orientation, so generated pads may follow a tube wall.
#[test]
fn retail_tube_courses_have_dash_surfaces_on_their_walls() {
    let Some(files) = common::retail_files() else { return };
    // (course, dash polygons not facing up at least)
    for (course, walls) in [(13u8, 40usize), (15, 20), (33, 20)] {
        let path = files.join(format!("stage/COLI_COURSE{course:02}.lz"));
        let data = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let file = ColiFile::parse(&data).unwrap();
        let record = gx_formats::collision::StaticCollisionRecord::parse_from_coli(&data, file.header().static_collider_meshes as usize).unwrap();
        let layer = gx_formats::coli_layout::SURFACE_DASH;
        let tris: std::collections::BTreeSet<usize> = record.grid_a.layers[layer].iter().flatten().map(|&i| i as usize).collect();
        let quads: std::collections::BTreeSet<usize> = record.grid_b.layers[layer].iter().flatten().map(|&i| i as usize).collect();
        let off_up = tris.iter().map(|&i| record.triangles[i].normal).chain(quads.iter().map(|&i| record.quads[i].normal)).filter(|n| n[1] <= 0.9).count();
        assert!(off_up >= walls, "course {course}: {off_up} dash polygons off the floor");
    }
}

/// Milestone 4 exact import: every retail track graph decodes into the
/// tree model, writes back through the tree writer (relocation inventory
/// verified inside), and decodes to the same model; checkpoint planes, track
/// length and header bounds are unchanged.
#[test]
fn every_retail_track_graph_round_trips_through_the_tree_model() {
    use gx_formats::coli_layout::{read_track_graph, write_track_graph};
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .collect();
    assert_eq!(paths.len(), 37);
    let (mut branched, mut multi) = (0, 0);
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let original = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let graph = read_track_graph(&original).unwrap_or_else(|e| panic!("{name}: {e}"));
        let written = write_track_graph(&original, &graph, false).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = read_track_graph(&written).unwrap();
        assert_eq!(again, graph, "{name}");
        let (before, after) = (ColiFile::parse(&original).unwrap(), ColiFile::parse(&written).unwrap());
        assert_eq!(after.checkpoint_plane_positions().unwrap(), before.checkpoint_plane_positions().unwrap(), "{name}");
        assert_eq!(after.track_length_value().unwrap(), before.track_length_value().unwrap());
        assert_eq!(written[0xc0..0xd0], original[0xc0..0xd0], "{name}: bounds kept");
        fn has_branch(s: &gx_formats::coli_layout::TrackSegment) -> bool {
            s.children.len() > 1 || s.children.iter().any(has_branch)
        }
        branched += usize::from(graph.roots.iter().any(has_branch));
        multi += usize::from(graph.nodes.iter().any(|n| n.checkpoints.len() > 1));
    }
    eprintln!("courses with branching segment trees: {branched}; with multi-checkpoint nodes: {multi}");
    assert!(branched > 10 && multi > 10);
}

/// Fog over time is written in the retail curves' units: seconds, and
/// colours from 0 to 1 (the game multiplies by 255 into a byte).
#[test]
fn fog_curves_are_in_the_units_of_the_retail_ones() {
    use gx_formats::coli_layout::{FogCurveKey, set_fog_curves};
    let Some(files) = common::retail_files() else { return };
    let bytes = lz::decompress(&std::fs::read(files.join("stage/COLI_COURSE09.lz")).unwrap()).unwrap();
    let word = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    let read = |b: &[u8]| -> Vec<Vec<(f32, f32)>> {
        let table = word(b, 0x80) as usize;
        let keys = |c: usize| (word(b, table + 8 * c) as usize, word(b, table + 8 * c + 4) as usize);
        (0..6).map(|c| (0..keys(c).0).map(|k| (f32::from_bits(word(b, keys(c).1 + 20 * k + 4)), f32::from_bits(word(b, keys(c).1 + 20 * k + 8)))).collect()).collect()
    };
    let retail = read(&bytes);
    assert!((2..5).all(|c| (0.0..=1.0).contains(&retail[c][0].1)) && retail[5][0].1 == 0.0);
    let key = |frame, red| FogCurveKey { frame, start: 100.0, end: 900.0, color: [red, 0, 51] };
    let out = read(&set_fog_curves(&bytes, 4, &[key(120.0, 255), key(0.0, 0), key(120.0, 9)]).unwrap());
    assert_eq!(out[2], [(0.0, 0.0), (2.0, 1.0)]);
    assert_eq!((out[1][1], out[4][0].1, out[5][0].1), ((2.0, 900.0), 0.2, 0.0));
}

/// An appended animated object is laid out as the retail ones are: no matrix
/// record (the game would draw with it and not move the object), keys in
/// order and in seconds, and a see-through channel only when it is used.
#[test]
fn an_appended_animation_is_laid_out_as_retail_ones() {
    use gx_formats::coli_layout::{NewObject, ObjectAnimBlock, ObjectAnimKey, append_objects, dynamic_object_matrix, dynamic_objects};
    let Some(files) = common::retail_files() else { return };
    let bytes = lz::decompress(&std::fs::read(files.join("stage/COLI_COURSE01.lz")).unwrap()).unwrap();
    let word = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    let float = |b: &[u8], at: usize| f32::from_bits(word(b, at));
    let retail = dynamic_objects(&bytes).unwrap();
    let animated: Vec<_> = retail.iter().filter(|o| word(&bytes, o.offset + 0x30) != 0).collect();
    assert!(!animated.is_empty());
    for o in &animated {
        assert_eq!(dynamic_object_matrix(&bytes, o.index).unwrap(), None);
    }
    let key = |frame, y, opacity| ObjectAnimKey { frame, pos: [0.0, y, 0.0], rot_deg: [0.0; 3], scale: [1.0; 3], opacity };
    let object = |keyframes| NewObject {
        flags: 0xe3,
        field_04: u32::MAX,
        model: "GXF_TEST".into(),
        translation: [0.0; 3],
        angles: [0; 3],
        scale: [1.0; 3],
        block_34: None,
        anim: Some(ObjectAnimBlock { start: 0.0, end: 120.0, no_repeat: false, trigger_mask: 0, keyframes }),
        raw_anim: None,
    };
    let out = append_objects(&bytes, &[object(vec![key(120.0, 5.0, 1.0), key(0.0, 0.0, 1.0)]), object(vec![key(0.0, 0.0, 0.25)])]).unwrap();
    let after = dynamic_objects(&out).unwrap();
    let anim = |k: usize| word(&out, after[retail.len() + k].offset + 0x30) as usize;
    assert_eq!(dynamic_object_matrix(&out, retail.len()).unwrap(), None);
    let a = anim(0);
    assert_eq!((float(&out, a), float(&out, a + 4)), (0.0, 120.0));
    let y = a + 0x1c + 7 * 0x18;
    assert_eq!(word(&out, y + 0x10), 2);
    let keys = word(&out, y + 0x14) as usize;
    let read: Vec<_> = (0..2).map(|k| (float(&out, keys + 20 * k + 4), float(&out, keys + 20 * k + 8))).collect();
    assert_eq!(read, [(0.0, 0.0), (2.0, 5.0)]);
    let see_through = |a: usize| word(&out, a + 0x1c + 10 * 0x18 + 0x14) as usize;
    assert_eq!(see_through(a), 0);
    assert_eq!(float(&out, see_through(anim(1)) + 8), 0.75);
}

/// Every retail COLI takes new dynamic objects: the loader's relocation walk
/// accepts the result, every old object keeps its fields, models and
/// matrix, and the new ones read back with their model and a matrix equal to
/// `Rz·Ry·Rx·scale` plus the translation.
#[test]
fn every_retail_coli_takes_appended_objects() {
    use gx_formats::coli_layout::{NewObject, append_objects, dynamic_object_matrix, dynamic_objects, object_block_34};
    let Some(files) = common::retail_files() else { return };
    let mut checked = 0;
    for path in common::walk(&files.join("stage"), ".lz") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("COLI_COURSE") {
            continue;
        }
        let bytes = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let before = dynamic_objects(&bytes).unwrap().len();
        let objects = [
            NewObject { flags: 3, field_04: u32::MAX, model: "GXF_TEST_A".into(), translation: [10.0, 20.0, 30.0], angles: [0, 16384, 0], scale: [2.0, 2.0, 2.0], block_34: None, anim: None, raw_anim: None },
            NewObject { flags: 1, field_04: u32::MAX, model: "GXF_TEST_B".into(), translation: [-5.0, 0.0, 7.5], angles: [0, 0, 0], scale: [1.0, 1.0, 1.0], block_34: Some([Some([0, 0, 0, 0, 0x40, 0x40, 0, 0]), None, Some([1; 8]), None]), anim: None, raw_anim: None },
        ];
        let out = append_objects(&bytes, &objects).unwrap_or_else(|e| panic!("{name}: {e}"));
        let after = dynamic_objects(&out).unwrap();
        assert_eq!(after.len(), before + 2, "{name}");
        assert_eq!(after[before].models, ["GXF_TEST_A"]);
        let m = dynamic_object_matrix(&out, before).unwrap().unwrap();
        // Ry(90°)·2: x maps to −z.
        assert!((m[0][2] - 2.0).abs() < 1e-4 && (m[2][0] + 2.0).abs() < 1e-4 && m[0][3] == 10.0 && m[2][3] == 30.0, "{name} {m:?}");
        assert_eq!(object_block_34(&out, before).unwrap(), None, "{name}");
        assert_eq!(object_block_34(&out, before + 1).unwrap(), objects[1].block_34, "{name}");
        // Retail: flag 0x2000 comes with a block, and a block reads back.
        for object in dynamic_objects(&bytes).unwrap() {
            let block = object_block_34(&bytes, object.index).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(object.flags & 0x2000 == 0 || block.is_some(), "{name} object {}", object.index);
        }
        checked += 1;
    }
    assert_eq!(checked, 37);
}

/// Every object of every retail course can be taken into another course file
/// with all its fields: its place, block and motion read back as they were.
#[test]
fn every_retail_object_is_carried_with_its_fields_and_motion() {
    use gx_formats::coli_layout::{append_objects, dynamic_objects, object_as_new};
    let Some(files) = common::retail_files() else { return };
    let (mut objects, mut moving) = (0, 0);
    for path in common::walk(&files.join("stage"), ".lz") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("COLI_COURSE") {
            continue;
        }
        let bytes = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let count = dynamic_objects(&bytes).unwrap().len();
        // (Some are kept at size zero until they appear: those cannot be added.)
        let taken: Vec<_> = (0..count)
            .step_by(7)
            .map(|i| object_as_new(&bytes, i).unwrap_or_else(|e| panic!("{name} object {i}: {e}")))
            .filter(|o| !o.model.is_empty() && o.scale.iter().all(|&s| s > 0.0))
            .collect();
        let out = append_objects(&bytes, &taken).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (i, object) in taken.iter().enumerate() {
            assert_eq!(&object_as_new(&out, count + i).unwrap(), object, "{name}");
            moving += usize::from(object.raw_anim.is_some());
        }
        objects += taken.len();
    }
    assert!(objects > 1500 && moving > 100, "{objects} objects, {moving} moving");
}
