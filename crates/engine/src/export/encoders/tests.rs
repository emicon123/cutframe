use super::*;

use EncoderKind::*;
use VideoCodec::{H264, Hevc};

#[test]
fn candidate_order_per_codec() {
    #[cfg(not(target_os = "macos"))]
    {
        assert_eq!(
            candidates(H264),
            [Nvenc, Qsv, Amf, MfHardware, MfSoftware, OpenH264]
        );
        assert_eq!(candidates(Hevc), [Nvenc, Qsv, Amf, MfHardware]);
    }
    #[cfg(target_os = "macos")]
    {
        assert_eq!(
            candidates(H264),
            [VideoToolbox, VideoToolboxSoftware, OpenH264]
        );
        assert_eq!(candidates(Hevc), [VideoToolbox]);
    }
    for codec in VideoCodec::ALL {
        for &kind in candidates(codec) {
            assert!(kind.encoder_name(codec).is_some(), "{kind:?} {codec:?}");
        }
    }
    assert_eq!(MfSoftware.encoder_name(Hevc), None);
    assert_eq!(OpenH264.encoder_name(Hevc), None);
    assert_eq!(VideoToolboxSoftware.encoder_name(Hevc), None);
    assert_eq!(
        VideoToolbox.encoder_name(H264),
        VideoToolboxSoftware.encoder_name(H264)
    );
    let hardware: Vec<_> = EncoderKind::ALL
        .into_iter()
        .filter(|k| k.is_hardware())
        .collect();
    assert_eq!(hardware, [Nvenc, Qsv, Amf, MfHardware, VideoToolbox]);
}

/// The hardware kind keeps VideoToolbox on the media engine; the software kind forces Apple's
/// software encoder (ADR-0010 decision 6), so a failed hardware attempt is never retried as is.
#[test]
fn videotoolbox_options_select_hardware_or_software() {
    let options = |kind, codec| {
        private_options(EncoderCandidate {
            kind,
            codec,
            options: OptionSet::Full,
        })
    };
    assert_eq!(
        options(VideoToolbox, H264),
        [
            (c"profile", c"high"),
            (c"allow_sw", c"0"),
            (c"require_sw", c"0"),
            (c"coder", c"cabac"),
        ]
    );
    assert_eq!(
        options(VideoToolboxSoftware, H264),
        [
            (c"profile", c"high"),
            (c"allow_sw", c"1"),
            (c"require_sw", c"1"),
            (c"coder", c"cabac"),
        ]
    );
    assert_eq!(
        options(VideoToolbox, Hevc),
        [
            (c"profile", c"main"),
            (c"allow_sw", c"0"),
            (c"require_sw", c"0"),
        ]
    );
    assert_eq!(VideoToolbox.pixel_format(), ffi::AV_PIX_FMT_NV12);
    assert!(!VideoToolboxSoftware.is_hardware() && !VideoToolboxSoftware.is_opt_in());
}

#[test]
fn the_app_default_leaves_out_only_openh264() {
    let filter = EncoderFilter::app_default();
    assert!(!filter.allows(OpenH264));
    assert!(
        EncoderKind::ALL
            .into_iter()
            .filter(|&k| k != OpenH264)
            .all(|k| filter.allows(k))
    );
    assert!(EncoderFilter::only(&[OpenH264]).allows(OpenH264));
}

#[test]
fn encoders_env_parsing() {
    assert_eq!(EncoderFilter::parse(""), (EncoderFilter::default(), vec![]));
    assert_eq!(
        EncoderFilter::parse("openH264"),
        (EncoderFilter::only(&[OpenH264]), vec![])
    );
    assert_eq!(
        EncoderFilter::parse(" mfsoftware , OPENH264,openH264 "),
        (EncoderFilter::only(&[MfSoftware, OpenH264]), vec![])
    );
    assert_eq!(
        EncoderFilter::parse("nvenc,x264"),
        (EncoderFilter::only(&[Nvenc]), vec!["x264".to_owned()])
    );
    // nothing known: no limit
    assert_eq!(
        EncoderFilter::parse("x264, ,"),
        (EncoderFilter::default(), vec!["x264".to_owned()])
    );
    let filter = EncoderFilter::only(&[OpenH264, Qsv]);
    assert!(filter.allows(Qsv) && filter.allows(OpenH264) && !filter.allows(Nvenc));
    assert!(EncoderFilter::default().allows(Amf));
    for kind in EncoderKind::ALL {
        assert_eq!(
            EncoderFilter::parse(kind.key()).0,
            EncoderFilter::only(&[kind])
        );
    }
}

