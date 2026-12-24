use std::collections::HashMap;

use super::*;
use crate::Keyframe;
use crate::audio_fx::{Compressor, DuckSettings, Ducking, Equalizer, VoiceEffect, VoiceEffectKind};
use crate::command::test_support::*;
use crate::command::{
    PropertyKey, PropertyValue, ResetClipProperties, SetClipProperty, SplitClips,
};
use crate::props::{Animated, Easing};

fn profile(level: f32) -> Vec<f32> {
    vec![level; NOISE_BANDS]
}

fn audio(project: &Project, clip: ClipId) -> &AudioProps {
    project.clip(clip).unwrap().1.audio.as_ref().unwrap()
}

#[test]
fn track_audio_is_reversible_and_works_on_locked_tracks() {
    let mut p = empty();
    let id = p.tracks[AUDIO].id;
    p.tracks[AUDIO].locked = true;
    let strip = TrackAudio {
        pan: -0.5,
        compressor: Some(Compressor::default()),
        ducking: Ducking::Duck(DuckSettings::default()),
        ..TrackAudio::default()
    };
    let mut command = SetTrackAudio::new(id, strip);
    assert_eq!(command.changes(&p), Ok(true));
    let after = assert_reversible(&mut command, &p);
    assert_eq!(after.track(id).unwrap().audio, strip);
    assert_eq!(SetTrackAudio::new(id, strip).changes(&after), Ok(false));

    let wrong = TrackAudio { pan: 2.0, ..strip };
    assert_eq!(
        try_apply(&p, SetTrackAudio::new(id, wrong)),
        Err(CommandError::InvalidValue)
    );
    let missing = TrackId::new();
    assert_eq!(
        try_apply(&p, SetTrackAudio::new(missing, strip)),
        Err(CommandError::TrackNotFound(missing))
    );
}

#[test]
fn effect_properties_change_only_their_setting() {
    let mut p = empty();
    let clip = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    let effect = VoiceEffect {
        kind: VoiceEffectKind::Robot,
        amount: 0.7,
    };
    let values = [
        PropertyValue::Pitch(3.0),
        PropertyValue::Enhance(0.4),
        PropertyValue::Denoise(0.2),
        PropertyValue::Equalizer(Equalizer {
            high: 2.0,
            ..Equalizer::default()
        }),
        PropertyValue::Compressor(Some(Compressor::default())),
        PropertyValue::VoiceEffect(Some(effect)),
    ];
    for value in values {
        p = assert_reversible(&mut SetClipProperty::new(vec![clip], value), &p);
    }
    let fx = &audio(&p, clip).fx;
    assert_eq!((fx.pitch, fx.enhance, fx.denoise), (3.0, 0.4, 0.2));
    assert_eq!(fx.equalizer.high, 2.0);
    assert_eq!(fx.voice, Some(effect));
    assert_eq!(
        try_apply(
            &p,
            SetClipProperty::new(vec![clip], PropertyValue::Pitch(13.0))
        ),
        Err(CommandError::InvalidValue)
    );
    let keys = vec![PropertyKey::Compressor, PropertyKey::VoiceEffect];
    let after = assert_reversible(&mut ResetClipProperties::new(vec![clip], Some(keys)), &p);
    assert_eq!(audio(&after, clip).fx.compressor, None);
    assert_eq!(audio(&after, clip).fx.pitch, 3.0);
    let after = assert_reversible(&mut ResetClipProperties::new(vec![clip], None), &p);
    assert_eq!(audio(&after, clip).fx, crate::AudioFx::default());
}

#[test]
fn a_noise_profile_turns_noise_reduction_on_and_survives_a_split() {
    let mut p = empty();
    let a = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    let b = p.push_clip(AUDIO, sound(&p, 2.0, 2.0, 2.0));
    p.tracks[AUDIO].clips[1].audio.as_mut().unwrap().fx.denoise = 0.9;
    let profiles = HashMap::from([(a, profile(-60.0)), (b, profile(-50.0))]);
    let after = assert_reversible(&mut ReduceNoise::new(profiles, 0.5), &p);
    assert_eq!(audio(&after, a).fx.denoise, 0.5);
    assert_eq!(
        audio(&after, b).fx.denoise,
        0.9,
        "an amount set before stays"
    );
    assert_eq!(audio(&after, b).fx.noise_profile, profile(-50.0));

    let split = try_apply(&after, SplitClips::new(vec![a], t(1.0))).unwrap();
    assert_eq!(split.tracks[AUDIO].clips.len(), 3);
    for half in &split.tracks[AUDIO].clips[..2] {
        assert_eq!(half.audio.as_ref().unwrap().fx, audio(&after, a).fx);
    }

    let short = HashMap::from([(a, vec![-60.0; 3])]);
    assert_eq!(
        try_apply(&p, ReduceNoise::new(short, 0.5)),
        Err(CommandError::InvalidValue)
    );
}

#[test]
fn scaling_volumes_scales_keyframes_and_stops_at_the_top() {
    let mut p = empty();
    let a = p.push_clip(AUDIO, sound(&p, 0.0, 2.0, 0.0));
    let key = |time, value| Keyframe {
        time: t(time),
        value,
        easing: Easing::Linear,
    };
    p.tracks[AUDIO].clips[0].audio.as_mut().unwrap().volume = Animated {
        value: 0.5,
        keyframes: vec![key(0.0, 0.25), key(1.0, 3.0)],
    };
    let mut command = ScaleClipVolumes::new(HashMap::from([(a, 2.0)]));
    assert_eq!(command.label(), HistoryLabel::NormalizeLoudness);
    let after = assert_reversible(&mut command, &p);
    let volume = &audio(&after, a).volume;
    assert_eq!(volume.value, 1.0);
    assert_eq!(volume.keyframes[0].value, 0.5);
    assert_eq!(volume.keyframes[1].value, MAX_VOLUME);
    assert_eq!(
        try_apply(&p, ScaleClipVolumes::new(HashMap::from([(a, f32::NAN)]))),
        Err(CommandError::InvalidValue)
    );
    p.tracks[AUDIO].locked = true;
    assert_eq!(
        try_apply(&p, ScaleClipVolumes::new(HashMap::from([(a, 2.0)]))),
        Err(CommandError::TrackLocked(p.tracks[AUDIO].id))
    );
}
