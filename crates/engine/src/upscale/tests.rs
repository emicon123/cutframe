use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use half::f16;

use super::*;
use crate::render::GpuContext;

/// A deterministic picture with edges, gradients and noise.
fn picture((width, height): (usize, usize)) -> Vec<[f32; 3]> {
    (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let noise = (i as u32).wrapping_mul(2_654_435_761) >> 24;
            [
                x as f32 / width as f32,
                if (x / 5 + y / 7) % 2 == 0 { 0.9 } else { 0.1 },
                noise as f32 / 255.0,
            ]
        })
        .collect()
}

/// `picture` through the network only.
fn run_network(upscaler: &mut Upscaler, gpu: &GpuContext, picture: &[[f32; 3]]) -> Vec<[f32; 3]> {
    run(upscaler, gpu, picture);
    read(gpu, upscaler.enlarged().texture())
}

/// `picture` through the GPU, the next one of a video.
fn run(upscaler: &mut Upscaler, gpu: &GpuContext, picture: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let input = upscaler.input().texture();
    let (width, height) = (input.width(), input.height());
    let texels: Vec<[f16; 4]> = picture
        .iter()
        .map(|p| [p[0], p[1], p[2], 1.0].map(f16::from_f32))
        .collect();
    let bytes: Vec<u8> = texels
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    gpu.queue.write_texture(
        input.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 8),
            rows_per_image: Some(height),
        },
        input.size(),
    );
    upscaler.run(&AtomicBool::new(false)).unwrap();
    read(gpu, upscaler.output().texture())
}

