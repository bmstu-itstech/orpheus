//! Speaker notes.
//!
//! * DOC-21: PPTX — slide order from `ppt/presentation.xml` (`p:sldIdLst`) resolved through
//!   `ppt/_rels/presentation.xml.rels`; each slide's notes via its `notesSlide` relationship
//!   in `ppt/slides/_rels/slideN.xml.rels`; text from the notes body placeholder.
//! * DOC-22: PDF — `<name>.notes.md` next to the document with `## 1` headings per page.
//!
//! Input is untrusted (SEC-01): every XML part is size-limited, the slide count is limited and
//! malformed XML yields [`DocsError::Corrupt`].

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::error::DocsError;

mod movies;
pub(crate) use movies::{movie_name, prepare_movies};

/// Max decompressed size of one XML part (zip-bomb guard).
const MAX_PART_BYTES: u64 = 16 * 1024 * 1024;
/// Max number of slides we are willing to map.
const MAX_SLIDES: usize = 10_000;

const REL_SLIDE: &str = "/relationships/slide";
const REL_NOTES: &str = "/relationships/notesSlide";

/// Notes of one slide, in presentation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideNotes {
    pub(crate) may_have_media: bool,
    pub slide_id: u32,
    /// Zip part name of the slide, e.g. `ppt/slides/slide3.xml`.
    pub part: String,
    /// `show="0"`: hidden slides are not exported to PDF by LibreOffice.
    pub hidden: bool,
    /// Plain text; paragraphs separated by `\n`. Empty when the slide has no notes.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PptxNotes {
    pub slides: Vec<SlideNotes>,
}

impl PptxNotes {
    /// Notes for the slides that appear in the exported PDF (hidden slides skipped).
    pub fn visible(&self) -> Vec<String> {
        self.slides
            .iter()
            .filter(|s| !s.hidden)
            .map(|s| s.text.clone())
            .collect()
    }
}

/// DOC-21: read the speaker notes of a PPTX file.
pub fn pptx_notes(path: &Path) -> Result<PptxNotes, DocsError> {
    let f = std::fs::File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => DocsError::NotFound(path.to_owned()),
        _ => DocsError::from(e),
    })?;
    pptx_notes_from_reader(std::io::BufReader::new(f))
}

pub fn pptx_notes_from_reader<R: Read + Seek>(reader: R) -> Result<PptxNotes, DocsError> {
    let mut zip = zip::ZipArchive::new(reader)
        .map_err(|e| DocsError::Corrupt(format!("not a valid PPTX (zip) file: {e}")))?;

    let pres_part = "ppt/presentation.xml";
    let pres = read_part(&mut zip, pres_part)?
        .ok_or_else(|| DocsError::Corrupt("ppt/presentation.xml is missing".into()))?;
    let pres_rels = read_part(&mut zip, &rels_part_of(pres_part))?.unwrap_or_default();
    let rels = parse_rels(&pres_rels)?;
    let order = parse_slide_id_list(&pres)?;
    if order.len() > MAX_SLIDES {
        return Err(DocsError::Limit(format!("more than {MAX_SLIDES} slides")));
    }

    let mut slides = Vec::with_capacity(order.len());
    for (rid, slide_id) in order {
        let Some(rel) = rels.get(&rid).filter(|r| r.typ.ends_with(REL_SLIDE)) else {
            tracing::warn!(rid, "slide relationship missing; skipping");
            continue;
        };
        let part = resolve_target(pres_part, &rel.target);
        let (hidden, media_tag) = match read_part(&mut zip, &part)? {
            Some(xml) => (
                slide_is_hidden(&xml)?,
                ["videoFile", "audioFile", "wavAudioFile", "media", "snd"]
                    .iter()
                    .any(|tag| xml.contains(tag)),
            ),
            None => {
                tracing::warn!(part, "slide part missing; skipping");
                continue;
            }
        };
        let slide_rels = read_part(&mut zip, &rels_part_of(&part))?.unwrap_or_default();
        let relationships = parse_rels(&slide_rels)?;
        let may_have_media = media_tag
            || relationships
                .values()
                .any(|r| r.target.to_ascii_lowercase().ends_with(".gif"));
        let notes_part = relationships
            .into_values()
            .find(|r| r.typ.ends_with(REL_NOTES))
            .map(|r| resolve_target(&part, &r.target));
        let text = match notes_part {
            Some(np) => match read_part(&mut zip, &np)? {
                Some(xml) => notes_text(&xml)?,
                None => String::new(),
            },
            None => String::new(),
        };
        slides.push(SlideNotes {
            may_have_media,
            part,
            hidden,
            text,
            slide_id,
        });
    }
    Ok(PptxNotes { slides })
}

