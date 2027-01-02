//! The worker end to end: a request in, a file on disk and an event out.
//! Fixtures are the docling.rs conformance corpus, which lives in a clone
//! beside this repository on David's machine and nowhere in CI; every test
//! drawing on it skips, loudly, when it is absent. The PDF tests also need
//! the models under `.models/`, which `packaging/fetch-models.sh` puts there.
//!
//! The tests at the end draw on `packaging/demo/documents` instead, which is
//! in the tree, so they run wherever the models are - and on the Apple
//! silicon runner they are the only conversion the release architecture ever
//! gets before a person walks it through, since the Mac lane is an Intel
//! machine the release build cannot run on.
//!
//! Author: David M. Anderson
//! Built with AI assistance (Claude, Anthropic)

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use duckling::{Destination, Event, JobId, OutputFormat, Request, Worker};

fn corpus() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    let dir = Path::new(&home).join("clones/docling.rs/tests/data");
    dir.is_dir().then_some(dir)
}

fn fresh_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("duckling-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Submit one request and wait for its outcome.
fn convert(source: &Path, format: OutputFormat, into: &Path) -> Result<duckling::Outcome, String> {
    convert_as(source, format, into, false)
}

/// The same, choosing the PDF pipeline's mode.
fn convert_as(
    source: &Path,
    format: OutputFormat,
    into: &Path,
    prefer_text_layer: bool,
) -> Result<duckling::Outcome, String> {
    let worker = Worker::spawn(|| {});
    worker.submit(Request {
        id: JobId(1),
        source: source.to_path_buf(),
        format,
        destination: Destination::Folder(into.to_path_buf()),
        prefer_text_layer,
    });
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        for event in worker.poll() {
            if let Event::Finished(JobId(1), result) = event {
                return result;
            }
        }
        assert!(Instant::now() < deadline, "no outcome within five minutes");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn docx_to_markdown_writes_a_file_with_the_table() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    let out = fresh_dir("docx");
    let outcome = convert(
        &corpus.join("docx/sources/word_tables.docx"),
        OutputFormat::Markdown,
        &out,
    )
    .unwrap();
    assert_eq!(outcome.output, out.join("word_tables.md"));
    let text = std::fs::read_to_string(&outcome.output).unwrap();
    assert!(text.contains('|'), "no table in the Markdown");
    assert_eq!(text, outcome.preview);
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn xlsx_to_doclang_writes_an_archive_and_previews_the_xml() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    let out = fresh_dir("xlsx");
    let outcome = convert(
        &corpus.join("xlsx/sources/xlsx_05_table_with_title.xlsx"),
        OutputFormat::DoclangArchive,
        &out,
    )
    .unwrap();
    let bytes = std::fs::read(&outcome.output).unwrap();
    assert_eq!(&bytes[..2], b"PK", "a .dclx is a zip");
    assert!(
        outcome.preview.contains("<doclang"),
        "preview is the DocLang XML"
    );
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn docx_to_doclang_writes_the_markup_bare() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    let out = fresh_dir("dclg");
    let outcome = convert(
        &corpus.join("docx/sources/word_tables.docx"),
        OutputFormat::Doclang,
        &out,
    )
    .unwrap();
    assert_eq!(outcome.output, out.join("word_tables.dclg"));
    let text = std::fs::read_to_string(&outcome.output).unwrap();
    assert!(text.contains("<doclang"), "{}", &text[..80.min(text.len())]);
    assert!(text.ends_with('\n'));
    assert_eq!(text, outcome.preview);
    std::fs::remove_dir_all(&out).unwrap();
}

/// The sibling conversions: a spreadsheet into the other ecosystem's
/// spreadsheet, a deck into the other ecosystem's deck. Part names are
/// waddle's own, from the writers in `waddle-core/src/{ods,odp,xlsx,pptx}`.
///
/// These draw on `packaging/demo/documents`, which is in the tree, so they
/// run wherever the models do rather than only where the corpus is.
#[test]
fn a_spreadsheet_and_a_deck_convert_into_their_siblings() {
    for (source, format, first_part, part) in [
        (
            "sample-log.xlsx",
            OutputFormat::Ods,
            "mimetype",
            "content.xml",
        ),
        (
            "orientation-deck.pptx",
            OutputFormat::Odp,
            "mimetype",
            "content.xml",
        ),
    ] {
        let out = fresh_dir(format.extension());
        let source = Path::new("packaging/demo/documents").join(source);
        let outcome = convert(&source, format, &out).unwrap();
        let stem = source.file_stem().unwrap().to_string_lossy();
        assert_eq!(
            outcome.output,
            out.join(format!("{stem}.{}", format.extension()))
        );
        let bytes = std::fs::read(&outcome.output).unwrap();
        assert_eq!(&bytes[..2], b"PK", "a package is a zip");
        let names = zip_names(&bytes);
        for want in [first_part, part] {
            assert!(names.iter().any(|n| n == want), "{format:?} lacks {want}");
        }
        std::fs::remove_dir_all(&out).unwrap();
    }
}

/// The demo set has no ODP either, so the deck goes there and back.
#[test]
fn an_opendocument_presentation_converts_to_pptx() {
    let out = fresh_dir("pptx");
    let source = Path::new("packaging/demo/documents/orientation-deck.pptx");
    let odp = convert(source, OutputFormat::Odp, &out).unwrap();
    let pptx = convert(&odp.output, OutputFormat::Pptx, &out).unwrap();
    assert_eq!(pptx.output, out.join("orientation-deck.pptx"));
    let names = zip_names(&std::fs::read(&pptx.output).unwrap());
    for want in ["[Content_Types].xml", "ppt/presentation.xml"] {
        assert!(names.iter().any(|n| n == want), "no {want}");
    }
    let slides = |names: &[String]| {
        let slides = names.iter().filter(|n| n.starts_with("ppt/slides/slide"));
        slides.count()
    };
    let original = zip_names(&std::fs::read(source).unwrap());
    assert_eq!(slides(&names), slides(&original));
    let again = convert(&pptx.output, OutputFormat::Markdown, &out).unwrap();
    for line in pptx.preview.lines().filter(|l| l.starts_with("# ")) {
        assert!(again.preview.contains(line), "{line} in {}", again.preview);
    }
    std::fs::remove_dir_all(&out).unwrap();
}

/// ODS to XLSX, which the demo set has no source for. The
/// fixture is under `odf/`, not a directory of its own.
#[test]
fn an_opendocument_spreadsheet_converts_to_xlsx() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    let out = fresh_dir("xlsx");
    let outcome = convert(
        &corpus.join("odf/sources/odf_table_with_title_01.ods"),
        OutputFormat::Xlsx,
        &out,
    )
    .unwrap();
    assert_eq!(outcome.output, out.join("odf_table_with_title_01.xlsx"));
    let bytes = std::fs::read(&outcome.output).unwrap();
    assert_eq!(&bytes[..2], b"PK", "a package is a zip");
    let names = zip_names(&bytes);
    for want in ["[Content_Types].xml", "xl/workbook.xml"] {
        assert!(names.iter().any(|n| n == want), "no {want}");
    }
    std::fs::remove_dir_all(&out).unwrap();
}

