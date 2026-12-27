//! Small deterministic property harness: every parser must turn arbitrary
//! bytes into a value or an error, never a panic.
use gx_formats::{
    coli::Header,
    disc::parse_fst,
    line::{Region, crypt},
    lz,
};
use proptest::prelude::*;

proptest! {
    #[test]
    fn arbitrary_bytes_do_not_panic(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
        let _ = lz::decompress(&bytes);
        let _ = parse_fst(&bytes);
        let _ = Header::from_bytes(&bytes);
        let _ = crypt(&bytes, Region::Int);
        let _ = crypt(&bytes, Region::Jpn);
        let _ = gx_formats::gma::File::parse(&bytes);
        let _ = gx_formats::gcmf::GcmfModel::parse(&bytes);
        let _ = gx_formats::track_segment::TrackSegmentNode::parse(&bytes);
        let _ = gx_formats::track_segment::CurveConfig::parse(&bytes);
        let _ = gx_formats::track_segment::Keyframe::parse(&bytes);
        let _ = gx_formats::collision::TrianglePolygonRecord::parse(&bytes);
        let _ = gx_formats::collision::QuadPolygonRecord::parse(&bytes);
        let _ = gx_formats::collision::BoundingSphere::parse(&bytes);
        let _ = gx_formats::collision::StaticCollisionRecord::parse_from_coli(&bytes, 0);
        let _ = gx_formats::coli_relocation::relocation_sites(&bytes);
        let _ = gx_formats::stage_tpl::File::parse(&bytes);
        let _ = gx_formats::gcmf::triangles(&bytes);
        let _ = gx_formats::gcmf::submesh_base_textures(&bytes);
        if let Ok(file) = gx_formats::stage_tpl::File::parse(&bytes) {
            let _ = gx_formats::stage_tpl::average_color(&file, 0);
        }
        let _ = gx_formats::stage_tpl::import_textures(&bytes, &bytes, &[0, 1]);
        let _ = gx_formats::texture::decode_png(&bytes);
        let _ = gx_formats::glb::parse_glb(&bytes);
        for submesh in 0..2 {
            let _ = gx_formats::gcmf::decode_strips(&bytes, submesh);
            let _ = gx_formats::gcmf::retexture_submesh(&bytes, submesh, 0, 1);
        }
        for submesh in 0..3 {
            let _ = gx_formats::gcmf::SourceMaterial::from_model(&bytes, submesh);
        }
    }

    #[test]
    fn malformed_lz_sizes_are_rejected(size in 1u32..=u32::MAX) {
        let mut bytes = vec![0; 8];
        bytes[4..].copy_from_slice(&size.to_le_bytes());
        prop_assert!(lz::decompress(&bytes).is_err());
    }
}
