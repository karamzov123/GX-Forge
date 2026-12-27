use gx_formats::coli::SurfaceAttributeArea;

fn record(
    start: f32,
    end: f32,
    lateral_start: f32,
    lateral_end: f32,
    surface_type: u8,
    branch: u8,
) -> SurfaceAttributeArea {
    let mut raw = [0_u8; SurfaceAttributeArea::SIZE];
    raw[0..4].copy_from_slice(&start.to_be_bytes());
    raw[4..8].copy_from_slice(&end.to_be_bytes());
    raw[8..12].copy_from_slice(&lateral_start.to_be_bytes());
    raw[12..16].copy_from_slice(&lateral_end.to_be_bytes());
    raw[16] = surface_type;
    raw[17] = branch;
    SurfaceAttributeArea::from_raw(raw)
}

#[test]
fn decodes_ai_surface_area_fields_and_sentinel() {
    let area = record(12.5, 37.25, -4.0, 8.0, 3, 1);
    assert_eq!(area.start_distance(), 12.5);
    assert_eq!(area.end_distance(), 37.25);
    assert_eq!(area.lateral_start(), -4.0);
    assert_eq!(area.lateral_end(), 8.0);
    assert_eq!(area.surface_type(), 3);
    assert_eq!(area.branch(), 1);
    assert!(!area.is_sentinel());

    assert!(record(0.0, -1.0, 0.0, 0.0, 0, 0).is_sentinel());
    assert!(record(0.0, -4.0, 0.0, 0.0, 0, 0).is_sentinel());
}
