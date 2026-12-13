<h1 align="center">tally</h1>

<p align="center">
  <em>Count things in text files, fast.</em><br>
  <a href="https://example.com/tally/actions"><img alt="CI" src="https://example.com/tally/badge.svg"></a>
</p>

`tally` counts words, lines, and matches of a pattern across many files and prints a table.
It is like `wc` with `grep -c` glued on, plus a summary.

## Install

```sh
cargo install tally
```

Or grab a binary from the [releases page](https://example.com/tally/releases).

## Usage

```console
$ tally --pattern TODO src/
file              lines  words  TODO
src/main.rs         212    901     3
src/count.rs        148    604     0
total               360   1505     3
```

### Options

| Flag | Meaning | Default |
|:-----|:--------|:--------|
| `-p`, `--pattern <RE>` | count matches of `RE` | none |
| `-g`, `--glob <G>` | only files matching `G` | `*` |
| `--json` | print JSON instead of a table | off |
| `--no-ignore` | also read files in `.gitignore` | off |

<details>
<summary>Why not just use <code>wc</code>?</summary>

`wc` doesn't respect `.gitignore`, and piping `find` into `grep -c` into `paste` gets old.

</details>

## Building from source

1. Install Rust 1.80 or newer.
2. `git clone https://example.com/tally && cd tally`
3. `cargo build --release`

The binary ends up in `target/release/tally`.

## License

MIT &copy; 2026 the tally authors. See `LICENSE`.
