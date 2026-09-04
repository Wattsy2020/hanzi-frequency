use std::io::Write;
use std::path::{Path, PathBuf};

use bzip2::Compression;
use bzip2::write::BzEncoder;
use hanzi_frequency::download::DownloadManifest;
use hanzi_frequency::process::{ProcessError, ProcessRequest, process_dump};
use sha1::{Digest, Sha1};
use tempfile::TempDir;

const ARTICLE_DUMP: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<mediawiki>
  <page>
    <title>范例</title><ns>0</ns>
    <revision><text xml:space="preserve">'''漢字'''。人人々。-{zh-cn:鼠标;zh-tw:滑鼠}-。{{信息框|傳統}}&lt;ref&gt;參考&lt;/ref&gt;</text></revision>
  </page>
  <page>
    <title>Talk:范例</title><ns>1</ns>
    <revision><text>不应计数</text></revision>
  </page>
  <page>
    <title>重定向</title><ns>0</ns><redirect title="范例" />
    <revision><text>#REDIRECT [[范例]]</text></revision>
  </page>
</mediawiki>"#;

fn write_bz2(directory: &TempDir, filename: &str, xml: &str) -> PathBuf {
    let path = directory.path().join(filename);
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = BzEncoder::new(file, Compression::best());
    encoder.write_all(xml.as_bytes()).unwrap();
    encoder.finish().unwrap();
    path
}

fn sha1(path: &Path) -> String {
    format!("{:x}", Sha1::digest(std::fs::read(path).unwrap()))
}

fn request(directory: &TempDir, input: PathBuf) -> ProcessRequest {
    let size = std::fs::metadata(&input).unwrap().len();
    ProcessRequest {
        input: input.clone(),
        output: directory.path().join("frequency.tsv"),
        metadata: directory.path().join("frequency.metadata.json"),
        source: Some(DownloadManifest {
            date: "20260901".to_owned(),
            url:
                "https://dumps.wikimedia.org/zhwiki/20260901/zhwiki-20260901-pages-articles.xml.bz2"
                    .to_owned(),
            size,
            sha1: sha1(&input),
            downloaded_at: "2026-09-04T00:00:00Z".to_owned(),
        }),
        generated_at: Some("2026-09-04T01:02:03Z".to_owned()),
    }
}

#[test]
fn end_to_end_fixture_normalizes_extracts_counts_and_snapshots_outputs() {
    let directory = TempDir::new().unwrap();
    let input = write_bz2(
        &directory,
        "zhwiki-20260901-pages-articles.xml.bz2",
        ARTICLE_DUMP,
    );
    let request = request(&directory, input);

    let metadata = process_dump(&request).unwrap();
    let tsv = std::fs::read_to_string(&request.output).unwrap();
    assert_eq!(
        tsv,
        concat!(
            "character\traw_count\tcount_per_million\n",
            "人\t3\t428571.428571\n",
            "字\t1\t142857.142857\n",
            "标\t1\t142857.142857\n",
            "汉\t1\t142857.142857\n",
            "鼠\t1\t142857.142857\n",
        )
    );
    assert!(!tsv.contains('漢')); // traditional form normalized to 汉
    assert!(!tsv.contains('傳')); // template-only character
    assert!(!tsv.contains('參')); // reference-only character

    assert_eq!(metadata.generated_at, "2026-09-04T01:02:03Z");
    assert_eq!(metadata.source.dump_date.as_deref(), Some("20260901"));
    assert_eq!(metadata.statistics.pages_seen, 3);
    assert_eq!(metadata.statistics.article_pages_processed, 1);
    assert_eq!(metadata.statistics.non_main_namespace_pages_skipped, 1);
    assert_eq!(metadata.statistics.redirects_skipped, 1);
    assert_eq!(metadata.statistics.total_han_characters, 7);
    assert_eq!(metadata.output.rows, 5);
    assert_eq!(metadata.output.sha1, sha1(&request.output));

    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&request.metadata).unwrap()).unwrap();
    assert_eq!(
        json["output"]["columns"],
        serde_json::json!(["character", "raw_count", "count_per_million"])
    );
    assert_eq!(
        json["normalization"]["target"],
        "zh-CN (mainland simplified Chinese)"
    );
    assert_eq!(
        json["licensing"]["dataset"],
        "CC0-1.0, to the extent rights are held by the dataset producer"
    );
}

#[test]
fn xml_entities_are_decoded_and_non_han_characters_reset_iteration() {
    let directory = TempDir::new().unwrap();
    let xml = r#"<mediawiki><page><title>X</title><ns>0</ns><revision><text>人&amp;々口</text></revision></page></mediawiki>"#;
    let input = write_bz2(&directory, "fixture.xml.bz2", xml);
    let request = request(&directory, input);

    let metadata = process_dump(&request).unwrap();
    let tsv = std::fs::read_to_string(&request.output).unwrap();
    assert_eq!(metadata.statistics.total_han_characters, 2);
    assert!(tsv.contains("人\t1\t500000.000000"));
    assert!(tsv.contains("口\t1\t500000.000000"));
}

#[test]
fn writes_bmp_and_supplementary_han_as_literal_utf8_characters() {
    let directory = TempDir::new().unwrap();
    let xml = r#"<mediawiki><page><title>X</title><ns>0</ns><revision><text>𠀀⼀</text></revision></page></mediawiki>"#;
    let input = write_bz2(&directory, "fixture.xml.bz2", xml);
    let request = request(&directory, input);

    process_dump(&request).unwrap();
    assert_eq!(
        std::fs::read_to_string(&request.output).unwrap(),
        concat!(
            "character\traw_count\tcount_per_million\n",
            "⼀\t1\t500000.000000\n",
            "𠀀\t1\t500000.000000\n",
        )
    );
}

#[test]
fn malformed_or_multi_revision_dumps_fail_loudly() {
    for (name, xml) in [
        (
            "missing-ns.xml.bz2",
            "<mediawiki><page><title>X</title><revision><text>人</text></revision></page></mediawiki>",
        ),
        (
            "history.xml.bz2",
            "<mediawiki><page><title>X</title><ns>0</ns><revision><text>人</text></revision><revision><text>口</text></revision></page></mediawiki>",
        ),
    ] {
        let directory = TempDir::new().unwrap();
        let input = write_bz2(&directory, name, xml);
        let request = request(&directory, input);
        assert!(matches!(
            process_dump(&request),
            Err(ProcessError::ReadDump { .. })
        ));
        assert!(!request.output.exists());
    }
}

#[test]
fn refuses_provenance_from_a_same_size_but_wrong_checksum_manifest() {
    let directory = TempDir::new().unwrap();
    let input = write_bz2(&directory, "fixture.xml.bz2", ARTICLE_DUMP);
    let mut request = request(&directory, input);
    request.source.as_mut().unwrap().sha1 = "0".repeat(40);

    assert!(matches!(
        process_dump(&request),
        Err(ProcessError::ManifestChecksumMismatch { .. })
    ));
    assert!(!request.output.exists());
    assert!(!request.metadata.exists());
}
