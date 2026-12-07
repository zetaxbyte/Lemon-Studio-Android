// SPDX-License-Identifier: GPL-3.0-or-later
//! The Android pixel transfer and frame cadence also run on the host for regression checks.

#[path = "../src/frame.rs"]
mod frame;
#[path = "../src/pixels.rs"]
mod pixels;

use std::mem::MaybeUninit;

use frame::{Cadence, FRAME_NS};
use pixels::{Region, copy_rgba};

fn bytes(buffer: &[MaybeUninit<u8>]) -> Vec<u8> {
    // SAFETY: every test initializes its entire destination with a sentinel before copying into it.
    buffer.iter().map(|byte| unsafe { byte.assume_init() }).collect()
}

#[test]
fn rgba_channels_and_alpha_survive_a_full_upload() {
    let source = [200, 17, 3, 255, 4, 80, 190, 200, 20, 30, 40, 100, 1, 2, 3, 255];
    let mut output = [MaybeUninit::new(0); 16];
    assert_eq!(copy_rgba(&source, 2, 2, &mut output, 2, Region::from_xywh(0, 0, 2, 2).unwrap()).unwrap(), 16);
    assert_eq!(bytes(&output), source);
}

#[test]
fn partial_upload_preserves_other_pixels_and_native_row_padding() {
    let source: Vec<u8> = (0..48).collect();
    let mut output = [MaybeUninit::new(0xee); 80];
    let region = Region::from_xywh(1, 1, 1, 2).unwrap();
    assert_eq!(copy_rgba(&source, 3, 4, &mut output, 5, region).unwrap(), 8);
    let output = bytes(&output);
    for y in 0..4 {
        for x in 0..5 {
            let pixel = &output[(y * 5 + x) * 4..(y * 5 + x + 1) * 4];
            if x == 1 && (1..3).contains(&y) {
                assert_eq!(pixel, &source[(y * 3 + x) * 4..(y * 3 + x + 1) * 4]);
            } else {
                assert_eq!(pixel, [0xee; 4]);
            }
        }
    }
}

#[test]
fn expanded_android_damage_is_refreshed_from_the_complete_canvas() {
    let requested = Region::from_xywh(1, 1, 1, 1).unwrap();
    let returned = requested.union(Region { left: -5, top: -2, right: 20, bottom: 20 });
    let source: Vec<u8> = (0..48).collect();
    let mut output = [MaybeUninit::new(0xff); 48];
    assert_eq!(copy_rgba(&source, 3, 4, &mut output, 3, returned).unwrap(), 48);
    assert_eq!(bytes(&output), source);
}

#[test]
fn upload_includes_the_pixels_moved_by_a_scroll() {
    let exposed = Region::from_xywh(0, 0, 3, 1).unwrap();
    let moved = Region::from_xywh(0, 1, 3, 3).unwrap();
    let source: Vec<u8> = (0..48).collect();
    let mut output = [MaybeUninit::new(0xff); 48];
    copy_rgba(&source, 3, 4, &mut output, 3, exposed.union(moved)).unwrap();
    assert_eq!(bytes(&output), source);
}

#[test]
fn invalid_buffer_dimensions_are_rejected_before_any_write() {
    let region = Region::from_xywh(0, 0, 2, 2).unwrap();
    let mut output = [MaybeUninit::new(0xee); 16];
    for (source, stride) in [(&[0_u8; 15][..], 2), (&[0_u8; 16][..], 1), (&[0_u8; 16][..], 3)] {
        assert!(copy_rgba(source, 2, 2, &mut output, stride, region).is_err());
        assert_eq!(bytes(&output), [0xee; 16]);
    }
}

#[test]
fn sixty_hz_rounding_never_skips_every_other_frame() {
    let mut cadence = Cadence::default();
    for frame in 0..600 {
        assert!(cadence.due(frame * 1_000_000_000 / 60));
    }
}

#[test]
fn faster_displays_keep_sixty_frames_per_second() {
    for hz in [90, 120, 144] {
        let mut cadence = Cadence::default();
        let rendered = (0..hz * 10).filter(|frame| cadence.due(frame * 1_000_000_000 / hz)).count();
        assert_eq!(rendered, 600, "{hz} Hz display");
    }
}

#[test]
fn rendering_cost_uses_the_existing_frame_budget() {
    let mut cadence = Cadence::default();
    assert!(cadence.due(0));
    // Rendering took 6 ms. The next slot is still at 16.67 ms, not 22.67 ms.
    assert!(!cadence.due(6_000_000));
    assert_eq!(cadence.next(), FRAME_NS);
    assert!(cadence.due(FRAME_NS));
}

#[test]
fn a_stall_skips_missed_frames_without_a_catchup_burst() {
    let mut cadence = Cadence::default();
    assert!(cadence.due(0));
    assert!(cadence.due(2_000_000_000));
    assert!(!cadence.due(2_000_000_000));
    assert!(cadence.next() > 2_000_000_000);
    cadence.reset();
    assert!(cadence.due(2_000_000_001));
}
