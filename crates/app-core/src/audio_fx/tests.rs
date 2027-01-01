use serde_json::json;

use super::*;

#[test]
fn defaults_are_neutral_and_valid() {
    assert!(AudioFx::default().is_neutral());
    assert_eq!(AudioFx::default().check(), Ok(()));
    assert_eq!(TrackAudio::default().check(), Ok(()));
    let ducked = TrackAudio {
        compressor: Some(Compressor::default()),
        ducking: Ducking::Duck(DuckSettings::default()),
        ..TrackAudio::default()
    };
    assert_eq!(ducked.check(), Ok(()));
}

#[test]
fn presets_are_valid_and_found_by_their_settings() {
    for preset in &EQUALIZER_PRESETS {
        assert_eq!(preset.settings.check(), Ok(()), "{}", preset.id);
        let found = preset_of(&EQUALIZER_PRESETS, &preset.settings);
        assert_eq!(found, Some(preset.id));
    }
    for preset in &COMPRESSOR_PRESETS {
        assert_eq!(preset.settings.check(), Ok(()), "{}", preset.id);
        let found = preset_of(&COMPRESSOR_PRESETS, &preset.settings);
        assert_eq!(found, Some(preset.id));
    }
    assert!(EQUALIZER_PRESETS[0].settings.is_neutral());
    assert_eq!(COMPRESSOR_PRESETS[0].settings, Compressor::default());
    let own = Equalizer {
        mid: 1.0,
        ..Equalizer::default()
    };
    assert_eq!(preset_of(&EQUALIZER_PRESETS, &own), None);
}

#[test]
fn fade_curves_rise_from_silence_to_full_level() {
    for curve in FadeCurve::ALL {
        assert_eq!(curve.gain(0.0), 0.0);
        assert_eq!(curve.gain(1.0), 1.0);
        let mut last = 0.0;
        for i in 1..=1_000 {
            let gain = curve.gain(i as f32 / 1_000.0);
            assert!(gain >= last && gain <= 1.0, "{curve:?} at {i}");
            last = gain;
        }
    }
    let (a, b) = (
        FadeCurve::EqualPower.gain(0.3),
        FadeCurve::EqualPower.gain(0.7),
    );
    assert!((a * a + b * b - 1.0).abs() < 1e-6, "constant power");
    assert!(FadeCurve::Slow.gain(0.5) < 0.5 && FadeCurve::Fast.gain(0.5) > 0.5);
}

#[test]
fn out_of_range_settings_are_named() {
    let with = |edit: fn(&mut AudioFx)| {
        let mut fx = AudioFx::default();
        edit(&mut fx);
        fx.check()
    };
    assert_eq!(with(|f| f.denoise = 1.1), Err("denoise"));
    assert_eq!(with(|f| f.denoise = f32::NAN), Err("denoise"));
    assert_eq!(
        with(|f| f.noise_profile = vec![-60.0; 3]),
        Err("noiseProfile")
    );
    assert_eq!(with(|f| f.pitch = 12.5), Err("pitch"));
    assert_eq!(with(|f| f.enhance = -0.1), Err("enhance"));
    assert_eq!(with(|f| f.equalizer.low = 16.0), Err("equalizer"));
    assert_eq!(with(|f| f.equalizer.low_cut = 10.0), Err("equalizer"));
    assert_eq!(
        with(|f| {
            f.compressor = Some(Compressor {
                ratio: 0.5,
                ..Compressor::default()
            })
        }),
        Err("compressor")
    );
    assert_eq!(
        with(|f| {
            f.voice = Some(VoiceEffect {
                kind: VoiceEffectKind::Echo,
                amount: 2.0,
            })
        }),
        Err("voice")
    );
    let track = TrackAudio {
        ducking: Ducking::Duck(DuckSettings {
            amount: 41.0,
            ..DuckSettings::default()
        }),
        ..TrackAudio::default()
    };
    assert_eq!(track.check(), Err("ducking"));
}

#[test]
fn noise_reduction_needs_a_profile_and_pitch_effects_add_up() {
    let mut fx = AudioFx {
        denoise: 0.5,
        ..AudioFx::default()
    };
    assert!(!fx.denoises() && fx.is_neutral());
    fx.noise_profile = vec![-70.0; NOISE_BANDS];
    assert!(fx.denoises() && !fx.is_neutral());

    let mut fx = AudioFx {
        pitch: 2.0,
        voice: Some(VoiceEffect {
            kind: VoiceEffectKind::Monster,
            amount: 0.5,
        }),
        ..AudioFx::default()
    };
    assert_eq!(fx.pitch_shift(), -4.0);
    fx.voice = Some(VoiceEffect {
        kind: VoiceEffectKind::Chipmunk,
        amount: 1.0,
    });
    assert_eq!(fx.pitch_shift(), 12.0, "at most an octave");
}

#[test]
fn missing_fields_load_as_defaults() {
    let fx: AudioFx = serde_json::from_value(json!({ "equalizer": { "high": 3.0 } })).unwrap();
    assert_eq!(fx.equalizer.high, 3.0);
    assert_eq!(fx.denoise, 0.0);
    let track: TrackAudio =
        serde_json::from_value(json!({ "ducking": { "duck": { "amount": 9.0 } } })).unwrap();
    assert_eq!(track.duck().unwrap().amount, 9.0);
    assert_eq!(track.duck().unwrap().release, 700.0);
    assert_eq!(
        serde_json::to_value(Ducking::Trigger).unwrap(),
        json!("trigger")
    );
}
