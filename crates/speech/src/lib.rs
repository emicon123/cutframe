//! Local speech-to-text for auto captions (ADR-0011, design `captions.md` §5.2): whisper.cpp
//! through `whisper-rs`, CPU only, statically linked. Its own crate so the `app-core` and `engine`
//! test loops never compile whisper.cpp.
//!
//! - [`MODELS`]: the two downloadable ggml models with their pinned URL, size and SHA-256.
//! - [`Transcriber`]: a loaded model (DTW token timestamps on) that turns 16 kHz mono samples into
//!   timed words.
//! - [`group_tokens`]: the pure token-to-word grouping, testable without a model.
//!
//! The build is portable (no `-march=native`): `.cargo/config.toml` sets the `GGML_*` flags to an
//! AVX2 + FMA baseline, and [`cpu_supported`] checks it before any model is loaded.

use std::ffi::{c_int, c_void};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use app_core::Time;
use app_core::captions::TimedWord;
use whisper_rs::{
    DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext,
    WhisperContextParameters,
};

/// The `huggingface.co/ggerganov/whisper.cpp` commit the model URLs are pinned to: its LFS
/// pointers carry exactly the sizes and hashes of [`MODELS`] (checked 2026-11-30).
pub const MODEL_REPO_COMMIT: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

/// Which model to transcribe with (ADR-0011 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelKind {
    /// large-v3-turbo, q5_0: near large-v3 quality on Polish (the default).
    Accurate,
    /// small, q8_0: quicker and half the download.
    Fast,
}

/// A downloadable model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub kind: ModelKind,
    /// File name in the model folder and in the repository.
    pub file: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    /// Lower-case hex.
    pub sha256: &'static str,
}

macro_rules! model_url {
    ($file:literal) => {
        concat!(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/",
            "5359861c739e955e79d9a303bcbc70fb988958b1/",
            $file
        )
    };
}

/// The models, ADR-0011 §3.
pub const MODELS: [ModelFile; 2] = [
    ModelFile {
        kind: ModelKind::Accurate,
        file: "ggml-large-v3-turbo-q5_0.bin",
        url: model_url!("ggml-large-v3-turbo-q5_0.bin"),
        bytes: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    },
    ModelFile {
        kind: ModelKind::Fast,
        file: "ggml-small-q8_0.bin",
        url: model_url!("ggml-small-q8_0.bin"),
        bytes: 264_464_607,
        sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
    },
];

impl ModelKind {
    pub fn file(self) -> &'static ModelFile {
        MODELS
            .iter()
            .find(|m| m.kind == self)
            .expect("every kind has a file")
    }
}

/// Whisper times are in 10 ms units.
const FLICKS_PER_CENTISECOND: i64 = app_core::FLICKS_PER_SECOND / 100;
/// Segments more likely silence than speech are dropped (hallucinations on silence and music).
const NO_SPEECH_THRESHOLD: f32 = 0.6;
/// Most threads whisper uses, so the UI and playback stay smooth.
const MAX_THREADS: usize = 8;

/// Whether this CPU runs the portable build (AVX2 and FMA, ADR-0011 §2).
pub fn cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Whether whisper knows the language code (`"pl"`, `"en"`, ...).
pub fn language_known(code: &str) -> bool {
    // whisper.cpp logs unknown codes; route its logs to `tracing` first.
    whisper_rs::install_logging_hooks();
    !code.is_empty()
        && code.len() <= 8
        && code.bytes().all(|b| b.is_ascii_lowercase())
        && whisper_rs::get_lang_id(code).is_some()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpeechError {
    /// The cancel flag was set.
    #[error("cancelled")]
    Cancelled,
    /// The model file could not be loaded (missing, corrupt, out of memory).
    #[error("cannot load the speech model: {0}")]
    Load(String),
    /// Whisper failed on the audio.
    #[error("transcription failed: {0}")]
    Transcribe(String),
}

/// What whisper heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    /// The language whisper used (a code, e.g. `"pl"`).
    pub language: String,
    /// In time order, timeline times (the samples start at 0).
    pub words: Vec<TimedWord>,
}

/// One whisper token of a segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// The token's bytes: a piece of UTF-8 that may split a character.
    pub bytes: Vec<u8>,
    /// Timestamps, language and control tokens (id >= end of text).
    pub special: bool,
    /// The DTW time of the token (fallback: its `t0`).
    pub start: Time,
}

/// Groups the tokens of one segment into words (ADR-0011 §6): a word starts at a token whose
/// bytes begin with a space (or at the segment's first text token); special tokens are skipped;
/// a word's bytes are joined **before** UTF-8 decoding (BPE tokens can split a Polish letter);
/// start = the first token's time, end = the next word's start or `segment_end`. Times never go
/// backwards; words with blank text are dropped.
pub fn group_tokens(tokens: &[Token], segment_end: Time) -> Vec<TimedWord> {
    let mut words: Vec<(Vec<u8>, Time)> = Vec::new();
    for token in tokens.iter().filter(|t| !t.special && !t.bytes.is_empty()) {
        if token.bytes[0] == b' ' || words.is_empty() {
            let floor = words.last().map_or(Time::ZERO, |w| w.1);
            words.push((token.bytes.clone(), token.start.max(floor)));
        } else if let Some(word) = words.last_mut() {
            word.0.extend_from_slice(&token.bytes);
        }
    }
    let starts: Vec<Time> = words.iter().map(|w| w.1).collect();
    words
        .into_iter()
        .enumerate()
        .filter_map(|(index, (bytes, start))| {
            let text = String::from_utf8_lossy(&bytes).trim().to_owned();
            let end = starts
                .get(index + 1)
                .copied()
                .unwrap_or(segment_end)
                .max(start);
            (!text.is_empty()).then_some(TimedWord { text, start, end })
        })
        .collect()
}