/// The office packages come from waddle, which writes the picture bytes
/// docling read into the package; the preview is the document as Markdown.
#[test]
fn docx_to_odt_and_docx_write_packages_with_the_picture() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    for (format, first_part, picture_part) in [
        (OutputFormat::Odt, "mimetype", "Pictures/image1.png"),
        (
            OutputFormat::Docx,
            "[Content_Types].xml",
            "word/media/image1.png",
        ),
    ] {
        let out = fresh_dir(format.extension());
        let outcome = convert(&corpus.join("docx/sources/word_sample.docx"), format, &out).unwrap();
        assert_eq!(
            outcome.output,
            out.join(format!("word_sample.{}", format.extension()))
        );
        let bytes = std::fs::read(&outcome.output).unwrap();
        assert_eq!(&bytes[..2], b"PK", "a package is a zip");
        let holds = |name: &str| bytes.windows(name.len()).any(|w| w == name.as_bytes());
        assert!(holds(first_part), "{format:?} lacks {first_part}");
        assert!(holds(picture_part), "{format:?} lacks the picture");
        assert!(
            outcome.preview.contains("Swimming in the lake"),
            "{}",
            outcome.preview
        );
        assert!(outcome.notes.is_empty(), "{:?}", outcome.notes);
        std::fs::remove_dir_all(&out).unwrap();
    }
}

