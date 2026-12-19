use std::fs;
use std::path::Path;

use tempfile::tempdir;

use super::corpus::{Corpus, PendingCorpus, cached};
use crate::process::{SourceMetadata, source_metadata};
use crate::word::count_words;

fn dump(dir: &Path) -> SourceMetadata {
    let path = dir.join("dump.xml");
    fs::write(&path, "<mediawiki/>").unwrap();
    source_metadata(&path, None).unwrap()
}

pub(crate) fn corpus(dir: &Path, responses: &str) -> Corpus {
    PendingCorpus::capture(dir, responses.as_bytes())
        .unwrap()
        .publish(dump(dir))
        .unwrap()
}

#[test]
fn one_record_per_sentence_or_fragment_preserves_every_token() {
    let dir = tempdir().unwrap();
    let corpus = corpus(
        dir.path(),
        r#"[["地理"]]
[["我","爱","北京","。"],["A B","\"","\\","𠀀","！"]]
[["。"]]"#,
    );
    let contents = zstd::decode_all(fs::File::open(corpus.path()).unwrap()).unwrap();
    assert_eq!(
        String::from_utf8(contents).unwrap(),
        r#"["地理"]
["我","爱","北京","。"]
["A B","\"","\\","𠀀","！"]
["。"]
"#
    );
    assert_eq!(corpus.metadata().sentences, 4);
    assert_eq!(corpus.metadata().tokens, 11);
}

#[test]
fn reuse_requires_matching_input_model_and_intact_data() {
    let dir = tempdir().unwrap();
    let cache = dir.path();
    let corpus = corpus(cache, r#"[["中文"]]"#);
    let mut metadata = corpus.metadata().clone();
    assert!(cached(cache, &metadata.source).is_some());
    let mut changed = metadata.source.clone();
    changed.sha1 = "0".repeat(40);
    assert!(cached(cache, &changed).is_none());

    let path = cache.join("segmented.metadata.json");
    metadata.segmentation.corenlp = "different".into();
    fs::write(&path, serde_json::to_vec(&metadata).unwrap()).unwrap();
    assert!(cached(cache, &metadata.source).is_none());
    fs::write(&path, b"{}").unwrap();
    assert!(cached(cache, &metadata.source).is_none());
    fs::write(&path, serde_json::to_vec(corpus.metadata()).unwrap()).unwrap();
    fs::write(corpus.path(), b"truncated").unwrap();
    assert!(cached(cache, &metadata.source).is_none());
}

#[test]
fn invalid_or_interrupted_output_never_replaces_the_previous_corpus() {
    let dir = tempdir().unwrap();
    let original = corpus(dir.path(), r#"[["中文"]]"#);
    for invalid in ["[]", "[[]]", r#"[[""]]"#, r#"[["abc"]"#, "invalid"] {
        assert!(PendingCorpus::capture(dir.path(), invalid.as_bytes()).is_err());
    }
    let interrupted = PendingCorpus::capture(dir.path(), r#"[["新"]]"#.as_bytes()).unwrap();
    drop(interrupted);
    assert_eq!(
        Corpus::open(original.path()).unwrap().metadata(),
        original.metadata()
    );
    let replacement = corpus(dir.path(), r#"[["新"]]"#);
    assert_ne!(original.metadata().sha1, replacement.metadata().sha1);
    assert_eq!(
        Corpus::open(original.path()).unwrap().metadata(),
        replacement.metadata()
    );
}

#[test]
fn eligible_singletons_contribute_to_rates_but_have_no_row() {
    let dir = tempdir().unwrap();
    let corpus = corpus(
        dir.path(),
        r#"[["我","爱","北京","。"],["我","爱","AI","。"]]"#,
    );
    let output = dir.path().join("words.tsv");
    let metadata = count_words(&corpus, &output, &dir.path().join("words.json")).unwrap();
    assert_eq!(metadata.eligible_tokens, 5);
    assert_eq!(metadata.omitted_singletons, 1);
    assert_eq!(metadata.output.rows, 2);
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        concat!(
            "word\traw_count\tcount_per_million\n",
            "我\t2\t400000.000000\n",
            "爱\t2\t400000.000000\n"
        )
    );
}

#[test]
fn only_whole_han_tokens_count_without_stripping_other_characters() {
    let dir = tempdir().unwrap();
    let output = dir.path().join("words.tsv");
    let metadata = dir.path().join("words.json");
    let mixed = corpus(
        dir.path(),
        r#"[["年","年","2000年","五月","五月","𠀀","𠀀","T恤","A股","出し","テレビ朝日"]]
[["人々","王·李","第１名","AI","2024","。"]]"#,
    );
    let result = count_words(&mixed, &output, &metadata).unwrap();
    assert_eq!(result.eligible_tokens, 6);
    assert_eq!(result.output.rows, 3);
    assert_eq!(
        fs::read_to_string(&output).unwrap(),
        concat!(
            "word\traw_count\tcount_per_million\n",
            "五月\t2\t333333.333333\n",
            "年\t2\t333333.333333\n",
            "𠀀\t2\t333333.333333\n"
        )
    );
}

#[test]
fn skip_navigation_and_table_records_but_keep_prose_and_ordinary_fragments() {
    let dir = tempdir().unwrap();
    let input = corpus(
        dir.path(),
        r#"[["参考","文献"],["参考","资料"],["外部","连结"],["外部","链接"]]
[["|","小","行星","123||","索科罗"],["|","小","行星","||","索科罗"]]
[["参考","文献","。"],["参考"],["文献"],["行星","||"],["|","行星"]]"#,
    );
    let output = dir.path().join("words.tsv");
    let metadata = count_words(&input, &output, &dir.path().join("words.json")).unwrap();
    assert_eq!(metadata.eligible_tokens, 6);
    assert_eq!(metadata.omitted_singletons, 0);
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        concat!(
            "word\traw_count\tcount_per_million\n",
            "参考\t2\t333333.333333\n",
            "文献\t2\t333333.333333\n",
            "行星\t2\t333333.333333\n"
        )
    );
}

#[test]
fn merge_whole_word_spellings_before_omitting_singletons() {
    let dir = tempdir().unwrap();
    let input = corpus(
        dir.path(),
        r#"[["位於","由於","於陵","著作"],["位于","由于","由於","於陵","著作"]]"#,
    );
    let output = dir.path().join("words.tsv");
    let metadata = count_words(&input, &output, &dir.path().join("words.json")).unwrap();
    assert_eq!(metadata.eligible_tokens, 9);
    assert_eq!(metadata.omitted_singletons, 0);
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        concat!(
            "word\traw_count\tcount_per_million\n",
            "由于\t3\t333333.333333\n",
            "位于\t2\t222222.222222\n",
            "於陵\t2\t222222.222222\n",
            "著作\t2\t222222.222222\n"
        )
    );
}

#[test]
fn opencc_phrases_mixed_spellings_and_exceptions_share_canonical_rows() {
    let dir = tempdir().unwrap();
    let input = corpus(
        dir.path(),
        r#"[["特徵","属於","屬於","随著"],["特征","属于","随着","北京"]]"#,
    );
    let output = dir.path().join("words.tsv");
    let metadata = count_words(&input, &output, &dir.path().join("words.json")).unwrap();
    assert_eq!(metadata.eligible_tokens, 8);
    assert_eq!(metadata.omitted_singletons, 1);
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        concat!(
            "word\traw_count\tcount_per_million\n",
            "属于\t3\t375000.000000\n",
            "特征\t2\t250000.000000\n",
            "随着\t2\t250000.000000\n"
        )
    );
}

