//! The margin, border and padding of non-atomic inline elements take space at the two ends of
//! the element and are painted as its box, and a preserved tab advances to its tab stop.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::BoundingRect;
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;

fn harness(body: &str) -> Harness {
    Harness::from_html(&format!(
        "<html><body style='margin:0; font:16px monospace; background:#fff'>{body}</body></html>"
    ))
}

fn rects(harness: &Harness, selector: &str) -> Vec<BoundingRect> {
    let node = harness.node(selector);
    harness.base().node_client_rects(node)
}

fn rect(harness: &Harness, selector: &str) -> BoundingRect {
    let rects = rects(harness, selector);
    assert_eq!(rects.len(), 1, "{selector}: {rects:?}");
    rects[0]
}

/// The text the inline layout of `selector` was built from.
fn layout_text(harness: &Harness, selector: &str) -> String {
    let node = harness.node(selector);
    let doc = harness.base();
    let element = doc.get_node(node).unwrap().element_data().unwrap();
    element.inline_layout_data.as_ref().unwrap().text.clone()
}

/// What is copied when all of `selector`'s text is selected.
fn selected(harness: &mut Harness, selector: &str) -> Option<String> {
    let node = harness.node(selector);
    let end = layout_text(harness, selector).len();
    harness.base_mut().set_text_selection(node, 0, node, end);
    harness.base().get_selected_text()
}

#[track_caller]
fn assert_close(a: f64, b: f64) {
    assert!((a - b).abs() < 0.1, "{a} != {b}");
}

#[test]
fn margin_border_and_padding_take_space() {
    let page = |style: &str| {
        harness(&format!(
            "<p id=p><span id=a style='{style}'>ab</span><i id=next>c</i></p>"
        ))
    };
    let plain = page("");
    let styled = page("margin:0 5px; border:2px solid; padding:6px 10px");

    assert_close(rect(&styled, "#next").x - rect(&plain, "#next").x, 34.0);
    let (a, bare) = (rect(&styled, "#a"), rect(&plain, "#a"));
    assert_close(a.x - bare.x, 5.0);
    assert_close(a.width - bare.width, 24.0);
    // Vertical padding and border are painted around the text, not given to the line.
    let flat = page("padding:0 1px");
    assert_close(a.height - rect(&flat, "#a").height, 16.0);
    assert_close(
        styled.layout_rect("#p").height as f64,
        plain.layout_rect("#p").height as f64,
    );
}

#[test]
fn an_empty_element_with_padding_takes_space() {
    let page = harness("<p><span style='padding:0 10px'></span><i id=next>c</i></p>");
    assert_close(rect(&page, "#next").x, 20.0);
}

#[test]
fn elements_without_edges_add_nothing_to_the_text() {
    let page = harness("<p id=p><span style='color:red; background:blue'>ab</span> <b>cd</b></p>");
    assert_eq!(layout_text(&page, "#p"), "ab cd");
}

#[test]
fn a_wrapped_element_is_sliced() {
    let page = harness(
        "<div style='width:60px'>\
         <span id=a style='padding:0 10px'>mmmm mmmm mmmm</span></div>",
    );
    let rects = rects(&page, "#a");
    assert_eq!(rects.len(), 3, "{rects:?}");
    assert_close(rects[0].x, 0.0);
    assert_close(rects[1].x, 0.0);
    assert_close(rects[0].width, rects[1].width + 10.0);
    assert_close(rects[2].width, rects[1].width + 10.0);
}

#[test]
fn the_start_edge_of_a_right_to_left_element_is_on_the_right() {
    let page = harness(
        "<div dir=rtl style='width:60px'>\
         <span id=a style='padding-right:10px'>אאאא אאאא אאאא</span></div>",
    );
    let rects = rects(&page, "#a");
    assert_eq!(rects.len(), 3, "{rects:?}");
    assert_close(rects[0].width, rects[1].width + 10.0);
    assert_close(rects[0].x + rects[0].width, 60.0);
    assert_close(rects[2].width, rects[1].width);
}