fn centiseconds(t: i64) -> Time {
    Time(t.max(0).saturating_mul(FLICKS_PER_CENTISECOND))
}

/// A loaded model.
pub struct Transcriber {
    context: WhisperContext,
}

impl std::fmt::Debug for Transcriber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transcriber").finish_non_exhaustive()
    }
}

/// The abort callback: whisper polls it between compute steps.
unsafe extern "C" fn abort_requested(user_data: *mut c_void) -> bool {
    // SAFETY: `user_data` is the `&AtomicBool` `transcribe` passed; it outlives `full`.
    let cancel = unsafe { &*user_data.cast::<AtomicBool>() };
    cancel.load(Ordering::Relaxed)
}

/// The progress callback: whisper's percentage, on the thread that runs `full`.
unsafe extern "C" fn report_progress(
    _: *mut whisper_rs::whisper_rs_sys::whisper_context,
    _: *mut whisper_rs::whisper_rs_sys::whisper_state,
    percent: c_int,
    user_data: *mut c_void,
) {
    // SAFETY: `user_data` is the `&mut &mut dyn FnMut(f32)` `transcribe` passed; it outlives
    // `full`, which calls back on the calling thread only.
    let progress = unsafe { &mut *user_data.cast::<&mut dyn FnMut(f32)>() };
    progress(percent as f32 / 100.0);
}

impl Transcriber {
    /// Loads the ggml model at `path` with DTW token timestamps for its preset. Whisper's logs go
    /// to `tracing`.
    pub fn load(path: &Path, kind: ModelKind) -> Result<Self, SpeechError> {
        whisper_rs::install_logging_hooks();
        let preset = match kind {
            ModelKind::Accurate => DtwModelPreset::LargeV3Turbo,
            ModelKind::Fast => DtwModelPreset::Small,
        };
        let mut params = WhisperContextParameters::new();
        params.use_gpu(false);
        params.dtw_parameters(DtwParameters {
            mode: DtwMode::ModelPreset {
                model_preset: preset,
            },
            ..DtwParameters::default()
        });
        let path = path
            .to_str()
            .ok_or_else(|| SpeechError::Load("the model path is not UTF-8".into()))?;
        let context = WhisperContext::new_with_params(path, params)
            .map_err(|err| SpeechError::Load(err.to_string()))?;
        Ok(Self { context })
    }

    /// Transcribes 16 kHz mono `samples` (ADR-0011 §6): greedy decoding, no context between
    /// windows, token timestamps, at most 8 threads. `language` is a whisper code or `None` to
    /// detect it. `initial_prompt` is a text the model takes as said just before, which steers its
    /// spelling. Checks `cancel` through whisper's abort callback; `progress` gets 0..=1.
    pub fn transcribe(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        initial_prompt: Option<&str>,
        cancel: &AtomicBool,
        mut progress: &mut dyn FnMut(f32),
    ) -> Result<Transcript, SpeechError> {
        if samples.is_empty() {
            return Ok(Transcript {
                language: language.unwrap_or("en").to_owned(),
                words: Vec::new(),
            });
        }
        let mut state = self
            .context
            .create_state()
            .map_err(|err| SpeechError::Load(err.to_string()))?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let threads = std::thread::available_parallelism()
            .map_or(4, usize::from)
            .min(MAX_THREADS);
        params.set_n_threads(threads as c_int);
        params.set_language(Some(language.unwrap_or("auto")));
        if let Some(prompt) = initial_prompt {
            params.set_initial_prompt(prompt);
        }
        params.set_translate(false);
        params.set_no_context(true);
        params.set_suppress_blank(true);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_token_timestamps(true);
        let progress_ptr: *mut &mut dyn FnMut(f32) = &mut progress;
        // SAFETY: both callbacks only read the pointers passed with them, which live on this
        // stack frame until `full` returns; whisper calls them only during `full`.
        unsafe {
            params.set_abort_callback(Some(abort_requested));
            params.set_abort_callback_user_data(std::ptr::from_ref(cancel).cast_mut().cast());
            params.set_progress_callback(Some(report_progress));
            params.set_progress_callback_user_data(progress_ptr.cast());
        }
        let result = state.full(params, samples);
        if cancel.load(Ordering::Relaxed) {
            return Err(SpeechError::Cancelled);
        }
        result.map_err(|err| SpeechError::Transcribe(err.to_string()))?;

        let language = whisper_rs::get_lang_str(state.full_lang_id_from_state())
            .unwrap_or(language.unwrap_or("en"))
            .to_owned();
        let eot = self.context.token_eot();
        let mut words = Vec::new();
        for segment in state.as_iter() {
            if segment.no_speech_probability() > NO_SPEECH_THRESHOLD {
                continue;
            }
            let tokens: Vec<Token> = (0..segment.n_tokens())
                .filter_map(|i| segment.get_token(i))
                .map(|token| {
                    let data = token.token_data();
                    let time = if data.t_dtw >= 0 { data.t_dtw } else { data.t0 };
                    Token {
                        bytes: token.to_bytes().map(<[u8]>::to_vec).unwrap_or_default(),
                        special: token.token_id() >= eot,
                        start: centiseconds(time),
                    }
                })
                .collect();
            words.extend(group_tokens(&tokens, centiseconds(segment.end_timestamp())));
        }
        progress(1.0);
        Ok(Transcript { language, words })
    }
}

#[cfg(test)]
mod tests;
