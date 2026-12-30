//! Regression coverage for the single-page adaptation of upstream #10384.
use super::*;
use imagenor_color::Color;
use imagenor_doc::AlphaChannel;
use std::sync::Arc;

fn channel(name: &str, depth: SampleType, spot: bool) -> AlphaChannel {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false));
    surface.write_region(Rect::new(0, 0, 4, 2), &[1.0, 0.25, 0.75, 0.0].repeat(2));
    let mut ch = AlphaChannel::new(name, surface);
    if spot {
        ch.spot = Some((Color::rgb(0.2, 0.6, 0.8), 0.5));
    }
    ch
}

fn packet(pdf: &[u8]) -> String {
    let at = pdf.windows(13).position(|w| w == b"/Subtype /XML").unwrap();
    let body = &pdf[at..];
    let len_at = body.windows(8).position(|w| w == b"/Length ").unwrap() + 8;
    let len_end = body[len_at..].iter().position(|b| !b.is_ascii_digit()).unwrap() + len_at;
    let len: usize = std::str::from_utf8(&body[len_at..len_end]).unwrap().parse().unwrap();
    let stream = body.windows(7).position(|w| w == b"stream\n").unwrap() + 7;
    String::from_utf8(body[stream..stream + len].to_vec()).unwrap()
}

fn tint(pdf: &[u8]) -> Vec<f32> {
    let s = String::from_utf8_lossy(pdf);
    let at = s.find("/C1 [").unwrap() + 5;
    s[at..].split(']').next().unwrap().split_whitespace().map(|n| n.parse().unwrap()).collect()
}

#[test]
fn spot_density_order_profiles_and_composite_survive_at_every_depth() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut d = doc(mode);
            d.depth = depth;
            d.icc_profile = Some(match mode {
                ColorMode::Rgb => imagenor_cms::Builtin::DisplayP3.profile().to_bytes(),
                ColorMode::Grayscale => imagenor_cms::Builtin::SGray.profile().to_bytes(),
                _ => Arc::new(imagenor_cms::bundled::find("gracol-2013-crpc6").unwrap().bytes.to_vec()),
            });
            d.channels = vec![channel("First", depth, true), channel("Mask", depth, false), channel("Second", depth, true)];
            d.quick_mask = Some(channel("Quick Mask", depth, false));
            let before = d.clone();
            for embed in [false, true] {
                let mut opts = crate::ExportOptions::default();
                opts.encode.embed_icc = embed;
                let pdf = crate::export(&d, "x.pdf", &opts).unwrap().bytes;
                check_structure(&pdf);
                for name in ["First", "Second"] {
                    assert_eq!(stream_after(&pdf, &format!("/ColorSpace [/Separation /{name} ")), [255, 64, 191, 0, 255, 64, 191, 0]);
                }
                assert!(!has(&pdf, "/Separation /Mask ") && !has(&pdf, "/Separation /Quick#20Mask "));
                assert_eq!(has(&pdf, "/ICCBased"), embed);
                let mut base = d.clone();
                base.channels.clear();
                base.quick_mask = None;
                let base = crate::export(&base, "x.pdf", &opts).unwrap().bytes;
                assert_eq!(stream_after(&pdf, "/Subtype /Image"), stream_after(&base, "/Subtype /Image"));
                let content = String::from_utf8(stream_after(&pdf, "/Contents 4 0 R")).unwrap();
                assert!(content.find("/Im0 Do").unwrap() < content.find("/Sp0 Do").unwrap());
                assert!(content.find("/Sp0 Do").unwrap() < content.find("/Sp1 Do").unwrap());
                assert!(has(&pdf, "/OP true /op true /OPM 1"));
                assert!(!has(&pdf, "/Mask ") && !has(&pdf, "/SMask ") && !has(&pdf, "/ImageMask"));
            }
            assert_eq!(d, before);
        }
    }
}

