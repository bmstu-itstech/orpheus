//! Test fixtures generated on the fly: a minimal valid PPTX (OPC zip of the required parts)
//! and a minimal PDF. Nothing binary is checked into the repository.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;

const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const GRP: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;

#[derive(Debug, Clone)]
pub struct TestSlide {
    pub title: String,
    pub notes: Option<String>,
    pub hidden: bool,
}

impl TestSlide {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.into(),
            notes: None,
            hidden: false,
        }
    }
    pub fn notes(mut self, n: &str) -> Self {
        self.notes = Some(n.into());
        self
    }
    pub fn hidden(mut self) -> Self {
        self.hidden = true;
        self
    }
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn rels(items: &[(&str, &str, &str)]) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, typ, target) in items {
        s.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{typ}" Target="{target}"/>"#
        ));
    }
    s.push_str("</Relationships>");
    s
}

fn theme() -> String {
    let c = |n: &str, v: &str| format!(r#"<a:{n}><a:srgbClr val="{v}"/></a:{n}>"#);
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let font = r#"<a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/>"#;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="T"><a:themeElements><a:clrScheme name="T">{}{}{}{}{}{}{}{}{}{}{}{}</a:clrScheme><a:fontScheme name="T"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="T"><a:fillStyleLst>{fill}{fill}{fill}</a:fillStyleLst><a:lnStyleLst>{ln}{ln}{ln}</a:lnStyleLst><a:effectStyleLst>{ef}{ef}{ef}</a:effectStyleLst><a:bgFillStyleLst>{fill}{fill}{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#,
        c("dk1", "000000"),
        c("lt1", "FFFFFF"),
        c("dk2", "1F497D"),
        c("lt2", "EEECE1"),
        c("accent1", "4F81BD"),
        c("accent2", "C0504D"),
        c("accent3", "9BBB59"),
        c("accent4", "8064A2"),
        c("accent5", "4BACC6"),
        c("accent6", "F79646"),
        c("hlink", "0000FF"),
        c("folHlink", "800080"),
        ln = format!(r#"<a:ln w="9525">{fill}</a:ln>"#),
        ef = "<a:effectStyle><a:effectLst/></a:effectStyle>",
    )
}

fn text_sp(id: u32, name: &str, ph: Option<&str>, paragraphs: &[&str]) -> String {
    let ph = ph
        .map(|t| format!(r#"<p:ph type="{t}" idx="{id}"/>"#))
        .unwrap_or_default();
    let mut body = String::new();
    for p in paragraphs {
        body.push_str(&format!(
            r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{}</a:t></a:r></a:p>"#,
            esc(p)
        ));
    }
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="457200" y="457200"/><a:ext cx="8229600" cy="1600200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{body}</p:txBody></p:sp>"#
    )
}

/// Build a PPTX. With `scramble`, part file names are in reverse of the presentation order
/// (so mapping must go through the relationships, not the file names).
pub fn build_pptx(slides: &[TestSlide], scramble: bool) -> Vec<u8> {
    let n = slides.len();
    let file_no = |i: usize| if scramble { n - i } else { i + 1 };
    let notes_no = |i: usize| if scramble { i + 1 } else { n - i }; // deliberately different
    let mut parts: Vec<(String, String)> = Vec::new();

    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#,
    );
    let mut pres_rels = vec![
        (
            "rId1".to_owned(),
            format!("{R}/slideMaster"),
            "slideMasters/slideMaster1.xml".to_owned(),
        ),
        (
            "rId2".to_owned(),
            format!("{R}/theme"),
            "theme/theme1.xml".to_owned(),
        ),
    ];
    let mut sld_ids = String::new();

    for (i, s) in slides.iter().enumerate() {
        let f = file_no(i);
        let rid = format!("rId{}", 10 + f); // rel id unrelated to order
        ct.push_str(&format!(r#"<Override PartName="/ppt/slides/slide{f}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#));
        pres_rels.push((
            rid.clone(),
            format!("{R}/slide"),
            format!("slides/slide{f}.xml"),
        ));
        sld_ids.push_str(&format!(r#"<p:sldId id="{}" r:id="{rid}"/>"#, 256 + i));

        let show = if s.hidden { r#" show="0""# } else { "" };
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld {NS}{show}><p:cSld><p:spTree>{GRP}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#,
            text_sp(2, "Title", None, &[&s.title])
        );
        parts.push((format!("ppt/slides/slide{f}.xml"), slide));

        let mut srels = vec![(
            "rId1".to_owned(),
            format!("{R}/slideLayout"),
            "../slideLayouts/slideLayout1.xml".to_owned(),
        )];
        if let Some(notes) = &s.notes {
            let nn = notes_no(i);
            ct.push_str(&format!(r#"<Override PartName="/ppt/notesSlides/notesSlide{nn}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/>"#));
            srels.push((
                "rId2".to_owned(),
                format!("{R}/notesSlide"),
                format!("../notesSlides/notesSlide{nn}.xml"),
            ));
            let lines: Vec<&str> = notes.split('\n').collect();
            let notes_xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:notes {NS}><p:cSld><p:spTree>{GRP}{}{}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#,
                r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide Image"/><p:cNvSpPr/><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>"#,
                text_sp(3, "Notes", Some("body"), &lines),
                text_sp(4, "Slide Number", Some("sldNum"), &[&(i + 1).to_string()]),
            );
            parts.push((format!("ppt/notesSlides/notesSlide{nn}.xml"), notes_xml));
            parts.push((
                format!("ppt/notesSlides/_rels/notesSlide{nn}.xml.rels"),
                rels(&[(
                    "rId1",
                    &format!("{R}/slide"),
                    &format!("../slides/slide{f}.xml"),
                )]),
            ));
        }
        let srels_ref: Vec<(&str, &str, &str)> = srels
            .iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
            .collect();
        parts.push((
            format!("ppt/slides/_rels/slide{f}.xml.rels"),
            rels(&srels_ref),
        ));
    }
    ct.push_str("</Types>");

    let pres = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation {NS}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{sld_ids}</p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    );
    let master = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldMaster {NS}><p:cSld><p:spTree>{GRP}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
    );
    let layout = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldLayout {NS} type="blank" preserve="1"><p:cSld name="Blank"><p:spTree>{GRP}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#
    );
    let pres_rels_ref: Vec<(&str, &str, &str)> = pres_rels
        .iter()
        .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()))
        .collect();

    parts.push(("[Content_Types].xml".into(), ct));
    parts.push((
        "_rels/.rels".into(),
        rels(&[(
            "rId1",
            &format!("{R}/officeDocument"),
            "ppt/presentation.xml",
        )]),
    ));
    parts.push(("ppt/presentation.xml".into(), pres));
    parts.push((
        "ppt/_rels/presentation.xml.rels".into(),
        rels(&pres_rels_ref),
    ));
    parts.push(("ppt/slideMasters/slideMaster1.xml".into(), master));
    parts.push((
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".into(),
        rels(&[
            (
                "rId1",
                &format!("{R}/slideLayout"),
                "../slideLayouts/slideLayout1.xml",
            ),
            ("rId2", &format!("{R}/theme"), "../theme/theme1.xml"),
        ]),
    ));
    parts.push(("ppt/slideLayouts/slideLayout1.xml".into(), layout));
    parts.push((
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(),
        rels(&[(
            "rId1",
            &format!("{R}/slideMaster"),
            "../slideMasters/slideMaster1.xml",
        )]),
    ));
    parts.push(("ppt/theme/theme1.xml".into(), theme()));

    // [Content_Types].xml first, as Office does.
    parts.sort_by_key(|(name, _)| name != "[Content_Types].xml");
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in parts {
        w.start_file(name, SimpleFileOptions::default()).unwrap();
        w.write_all(body.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// A minimal, well-formed PDF with one page per `(w, h)` (points), with a correct xref table.
pub fn build_pdf(pages: &[(f32, f32)]) -> Vec<u8> {
    let with_rot: Vec<(f32, f32, u32)> = pages.iter().map(|&(w, h)| (w, h, 0)).collect();
    build_pdf_rotated(&with_rot)
}

/// Like [`build_pdf`], with a `/Rotate` per page: `(width, height, rotate)`.
pub fn build_pdf_rotated(pages: &[(f32, f32, u32)]) -> Vec<u8> {
    let mut objs: Vec<String> = Vec::new();
    let n = pages.len();
    // 1: catalog, 2: pages, 3..: page objects, then content stream (shared)
    let content_id = 3 + n;
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
    objs.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    objs.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {n} >>",
        kids.join(" ")
    ));
    for (w, h, rot) in pages {
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Rotate {rot} /Contents {content_id} 0 R >>"
        ));
    }
    let stream = "0 0 1 rg 10 10 50 50 re f";
    objs.push(format!(
        "<< /Length {} >>\nstream\n{stream}\nendstream",
        stream.len()
    ));

    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objs.len() + 1
    ));
    for off in offsets {
        out.push_str(&format!("{off:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objs.len() + 1
    ));
    out.into_bytes()
}
