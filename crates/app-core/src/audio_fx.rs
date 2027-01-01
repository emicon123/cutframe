//! Audio effects as data (design `pro-audio.md` §3, task 0730): the settings of a clip's effect
//! chain ([`AudioFx`]), of a track's mixer strip ([`TrackAudio`]) and the fade shapes
//! ([`FadeCurve`]). The signal processing lives in `engine::audio::fx`; the defaults here are
//! neutral, so a project without effects mixes exactly as before they existed.

use serde::{Deserialize, Serialize};

use crate::props::PropertyName;

/// Bands of a noise profile ([`AudioFx::noise_profile`]), spaced evenly in pitch from
/// [`NOISE_LOW_HZ`] to [`NOISE_HIGH_HZ`].
pub const NOISE_BANDS: usize = 32;
pub const NOISE_LOW_HZ: f32 = 50.0;
pub const NOISE_HIGH_HZ: f32 = 16_000.0;
/// Quietest and loudest level of a noise profile band, dBFS per hertz.
pub const NOISE_LEVEL_RANGE: (f32, f32) = (-200.0, 0.0);
/// Largest boost or cut of an equaliser band, dB.
pub const MAX_EQ_GAIN: f32 = 15.0;
/// Largest pitch change either way, semitones.
pub const MAX_PITCH: f32 = 12.0;

/// The shape of a fade between silence and full level (F3.22). A fade-out is the mirror image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum FadeCurve {
    /// Even steps of gain.
    #[default]
    Linear,
    /// A quarter sine: two crossing fades keep a constant power.
    EqualPower,
    /// Slow at both ends.
    Smooth,
    /// Most of the change close to silence: comes in late, leaves early.
    Slow,
    /// Most of the change close to full level: comes in early, leaves late.
    Fast,
}

impl FadeCurve {
    pub const ALL: [FadeCurve; 5] = [
        FadeCurve::Linear,
        FadeCurve::EqualPower,
        FadeCurve::Smooth,
        FadeCurve::Slow,
        FadeCurve::Fast,
    ];

    /// The gain at `x`, the part of the fade done (0 silent, 1 full level). Monotonic, exactly 0
    /// and 1 at the ends.
    pub fn gain(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if x == 0.0 || x == 1.0 {
            return x;
        }
        match self {
            FadeCurve::Linear => x,
            FadeCurve::EqualPower => (x * std::f32::consts::FRAC_PI_2).sin(),
            FadeCurve::Smooth => x * x * (3.0 - 2.0 * x),
            FadeCurve::Slow => x * x * x,
            FadeCurve::Fast => 1.0 - (1.0 - x) * (1.0 - x) * (1.0 - x),
        }
    }

    pub fn is_linear(&self) -> bool {
        *self == FadeCurve::Linear
    }
}

/// A five-band equaliser with a low cut (F3.18). Gains in dB, `-15..=15`; all 0 = off.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct Equalizer {
    /// Removes everything below this frequency, Hz (`20..=400`); 0 = off.
    pub low_cut: f32,
    /// Shelf below 100 Hz.
    pub low: f32,
    /// Bell at 300 Hz.
    pub low_mid: f32,
    /// Bell at 1 kHz.
    pub mid: f32,
    /// Bell at 3.5 kHz.
    pub high_mid: f32,
    /// Shelf above 10 kHz.
    pub high: f32,
}

impl Equalizer {
    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }

    fn check(&self) -> Result<(), PropertyName> {
        let gains = [self.low, self.low_mid, self.mid, self.high_mid, self.high];
        let gains_ok = gains
            .iter()
            .all(|g| (-MAX_EQ_GAIN..=MAX_EQ_GAIN).contains(g));
        if gains_ok && (self.low_cut == 0.0 || (20.0..=400.0).contains(&self.low_cut)) {
            Ok(())
        } else {
            Err("equalizer")
        }
    }
}

/// A compressor with linked channels and a soft knee (F3.19).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct Compressor {
    /// Level above which the gain is reduced, dBFS, `-60..=0`.
    pub threshold: f32,
    /// Input dB per output dB above the threshold, `1..=20`; 20 works as a limiter.
    pub ratio: f32,
    /// Milliseconds, `0.1..=200`.
    pub attack: f32,
    /// Milliseconds, `10..=2000`.
    pub release: f32,
    /// Gain after the reduction, dB, `0..=24`.
    pub makeup: f32,
}

