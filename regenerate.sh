#!/bin/sh
set -eu

exec cargo run --release --locked -- run "$@"
