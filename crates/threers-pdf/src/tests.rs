use super::*;

/// A PDF of these objects (1: the catalog, 2: the pages), its xref and
/// trailer written as they are.
fn pdf(objects: &[&[u8]]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend_from_slice(o);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    v.extend_from_slice(data);
    v.extend(b"\nendstream");
    v
}

fn one_page(content: &[u8], resources: &str) -> Vec<u8> {
    let page = format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources {resources} >>");
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page.as_bytes(),
        &stream("", content),
    ])
}

fn px(p: &Page, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * p.width + x) * 4) as usize;
    [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
}

#[test]
fn a_rectangle_is_filled_where_it_is() {
    let doc = Pdf::open(one_page(b"1 0 0 rg 10 10 30 30 re f", "<< >>")).unwrap();
    assert_eq!(doc.page_count(), 1);
    assert_eq!(doc.page_size(0), Some((100.0, 100.0)));
    let p = doc.render(0, 1.0).unwrap();
    assert_eq!((p.width, p.height), (100, 100));
    // y up in the page: the square at the bottom left
    assert_eq!(px(&p, 20, 80), [255, 0, 0]);
    assert_eq!(px(&p, 20, 20), [255, 255, 255]);
    assert_eq!(px(&p, 60, 80), [255, 255, 255]);
}

#[test]
fn a_clip_and_a_stroke_and_the_state_saved() {
    let doc = Pdf::open(one_page(
        b"q 0 0 50 100 re W n 0 0 1 rg 0 0 100 100 re f Q 0 g 4 w 0 50 m 100 50 l S",
        "<< >>",
    ))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    assert_eq!(px(&p, 25, 10), [0, 0, 255]);
    assert_eq!(px(&p, 75, 10), [255, 255, 255]);
    assert_eq!(px(&p, 75, 50), [0, 0, 0]);
}

#[test]
fn a_page_turned_is_shown_turned() {
    let page =
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Rotate 90 /Contents 4 0 R >>";
    let doc = Pdf::open(pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &stream("", b"0 g 0 0 20 20 re f"),
    ]))
    .unwrap();
    assert_eq!(doc.page_size(0), Some((100.0, 200.0)));
    let p = doc.render(0, 1.0).unwrap();
    assert_eq!((p.width, p.height), (100, 200));
    // the page's bottom left, turned a quarter clockwise: the top left
    assert_eq!(px(&p, 5, 5), [0, 0, 0]);
    assert_eq!(px(&p, 95, 195), [255, 255, 255]);
}

#[test]
fn an_image_is_drawn_in_its_square() {
    // 2 × 1, red then green
    let img = stream("/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", &[255, 0, 0, 0, 255, 0]);
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /Im 5 0 R >> >> >>";
    let doc = Pdf::open(pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &stream("", b"q 100 0 0 100 0 0 cm /Im Do Q"),
        &img,
    ]))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    assert_eq!(px(&p, 5, 50), [255, 0, 0]);
    assert_eq!(px(&p, 95, 50), [0, 255, 0]);
}

#[test]
fn flate_and_an_xref_stream_are_read() {
    let content = miniz_oxide::deflate::compress_to_vec_zlib(b"0 0 1 rg 0 0 100 100 re f", 6);
    let mut out = b"%PDF-1.5\n".to_vec();
    let mut offs = Vec::new();
    let objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".to_vec(),
        stream("/Filter /FlateDecode", &content),
    ];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let at = out.len();
    let mut rows = vec![0u8, 0, 0, 0];
    for o in &offs {
        rows.push(1);
        rows.extend((*o as u16).to_be_bytes());
        rows.push(0);
    }
    rows.extend([1u8]);
    rows.extend((at as u16).to_be_bytes());
    rows.push(0);
    let x = stream("/Type /XRef /Size 6 /W [1 2 1] /Root 1 0 R", &rows);
    out.extend(b"5 0 obj\n");
    out.extend(x);
    out.extend(format!("\nendobj\nstartxref\n{at}\n%%EOF\n").bytes());
    let doc = Pdf::open(out).unwrap();
    let p = doc.render(0, 0.5).unwrap();
    assert_eq!(px(&p, 25, 25), [0, 0, 255]);
}

#[test]
fn a_broken_xref_is_rebuilt() {
    let mut f = one_page(b"0 1 0 rg 0 0 100 100 re f", "<< >>");
    // the offsets all wrong
    let at = crate::object::rfind(&f, b"startxref").unwrap();
    f.truncate(at);
    f.extend(b"startxref\n5\n%%EOF\n");
    let doc = Pdf::open(f).unwrap();
    assert_eq!(px(&doc.render(0, 0.5).unwrap(), 10, 10), [0, 255, 0]);
}

#[test]
fn text_in_a_font_not_embedded_is_drawn() {
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 60] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>";
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let doc = Pdf::open(pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &stream("", b"BT /F1 40 Tf 10 15 Td (HIH) Tj ET"),
        font,
    ]))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    let dark = p
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|c| c[0] < 128)
        .count();
    // (where the system has no such face, nothing's drawn: not a failure here)
    if super::font::Font::load(
        &doc.doc,
        &crate::object::Dict(vec![(
            "BaseFont".into(),
            crate::object::Obj::Name("Helvetica".into()),
        )]),
    )
    .matrix[0]
        != 0.001
    {
        assert!(dark > 300, "{dark} dark pixels");
    }
}