impl Default for Compressor {
    /// Gentle levelling for speech.
    fn default() -> Self {
        Self {
            threshold: -20.0,
            ratio: 3.0,
            attack: 10.0,
            release: 150.0,
            makeup: 4.0,
        }
    }
}

impl Compressor {
    fn check(&self) -> Result<(), PropertyName> {
        let ok = (-60.0..=0.0).contains(&self.threshold)
            && (1.0..=20.0).contains(&self.ratio)
            && (0.1..=200.0).contains(&self.attack)
            && (10.0..=2_000.0).contains(&self.release)
            && (0.0..=24.0).contains(&self.makeup);
        if ok { Ok(()) } else { Err("compressor") }
    }
}

/// A named setting of the equaliser or the compressor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Preset<T> {
    pub id: &'static str,
    pub settings: T,
}

/// The entry of `presets` with exactly these settings.
pub fn preset_of<T: PartialEq>(presets: &[Preset<T>], settings: &T) -> Option<&'static str> {
    presets
        .iter()
        .find(|preset| preset.settings == *settings)
        .map(|preset| preset.id)
}

/// The equaliser presets in display order; the first one is off. The UI gets them as the constant
/// `EQUALIZER_PRESETS`.
pub const EQUALIZER_PRESETS: [Preset<Equalizer>; 6] = {
    const fn eq(
        id: &'static str,
        low_cut: f32,
        [low, low_mid, mid, high_mid, high]: [f32; 5],
    ) -> Preset<Equalizer> {
        Preset {
            id,
            settings: Equalizer {
                low_cut,
                low,
                low_mid,
                mid,
                high_mid,
                high,
            },
        }
    }
    [
        eq("flat", 0.0, [0.0; 5]),
        eq("voice", 80.0, [0.0, -3.0, 0.0, 3.0, 2.0]),
        eq("warm", 0.0, [3.0, 2.0, 0.0, 0.0, -2.0]),
        eq("bright", 0.0, [0.0, 0.0, 0.0, 2.0, 5.0]),
        eq("bass", 0.0, [7.0, 2.0, 0.0, 0.0, 0.0]),
        // Makes room for a voice over music.
        eq("underVoice", 0.0, [0.0, 0.0, -4.0, -5.0, 0.0]),
    ]
};

/// The compressor presets in display order; `voice` is the default. The UI gets them as the constant
/// `COMPRESSOR_PRESETS`.
pub const COMPRESSOR_PRESETS: [Preset<Compressor>; 4] = {
    const fn compressor(
        id: &'static str,
        [threshold, ratio, attack, release, makeup]: [f32; 5],
    ) -> Preset<Compressor> {
        Preset {
            id,
            settings: Compressor {
                threshold,
                ratio,
                attack,
                release,
                makeup,
            },
        }
    }
    [
        compressor("voice", [-20.0, 3.0, 10.0, 150.0, 4.0]),
        compressor("strong", [-28.0, 6.0, 5.0, 120.0, 9.0]),
        compressor("music", [-16.0, 2.0, 30.0, 300.0, 2.0]),
        compressor("limiter", [-6.0, 20.0, 0.5, 80.0, 0.0]),
    ]
};

/// What a voice effect turns the sound into (F3.17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum VoiceEffectKind {
    /// Higher, up to an octave.
    Chipmunk,
    /// Lower, up to an octave.
    Monster,
    /// Metallic and monotone.
    Robot,
    /// The narrow band of a phone line.
    Telephone,
    /// Repeats that die away.
    Echo,
    /// A room around the voice.
    Reverb,
}

/// A voice effect and its strength, `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct VoiceEffect {
    pub kind: VoiceEffectKind,
    pub amount: f32,
}

/// The effect chain of one clip, in processing order. It runs on the clip's sound after its speed
/// and channel mode, before volume, fades and pan. Neutral by default.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct AudioFx {
    /// Noise reduction (F3.14), `0..=1`; 0 = off. Needs [`Self::noise_profile`].
    pub denoise: f32,
    /// The measured level of the background noise in [`NOISE_BANDS`] bands, dBFS per hertz, or empty (not
    /// measured: noise reduction does nothing). Splits and copies keep it, so the noise reduction
    /// does not change at a cut.
    pub noise_profile: Vec<f32>,
    /// Pitch change, semitones, `-12..=12`, without a change of speed (F3.17).
    pub pitch: f32,
    /// Voice enhancement (F3.15), `0..=1`; 0 = off: less rumble and mud, more presence, an evener
    /// level.
    pub enhance: f32,
    pub equalizer: Equalizer,
    pub compressor: Option<Compressor>,
    pub voice: Option<VoiceEffect>,
}

