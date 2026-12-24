//! The voices of Windows (`Windows.Media.SpeechSynthesis`): the ones under Settings, Time &
//! language, Speech.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use ::windows::Media::SpeechSynthesis::{SpeechSynthesizer as Synthesizer, VoiceInformation};
use ::windows::Storage::Streams::DataReader;
use ::windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use ::windows::core::{Error, HSTRING};

use super::{SpeechSynthesizer, TtsError};
use crate::ipc::types::VoiceInfo;

/// WinRT on the calling thread until dropped.
#[derive(Debug)]
struct Apartment {
    entered: bool,
}

impl Apartment {
    fn enter() -> Self {
        // SAFETY: balanced by `RoUninitialize` in `drop`, on the same thread: `WindowsVoices` is
        // not `Send`.
        let result = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        // It fails when the thread is in another kind of apartment, which works as well.
        Self {
            entered: result.is_ok(),
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.entered {
            // SAFETY: see `enter`.
            unsafe { RoUninitialize() };
        }
    }
}

#[derive(Debug)]
pub struct WindowsVoices {
    synthesizer: Synthesizer,
    /// Last, so WinRT outlives the synthesizer. The pointer keeps this on its thread.
    _apartment: Apartment,
    _not_send: std::marker::PhantomData<*const ()>,
}

fn failed(err: Error) -> TtsError {
    TtsError::Failed(format!("speech synthesis failed: {err}"))
}

impl WindowsVoices {
    pub fn new() -> Result<Self, TtsError> {
        let apartment = Apartment::enter();
        // Missing on Windows N without the Media Feature Pack.
        let synthesizer = Synthesizer::new()
            .map_err(|err| TtsError::Unavailable(format!("no speech synthesis: {err}")))?;
        Ok(Self {
            synthesizer,
            _apartment: apartment,
            _not_send: std::marker::PhantomData,
        })
    }

    fn voice(&self, id: &str) -> Result<VoiceInformation, TtsError> {
        Synthesizer::AllVoices()
            .map_err(failed)?
            .into_iter()
            .find(|voice| voice.Id().is_ok_and(|own| own == id))
            .ok_or_else(|| TtsError::Unavailable("the voice is not installed".into()))
    }

    /// `text` as the bytes of a WAV file.
    fn wav(&self, text: &str) -> Result<Vec<u8>, Error> {
        // The text call, not the SSML one: `<` and `&` are plain characters.
        let stream = self
            .synthesizer
            .SynthesizeTextToStreamAsync(&HSTRING::from(text))?
            .join()?;
        let size = u32::try_from(stream.Size()?).unwrap_or(u32::MAX);
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        let loaded = reader.LoadAsync(size)?.join()?;
        let mut bytes = vec![0; loaded as usize];
        reader.ReadBytes(&mut bytes)?;
        stream.Close()?;
        Ok(bytes)
    }
}

impl SpeechSynthesizer for WindowsVoices {
    fn voices(&self) -> Result<Vec<VoiceInfo>, TtsError> {
        let info = |voice: VoiceInformation| {
            Ok(VoiceInfo {
                id: voice.Id()?.to_string(),
                name: voice.DisplayName()?.to_string(),
                language: voice.Language()?.to_string(),
            })
        };
        let voices = Synthesizer::AllVoices().map_err(failed)?;
        let voices: Result<_, Error> = voices.into_iter().map(info).collect();
        voices.map_err(failed)
    }

    fn synthesize(
        &mut self,
        text: &str,
        voice: &str,
        rate: f32,
        out: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), TtsError> {
        let voice = self.voice(voice)?;
        self.synthesizer.SetVoice(&voice).map_err(failed)?;
        let options = self.synthesizer.Options().map_err(failed)?;
        options.SetSpeakingRate(f64::from(rate)).map_err(failed)?;
        let bytes = self.wav(text).map_err(failed)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(TtsError::Cancelled);
        }
        std::fs::write(out, bytes)?;
        Ok(())
    }
}