#[test]
fn a_shading_fills_the_clip() {
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Shading << /S 5 0 R >> >> >>";
    let sh = b"<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 100 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> /Extend [true true] >>";
    let doc = Pdf::open(pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &stream("", b"/S sh"),
        sh,
    ]))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    let (l, r) = (px(&p, 2, 50), px(&p, 97, 50));
    assert!(
        l[0] > 240 && l[2] < 15 && r[2] > 240 && r[0] < 15,
        "{l:?} {r:?}"
    );
}

fn page_with(content: &[u8], resources: &str, extra: &[&[u8]]) -> Vec<u8> {
    let page = format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources {resources} >>");
    let content = stream("", content);
    let mut objs: Vec<&[u8]> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page.as_bytes(),
        &content,
    ];
    objs.extend_from_slice(extra);
    pdf(&objs)
}

#[test]
fn multiply_darkens_what_it_is_over() {
    // yellow, then cyan multiplied over it: green
    let doc = Pdf::open(page_with(
        b"1 1 0 rg 0 0 100 100 re f /M gs 0 1 1 rg 0 0 50 100 re f",
        "<< /ExtGState << /M 5 0 R >> >>",
        &[b"<< /BM /Multiply >>"],
    ))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    assert_eq!(px(&p, 25, 50), [0, 255, 0]);
    assert_eq!(px(&p, 75, 50), [255, 255, 0]);
}

#[test]
fn a_luminosity_soft_mask_shows_through_its_white() {
    // the mask: white on the left half only; then black over all of it
    let g = stream("/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Group << /S /Transparency /CS /DeviceGray >>", b"1 g 0 0 50 100 re f");
    let doc = Pdf::open(page_with(
        b"/S gs 0 g 0 0 100 100 re f",
        "<< /ExtGState << /S 5 0 R >> >>",
        &[b"<< /SMask << /S /Luminosity /G 6 0 R >> >>", &g],
    ))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    assert_eq!(px(&p, 25, 50), [0, 0, 0]);
    assert_eq!(px(&p, 75, 50), [255, 255, 255]);
}

#[test]
fn a_group_at_half_opacity_is_half_as_a_whole() {
    // two black squares overlapping, in a group drawn at 0.5: the overlap
    // no darker than the rest
    let f = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Group << /S /Transparency >>",
        b"0 g 0 0 60 100 re f 40 0 60 100 re f",
    );
    let doc = Pdf::open(page_with(
        b"/H gs /F Do",
        "<< /ExtGState << /H 5 0 R >> /XObject << /F 6 0 R >> >>",
        &[b"<< /ca 0.5 >>", &f],
    ))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    let (one, both) = (px(&p, 20, 50)[0], px(&p, 50, 50)[0]);
    assert!((one as i32 - 128).abs() <= 2 && one == both, "{one} {both}");
}

#[test]
fn a_password_opens_it_the_users_or_the_owners() {
    // qpdf's: user `user1`, owner `owner2`; RC4 40 and 128, AES 128 and 256
    let files: [&[u8]; 4] = [
        include_bytes!("testdata/pw-40-.pdf"),
        include_bytes!("testdata/pw-128-n.pdf"),
        include_bytes!("testdata/pw-128-y.pdf"),
        include_bytes!("testdata/pw-256-.pdf"),
    ];
    for (i, f) in files.iter().enumerate() {
        assert_eq!(
            Pdf::open(f.to_vec()).err(),
            Some(Error::Password { given: false }),
            "file {i}"
        );
        assert_eq!(
            Pdf::open_with_password(f.to_vec(), "nope").err(),
            Some(Error::Password { given: true }),
            "file {i}"
        );
        for pw in ["user1", "owner2"] {
            let doc = Pdf::open_with_password(f.to_vec(), pw)
                .unwrap_or_else(|e| panic!("file {i} with {pw}: {e}"));
            let p = doc.render(1, 0.5).unwrap();
            // its second slide's blue circle, drawn: decrypted right
            assert!(
                p.rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|c| c[2] > 200 && c[0] < 160),
                "file {i} with {pw}"
            );
        }
    }
}

