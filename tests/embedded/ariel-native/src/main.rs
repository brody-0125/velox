//! Host-only Ariel OS task. A line of test input triggers one synthetic sample.
#![no_main]

use ariel_os::debug::{ExitCode, exit};
use ariel_os_sensors::{
    Label, MeasurementUnit,
    sensor::{ReadingChannel, Sample, SampleMetadata},
};
use std::io::{self, BufRead, Write};

fn encode(channel: &ReadingChannel, sample: Sample) -> String {
    match sample.metadata() {
        SampleMetadata::SymmetricalError {
            deviation,
            bias,
            scaling,
        } => format!(
            r#"{{"kind":"reading","raw":{},"scale":{},"accuracy":{{"kind":"symmetric","bias":{},"deviation":{},"scale":{}}}}}"#,
            sample.value().unwrap(),
            channel.scaling(),
            bias,
            deviation,
            scaling
        ),
        SampleMetadata::ChannelTemporarilyUnavailable => {
            assert!(sample.value().is_err());
            r#"{"kind":"temporarily_unavailable"}"#.into()
        }
        SampleMetadata::ChannelDisabled => {
            assert!(sample.value().is_err());
            r#"{"kind":"disabled"}"#.into()
        }
        _ => panic!("unexpected fixture metadata"),
    }
}

#[ariel_os::task(autostart)]
async fn main() {
    let channel = ReadingChannel::new(Label::GroundSpeed, -6, MeasurementUnit::MeterPerSecond);
    assert!(matches!(channel.label(), Label::GroundSpeed));
    assert!(matches!(channel.unit(), MeasurementUnit::MeterPerSecond));
    let mut sequence = 0_u64;
    println!("EIT1 READY");
    io::stdout().flush().unwrap();
    for line in io::stdin().lock().lines() {
        let command = line.unwrap();
        let sample = match command.as_str() {
            "stop" => {
                println!("EIT1 END {sequence}");
                io::stdout().flush().unwrap();
                exit(ExitCode::SUCCESS);
                return;
            }
            "unavailable" => Sample::new(0, SampleMetadata::ChannelTemporarilyUnavailable),
            "disabled" => Sample::new(0, SampleMetadata::ChannelDisabled),
            raw => Sample::new(
                raw.parse::<i32>().expect("expected signed micro-metres per second"),
                SampleMetadata::SymmetricalError {
                    bias: 0,
                    deviation: 3,
                    scaling: -1,
                },
            ),
        };
        sequence += 1;
        let result = encode(&channel, sample);
        println!(
            r#"EIT1 {{"contract":"eit-source/1","channel":"GroundSpeed","sequence":{sequence},"unit":"m/s","result":{result}}}"#
        );
        io::stdout().flush().unwrap();
    }
    panic!("missing stop command");
}
