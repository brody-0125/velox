//! Observation-only Wasm ABI shared by v1 and offline replay.
use serde::Serialize;
use velox_wasm_host::{FaultCode, ModuleHealth, PooledWasmHost};

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum Execution {
    Unrepresentable,
    Evaluated {
        score: i32,
        fuel: u64,
    },
    Fallback {
        cause: &'static str,
        newly_quarantined: bool,
        fuel: u64,
    },
}

// Preserve the v1 conversion order, including halfway rounding and signed limits.
fn milli(value: f64) -> Option<i32> {
    let scaled = (value * 1000.0).round();
    if (i32::MIN as f64..=i32::MAX as f64).contains(&scaled) {
        Some(scaled as i32)
    } else {
        None
    }
}

fn cause(code: Option<&FaultCode>) -> &'static str {
    match code {
        Some(FaultCode::FuelExceeded) => "fuel",
        Some(FaultCode::EpochTimeout) => "epoch",
        Some(FaultCode::MemoryBounds) => "memory",
        Some(FaultCode::InputTooLarge) => "input_size",
        Some(FaultCode::CompileOrInstantiate(_)) => "instantiate",
        Some(FaultCode::Trap(_)) => "trap",
        Some(FaultCode::InvalidLimits) => "limits",
        Some(FaultCode::UnsupportedFeature) => "feature",
        Some(FaultCode::RevisionNotIncreasing) => "revision",
        None => "unspecified",
    }
}

pub(crate) fn evaluate(host: &mut PooledWasmHost, value: f64) -> Execution {
    let Some(input) = milli(value) else {
        return Execution::Unrepresentable;
    };
    let active = host.health == ModuleHealth::Active;
    let result = host.evaluate_pair(input, 0);
    if result.used_host_fallback {
        Execution::Fallback {
            cause: cause(result.fault.as_ref()),
            newly_quarantined: active && host.health == ModuleHealth::Quarantined,
            fuel: result.fuel_consumed,
        }
    } else {
        Execution::Evaluated {
            score: result.value,
            fuel: result.fuel_consumed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_milli_boundaries_and_deceleration() {
        assert_eq!(milli(0.0), Some(0));
        assert_eq!(milli(0.0005), Some(1));
        assert_eq!(milli(-0.0005), Some(-1));
        assert_eq!(milli(-4.0004), Some(-4000));
        assert_eq!(milli(-4.0006), Some(-4001));
        assert_eq!(milli(2147483.647), Some(i32::MAX));
        assert_eq!(milli(-2147483.648), Some(i32::MIN));
        for bad in [2147483.648, -2147483.649, f64::NAN, f64::MAX, f64::INFINITY] {
            assert_eq!(milli(bad), None);
        }
    }

    #[cfg(feature = "jit")]
    #[test]
    fn fallback_never_carries_a_score_and_quarantine_is_a_transition() {
        let bytes = wat::parse_str(
            r#"(module (func (export "evaluate") (param i32) (result i32) unreachable))"#,
        )
        .unwrap();
        let mut host = PooledWasmHost::from_wasm_bytes(&bytes, Default::default(), 17).unwrap();
        assert_eq!(evaluate(&mut host, f64::MAX), Execution::Unrepresentable);
        assert_eq!(host.telemetry.evaluations, 0);
        for first in [true, false] {
            let outcome = evaluate(&mut host, 1.0);
            let json = serde_json::to_value(outcome).unwrap();
            assert_eq!(json["status"], "fallback");
            assert_eq!(json["newly_quarantined"], first);
            assert_eq!(json["cause"], "trap");
            assert!(json.get("score").is_none());
        }
        assert_eq!(host.telemetry.traps, 1);
    }
}
