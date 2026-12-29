use serde_json::{json, Value};
use std::{hint::black_box, time::Instant};
use velox_shm_ipc::{ConsumerSlot, SpmrRing, TracedCanonicalFrame};
const N: usize = 100_000;
fn measure(label: &str, readers: usize, mut run: impl FnMut(usize)) {
    let mut ns = Vec::with_capacity(N);
    let total = Instant::now();
    for n in 0..N {
        let t = Instant::now();
        run(n);
        ns.push(t.elapsed().as_nanos() as u64);
    }
    let elapsed = total.elapsed().as_secs_f64();
    ns.sort_unstable();
    let p = |q: f64| ns[((N as f64 * q).ceil() as usize).saturating_sub(1)];
    let row: Value = json!({"condition":label,"samples":N,"readers":readers,
        "elapsed_seconds":elapsed,"operations_per_second":N as f64/elapsed,
        "p50_ns":p(0.5),"p95_ns":p(0.95),"p99_ns":p(0.99),"max_ns":ns[N-1],
        "scope":"single_thread_in_process_observation_cycle"});
    println!("{row}");
}
fn frame(n: usize) -> TracedCanonicalFrame {
    TracedCanonicalFrame::new_root(1, n as u64 + 1, n as u64, 101, n as f64, 0, false).unwrap()
}
fn main() {
    measure("frame_construction_only", 0, |n| {
        black_box(frame(n));
    });
    for (name, ring, slots) in [
        (
            "spsc_one_reader",
            SpmrRing::spsc(256).unwrap(),
            vec![ConsumerSlot::SignalSentinel],
        ),
        (
            "spmr_one_reader",
            SpmrRing::new(256).unwrap(),
            vec![ConsumerSlot::SignalSentinel],
        ),
        (
            "spmr_four_readers",
            SpmrRing::new(256).unwrap(),
            vec![
                ConsumerSlot::SignalSentinel,
                ConsumerSlot::MetricsExporter,
                ConsumerSlot::SpoolWriter,
                ConsumerSlot::VssAdapter,
            ],
        ),
    ] {
        let mut p = ring.producer().unwrap();
        let mut readers: Vec<_> = slots.iter().map(|s| ring.consumer(*s).unwrap()).collect();
        measure(name, readers.len(), |n| {
            p.push_frame(frame(n)).unwrap();
            for reader in &mut readers {
                let (f, lost) = reader.pop_frame().unwrap().unwrap();
                assert_eq!(lost, 0);
                assert_eq!(f.value, n as f64);
                black_box(f);
            }
        });
    }
    let ring = SpmrRing::new(256).unwrap();
    let mut p = ring.producer().unwrap();
    let mut r = ring.consumer(ConsumerSlot::SignalSentinel).unwrap();
    for n in 0..10_000 {
        p.push_frame(frame(n)).unwrap();
    }
    let (first, lost) = r.pop_frame().unwrap().unwrap();
    assert_eq!(lost, 9744);
    assert_eq!(first.value, 9744.);
    println!(
        "{}",
        json!({"condition":"spmr_stalled_reader","produced":10000,"capacity":256,
       "first_retained_value":first.value,"reported_overruns":lost,"scope":"single_thread_in_process"})
    );
}
