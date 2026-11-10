//! A small 16:9 PDF slide deck for the demo, written by hand (no external tools): coloured
//! backgrounds, a title and a subtitle per slide, standard PDF fonts (Helvetica, not embedded).
//! Rendered by whichever PDF renderer is available (PDFium or the poppler fallback).

/// (background RGB 0…1, title, subtitle)
const SLIDES: &[([f32; 3], &str, &str)] = &[
    (
        [0.10, 0.20, 0.45],
        "Orpheus demo",
        "Slide 1 of 4 - PDF document cue",
    ),
    (
        [0.45, 0.12, 0.20],
        "Next slide",
        "Clicker: PageDown / Right / Space",
    ),
    (
        [0.10, 0.38, 0.22],
        "Black / white screen",
        "Keys B and W - like PowerPoint",
    ),
    ([0.25, 0.25, 0.28], "Thank you", "Slide 4 of 4 - end: hold"),
];

const W: f32 = 960.0;
const H: f32 = 540.0;

/// Escape a string for a PDF literal `( … )` (ASCII only).
fn lit(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii)
        .flat_map(|c| match c {
            '(' | ')' | '\\' => vec!['\\', c],
            c => vec![c],
        })
        .collect()
}

fn content(bg: [f32; 3], title: &str, subtitle: &str, n: usize) -> String {
    let [r, g, b] = bg;
    format!(
        "{r} {g} {b} rg 0 0 {W} {H} re f\n\
         1 1 1 rg 60 250 840 4 re f\n\
         BT /F1 64 Tf 1 1 1 rg 60 290 Td ({}) Tj ET\n\
         BT /F2 30 Tf 0.9 0.9 0.9 rg 60 200 Td ({}) Tj ET\n\
         BT /F2 18 Tf 0.8 0.8 0.8 rg 880 30 Td ({n}) Tj ET\n",
        lit(title),
        lit(subtitle),
    )
}

/// The deck as PDF bytes.
pub(super) fn slides_pdf() -> Vec<u8> {
    let n = SLIDES.len();
    // 1 catalog, 2 pages, 3 font bold, 4 font regular, then (page, content) pairs
    let mut objs: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {n} >>",
            (0..n)
                .map(|i| format!("{} 0 R", 5 + 2 * i))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>"
            .into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    ];
    for (i, (bg, title, sub)) in SLIDES.iter().enumerate() {
        let stream = content(*bg, title, sub, i + 1);
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
            6 + 2 * i
        ));
        objs.push(format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::with_capacity(objs.len());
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn deck_is_a_well_formed_pdf() {
        let pdf = slides_pdf();
        let text = String::from_utf8(pdf.clone()).unwrap();
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains(&format!("/Count {}", SLIDES.len())));
        // every xref offset points at "<n> 0 obj"
        let xref_at: usize = text
            .rsplit("startxref\n")
            .next()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let offsets: Vec<usize> = text[xref_at..]
            .lines()
            .skip(3)
            .take_while(|l| l.ends_with(" n "))
            .map(|l| l[..10].parse().unwrap())
            .collect();
        assert_eq!(offsets.len(), 4 + 2 * SLIDES.len());
        for (i, off) in offsets.iter().enumerate() {
            assert!(text[*off..].starts_with(&format!("{} 0 obj", i + 1)));
        }
        assert_eq!(lit("a(b)\\"), "a\\(b\\)\\\\");
    }
}