/// What waddle leaves out of a package is a note on the result: here a table
/// cannot hold the document's prose.
#[test]
fn what_a_package_leaves_out_is_a_note() {
    let out = fresh_dir("left-out");
    let source = out.join("prose.html");
    std::fs::write(
        &source,
        "<p>prose</p><table><tr><td>a</td><td>b</td></tr></table>",
    )
    .unwrap();
    let outcome = convert(&source, OutputFormat::Xlsx, &out).unwrap();
    assert!(
        outcome
            .notes
            .iter()
            .any(|n| n.starts_with("Not carried into the package: paragraph")),
        "{:?}",
        outcome.notes
    );
    std::fs::remove_dir_all(&out).unwrap();
}

/// No output holds a slide's recording, so every one says it was left out.
#[test]
fn a_recording_left_out_is_a_note_in_every_output() {
    let out = fresh_dir("recording");
    for (file, element) in [("clip.mp4", "videoFile"), ("clip.mp3", "audioFile")] {
        for (recordings, note) in [
            (0, None),
            (1, Some("Video or sound left out")),
            (2, Some("Video or sound left out (2)")),
        ] {
            let source = out.join("deck.pptx");
            std::fs::write(&source, deck_playing(file, element, recordings)).unwrap();
            for format in OutputFormat::ALL {
                let outcome = convert(&source, format, &out).unwrap();
                let found: Vec<&str> = outcome
                    .notes
                    .iter()
                    .map(String::as_str)
                    .filter(|n| n.contains("recording") || n.contains("Video or sound"))
                    .collect();
                assert_eq!(
                    found,
                    Vec::from_iter(note),
                    "{file} x{recordings} to {format:?}"
                );
            }
        }
    }
    std::fs::remove_dir_all(&out).unwrap();
}

/// A one-slide deck that plays `file` in `count` picture shapes. The reader
/// records where a recording is and never opens it, so its bytes are filler.
fn deck_playing(file: &str, element: &str, count: usize) -> Vec<u8> {
    const NAMESPACES: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
    const RELATIONSHIP: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let relationships = |entries: &[(&str, &str, &str)]| {
        let entries: String = entries
            .iter()
            .map(|(id, kind, target)| {
                format!(
                    r#"<Relationship Id="{id}" Type="{RELATIONSHIP}/{kind}" Target="{target}"/>"#
                )
            })
            .collect();
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{entries}</Relationships>"#
        )
    };
    let shape = format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="2" name="clip"/><p:cNvPicPr/><p:nvPr><a:{element} r:link="rId1"/></p:nvPr></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="900000" cy="900000"/></a:xfrm></p:spPr></p:pic>"#
    );
    let slide = format!(
        "<p:sld {NAMESPACES}><p:cSld><p:spTree>{}</p:spTree></p:cSld></p:sld>",
        shape.repeat(count)
    );
    let presentation = format!(
        r#"<p:presentation {NAMESPACES}><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/></p:presentation>"#
    );
    let package_rels = relationships(&[("rId1", "officeDocument", "ppt/presentation.xml")]);
    let deck_rels = relationships(&[("rId1", "slide", "slides/slide1.xml")]);
    let recording = format!("../media/{file}");
    let slide_rels = relationships(&[
        ("rId1", element.trim_end_matches("File"), &recording),
        ("rId2", "image", "../media/poster.png"),
    ]);
    let poster = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("packaging/windows/assets/Square44x44Logo.targetsize-16.png"),
    )
    .unwrap();
    let media = format!("ppt/media/{file}");
    let parts: [(&str, &[u8]); 8] = [
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/></Types>"#,
        ),
        ("_rels/.rels", package_rels.as_bytes()),
        ("ppt/presentation.xml", presentation.as_bytes()),
        ("ppt/_rels/presentation.xml.rels", deck_rels.as_bytes()),
        ("ppt/slides/slide1.xml", slide.as_bytes()),
        ("ppt/slides/_rels/slide1.xml.rels", slide_rels.as_bytes()),
        (&media, b"filler"),
        ("ppt/media/poster.png", &poster),
    ];
    docling::dclx::zip_bytes(parts)
}

