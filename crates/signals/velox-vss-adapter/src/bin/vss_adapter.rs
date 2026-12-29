//! Finite local JSON-lines observation reader. No KUKSA network transport or
//! target-value writes are present in this executable.
#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        env,
        io::{self, Write},
        time::{Duration, Instant},
    };
    use velox_canonical_validate::read_config_yaml;
    use velox_os_adapters::VehicleOsAdapter;
    use velox_shm_ipc::{sealed::ObserverInput, ConsumerSlot};
    use velox_vss_adapter::Adapter;

    let a: Vec<_> = env::args().collect();
    if a.len() != 6
        || a[4]
            .parse::<usize>()
            .ok()
            .filter(|v| *v > 0 && *v <= 1_000_000)
            .is_none()
    {
        return Err(
            "usage: vss_adapter SHM_NAME CANONICAL_YAML OVERLAY_YAML MAX_FRAMES IDLE_TIMEOUT_MS"
                .into(),
        );
    }
    if env::var("VELOX_VSS_DIRECTION").is_ok_and(|s| s != "CANONICAL_TO_VSS_READ_ONLY") {
        return Err("reverse projection forbidden".into());
    }
    let adapter = Adapter::load(&read_config_yaml(&a[2])?, &read_config_yaml(&a[3])?)
        .map_err(|e| format!("{e:?}"))?;
    let mut ring =
        ObserverInput::open(&a[1], ConsumerSlot::VssAdapter).map_err(|e| format!("{e:?}"))?;
    let frames = a[4].parse::<usize>()?;
    let idle = Duration::from_millis(a[5].parse::<u64>()?);
    if idle.is_zero() || idle > Duration::from_secs(60) {
        return Err("invalid idle timeout".into());
    }
    let mut last = Instant::now();
    let mut output = io::stdout().lock();
    let mut observed = 0;
    while observed < frames {
        match ring
            .pop_frame_for(ConsumerSlot::VssAdapter)
            .map_err(|e| format!("{e:?}"))?
        {
            Some((frame, lost)) => {
                observed += 1;
                last = Instant::now();
                let now = VehicleOsAdapter::read_boottime_ns()?;
                if let Some(point) = adapter
                    .project(&frame, now, lost)
                    .map_err(|e| format!("{e:?}"))?
                {
                    serde_json::to_writer(&mut output, &point)?;
                    output.write_all(b"\n")?;
                    output.flush()?;
                }
            }
            None if last.elapsed() >= idle => {
                return Err("idle timeout before requested frame count".into())
            }
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    Ok(())
}

#[cfg(not(all(target_os = "linux", target_has_atomic = "64")))]
fn main() {
    eprintln!("Linux 64-bit atomic shared memory required");
    std::process::exit(2);
}
