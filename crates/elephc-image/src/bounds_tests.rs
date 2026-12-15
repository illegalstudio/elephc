//! Purpose:
//! Regression tests for the allocation and loop bounds of the image bridge.
//!
//! Called from:
//! - `cargo test -p elephc-image` through Rust's test harness.
//!
//! Key details:
//! - Each test would loop for the lifetime of the universe or abort the process without the
//!   clipping and size checks, so completion itself proves the bound; results are asserted
//!   on top to prove the clipped drawing still paints the visible pixels.

use crate::draw::{
    elephc_img_filled_ellipse, elephc_img_filled_rectangle, elephc_img_line,
    elephc_img_set_thickness,
};
use crate::gd::{elephc_img_color_at, elephc_img_create_truecolor, elephc_img_destroy};
use crate::transform::{elephc_img_copy, elephc_img_scale};
use crate::try_new_rgba;
use image::Rgba;

const WHITE: i64 = 0x00ff_ffff;
/// Extreme C-int coordinates, the widest values php's gd binding passes on.
const MIN: i64 = i32::MIN as i64;
const MAX: i64 = i32::MAX as i64;

/// A rectangle whose corners sit far outside the image still fills every visible pixel
/// without iterating over the whole requested range.
#[test]
fn filled_rectangle_with_huge_corners_is_clipped() {
    let handle = elephc_img_create_truecolor(16, 16);
    elephc_img_filled_rectangle(handle, MIN, MIN, MAX, MAX, WHITE);
    assert_eq!(elephc_img_color_at(handle, 0, 0), WHITE);
    assert_eq!(elephc_img_color_at(handle, 15, 15), WHITE);
    elephc_img_destroy(handle);
}

/// Coordinates wrap to a C int exactly like php's gd binding, so `2^32 + 1` draws at `1`.
#[test]
fn coordinates_wrap_to_c_int_like_php() {
    let handle = elephc_img_create_truecolor(10, 10);
    let big = (1i64 << 32) + 1;
    elephc_img_line(handle, big, big, big + 7, big, WHITE);
    assert_eq!(elephc_img_color_at(handle, 3, 1), WHITE);
    assert_eq!(elephc_img_color_at(handle, 1, 1), WHITE);
    elephc_img_destroy(handle);
}

/// A line between two points far outside the image is clipped and still crosses it.
#[test]
fn line_with_huge_endpoints_is_clipped() {
    let handle = elephc_img_create_truecolor(16, 16);
    elephc_img_line(handle, MIN, MIN, MAX, MAX, WHITE);
    assert_eq!(elephc_img_color_at(handle, 8, 8), WHITE);
    elephc_img_destroy(handle);
}

/// A line that misses the image entirely draws nothing and returns at once.
#[test]
fn line_far_outside_the_image_is_discarded() {
    let handle = elephc_img_create_truecolor(16, 16);
    elephc_img_line(handle, MAX, 0, MAX - 5, MAX, WHITE);
    assert_eq!(elephc_img_color_at(handle, 8, 8), 0);
    elephc_img_destroy(handle);
}

/// A brush thickness larger than the image costs the image area, not thickness squared.
#[test]
fn huge_thickness_is_clipped_to_the_image() {
    let handle = elephc_img_create_truecolor(16, 16);
    elephc_img_set_thickness(handle, MAX);
    elephc_img_line(handle, 2, 2, 3, 2, WHITE);
    assert_eq!(elephc_img_color_at(handle, 15, 15), WHITE);
    elephc_img_destroy(handle);
}

/// A filled ellipse whose radius dwarfs the image paints it without walking the radius.
#[test]
fn filled_ellipse_with_huge_radius_is_clipped() {
    let handle = elephc_img_create_truecolor(16, 16);
    elephc_img_filled_ellipse(handle, 8, 8, MAX, MAX, WHITE);
    assert_eq!(elephc_img_color_at(handle, 0, 0), WHITE);
    elephc_img_destroy(handle);
}

/// Pixel counts past php's libgd INT_MAX product are refused instead of sized by the caller.
#[test]
fn oversized_images_are_refused() {
    assert!(try_new_rgba(46_341, 46_341, Rgba([0, 0, 0, 0])).is_none());
    assert_eq!(elephc_img_create_truecolor(46_341, 46_341), -1);
    assert_eq!(elephc_img_create_truecolor(i64::MAX, 2), -1);
}

/// Copying a source region of an absurd size stages only what can land in the destination.
#[test]
fn copy_with_huge_region_stages_only_the_visible_part() {
    let src = elephc_img_create_truecolor(8, 8);
    let dst = elephc_img_create_truecolor(8, 8);
    let pack = |hi: i64, lo: i64| (hi << 32) | (lo & 0xffff_ffff);
    let huge = i64::from(i32::MAX);
    assert_eq!(
        elephc_img_copy(dst, src, pack(0, 0), pack(0, 0), pack(huge, huge)),
        0
    );
    assert_eq!(
        elephc_img_copy(dst, src, pack(-1_000, -1_000), pack(0, 0), pack(huge, huge)),
        0
    );
    elephc_img_destroy(src);
    elephc_img_destroy(dst);
}

/// A scale whose target size cannot be allocated fails with the sentinel instead of aborting.
#[test]
fn scale_to_an_impossible_size_fails_cleanly() {
    let src = elephc_img_create_truecolor(8, 8);
    assert_eq!(elephc_img_scale(src, 1 << 40, 1, 0), -1);
    assert_eq!(elephc_img_scale(src, 100_000, 100_000, 0), -1);
    elephc_img_destroy(src);
}
