use crate::{HostRuleTelemetry, VerifiedAot};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use wasmtime::{
    Config, Engine, Instance, Module, Store, StoreLimits, StoreLimitsBuilder, Trap, TypedFunc,
};
const WASM_PAGE_BYTES: usize = 65536;
#[cfg(feature = "jit")]
const MAX_MODULE_BYTES: usize = 4 * 1024 * 1024;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasmLimits {
    pub fuel_budget: u64,
    pub memory_pages: u32,
    pub exec_timeout_ms: u64,
    pub input_max_bytes: usize,
    pub output_max_bytes: usize,
}
impl Default for WasmLimits {
    fn default() -> Self {
        Self {
            fuel_budget: 1000000,
            memory_pages: 32,
            exec_timeout_ms: 25,
            input_max_bytes: 16384,
            output_max_bytes: 4096,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleHealth {
    Active,
    Quarantined,
}
pub type HostState = ModuleHealth;
pub type SentinelState = ModuleHealth;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FaultCode {
    FuelExceeded,
    EpochTimeout,
    MemoryBounds,
    InputTooLarge,
    CompileOrInstantiate(String),
    Trap(String),
    InvalidLimits,
    UnsupportedFeature,
    RevisionNotIncreasing,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionOutcome {
    pub value: i32,
    pub used_host_fallback: bool,
    pub fault: Option<FaultCode>,
    pub fuel_consumed: u64,
}
struct HostStoreData {
    limits: StoreLimits,
}
enum EvalFunc {
    One(TypedFunc<i32, i32>),
    Two(TypedFunc<(i32, i32), i32>),
}
struct Active {
    store: Store<HostStoreData>,
    func: EvalFunc,
}
pub struct PooledWasmHost {
    engine: Engine,
    active: Option<Active>,
    pub limits: WasmLimits,
    pub health: ModuleHealth,
    pub fault_count: u64,
    pub last_fault: Option<FaultCode>,
    pub host_fallback_value: i32,
    pub telemetry: HostRuleTelemetry,
    epoch_stop: Arc<AtomicBool>,
    epoch_thread: Option<JoinHandle<()>>,
}
pub type WasmPolicyHost = PooledWasmHost;
fn limits_valid(l: &WasmLimits) -> bool {
    l.fuel_budget > 0
        && l.memory_pages > 0
        && l.memory_pages <= 1024
        && l.exec_timeout_ms > 0
        && l.exec_timeout_ms <= 10000
        && l.input_max_bytes >= 4
        && l.output_max_bytes >= 4
}
fn config() -> Config {
    let mut c = Config::new();
    c.consume_fuel(true);
    c.epoch_interruption(true);
    // No WASI, host calls, threads or guest access to platform resources.
    c
}
fn make_engine() -> Result<Engine, FaultCode> {
    Engine::new(&config()).map_err(|e| FaultCode::CompileOrInstantiate(e.to_string()))
}
fn classify(e: &wasmtime::Error) -> FaultCode {
    match e.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => FaultCode::FuelExceeded,
        Some(Trap::Interrupt) => FaultCode::EpochTimeout,
        Some(Trap::MemoryOutOfBounds) => FaultCode::MemoryBounds,
        Some(t) => FaultCode::Trap(format!("{t:?}")),
        None => {
            let msg = e.to_string();
            if msg.to_ascii_lowercase().contains("memory")
                || msg.to_ascii_lowercase().contains("resource limit")
            {
                FaultCode::MemoryBounds
            } else {
                FaultCode::CompileOrInstantiate(msg)
            }
        }
    }
}
impl PooledWasmHost {
    fn empty(limits: WasmLimits, fallback: i32) -> Result<Self, FaultCode> {
        if !limits_valid(&limits) {
            return Err(FaultCode::InvalidLimits);
        }
        let engine = make_engine()?;
        let epoch_stop = Arc::new(AtomicBool::new(false));
        let stop = epoch_stop.clone();
        let ticker_engine = engine.clone();
        let ticker = thread::Builder::new()
            .name("velox-sentinel-epoch".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    thread::park_timeout(Duration::from_millis(1));
                    if !stop.load(Ordering::Acquire) {
                        ticker_engine.increment_epoch();
                    }
                }
            })
            .map_err(|e| FaultCode::CompileOrInstantiate(e.to_string()))?;
        Ok(Self {
            engine,
            active: None,
            limits,
            health: ModuleHealth::Quarantined,
            fault_count: 0,
            last_fault: None,
            host_fallback_value: fallback,
            telemetry: HostRuleTelemetry::default(),
            epoch_stop,
            epoch_thread: Some(ticker),
        })
    }
    #[cfg(feature = "jit")]
    pub fn from_wasm_bytes(
        bytes: &[u8],
        limits: WasmLimits,
        fallback: i32,
    ) -> Result<Self, FaultCode> {
        let mut host = Self::empty(limits, fallback)?;
        host.reload_wasm(bytes, 1)?;
        Ok(host)
    }
    #[cfg(feature = "aot")]
    pub fn from_verified_aot(
        verified: &VerifiedAot,
        limits: WasmLimits,
        fallback: i32,
    ) -> Result<Self, FaultCode> {
        let mut host = Self::empty(limits, fallback)?;
        host.reload_aot(verified)?;
        Ok(host)
    }
    fn instantiate(&self, module: &Module) -> Result<Active, FaultCode> {
        if module.imports().next().is_some() {
            return Err(FaultCode::CompileOrInstantiate(
                "guest imports are not supported".into(),
            ));
        }
        let limits = StoreLimitsBuilder::new()
            .memory_size(self.limits.memory_pages as usize * WASM_PAGE_BYTES)
            .instances(1)
            .tables(1)
            .memories(1)
            .table_elements(4096)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(&self.engine, HostStoreData { limits });
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(self.limits.fuel_budget)
            .map_err(|e| FaultCode::CompileOrInstantiate(e.to_string()))?;
        store.set_epoch_deadline(self.limits.exec_timeout_ms.max(1));
        let instance = Instance::new(&mut store, module, &[]).map_err(|e| classify(&e))?;
        let func = if let Ok(f) = instance.get_typed_func::<i32, i32>(&mut store, "evaluate") {
            EvalFunc::One(f)
        } else if let Ok(f) = instance.get_typed_func::<(i32, i32), i32>(&mut store, "eval_policy")
        {
            EvalFunc::Two(f)
        } else {
            return Err(FaultCode::CompileOrInstantiate(
                "missing supported evaluate/eval_policy export".into(),
            ));
        };
        Ok(Active { store, func })
    }
    fn install(&mut self, module: Module, revision: u64) -> Result<(), FaultCode> {
        if revision <= self.telemetry.revision {
            return Err(FaultCode::RevisionNotIncreasing);
        }
        let next = self.instantiate(&module)?;
        self.active = Some(next);
        self.health = ModuleHealth::Active;
        self.last_fault = None;
        self.telemetry.reset_for(revision);
        Ok(())
    }
    #[cfg(feature = "jit")]
    pub fn reload_wasm(&mut self, bytes: &[u8], revision: u64) -> Result<(), FaultCode> {
        if bytes.is_empty() || bytes.len() > MAX_MODULE_BYTES {
            return Err(FaultCode::InputTooLarge);
        }
        if revision <= self.telemetry.revision {
            return Err(FaultCode::RevisionNotIncreasing);
        }
        let module = Module::new(&self.engine, bytes)
            .map_err(|e| FaultCode::CompileOrInstantiate(e.to_string()))?;
        self.install(module, revision)
    }
    /// Use the runtime's Wasm policy. On GNU/Linux amd64, precompile for the
    /// baseline target instead of inferring optional CPU features from the
    /// build runner. Signing remains a separate offline operation.
    #[cfg(feature = "jit")]
    pub fn precompile_module(bytes: &[u8]) -> Result<Vec<u8>, FaultCode> {
        if bytes.is_empty() || bytes.len() > MAX_MODULE_BYTES {
            return Err(FaultCode::InputTooLarge);
        }
        let mut compiler = config();
        if cfg!(all(
            target_arch = "x86_64",
            target_os = "linux",
            target_env = "gnu"
        )) {
            compiler
                .target("x86_64-unknown-linux-gnu")
                .map_err(|e| FaultCode::CompileOrInstantiate(e.to_string()))?;
        }
        Engine::new(&compiler)
            .and_then(|engine| engine.precompile_module(bytes))
            .map_err(|e| FaultCode::CompileOrInstantiate(e.to_string()))
    }
    #[cfg(feature = "aot")]
    pub fn reload_aot(&mut self, verified: &VerifiedAot) -> Result<(), FaultCode> {
        if verified.revision() <= self.telemetry.revision {
            return Err(FaultCode::RevisionNotIncreasing);
        }
        // SAFETY: VerifiedAot is constructed only after an operator-trusted native
        // compiler signature and digest are checked, including engine/target/config.
        // Wasmtime rejects incompatible serialized metadata; trusted native compiler
        // output is required, not merely any signed blob.
        #[allow(unsafe_code)]
        let module = unsafe { Module::deserialize(&self.engine, verified.bytes()) }
            .map_err(|e| FaultCode::CompileOrInstantiate(e.to_string()))?;
        self.install(module, verified.revision())
    }
    pub fn should_use_host_fallback(&self) -> bool {
        self.health == ModuleHealth::Quarantined
    }
    pub fn reboot_required(&self) -> bool {
        false
    }
    fn fallback(&mut self, fault: Option<FaultCode>, used: u64) -> ExecutionOutcome {
        self.telemetry.fallback_count = self.telemetry.fallback_count.saturating_add(1);
        ExecutionOutcome {
            value: self.host_fallback_value,
            used_host_fallback: true,
            fault,
            fuel_consumed: used,
        }
    }
    fn quarantine(&mut self, fault: FaultCode, used: u64) -> ExecutionOutcome {
        match &fault {
            FaultCode::FuelExceeded => self.telemetry.fuel_exhausted += 1,
            FaultCode::EpochTimeout => self.telemetry.epoch_timeouts += 1,
            FaultCode::MemoryBounds => self.telemetry.memory_violations += 1,
            _ => self.telemetry.traps += 1,
        };
        self.health = ModuleHealth::Quarantined;
        self.active = None;
        self.last_fault = Some(fault.clone());
        self.fault_count = self.fault_count.saturating_add(1);
        self.fallback(Some(fault), used)
    }
    pub fn evaluate_i32(&mut self, input: i32) -> ExecutionOutcome {
        self.evaluate_pair(input, 0)
    }
    pub fn evaluate_pair(&mut self, a: i32, b: i32) -> ExecutionOutcome {
        self.telemetry.evaluations = self.telemetry.evaluations.saturating_add(1);
        if self.health == ModuleHealth::Quarantined {
            return self.fallback(self.last_fault.clone(), 0);
        }
        let Some(active) = self.active.as_mut() else {
            return self.quarantine(
                FaultCode::CompileOrInstantiate("missing active module".into()),
                0,
            );
        };
        if matches!(&active.func, EvalFunc::Two(_)) && self.limits.input_max_bytes < 8 {
            return self.quarantine(FaultCode::InputTooLarge, 0);
        }
        if let Err(e) = active.store.set_fuel(self.limits.fuel_budget) {
            return self.quarantine(classify(&e), 0);
        }
        active
            .store
            .set_epoch_deadline(self.limits.exec_timeout_ms.max(1));
        let result = match &active.func {
            EvalFunc::One(f) => f.call(&mut active.store, a),
            EvalFunc::Two(f) => f.call(&mut active.store, (a, b)),
        };
        let used = self
            .limits
            .fuel_budget
            .saturating_sub(active.store.get_fuel().unwrap_or(0));
        self.telemetry.fuel_consumed = self.telemetry.fuel_consumed.saturating_add(used);
        match result {
            Ok(value) => ExecutionOutcome {
                value,
                used_host_fallback: false,
                fault: None,
                fuel_consumed: used,
            },
            Err(e) => self.quarantine(classify(&e), used),
        }
    }
}
impl Drop for PooledWasmHost {
    fn drop(&mut self) {
        self.epoch_stop.store(true, Ordering::Release);
        if let Some(t) = self.epoch_thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}
#[cfg(all(test, feature = "jit"))]
mod tests {
    use super::*;
    fn wasm(wat: &str) -> Vec<u8> {
        wat::parse_str(wat).unwrap()
    }
    const VALID: &str = r#"(module (memory 1) (func(export "evaluate")(param i32)(result i32) local.get 0 i32.const 10 i32.add))"#;
    #[test]
    fn normal_pooled_and_failed_reload_preserves_instance() {
        let mut h =
            PooledWasmHost::from_wasm_bytes(&wasm(VALID), WasmLimits::default(), -9).unwrap();
        assert_eq!(h.evaluate_i32(32).value, 42);
        assert!(!h.evaluate_i32(1).used_host_fallback);
        assert!(h.reload_wasm(b"invalid", 2).is_err());
        assert_eq!(h.telemetry.revision, 1);
        assert_eq!(h.evaluate_i32(2).value, 12);
        assert!(h.reload_wasm(&wasm(VALID), 1).is_err());
    }
    #[test]
    fn fuel_exhaustion_quarantine_and_recover() {
        let bad = wasm(
            "(module (func(export \"evaluate\")(param i32)(result i32) (loop br 0) unreachable))",
        );
        let limits = WasmLimits {
            fuel_budget: 100,
            exec_timeout_ms: 100,
            ..WasmLimits::default()
        };
        let mut h = PooledWasmHost::from_wasm_bytes(&bad, limits, 99).unwrap();
        let o = h.evaluate_i32(1);
        assert_eq!(o.fault, Some(FaultCode::FuelExceeded));
        assert!(o.used_host_fallback);
        assert_eq!(h.health, ModuleHealth::Quarantined);
        assert_eq!(h.fault_count, 1);
        assert_eq!(h.evaluate_i32(1).value, 99);
        h.reload_wasm(&wasm(VALID), 2).unwrap();
        assert_eq!(h.health, ModuleHealth::Active);
        assert_eq!(h.telemetry.revision, 2);
        assert_eq!(h.telemetry.fallback_count, 0);
        assert_eq!(h.evaluate_i32(32).value, 42);
        assert!(!h.reboot_required());
    }
    #[test]
    fn epoch_limits_busy_loop() {
        let bad = wasm(
            "(module (func(export \"evaluate\")(param i32)(result i32) (loop br 0) unreachable))",
        );
        let limits = WasmLimits {
            fuel_budget: u64::MAX / 4,
            exec_timeout_ms: 5,
            ..WasmLimits::default()
        };
        let mut h = PooledWasmHost::from_wasm_bytes(&bad, limits, -1).unwrap();
        let result = h.evaluate_i32(1);
        assert_eq!(result.fault, Some(FaultCode::EpochTimeout));
    }
    #[test]
    fn memory_limit_and_no_imports() {
        let bad=wasm("(module (memory 1) (func(export \"evaluate\")(param i32)(result i32) i32.const 10 memory.grow))");
        let l = WasmLimits {
            memory_pages: 1,
            ..WasmLimits::default()
        };
        let mut h = PooledWasmHost::from_wasm_bytes(&bad, l, -1).unwrap();
        assert!(h.evaluate_i32(0).used_host_fallback);
        let import=wasm("(module (import \"host\" \"act\" (func $x)) (func(export \"evaluate\")(param i32)(result i32) call $x i32.const 1))");
        assert!(PooledWasmHost::from_wasm_bytes(&import, l, 0).is_err());
    }
    #[test]
    fn second_abi_supported() {
        let module=wasm("(module (func(export \"eval_policy\")(param i32 i32)(result i32) local.get 0 local.get 1 i32.add))");
        let mut h = PooledWasmHost::from_wasm_bytes(&module, WasmLimits::default(), -1).unwrap();
        assert_eq!(h.evaluate_pair(11, 31).value, 42);
    }
    #[cfg(feature = "aot")]
    #[test]
    fn signed_native_artifact_and_tamper_rejection() {
        use crate::aot::{verify_aot, AotManifest, CONFIG_ID, ENGINE_VERSION};
        use ed25519_dalek::{Signer, SigningKey};
        use sha2::{Digest, Sha256};
        let bytes = PooledWasmHost::precompile_module(&wasm(VALID)).unwrap();
        let m = AotManifest {
            revision: 2,
            compiler_version: ENGINE_VERSION.into(),
            target: AotManifest::host_target(),
            config_id: CONFIG_ID.into(),
            payload_sha256: Sha256::digest(&bytes).into(),
        };
        let test_key = SigningKey::from_bytes(&[37; 32]);
        let sig = test_key.sign(&m.signing_bytes());
        let trusted = test_key.verifying_key();
        let mut tampered = bytes.clone();
        tampered[0] ^= 1;
        assert!(verify_aot(tampered, &m, &sig, &trusted).is_err());
        let unrelated = SigningKey::from_bytes(&[38; 32]).verifying_key();
        assert!(verify_aot(bytes.clone(), &m, &sig, &unrelated).is_err());
        let verified = verify_aot(bytes, &m, &sig, &trusted).unwrap();
        let mut h =
            PooledWasmHost::from_verified_aot(&verified, WasmLimits::default(), -1).unwrap();
        assert_eq!(h.evaluate_i32(32).value, 42);
        assert_eq!(h.telemetry.revision, 2);
    }
}
