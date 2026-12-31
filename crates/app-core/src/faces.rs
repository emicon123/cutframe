//! Where the parts of the faces in a video frame are (F4.07, design `face-retouch.md` §3): the points
//! that the retouch effects read, and their table as bytes.
//!
//! The points are derived data like mattes: a job finds them, files keep them, the project does not. The
//! effect packages whose manifest says `"faces": true` ([`crate::effects::EffectManifest::faces`])
//! read them.

use std::ops::Range;

use crate::props::Vec2;

/// The model that finds the points; part of the key of their files (ADR-0020).
pub const FACE_MODEL: &str = "yunet-2026may+facemesh-478-v2+1";

/// Most faces of one frame, the largest ones.
pub const MAX_FACES: usize = 4;

/// The outline of the face, clockwise in the picture from the middle of the forehead.
pub const OVAL: Range<usize> = 0..36;
pub const LIPS_OUTER: Range<usize> = 36..56;
/// The opening of the mouth.
pub const LIPS_INNER: Range<usize> = 56..76;
/// The eye on the left of the picture when the person looks at the camera, along its lids.
pub const EYE_A: Range<usize> = 76..92;
pub const EYE_B: Range<usize> = 92..108;
pub const BROW_A: Range<usize> = 108..118;
pub const BROW_B: Range<usize> = 118..128;
pub const IRIS_A: usize = 128;
pub const IRIS_B: usize = 129;
pub const NOSE_TIP: usize = 130;
/// Between the eyes.
pub const NOSE_BRIDGE: usize = 131;
/// The sides of the nose.
pub const NOSE_A: usize = 132;
pub const NOSE_B: usize = 133;
/// The middle of the cheeks, where blush goes.
pub const CHEEK_A: usize = 134;
pub const CHEEK_B: usize = 135;
/// How many points a face has here.
pub const FACE_POINTS: usize = 136;

/// Which vertex of the 478-point face mesh each point is, in the order above.
pub const MESH_VERTICES: [usize; FACE_POINTS] = [
    // Outline.
    10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397, 365, 379, 378, 400, 377, 152,
    148, 176, 149, 150, 136, 172, 58, 132, 93, 234, 127, 162, 21, 54, 103, 67, 109, //
    // Lips, outer and inner edge.
    61, 146, 91, 181, 84, 17, 314, 405, 321, 375, 291, 409, 270, 269, 267, 0, 37, 39, 40,
    185, //
    78, 95, 88, 178, 87, 14, 317, 402, 318, 324, 308, 415, 310, 311, 312, 13, 82, 81, 80,
    191, //
    // Eyes.
    33, 7, 163, 144, 145, 153, 154, 155, 133, 173, 157, 158, 159, 160, 161, 246, //
    263, 249, 390, 373, 374, 380, 381, 382, 362, 398, 384, 385, 386, 387, 388, 466, //
    // Eyebrows.
    70, 63, 105, 66, 107, 55, 65, 52, 53, 46, //
    300, 293, 334, 296, 336, 285, 295, 282, 283, 276, //
    // Irises, nose, cheeks.
    468, 473, 4, 168, 129, 358, 50, 280,
];

/// One face in one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceShape {
    /// 0..=1: how much the effects do to it. Below 1 where the face appears, goes or turns away.
    pub weight: f32,
    /// In the upright source picture, 0..1 from the top left; a face may reach out of it.
    pub points: [Vec2; FACE_POINTS],
}

/// The faces of one frame. A face keeps its place from frame to frame.
pub type FaceTable = [Option<FaceShape>; MAX_FACES];

/// Numbers per face in the table: the weight and two per point.
pub const FACE_VALUES: usize = 1 + 2 * FACE_POINTS;
/// Bytes per row and rows of a table: the "picture" that a file of face points holds per frame. Every
/// number is a big-endian `u16`; a face without weight is not there.
pub const FACE_TABLE_SIZE: (u32, u32) = (2 * FACE_VALUES as u32, MAX_FACES as u32);
const TABLE_BYTES: usize = 2 * FACE_VALUES * MAX_FACES;

/// Points from -0.5 to 1.5 fit.
const ORIGIN: f32 = 0.5;
const SPAN: f32 = 2.0;

pub fn encode_faces(faces: &FaceTable) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(TABLE_BYTES);
    let mut put = |part: f32| {
        let value = (part.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16;
        bytes.extend(value.to_be_bytes());
    };
    for face in faces {
        match face {
            Some(face) => {
                put(face.weight);
                for point in &face.points {
                    put((point.x + ORIGIN) / SPAN);
                    put((point.y + ORIGIN) / SPAN);
                }
            }
            None => (0..FACE_VALUES).for_each(|_| put(0.0)),
        }
    }
    bytes
}