#[test]
fn multichannel_is_plates_only_and_alpha_type_density_is_complemented() {
    let mut d = Document::new("Plates", Size::new(4, 2), ColorMode::Multichannel, SampleType::U8);
    d.channels = vec![channel("Ink", SampleType::U8, true), channel("Alpha ink", SampleType::U8, false)];
    let pdf = export(&d).unwrap().bytes;
    check_structure(&pdf);
    assert!(!has(&pdf, "/Im0"));
    assert_eq!(stream_after(&pdf, "/ColorSpace [/Separation /Alpha#20ink "), [0, 191, 64, 255, 0, 191, 64, 255]);
    let opts = crate::ExportOptions { pdf_spot_plates: false, ..Default::default() };
    assert!(crate::export(&d, "x.pdf", &opts).is_err());
    d.channels.clear();
    assert!(export(&d).is_err());
}

#[test]
fn cmyk_alternates_use_the_document_profile_with_tagging_on_or_off() {
    for id in ["gracol-2013-crpc6", "swop-2013-c3-crpc5"] {
        let mut d = doc(ColorMode::Cmyk);
        d.icc_profile = Some(Arc::new(imagenor_cms::bundled::find(id).unwrap().bytes.to_vec()));
        d.channels.push(channel("Ink", SampleType::F32, true));
        let ink = d.channels[0].spot.unwrap().0;
        let space = imagenor_compose::cmyk_space(&d);
        let expected = imagenor_color::convert::with_cmyk_space(space.as_ref(), || ink.in_mode(ColorMode::Cmyk).c);
        let factory = imagenor_color::convert::with_cmyk_space(None, || ink.in_mode(ColorMode::Cmyk).c);
        assert_ne!(expected, factory);
        for embed in [false, true] {
            let mut opts = crate::ExportOptions::default();
            opts.encode.embed_icc = embed;
            let pdf = crate::export(&d, "x.pdf", &opts).unwrap().bytes;
            for (a, b) in tint(&pdf).into_iter().zip(expected) {
                assert!((a - b).abs() <= 0.000001);
            }
            assert_eq!(has(&pdf, "/ICCBased"), embed);
        }
        let native = Color { mode: ColorMode::Cmyk, c: [0.2, 0.4, 0.6, 0.1], alpha: 1.0 };
        d.channels[0].spot = Some((native, 0.1));
        for (a, b) in tint(&export(&d).unwrap().bytes).into_iter().zip(native.c) {
            assert!((a - b).abs() <= 0.000001);
        }
    }
}

#[test]
fn lab_metadata_keeps_out_of_rgb_gamut_ink_and_solidity_never_changes_the_plate() {
    let mut d = doc(ColorMode::Rgb);
    let mut ch = channel("Ink & <रंग>/#", SampleType::F32, true);
    let ink = Color { mode: ColorMode::Lab, c: [0.5, 238.0 / 255.0, 28.0 / 255.0, 0.0], alpha: 1.0 };
    for solidity in [0.0, 0.5, 1.0] {
        ch.spot = Some((ink, solidity));
        d.channels = vec![ch.clone()];
        let pdf = export(&d).unwrap().bytes;
        let xml = packet(&pdf);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let text = |tag| parsed.descendants().find(|n| n.tag_name().name() == tag).unwrap().text().unwrap();
        assert_eq!(text("name"), ch.name);
        assert_eq!(text("labL"), "50.00");
        assert_eq!(text("labA"), "110.00");
        assert_eq!(text("labB"), "-100.00");
        assert_eq!(text("solidity"), (solidity * 100.0).round().to_string());
        assert_eq!(stream_after(&pdf, "/ColorSpace [/Separation "), [255, 64, 191, 0, 255, 64, 191, 0]);
    }
}

