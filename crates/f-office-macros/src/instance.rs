//! One running copy of the engine: its memory, its calls and its clock.

use std::time::{Duration, Instant};

use wasmi::{
    Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedResumableCall, WasmParams,
    WasmResults,
};

use crate::error::MacroError;
use crate::limits::{CancelToken, Limits};
use crate::{ENGINE_INTERFACE, MAX_INPUT_BYTES};

/// The work between two looks at the clock and the cancel switch, in wasmi's units of fuel. In
/// a release build it takes about 8 ms.
const FUEL_SLICE: u64 = 50_000_000;

/// The answer of the engine to one call.
pub(crate) struct Answer {
    /// The status.
    pub(crate) status: u32,
    /// The bytes of the output.
    pub(crate) out: Vec<u8>,
    /// The engine's lines about it.
    pub(crate) diagnostics: String,
}

/// The place of an input in the memory of the engine.
#[derive(Clone, Copy)]
pub(crate) struct Block {
    /// Its address.
    pub(crate) address: u32,
    /// Its bytes.
    pub(crate) length: u32,
}

/// The time that the engine may still compute.
struct Clock {
    limit: Duration,
    spent: Duration,
    cancel: CancelToken,
}

impl Clock {
    /// Adds the time since `start`.
    fn spend(&mut self, start: Instant) {
        self.spent = self.spent.saturating_add(start.elapsed());
    }

    fn check(&self) -> Result<(), MacroError> {
        if self.cancel.is_cancelled() {
            Err(MacroError::Cancelled)
        } else if self.spent > self.limit {
            Err(MacroError::TimeExceeded)
        } else {
            Ok(())
        }
    }
}

/// One running copy of the engine. After an error of a call its state is unknown: the owner
/// drops it.
pub(crate) struct Instance {
    store: Store<StoreLimits>,
    /// The functions of the engine.
    exports: wasmi::Instance,
    memory: Memory,
    clock: Clock,
    fuel_slice: u64,
}

impl Instance {
    /// Starts the engine of `module` for `input` bytes of input under `limits`.
    pub(crate) fn start(
        module: &Module,
        input: usize,
        limits: &Limits,
        cancel: CancelToken,
    ) -> Result<Self, MacroError> {
        if input > MAX_INPUT_BYTES {
            return Err(MacroError::InputTooLarge { bytes: input });
        }
        let bounds = StoreLimitsBuilder::new()
            .memory_size(limits.memory_for(input))
            .build();
        let mut store = Store::new(module.engine(), bounds);
        store.limiter(|bounds| bounds);
        store.set_fuel(FUEL_SLICE).map_err(unusable)?;
        let exports = Linker::new(module.engine())
            .instantiate_and_start(&mut store, module)
            .map_err(unusable)?;
        let memory = exports
            .get_memory(&store, "memory")
            .ok_or_else(|| MacroError::EngineModule("it has no memory".to_owned()))?;
        let mut this = Self {
            store,
            exports,
            memory,
            clock: Clock {
                limit: limits.engine_time,
                spent: Duration::ZERO,
                cancel,
            },
            fuel_slice: FUEL_SLICE,
        };
        if this.exports.get_func(&this.store, CONSTRUCTORS).is_some() {
            this.run::<(), ()>(CONSTRUCTORS, ())?;
        }
        match this.run("vb_wasm_version", ())? {
            ENGINE_INTERFACE => Ok(this),
            found => Err(MacroError::EngineInterface { found }),
        }
    }

    /// Starts the clock of a new run.
    pub(crate) const fn restart_clock(&mut self) {
        self.clock.spent = Duration::ZERO;
    }

    /// Lets the engine run after a cancel, for as long as its time allows, so that it can end a
    /// run by itself.
    pub(crate) fn finish_after_cancel(&mut self) {
        self.clock.cancel = CancelToken::default();
    }

    /// Makes the engine look at its clock after each `fuel` units.
    #[cfg(test)]
    pub(crate) const fn set_fuel_slice(&mut self, fuel: u64) {
        self.fuel_slice = fuel;
    }