fn failed() -> EncoderError {
    EncoderError::Failed {
        encoder: "fake",
        stage: "open",
        detail: "no device".into(),
    }
}

/// A probe where NVENC fails, QSV needs `Safe` and everything else works.
#[cfg(not(target_os = "macos"))]
fn fake_probe(kind: EncoderKind, _codec: VideoCodec) -> Result<OptionSet, EncoderError> {
    match kind {
        Nvenc => Err(failed()),
        Qsv => Ok(OptionSet::Safe),
        _ => Ok(OptionSet::Full),
    }
}

#[test]
#[cfg(not(target_os = "macos"))]
fn selection_follows_the_table_with_a_fake_probe() {
    let report = ProbeReport::run_with(&EncoderFilter::default(), fake_probe);
    assert_eq!(report.entries.len(), 10);
    assert_eq!(report.entries[0].codec, H264);
    assert_eq!(report.entries[6].codec, Hevc);
    let kinds = |c: &[EncoderCandidate]| c.iter().map(|c| c.kind).collect::<Vec<_>>();
    assert_eq!(
        kinds(&report.candidates(H264, None)),
        [Qsv, Amf, MfHardware, MfSoftware, OpenH264]
    );
    assert_eq!(
        report.candidates(H264, None)[0],
        EncoderCandidate {
            kind: Qsv,
            codec: H264,
            options: OptionSet::Safe
        }
    );
    assert_eq!(
        kinds(&report.candidates(Hevc, None)),
        [Qsv, Amf, MfHardware]
    );
    // explicit: only that kind, nothing if unavailable
    assert_eq!(kinds(&report.candidates(H264, Some(OpenH264))), [OpenH264]);
    assert_eq!(report.candidates(H264, Some(Nvenc)), []);
    assert_eq!(report.candidates(Hevc, Some(OpenH264)), []);
    assert!(!report.is_available(Nvenc, H264));
    assert!(report.is_available(MfHardware, Hevc));
}

/// macOS: the hardware VideoToolbox fails (a VM without the media engine), so H.264 falls back
/// to Apple's software encoder and HEVC has no encoder; OpenH264 only when opted in.
#[test]
#[cfg(target_os = "macos")]
fn selection_follows_the_macos_table_with_a_fake_probe() {
    let probe = |kind: EncoderKind, _: VideoCodec| match kind {
        VideoToolbox => Err(failed()),
        _ => Ok(OptionSet::Full),
    };
    let report = ProbeReport::run_with(&EncoderFilter::app_default(), probe);
    assert_eq!(report.entries.len(), 4);
    assert_eq!(report.entries[3].codec, Hevc);
    let kinds = |c: &[EncoderCandidate]| c.iter().map(|c| c.kind).collect::<Vec<_>>();
    assert_eq!(
        kinds(&report.candidates(H264, None)),
        [VideoToolboxSoftware]
    );
    assert_eq!(report.candidates(Hevc, None), []);
    assert_eq!(report.entries[2].outcome, ProbeOutcome::Excluded);
    assert!(!report.is_available(VideoToolbox, H264));

    let opted_in = ProbeReport::run_with(&EncoderFilter::default(), probe);
    assert_eq!(
        kinds(&opted_in.candidates(H264, None)),
        [VideoToolboxSoftware, OpenH264]
    );
    // With the media engine: hardware first, for both codecs.
    let all = ProbeReport::run_with(&EncoderFilter::app_default(), |_, _| Ok(OptionSet::Full));
    assert_eq!(
        kinds(&all.candidates(H264, None)),
        [VideoToolbox, VideoToolboxSoftware]
    );
    assert_eq!(kinds(&all.candidates(Hevc, None)), [VideoToolbox]);
}

#[test]
#[cfg(not(target_os = "macos"))]
fn excluded_candidates_are_not_probed() {
    let mut probed = Vec::new();
    let report = ProbeReport::run_with(&EncoderFilter::only(&[MfSoftware, OpenH264]), |k, c| {
        probed.push((k, c));
        Ok(OptionSet::Full)
    });
    assert_eq!(probed, [(MfSoftware, H264), (OpenH264, H264)]);
    assert!(
        report
            .entries
            .iter()
            .filter(|e| !matches!(e.kind, MfSoftware | OpenH264))
            .all(|e| e.outcome == ProbeOutcome::Excluded)
    );
    assert_eq!(report.candidates(Hevc, None), []);
}