/// Align notes with the exported page count: pads with empty strings / truncates.
/// Returns `(notes, aligned_exactly)`.
pub fn align_notes(mut notes: Vec<String>, pages: u32) -> (Vec<String>, bool) {
    let exact = notes.len() == pages as usize;
    notes.resize(pages as usize, String::new());
    (notes, exact)
}

fn read_part<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<Option<String>, DocsError> {
    let file = match zip.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(DocsError::Corrupt(format!("{name}: {e}"))),
    };
    if file.size() > MAX_PART_BYTES {
        return Err(DocsError::Limit(format!(
            "{name} is larger than {MAX_PART_BYTES} bytes"
        )));
    }
    let mut buf = Vec::new();
    file.take(MAX_PART_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| DocsError::Corrupt(format!("{name}: {e}")))?;
    if buf.len() as u64 > MAX_PART_BYTES {
        return Err(DocsError::Limit(format!(
            "{name} is larger than {MAX_PART_BYTES} bytes"
        )));
    }
    // strip UTF-8 BOM
    let bytes = buf.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&buf);
    String::from_utf8(bytes.to_vec())
        .map(Some)
        .map_err(|_| DocsError::Corrupt(format!("{name} is not UTF-8")))
}

/// `ppt/slides/slide1.xml` → `ppt/slides/_rels/slide1.xml.rels`
fn rels_part_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// Resolve a relationship target relative to the source part (OPC rules).
fn resolve_target(source_part: &str, target: &str) -> String {
    let joined = if let Some(abs) = target.strip_prefix('/') {
        abs.to_owned()
    } else {
        match source_part.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{target}"),
            None => target.to_owned(),
        }
    };
    let mut out: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    out.join("/")
}

#[derive(Debug, Clone)]
struct Rel {
    typ: String,
    target: String,
}

fn xml_err(e: impl std::fmt::Display) -> DocsError {
    DocsError::Corrupt(format!("invalid XML: {e}"))
}

fn attr(e: &BytesStart<'_>, pred: impl Fn(&[u8]) -> bool) -> Result<Option<String>, DocsError> {
    for a in e.attributes() {
        let a = a.map_err(xml_err)?;
        if pred(a.key.as_ref()) {
            let v = a
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(xml_err)?;
            return Ok(Some(v.into_owned()));
        }
    }
    Ok(None)
}

