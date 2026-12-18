//! One ONNX Runtime environment per process and the session options the Python set:
//! CPU only, sequential execution, every graph optimization, and the thread counts each
//! wrapper chose (`intra_op_num_threads`, `inter_op_num_threads = 1`). The environment
//! loads the runtime's library from where `runtime` resolves it (1.24.4, the oracle's).

use std::{
    path::Path,
    sync::{Mutex, OnceLock},
};

use ort::{
    environment::Environment,
    ep::{CPU, ExecutionProvider as _},
    session::{Session, SessionOutputs, builder::GraphOptimizationLevel},
};

use crate::{InferError, Result, runtime};

/// The process's ONNX Runtime environment, created on first success. `ort` allows one per
/// process, so every model shares it. The library is resolved on every try until one loads
/// (`runtime::resolve_for_process`), and its path logged: a daemon that started before
/// `scripts/onnxruntime.sh` fetched the library picks it up on its next try instead of
/// failing until restarted (#194). A failed try leaves `ort` free to load later: its library
/// and environment are only kept once they succeed.
pub fn environment() -> Result<&'static Environment> {
    static ENV: UntilOk<Environment> = UntilOk::new();
    ENV.get_or_try_init(|| {
        let library = runtime::resolve_for_process().map_err(|e| e.to_string())?;
        tracing::info!("onnxruntime: {}", library.display());
        ort::init_from(&library)
            .map_err(|e| e.to_string())?
            .with_name("ghost")
            .build()
            .map_err(|e| e.to_string())
    })
    // The runtime's own failure (its library missing or refused), whichever model asked: a
    // report names it as ONNX Runtime's (#168), not the model's.
    .map_err(|e| InferError::Runtime(format!("onnxruntime environment: {e}")))
}

/// A value kept once its init succeeds. A failed init is not kept, so the next call runs
/// it again; one init runs at a time.
pub(crate) struct UntilOk<T> {
    value: OnceLock<T>,
    init: Mutex<()>,
}

impl<T> UntilOk<T> {
    pub(crate) const fn new() -> Self {
        Self {
            value: OnceLock::new(),
            init: Mutex::new(()),
        }
    }

    /// The kept value, or `init`'s: kept when it is `Ok`, returned as is when it is not.
    pub(crate) fn get_or_try_init<E>(
        &self,
        init: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<&T, E> {
        if let Some(value) = self.value.get() {
            return Ok(value);
        }
        let _one_at_a_time = self.init.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(value) = self.value.get() {
            return Ok(value);
        }
        let value = init()?;
        Ok(self.value.get_or_init(|| value))
    }
}

/// `onnxruntime.SessionOptions` as the Python wrappers set them.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// `intra_op_num_threads`; 0 leaves ONNX Runtime's default (the physical cores), which
    /// is what `kokoro-onnx` runs with.
    pub intra_threads: usize,
    /// `inter_op_num_threads`; every wrapper sets 1.
    pub inter_threads: usize,
    /// `add_session_config_entry` pairs (livekit-wakeword's `mlas.disable_kleidiai`).
    pub entries: Vec<(&'static str, &'static str)>,
    /// What the session does with the memory a run used.
    pub memory: Memory,
}

/// What a session does with the memory a run used (#195). ONNX Runtime's CPU arena keeps
/// the most any run has needed for the life of the session: one 120 s read kept 750 MB in
/// Parakeet's encoder, one 12-sentence render 880 MB in Kokoro, and neither came back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Memory {
    /// ONNX Runtime's defaults, the arena and memory patterns. For a model whose input
    /// always has the same shape (Silero, Smart Turn, the wake models, Parakeet's decoder):
    /// its first run is its largest, so there is nothing to grow.
    #[default]
    Arena,
    /// No arena and no memory patterns: a run allocates what it needs and frees it.
    /// Parakeet's encoder, whose input is as long as what was said; measured no slower for
    /// 1 to 30 s of audio, and flat in memory after a 120 s read.
    PerRun,
    /// The arena, shrunk back after every run (`memory.enable_memory_arena_shrinkage`).
    /// Kokoro, whose input is as long as what is said; measured no slower, back to its
    /// loaded size after each render. (Shrinking Parakeet's encoder cost ~0.9 s on the next
    /// read: the arena grows again from nothing.)
    ShrinkAfterRun,
}