#[test]
fn an_edge_is_not_broken_from_its_word() {
    let page =
        harness("<div style='width:90px'>mm <span id=a style='padding:0 30px'>mm</span></div>");
    let a = rect(&page, "#a");
    assert_close(a.x, 0.0);
    assert!(a.y > 10.0, "{a:?}");
}

#[test]
fn a_nested_element_is_inside_its_parent() {
    let page = harness(
        "<p><span id=outer style='padding:0 5px'>\
         <span id=inner style='padding:0 7px'>ab</span></span></p>",
    );
    let (outer, inner) = (rect(&page, "#outer"), rect(&page, "#inner"));
    assert_close(inner.x - outer.x, 5.0);
    assert_close(outer.width - inner.width, 10.0);
}

#[test]
fn the_padding_is_hit_and_the_marks_are_not_copied() {
    let mut page = harness(
        "<p id=p style='line-height:48px'>ab <a id=a href=# style='padding:8px 20px'>cd</a> ef</p>",
    );
    let a = rect(&page, "#a");
    let node = page.node("#a");
    let y = (a.y + a.height / 2.0) as f32;
    assert_eq!(page.hit_node(a.x as f32 + 4.0, y), node);
    assert_eq!(page.hit_node(a.x as f32 + 30.0, a.y as f32 + 2.0), node);
    assert_eq!(selected(&mut page, "#p").as_deref(), Some("ab cd ef"));
}

#[test]
fn border_and_radius_are_painted() {
    const W: u32 = 200;
    const H: u32 = 100;
    let mut page = harness(
        "<div style='padding:30px'><span id=a style='padding:8px; border:4px solid #f00; \
         border-radius:12px; background:#0f0; color:transparent'>mmmm</span></div>",
    );
    let a = rect(&page, "#a");
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut page.base_mut(), 1.0, W, H, 0, 0),
        W,
        H,
    );
    let pixel = |x: f64, y: f64| {
        let i = (y as usize * W as usize + x as usize) * 4;
        [buffer[i], buffer[i + 1], buffer[i + 2]]
    };
    let middle = a.y + a.height / 2.0;

    assert_eq!(pixel(a.x + 2.0, middle), [255, 0, 0]);
    assert_eq!(pixel(a.x + a.width - 2.0, middle), [255, 0, 0]);
    assert_eq!(pixel(a.x + 6.0, middle), [0, 255, 0]);
    // The top padding and border, above the line's text.
    assert_eq!(pixel(a.x + a.width / 2.0, a.y + 2.0), [255, 0, 0]);
    // Outside the rounded corner.
    assert_eq!(pixel(a.x + 1.0, a.y + 1.0), [255, 255, 255]);
}

#[test]
fn a_tab_advances_to_the_next_stop() {
    let page = harness(
        "<pre id=p style='margin:0'>\t<b id=at0>x</b>\n\
         abc\t<b id=at3>x</b>\n\
         abcdefgh\t<b id=at8>x</b>\n\
         01234567<b id=eight>x</b>01234567<b id=seventeen>x</b></pre>",
    );
    let eight = rect(&page, "#eight").x;
    // One `x` after the first eight columns.
    let sixteen = rect(&page, "#seventeen").x - rect(&page, "#eight").width;

    assert_close(rect(&page, "#at0").x, eight);
    assert_close(rect(&page, "#at3").x, eight);
    assert_close(rect(&page, "#at8").x, sixteen);
}

#[test]
fn tab_size_sets_the_stops() {
    let page = harness(
        "<pre style='margin:0; tab-size:4'>a\t<b id=tabbed>x</b>\n0123<b id=four>x</b></pre>",
    );
    assert_close(rect(&page, "#tabbed").x, rect(&page, "#four").x);
}

#[test]
fn a_tab_is_copied_as_a_tab() {
    let mut page = harness("<pre id=p>abc\tx</pre>");
    assert_eq!(selected(&mut page, "#p").as_deref(), Some("abc\tx"));
}
