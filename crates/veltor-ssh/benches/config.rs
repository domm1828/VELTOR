//! Parsing throughput for the two SSH text parsers (issue #26).

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use veltor_ssh::{parse_ssh_config, KnownHosts};

fn bench_ssh_config(c: &mut Criterion) {
    let mut text = String::new();
    for i in 0..500 {
        text.push_str(&format!(
            "Host host{i}\n    HostName 10.0.{}.{}\n    User user{i}\n    Port 22\n\n",
            i / 255,
            i % 255
        ));
    }
    c.bench_function("parse_ssh_config_500_hosts", |b| {
        b.iter(|| black_box(parse_ssh_config(black_box(&text))))
    });
}

fn bench_known_hosts(c: &mut Criterion) {
    let mut text = String::new();
    for i in 0..500 {
        text.push_str(&format!(
            "host{i}.example.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAID{i:056}\n"
        ));
    }
    c.bench_function("parse_known_hosts_500", |b| {
        b.iter(|| black_box(KnownHosts::parse(black_box(&text))))
    });
}

criterion_group!(benches, bench_ssh_config, bench_known_hosts);
criterion_main!(benches);