#[test]
fn a_pages_text_is_read_with_where_it_is() {
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>";
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 126 /Widths [278 278 355 556 556 889 667 191 333 333 389 584 278 333 278 278 556 556 556 556 556 556 556 556 556 556 278 278 584 584 584 556 1015 667 667 722 722 667 611 778 722 278 500 667 556 833 722 778 667 778 722 667 611 722 667 944 667 667 611 278 278 278 469 556 333 556 556 500 556 556 278 556 556 222 222 500 222 833 556 556 556 556 333 500 278 556 500 722 500 500 500 334 260 334 584] >>";
    let doc = Pdf::open(pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page,
        &stream(
            "",
            b"BT /F1 20 Tf 10 70 Td (Hello) Tj 60 0 Td (PDF) Tj 0 -30 Td [(Wo) 200 (rld)] TJ ET",
        ),
        font,
    ]))
    .unwrap();
    let t = doc.text(0);
    // (a kern of 200 draws them closer: one word)
    assert_eq!(t.string, "Hello PDF\nWorld", "{:?}", t.string);
    let f = t.find("hello");
    assert_eq!(f, vec![(0, 5)]);
    let r = t.rects(f[0]);
    // y down: 100 - 70 = 30 is its baseline; its advances (20 pt) about 45 across
    assert!(
        (r[0][0] - 10.0).abs() < 0.5
            && r[0][1] < 30.0
            && r[0][3] > 30.0
            && (r[0][2] - 55.5).abs() < 1.0,
        "{r:?}"
    );
}

#[test]
fn an_adobe_ycck_jpeg_is_its_cmyk() {
    // Photoshop's CMYK: YCCK, inverted; red, with its Decode turned or not
    let jpeg = include_bytes!("testdata/ycck-red.jpg");
    for decode in ["", "/Decode [1 0 1 0 1 0 1 0]"] {
        let img = stream(&format!("/Type /XObject /Subtype /Image /Width 16 /Height 16 /ColorSpace /DeviceCMYK /BitsPerComponent 8 {decode} /Filter /DCTDecode"), jpeg);
        let doc = Pdf::open(page_with(
            b"q 100 0 0 100 0 0 cm /Im Do Q",
            "<< /XObject << /Im 5 0 R >> >>",
            &[&img],
        ))
        .unwrap();
        let c = px(&doc.render(0, 1.0).unwrap(), 50, 50);
        assert!(c[0] > 200 && c[1] < 80 && c[2] < 80, "{decode}: {c:?}");
    }
}

#[test]
fn tiles_put_together_are_the_page() {
    // a diagonal, a soft mask's diamond, a group at half, an image: each
    // cut by tiles' edges
    let mask = stream("/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Group << /S /Transparency /CS /DeviceGray >>", b"1 g 0.5 0 m 1 0.5 l 0.5 1 l 0 0.5 l f");
    let group = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Group << /S /Transparency >>",
        b"0 0 1 rg 0 0 0.7 0.7 re f 0.3 0.3 0.7 0.7 re f",
    );
    let img = stream("/Type /XObject /Subtype /Image /Width 3 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8", &[255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 99, 199, 250, 150, 50, 0, 0, 0]);
    let content = b"1 0 0 rg 3 3 m 97 40 l 60 97 l f q 41.3 0 0 37.7 7.1 52.9 cm /M gs 0 g 0 0 1 1 re f Q q 33.1 0 0 29.3 55.3 11.9 cm /H gs /G Do Q q 23.7 0 0 19.1 13.3 9.7 cm /I Do Q";
    let doc = Pdf::open(page_with(
        content,
        "<< /ExtGState << /M 5 0 R /H 7 0 R >> /XObject << /G 8 0 R /I 9 0 R >> >>",
        &[
            b"<< /SMask << /S /Luminosity /G 6 0 R >> >>",
            &mask,
            b"<< /ca 0.5 >>",
            &group,
            &img,
        ],
    ))
    .unwrap();
    let scale = 2.37;
    let whole = doc.render(0, scale).unwrap();
    let (tw, th) = (37, 29);
    for ty in (0..whole.height).step_by(th as usize) {
        for tx in (0..whole.width).step_by(tw as usize) {
            let (w, h) = (tw.min(whole.width - tx), th.min(whole.height - ty));
            let t = doc.render_area(0, scale, tx, ty, w, h).unwrap();
            assert_eq!((t.width, t.height), (w, h));
            for y in 0..h {
                for x in 0..w {
                    let (a, b) = (px(&whole, tx + x, ty + y), px(&t, x, y));
                    let d = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
                    assert!(d <= 2, "({}, {}): {a:?} whole, {b:?} tiled", tx + x, ty + y);
                }
            }
        }
    }
}

#[test]
fn an_image_past_what_is_kept_is_shown_smaller() {
    // 100 × 100 (more than tests keep, 4096 pixels): read averaged down, and
    // still its colours where they are, not a grey box
    let mut data = Vec::new();
    for _ in 0..100 {
        for x in 0..100 {
            data.extend(if x < 50 { [200, 20, 20] } else { [20, 20, 200] });
        }
    }
    let img = stream("/Type /XObject /Subtype /Image /Width 100 /Height 100 /ColorSpace /DeviceRGB /BitsPerComponent 8", &data);
    let doc = Pdf::open(page_with(
        b"q 100 0 0 100 0 0 cm /Im Do Q",
        "<< /XObject << /Im 5 0 R >> >>",
        &[&img],
    ))
    .unwrap();
    let p = doc.render(0, 1.0).unwrap();
    assert_eq!(px(&p, 20, 50), [200, 20, 20]);
    assert_eq!(px(&p, 80, 50), [20, 20, 200]);
}
