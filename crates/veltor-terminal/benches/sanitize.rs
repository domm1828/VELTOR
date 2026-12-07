//! Throughput of the output sanitizer on a realistic mixed stream (issue #26).

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use veltor_terminal::{OscPolicy, OutputSanitizer};

fn bench_sanitize(c: &mut Criterion) {
    // Plain text + a CSI color sequence + an OSC title + an OSC 52 clipboard
    // write — the kind of mix a real program emits.
    let unit = b"\x1b[32mhello\x1b[0m world \x1b]0;title\x07 \x1b]52;c;aGVsbG8=\x07\n";
    let mut input = Vec::new();
    while input.len() < 64 * 1024 {
        input.extend_from_slice(unit);
    }

    let mut group = c.benchmark_group("sanitize");
    group.throughput(Throughput::Bytes(input.len() as u64));
    group.bench_function("mixed_64k", |b| {
        b.iter(|| {
            let mut s = OutputSanitizer::new(OscPolicy {
                clipboard_write: false,
            });
            black_box(s.feed(black_box(&input)))
        })
    });
    group.finish();
}

criterion_group!(benches, bench_sanitize);
criterion_main!(benches);
