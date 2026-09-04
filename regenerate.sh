#!/bin/sh
set -eu

if [ -z "${WIKIMEDIA_CONTACT:-}" ]; then
    echo "WIKIMEDIA_CONTACT is required (email, URL, or Wikimedia user reference)" >&2
    exit 2
fi

cargo run --release --locked -- run \
    --contact "$WIKIMEDIA_CONTACT" \
    --cache-dir .cache/hanzi-frequency \
    --output data/hanzi-frequency.tsv \
    --metadata data/hanzi-frequency.metadata.json