impl SessionConfig {
    /// `intra_op_num_threads = threads`, `inter_op_num_threads = 1`.
    pub fn threads(threads: usize) -> Self {
        Self {
            intra_threads: threads,
            inter_threads: 1,
            entries: Vec::new(),
            memory: Memory::Arena,
        }
    }

    /// The same with `memory`.
    pub fn with_memory(self, memory: Memory) -> Self {
        Self { memory, ..self }
    }
}

/// Open a model file on the CPU with `config`.
pub fn open(path: &Path, config: &SessionConfig) -> Result<Session> {
    let mut builder = Session::builder(environment()?)?
        .with_inter_threads(config.inter_threads)
        .map_err(ort::Error::from)?
        .with_parallel_execution(false)
        .map_err(ort::Error::from)?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(ort::Error::from)?;
    if config.intra_threads > 0 {
        builder = builder
            .with_intra_threads(config.intra_threads)
            .map_err(ort::Error::from)?;
    }
    if config.memory == Memory::PerRun {
        CPU::default()
            .with_arena_allocator(false)
            .register(&mut builder)?;
        builder = builder
            .with_memory_pattern(false)
            .map_err(ort::Error::from)?;
    }
    for (key, value) in &config.entries {
        builder = builder
            .with_config_entry(key, value)
            .map_err(ort::Error::from)?;
    }
    Ok(builder.commit_from_file(path)?)
}

/// A named `float32` output, copied out with its shape.
pub(crate) fn output_f32(outputs: &SessionOutputs<'_>, name: &str) -> Result<(Vec<i64>, Vec<f32>)> {
    let value = outputs
        .get(name)
        .ok_or_else(|| InferError::Model(format!("the model has no output {name:?}")))?;
    let (shape, data) = value.try_extract_tensor::<f32>()?;
    Ok((shape.to_vec(), data.to_vec()))
}

/// A named `int64` output, copied out.
pub(crate) fn output_i64(outputs: &SessionOutputs<'_>, name: &str) -> Result<Vec<i64>> {
    let value = outputs
        .get(name)
        .ok_or_else(|| InferError::Model(format!("the model has no output {name:?}")))?;
    let (_, data) = value.try_extract_tensor::<i64>()?;
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::runtime::tests::{env, layout, put};

    #[test]
    fn a_library_fetched_after_a_failed_try_loads_on_the_next_try() {
        // #194: the daemon starts before `scripts/onnxruntime.sh` has fetched the library.
        let l = layout();
        let tries = Cell::new(0);
        let cell = UntilOk::new();
        let probe = || {
            tries.set(tries.get() + 1);
            runtime::resolve(env(&[]), Some(&l.exe), Some(&l.home))
        };

        let err = cell.get_or_try_init(probe).unwrap_err();
        assert!(err.to_string().contains("scripts/onnxruntime.sh"), "{err}");
        assert!(cell.get_or_try_init(probe).is_err(), "still missing");

        let fetched = put(
            &l.home_cache
                .join("onnxruntime")
                .join(runtime::VERSION)
                .join("lib"),
            runtime::LIBRARY,
        );
        assert_eq!(cell.get_or_try_init(probe).unwrap(), &fetched);
        assert_eq!(tries.get(), 3);

        // Kept once loaded: no further probe, even if the file goes away.
        std::fs::remove_file(&fetched).unwrap();
        assert_eq!(cell.get_or_try_init(probe).unwrap(), &fetched);
        assert_eq!(tries.get(), 3);
    }
}