#[test]
fn xmp_merge_handles_prefixes_self_closing_rdf_comments_and_metadata_policy() {
    let mut d = doc(ColorMode::Rgb);
    d.channels.push(channel("Ink", SampleType::U8, true));
    for xmp in [
        "<x:xmpmeta xmlns:x='adobe:ns:meta/'><r:RDF xmlns:r='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><r:Description xmlns:u='urn:user' u:note='kept'/><!-- </r:RDF> --></r:RDF></x:xmpmeta>",
        "\u{feff}<x:xmpmeta xmlns:x='adobe:ns:meta/'><r:RDF xmlns:r='http://www.w3.org/1999/02/22-rdf-syntax-ns#'/></x:xmpmeta>",
        "<RDF xmlns='http://www.w3.org/1999/02/22-rdf-syntax-ns#' />",
    ] {
        d.metadata.xmp = Some(Arc::from(xmp));
        let xml = packet(&export(&d).unwrap().bytes);
        let parsed = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).unwrap();
        assert_eq!(parsed.descendants().filter(|n| n.tag_name().name() == "plates").count(), 1);
        if xmp.contains("kept") {
            assert!(xml.contains("kept"));
        }
        let options = crate::ExportOptions { xmp: crate::XmpEmbed::None, ..Default::default() };
        let xml = packet(&crate::export(&d, "x.pdf", &options).unwrap().bytes);
        assert!(!xml.contains("kept"));
        assert!(xml.contains(SPOT_PLATES_NS));
    }
    d.metadata.xmp = Some(Arc::from("broken XML"));
    let out = export(&d).unwrap();
    assert_eq!(packet(&out.bytes), "broken XML");
    assert!(out.warnings.iter().any(|w| w.contains("original packet was preserved")));
}

/// A document's XMP packet nested deep enough to overflow the XML parser's recursion ended the
/// PDF export in an abort. It is kept as it is, like any packet that does not parse. The small
/// stack makes a regression abort instead of passing.
#[test]
fn a_deeply_nested_packet_is_preserved_not_a_stack_overflow() {
    let xmp = format!("<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">{}{}</rdf:RDF>", "<a>".repeat(20_000), "</a>".repeat(20_000));
    let at = std::thread::Builder::new().stack_size(512 * 1024).spawn(move || super::super::spot::rdf_insertion(&xmp).is_none()).unwrap().join().unwrap();
    assert!(at);
}

#[test]
fn pdf_ink_names_are_escaped_and_ambiguous_or_invalid_inks_are_refused() {
    assert_eq!(super::super::spot::pdf_name("a #/()[]%"), "/a#20#23#2F#28#29#5B#5D#25");
    let mut d = doc(ColorMode::Rgb);
    d.channels = vec![channel("", SampleType::U8, true)];
    assert!(has(&export(&d).unwrap().bytes, "/Separation /Spot "));
    for bad in ["Spot", "All", "None", "bad\0name"] {
        d.channels = vec![channel("", SampleType::U8, true), channel(bad, SampleType::U8, true)];
        assert!(export(&d).is_err(), "{bad:?}");
    }
    d.channels = vec![channel("Ink", SampleType::U8, true)];
    d.channels[0].spot.as_mut().unwrap().0.c[0] = f32::NAN;
    assert!(export(&d).is_err());
    d = doc(ColorMode::Rgb);
    d.size = Size::new(u32::MAX, 1);
    assert!(export(&d).is_err());
    d.size = Size::new(1_000_000, 1_000_000);
    assert!(export(&d).is_err());
}

#[test]
fn disabling_plates_keeps_the_image_and_plain_xmp_but_warns_about_lost_inks() {
    let mut d = doc(ColorMode::Rgb);
    d.channels.push(channel("Ink", SampleType::U8, true));
    d.metadata.xmp = Some(Arc::from("<plain/>"));
    let out = crate::export(&d, "x.pdf", &crate::ExportOptions { pdf_spot_plates: false, ..Default::default() }).unwrap();
    assert!(!has(&out.bytes, "/Separation"));
    assert_eq!(packet(&out.bytes), "<plain/>");
    assert!(out.warnings.iter().any(|w| w.contains("disabled")));
    let mut opts = crate::ExportOptions::default();
    opts.encode.embed_metadata = false;
    let xml = packet(&crate::export(&d, "x.pdf", &opts).unwrap().bytes);
    assert!(!xml.contains("plain"));
    assert!(xml.contains(SPOT_PLATES_NS));
}
