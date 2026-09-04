# hanzi-frequency

`hanzi-frequency` calculates Chinese-character frequencies from an official Chinese Wikipedia (`zhwiki`) dump.
It downloads the latest completed main-article snapshot, streams it through mainland simplified-Chinese normalization
and wikitext prose extraction, then writes a TSV with the frequencies to .

You are free to use `data/hanzi-frequency.tsv` file for your own projects. 
Note that the corpus is very formal in nature.
Wikipedia articles are objective descriptions of things, thus many conversationally common characters like 我 are ranked lowly (its the 483rd most common)
while 年, 月, and 日 are in the top 10 to describe dates

## Quick start

Install a current stable Rust toolchain, provide a real contact for WikiMedia, and run:

```sh
export WIKIMEDIA_CONTACT='you@example.com'
./regenerate.sh
```

This dumps WikiMedia's `zhwiki-YYYYMMDD-pages-articles.xml.bz2` file (roughly 3GB) into in `.cache/hanzi-frequency/`, and writes their frequencies into `data/hanzi-frequency.tsv`
- `data/hanzi-frequency.metadata.json`

The commands can also be run separately:

```sh
cargo run --release -- download \
  --contact "$WIKIMEDIA_CONTACT" \
  --cache-dir .cache/hanzi-frequency

cargo run --release -- process \
  --input .cache/hanzi-frequency/zhwiki-YYYYMMDD-pages-articles.xml.bz2 \
  --output data/hanzi-frequency.tsv
```

Pin a snapshot with `--date YYYYMMDD`. `run` combines resolution, download, and
processing:

```sh
cargo run --release -- run \
  --contact "$WIKIMEDIA_CONTACT" \
  --date YYYYMMDD \
  --output data/hanzi-frequency.tsv
```

## Text and counting model

Each eligible page is processed independently:

1. `zhconv` applies page-local MediaWiki conversion syntax and converts the
   source to `zh-CN`. Only the Apache-2.0 OpenCC dictionary feature is compiled;
   GPL-licensed MediaWiki conversion tables are disabled.
2. `wikrs` renders parsed wikitext as visible plain prose. Link labels and
   headings remain visible; templates, references, and source markup are not
   counted. Templates and Lua modules are not expanded.
3. Every Unicode scalar with `Script=Han` is counted, including radicals,
   compatibility ideographs, Han numerals, and supplementary-plane ideographs.

U+3005, U+303B, and U+16FE3 are treated as another occurrence of the immediately
preceding Han character. An iteration mark after a non-Han character (or at the
start of text) is dropped, and iteration marks never receive their own rows.
The per-million denominator is all emitted Han occurrences after this
expansion. Unicode property data comes from the pinned `unicode-script` crate;
its Unicode version is written into the metadata.

Parser warnings, unsupported markup, and parser errors are counted in metadata.
This remains an approximation of visible article prose: it deliberately does
not reproduce full MediaWiki rendering, template expansion, or Lua execution.
See the [MediaWiki Language Converter][converter], [OpenCC configurations][opencc],
and Unicode's [Script property data][unicode-scripts].

The TSV has exactly these columns:

```text
character	raw_count	count_per_million
```

Characters are written directly as UTF-8, per-million values have six decimal
places, and rows sort by descending raw count then ascending by character.

## Licensing and provenance

The Rust source is available under `MIT OR Apache-2.0`; see `LICENSE-MIT` and
`LICENSE-APACHE`. The generated TSV and its metadata are offered under
`CC0-1.0`, strictly to the extent the dataset producer holds applicable rights;
see `DATA_LICENSE.md` and `NOTICE.md`.

The output contains computed factual statistics, not redistributed Wikipedia
prose, and the CC0 dedication does not relicense any Wikimedia content.
Wikimedia says text is generally available under CC BY-SA 4.0 and GFDL, subject
to exceptions and page-specific attribution/history. Its Terms also address
free reuse of facts and waiver of applicable sui-generis database rights. See
the [dump legal notice][dump-legal], [Wikimedia Terms of Use section 7][terms],
[Chinese Wikipedia][zhwiki], and the immutable dump URL recorded in each
metadata file. This project is not legal advice.

[api]: https://foundation.wikimedia.org/wiki/Policy:Wikimedia_Foundation_API_Usage_Guidelines/en
[converter]: https://www.mediawiki.org/wiki/Language_Converter
[dump-legal]: https://dumps.wikimedia.org/legal.html
[dumps]: https://meta.wikimedia.org/wiki/Data_dumps
[opencc]: https://github.com/BYVoid/OpenCC#configurations-%E9%85%8D%E7%BD%AE%E6%96%87%E4%BB%B6
[terms]: https://foundation.wikimedia.org/wiki/Policy:Terms_of_Use/en#7._Licensing_of_Content
[unicode-scripts]: https://www.unicode.org/Public/UCD/latest/ucd/Scripts.txt
[user-agent]: https://foundation.wikimedia.org/wiki/Policy:Wikimedia_Foundation_User-Agent_Policy/en
[zhwiki]: https://zh.wikipedia.org/
