#[test]
fn windows_icon_includes_small_and_large_square_images() {
    let icon = include_bytes!("../assets/store-code.ico");
    assert_eq!(icon[..4], [0, 0, 1, 0]);
    let count = u16::from_le_bytes([icon[4], icon[5]]) as usize;
    let (entries, _) = icon[6..6 + count * 16].as_chunks::<16>();

    // ICO stores 256 pixels as a zero in the width and height bytes.
    for size in [
        16, 20, 24, 28, 32, 36, 40, 48, 56, 60, 64, 72, 80, 96, 128, 0,
    ] {
        assert!(entries.iter().any(|entry| entry[..2] == [size, size]));
    }
}