#[test]
fn an_unreadable_extension_fails_rather_than_panics() {
    let out = fresh_dir("unknown");
    let source = out.join("thing.xyz");
    std::fs::write(&source, b"?").unwrap();
    let err = convert(&source, OutputFormat::Markdown, &out).unwrap_err();
    assert!(err.contains(".xyz"), "{err}");
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn pdf_through_the_pipeline_finds_headings() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    if !pipeline_available() {
        return;
    }
    let out = fresh_dir("pdf");
    let outcome = convert(
        &corpus.join("pdf/sources/normal_4pages.pdf"),
        OutputFormat::Markdown,
        &out,
    )
    .unwrap();
    let text = std::fs::read_to_string(&outcome.output).unwrap();
    assert!(
        text.contains("## "),
        "the layout model should have produced headings:\n{text}"
    );
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn pdf_to_archive_carries_one_page_image_per_page() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    if !pipeline_available() {
        return;
    }
    let out = fresh_dir("pdf-dclx");
    let outcome = convert(
        &corpus.join("pdf/sources/normal_4pages.pdf"),
        OutputFormat::DoclangArchive,
        &out,
    )
    .unwrap();
    assert!(outcome.notes.is_empty(), "{:?}", outcome.notes);
    let names = zip_names(&std::fs::read(&outcome.output).unwrap());
    assert_eq!(
        outcome.preview.matches("<page_break/>").count(),
        3,
        "three breaks for four pages"
    );
    for n in 1..=4 {
        assert!(names.contains(&format!("pages/{n}.png")), "{names:?}");
    }
    assert!(!names.contains(&"pages/5.png".to_owned()));
    std::fs::remove_dir_all(&out).unwrap();
}

/// A scan package whose second page image does not decode converts its
/// first page, and the result says which page was left out and why.
#[test]
fn a_skipped_page_is_named_in_the_notes() {
    if !pipeline_available() {
        return;
    }
    let out = fresh_dir("mets-skipped");
    let outcome = convert(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/skipped-page.tar.gz"),
        OutputFormat::Markdown,
        &out,
    )
    .unwrap();
    assert_eq!(outcome.status, docling::ConversionStatus::PartialSuccess);
    assert!(
        outcome
            .notes
            .iter()
            .any(|n| n.starts_with("Page 2 failed to parse: image 00000002 cannot be read")),
        "{:?}",
        outcome.notes
    );
    std::fs::remove_dir_all(&out).unwrap();
}

