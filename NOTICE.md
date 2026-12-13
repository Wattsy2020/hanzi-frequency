# Dataset provenance and attribution notice

Both frequency datasets are computed from a single dated Chinese Wikipedia (`zhwiki`)
`pages-articles.xml.bz2` dump published by Wikimedia. The exact immutable dump
URL, date, size, and SHA-1 are recorded in
`data/hanzi-frequency.metadata.json` and `data/word-frequency.metadata.json`. Article-specific attribution and revision
history are available through <https://zh.wikipedia.org/>.

Wikimedia text is generally licensed under Creative Commons Attribution-
ShareAlike 4.0 and the GNU Free Documentation License, with exceptions possible
for particular contributions and embedded material. Consult:

- <https://dumps.wikimedia.org/legal.html>
- <https://foundation.wikimedia.org/wiki/Policy:Terms_of_Use/en#7._Licensing_of_Content>
- <https://creativecommons.org/licenses/by-sa/4.0/>
- <https://www.gnu.org/licenses/fdl-1.3.html>

The TSVs contain aggregate counts for characters and segmented words.
The [CC0 dedication](DATA_LICENSE.md) covers the producer's rights in both
frequency TSVs and their metadata.
The compressed corpus contains tokenized Wikipedia prose and stays in the local cache.

Word segmentation uses the Chinese Penn Treebank model in
[Stanford CoreNLP](https://stanfordnlp.github.io/CoreNLP/tools_segmenter.html).
The tool fetches the code and Chinese models separately. Their version and
the segmentation rules appear in the corpus and word metadata.

Mainland conversion and word spelling normalization use dictionaries from
[OpenCC](https://github.com/BYVoid/OpenCC) by BYVoid and contributors,
distributed under [Apache-2.0](LICENSE-APACHE). The pinned
[`zhconv` 0.4.1](https://github.com/Gowee/zhconv-rs#license) dependency
bundles OpenCC revision [`eec2a142`](https://github.com/BYVoid/OpenCC/tree/eec2a142e9debfc2c6070d349a4bd183c4a5e046/data/dictionary).
The word counter combines the forward and reversed phrase mappings with
[local exceptions](src/word/exceptions.tsv). The build disables `zhconv`'s
GPL-licensed MediaWiki table feature while retaining its parser for page-local
inline conversion syntax.
