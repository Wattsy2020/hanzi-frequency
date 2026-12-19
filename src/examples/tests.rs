use super::*;
use crate::segment::test_corpus;
use tempfile::tempdir;

const CHARACTERS: &str = "character\traw_count\tcount_per_million
人\t100\t0
美\t90\t0
国\t80\t0
好\t70\t0
冷\t40\t0
缺\t20\t0
";
const WORDS: &str = "word\traw_count\tcount_per_million
美国\t40\t0
美\t30\t0
好好\t20\t0
好\t10\t0
冷\t5\t0
";

#[test]
fn selects_one_word_and_reports_missing_and_name_fallbacks() {
    let dir = tempdir().unwrap();
    let corpus = test_corpus(
        dir.path(),
        r#"[["他","是","美国","的","人","。"],["他","爱","美国","的","人","。"]]
[["他","是","美国","的","人","。"],["这","里","真","是","美","！"]]
[["我们","会","努力","做","好","。"],["大家","都","要","有","好心","。"]]
[["今天","真","冷","。"]]"#,
    );
    let (table, mut targets) = index(CHARACTERS, WORDS).unwrap();
    assert_eq!(targets[3].words, ["好好", "好"]);
    let missing = targets.iter().filter(|t| t.words.is_empty()).count();
    search::select(&corpus, &mut targets, &table, &mut |requests| {
        Ok(requests
            .iter()
            .map(|(word, _)| {
                if *word == "美国" {
                    Usage::Name
                } else {
                    Usage::Ordinary
                }
            })
            .collect())
    })
    .unwrap();
    let mut output = Vec::new();
    let coverage = write_examples(&mut output, &targets, missing).unwrap();
    assert_eq!(coverage.counts, [3, 2, 1, 0, 0, 0]);
    assert_eq!(coverage.missing_words, 2);
    assert_eq!(coverage.names, 1);
    assert_eq!(coverage.rarer, 4);
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "character\texample sentence\n美\t这里真是美！\n国\t他是美国的人。\n国\t他爱美国的人。\n好\t我们会努力做好。\n"
    );
}

#[test]
fn paging_past_repeated_or_rejected_sentences_does_not_mix_words() {
    let dir = tempdir().unwrap();
    let sentences = (0..60)
        .map(|i| {
            if i < 20 {
                serde_json::json!(["人", "人", "人", "人", "美", "。"])
            } else {
                serde_json::json!(["人", "人", "人", "人", "美", i.to_string(), "。"])
            }
        })
        .collect::<Vec<_>>();
    let corpus = test_corpus(dir.path(), &serde_json::to_string(&sentences).unwrap());
    let (table, mut targets) =
        index(CHARACTERS, "word\traw_count\tcount_per_million\n美\t60\t0").unwrap();
    search::select(&corpus, &mut targets, &table, &mut |requests| {
        Ok(requests
            .iter()
            .map(|(_, sentence)| {
                if sentence.contains("\t20\t") {
                    Usage::Name
                } else {
                    Usage::Ordinary
                }
            })
            .collect())
    })
    .unwrap();
    let examples = &targets[1].selected.as_ref().unwrap().examples;
    assert_eq!(
        examples
            .iter()
            .map(|(score, _)| score.line)
            .collect::<Vec<_>>(),
        [1, 22, 23, 24, 25]
    );
}

#[test]
fn corrupt_tables_and_truncated_corpora_are_rejected() {
    assert!(index("invalid", WORDS).is_err());
    assert!(index(CHARACTERS, "invalid").is_err());
    let dir = tempdir().unwrap();
    let corpus = test_corpus(dir.path(), r#"[["我","爱","中文","。"]]"#);
    let mut manifest = corpus.metadata().clone();
    manifest.tokens += 1;
    fs::write(
        corpus.metadata_path(),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let corpus = Corpus::open(corpus.path()).unwrap();
    assert!(corpus.visit(|_, _| Ok(())).is_err());
}

#[test]
fn continues_past_a_full_page_of_names_for_an_ordinary_word() {
    let dir = tempdir().unwrap();
    let sentences = (1..=200)
        .map(|n| serde_json::json!(["人", "人", "人", "人", "美", n.to_string(), "。"]))
        .collect::<Vec<_>>();
    let corpus = test_corpus(dir.path(), &serde_json::to_string(&sentences).unwrap());
    let mut expected = None;
    // Extra targets without words give the search a larger window on the next pass.
    for characters in [
        "character\traw_count\tcount_per_million\n美\t100\t0",
        CHARACTERS,
    ] {
        let (table, mut targets) =
            index(characters, "word\traw_count\tcount_per_million\n美\t200\t0").unwrap();
        search::select(&corpus, &mut targets, &table, &mut |requests| {
            Ok(requests
                .iter()
                .map(|(_, text)| {
                    let number: usize = text.split('\t').nth(5).unwrap().parse().unwrap();
                    if number <= 35 {
                        Usage::Name
                    } else {
                        Usage::Ordinary
                    }
                })
                .collect())
        })
        .unwrap();
        let selection = targets
            .iter()
            .find_map(|target| target.selected.as_ref())
            .unwrap();
        let lines = selection
            .examples
            .iter()
            .map(|(s, _)| s.line)
            .collect::<Vec<_>>();
        assert_eq!(selection.usage, Usage::Ordinary);
        assert_eq!(lines, [36, 37, 38, 39, 40]);
        if let Some(first) = expected.replace(lines.clone()) {
            assert_eq!(lines, first);
        }
    }
}

#[test]
fn cutoff_excludes_targets_but_keeps_rare_hanzi_for_difficulty() {
    let mut characters = String::from("character\traw_count\tcount_per_million\n");
    for n in 0..=TARGETS {
        let c = char::from_u32(0x4e00 + n as u32).unwrap();
        characters.push_str(&format!("{c}\t{}\t0\n", TARGETS + 1 - n));
    }
    let (table, targets) = index(&characters, WORDS).unwrap();
    assert_eq!(targets.len(), TARGETS);
    assert_eq!(table.len(), TARGETS + 1);
    assert_eq!(table[&targets.last().unwrap().character].rank, TARGETS);
}