#[test]
fn safe_options_drop_b_frames_and_slow_features() {
    let safe_variants: Vec<_> = VideoCodec::ALL
        .into_iter()
        .flat_map(|codec| candidates(codec).iter().map(move |&kind| (kind, codec)))
        .filter(|&(kind, codec)| has_safe_variant(kind, codec))
        .collect();
    #[cfg(not(target_os = "macos"))]
    let expected = [
        (Nvenc, H264),
        (Qsv, H264),
        (Amf, H264),
        (OpenH264, H264),
        (Nvenc, Hevc),
        (Qsv, Hevc),
    ];
    #[cfg(target_os = "macos")]
    let expected = [
        (VideoToolbox, H264),
        (VideoToolboxSoftware, H264),
        (OpenH264, H264),
        (VideoToolbox, Hevc),
    ];
    assert_eq!(safe_variants, expected);
    let safe = |kind, codec| EncoderCandidate {
        kind,
        codec,
        options: OptionSet::Safe,
    };
    for codec in VideoCodec::ALL {
        for &kind in candidates(codec) {
            assert_eq!(b_frames(safe(kind, codec)), 0);
            let options = private_options(safe(kind, codec));
            assert!(!options.iter().any(|(name, _)| *name == c"multipass"));
            assert!(!options.contains(&(c"bf", c"2")));
        }
    }
}

/// Against the linked FFmpeg: every private option name and value of every candidate and option
/// set is accepted by its encoder (no hardware needed: the context is not opened). Windows and
/// macOS have every encoder of their chain; the unmaintained Linux build only OpenH264.
#[test]
fn every_option_is_known_to_the_linked_encoders() {
    for codec in VideoCodec::ALL {
        for &kind in candidates(codec) {
            for options in [OptionSet::Full, OptionSet::Safe] {
                let candidate = EncoderCandidate {
                    kind,
                    codec,
                    options,
                };
                let (encoder, name) = match find(candidate) {
                    Ok(found) => found,
                    Err(EncoderError::NotInBuild(_))
                        if !cfg!(any(windows, target_os = "macos")) && kind != OpenH264 =>
                    {
                        continue;
                    }
                    Err(err) => panic!("{kind:?} {codec:?}: {err}"),
                };
                let mut context = AVCodecContext::new(&encoder);
                set_private_options(&mut context, candidate, name)
                    .unwrap_or_else(|err| panic!("{kind:?} {codec:?} {options:?}: {err}"));
                let formats = encoder.pix_fmts().unwrap_or_default();
                assert!(
                    formats.contains(&kind.pixel_format()),
                    "{name} takes {:?}",
                    kind.pixel_format()
                );
            }
        }
    }
}

#[test]
fn an_unknown_option_is_an_error() {
    let candidate = EncoderCandidate {
        kind: OpenH264,
        codec: H264,
        options: OptionSet::Full,
    };
    let (encoder, _) = find(candidate).unwrap();
    let mut context = AVCodecContext::new(&encoder);
    // SAFETY: as in `set_private_options`.
    let ret = unsafe {
        ffi::av_opt_set(
            (*context.as_mut_ptr()).priv_data,
            c"no_such_option".as_ptr(),
            c"1".as_ptr(),
            0,
        )
    };
    assert_eq!(ret, ffi::AVERROR_OPTION_NOT_FOUND);
}

#[test]
fn the_linked_ffmpeg_has_every_required_encoder_and_muxer() {
    assert_eq!(required_encoders_present(), Ok(()));
}

/// GPL and nonfree encoders a non-LGPL build would add; the pinned build has none of them.
#[test]
fn the_linked_ffmpeg_has_no_gpl_encoders() {
    for name in [
        c"libx264",
        c"libx264rgb",
        c"libx265",
        c"libxvid",
        c"libfdk_aac",
    ] {
        assert!(
            AVCodec::find_encoder_by_name(name).is_none(),
            "{name:?} is in the linked FFmpeg"
        );
    }
}

