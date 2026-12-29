//! What docling.rs leaves to the caller when the output is DocLang: the
//! picture assets the markup names, and the archive that carries them with the
//! page images.
//!
//! The DocLang specification's archive is `document.xml` plus optional
//! `pages/N.png` and `assets/`, page N being the markup's Nth segment between
//! `<page_break/>`s. docling.rs's own archive writer emits the markup alone.
//! DESIGN.md §4.
//!
//! Author: David M. Anderson
//! Built with AI assistance (Claude, Anthropic)

use docling::DoclingDocument;

/// The source's page images, when the markup has one segment for each.
/// docling-core writes a break for every page the source declares, blank ones
/// too, so segment N is page N. `None` when the counts differ: an image beside
/// the wrong text is worse than none.
pub fn segment_images(xml: &str, pages: Pages) -> Option<Pages> {
    (pages.len() == page_count(xml)).then_some(pages)
}

/// How many pages the markup declares: the breaks plus one. The archive may
/// carry no page image beyond this count.
pub fn page_count(xml: &str) -> usize {
    xml.matches("<page_break/>").count() + 1
}

/// The markup and the `assets/…png` files it names, each as PNG. docling.rs
/// returns PNG and JPEG pictures as PNG and any other encoding as its own
/// bytes; those are re-encoded, because the name says `.png` and a reader is
/// entitled to believe it. A picture that decodes as nothing is left out.
pub fn export(document: &DoclingDocument) -> (String, Vec<(String, Vec<u8>)>) {
    let (xml, assets) = document.export_to_doclang_with_assets();
    let assets = assets
        .into_iter()
        .filter_map(|(name, bytes)| Some((name, as_png(&bytes)?)))
        .collect();
    (xml, assets)
}

/// The bytes as PNG: unchanged when they already are, re-encoded when they
/// decode as something else, and `None` when they decode as nothing.
pub fn as_png(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(bytes.to_vec());
    }
    let decoded = image::load_from_memory(bytes).ok()?;
    let mut out = std::io::Cursor::new(Vec::new());
    decoded.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// One page image per entry, numbered from 1, as PNG.
pub type Pages = Vec<Vec<u8>>;

/// The archive: the two OPC parts docling.rs's writer emits, byte for byte
/// the reference package's, then `document.xml`, then the pages and assets.
/// Pages beyond what the markup declares are dropped, since the
/// specification says a page file past the last segment is out of bounds.
pub fn archive(xml: &str, pages: &Pages, assets: &[(String, Vec<u8>)]) -> Vec<u8> {
    let document = format!("{xml}\n");
    let allowed = page_count(xml);
    let mut entries: Vec<(String, &[u8])> = vec![
        ("[Content_Types].xml".to_owned(), CONTENT_TYPES.as_bytes()),
        ("_rels/.rels".to_owned(), RELS.as_bytes()),
        ("document.xml".to_owned(), document.as_bytes()),
    ];
    for (i, png) in pages.iter().take(allowed).enumerate() {
        entries.push((format!("pages/{}.png", i + 1), png.as_slice()));
    }
    for (name, bytes) in assets {
        entries.push((name.clone(), bytes.as_slice()));
    }
    docling::dclx::zip_bytes(entries.iter().map(|(n, b)| (n.as_str(), *b)))
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Default Extension="jpg" ContentType="image/jpeg"/>
  <Default Extension="jpeg" ContentType="image/jpeg"/>
  <Default Extension="webp" ContentType="image/webp"/>
  <Override PartName="/document.xml" ContentType="application/vnd.doclang.document+xml"/>
</Types>
"#;

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1"
    Type="http://doclang.ai/ns/package/2026/relationships/document"
    Target="document.xml"/>
</Relationships>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use docling::Node;

    fn page(n: usize) -> Node {
        Node::PageInfo {
            page_no: n,
            width: 612.0,
            height: 792.0,
        }
    }

    fn pages_doc(nodes: Vec<Node>) -> DoclingDocument {
        let mut doc = DoclingDocument::new("t");
        *doc.nodes_mut() = nodes;
        doc
    }

    fn text(t: &str) -> Node {
        Node::Paragraph { text: t.into() }
    }

    #[test]
    fn every_declared_page_is_a_segment() {
        let docs = [
            vec![page(1), text("a"), page(2), text("b"), page(3), text("c")],
            vec![page(1), text("a"), page(2), page(3), text("c")],
            vec![page(1), page(2), text("b"), page(3)],
            vec![page(1), page(2), page(3)],
        ];
        for nodes in docs {
            let xml = pages_doc(nodes).export_to_doclang();
            assert_eq!(page_count(&xml), 3, "{xml}");
        }
        assert_eq!(
            page_count(&pages_doc(vec![text("a")]).export_to_doclang()),
            1
        );
    }

    #[test]
    fn images_that_cannot_be_matched_are_left_out() {
        let xml = pages_doc(vec![page(1), text("a"), page(2), text("b")]).export_to_doclang();
        let two = vec![b"one".to_vec(), b"two".to_vec()];
        assert_eq!(segment_images(&xml, two.clone()), Some(two));
        assert_eq!(segment_images(&xml, vec![b"one".to_vec()]), None);
        assert_eq!(segment_images("<doclang/>", vec![Vec::new(); 2]), None);
    }

    #[test]
    fn export_pairs_the_markup_names_with_png_bytes() {
        let png = as_png(&tiny_bmp()).unwrap();
        let mut doc = DoclingDocument::new("t");
        *doc.nodes_mut() = vec![Node::Picture {
            caption: Some("A".into()),
            caption_href: None,
            image: Some(docling::PictureImage {
                mimetype: "image/bmp".into(),
                width: 1,
                height: 1,
                data: tiny_bmp(),
                dpi: docling::PictureImage::DEFAULT_DPI,
                display_size: None,
            }),
            classification: None,
            description: None,
            caption_parent: Default::default(),
            caption_location: None,
        }];
        let (xml, found) = export(&doc);
        assert_eq!(found.len(), 1, "{xml}");
        assert!(found[0].0.starts_with("assets/image_000000_"));
        assert!(found[0].0.ends_with(".png"));
        assert_eq!(found[0].1, png, "re-encoded to PNG");
        assert!(xml.contains(&found[0].0));
    }

    #[test]
    fn archive_drops_pages_past_the_last_segment() {
        let xml = "<doclang version=\"0.7\">\n  <text>a</text>\n  <page_break/>\n  <text>b</text>\n</doclang>";
        let pages: Pages = vec![vec![1], vec![2], vec![3]];
        let bytes = archive(xml, &pages, &[("assets/x.png".into(), vec![9])]);
        let names: Vec<String> = {
            let mut zip = zip_names(&bytes);
            zip.sort();
            zip
        };
        assert_eq!(
            names,
            [
                "[Content_Types].xml",
                "_rels/.rels",
                "assets/x.png",
                "document.xml",
                "pages/1.png",
                "pages/2.png"
            ]
        );
    }

    fn zip_names(bytes: &[u8]) -> Vec<String> {
        // The central directory's file names, read the plain way: each
        // header is signature, 42 bytes of fields, then the name.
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

    /// A one-pixel 24-bit BMP, the smallest image the decoder set reads.
    fn tiny_bmp() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&58u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&54u32.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&24u16.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(&[0u8; 16]);
        b.extend_from_slice(&[0x40, 0x80, 0xc0, 0]);
        b
    }
}