    /// Calls the function `name` with `parameters` and stops it when its time is over or it is
    /// cancelled.
    pub(crate) fn run<P: WasmParams, R: WasmResults>(
        &mut self,
        name: &str,
        parameters: P,
    ) -> Result<R, MacroError> {
        self.clock.check()?;
        let function = self
            .exports
            .get_typed_func::<P, R>(&self.store, name)
            .map_err(|error| MacroError::EngineModule(format!("{name}: {error}")))?;
        self.store.set_fuel(self.fuel_slice).map_err(fault)?;
        let mut start = Instant::now();
        let mut call = function
            .call_resumable(&mut self.store, parameters)
            .map_err(fault)?;
        loop {
            self.clock.spend(start);
            start = Instant::now();
            match call {
                TypedResumableCall::Finished(results) => return Ok(results),
                TypedResumableCall::HostTrap(_) => {
                    return Err(MacroError::EngineFault("it called a host".to_owned()));
                }
                TypedResumableCall::OutOfFuel(paused) => {
                    self.clock.check()?;
                    let fuel = paused.required_fuel().max(self.fuel_slice);
                    self.store.set_fuel(fuel).map_err(fault)?;
                    call = paused.resume(&mut self.store).map_err(fault)?;
                }
            }
        }
    }

    /// Calls the function `name` with `inputs` in the engine's memory, at the places that
    /// `parameters` gets, and takes the answer.
    pub(crate) fn ask<P: WasmParams, const N: usize>(
        &mut self,
        name: &str,
        inputs: [&[u8]; N],
        parameters: impl FnOnce([Block; N]) -> P,
    ) -> Result<Answer, MacroError> {
        let mut blocks = [Block {
            address: 0,
            length: 0,
        }; N];
        for (block, input) in blocks.iter_mut().zip(inputs) {
            *block = self.place(input)?;
        }
        let status = self.run(name, parameters(blocks))?;
        let out = self.output("vb_wasm_out_ptr", "vb_wasm_out_len")?;
        let diagnostics = self.output("vb_wasm_diag_ptr", "vb_wasm_diag_len")?;
        for block in blocks {
            self.run::<_, ()>("vb_free", (block.address, block.length))?;
        }
        Ok(Answer {
            status,
            out,
            diagnostics: String::from_utf8_lossy(&diagnostics).trim_end().to_owned(),
        })
    }

    /// Copies `input` into the memory of the engine.
    fn place(&mut self, input: &[u8]) -> Result<Block, MacroError> {
        let length = u32::try_from(input.len())
            .map_err(|_| MacroError::InputTooLarge { bytes: input.len() })?;
        let address = self.run("vb_alloc", length)?;
        if address == 0 {
            return Err(MacroError::EngineFault("it has no more memory".to_owned()));
        }
        self.memory
            .write(&mut self.store, offset(address)?, input)
            .map_err(|error| MacroError::EngineFault(error.to_string()))?;
        Ok(Block { address, length })
    }

    /// The bytes of the engine's memory at the address and of the length that two functions give.
    fn output(&mut self, address: &str, length: &str) -> Result<Vec<u8>, MacroError> {
        let address = offset(self.run(address, ())?)?;
        let length = offset(self.run(length, ())?)?;
        let end = address.saturating_add(length);
        self.memory
            .data(&self.store)
            .get(address..end)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| MacroError::EngineFault("its answer lies past its memory".to_owned()))
    }
}

/// The function that some builds of the engine need before every other.
const CONSTRUCTORS: &str = "__wasm_call_ctors";

/// An address or a length of the engine's memory.
fn offset(value: u32) -> Result<usize, MacroError> {
    usize::try_from(value).map_err(|error| MacroError::EngineFault(error.to_string()))
}

/// The error of an engine that does not start.
fn unusable(error: impl std::fmt::Display) -> MacroError {
    MacroError::EngineModule(error.to_string())
}

/// The error of an engine that stopped by a fault of its own.
fn fault(error: impl std::fmt::Display) -> MacroError {
    MacroError::EngineFault(error.to_string())
}
