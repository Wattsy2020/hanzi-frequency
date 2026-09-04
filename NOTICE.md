# Dataset provenance and attribution notice

The frequency dataset is computed from a dated Chinese Wikipedia (`zhwiki`)
`pages-articles.xml.bz2` dump published by Wikimedia. The exact immutable dump
URL, date, size, and SHA-1 are recorded in
`data/hanzi-frequency.metadata.json`. Article-specific attribution and revision
history are available through <https://zh.wikipedia.org/>.

Wikimedia text is generally licensed under Creative Commons Attribution-
ShareAlike 4.0 and the GNU Free Documentation License, with exceptions possible
for particular contributions and embedded material. Consult:

- <https://dumps.wikimedia.org/legal.html>
- <https://foundation.wikimedia.org/wiki/Policy:Terms_of_Use/en#7._Licensing_of_Content>
- <https://creativecommons.org/licenses/by-sa/4.0/>
- <https://www.gnu.org/licenses/fdl-1.3.html>

The TSV reports only individual Unicode Han characters and computed frequency
statistics. It does not contain or redistribute Wikipedia article prose. The
dataset producer's CC0 dedication in `DATA_LICENSE.md` applies only to rights
held by that producer and does not relicense Wikimedia content.

Mainland conversion uses OpenCC-derived dictionaries distributed under
Apache-2.0 through `zhconv`. This build disables `zhconv`'s GPL-licensed
MediaWiki table feature while retaining its parser for page-local inline
conversion syntax. See <https://github.com/BYVoid/OpenCC> and
<https://github.com/Gowee/zhconv-rs#license>.
