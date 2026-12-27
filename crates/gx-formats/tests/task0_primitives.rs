use gx_formats::{
    Error,
    bin::{Reader, Writer},
};

#[test]
fn reader_writer_support_alignment_seek_signed_and_pointer_patch() {
    let mut w = Writer::new();
    w.bytes(&[1, 2, 3]);
    w.align(4).unwrap();
    let pointer = w.reserve(4).unwrap();
    w.bytes(&[9, 8]);
    w.patch_u32(pointer, 0x1234_5678).unwrap();
    assert_eq!(w.into_inner(), [1, 2, 3, 0, 0x12, 0x34, 0x56, 0x78, 9, 8]);

    let data = [0, 0, 0, 0xff, 0xff, 0xff, 0xfe];
    let mut r = Reader::new(&data);
    r.seek(3).unwrap();
    assert!(matches!(r.i32("signed"), Ok(-2)));
    assert_eq!(r.remaining(), 0);
    let mut signed = Reader::new(&[0x80, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01]);
    assert_eq!(signed.i8("i8").unwrap(), i8::MIN);
    assert_eq!(signed.i16("i16").unwrap(), i16::MIN);
    assert_eq!(signed.i32("i32").unwrap(), 1);
}

#[test]
fn invalid_alignment_and_patch_are_errors() {
    let mut r = Reader::new(&[0; 4]);
    assert!(r.align(3).is_err());
    let mut w = Writer::new();
    assert!(w.patch_u32(0, 1).is_err());
}

#[test]
fn context_error_names_structure_path() {
    let error = Error::OutOfBounds {
        what: "field",
        offset: 0,
        len: 4,
        size: 1,
    }
    .context("COLI_COURSE.header.track_nodes");
    assert!(error.to_string().contains("COLI_COURSE.header.track_nodes"));
}