/// Typst's pictures go in a folder named for the `.typ`, and a second
/// conversion into the same folder takes a new name for both rather than
/// overwriting the first one's numbered pictures.
#[test]
fn typst_writes_its_pictures_in_a_folder_of_its_own() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    let out = fresh_dir("typst-pictures");
    let source = corpus.join("docx/sources/word_sample.docx");
    let first = convert(&source, OutputFormat::Typst, &out).unwrap();
    let second = convert(&source, OutputFormat::Typst, &out).unwrap();
    assert_eq!(first.output, out.join("word_sample.typ"));
    assert_eq!(second.output, out.join("word_sample (1).typ"));
    for (outcome, folder) in [
        (&first, "word_sample_artifacts"),
        (&second, "word_sample (1)_artifacts"),
    ] {
        let typ = std::fs::read_to_string(&outcome.output).unwrap();
        let named: Vec<&str> = typ
            .split("image(\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();
        assert!(
            !named.is_empty(),
            "word_sample.docx carries pictures:\n{typ}"
        );
        for name in named {
            assert!(name.starts_with(&format!("{folder}/")), "{name}");
            assert!(out.join(name).is_file(), "{name} named but not written");
        }
    }
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn docx_with_pictures_writes_assets_beside_bare_doclang() {
    let Some(corpus) = corpus() else {
        eprintln!("skipped: no docling.rs corpus");
        return;
    };
    let out = fresh_dir("dclg-assets");
    let outcome = convert(
        &corpus.join("docx/sources/word_sample.docx"),
        OutputFormat::Doclang,
        &out,
    )
    .unwrap();
    let xml = std::fs::read_to_string(&outcome.output).unwrap();
    let named: Vec<&str> = xml
        .split("<src uri=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|u| u.starts_with("assets/"))
        .collect();
    assert!(
        !named.is_empty(),
        "word_sample.docx carries pictures; the markup names none:\n{}",
        &xml[..600.min(xml.len())]
    );
    for name in named {
        let path = out.join(name);
        assert!(path.is_file(), "{} named but not written", path.display());
        assert!(
            std::fs::read(&path).unwrap().starts_with(b"\x89PNG"),
            "{name} is not PNG"
        );
    }
    std::fs::remove_dir_all(&out).unwrap();
}

fn zip_names(bytes: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut i = 0;
    while i + 46 <= bytes.len() {
        if bytes[i..i + 4] == [0x50, 0x4b, 0x01, 0x02] {
            let n = u16::from_le_bytes([bytes[i + 28], bytes[i + 29]]) as usize;
            names.push(String::from_utf8_lossy(&bytes[i + 46..i + 46 + n]).into_owned());
            i += 46 + n;
        } else {
            i += 1;
        }
    }
    names
}

/// The invented documents under `packaging/demo`, which are in the tree.
fn demo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/demo/documents")
}

/// Whether the PDF pipeline can run here: the models fetched, and an ONNX
/// Runtime in the binary to run them, which the `intel-mac` build has not.
fn pipeline_available() -> bool {
    if cfg!(feature = "intel-mac") {
        eprintln!("skipped: built without ONNX Runtime");
        return false;
    }
    let fetched = Path::new(".models/layout_heron_int8.onnx").exists();
    if !fetched {
        eprintln!("skipped: models not fetched");
    }
    fetched
}

#[test]
fn demo_word_file_converts_with_its_table() {
    let out = fresh_dir("demo-docx");
    let outcome = convert(
        &demo().join("field-notes.docx"),
        OutputFormat::Markdown,
        &out,
    )
    .unwrap();
    let text = std::fs::read_to_string(&outcome.output).unwrap();
    assert!(text.contains('|'), "no table in the Markdown:\n{text}");
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn demo_digital_pdf_converts_through_the_layout_model() {
    if !pipeline_available() {
        return;
    }
    let out = fresh_dir("demo-pdf");
    let outcome = convert(
        &demo().join("site-survey-report.pdf"),
        OutputFormat::Markdown,
        &out,
    )
    .unwrap();
    let text = std::fs::read_to_string(&outcome.output).unwrap();
    assert!(text.contains("## "), "no headings:\n{text}");
    assert!(text.contains('|'), "no table:\n{text}");
    std::fs::remove_dir_all(&out).unwrap();
}

/// Preferring the text layer: the same digital PDF, read from it with no
/// model loaded. The words survive; the structure the layout model finds
/// does not, which is the trade the checkbox offers.
#[test]
fn text_layer_keeps_the_words_and_drops_the_structure() {
    if !pipeline_available() {
        return;
    }
    let out = fresh_dir("text-layer");
    let outcome = convert_as(
        &demo().join("site-survey-report.pdf"),
        OutputFormat::Markdown,
        &out,
        true,
    )
    .unwrap();
    let text = std::fs::read_to_string(&outcome.output).unwrap();
    assert!(!text.trim().is_empty(), "the text layer came back empty");
    assert!(
        !text.contains("## "),
        "headings without the layout model:\n{text}"
    );
    assert!(outcome.notes.is_empty(), "{:?}", outcome.notes);
    std::fs::remove_dir_all(&out).unwrap();
}

/// A scan has no text layer to prefer, so it goes through OCR as it would
/// with the checkbox clear.
#[test]
fn text_layer_preference_still_reads_a_scan() {
    if !pipeline_available() {
        return;
    }
    let out = fresh_dir("text-layer-scan");
    let outcome = convert_as(
        &demo().join("scanned-notice.pdf"),
        OutputFormat::Markdown,
        &out,
        true,
    )
    .unwrap();
    let text = std::fs::read_to_string(&outcome.output)
        .unwrap()
        .to_lowercase();
    assert!(
        text.contains("gauge board") && text.contains("meadow gate"),
        "the notice did not come back through OCR:\n{text}"
    );
    std::fs::remove_dir_all(&out).unwrap();
}

/// The one document in the set that proves the models are there: no text
/// layer, so it comes back through OCR or not at all.
#[test]
fn demo_scanned_pdf_comes_back_through_ocr() {
    if !pipeline_available() {
        return;
    }
    let out = fresh_dir("demo-scan");
    let outcome = convert(
        &demo().join("scanned-notice.pdf"),
        OutputFormat::Markdown,
        &out,
    )
    .unwrap();
    let text = std::fs::read_to_string(&outcome.output)
        .unwrap()
        .to_lowercase();
    assert!(
        text.contains("gauge board") && text.contains("meadow gate"),
        "the notice did not come back through OCR:\n{text}"
    );
    std::fs::remove_dir_all(&out).unwrap();
}

/// The package ships one TableFormer decoder and one encoder, and which files
/// those are is docling.rs's choice rather than ours: `resolved_paths` walks a
/// preference order per stage. The candidates behind the chosen ones are not
/// fetched, so a docling.rs that reordered a preference, or withdrew an
/// export, would resolve to a file no package carries and every table would
/// fail at run time. Ask it what it resolved.
///
/// `entry.found` alone catches a withdrawal and not a promotion: a candidate
/// added *above* the shipped file leaves the shipped one resolving and found.
/// So each stage names the file it must resolve to. These are the reduced
/// precision files (DESIGN.md §2), which `DOCLING_RS_FP32` and a GPU provider
/// both drop from the candidates; this test runs with neither.
#[test]
fn every_model_the_pipeline_resolves_is_one_the_package_ships() {
    if !pipeline_available() {
        return;
    }
    // docling.rs lists its optional pdfium renderer whether or not it is built,
    // and its text-line orientation model whether or not it is turned on; the
    // pipeline here leaves it off.
    for entry in docling::model_inventory()
        .into_iter()
        .filter(|e| e.stage != "pdfium" && e.stage != "ocr.textline_ori")
    {
        assert!(
            entry.found,
            "docling.rs resolves {} to {}, which packaging/fetch-models.sh \
             does not fetch",
            entry.stage, entry.path
        );
    }
    for (stage, file) in [
        ("tableformer.decoder", "decoder_int8.onnx"),
        ("tableformer.encoder", "encoder_fp16.onnx"),
    ] {
        let entry = docling::model_inventory()
            .into_iter()
            .find(|e| e.stage == stage)
            .unwrap_or_else(|| panic!("the inventory names {stage}"));
        assert!(
            entry.path.ends_with(file),
            "{stage} resolved to {}, not the {file} the package ships",
            entry.path
        );
    }
}
