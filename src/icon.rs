//! Runtime taskbar, window, and system tray icon helpers backed by
//! `icon_bitmap`.

pub use crate::icon_bitmap::generate_icon_rgba;

pub fn create_window_icon() -> Option<tao::window::Icon> {
    let size = 64;
    let rgba = generate_icon_rgba(size);
    tao::window::Icon::from_rgba(rgba, size, size).ok()
}

#[cfg(windows)]
pub fn create_taskbar_icon() -> Option<tao::window::Icon> {
    let size = 128;
    let rgba = generate_icon_rgba(size);
    tao::window::Icon::from_rgba(rgba, size, size).ok()
}

pub fn create_tray_icon() -> Result<tray_icon::Icon, tray_icon::BadIcon> {
    let size = 32;
    let rgba = generate_icon_rgba(size);
    tray_icon::Icon::from_rgba(rgba, size, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon_bitmap::encode_ico;

    #[test]
    fn generates_expected_rgba_length() {
        let rgba = generate_icon_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);

        let rgba64 = generate_icon_rgba(64);
        assert_eq!(rgba64.len(), 64 * 64 * 4);
    }

    #[test]
    fn corners_are_transparent_center_is_white_disc_is_red() {
        let size = 64u32;
        let rgba = generate_icon_rgba(size);

        // Top-left corner (0, 0) must be fully transparent.
        assert_eq!(rgba[3], 0);

        // Center pixel (32, 32) lies inside the white play triangle.
        let center_idx = ((32 * size + 32) * 4) as usize;
        assert_eq!(rgba[center_idx], 255);
        assert_eq!(rgba[center_idx + 1], 255);
        assert_eq!(rgba[center_idx + 2], 255);
        assert_eq!(rgba[center_idx + 3], 255);

        // Outer red band near (32, 8) -> ny ~ -0.75 (between ring_outer 0.62 and outer_radius 0.94)
        let red_idx = ((8 * size + 32) * 4) as usize;
        assert!(rgba[red_idx] > 220, "expected red channel > 220");
        assert!(rgba[red_idx + 1] < 40, "expected green channel < 40");
        assert_eq!(rgba[red_idx + 3], 255, "expected opaque pixel on red disc");
    }

    #[test]
    fn tray_icon_constructs_cleanly() {
        assert!(create_tray_icon().is_ok());
    }

    #[test]
    fn encodes_valid_multi_resolution_ico() {
        let ico = encode_ico(&[16, 32, 256]);
        assert!(ico.len() > 6 + 3 * 16);
        // ICONDIR header: reserved=0, type=1, count=3
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 3, 0]);
        // First entry: 16x16
        assert_eq!(ico[6], 16);
        assert_eq!(ico[7], 16);
        // Third entry: 256x256 is encoded as 0x00 in ICONDIRENTRY
        let third_entry = 6 + 2 * 16;
        assert_eq!(ico[third_entry], 0);
        assert_eq!(ico[third_entry + 1], 0);
    }
}
