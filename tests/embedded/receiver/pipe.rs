// Test-only child of measurement::replay in a disposable build. Keep the same
// private Receiver across all events. Never expose the internal DTOs as an API.
use super::{Receiver, measurement_replay};
use std::io::{self, BufRead, Write};

#[test]
#[ignore = "driven by the embedded integration runner"]
fn serve() {
    let yaml = std::fs::read_to_string(std::env::var("EIT_REGISTRY").unwrap()).unwrap();
    let mut lines = io::stdin().lock().lines();
    let header = lines.next().unwrap().unwrap();
    assert!(header.len() <= 16384);
    let mut receiver = Receiver::new(&yaml, serde_json::from_str(&header).unwrap()).unwrap();
    let mut schedule = format!("{header}\n");
    let mut decisions = Vec::new();
    let mut count = 0;
    println!("\nEIT2 READY");
    io::stdout().flush().unwrap();
    for line in lines {
        let line = line.unwrap();
        if line == "finish" {
            // The pipe is incremental. Finite replay must agree on every row.
            assert!(count > 0);
            let batch = measurement_replay(&yaml, schedule.as_bytes()).unwrap();
            assert_eq!(decisions, batch);
            println!("EIT2 END {count}");
            io::stdout().flush().unwrap();
            return;
        }
        count += 1;
        assert!(line.len() <= 4096 && count <= 4096);
        schedule.push_str(&line);
        schedule.push('\n');
        assert!(schedule.len() <= super::MAX_REPLAY);
        let row = receiver.step(serde_json::from_str(&line).unwrap()).unwrap();
        serde_json::to_writer(&mut decisions, &row).unwrap();
        decisions.push(b'\n');
        assert!(decisions.len() <= super::MAX_REPLAY);
        println!("EIT2 {row}");
        io::stdout().flush().unwrap();
    }
    panic!("EOF before finish");
}
