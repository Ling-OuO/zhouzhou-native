use serde_json::json;
use zhouzhou_domain::render_walkman_svg;

#[test]
fn native_svg_raster_has_transparency_stickers_shadows_and_all_five_buttons() {
    let layout = json!({
        "panel": {"form":"walkman","w":68,"x":5,"y":15,"scale":1.3,"showArt":false,
            "songFont":"站酷快乐体", "timerFont":"得意黑", "bgOpacity":0.78},
        "deco":[{"img":"heart.png","x":55.5,"y":11.5,"size":9,"rot":-14},
                {"img":"star.png","x":3.5,"y":47,"size":6.5,"rot":12}]
    });
    let state = json!({"current":null,"queue":[],"status":"idle","startedAt":null,
        "settings":{"statusTexts":{"empty":"当前无歌曲排队"}}});
    let svg = render_walkman_svg(&layout, &state, &json!({"songMs":0,"wallMs":0}));
    let image = slint::Image::load_from_svg_data(svg.as_bytes()).unwrap();
    let buffer = image.to_rgba8().unwrap();
    assert_eq!((buffer.width(), buffer.height()), (1080, 1920));
    let pixels = image::RgbaImage::from_raw(1080, 1920, buffer.as_bytes().to_vec()).unwrap();
    if let Some(path) = std::env::var_os("ZHOUZHOU_RENDER_SAMPLE") {
        pixels.save(path).unwrap();
    }
    assert_eq!(pixels.get_pixel(540, 1900)[3], 0);
    assert!((5..100).contains(&pixels.get_pixel(410, 840)[3]));
    assert!(pixels.get_pixel(646, 265)[3] > 180);
    assert!((910..965).any(|row| (48..100).any(|column| pixels.get_pixel(column, row)[3] > 210)));
    let has_ink = |center: u32, row: u32| {
        (row - 14..row + 14).any(|vertical| {
            (center - 14..center + 14).any(|horizontal| {
                let pixel = pixels.get_pixel(horizontal, vertical);
                pixel[1] < 165 && pixel[3] > 175
            })
        })
    };
    for center in [121, 253, 421, 589, 722] {
        assert!(has_ink(center, 653), "missing control at {center}");
    }
    assert!(has_ink(421, 412), "the title must have visible outlines");
}