fn read(gpu: &GpuContext, texture: &wgpu::Texture) -> Vec<[f32; 3]> {
    let (width, height) = (texture.width(), texture.height());
    let row = (width * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = buffer.get_mapped_range(..).unwrap();
    mapped
        .chunks_exact(row as usize)
        .flat_map(|r| r[..width as usize * 8].as_chunks::<8>().0.iter())
        .map(|b| std::array::from_fn(|c| f16::from_le_bytes([b[2 * c], b[2 * c + 1]]).to_f32()))
        .collect()
}

/// The largest difference of a channel after clamping, as the encoder sees it.
fn difference(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .map(|(a, b)| (a.clamp(0.0, 1.0) - b.clamp(0.0, 1.0)).abs())
        .fold(0.0, f32::max)
}

const CODE: f32 = 1.0 / 255.0;

fn matches_the_reference(gpu: Arc<GpuContext>, model: &UpscaleModel, size: (usize, usize)) {
    let picture = picture(size);
    let expected = reference::upscale(model, &picture, size);
    let mut upscaler = Upscaler::new(gpu.clone(), model, (size.0 as u32, size.1 as u32)).unwrap();
    let got = run_network(&mut upscaler, &gpu, &picture);
    let largest = difference(&expected, &got);
    println!("{:?} {size:?}: {:.4} of a code", gpu.info(), largest / CODE);
    assert!(largest <= CODE, "{size:?}: {largest}");
    // The network does something.
    let enlarged = reference::upscale(&flat(model), &picture, size);
    assert!(difference(&expected, &enlarged) > 2.0 * CODE);
}

/// A model that adds nothing: the enlarged picture.
fn flat(model: &UpscaleModel) -> UpscaleModel {
    let mut bytes = model.to_bytes();
    bytes[16..].fill(0);
    UpscaleModel::from_bytes(&bytes).unwrap()
}

#[test]
fn the_shader_matches_the_reference() {
    let gpu = Arc::new(GpuContext::for_tests().unwrap());
    let model = UpscaleModel::synthetic(32, 3, 7);
    for size in [(64, 48), (1, 2), (2, 9), (37, 5)] {
        matches_the_reference(gpu.clone(), &model, size);
    }
}

#[test]
#[ignore = "needs the hardware GPU (S1; CUTFRAME_GPU=integrated for the other one)"]
fn upscale_s1_matches_the_reference_at_full_depth_on_hardware() {
    let gpu = Arc::new(GpuContext::new().unwrap());
    matches_the_reference(gpu.clone(), &UpscaleModel::synthetic(64, 16, 3), (64, 64));
}

/// Still pictures with noise, one with a part that moves, a cut, and a start from nothing.
#[test]
fn the_detail_filter_matches_the_reference() {
    let gpu = Arc::new(GpuContext::for_tests().unwrap());
    let model = UpscaleModel::synthetic(16, 2, 5);
    let size = (53, 37);
    let still = picture(size);
    let changed = |change: &dyn Fn(usize, f32) -> f32| -> Vec<[f32; 3]> {
        let pixels = still.iter().enumerate();
        pixels.map(|(n, p)| p.map(|v| change(n, v))).collect()
    };
    let noisy = changed(&|n, v| v + (n % 5) as f32 * 0.002);
    let moved = changed(&|n, v| if n % size.0 > 30 { 1.0 - v } else { v });
    let other = changed(&|_, v| 1.0 - v);
    let mut upscaler = Upscaler::new(gpu.clone(), &model, (53, 37)).unwrap();
    let mut detail = reference::Detail::default();
    let mut shown = Vec::new();
    for (n, picture) in [&still, &noisy, &moved, &other, &noisy]
        .into_iter()
        .enumerate()
    {
        if n == 4 {
            upscaler.restart();
            detail = reference::Detail::default();
        }
        let got = run(&mut upscaler, &gpu, picture);
        let enlarged = read(&gpu, upscaler.enlarged().texture());
        let expected = detail.next(picture, &enlarged, size);
        let largest = difference(&expected, &got);
        println!("frame {n}: {:.4} of a code", largest / CODE);
        assert!(largest <= CODE / 2.0, "frame {n}: {largest}");
        shown.push(got);
    }
    // The noise that remains is less than without a past.
    let without =
        reference::Detail::default().next(&noisy, &reference::upscale(&model, &noisy, size), size);
    let change = |a: &[[f32; 3]]| -> f32 {
        a.iter()
            .flatten()
            .zip(shown[0].iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .sum()
    };
    assert!(change(&shown[1]) < change(&without));
}

#[test]
fn tiles_have_no_seams() {
    let gpu = Arc::new(GpuContext::for_tests().unwrap());
    let model = UpscaleModel::synthetic(16, 4, 11);
    let size = (97, 61);
    let picture = picture((97, 61));
    let mut whole = Upscaler::new(gpu.clone(), &model, size).unwrap();
    let whole = run_network(&mut whole, &gpu, &picture);
    let mut tiled = Upscaler::with_tile(gpu.clone(), &model, size, 40).unwrap();
    let tiled = run_network(&mut tiled, &gpu, &picture);
    assert!(whole == tiled, "differs by {}", difference(&whole, &tiled));
}

#[test]
fn stops_when_cancelled() {
    let gpu = Arc::new(GpuContext::for_tests().unwrap());
    let model = UpscaleModel::synthetic(16, 1, 1);
    let mut upscaler = Upscaler::new(gpu, &model, (32, 32)).unwrap();
    let cancel = AtomicBool::new(true);
    assert_eq!(upscaler.run(&cancel), Err(UpscaleError::Cancelled));
    assert_eq!(upscaler.longest_submission().as_nanos(), 0, "no work done");
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(upscaler.run(&cancel), Ok(()));
}

#[test]
fn refuses_damaged_model_files() {
    let good = UpscaleModel::synthetic(16, 1, 1).to_bytes();
    assert!(UpscaleModel::from_bytes(&good).is_ok());
    let changed = |at: usize, value: u8| {
        let mut bytes = good.clone();
        bytes[at] = value;
        bytes
    };
    let mut nan = good.clone();
    nan[16..18].copy_from_slice(&f16::NAN.to_le_bytes());
    for (what, bytes) in [
        ("empty", Vec::new()),
        ("cut off", good[..good.len() - 1].to_vec()),
        ("too long", [good.clone(), vec![0, 0]].concat()),
        ("magic", changed(0, b'X')),
        ("version", changed(4, 9)),
        ("features", changed(8, 17)),
        ("no features", changed(8, 0)),
        ("layers", changed(12, 2)),
        ("too many layers", changed(15, 255)),
        ("not a number", nan),
    ] {
        assert!(
            matches!(
                UpscaleModel::from_bytes(&bytes),
                Err(UpscaleError::Model(_))
            ),
            "{what}"
        );
    }
}

/// S2. Environment: `CUTFRAME_UPSCALE_MODEL`, a converted file.
#[test]
#[ignore = "needs a model file in CUTFRAME_UPSCALE_MODEL"]
fn upscale_s2_the_model_file_matches_the_reference() {
    let path = std::env::var_os("CUTFRAME_UPSCALE_MODEL").expect("CUTFRAME_UPSCALE_MODEL");
    let model = UpscaleModel::from_bytes(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!((model.features(), model.radius()), (64, 18));
    for gpu in [GpuContext::for_tests(), GpuContext::new()] {
        matches_the_reference(Arc::new(gpu.unwrap()), &model, (64, 64));
    }
}

#[test]
#[ignore = "measures the speed on the GPU, without the files (S3 to S5)"]
fn upscale_s3_speed_of_the_network() {
    let gpu = Arc::new(GpuContext::new().unwrap());
    let model = UpscaleModel::synthetic(64, 16, 3);
    println!("{:?}", gpu.info());
    for size in [(640, 360), (1280, 720)] {
        let mut upscaler = Upscaler::new(gpu.clone(), &model, size).unwrap();
        let cancel = AtomicBool::new(false);
        // The size of the submissions settles.
        upscaler.run(&cancel).unwrap();
        let started = Instant::now();
        let mut frames = 0;
        // Short: a laptop slows down when it gets hot.
        while started.elapsed().as_secs_f32() < 3.0 {
            upscaler.run(&cancel).unwrap();
            frames += 1;
        }
        println!(
            "{size:?}: {:.2} frames/s, longest submission {:?}",
            f64::from(frames) / started.elapsed().as_secs_f64(),
            upscaler.longest_submission(),
        );
    }
    if let Some(report) = gpu.device.generate_allocator_report() {
        println!("reserved {} MB", report.total_reserved_bytes >> 20);
    }
}

/// Enlarges the frames of a raw `rgb24` file, to compare model files (S7, S8). Environment:
/// `CUTFRAME_UPSCALE_MODEL` (a converted file), `_INPUT`, `_OUTPUT` and `_SIZE` (`640x360`).
#[test]
#[ignore = "a tool: enlarges the raw frames in CUTFRAME_UPSCALE_INPUT"]
fn upscale_raw_frames() {
    let env = |name: &str| std::env::var(format!("CUTFRAME_UPSCALE_{name}")).expect(name);
    let model = UpscaleModel::from_bytes(&std::fs::read(env("MODEL")).unwrap()).unwrap();
    let size = env("SIZE");
    let (width, height) = size.split_once('x').unwrap();
    let (width, height): (u32, u32) = (width.parse().unwrap(), height.parse().unwrap());
    let gpu = Arc::new(GpuContext::new().unwrap());
    let mut upscaler = Upscaler::new(gpu.clone(), &model, (width, height)).unwrap();
    let input = std::fs::read(env("INPUT")).unwrap();
    let mut output = Vec::new();
    for frame in input.chunks_exact((width * height * 3) as usize) {
        let picture: Vec<[f32; 3]> = frame
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p.map(|v| f32::from(v) / 255.0))
            .collect();
        let large = run(&mut upscaler, &gpu, &picture);
        output.extend(
            large
                .iter()
                .flatten()
                .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8),
        );
    }
    std::fs::write(env("OUTPUT"), output).unwrap();
}

/// The file that `crates/engine/models/upscale/SOURCE.md` describes.
#[test]
fn the_embedded_model_is_the_published_one() {
    let hash = <sha2::Sha256 as sha2::Digest>::digest(super::model::EMBEDDED);
    let hash: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hash,
        "82d6464a22cf93eaa605701fea94d2407c17a48157e0f5773faed21f8322ce09"
    );
    let model = UpscaleModel::embedded().unwrap();
    assert_eq!((model.features(), model.radius()), (64, 18));
}