impl AudioFx {
    pub fn is_neutral(&self) -> bool {
        self.pitch_shift() == 0.0
            && !self.denoises()
            && self.enhance == 0.0
            && self.equalizer.is_neutral()
            && self.compressor.is_none()
            && self.voice.is_none()
    }

    /// Whether nothing is set at all (then the field is left out of project files).
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether noise reduction does anything.
    pub fn denoises(&self) -> bool {
        self.denoise > 0.0 && self.noise_profile.len() == NOISE_BANDS
    }

    /// The whole pitch change, semitones: the pitch and what the voice effect adds, at most an
    /// octave either way.
    pub fn pitch_shift(&self) -> f32 {
        let added = match self.voice {
            Some(VoiceEffect {
                kind: VoiceEffectKind::Chipmunk,
                amount,
            }) => MAX_PITCH * amount,
            Some(VoiceEffect {
                kind: VoiceEffectKind::Monster,
                amount,
            }) => -MAX_PITCH * amount,
            _ => 0.0,
        };
        (self.pitch + added).clamp(-MAX_PITCH, MAX_PITCH)
    }

    /// Returns the name of the first setting out of range.
    pub fn check(&self) -> Result<(), PropertyName> {
        let unit = |v: f32| (0.0..=1.0).contains(&v);
        let (low, high) = NOISE_LEVEL_RANGE;
        let profile_ok = (self.noise_profile.is_empty() || self.noise_profile.len() == NOISE_BANDS)
            && self.noise_profile.iter().all(|l| (low..=high).contains(l));
        if !unit(self.denoise) {
            return Err("denoise");
        }
        if !profile_ok {
            return Err("noiseProfile");
        }
        if !(-MAX_PITCH..=MAX_PITCH).contains(&self.pitch) {
            return Err("pitch");
        }
        if !unit(self.enhance) {
            return Err("enhance");
        }
        if self.voice.is_some_and(|v| !unit(v.amount)) {
            return Err("voice");
        }
        self.equalizer.check()?;
        self.compressor.map_or(Ok(()), |c| c.check())
    }
}

/// How far and how fast a track is turned down while others speak (F3.16).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct DuckSettings {
    /// How much quieter the track gets, dB, `0..=40`.
    pub amount: f32,
    /// Level of the other tracks in the speech band that counts as speech, dBFS, `-60..=0`.
    pub threshold: f32,
    /// Milliseconds to turn down, `5..=2000`.
    pub attack: f32,
    /// Milliseconds to come back after the speech ended, `50..=5000`.
    pub release: f32,
}

impl Default for DuckSettings {
    fn default() -> Self {
        Self {
            amount: 14.0,
            threshold: -40.0,
            attack: 120.0,
            release: 700.0,
        }
    }
}

/// A track's part in automatic ducking.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Ducking {
    /// Speech on this track turns ducked tracks down. Changes nothing while no track is ducked.
    #[default]
    Trigger,
    /// Neither turns others down nor is turned down (sound effects, room noise).
    Ignore,
    /// Turned down while a `Trigger` track speaks (music).
    Duck(DuckSettings),
}

/// A track's mixer strip besides its volume and mute (F3.24). Runs on the sum of the track's
/// clips: equaliser, compressor, ducking, then volume and pan. Neutral by default.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase", default)]
pub struct TrackAudio {
    /// Balance, as [`crate::AudioProps::pan`].
    pub pan: f32,
    pub equalizer: Equalizer,
    pub compressor: Option<Compressor>,
    pub ducking: Ducking,
}

impl TrackAudio {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The settings when the track is ducked.
    pub fn duck(&self) -> Option<DuckSettings> {
        match self.ducking {
            Ducking::Duck(settings) => Some(settings),
            Ducking::Trigger | Ducking::Ignore => None,
        }
    }

    /// Returns the name of the first setting out of range.
    pub fn check(&self) -> Result<(), PropertyName> {
        if !(-1.0..=1.0).contains(&self.pan) {
            return Err("pan");
        }
        self.equalizer.check()?;
        self.compressor.map_or(Ok(()), |c| c.check())?;
        let duck_ok = self.duck().is_none_or(|d| {
            (0.0..=40.0).contains(&d.amount)
                && (-60.0..=0.0).contains(&d.threshold)
                && (5.0..=2_000.0).contains(&d.attack)
                && (50.0..=5_000.0).contains(&d.release)
        });
        if duck_ok { Ok(()) } else { Err("ducking") }
    }
}

#[cfg(test)]
mod tests;
