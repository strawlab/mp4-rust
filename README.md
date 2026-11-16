# mp4
> MP4 Reader and Writer in Rust 🦀

This is [strawlab](https://github.com/strawlab)'s fork of
[alfg/mp4-rust](https://github.com/alfg/mp4-rust), whose last commit is from
August 2023. Changes over upstream 0.14.0 include:

* writing edit lists (`elst`), negative composition offsets (`ctts` version
  1) and the `cslg` box, for streams with B-frames;
* the `avcC` fields for chroma format and bit depths (High profiles), read and
  written;
* reading damaged or hostile files returns errors instead of panicking,
  looping forever or allocating without bound (tested by reading every
  truncation and many one-byte and one-word changes of the sample files);
* writing returns errors instead of truncating values that do not fit their
  fields;
* Rust 2024 edition, rust 1.100 or later, strict lints, no `unsafe`.

The crate is not published; use it as a git dependency (see Install).

`mp4` is a Rust library to read and write ISO-MP4 files. This package contains MPEG-4 specifications defined in parts:
* [ISO/IEC 14496-12](https://en.wikipedia.org/wiki/ISO/IEC_base_media_file_format) - ISO Base Media File Format (QuickTime, MPEG-4, etc)
* [ISO/IEC 14496-14](https://en.wikipedia.org/wiki/MPEG-4_Part_14) - MP4 file format
* ISO/IEC 14496-17 - Streaming text format

#### Example
```rust
use std::fs::File;
use std::io::{BufReader};
use mp4::{Result};

fn main() -> Result<()> {
    let f = File::open("tests/samples/minimal.mp4")?;
    let size = f.metadata()?.len();
    let reader = BufReader::new(f);

    let mp4 = mp4::Mp4Reader::read_header(reader, size)?;

    // Print boxes.
    println!("major brand: {}", mp4.ftyp.major_brand);
    println!("timescale: {}", mp4.moov.mvhd.timescale);

    // Use available methods.
    println!("size: {}", mp4.size());

    let compatible_brands: Vec<String> =
        mp4.compatible_brands().iter().map(ToString::to_string).collect();
    println!("compatible brands: {}", compatible_brands.join(","));
    println!("duration: {:?}", mp4.duration());

    // Track info.
    for track in mp4.tracks().values() {
        println!(
            "track: #{}({}) {} : {}",
            track.track_id(),
            track.language(),
            track.track_type()?,
            track.box_type()?,
        );
    }
    Ok(())
}
```

See [examples/](examples/) for more examples.

#### Install
Add to your `Cargo.toml`, with the revision you want:
```toml
mp4 = { git = "https://github.com/strawlab/mp4-rust", rev = "..." }
```

#### Documentation
```
cargo doc --open
```

## Development

#### Requirements
* [Rust](https://www.rust-lang.org/) 1.100 or later

#### Build
```
cargo build
```


#### Run Examples
* `mp4info`
```
cargo run --example mp4info <movie.mp4>
```

* `mp4dump`
```
cargo run --example mp4dump <movie.mp4>
```

#### Run Tests
```
cargo test
```

With print statement output.
```
cargo test -- --nocapture
```

#### Run Cargo fmt
Run fmt to catch formatting errors.

```
rustup component add rustfmt
cargo fmt --all -- --check
```

#### Run Clippy
The lints are configured in `Cargo.toml`; CI allows no warnings.

```
rustup component add clippy
cargo clippy --all-targets -- -D warnings
```

#### Run Benchmark Tests
```
cargo bench
```

View HTML report at `target/criterion/report/index.html`

#### Generate Docs
```
cargo doc --no-deps
```

View at `target/doc/mp4/index.html`

## Web Assembly
See the [mp4-inspector](https://github.com/alfg/mp4-inspector) project as a reference for using this library in Javascript via Web Assembly.

## Related Projects
* https://github.com/mozilla/mp4parse-rust
* https://github.com/pcwalton/rust-media
* https://github.com/alfg/mp4

## License
MIT

[docs]: https://docs.rs/mp4
[docs-badge]: https://img.shields.io/badge/docs-online-5023dd.svg?style=flat-square
