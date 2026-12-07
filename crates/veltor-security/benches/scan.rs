//! Secret-scanning throughput over a large, mostly-clean text (issue #26).

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use veltor_security::scan_secrets;

fn bench_scan(c: &mut Criterion) {
    let mut text = String::new();
    for i in 0..4000 {
        text.push_str("line ");
        text.push_str(&i.to_string());
        text.push_str(": ordinary log content with no secrets in it at all\n");
    }
    // A few real-looking hits sprinkled in so the match path is exercised.
    text.push_str("token = \"sk-abcdefghijklmnopqrstuvwxyz0123\"\n");
    text.push_str("aws_key = AKIAIOSFODNN7EXAMPLE\n");
    text.push_str("gh = ghp_0123456789abcdefghijklmnopqrstuvwxyz\n");

    let mut group = c.benchmark_group("scan_secrets");
    group.throughput(Throughput::Bytes(text.len() as u64));
    group.bench_function("mostly_clean", |b| {
        b.iter(|| black_box(scan_secrets(black_box(&text))))
    });
    group.finish();
}

criterion_group!(benches, bench_scan);
criterion_main!(benches);