fn parse_rels(xml: &str) -> Result<HashMap<String, Rel>, DocsError> {
    let mut map = HashMap::new();
    if xml.is_empty() {
        return Ok(map);
    }
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event().map_err(xml_err)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"Relationship" => {
                if attr(&e, |k| k == b"TargetMode")?.as_deref() == Some("External") {
                    continue;
                }
                let id = attr(&e, |k| k == b"Id")?;
                let typ = attr(&e, |k| k == b"Type")?;
                let target = attr(&e, |k| k == b"Target")?;
                if let (Some(id), Some(typ), Some(target)) = (id, typ, target) {
                    map.insert(id, Rel { typ, target });
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(map)
}

/// Relationship ids of `p:sldIdLst/p:sldId/@r:id`, in presentation order.
fn parse_slide_id_list(xml: &str) -> Result<Vec<(String, u32)>, DocsError> {
    let mut out = Vec::new();
    let mut r = Reader::from_str(xml);
    let mut in_list = false;
    loop {
        match r.read_event().map_err(xml_err)? {
            Event::Start(e) if e.local_name().as_ref() == b"sldIdLst" => in_list = true,
            Event::End(e) if e.local_name().as_ref() == b"sldIdLst" => in_list = false,
            Event::Start(e) | Event::Empty(e) if in_list && e.local_name().as_ref() == b"sldId" => {
                // the relationship id is the *prefixed* `id` attribute (r:id); the plain `id`
                // is the numeric slide id.
                let rid = attr(&e, |k| {
                    k.iter()
                        .position(|&b| b == b':')
                        .is_some_and(|i| &k[i + 1..] == b"id")
                })?;
                if let Some(rid) = rid {
                    out.push((
                        rid,
                        attr(&e, |k| k == b"id")?
                            .and_then(|v| v.parse().ok())
                            .unwrap_or_default(),
                    ));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

fn slide_is_hidden(xml: &str) -> Result<bool, DocsError> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event().map_err(xml_err)? {
            Event::Start(e) | Event::Empty(e) => {
                // first element is the root `p:sld`
                let show = attr(&e, |k| k == b"show")?;
                return Ok(matches!(show.as_deref(), Some("0") | Some("false")));
            }
            Event::Eof => return Ok(false),
            _ => {}
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ShapeKind {
    Body,
    Skip,
    Other,
}

/// Plain text of a notes slide: the `body` placeholder(s); if there is none, every text shape
/// except slide image / number / header / footer / date placeholders.
fn notes_text(xml: &str) -> Result<String, DocsError> {
    let mut r = Reader::from_str(xml);
    let mut shapes: Vec<(ShapeKind, String)> = Vec::new();
    let mut in_sp = false;
    let mut ph_type: Option<String> = None;
    let mut paragraphs: Vec<String> = Vec::new();
    let mut para: Option<String> = None;
    let mut in_t = false;
    let mut tx_depth = 0u32;

    loop {
        let ev = r.read_event().map_err(xml_err)?;
        match ev {
            Event::Start(e) => match e.local_name().as_ref() {
                b"sp" => {
                    in_sp = true;
                    ph_type = None;
                    paragraphs.clear();
                    para = None;
                }
                b"txBody" if in_sp => tx_depth += 1,
                b"p" if tx_depth > 0 => para = Some(String::new()),
                b"t" if para.is_some() => in_t = true,
                b"ph" if in_sp => ph_type = Some(attr(&e, |k| k == b"type")?.unwrap_or_default()),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"ph" if in_sp => ph_type = Some(attr(&e, |k| k == b"type")?.unwrap_or_default()),
                b"br" => {
                    if let Some(p) = para.as_mut() {
                        p.push('\n');
                    }
                }
                b"p" if tx_depth > 0 => paragraphs.push(String::new()),
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                b"t" => in_t = false,
                b"p" => {
                    if let Some(p) = para.take() {
                        paragraphs.push(p);
                    }
                }
                b"txBody" => tx_depth = tx_depth.saturating_sub(1),
                b"sp" if in_sp => {
                    in_sp = false;
                    let kind = match ph_type.as_deref() {
                        Some("body") => ShapeKind::Body,
                        Some("sldImg" | "sldNum" | "hdr" | "ftr" | "dt") => ShapeKind::Skip,
                        _ => ShapeKind::Other,
                    };
                    shapes.push((kind, paragraphs.join("\n")));
                    paragraphs.clear();
                }
                _ => {}
            },
            Event::Text(t) if in_t => {
                if let Some(p) = para.as_mut() {
                    p.push_str(&t.xml10_content().map_err(xml_err)?);
                }
            }
            Event::CData(t) if in_t => {
                if let Some(p) = para.as_mut() {
                    p.push_str(&t.decode().map_err(xml_err)?);
                }
            }
            Event::GeneralRef(g) if in_t => {
                if let Some(p) = para.as_mut() {
                    if let Some(c) = g.resolve_char_ref().map_err(xml_err)? {
                        p.push(c);
                    } else {
                        let name = g.decode().map_err(xml_err)?;
                        match quick_xml::escape::resolve_predefined_entity(&name) {
                            Some(s) => p.push_str(s),
                            None => {
                                p.push('&');
                                p.push_str(&name);
                                p.push(';');
                            }
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    let has_body = shapes.iter().any(|(k, _)| *k == ShapeKind::Body);
    let wanted = if has_body {
        ShapeKind::Body
    } else {
        ShapeKind::Other
    };
    let text = shapes
        .into_iter()
        .filter(|(k, t)| *k == wanted && !t.trim().is_empty())
        .map(|(_, t)| t)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(tidy(&text))
}

/// Trim trailing spaces of each line and blank lines at both ends.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let start = lines
        .iter()
        .position(|l| !l.is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(start, |i| i + 1);
    lines[start..end].join("\n")
}

// ───────────────────────────── DOC-22: <name>.notes.md ─────────────────────────────

/// `talk.pdf` → `talk.notes.md`
pub fn notes_md_path(document: &Path) -> PathBuf {
    let stem = document
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    document.with_file_name(format!("{stem}.notes.md"))
}

/// Parse a notes file: `## <page>` headings (anything after the number is ignored), the text up
/// to the next `## ` heading belongs to that page. Text before the first heading is ignored.
/// Returns exactly `pages` entries.
pub fn parse_notes_md(text: &str, pages: u32) -> Vec<String> {
    let mut out = vec![String::new(); pages as usize];
    let mut current: Option<usize> = None;
    let mut buf: Vec<&str> = Vec::new();
    let mut flush = |current: Option<usize>, buf: &mut Vec<&str>| {
        if let Some(i) = current {
            if let Some(slot) = out.get_mut(i) {
                let joined = tidy(&buf.join("\n"));
                if slot.is_empty() {
                    *slot = joined;
                } else if !joined.is_empty() {
                    slot.push('\n');
                    slot.push_str(&joined);
                }
            }
        }
        buf.clear();
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            flush(current, &mut buf);
            let digits: String = rest
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            current = digits
                .parse::<usize>()
                .ok()
                .filter(|&n| n >= 1)
                .map(|n| n - 1);
        } else if current.is_some() {
            buf.push(line);
        }
    }
    flush(current, &mut buf);
    out
}

/// DOC-22: notes for a PDF from its sidecar file, if present and small enough.
pub fn load_notes_md(document: &Path, pages: u32) -> Option<Vec<String>> {
    let p = notes_md_path(document);
    let meta = std::fs::metadata(&p).ok()?;
    if meta.len() > MAX_PART_BYTES {
        tracing::warn!(path = %p.display(), "notes file too large; ignored");
        return None;
    }
    let text = std::fs::read_to_string(&p).ok()?;
    Some(parse_notes_md(&text, pages))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{TestSlide, build_pptx};
    use std::io::Cursor;

    #[test]
    fn doc_21_notes_follow_presentation_order_via_relationships() {
        let slides = [
            TestSlide::new("One").notes("First line\nSecond & <line>"),
            TestSlide::new("Two"),
            TestSlide::new("Three").notes("Third"),
        ];
        // scrambled: file names don't match presentation order
        let bytes = build_pptx(&slides, true);
        let n = pptx_notes_from_reader(Cursor::new(bytes)).unwrap();
        assert_eq!(n.slides.len(), 3);
        assert_eq!(
            n.visible(),
            vec![
                "First line\nSecond & <line>".to_owned(),
                String::new(),
                "Third".into()
            ]
        );
        // slide number placeholder text ("1") is not part of the notes
        assert!(!n.slides[0].text.contains("\n1"));
        // order really came from the rels: first slide is not slide1.xml
        assert_ne!(n.slides[0].part, "ppt/slides/slide1.xml");
    }

    #[test]
    fn doc_21_hidden_slides_are_skipped_in_visible_notes() {
        let slides = [
            TestSlide::new("A").notes("a"),
            TestSlide::new("B").notes("b").hidden(),
            TestSlide::new("C").notes("c"),
        ];
        let n = pptx_notes_from_reader(Cursor::new(build_pptx(&slides, false))).unwrap();
        assert_eq!(n.slides.len(), 3);
        assert!(n.slides[1].hidden);
        assert_eq!(n.visible(), vec!["a".to_owned(), "c".into()]);
    }

    #[test]
    fn notes_text_handles_breaks_entities_and_fallback_shapes() {
        let xml = r#"<p:notes xmlns:a="a" xmlns:p="p"><p:cSld><p:spTree>
          <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>7</a:t></a:r></a:p></p:txBody></p:sp>
          <p:sp><p:nvSpPr><p:nvPr/></p:nvSpPr><p:txBody><a:p><a:r><a:t>Hello&#x20;</a:t></a:r><a:r><a:t>W&amp;rld</a:t></a:r><a:br/><a:r><a:t>next</a:t></a:r></a:p><a:p/><a:p><a:r><a:t>end  </a:t></a:r></a:p></p:txBody></p:sp>
        </p:spTree></p:cSld></p:notes>"#;
        assert_eq!(notes_text(xml).unwrap(), "Hello W&rld\nnext\n\nend");
    }

    #[test]
    fn sec_01_garbage_and_missing_parts_are_typed_errors() {
        assert!(matches!(
            pptx_notes_from_reader(Cursor::new(b"not a zip".to_vec())),
            Err(DocsError::Corrupt(_))
        ));
        // zip without presentation.xml
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        w.start_file("hello.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut w, b"hi").unwrap();
        let bytes = w.finish().unwrap().into_inner();
        assert!(matches!(
            pptx_notes_from_reader(Cursor::new(bytes)),
            Err(DocsError::Corrupt(_))
        ));
        // malformed XML
        assert!(notes_text("<a><b></a>").is_err());
    }

    #[test]
    fn opc_target_resolution() {
        assert_eq!(
            resolve_target("ppt/presentation.xml", "slides/slide1.xml"),
            "ppt/slides/slide1.xml"
        );
        assert_eq!(
            resolve_target("ppt/slides/slide1.xml", "../notesSlides/notesSlide1.xml"),
            "ppt/notesSlides/notesSlide1.xml"
        );
        assert_eq!(
            resolve_target("ppt/slides/slide1.xml", "/ppt/x.xml"),
            "ppt/x.xml"
        );
        assert_eq!(
            rels_part_of("ppt/slides/slide1.xml"),
            "ppt/slides/_rels/slide1.xml.rels"
        );
    }

    #[test]
    fn align_pads_and_truncates() {
        assert_eq!(
            align_notes(vec!["a".into()], 3),
            (vec!["a".into(), String::new(), String::new()], false)
        );
        assert_eq!(
            align_notes(vec!["a".into(), "b".into()], 1),
            (vec!["a".to_owned()], false)
        );
        assert!(align_notes(vec!["a".into()], 1).1);
    }

    #[test]
    fn doc_22_notes_md_headings_map_to_pages() {
        let md = "# Talk\nintro ignored\n## 1\nHello\n\nworld  \n## 3 — closing\nBye\n## 9\nout of range\n## x\nignored\n";
        assert_eq!(
            parse_notes_md(md, 3),
            vec!["Hello\n\nworld".to_owned(), String::new(), "Bye".into()]
        );
        assert_eq!(
            notes_md_path(Path::new("/a/talk.v2.pdf")),
            PathBuf::from("/a/talk.v2.notes.md")
        );
    }

    #[test]
    fn doc_22_load_notes_md_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("deck.pdf");
        assert_eq!(load_notes_md(&pdf, 2), None);
        std::fs::write(dir.path().join("deck.notes.md"), "## 2\nsecond").unwrap();
        assert_eq!(
            load_notes_md(&pdf, 2),
            Some(vec![String::new(), "second".into()])
        );
    }
}