/// The numbers of a table as the shaders read them, face by face: the weight, then x and y of every
/// point. `None` when `bytes` is no table.
pub fn face_values(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() != TABLE_BYTES {
        return None;
    }
    let pairs = bytes.as_chunks::<2>().0.iter().enumerate();
    let value = |(at, pair): (usize, &[u8; 2])| {
        let part = f32::from(u16::from_be_bytes(*pair)) / f32::from(u16::MAX);
        if at % FACE_VALUES == 0 {
            part
        } else {
            part * SPAN - ORIGIN
        }
    };
    Some(pairs.map(value).collect())
}

/// The table between `a` and `b`, `part` of the way: for a picture made of two frames. A face that is in
/// one of them only fades.
pub fn mix_faces(a: &[u8], b: &[u8], part: f32) -> Option<Vec<u8>> {
    if a.len() != TABLE_BYTES || b.len() != TABLE_BYTES {
        return None;
    }
    let mut out = Vec::with_capacity(TABLE_BYTES);
    let rows = a
        .as_chunks::<{ 2 * FACE_VALUES }>()
        .0
        .iter()
        .zip(b.as_chunks::<{ 2 * FACE_VALUES }>().0);
    for (a, b) in rows {
        let (a, b) = (a.as_chunks::<2>().0, b.as_chunks::<2>().0);
        let there = |row: &[[u8; 2]]| row[0] != [0, 0];
        // The points of the face that is there, where only one is.
        let points = match (there(a), there(b)) {
            (true, false) => 0.0,
            (false, true) => 1.0,
            // Another face took the place: nothing in between.
            _ if jumps(a, b) => part.round(),
            _ => part,
        };
        for (at, (a, b)) in a.iter().zip(b).enumerate() {
            let part = if at == 0 { part } else { points };
            let (a, b) = (
                f32::from(u16::from_be_bytes(*a)),
                f32::from(u16::from_be_bytes(*b)),
            );
            out.extend(((a + (b - a) * part).round() as u16).to_be_bytes());
        }
    }
    Some(out)
}

/// A face does not get further than this from one frame to the next; a tenth of the picture.
fn jumps(a: &[[u8; 2]], b: &[[u8; 2]]) -> bool {
    const FAR: i32 = (0.1 / SPAN * u16::MAX as f32) as i32;
    let at = 1 + 2 * NOSE_BRIDGE;
    let value = |row: &[[u8; 2]], at: usize| i32::from(u16::from_be_bytes(row[at]));
    (at..at + 2).any(|at| (value(a, at) - value(b, at)).abs() > FAR)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(weight: f32, at: f32) -> Option<FaceShape> {
        let point = |n: usize| Vec2 {
            x: at + n as f32 / 1000.0,
            y: at,
        };
        Some(FaceShape {
            weight,
            points: std::array::from_fn(point),
        })
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 4e-5
    }

    #[test]
    fn a_table_survives_its_bytes() {
        let bytes = encode_faces(&[None, face(0.5, -0.2), None, face(1.0, 1.2)]);
        assert_eq!(
            bytes.len(),
            (FACE_TABLE_SIZE.0 * FACE_TABLE_SIZE.1) as usize
        );
        let values = face_values(&bytes).unwrap();
        let row = |n: usize| &values[n * FACE_VALUES..(n + 1) * FACE_VALUES];
        assert_eq!((row(0)[0], row(2)[0]), (0.0, 0.0));
        assert!(close(row(1)[0], 0.5) && close(row(1)[1], -0.2) && close(row(1)[3], -0.199));
        assert!(close(row(3)[0], 1.0) && close(row(3)[2], 1.2));
        assert_eq!(face_values(&bytes[1..]), None);
    }

    #[test]
    fn faces_of_two_frames_are_mixed_and_a_lone_one_fades() {
        let a = encode_faces(&[face(1.0, 0.2), face(1.0, 0.5), None, None]);
        let b = encode_faces(&[face(1.0, 0.24), None, None, None]);
        let values = face_values(&mix_faces(&a, &b, 0.25).unwrap()).unwrap();
        assert!(close(values[0], 1.0) && close(values[1], 0.21));
        assert!(close(values[FACE_VALUES], 0.75) && close(values[FACE_VALUES + 1], 0.5));
        assert_eq!(mix_faces(&a, &b[2..], 0.5), None);

        let other = encode_faces(&[face(0.5, 0.6), None, None, None]);
        let values = face_values(&mix_faces(&a, &other, 0.4).unwrap()).unwrap();
        assert!(
            close(values[0], 0.8) && close(values[1], 0.2),
            "another face"
        );
    }

    #[test]
    fn every_point_is_another_vertex() {
        let mut vertices = MESH_VERTICES.to_vec();
        vertices.sort_unstable();
        vertices.dedup();
        assert_eq!(vertices.len(), FACE_POINTS);
        assert!(vertices.iter().all(|v| *v < 478));
    }
}
