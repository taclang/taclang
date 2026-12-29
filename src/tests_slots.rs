//! A frame's slots (`compile::Slots`): read and written by index as a `Vec<Val>` of `Val::None`, but made in pages at
//! their first write. The reason: a form's frame holds a region for every call site of every shared body below it, so
//! the largest rule of a big set of texts has tens of millions of slots, too many to make and drop at each evaluation.

use super::compile::{Slots, Val, NEAR_PAGES, SLOT_PAGE};

#[test]
fn a_slot_reads_none_until_it_is_written() {
    let mut s = Slots::new(1000);
    assert_eq!(s.len(), 1000);
    assert!(!s.is_empty());
    assert_eq!(s[0], Val::None);
    assert_eq!(s[999], Val::None);
    s[700] = Val::Num(5);
    assert_eq!(s[700], Val::Num(5));
    // its neighbours in the page and the slots of pages never written read none
    assert_eq!(s[701], Val::None);
    assert_eq!(s[699], Val::None);
    assert_eq!(s[10], Val::None);
    s[700] = Val::None;
    assert_eq!(s[700], Val::None);
}

#[test]
fn a_large_frame_makes_only_the_pages_it_writes() {
    let mut s = Slots::new(25_000_000);
    assert_eq!(s.pages(), 0);
    s[3] = Val::Bool(true);
    s[24_999_999] = Val::Num(1);
    s[SLOT_PAGE - 1] = Val::Num(2);
    assert_eq!(s.pages(), 2, "two pages: slot 3 and slot 63 share one");
    assert_eq!(s[3], Val::Bool(true));
    assert_eq!(s[24_999_999], Val::Num(1));
    assert_eq!(s[12_345_678], Val::None);
    // a read makes no page
    let _ = &s[20_000_000];
    assert_eq!(s.pages(), 2);
}

// A frame of 10,400 million slots: a page list up to the farthest page written would have some 160 million entries; a
// far write must make its page and nothing that grows with the page's number.
#[test]
fn a_far_write_makes_its_page_and_no_list_up_to_it() {
    let n: usize = 10_400_000_000;
    let border = NEAR_PAGES * SLOT_PAGE; // the first slot of the first far page
    let mut s = Slots::new(n);
    assert_eq!(s.len(), n);
    assert_eq!(s[n - 1], Val::None);
    assert_eq!(s[border], Val::None);
    s[n - 1] = Val::Num(4);
    s[border] = Val::Num(3);
    assert_eq!(s.near_len(), 0, "a far write lengthens no list");
    assert_eq!(s.pages(), 2);
    s[0] = Val::Num(1);
    assert_eq!(s.near_len(), 1);
    s[border - 1] = Val::Num(2);
    assert_eq!(s.near_len(), NEAR_PAGES);
    assert_eq!(s.pages(), 4, "one page for each of the four slots written");
    assert_eq!(s[0], Val::Num(1));
    assert_eq!(s[border - 1], Val::Num(2));
    assert_eq!(s[border], Val::Num(3));
    assert_eq!(s[n - 1], Val::Num(4));
    // unwritten slots read none: in a written page, and in far pages never written, which a read does not make
    assert_eq!(s[border + 1], Val::None);
    assert_eq!(s[n - 2], Val::None);
    assert_eq!(s[border + SLOT_PAGE], Val::None);
    assert_eq!(s[n / 2], Val::None);
    assert_eq!(s.pages(), 4);
}

#[test]
#[should_panic]
fn a_read_past_the_end_fails_as_a_vec_did() {
    let s = Slots::new(10);
    let _ = &s[10];
}

#[test]
#[should_panic]
fn a_write_past_the_end_fails_as_a_vec_did() {
    let mut s = Slots::new(10);
    s[10] = Val::Num(1);
}
