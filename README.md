# hanzi-frequency

`hanzi-frequency` calculates Chinese-character frequencies from an official Chinese Wikipedia (`zhwiki`) dump.
It downloads the latest completed main-article snapshot, streams it through mainland simplified-Chinese normalization, 
wikitext prose extraction, and tokenization with a CRF, then writes character and word frequencies into 
[`data/hanzi-frequency.tsv`](data/hanzi-frequency.tsv) and [`data/word-frequency.tsv`](data/word-frequency.tsv).

Note that the corpus is very formal in nature.
Wikipedia articles are objective descriptions of things, thus many conversationally common characters like 我 are ranked lowly (its the 483rd most common)
while 年, 月, and 日 are in the top 10 to describe dates

Here are the top 10 characters

| character | raw_count | count_per_million |
|---|---|---|
| 的 | 21555661 | 25702.761160 |
| 年 | 12540006 | 14952.581559 |
| 为 | 6875000 | 8197.683336 |
| 在 | 6865001 | 8185.760625 |
| 一 | 6755710 | 8055.443097 |
| 国 | 6640804 | 7918.430296 |
| 中 | 6569891 | 7833.874323 |
| 人 | 6218475 | 7414.849292 |
| 月 | 5818426 | 6937.834743 |
| 日 | 5665274 | 6755.217784 |

## Quick start

Install stable Rust and put a JDK 11 or newer on `PATH`. The first segmentation
run launches a Java source file, so a runtime without a compiler is insufficient.
Supply a real [Wikimedia contact][user-agent] for online downloads.

```sh
export WIKIMEDIA_CONTACT='you@example.com'
./regenerate.sh
```

The script runs both counts against the latest completed article dump.
Use `./regenerate.sh --date YYYYMMDD` to choose a snapshot. To reuse a local
dump without contacting Wikimedia, pass its path instead.

```sh
./regenerate.sh --input .cache/hanzi-frequency/zhwiki-20260901-pages-articles.xml.bz2
```

The dump takes roughly 3 GB. The tool downloads the two pinned [Stanford
CoreNLP][corenlp] 4.6.0 JARs from Maven Central when needed, checks their SHA-256
digests and stores them under `.cache/hanzi-frequency/corenlp/` (about 1 GB).
One Java process shares the CTB model between workers with a 6 GiB heap limit.
Allow space for both the old and new corpus during a rebuild.

## Run a single stage

```sh
cargo build --release --locked
tool=target/release/hanzi-frequency
dump=$("$tool" download --date 20260901)

"$tool" process --input "$dump" --output data/hanzi-frequency.tsv
"$tool" segment --input "$dump"
"$tool" count-words --input .cache/hanzi-frequency/segmented.jsonl.zst \
  --output data/word-frequency.tsv
```

`process` only counts characters. `segment` prints the saved corpus path.
`count-words` needs just the compressed corpus and its adjacent
`segmented.metadata.json`. It can run without the dump, Java or a network.
The default paths above also work with `"$tool" count-words` without arguments.

## Local example sentences

After generating both tables and the tokenised corpus, run

```sh
cargo run --release --locked -- examples
```

This writes `.cache/hanzi-frequency/examples.tsv` with a header and two columns,
`character` and `example sentence`. Rows follow character frequency order, with
up to five distinct sentences per character, best first. The command prints the
path to stdout and reports coverage and fallback counts on stderr. It does not
run as part of `./regenerate.sh`.

Use `--data-dir` to locate the frequency TSVs and their metadata, and
`--cache-dir` for the corpus, CoreNLP models and output. The tables must match
the cached snapshot. The command reuses existing tokens but needs the JDK for
part-of-speech tagging. It streams the corpus and uses temporary disk space
for progressively smaller sets of candidate sentences.

- Consider the first 10,000 character rows. Search the word table in frequency
  order for a whole token containing the character. Require the token's exact
  spelling in the sentence, even when the table combines spelling variants.
- Require sentence-ending punctuation, at least five words written entirely in
  Hanzi and at most 20 words in total. Numbers and mixed words count towards
  the maximum. Punctuation counts towards neither limit. Skip common rendering
  errors such as empty titles, unmatched Chinese quotation marks, dangling
  punctuation and leftover pipes from tables or file captions.
- For each candidate word, use the Chinese part-of-speech tagger on a
  reproducible sample of up to 15 eligible records. A majority of proper noun
  tags (`NR`) makes it a name. Check each shortlisted use in context too.
  Prefer the first ordinary word with suitable uses. Only fall back to the
  highest ranked suitable name if no ordinary word works. Never mix words to
  fill the five places.
- Exempt the chosen word. Prefer sentences where every other Hanzi occurs at
  least as often as the target. Within each group minimise the median Hanzi
  rank, breaking ties by the rarest Hanzi's rank, word count and corpus order.
  Use the full character table for scoring, including ranks beyond 10,000.

These examples contain Wikipedia prose. Keep them in the ignored local cache
for review. The cache lacks article identifiers and original spacing, and the
CC0 dedication for aggregate counts does not cover the sentences. See
[the dataset notice](NOTICE.md) before considering publication.

