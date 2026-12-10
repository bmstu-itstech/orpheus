//! Prepare only pages with embedded media. The PDF remains the source for still previews.
use super::*;
use crate::{backend::BackendDocument, util};
use std::{
    fs,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub(crate) fn movie_name(page: u32, repeat: bool) -> String {
    format!("slide-{page}{}.mp4", if repeat { "-loop" } else { "" })
}

#[derive(Default)]
struct Shape {
    media: Option<String>,
    gif: Option<String>,
    rect: [f64; 4],
}

fn number(e: &BytesStart<'_>, key: &[u8]) -> Result<f64, DocsError> {
    Ok(attr(e, |k| k == key)?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0))
}

fn shapes(xml: &str, part: &str, rels: &HashMap<String, Rel>) -> Result<Vec<Shape>, DocsError> {
    let mut r = Reader::from_str(xml);
    let mut out = vec![];
    let mut pic = None;
    loop {
        match r.read_event().map_err(xml_err)? {
            Event::Start(e) if e.local_name().as_ref() == b"pic" => pic = Some(Shape::default()),
            Event::End(e) if e.local_name().as_ref() == b"pic" => {
                if let Some(p) = pic.take().filter(|p| p.media.is_some() || p.gif.is_some()) {
                    out.push(p);
                }
            }
            Event::Start(e) | Event::Empty(e) => {
                let tag = e.local_name();
                if let Some(p) = pic.as_mut() {
                    match tag.as_ref() {
                        b"off" => {
                            p.rect[0] = number(&e, b"x")?;
                            p.rect[1] = number(&e, b"y")?;
                        }
                        b"ext" if attr(&e, |k| k == b"cx")?.is_some() => {
                            p.rect[2] = number(&e, b"cx")?;
                            p.rect[3] = number(&e, b"cy")?;
                        }
                        _ => {}
                    }
                }
                if matches!(
                    tag.as_ref(),
                    b"blip" | b"videoFile" | b"audioFile" | b"wavAudioFile" | b"media" | b"snd"
                ) {
                    let Some(id) = attr(&e, |k| k.ends_with(b":embed") || k.ends_with(b":link"))?
                    else {
                        continue;
                    };
                    let Some(rel) = rels.get(&id) else { continue };
                    let path = resolve_target(part, &rel.target);
                    if !path.starts_with("ppt/media/") {
                        continue;
                    }
                    if tag.as_ref() == b"blip" {
                        if let Some(p) = pic
                            .as_mut()
                            .filter(|_| path.to_ascii_lowercase().ends_with(".gif"))
                        {
                            p.gif = Some(path);
                        }
                    } else if let Some(p) = pic.as_mut() {
                        p.media = Some(path);
                    } else {
                        out.push(Shape {
                            media: Some(path),
                            ..Default::default()
                        });
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

fn tool(name: &str) -> Command {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let dir = std::env::var_os("ORPHEUS_FFMPEG")
        .map(PathBuf::from)
        .map(|p| {
            if p.is_file() {
                p.parent().unwrap_or(&p).to_owned()
            } else {
                p
            }
        });
    Command::new(dir.map_or_else(|| PathBuf::from(&exe), |d| d.join(&exe)))
}

fn run(cmd: Command, work: &Path, cancel: &AtomicBool, timeout: Duration) -> Result<(), DocsError> {
    match util::run_with_deadline(
        cmd,
        &work.join("out"),
        &work.join("err"),
        timeout,
        cancel,
        &mut |_| {},
    )? {
        util::WaitOutcome::Exited(s) if s.success() => Ok(()),
        util::WaitOutcome::Cancelled => Err(DocsError::Cancelled),
        _ => Err(DocsError::ConversionFailed(format!(
            "media conversion failed: {}",
            util::tail(&work.join("err"), 512)
        ))),
    }
}

pub(crate) fn prepare_movies(
    source: &Path,
    notes: &PptxNotes,
    doc: &dyn BackendDocument,
    work: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
    warnings: &mut Vec<String>,
) -> Result<(), DocsError> {
    let mut zip = zip::ZipArchive::new(fs::File::open(source)?).map_err(xml_err)?;
    let mut reader = read_part(&mut zip, "ppt/presentation.xml")?.unwrap_or_default();
    let mut r = Reader::from_str(&reader);
    let mut dims = [0., 0.];
    loop {
        match r.read_event().map_err(xml_err)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"sldSz" => {
                dims = [number(&e, b"cx")?, number(&e, b"cy")?];
                break;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    for (i, slide) in notes.slides.iter().filter(|s| !s.hidden).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(DocsError::Cancelled);
        }
        reader = read_part(&mut zip, &slide.part)?.unwrap_or_default();
        let rels =
            parse_rels(&read_part(&mut zip, &rels_part_of(&slide.part))?.unwrap_or_default())?;
        let shapes = shapes(&reader, &slide.part, &rels)?;
        if shapes.is_empty() {
            continue;
        }
        let dir = util::unique_dir(work, "slide-media")?;
        let result = encode(
            &mut zip, &shapes, dims, doc, i as u32, &dir, cancel, timeout,
        );
        match result {
            Ok(repeat) => {
                let movies = work.join("movies");
                fs::create_dir_all(&movies)?;
                fs::rename(
                    dir.join("slide.mp4"),
                    movies.join(movie_name(i as u32 + 1, repeat)),
                )?;
            }
            Err(DocsError::Cancelled) => return Err(DocsError::Cancelled),
            Err(e) => {
                tracing::warn!(page = i + 1, "{e}");
                warnings.push(format!("Slide {}: {e}; showing still image.", i + 1));
            }
        }
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn encode<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    shapes: &[Shape],
    dims: [f64; 2],
    doc: &dyn BackendDocument,
    page: u32,
    dir: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<bool, DocsError> {
    if shapes.len() > 32 {
        return Err(DocsError::Limit("too many media objects on slide".into()));
    }
    let (pw, ph) = doc.page_size(page)?;
    let (w, h) = crate::fit::fit_inside(pw, ph, 1920, 1080)
        .ok_or_else(|| DocsError::Corrupt("invalid page size".into()))?;
    let (w, h) = ((w & !1).max(2), (h & !1).max(2));
    let base = doc.render(page, w, h)?;
    fs::write(dir.join("base.rgba"), &base.pixels)?;
    let mut cmd = tool("ffmpeg");
    cmd.current_dir(dir).args([
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-stream_loop",
        "-1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-video_size",
        &format!("{w}x{h}"),
        "-framerate",
        "25",
        "-i",
        "base.rgba",
    ]);
    let mut filters = Vec::new();
    let mut visual = "0:v".to_string();
    let mut audio = vec![];
    let mut duration = 0_f64;
    let mut repeat = true;
    let mut budget = 512 * 1024 * 1024_u64;
    for (i, s) in shapes.iter().enumerate() {
        let path = s
            .media
            .as_ref()
            .or(s.gif.as_ref())
            .ok_or_else(|| DocsError::Corrupt("empty media".into()))?;
        let gif = s.media.is_none();
        repeat &= gif;
        let mut entry = zip.by_name(path).map_err(xml_err)?;
        let size = entry.size();
        if size > budget {
            return Err(DocsError::Limit(
                "embedded media exceeds 512 MiB per slide".into(),
            ));
        }
        budget -= size;
        let file = format!("input-{i}");
        if std::io::copy(
            &mut entry.by_ref().take(size + 1),
            &mut fs::File::create(dir.join(&file))?,
        )? != size
        {
            return Err(DocsError::Corrupt("invalid media size".into()));
        }
        let safe = [
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov,matroska,webm,avi,asf,mpeg,mpegts,mp3,wav,aac,flac,ogg,gif,aiff",
        ];
        let mut probe = tool("ffprobe");
        probe
            .current_dir(dir)
            .args(["-v", "error"])
            .args(safe)
            .args([
                "-show_entries",
                "format=duration:stream=codec_type",
                "-of",
                "json",
                &file,
            ]);
        run(probe, dir, cancel, timeout)?;
        let info: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("out"))?).map_err(xml_err)?;
        let seconds = info["format"]["duration"]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0. && *v <= 3600.)
            .ok_or_else(|| DocsError::Limit("unsupported media duration".into()))?;
        duration = duration.max(seconds);
        let has = |kind| {
            info["streams"]
                .as_array()
                .is_some_and(|ss| ss.iter().any(|s| s["codec_type"] == kind))
        };
        if gif {
            cmd.args(["-stream_loop", "-1"]);
        }
        cmd.args(safe).args(["-i", &file]);
        let n = i + 1;
        if has("video") && dims.iter().all(|d| *d > 0.) && s.rect[2] > 0. && s.rect[3] > 0. {
            let [x, y, sw, sh] = s.rect;
            let sx = w as f64 / dims[0];
            let sy = h as f64 / dims[1];
            filters.push(format!(
                "[{n}:v]scale={}:{}[v{n}];[{visual}][v{n}]overlay={}:{}[p{n}]",
                (sw * sx).round().clamp(1., 4096.) as u32,
                (sh * sy).round().clamp(1., 4096.) as u32,
                (x * sx).round() as i32,
                (y * sy).round() as i32
            ));
            visual = format!("p{n}");
        }
        if has("audio") {
            audio.push(format!("[{n}:a:0]"));
        }
    }
    if !audio.is_empty() {
        filters.push(format!(
            "{}amix=inputs={}:duration=longest[a]",
            audio.join(""),
            audio.len()
        ));
    }
    if !filters.is_empty() {
        cmd.args(["-filter_complex", &filters.join(";")]);
    }
    cmd.args([
        "-map",
        &if visual == "0:v" {
            visual
        } else {
            format!("[{visual}]")
        },
    ]);
    if !audio.is_empty() {
        cmd.args(["-map", "[a]", "-c:a", "aac"]);
    }
    cmd.args([
        "-t",
        &duration.to_string(),
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        "-pix_fmt",
        "yuv420p",
        "slide.mp4",
    ]);
    run(cmd, dir, cancel, timeout)?;
    Ok(repeat)
}
