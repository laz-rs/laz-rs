# Fuzzing

Requires [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) (`cargo install cargo-fuzz`),
a nightly toolchain, and a C++ compiler (libFuzzer is built from source).

## Targets

- `decompress`: corrupts valid LAZ data (the test files, and generated data for the other point formats)
  and decompresses it with one of the APIs (sequential, selective, seek, parallel, appenders).
  Corrupted data must result in an error: a panic or an abort is a bug.
- `roundtrip`: compresses arbitrary points, for every point format and compression version,
  decompresses them, and checks they are the same.

Debug assertions and overflow checks are enabled. Allocations bigger than 256 MiB fail,
so a fallible allocation returns an error, while an infallible one aborts, which is reported as a crash.

## Running

```shell
cd fuzz
cargo +nightly fuzz run decompress
# Or for a given time, in seconds
cargo +nightly fuzz run roundtrip -- -max_total_time=600
# Or on 8 cores (each input takes a few milliseconds, so more cores help)
cargo +nightly fuzz run decompress -- -fork=8
```

To reproduce a crash, and see the input that caused it:

```shell
cargo +nightly fuzz run decompress artifacts/decompress/crash-<hash>
cargo +nightly fuzz fmt decompress artifacts/decompress/crash-<hash>
```