/// OpenH264 is in the build and runs on the CPU: it must work on every machine (CI included).
#[test]
fn openh264_probe_succeeds() {
    assert_eq!(probe(OpenH264, H264), Ok(OptionSet::Full));
    let encoder = open_encoder(
        EncoderCandidate {
            kind: OpenH264,
            codec: H264,
            options: OptionSet::Full,
        },
        &EncoderSettings::PROBE,
    )
    .unwrap();
    // SAFETY: reads plain fields of an open codec context.
    let (extradata, range, location) = unsafe {
        let raw = encoder.context.as_ptr();
        (
            (*raw).extradata_size,
            (*raw).color_range,
            (*raw).chroma_sample_location,
        )
    };
    assert!(extradata > 0, "global header for MP4");
    assert_eq!(range, ffi::AVCOL_RANGE_MPEG);
    assert_eq!(location, ffi::AVCHROMA_LOC_LEFT);
}

/// A kind without the hardware (or software HEVC) fails with an error, never a panic or a hang.
#[test]
fn unavailable_kinds_fail_cleanly() {
    assert_eq!(
        probe(MfSoftware, Hevc),
        Err(EncoderError::NoEncoderForCodec {
            kind: MfSoftware,
            codec: Hevc
        })
    );
    let impossible = EncoderSettings {
        width: 16_384,
        height: 16_384,
        ..EncoderSettings::PROBE
    };
    let err = open_encoder(
        EncoderCandidate {
            kind: OpenH264,
            codec: H264,
            options: OptionSet::Full,
        },
        &impossible,
    )
    .unwrap_err();
    assert!(
        matches!(err, EncoderError::Failed { stage: "open", .. }),
        "{err}"
    );
}

/// macOS: VideoToolbox exports H.264 on every Mac, on the media engine or, where a VM has none,
/// with Apple's software encoder (the fallback of the chain). Logs which one worked.
#[test]
#[cfg(target_os = "macos")]
fn videotoolbox_h264_works_in_hardware_or_software() {
    let hardware = probe(VideoToolbox, H264);
    println!("VideoToolbox H.264 (hardware): {hardware:?}");
    let software = probe(VideoToolboxSoftware, H264);
    println!("VideoToolbox H.264 (software): {software:?}");
    assert!(
        hardware.is_ok() || software.is_ok(),
        "no VideoToolbox H.264 encoder: {hardware:?} / {software:?}"
    );
    let kind = if hardware.is_ok() {
        VideoToolbox
    } else {
        VideoToolboxSoftware
    };
    let encoder = open_encoder(
        EncoderCandidate {
            kind,
            codec: H264,
            options: OptionSet::Full,
        },
        &EncoderSettings::PROBE,
    )
    .unwrap();
    // SAFETY: reads a plain field of an open codec context.
    let extradata = unsafe { (*encoder.context.as_ptr()).extradata_size };
    assert!(extradata > 0, "global header for MP4");
}

/// macOS: HEVC needs the media engine (no software HEVC in the chain); CI VMs may not have it,
/// so this test only logs when it is missing.
#[test]
#[cfg(target_os = "macos")]
fn videotoolbox_hevc_probe_fails_cleanly_or_works() {
    match probe(VideoToolbox, Hevc) {
        Ok(options) => println!("VideoToolbox HEVC available ({options:?})"),
        Err(err) => println!("skipped: no hardware VideoToolbox HEVC on this machine: {err}"),
    }
}

/// Hardware probe of this machine: prints which candidates pass. Run with
/// `cargo test -p engine --lib probe_this_machine -- --ignored --nocapture`.
#[test]
#[ignore = "probes the GPU encoders of this machine"]
fn probe_this_machine() {
    let _com = ComGuard::multithreaded();
    let started = Instant::now();
    let mut times = Vec::new();
    let report = ProbeReport::run_with(&EncoderFilter::default(), |kind, codec| {
        let one = Instant::now();
        let result = probe(kind, codec);
        times.push(one.elapsed());
        result
    });
    let elapsed = started.elapsed();
    for (entry, time) in report.entries.iter().zip(times) {
        println!(
            "{:?} {:?}: {:?} ({} ms)",
            entry.codec,
            entry.kind,
            entry.outcome,
            time.as_millis()
        );
    }
    println!("probe took {elapsed:?}");
    // OpenH264 runs on the CPU, so the probe finds it on every machine (when not left out).
    assert!(report.is_available(OpenH264, H264));
}