## Corpus and cache

The input includes articles in the main namespace and skips redirects.
`zhconv` applies page-local [MediaWiki conversion rules][converter] and converts
text to mainland simplified Chinese (`zh-CN`) using [OpenCC][opencc] dictionaries.
`wikrs` renders visible prose, including headings and link labels. Templates,
references and source markup are excluded. The parser approximates MediaWiki
rendering and records diagnostics in the character metadata.

The character counter reads this prose directly. The [Stanford Chinese CRF][segmenter]
segments words according to the Chinese Penn Treebank standard. Each nonempty
rendered line or table cell goes to CoreNLP separately so headings, list items
and final fragments cannot run into the next passage. There are no article or
paragraph markers in the output.

Decompress with `zstd -dc .cache/hanzi-frequency/segmented.jsonl.zst`.
Each UTF-8 JSON line is an ordered array of tokens. This example includes a
heading, two sentences from one passage and a sentence with mixed scripts.

```jsonl
["地理"]
["北京","位于","中国","北部","。"]
["它","是","中国","的","首都","。"]
["他","用","AI","设计","了","3","件","T恤","。"]
```

A cache hit requires a matching dump, preprocessing rules, model, segmentation
settings, file format and corpus checksum. A hit skips Java entirely. A failed
segmentation leaves the previous complete corpus in place. Changes to counting
or TSV formatting alone can reuse the corpus.

## Frequency rules

Both tables use UTF-8 and the columns `character` or `word`, `raw_count` and
`count_per_million`. Rows sort by decreasing raw count, then ascending Unicode
code point order. Per-million values have six decimal places.

**Characters.** Count Unicode scalars with [Script=Han][unicode-scripts],
including radicals, Han numerals and supplementary ideographs. U+3005,
U+303B and U+16FE3 repeat the immediately preceding Han character if present.
The denominator includes all Han occurrences after this expansion.

**Words.** The segmented corpus retains every token. Only the word counter
applies the following rules.

1. Skip four common headings when they occupy an entire record, tokenized as
   `["参考","文献"]`, `["参考","资料"]`, `["外部","链接"]` or `["外部","连结"]`.
   Keep the same words in longer passages. Skip leftover table markup when
   the first token is `|` and a later token contains `||`.
2. Require every character in a word to have [Script=Han][unicode-scripts].
   Exclude iteration marks, CJK Radicals Supplement and Kangxi Radicals
   (U+2E80–U+2FDF). Skip tokens containing a run of eight or more consecutive
   ascending Unicode code points, which typically come from character lists.
   Discard mixed tokens such as `2000年`, `T恤` and `出し` whole. For example,
   `2000年` contributes nothing to `年`.
3. Combine exact whole-word variants using the OpenCC rules below. For
   example, `位於` and `位于` share one row under `位于`.
4. Publish only words with at least two occurrences after merging. Calculate
   each rate per million eligible occurrences, including words seen once.
   The sum of the published raw counts plus `omitted_singletons` equals
   `eligible_tokens` in `data/word-frequency.metadata.json`.

## Word spelling normalization

The word counter builds its mappings offline from the OpenCC tables bundled
with `zhconv` 0.4.1. It combines traditional-to-simplified phrases with the
reverse of simplified-to-traditional phrases. It also checks the spellings
produced by the same mainland conversion used for prose. This catches
partially converted tokens such as `属於` alongside `屬於` and `属于`.

Automatic merges require two observed multi-character words and a unique
target. Canonical spellings stay fixed. For example, `乾燥` can merge into
`干燥` while `乾隆` remains intact. [Local exceptions](src/word/exceptions.tsv)
take precedence. A row with two different spellings always maps the first to
the second. Identical spellings protect a word from automatic conversion.
After editing the exceptions, rebuild the binary and run `count-words` to
reuse the existing segmented corpus.

## Licensing and provenance

See [the dataset notice](NOTICE.md), [the CC0 dedication for both datasets](DATA_LICENSE.md)
and the repository's [MIT](LICENSE-MIT) and [Apache](LICENSE-APACHE) licenses.
The local cache contains Wikipedia prose and third-party dependencies. Consult the
[dump legal notice][dump-legal], [Wikimedia terms][terms] and [Stanford licensing
information][segmenter] before redistributing those materials.

[corenlp]: https://stanfordnlp.github.io/CoreNLP/
[segmenter]: https://stanfordnlp.github.io/CoreNLP/tools_segmenter.html
[converter]: https://www.mediawiki.org/wiki/Language_Converter
[dump-legal]: https://dumps.wikimedia.org/legal.html
[opencc]: https://github.com/BYVoid/OpenCC#configurations-%E9%85%8D%E7%BD%AE%E6%96%87%E4%BB%B6
[terms]: https://foundation.wikimedia.org/wiki/Policy:Terms_of_Use/en#7._Licensing_of_Content
[unicode-scripts]: https://www.unicode.org/Public/UCD/latest/ucd/Scripts.txt
[user-agent]: https://foundation.wikimedia.org/wiki/Policy:Wikimedia_Foundation_User-Agent_Policy/en
