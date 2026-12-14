//! The markdown preview laid out through real CoreText off screen: a text zoom re-measures
//! blocks that left the screen, so the scrollbar and a jump to a heading use the new heights.

use std::fmt::Write as _;

use gpui::{AppContext, HeadlessAppContext, px, size};

use crate::files::markdown::MarkdownPreview;
use crate::tests::support::{document, headless_app};

const BLOCKS: usize = 2_000;

#[test]
fn a_text_zoom_remeasures_blocks_that_left_the_screen() {
    let mut cx = headless_app();
    let mut text = String::new();
    for index in 0..BLOCKS {
        writeln!(text, "Paragraph {index}.\n").unwrap();
    }
    let document = document(&text);
    let handle = cx
        .open_window(size(px(600.), px(600.)), |_, cx| {
            cx.new(|cx| MarkdownPreview::new(document, None, cx))
        })
        .unwrap();
    let view = cx.update(|cx| handle.entity(cx).unwrap());
    let draw = |cx: &mut HeadlessAppContext| {
        cx.run_until_parked();
        cx.capture_screenshot(handle.into()).unwrap();
    };
    draw(&mut cx);
    draw(&mut cx);
    let block_height =
        |cx: &mut HeadlessAppContext, block| cx.update(|cx| view.read(cx).block_height(block));
    let last_measured = (0..BLOCKS)
        .take_while(|&block| block_height(&mut cx, block).is_some())
        .last()
        .unwrap();
    let before = block_height(&mut cx, last_measured).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.set_rem_size(px(32.));
        cx.refresh_windows();
    })
    .unwrap();
    draw(&mut cx);
    assert_ne!(
        block_height(&mut cx, last_measured),
        Some(before),
        "block {last_measured} kept its height from before the zoom"
    );
}