#[test]
fn only_singletons_after_cleaning_gives_a_header_only() {
    let dir = tempdir().unwrap();
    let input = corpus(
        dir.path(),
        r#"[["文化","⽂化","⻄式","西式","字一丁丂七丄丅丆万尾","㚰㚱㚲㚳㚴㚵㚶㚷"]]"#,
    );
    let output = dir.path().join("words.tsv");
    let metadata = count_words(&input, &output, &dir.path().join("words.json")).unwrap();
    assert_eq!(metadata.eligible_tokens, 2);
    assert_eq!(metadata.omitted_singletons, 2);
    assert_eq!(metadata.output.rows, 0);
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        "word\traw_count\tcount_per_million\n"
    );
}

#[test]
fn no_eligible_words_gives_a_header_only() {
    let dir = tempdir().unwrap();
    let output = dir.path().join("words.tsv");
    let metadata = dir.path().join("words.json");
    let empty = corpus(dir.path(), r#"[["123","AI","。","2000年","出し"]]"#);
    let result = count_words(&empty, &output, &metadata).unwrap();
    assert_eq!(result.eligible_tokens, 0);
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        "word\traw_count\tcount_per_million\n"
    );
}

#[test]
fn malformed_or_truncated_corpus_leaves_word_output_untouched() {
    let dir = tempdir().unwrap();
    let output = dir.path().join("words.tsv");
    let metadata = dir.path().join("words.json");
    fs::write(&output, "previous").unwrap();
    let corpus = corpus(dir.path(), r#"[["好"]]"#);
    for data in [
        zstd::encode_all(b"[]\n".as_slice(), 1).unwrap(),
        vec![0x28, 0xb5, 0x2f, 0xfd],
    ] {
        fs::write(corpus.path(), data).unwrap();
        assert!(count_words(&corpus, &output, &metadata).is_err());
        assert_eq!(fs::read_to_string(&output).unwrap(), "previous");
        assert!(!metadata.exists());
    }
}

#[test]
fn a_valid_cache_runs_both_counts_without_starting_java() {
    use super::process_with_corpus;
    use crate::process::ProcessRequest;

    let dir = tempdir().unwrap();
    let cache = dir.path();
    let input = cache.join("fixture.xml");
    fs::write(&input,"<mediawiki><page><title>标题</title><ns>0</ns><revision><text>中国。中国！</text></revision></page></mediawiki>").unwrap();
    let source = source_metadata(&input, None).unwrap();
    PendingCorpus::capture(cache, r#"[["中国","。"],["中国","！"]]"#.as_bytes())
        .unwrap()
        .publish(source.clone())
        .unwrap();
    let request = ProcessRequest {
        input,
        output: cache.join("hanzi-frequency.tsv"),
        metadata: cache.join("hanzi-frequency.metadata.json"),
        source: None,
        generated_at: None,
    };
    let (characters, corpus) = process_with_corpus(&request, cache).unwrap();
    let words = count_words(&corpus, &cache.join("words.tsv"), &cache.join("words.json")).unwrap();
    assert_eq!(characters.source, source);
    assert_eq!(characters.source, words.corpus.source);
    assert_eq!(characters.licensing, words.licensing);
    assert_eq!(characters.statistics.total_han_characters, 4);
    assert_eq!(words.eligible_tokens, 2);
    assert!(!cache.join("corenlp").exists());
}
